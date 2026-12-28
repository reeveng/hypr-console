use super::{
  BTreeMap, Change, Door, Duration, EventGroup, Pool, Publication, REQUEST_TIME, Rejected, Who,
};
use console_core_state_machine::{EffectDependencies, Machine, Never, Queue, Service};
use console_core_time::DurationArithmetic;

pub(super) struct Relay {
  pub door: Door,
  pub publishing: Publication,
  pub pool: Pool,
  held: Vec<EventGroup>,
  deadlines: BTreeMap<Who, Duration>,
}

impl Default for Relay {
  fn default() -> Self {
    Self {
      door: Door::Open,
      publishing: Publication::Idle,
      pool: Pool::default(),
      held: Vec::new(),
      deadlines: BTreeMap::new(),
    }
  }
}

pub(super) enum Input {
  Woke(Duration),
  Rejected(Rejected, std::io::Error),
  AcceptedBatch,
  Partial(Who, Duration),
  Complete(Who),
  Gone(Who),
  Subscribe(Who, EventGroup),
  Unsubscribe(Who, EventGroup),
  Started(EventGroup),
  Queued,
  Drain,
  Published(Publication),
}

#[derive(Debug)]
pub(super) enum Work {
  Close(Who),
  Hold(EventGroup),
  Replay(Who, Change),
  Publish,
  Warn(std::io::Error),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Warn(_) => &[Service::Console],
      Self::Close(_) | Self::Hold(_) | Self::Replay(..) | Self::Publish => &[Service::Events],
    })
  }
}

impl Machine for Relay {
  type State = Self;
  type Input = ();
  type Request = Input;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>, _: &mut Queue<Work>) -> Result<Self, Never> {
    Ok(Self::default())
  }

  fn handle(mut state: Self, request: Input, effects: &mut Queue<Work>) -> Result<Self, Never> {
    match request {
      Input::Woke(now) => {
        let Ok(()) = Self::handle_woke(&mut state);

        for (&who, &due) in &state.deadlines {
          match due.cmp(&now) {
            std::cmp::Ordering::Greater => {}
            std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
              effects.offer(Work::Close(who))?
            }
          }
        }
      }
      Input::Rejected(failure, fault) => match (state.door, failure) {
        (Door::Open, Rejected::Gone) => {
          state.door = Door::Resting;
          let Ok(()) = effects.offer(Work::Warn(fault));
        }
        (_, Rejected::Gone) => state.door = Door::Resting,
        (Door::Retrying, Rejected::NotYet) => state.door = Door::Open,
        (_, Rejected::NotYet | Rejected::Interrupted) => {}
      },
      Input::AcceptedBatch => state.door = Door::Open,
      Input::Partial(who, now) => {
        state
          .deadlines
          .entry(who)
          .or_insert_with(|| now.within_limits_add(REQUEST_TIME));
      }
      Input::Complete(who) => {
        state.deadlines.remove(&who);
      }
      Input::Gone(who) => {
        state.deadlines.remove(&who);
        let Ok(()) = state.pool.remove(who);
      }
      Input::Subscribe(who, group) => {
        let Ok(replay) = state.pool.subscribe(who, group.clone());

        let Ok(()) =
          effects.offer_all((!state.held.contains(&group)).then_some(Work::Hold(group)));

        match replay {
          Some(change) => effects.offer(Work::Replay(who, change))?,
          None => {}
        }
      }
      Input::Unsubscribe(who, group) => state.pool.unsubscribe(who, &group)?,
      Input::Started(group) => state.held.push(group),
      Input::Queued => state.publishing = Publication::Queued,
      Input::Drain => match state.publishing {
        Publication::Queued => effects.offer(Work::Publish)?,
        Publication::Idle => {}
      },
      Input::Published(status) => state.publishing = status,
    }

    Ok(state)
  }
}

impl Relay {
  fn handle_woke(state: &mut Self) -> Result<(), Never> {
    state.door = match state.door {
      Door::Resting => Door::Retrying,
      Door::Open | Door::Retrying => state.door,
    };
    Ok(())
  }
}

impl Relay {
  pub fn next_deadline(&self) -> Result<Option<Duration>, Never> {
    Ok(self.deadlines.values().copied().min())
  }

  pub fn update(&mut self, request: Input) -> Result<Vec<Work>, Never> {
    let Ok(turn) = Self::transition(std::mem::take(self), request);
    *self = turn.state;
    Ok(turn.effects)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_trickle_does_not_renew_a_request_and_disconnect_clears_the_deadline() {
    let mut relay = Relay::default();
    let Ok(_) = relay.update(Input::Partial(3, Duration::ZERO));
    let Ok(_) = relay.update(Input::Partial(3, REQUEST_TIME));
    let Ok(work) = relay.update(Input::Woke(REQUEST_TIME));
    assert!(matches!(work.as_slice(), [Work::Close(3)]));
    let Ok(_) = relay.update(Input::Gone(3));
    assert_eq!(relay.next_deadline(), Ok(None));
  }

  #[test]
  fn a_failed_retry_rests_without_another_warning() {
    let mut relay = Relay::default();
    let Ok(first) = relay.update(Input::Rejected(
      Rejected::Gone,
      std::io::Error::other("closed"),
    ));
    assert!(matches!(first.as_slice(), [Work::Warn(_)]));
    let Ok(_) = relay.update(Input::Woke(Duration::ZERO));
    assert_eq!(relay.door, Door::Retrying);
    let Ok(second) = relay.update(Input::Rejected(
      Rejected::Gone,
      std::io::Error::other("closed"),
    ));
    assert!(second.is_empty());
    assert_eq!(relay.door, Door::Resting);
  }
}
