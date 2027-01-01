//! A lease holder can fall back to drawing locally until it sees a frame.
//! Accepted removes the acknowledgement deadline. Once a close is requested
//! even a late acceptance must leave the shorter close deadline in force.

use super::{DrawnBy, FRAME_TIME, Instant};
use crate::completion::Progress;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reply {
  Active(Phase),
  Finished(DrawnBy),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
  Waiting(Option<Instant>),
  Accepted,
  Visible,
  Closing(Option<Instant>),
}

pub(super) enum Event {
  Progress(Progress),
  Interrupted(Instant),
  Disconnected,
  Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Report(Progress),
  Close,
  Unaccepted,
  Lost,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Report(_) => &[Service::Panels, Service::FileSystem],
      Self::Close => &[Service::Clock, Service::Channels],
      Self::Unaccepted | Self::Lost => &[Service::Diagnostics],
    })
  }
}

type Turn = SingleTransition<Reply, Work>;

#[doc = "Owner = Panel handoff client"]
#[doc = "Lifetime = 1 handoff until disconnect or completion"]
#[doc = "Cost = 1 response or close per handoff event"]
#[doc = "Failure = Losing the connection before visibility permits a local draw."]
#[doc = "Recovery = An interruption sends close once and starts the close deadline."]
#[doc = "Late events = Late progress cannot extend closing. Finished handoffs discard events."]
#[doc = "Authorize Initialize by panel client -> none"]
#[doc = "Authorize Progress by panel host -> Report, Unaccepted"]
#[doc = "Authorize Interrupted by client shutdown -> Close"]
#[doc = "Authorize Disconnected by transport -> Lost"]
#[doc = "Authorize Unknown by transport -> none"]
impl SingleEffectMachine for Reply {
  type State = Self;
  type Input = Option<Instant>;
  type Request = Event;
  type Effect = Work;

  fn initialize(deadline: &Option<Instant>, _: Option<Self>) -> Result<Turn, Never> {
    Self::Active(Phase::Waiting(*deadline)).emit(None)
  }

  fn handle(state: Self, event: Event) -> Result<Turn, Never> {
    match state {
      Self::Finished(_) => state.emit(None),
      Self::Active(phase) => phase.next(event),
    }
  }
}

impl Reply {
  fn emit(self, effect: Option<Work>) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect,
    })
  }
}

impl Phase {
  pub(super) fn deadline(self) -> Result<Option<Instant>, Never> {
    Ok(match self {
      Self::Waiting(until) | Self::Closing(until) => until,
      Self::Accepted | Self::Visible => None,
    })
  }

  fn next(self, event: Event) -> Result<Turn, Never> {
    match (self, event) {
      (_, Event::Progress(progress)) => self.progress(progress),
      (Self::Closing(_), Event::Interrupted(_)) | (_, Event::Unknown) => {
        Reply::Active(self).emit(None)
      }
      (_, Event::Interrupted(now)) => {
        let until = now.checked_add(FRAME_TIME);
        Reply::Active(Self::Closing(until)).emit(Some(Work::Close))
      }
      (_, Event::Disconnected) => self.disconnected(),
    }
  }

  fn progress(self, progress: Progress) -> Result<Turn, Never> {
    match progress {
      Progress::Accepted => self.accepted(),
      Progress::Visible => self.visible(),
      Progress::Failed => self.failed(),
      Progress::Gone => self.gone(),
    }
  }

  fn accepted(self) -> Result<Turn, Never> {
    let next = match self {
      Self::Waiting(_) => Self::Accepted,
      Self::Accepted | Self::Visible | Self::Closing(_) => self,
    };
    Reply::Active(next).emit(Some(Work::Report(Progress::Accepted)))
  }

  fn visible(self) -> Result<Turn, Never> {
    let next = match self {
      Self::Waiting(_) => return Reply::Finished(DrawnBy::Here).emit(Some(Work::Unaccepted)),
      Self::Accepted | Self::Visible => Self::Visible,
      Self::Closing(_) => self,
    };
    Reply::Active(next).emit(Some(Work::Report(Progress::Visible)))
  }

  fn gone(self) -> Result<Turn, Never> {
    let who = match self {
      Self::Waiting(_) => DrawnBy::Here,
      Self::Accepted | Self::Visible | Self::Closing(_) => DrawnBy::ByTheHost,
    };
    Reply::Finished(who).emit(Some(Work::Report(Progress::Gone)))
  }

  fn failed(self) -> Result<Turn, Never> {
    let who = match self {
      Self::Waiting(_) | Self::Accepted | Self::Visible => DrawnBy::Here,
      Self::Closing(_) => DrawnBy::ByTheHost,
    };
    Reply::Finished(who).emit(Some(Work::Report(Progress::Failed)))
  }

  fn disconnected(self) -> Result<Turn, Never> {
    match self {
      Self::Waiting(_) | Self::Accepted => Reply::Finished(DrawnBy::Here).emit(Some(Work::Lost)),
      Self::Visible | Self::Closing(_) => Reply::Finished(DrawnBy::ByTheHost).emit(None),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system::unix_stream::SystemMonotonicClock;

  #[test]
  fn acceptance_ends_the_ack_wait_but_does_not_authorize_a_visible_frame_after_disconnect() {
    let Ok(now) = SystemMonotonicClock::observe();
    let Ok(start) = Reply::initialize(&Some(now), None);
    let mut reply = start.state;
    assert_eq!(reply.observe(Event::Unknown), Ok(None));
    assert_eq!(reply, Reply::Active(Phase::Waiting(Some(now))));
    assert_eq!(
      reply.observe(Event::Progress(Progress::Accepted)),
      Ok(Some(Work::Report(Progress::Accepted)))
    );
    assert_eq!(reply, Reply::Active(Phase::Accepted));
    assert_eq!(Phase::Accepted.deadline(), Ok(None));
    assert_eq!(reply.observe(Event::Disconnected), Ok(Some(Work::Lost)));
    assert_eq!(reply.observe(Event::Progress(Progress::Visible)), Ok(None));
    assert_eq!(reply, Reply::Finished(DrawnBy::Here));
  }

  #[test]
  fn close_is_sent_once_and_late_progress_cannot_extend_the_close_deadline() {
    let Ok(now) = SystemMonotonicClock::observe();
    let mut reply = Reply::Active(Phase::Waiting(None));
    assert_eq!(
      reply.observe(Event::Interrupted(now)),
      Ok(Some(Work::Close))
    );
    assert_eq!(reply.observe(Event::Interrupted(now)), Ok(None));

    for progress in [Progress::Accepted, Progress::Visible] {
      assert_eq!(
        reply.observe(Event::Progress(progress)),
        Ok(Some(Work::Report(progress)))
      );
      assert_eq!(
        reply,
        Reply::Active(Phase::Closing(now.checked_add(FRAME_TIME)))
      );
    }

    assert_eq!(
      reply.observe(Event::Progress(Progress::Failed)),
      Ok(Some(Work::Report(Progress::Failed)))
    );
    assert_eq!(reply, Reply::Finished(DrawnBy::ByTheHost));
  }

  #[test]
  fn loss_failure_and_gone_have_different_fallback_rules() {
    use DrawnBy::{ByTheHost, Here};

    for (phase, lost, failed, gone) in [
      (Phase::Waiting(None), Here, Here, Here),
      (Phase::Accepted, Here, Here, ByTheHost),
      (Phase::Visible, ByTheHost, Here, ByTheHost),
      (Phase::Closing(None), ByTheHost, ByTheHost, ByTheHost),
    ] {
      for (event, expected) in [
        (Event::Disconnected, lost),
        (Event::Progress(Progress::Failed), failed),
        (Event::Progress(Progress::Gone), gone),
      ] {
        let Ok(next) = Reply::handle(Reply::Active(phase), event);
        assert_eq!(next.state, Reply::Finished(expected));
      }
    }
  }

  #[test]
  fn visibility_before_acceptance_is_rejected_without_reporting_it() {
    let mut reply = Reply::Active(Phase::Waiting(None));
    assert_eq!(
      reply.observe(Event::Progress(Progress::Visible)),
      Ok(Some(Work::Unaccepted))
    );
    assert_eq!(reply, Reply::Finished(DrawnBy::Here));
  }
}
