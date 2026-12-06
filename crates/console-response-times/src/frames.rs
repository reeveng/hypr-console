//! How evenly a surface kept up with the screen it is drawn on.
//!
//! An opening is one wait with a start and an end, and `Waiting` is that. A
//! surface that is up is a run of frames, and what a person notices about it is
//! not how long any one of them took but the one that came a refresh late: a
//! list that stepped twice and was drawn once, a card that tore on the way in.
//! So this counts every frame a surface commits and records the first frame,
//! each late frame, and a summary when the surface goes.
//!
//! **Late is said against the screen, not against a number.** The compositor
//! tells a surface when each frame reached the glass and how long a refresh is
//! on the output it reached, and a frame shown more than one refresh after it
//! began to be painted missed a refresh it could have made. A threshold in
//! milliseconds would be right at one refresh rate and wrong at the other two
//! this panel runs at. Only when the compositor will not say how long a refresh
//! is does `FELT` stand in for it.
//!
//! Input also has a fixed budget. When a surface handles an input batch and
//! commits a frame in the same turn, measure from handling the batch to
//! presentation. A turn with no commit can be a no-op or a handoff to another
//! surface, so it is counted separately.
//!
//! **The compositor's instant is the one that counts.** When the frame was
//! shown comes back as a time on the compositor's clock, and it is compared
//! with the moment of the commit only when that clock is the monotonic one this
//! reads. A frame timed against a clock nobody here reads is counted and not
//! timed, rather than timed wrongly.
//!
//! **Painting into a buffer the compositor still holds is counted.** A frame
//! written over pixels the compositor has not finished reading is a frame that
//! can reach the screen half old and half new, and it does not show up as time
//! at all. It is counted beside the frames so that whether it happens can be
//! read rather than argued about.

use std::time::Duration;

use console_core_never::Never;
use console_core_number_conversion::fitted;

use crate::line::Value;
use crate::writing::Journal;
use crate::{Effect, FELT, Record, TimingSources, written_down};

const MONOTONIC: u32 = 1;
pub const RESPONSE_BUDGET: Duration = Duration::from_millis(50);
pub const FIRST_PRESENTATION: &str = "first presentation";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Painting(Option<Duration>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Committed {
  painted: Duration,
  at: Duration,
  input: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buffer {
  Released,
  Acquired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presented {
  pub clock: u32,
  pub at: Duration,
  pub refresh: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timed {
  pub painted: Duration,
  pub composited: Duration,
  pub refresh: Duration,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PresentationCounts {
  pub committed: u64,
  pub presented: u64,
  pub discarded: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frames {
  who: String,
  since: Option<Duration>,
  frames: u64,
  presented: u64,
  late: u64,
  discarded: u64,
  held: u64,
  slowest_paint: Duration,
  slowest: Duration,
  input: Option<Duration>,
  responses: u64,
  over_budget: u64,
  without_frame: u64,
  discarded_responses: u64,
  slowest_response: Duration,
}

impl Frames {
  #[must_use]
  pub fn shown<Dependency: TimingSources>(who: &str) -> impl Effect<Frames, Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(since) = services.monotonic();
      Self::shown_at(who, since)
    }
  }

  fn shown_at(who: &str, since: Option<Duration>) -> Result<Frames, Never> {
    Ok(Frames {
      who: who.to_string(),
      since,
      frames: 0,
      presented: 0,
      late: 0,
      discarded: 0,
      held: 0,
      slowest_paint: Duration::ZERO,
      slowest: Duration::ZERO,
      input: None,
      responses: 0,
      over_budget: 0,
      without_frame: 0,
      discarded_responses: 0,
      slowest_response: Duration::ZERO,
    })
  }

  #[must_use]
  pub fn painting<Dependency: TimingSources>(&self) -> impl Effect<Painting, Never, Dependency> {
    |services: &mut Dependency| {
      let Ok(now) = services.monotonic();

      Ok(Painting(now))
    }
  }

  pub fn late_frames(&self) -> Result<u64, Never> {
    Ok(self.late)
  }

  pub fn presentations(&self) -> Result<PresentationCounts, Never> {
    Ok(PresentationCounts {
      committed: self.frames,
      presented: self.presented,
      discarded: self.discarded,
    })
  }

  #[must_use]
  pub fn handled_input<Dependency: TimingSources>(
    &mut self,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      match self.input {
        Some(_) => {}
        None => {
          let Ok(now) = services.monotonic();
          self.input = now;
        }
      }

      Ok(())
    }
  }

  pub fn end_input_turn(&mut self) -> Result<(), Never> {
    match { ::core::primitive::bool::then_some(self.input.take().is_some(), ()) } {
      ::core::option::Option::Some(()) => {
        self.without_frame = self.without_frame.saturating_add(1);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  #[must_use]
  pub fn committed<Dependency: TimingSources>(
    &mut self,
    painting: Painting,
    buffer: Buffer,
  ) -> impl Effect<Option<Committed>, Never, Dependency> {
    move |services: &mut Dependency| self.committed_with(painting, buffer, services)
  }

  fn committed_with(
    &mut self,
    painting: Painting,
    buffer: Buffer,
    services: &mut impl TimingSources,
  ) -> Result<Option<Committed>, Never> {
    self.frames = self.frames.saturating_add(1);

    match buffer {
      Buffer::Acquired => self.held = self.held.saturating_add(1),
      Buffer::Released => {}
    }

    let Ok(now) = services.monotonic();

    Ok(match (painting.0, now) {
      (Some(began), Some(at)) => {
        let painted = at.saturating_sub(began);

        self.slowest_paint = self.slowest_paint.max(painted);

        Some(Committed {
          painted,
          at,
          input: self.input.take(),
        })
      }
      (None, _) | (_, None) => None,
    })
  }

  pub fn discarded(&mut self, committed: Committed) -> Result<(), Never> {
    self.discarded = self.discarded.saturating_add(1);

    match { ::core::primitive::bool::then_some(committed.input.is_some(), ()) } {
      ::core::option::Option::Some(()) => {
        self.discarded_responses = self.discarded_responses.saturating_add(1);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  #[must_use]
  pub fn presented<Dependency: TimingSources + Journal>(
    &mut self,
    committed: Committed,
    presented: Presented,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| self.presented_with(committed, presented, services)
  }

  fn presented_with(
    &mut self,
    committed: Committed,
    presented: Presented,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    self.presented = self.presented.saturating_add(1);

    match ::core::primitive::bool::then_some(presented.clock == MONOTONIC, ()) {
      ::core::option::Option::Some(()) => {}
      ::core::option::Option::None => return Ok(()),
    }

    let timed = Timed {
      painted: committed.painted,
      composited: presented.at.saturating_sub(committed.at),
      refresh: presented.refresh,
    };
    let took = timed.painted.saturating_add(timed.composited);

    match (self.presented, self.since) {
      (1, Some(since)) => {
        let Ok(()) = first_presentation(
          &self.who,
          (since, committed.at),
          timed,
          presented.at,
          services,
        );
      }
      (1, None) | (0 | 2.., _) => {}
    }

    self.slowest = self.slowest.max(took);

    match committed.input {
      Some(input) => {
        let response = presented.at.saturating_sub(input);
        self.responses = self.responses.saturating_add(1);
        self.slowest_response = self.slowest_response.max(response);

        match { ::core::primitive::bool::then_some(response > RESPONSE_BUDGET, ()) } {
          ::core::option::Option::Some(()) => {
            self.over_budget = self.over_budget.saturating_add(1);
            let handling = committed
              .at
              .saturating_sub(input)
              .saturating_sub(timed.painted);
            let Ok(()) = written_down(Record {
              who: self.who.clone(),
              what: "interaction".to_owned(),
              waited: response,
              marks: vec![
                ("handling".to_owned(), handling),
                ("painting".to_owned(), timed.painted),
                ("compositing".to_owned(), timed.composited),
              ],
              notes: Vec::new(),
            })
            .run(services);
          }
          ::core::option::Option::None => {}
        }
      }
      ::core::option::Option::None => {}
    }

    let Ok(missed) = missed(timed);

    match missed {
      0 => Ok(()),
      _ => {
        self.late = self.late.saturating_add(1);

        late(&self.who, timed, missed, services)
      }
    }
  }

  #[must_use]
  pub fn finish<Dependency: TimingSources + Journal>(self) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| self.finish_with(services)
  }

  fn finish_with(mut self, services: &mut (impl TimingSources + Journal)) -> Result<(), Never> {
    let Ok(()) = self.end_input_turn();
    let Ok(now) = services.monotonic();

    let up = match (self.since, now) {
      (Some(since), Some(now_2)) => now_2.saturating_sub(since),
      (None, _) | (_, None) => Duration::ZERO,
    };
    let Ok(slowest_paint) = microseconds(self.slowest_paint);
    let Ok(slowest) = microseconds(self.slowest);
    let Ok(slowest_response) = microseconds(self.slowest_response);

    written_down(Record {
      who: self.who,
      what: "shown".to_string(),
      waited: up,
      marks: Vec::new(),
      notes: vec![
        ("frames".to_string(), Value::Count(self.frames)),
        ("late".to_string(), Value::Count(self.late)),
        ("discarded".to_string(), Value::Count(self.discarded)),
        ("held".to_string(), Value::Count(self.held)),
        ("responses".to_string(), Value::Count(self.responses)),
        ("over_50_ms".to_string(), Value::Count(self.over_budget)),
        (
          "input_without_frame".to_string(),
          Value::Count(self.without_frame),
        ),
        (
          "discarded_responses".to_string(),
          Value::Count(self.discarded_responses),
        ),
        (
          "slowest_response_microseconds".to_string(),
          Value::Count(slowest_response),
        ),
        (
          "slowest_paint_microseconds".to_string(),
          Value::Count(slowest_paint),
        ),
        ("slowest_microseconds".to_string(), Value::Count(slowest)),
      ],
    })
    .run(services)
  }
}

fn first_presentation(
  who: &str,
  (started, committed): (Duration, Duration),
  timed: Timed,
  presented: Duration,
  services: &mut (impl TimingSources + Journal),
) -> Result<(), Never> {
  let Ok(arrived) = services.monotonic();
  let Ok(refresh) = microseconds(timed.refresh);
  let preparing = committed
    .saturating_sub(started)
    .saturating_sub(timed.painted);
  let feedback = arrived.map_or(Duration::ZERO, |now| now.saturating_sub(presented));

  written_down(Record {
    who: who.to_string(),
    what: FIRST_PRESENTATION.to_owned(),
    waited: presented.saturating_sub(started),
    marks: vec![
      ("preparing".to_owned(), preparing),
      ("painting".to_owned(), timed.painted),
      ("compositing".to_owned(), timed.composited),
      ("feedback".to_owned(), feedback),
    ],
    notes: vec![("refresh_microseconds".to_owned(), Value::Count(refresh))],
  })
  .run(services)
}

fn late(
  who: &str,
  timed: Timed,
  missed: u64,
  services: &mut (impl TimingSources + Journal),
) -> Result<(), Never> {
  let Ok(refresh) = microseconds(timed.refresh);

  written_down(Record {
    who: who.to_string(),
    what: "frame".to_string(),
    waited: timed.painted.saturating_add(timed.composited),
    marks: vec![
      ("painting".to_string(), timed.painted),
      ("compositing".to_string(), timed.composited),
    ],
    notes: vec![
      ("missed".to_string(), Value::Count(missed)),
      ("refresh_microseconds".to_string(), Value::Count(refresh)),
    ],
  })
  .run(services)
}

fn microseconds(took: Duration) -> Result<u64, Never> {
  fitted::<u128, u64>(took.as_micros())
}

pub fn missed(timed: Timed) -> Result<u64, Never> {
  let refresh = match ::core::primitive::bool::then_some(timed.refresh.is_zero(), ()) {
    ::core::option::Option::Some(()) => FELT,
    ::core::option::Option::None => timed.refresh,
  };
  let took = timed.painted.saturating_add(timed.composited);

  let refreshes = match took.as_nanos().checked_div(refresh.as_nanos()) {
    Some(refreshes) => refreshes,
    None => 0,
  };

  fitted::<u128, u64>(refreshes.saturating_sub(1))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::LocalTiming;

  const AT_144: Duration = Duration::from_nanos(6_944_444);

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit011_no_as_cast",
    allow(
      explicit011_no_as_cast,
      reason = "the kernel's number for the clock is the enum's discriminant, and `as` is the only way rustix lets it be read"
    )
  )]
  fn the_monotonic_clock_is_the_number_the_kernel_gives_it() {
    assert_eq!(
      i64::from(MONOTONIC),
      rustix::time::ClockId::Monotonic as i64
    );
  }

  fn timed((painted, composited): (u64, u64)) -> Result<Timed, Never> {
    Ok(Timed {
      painted: Duration::from_micros(painted),
      composited: Duration::from_micros(composited),
      refresh: AT_144,
    })
  }

  #[test]
  fn a_frame_shown_at_the_next_refresh_missed_nothing() {
    let Ok(frame) = timed((2_000, 6_000));

    assert_eq!(missed(frame), Ok(0));
  }

  #[test]
  fn a_frame_that_waited_a_whole_refresh_for_its_slot_still_missed_nothing() {
    let Ok(frame) = timed((1_000, 12_000));

    assert_eq!(missed(frame), Ok(0));
  }

  #[test]
  fn a_paint_longer_than_a_refresh_is_a_refresh_missed() {
    let Ok(frame) = timed((12_000, 3_000));

    assert_eq!(missed(frame), Ok(1));
  }

  #[test]
  fn a_frame_three_refreshes_late_says_so() {
    let Ok(frame) = timed((25_000, 3_000));

    assert_eq!(missed(frame), Ok(3));
  }

  #[test]
  fn a_screen_that_will_not_say_its_refresh_is_measured_against_what_a_person_feels() {
    let Ok(frame) = timed((20_000, 14_000));
    let unsaid = Timed {
      refresh: Duration::ZERO,
      ..frame
    };

    assert_eq!(missed(unsaid), Ok(1));
  }

  #[test]
  fn a_frame_timed_on_a_clock_nobody_here_reads_is_counted_and_not_timed() {
    let Ok(mut frames) = LocalTiming::run(Frames::shown("a-panel"));
    let committed = Committed {
      painted: Duration::from_millis(40),
      at: Duration::from_secs(5),
      input: Some(Duration::from_secs(4)),
    };
    let elsewhere = Presented {
      clock: 0,
      at: Duration::from_secs(9),
      refresh: AT_144,
    };

    assert_eq!(
      LocalTiming::run(frames.presented(committed, elsewhere)),
      Ok(())
    );
    assert_eq!((frames.late, frames.slowest), (0, Duration::ZERO));
    assert_eq!(frames.responses, 0);
  }

  #[test]
  fn input_budget_includes_handling_and_presentation() {
    let Ok(mut frames) = LocalTiming::run(Frames::shown("test-panel"));
    let committed = Committed {
      painted: Duration::from_millis(10),
      at: Duration::from_millis(40),
      input: Some(Duration::ZERO),
    };
    let at_budget = Presented {
      clock: MONOTONIC,
      at: RESPONSE_BUDGET,
      refresh: AT_144,
    };
    let Ok(()) = LocalTiming::run(frames.presented(committed, at_budget));
    assert_eq!((frames.responses, frames.over_budget), (1, 0));

    let late = Presented {
      at: Duration::from_millis(63),
      ..at_budget
    };
    let Ok(()) = LocalTiming::run(frames.presented(committed, late));
    assert_eq!((frames.responses, frames.over_budget), (2, 1));
    assert_eq!(frames.slowest_response, Duration::from_millis(63));
  }
}
