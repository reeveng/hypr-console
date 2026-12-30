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
//! Timed input has a one millisecond feedback budget up to the first commit or
//! surface dismissal in its turn. Presentation is measured separately. A turn
//! that produces neither is counted separately.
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

use console_core_arithmetic::{OutsideRange, checked_in};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_time::{Duration, DurationArithmetic};

use console_core_never::Never;
use console_core_number_conversion::fitted;

use crate::line::Value;
use crate::writing::Journal;
use crate::{Effect, FELT, Record, TimingSources, written_down};

const MONOTONIC: u32 = 1;
pub const RESPONSE_BUDGET: Duration = Duration::from_millis(50);
pub const INPUT_FEEDBACK_BUDGET: Duration = Duration::from_millis(1);
pub const FIRST_PRESENTATION: &str = "first presentation";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetOutcome {
  WithinBudget,
  OverBudget,
}

impl BudgetOutcome {
  fn input(elapsed: Duration) -> Result<Self, Never> {
    Ok(match checked_in(elapsed, ..=INPUT_FEEDBACK_BUDGET) {
      Ok(_) => Self::WithinBudget,
      Err(OutsideRange(_)) => Self::OverBudget,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedbackTimestamps {
  pub input: Duration,
  pub dispatched: Duration,
  pub committed: Duration,
  pub output: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndToEndFeedback {
  pub delivery: Duration,
  pub client: Duration,
  pub compositing: Duration,
}

impl EndToEndFeedback {
  #[must_use]
  pub fn from_timestamps(timestamps: FeedbackTimestamps) -> Result<Option<Self>, Never> {
    Ok(
      timestamps
        .dispatched
        .checked_sub(timestamps.input)
        .and_then(|delivery| {
          let client = timestamps.committed.checked_sub(timestamps.dispatched)?;
          let compositing = timestamps.output.checked_sub(timestamps.committed)?;

          Some(Self {
            delivery,
            client,
            compositing,
          })
        }),
    )
  }

  #[must_use]
  pub fn total(&self) -> Result<Duration, Never> {
    Ok(
      self
        .delivery
        .within_limits_add(self.client)
        .within_limits_add(self.compositing),
    )
  }

  #[must_use]
  pub fn outcome(&self) -> Result<BudgetOutcome, Never> {
    let Ok(total) = self.total();

    BudgetOutcome::input(total)
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FeedbackSummary {
  pub commits: u64,
  pub over_budget: u64,
  pub without_frame: u64,
  pub slowest: Duration,
}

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
  feedback: Feedback,
  responses: u64,
  response_time: Duration,
  handling_time: Duration,
  painting_time: Duration,
  compositing_time: Duration,
  over_budget: u64,
  without_frame: u64,
  discarded_responses: u64,
  slowest_response: Duration,
}

enum InputState {
  Pending(Duration),
  None,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Feedback {
  commits: u64,
  over_budget: u64,
  slowest: Duration,
}

fn record_missed_deadline(count: &mut u64) -> Result<(), Never> {
  match count.checked_add(1) {
    Some(next) => *count = next,
    None => console_core_logging::warn!("frame deadline miss count exhausted"),
  }

  Ok(())
}

impl Feedback {
  fn committed(&mut self, elapsed: Duration) -> Result<(), Never> {
    self.commits = self.commits.within_limits_add(1);
    self.slowest = self.slowest.max(elapsed);

    let Ok(outcome) = BudgetOutcome::input(elapsed);

    match outcome {
      BudgetOutcome::OverBudget => record_missed_deadline(&mut self.over_budget),
      BudgetOutcome::WithinBudget => Ok(()),
    }
  }
}

impl Frames {
  #[must_use = "this effect does nothing until it is run"]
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
      feedback: Feedback::default(),
      responses: 0,
      response_time: Duration::ZERO,
      handling_time: Duration::ZERO,
      painting_time: Duration::ZERO,
      compositing_time: Duration::ZERO,
      over_budget: 0,
      without_frame: 0,
      discarded_responses: 0,
      slowest_response: Duration::ZERO,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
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
  pub fn feedback_summary(&self) -> Result<FeedbackSummary, Never> {
    Ok(FeedbackSummary {
      commits: self.feedback.commits,
      over_budget: self.feedback.over_budget,
      without_frame: self.without_frame,
      slowest: self.feedback.slowest,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn handled_input<Dependency: TimingSources>(
    &mut self,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      let now = match self.input {
        Some(held) => Some(held),
        None => {
          let Ok(observed) = services.monotonic();

          observed
        }
      };

      self.handled_input_at(now)
    }
  }

  pub fn handled_input_at(&mut self, now: Option<Duration>) -> Result<(), Never> {
    self.input = match self.input {
      Some(held) => Some(held),
      None => now,
    };

    Ok(())
  }

  pub fn end_input_turn(&mut self) -> Result<(), Never> {
    match self.input.take() {
      Some(_) => self.without_frame = self.without_frame.within_limits_add(1),
      None => {}
    }

    Ok(())
  }

  #[doc = "Record input feedback when the surface has sent its dismissal to the compositor."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn dismissed<Dependency: TimingSources>(&mut self) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      let input = self.input.map_or(InputState::None, InputState::Pending);

      match input {
        InputState::Pending(_started) => {
          let Ok(now) = services.monotonic();

          self.dismissed_at(now)
        }
        InputState::None => Ok(()),
      }
    }
  }

  pub fn dismissed_at(&mut self, now: Option<Duration>) -> Result<(), Never> {
    let input = self.input.map_or(InputState::None, InputState::Pending);

    match (input, now) {
      (InputState::Pending(_), Some(at)) => {
        let Ok(_input) = self.feedback_at(at);
      }
      (InputState::Pending(_), None) | (InputState::None, Some(_) | None) => {}
    }

    Ok(())
  }

  fn feedback_at(&mut self, at: Duration) -> Result<Option<Duration>, Never> {
    let input = self.input.take();

    match input {
      Some(dispatch) => {
        let Ok(()) = self.feedback.committed(at.within_limits_subtract(dispatch));
      }
      None => {}
    }

    Ok(input)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn committed<Dependency: TimingSources>(
    &mut self,
    painting: Painting,
    buffer: Buffer,
  ) -> impl Effect<Option<Committed>, Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(now) = services.monotonic();

      self.committed_at(painting, buffer, now)
    }
  }

  fn committed_at(
    &mut self,
    painting: Painting,
    buffer: Buffer,
    now: Option<Duration>,
  ) -> Result<Option<Committed>, Never> {
    self.frames = self.frames.within_limits_add(1);

    match buffer {
      Buffer::Acquired => self.held = self.held.within_limits_add(1),
      Buffer::Released => {}
    }

    Ok(match painting.0.zip(now) {
      Some((began, at)) => {
        let painted = at.within_limits_subtract(began);

        self.slowest_paint = self.slowest_paint.max(painted);
        let Ok(input) = self.feedback_at(at);

        Some(Committed { painted, at, input })
      }
      None => None,
    })
  }

  pub fn discarded(&mut self, committed: Committed) -> Result<(), Never> {
    self.discarded = self.discarded.within_limits_add(1);

    match committed.input {
      Some(_) => self.discarded_responses = self.discarded_responses.within_limits_add(1),
      None => {}
    }

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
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
    self.presented = self.presented.within_limits_add(1);

    match presented.clock {
      MONOTONIC => {}
      _ => return Ok(()),
    }

    let timed = Timed {
      painted: committed.painted,
      composited: presented.at.within_limits_subtract(committed.at),
      refresh: presented.refresh,
    };
    let took = timed.painted.within_limits_add(timed.composited);

    let Ok(()) = self.note_first(committed, presented, timed, services);
    self.slowest = self.slowest.max(took);

    match committed.input {
      Some(input) => {
        let interaction = Interaction {
          input,
          committed: committed.at,
          presented: presented.at,
          timed,
        };
        let Ok(()) = self.responded(interaction, services);
      }
      None => {}
    }

    self.note_lateness(timed, services)
  }

  fn note_first(
    &self,
    committed: Committed,
    presented: Presented,
    timed: Timed,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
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

    Ok(())
  }

  fn responded(
    &mut self,
    interaction: Interaction,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    let Interaction {
      input,
      committed,
      presented,
      timed,
    } = interaction;
    let response = presented.within_limits_subtract(input);
    let handling = committed
      .within_limits_subtract(input)
      .within_limits_subtract(timed.painted);
    self.responses = self.responses.within_limits_add(1);
    self.response_time = self.response_time.within_limits_add(response);
    self.handling_time = self.handling_time.within_limits_add(handling);
    self.painting_time = self.painting_time.within_limits_add(timed.painted);
    self.compositing_time = self.compositing_time.within_limits_add(timed.composited);
    self.slowest_response = self.slowest_response.max(response);

    match checked_in(response, ..=RESPONSE_BUDGET) {
      Err(OutsideRange(_)) => {
        let Ok(()) = record_missed_deadline(&mut self.over_budget);
      }
      Ok(_) => match self.who.as_str() {
        "files" => {}
        _ => return Ok(()),
      },
    }

    interaction.record(&self.who, response, handling, services)
  }

  fn note_lateness(
    &mut self,
    timed: Timed,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    let Ok(missed) = missed(timed);

    match missed {
      0 => Ok(()),
      _ => {
        self.late = self.late.within_limits_add(1);

        late(&self.who, timed, missed, services)
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn finish<Dependency: TimingSources + Journal>(self) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| self.finish_with(services)
  }

  fn finish_with(mut self, services: &mut (impl TimingSources + Journal)) -> Result<(), Never> {
    let Ok(()) = self.end_input_turn();
    let Ok(now) = services.monotonic();

    let up = match self.since.zip(now) {
      Some((since, observed)) => observed.within_limits_subtract(since),
      None => Duration::ZERO,
    };
    let Ok(slowest_paint) = microseconds(self.slowest_paint);
    let Ok(slowest) = microseconds(self.slowest);
    let Ok(slowest_response) = microseconds(self.slowest_response);
    let Ok(response) = microseconds(self.response_time);
    let Ok(handling) = microseconds(self.handling_time);
    let Ok(painting) = microseconds(self.painting_time);
    let Ok(compositing) = microseconds(self.compositing_time);
    let Ok(slowest_feedback) = fitted::<_, u64>(self.feedback.slowest.as_nanos());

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
        (
          "input_feedback_commits".to_string(),
          Value::Count(self.feedback.commits),
        ),
        (
          "input_feedback_over_1_ms".to_string(),
          Value::Count(self.feedback.over_budget),
        ),
        (
          "slowest_input_feedback_ns".to_string(),
          Value::Count(slowest_feedback),
        ),
        ("responses".to_string(), Value::Count(self.responses)),
        ("total_response_us".to_string(), Value::Count(response)),
        ("total_handling_us".to_string(), Value::Count(handling)),
        ("total_painting_us".to_string(), Value::Count(painting)),
        (
          "total_compositing_us".to_string(),
          Value::Count(compositing),
        ),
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

#[derive(Clone, Copy)]
struct Interaction {
  input: Duration,
  committed: Duration,
  presented: Duration,
  timed: Timed,
}

impl Interaction {
  fn record(
    self,
    who: &str,
    response: Duration,
    handling: Duration,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    let Self {
      input,
      committed,
      presented,
      timed,
    } = self;
    let Ok(context) = crate::observation::at_time(Some(presented)).run(services);
    let Ok(input_at) = fitted::<_, u64>(input.as_nanos());
    let Ok(committed_at) = fitted::<_, u64>(committed.as_nanos());
    let Ok(refresh) = microseconds(timed.refresh);
    let mut notes = context.notes;
    notes.extend([
      ("input_monotonic_ns".to_owned(), Value::Count(input_at)),
      ("commit_monotonic_ns".to_owned(), Value::Count(committed_at)),
      ("refresh_microseconds".to_owned(), Value::Count(refresh)),
    ]);
    written_down(Record {
      who: who.to_owned(),
      what: "interaction".to_owned(),
      waited: response,
      marks: vec![
        ("handling".to_owned(), handling),
        ("painting".to_owned(), timed.painted),
        ("compositing".to_owned(), timed.composited),
      ],
      notes,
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
    .within_limits_subtract(started)
    .within_limits_subtract(timed.painted);
  let feedback = arrived.map_or(Duration::ZERO, |now| now.within_limits_subtract(presented));
  let Ok(context) = crate::observation::at_time(Some(presented)).run(services);
  let mut notes = context.notes;
  let Ok(started_ns) = fitted::<_, u64>(started.as_nanos());
  let Ok(committed_ns) = fitted::<_, u64>(committed.as_nanos());
  notes.push(("surface_monotonic_ns".to_owned(), Value::Count(started_ns)));
  notes.push(("commit_monotonic_ns".to_owned(), Value::Count(committed_ns)));
  notes.push(("refresh_microseconds".to_owned(), Value::Count(refresh)));

  written_down(Record {
    who: who.to_string(),
    what: FIRST_PRESENTATION.to_owned(),
    waited: presented.within_limits_subtract(started),
    marks: vec![
      ("preparing".to_owned(), preparing),
      ("painting".to_owned(), timed.painted),
      ("compositing".to_owned(), timed.composited),
      ("feedback".to_owned(), feedback),
    ],
    notes,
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
    waited: timed.painted.within_limits_add(timed.composited),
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
  let refresh = match timed.refresh {
    Duration::ZERO => FELT,
    measured => measured,
  };
  let took = timed.painted.within_limits_add(timed.composited);

  let refreshes = match took.as_nanos().checked_div(refresh.as_nanos()) {
    Some(refreshes) => refreshes,
    None => 0,
  };

  fitted::<u128, u64>(refreshes.within_limits_subtract(1))
}

#[cfg(kani)]
#[path = "../proofs/feedback_budget.rs"]
mod proofs;

#[cfg(test)]
mod tests {
  use super::*;
  use crate::LocalTiming;

  #[test]
  fn a_deadline_miss_cannot_wrap_the_reported_count() {
    let mut count = u64::MAX;
    let Ok(()) = record_missed_deadline(&mut count);
    assert_eq!(count, u64::MAX);
  }

  const AT_144: Duration = Duration::from_nanos(6_944_444);

  #[test]
  fn the_monotonic_clock_is_the_number_the_kernel_gives_it() {
    assert_eq!(
      i64::from(MONOTONIC),
      console_operating_system_wall_clock_local::measurements::MONOTONIC_ID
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
    assert_eq!(frames.response_time, Duration::from_millis(113));
    assert_eq!(frames.handling_time, Duration::from_millis(60));
    assert_eq!(frames.painting_time, Duration::from_millis(20));
    assert_eq!(frames.compositing_time, Duration::from_millis(33));
    assert_eq!(frames.slowest_response, Duration::from_millis(63));
  }

  #[test]
  fn feedback_budget_counts_the_first_commit_even_without_presentation() {
    let Ok(mut frames) = Frames::shown_at("test-panel", None);
    let painting = Painting(Some(Duration::from_micros(500)));
    let late = INPUT_FEEDBACK_BUDGET.within_limits_add(Duration::from_nanos(1));

    for at in [INPUT_FEEDBACK_BUDGET, late] {
      frames.input = Some(Duration::ZERO);
      let Ok(first) = frames.committed_at(painting, Buffer::Released, Some(at));
      let Ok(repeated) = frames.committed_at(painting, Buffer::Released, Some(at));
      assert_eq!(first.and_then(|frame| frame.input), Some(Duration::ZERO));
      assert_eq!(repeated.and_then(|frame| frame.input), None);
    }

    assert_eq!(frames.feedback.commits, 2);
    assert_eq!(frames.feedback.over_budget, 1);
    assert_eq!(frames.feedback.slowest, late);
  }

  #[test]
  fn dismissing_a_panel_counts_input_feedback_without_adding_a_frame() {
    let Ok(mut frames) = Frames::shown_at("test-panel", None);
    let Ok(()) = LocalTiming::run(frames.handled_input());
    let Ok(()) = LocalTiming::run(frames.dismissed());
    let Ok(()) = LocalTiming::run(frames.dismissed());
    let Ok(()) = frames.end_input_turn();

    assert_eq!(frames.feedback.commits, 1);
    assert_eq!(frames.frames, 0);
    assert_eq!(frames.without_frame, 0);
  }
}
