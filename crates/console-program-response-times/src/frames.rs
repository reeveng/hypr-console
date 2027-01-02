//! How evenly a surface kept up with the screen it is drawn on.
//!
//! An opening is one wait with a start and an end, and `Waiting` is that. A
//! surface that is up is a run of frames, and what a person notices about it is
//! not how long any one of them took but the one that came a refresh late: a
//! list that stepped twice and was drawn once, a card that tore on the way in.
//! So this counts every frame a surface commits and records the first frame,
//! every measured input response, each late frame and a summary on close.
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
//! surface dismissal in its turn. A separate 1 ms goal covers receipt through
//! compositor presentation. The writer attaches system context and formats
//! each sample after the presentation callback has collected its timestamps.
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

use crate::Launch;
use crate::line::Value;
use crate::writing::{Delivery, Journal};
use crate::{Effect, FELT, Record, TimingSources, written_down};

const MONOTONIC: u32 = 1;
pub const RESPONSE_BUDGET: Duration = Duration::from_millis(50);
pub use console_core_interaction_measurements::{
  BudgetOutcome, EndToEndFeedback, FeedbackTimestamps, INPUT_FEEDBACK_BUDGET,
};
pub const FIRST_PRESENTATION: &str = "first presentation";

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
  received: Option<Duration>,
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
enum SurfaceName {
  Inline { bytes: [u8; 48], used: u64 },
  Long(String),
}

impl SurfaceName {
  fn capture(name: &str) -> Result<Self, Never> {
    let mut bytes = [0; 48];

    match bytes.get_mut(..name.len()) {
      Some(target) => {
        for (byte, value) in target.iter_mut().zip(name.bytes()) {
          *byte = value;
        }

        let Ok(used) = console_core_number_conversion::fixed_index(name.len());
        Ok(Self::Inline { bytes, used })
      }
      None => Ok(Self::Long(name.to_owned())),
    }
  }

  fn text(&self) -> Result<&str, Never> {
    match self {
      Self::Long(name) => Ok(name),
      Self::Inline { bytes, used } => {
        let Ok(end) = console_core_number_conversion::index(*used);
        let text = match std::str::from_utf8(bytes) {
          Ok(text) => text,
          Err(_invalid_name) => return Ok("unknown surface"),
        };
        Ok(text.get(..end).map_or("unknown surface", |part| part))
      }
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frames {
  who: SurfaceName,
  opening: Option<Opening>,
  last_commit: Option<Duration>,
  last_presented: Option<(Duration, Duration)>,
  lost: u64,
  invalid: u64,
  missed_refreshes: u64,
  late_run: u64,
  longest_late_run: u64,
  over_presentation: u64,
  since: Option<Duration>,
  frames: u64,
  presented: u64,
  presented_paint: Duration,
  presented_wait: Duration,
  late: u64,
  discarded: u64,
  held: u64,
  slowest_paint: Duration,
  slowest: Duration,
  input: Option<Duration>,
  received: Option<Duration>,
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
    let Ok(surface) = SurfaceName::capture(who);
    Ok(Frames {
      who: surface,
      opening: None,
      last_commit: None,
      last_presented: None,
      lost: 0,
      invalid: 0,
      missed_refreshes: 0,
      late_run: 0,
      longest_late_run: 0,
      over_presentation: 0,
      since,
      frames: 0,
      presented: 0,
      presented_paint: Duration::ZERO,
      presented_wait: Duration::ZERO,
      late: 0,
      discarded: 0,
      held: 0,
      slowest_paint: Duration::ZERO,
      slowest: Duration::ZERO,
      input: None,
      received: None,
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

  pub fn pending_input(&self) -> Result<Option<Duration>, Never> {
    Ok(match (self.received, self.input) {
      (Some(received), Some(dispatched)) => Some(received.min(dispatched)),
      (Some(at), None) | (None, Some(at)) => Some(at),
      (None, None) => None,
    })
  }

  #[doc = "A turn may drain several queues. Preserve the earliest receipt across them."]
  pub fn received_at(&mut self, received: Duration) -> Result<(), Never> {
    self.received = Some(match self.received {
      Some(earlier) => earlier.min(received),
      None => received,
    });
    Ok(())
  }

  pub fn opening(&mut self, launch: Launch) -> Result<(), Never> {
    self.opening = Some(Opening {
      launch,
      readiness: Readiness::Building,
    });
    Ok(())
  }

  #[doc = "After installing the first complete view and its input targets."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn targets_ready<Dependency: TimingSources + Journal>(
    &mut self,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      let (readiness, commit) = match (&mut self.opening, self.last_commit) {
        (
          Some(Opening {
            readiness: phase @ Readiness::Building,
            ..
          }),
          Some(commit),
        ) => (phase, commit),
        (None, Some(_) | None)
        | (Some(_), None)
        | (
          Some(Opening {
            readiness: Readiness::Waiting { .. },
            ..
          }),
          Some(_),
        ) => return Ok(()),
      };
      let Ok(now) = services.monotonic();

      match now {
        Some(at) => {
          *readiness = Readiness::Waiting { commit, at };
          self.note_ready(services)
        }
        None => Ok(()),
      }
    }
  }

  fn note_ready(&mut self, services: &mut (impl TimingSources + Journal)) -> Result<(), Never> {
    let (launch, commit, at, submitted, presented) = match (self.opening, self.last_presented) {
      (
        Some(Opening {
          launch,
          readiness: Readiness::Waiting { commit, at },
        }),
        Some((submitted, presented)),
      ) => (launch, commit, at, submitted, presented),
      (None, Some(_) | None)
      | (Some(_), None)
      | (
        Some(Opening {
          readiness: Readiness::Building,
          ..
        }),
        Some(_),
      ) => return Ok(()),
    };

    match (
      checked_in(submitted, commit.max(launch.accepted)..),
      checked_in(commit, ..=at),
    ) {
      (Ok(_), Ok(_)) => {
        self.opening = None;
        self.emit(
          Observation::Ready {
            launch,
            submitted,
            presented,
            at,
          },
          services,
        )
      }
      (Err(OutsideRange(_)), Ok(_) | Err(OutsideRange(_))) | (Ok(_), Err(OutsideRange(_))) => {
        Ok(())
      }
    }
  }

  fn emit(
    &mut self,
    observed: Observation,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    let Ok(result) = services.frame(FrameRecord {
      who: self.who.clone(),
      observed,
    });

    match result {
      Delivery::Lost => {
        self.lost = self.lost.within_limits_add(1);
      }
      Delivery::Accepted => {}
    }

    Ok(())
  }

  pub fn handled_input_at(&mut self, now: Option<Duration>) -> Result<(), Never> {
    self.input = match self.input {
      Some(held) => Some(held),
      None => now,
    };

    Ok(())
  }

  pub fn end_input_turn(&mut self) -> Result<(), Never> {
    self.received = None;

    self.without_frame = self
      .without_frame
      .within_limits_add(self.input.take().map_or(0, |_| 1));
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
    self.received = None;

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
        let received = self.received;
        let Ok(input) = self.feedback_at(at);

        self.last_commit = Some(at);
        Some(Committed {
          painted,
          at,
          input,
          received,
        })
      }
      None => None,
    })
  }

  pub fn discarded(&mut self, committed: Committed) -> Result<(), Never> {
    match checked_in(Some(committed.at), self.since..) {
      Err(OutsideRange(_)) => return Ok(()),
      Ok(_) => {}
    }

    self.discarded = self.discarded.within_limits_add(1);

    self.discarded_responses = self
      .discarded_responses
      .within_limits_add(committed.input.map_or(0, |_| 1));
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
    match checked_in(Some(committed.at), self.since..) {
      Err(OutsideRange(_)) => return Ok(()),
      Ok(_) => {}
    }

    self.presented = self.presented.within_limits_add(1);

    let earliest = committed.input.map_or(Duration::ZERO, |at| at);

    match (
      presented.clock,
      checked_in(committed.at, earliest..=presented.at),
    ) {
      (MONOTONIC, Ok(_)) => {}
      (_, Err(OutsideRange(_))) | (_, Ok(_)) => {
        self.invalid = self.invalid.within_limits_add(1);

        return Ok(());
      }
    }

    self.timed_frame(committed, presented, services)
  }

  fn timed_frame(
    &mut self,
    committed: Committed,
    presented: Presented,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    let timed = Timed {
      painted: committed.painted,
      composited: presented.at.within_limits_subtract(committed.at),
      refresh: presented.refresh,
    };
    let took = timed.painted.within_limits_add(timed.composited);
    self.presented_paint = self.presented_paint.within_limits_add(timed.painted);
    self.presented_wait = self.presented_wait.within_limits_add(timed.composited);

    let Ok(()) = self.note_first(committed, presented, timed, services);
    self.last_presented = Some((committed.at, presented.at));
    let Ok(()) = self.note_ready(services);
    self.slowest = self.slowest.max(took);

    match committed.input {
      Some(input) => {
        let interaction = Interaction {
          dispatched: input,
          input: match committed.received {
            Some(at) => at.min(input),
            None => input,
          },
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
    &mut self,
    committed: Committed,
    presented: Presented,
    timed: Timed,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    let started = match (self.presented, self.since) {
      (1, Some(start)) => start,
      _ => return Ok(()),
    };
    let Ok(arrived) = services.monotonic();
    let feedback = arrived.map_or(Duration::ZERO, |now| {
      now.within_limits_subtract(presented.at)
    });
    let launch = self.opening.map(|opening| opening.launch);

    self.emit(
      Observation::First {
        started,
        committed: committed.at,
        timed,
        presented: presented.at,
        launch,
        feedback,
      },
      services,
    )
  }

  fn responded(
    &mut self,
    interaction: Interaction,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    let Interaction {
      dispatched: _,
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
      Ok(_) => {}
      Err(OutsideRange(_)) => {
        let Ok(()) = record_missed_deadline(&mut self.over_budget);
      }
    }

    match checked_in(response, ..=INPUT_FEEDBACK_BUDGET) {
      Ok(_) => {}
      Err(OutsideRange(_)) => {
        let Ok(()) = record_missed_deadline(&mut self.over_presentation);
      }
    }

    self.emit(
      Observation::Response {
        interaction,
        handling,
        response,
      },
      services,
    )
  }

  fn note_lateness(
    &mut self,
    timed: Timed,
    services: &mut (impl TimingSources + Journal),
  ) -> Result<(), Never> {
    let Ok(missed) = missed(timed);

    match missed {
      0 => {
        self.late_run = 0;
        Ok(())
      }
      _ => {
        self.missed_refreshes = self.missed_refreshes.within_limits_add(missed);
        self.late_run = self.late_run.within_limits_add(1);
        self.longest_late_run = self.longest_late_run.max(self.late_run);
        self.late = self.late.within_limits_add(1);

        self.emit(Observation::Late { timed, missed }, services)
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
    let Ok(mut notes) = self.frame_notes();
    let Ok(responses) = self.response_notes();
    notes.extend(responses);
    let Ok(who) = self.who.text();
    written_down(Record {
      who: who.to_string(),
      what: "shown".to_string(),
      waited: up,
      marks: Vec::new(),
      notes,
    })
    .run(services)
  }

  fn frame_notes(&self) -> Result<Vec<(String, Value)>, Never> {
    let Ok(paint) = microseconds(self.presented_paint);
    let Ok(wait) = microseconds(self.presented_wait);
    let timed = self.presented.within_limits_subtract(self.invalid);
    Ok(vec![
      ("frames".to_string(), Value::Count(self.frames)),
      ("timed_frames".to_string(), Value::Count(timed)),
      ("frame_paint_us".to_string(), Value::Count(paint)),
      ("frame_commit_to_present_us".to_string(), Value::Count(wait)),
      ("late".to_string(), Value::Count(self.late)),
      (
        "missed_refreshes".to_string(),
        Value::Count(self.missed_refreshes),
      ),
      (
        "longest_late_run".to_string(),
        Value::Count(self.longest_late_run),
      ),
      (
        "presentation_over_1_ms".to_string(),
        Value::Count(self.over_presentation),
      ),
      ("lost_frame_records".to_string(), Value::Count(self.lost)),
      (
        "invalid_presentations".to_string(),
        Value::Count(self.invalid),
      ),
      (
        "unresolved_frames".to_string(),
        Value::Count(
          self
            .frames
            .within_limits_subtract(self.presented)
            .within_limits_subtract(self.discarded),
        ),
      ),
      (
        "unfinished_openings".to_string(),
        Value::Count(self.opening.map_or(0, |_| 1)),
      ),
      ("discarded".to_string(), Value::Count(self.discarded)),
      ("held".to_string(), Value::Count(self.held)),
    ])
  }

  fn response_notes(&self) -> Result<Vec<(String, Value)>, Never> {
    let Ok(slowest_paint) = microseconds(self.slowest_paint);
    let Ok(slowest) = microseconds(self.slowest);
    let Ok(slowest_response) = microseconds(self.slowest_response);
    let Ok(response) = microseconds(self.response_time);
    let Ok(handling) = microseconds(self.handling_time);
    let Ok(painting) = microseconds(self.painting_time);
    let Ok(compositing) = microseconds(self.compositing_time);
    let Ok(slowest_feedback) = fitted::<_, u64>(self.feedback.slowest.as_nanos());

    Ok(vec![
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
    ])
  }
}

#[derive(Clone, Copy)]
struct Interaction {
  input: Duration,
  dispatched: Duration,
  committed: Duration,
  presented: Duration,
  timed: Timed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Opening {
  launch: Launch,
  readiness: Readiness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readiness {
  Building,
  Waiting { commit: Duration, at: Duration },
}

pub struct FrameRecord {
  who: SurfaceName,
  observed: Observation,
}

enum Observation {
  First {
    started: Duration,
    committed: Duration,
    timed: Timed,
    presented: Duration,
    launch: Option<Launch>,
    feedback: Duration,
  },
  Response {
    interaction: Interaction,
    handling: Duration,
    response: Duration,
  },
  Ready {
    launch: Launch,
    submitted: Duration,
    presented: Duration,
    at: Duration,
  },
  Late {
    timed: Timed,
    missed: u64,
  },
}

impl FrameRecord {
  pub(crate) fn serialize(self, services: &mut impl TimingSources) -> Result<String, Never> {
    let Ok(who) = self.who.text();
    let Ok(record) = match self.observed {
      Observation::First {
        started,
        committed,
        timed,
        presented,
        launch,
        feedback,
      } => first_presentation(
        who,
        (started, committed, presented),
        timed,
        (launch, feedback),
        services,
      ),
      Observation::Response {
        interaction,
        response,
        handling,
      } => interaction.record(who, response, handling, services),
      Observation::Late { timed, missed } => late(who, timed, missed),
      Observation::Ready {
        launch,
        submitted,
        presented,
        at,
      } => {
        let ready = at.max(presented);
        let Ok(context) = crate::observation::at_time(Some(ready)).run(services);
        let mut notes = context.notes;
        let Ok(()) = launch.annotate(&mut notes);
        let Ok(commit) = fitted::<_, u64>(submitted.as_nanos());
        let Ok(shown) = fitted::<_, u64>(presented.as_nanos());
        let Ok(targets) = fitted::<_, u64>(at.as_nanos());
        notes.extend([
          ("commit_monotonic_ns".to_owned(), Value::Count(commit)),
          ("presented_monotonic_ns".to_owned(), Value::Count(shown)),
          ("targets_monotonic_ns".to_owned(), Value::Count(targets)),
        ]);
        Ok(Record {
          who: who.to_string(),
          what: "panel ready".to_string(),
          waited: ready.within_limits_subtract(launch.pressed),
          marks: Vec::new(),
          notes,
        })
      }
    };
    crate::serialize_record(record, services)
  }
}

impl Interaction {
  fn record(
    self,
    who: &str,
    response: Duration,
    handling: Duration,
    services: &mut impl TimingSources,
  ) -> Result<Record, Never> {
    let Self {
      dispatched,
      input,
      committed,
      presented,
      timed,
    } = self;
    let Ok(context) = crate::observation::at_time(Some(presented)).run(services);
    let Ok(dispatch) = fitted::<_, u64>(dispatched.as_nanos());
    let Ok(input_at) = fitted::<_, u64>(input.as_nanos());
    let Ok(committed_at) = fitted::<_, u64>(committed.as_nanos());
    let Ok(refresh) = microseconds(timed.refresh);
    let mut notes = context.notes;
    let Ok(paint) = fitted::<_, u64>(timed.painted.as_nanos());
    notes.extend([
      ("painting_ns".to_owned(), Value::Count(paint)),
      ("dispatch_monotonic_ns".to_owned(), Value::Count(dispatch)),
      ("input_monotonic_ns".to_owned(), Value::Count(input_at)),
      ("commit_monotonic_ns".to_owned(), Value::Count(committed_at)),
      ("refresh_microseconds".to_owned(), Value::Count(refresh)),
    ]);
    Ok(Record {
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
  }
}

fn annotate_launch(
  notes: &mut Vec<(String, Value)>,
  launch: Option<Launch>,
  committed: Duration,
) -> Result<(), Never> {
  let stamp = match launch {
    Some(stamp) => stamp,
    None => return Ok(()),
  };

  match checked_in(stamp.accepted, ..=committed) {
    Ok(_) => stamp.annotate(notes),
    Err(OutsideRange(_)) => Ok(()),
  }
}

fn first_presentation(
  who: &str,
  (started, committed, presented): (Duration, Duration, Duration),
  timed: Timed,
  (launch, feedback): (Option<Launch>, Duration),
  services: &mut impl TimingSources,
) -> Result<Record, Never> {
  let Ok(refresh) = microseconds(timed.refresh);
  let preparing = committed
    .within_limits_subtract(started)
    .within_limits_subtract(timed.painted);

  let Ok(context) = crate::observation::at_time(Some(presented)).run(services);
  let mut notes = context.notes;

  let Ok(()) = annotate_launch(&mut notes, launch, committed);

  let Ok(paint) = fitted::<_, u64>(timed.painted.as_nanos());
  notes.push(("painting_ns".to_owned(), Value::Count(paint)));
  let Ok(started_ns) = fitted::<_, u64>(started.as_nanos());
  let Ok(committed_ns) = fitted::<_, u64>(committed.as_nanos());
  notes.push(("surface_monotonic_ns".to_owned(), Value::Count(started_ns)));
  notes.push(("commit_monotonic_ns".to_owned(), Value::Count(committed_ns)));
  notes.push(("refresh_microseconds".to_owned(), Value::Count(refresh)));

  Ok(Record {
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
}

fn late(who: &str, timed: Timed, missed: u64) -> Result<Record, Never> {
  let Ok(refresh) = microseconds(timed.refresh);

  Ok(Record {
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
    let Ok(mut frames) = Frames::shown_at("a-panel", Some(Duration::ZERO));
    let committed = Committed {
      received: None,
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
    assert_eq!(frames.invalid, 1);
  }

  #[test]
  fn input_budget_includes_handling_and_presentation() {
    let Ok(mut frames) = Frames::shown_at("test-panel", Some(Duration::ZERO));
    let committed = Committed {
      received: None,
      painted: Duration::from_millis(10),
      at: Duration::from_millis(40),
      input: Some(Duration::ZERO),
    };
    let at_budget = Presented {
      clock: MONOTONIC,
      at: RESPONSE_BUDGET,
      refresh: AT_144,
    };
    let mut capture = super::experiments::Capture::default();
    let Ok(()) = frames.presented(committed, at_budget).run(&mut capture);
    assert_eq!((frames.responses, frames.over_budget), (1, 0));

    let late = Presented {
      at: Duration::from_millis(63),
      ..at_budget
    };
    let Ok(()) = frames.presented(committed, late).run(&mut capture);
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

#[cfg(test)]
mod experiments;
