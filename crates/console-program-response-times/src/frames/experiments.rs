use super::*;
use crate::{LocalTiming, line, observation::number};
use console_core_time::MonotonicClock;
use std::io;
use std::path::Path;

#[derive(Default)]
pub(super) struct Capture {
  at: Duration,
  entries: Vec<line::Entry>,
}

impl MonotonicClock for Capture {
  type Instant = crate::Instant;

  fn now(&self) -> Result<Self::Instant, Never> {
    LocalTiming.now()
  }
}

impl TimingSources for Capture {
  fn read_text(&mut self, _: &Path) -> io::Result<String> {
    Ok("1".to_owned())
  }

  fn unix_seconds(&mut self) -> Result<u64, Never> {
    Ok(1)
  }

  fn since_boot(&mut self) -> Result<Option<Duration>, Never> {
    Ok(Some(self.at))
  }

  fn ticks_per_second(&mut self) -> Result<u64, Never> {
    Ok(100)
  }

  fn monotonic(&mut self) -> Result<Option<Duration>, Never> {
    Ok(Some(self.at))
  }

  fn environment(&mut self, _: &str) -> Result<Option<String>, Never> {
    Ok(None)
  }
}

impl Journal for Capture {
  fn append(&mut self, said: &str) -> Result<(), Never> {
    let Ok(entry) = line::read(said);
    self.entries.extend(entry);
    Ok(())
  }

  fn flush(&mut self) -> Result<(), Never> {
    Ok(())
  }
}

fn commit(frames: &mut Frames, ns: u64) -> io::Result<Committed> {
  let at = Duration::from_nanos(ns);
  let Ok(frame) = frames.committed_at(Painting(Some(at)), Buffer::Released, Some(at));
  frame.ok_or_else(|| io::Error::other("no frame"))
}

fn shown(ns: u64) -> Result<Presented, Never> {
  Ok(Presented {
    clock: MONOTONIC,
    at: Duration::from_nanos(ns),
    refresh: Duration::from_millis(8),
  })
}

#[test]
fn all_valid_presentations_contribute_once_even_without_input() -> io::Result<()> {
  let mut capture = Capture::default();
  let Ok(mut frames) = Frames::shown_at("test", None);

  for (start, submitted, end_ns) in [(0, 1, 3_000_000), (4, 5, 20_000_000)] {
    let paint = Painting(Some(Duration::from_millis(start)));
    let at = Duration::from_millis(submitted);
    let Ok(commit) = frames.committed_at(paint, Buffer::Released, Some(at));
    let Ok(presentation) = shown(end_ns);
    let frame = commit.ok_or_else(|| io::Error::other("missing commit"))?;
    let Ok(()) = frames.presented(frame, presentation).run(&mut capture);
  }

  let discarded = commit(&mut frames, 21_000_000)?;
  let Ok(()) = frames.discarded(discarded);
  let invalid = commit(&mut frames, 22_000_000)?;
  let Ok(reversed) = shown(21_000_000);
  let Ok(()) = frames.presented(invalid, reversed).run(&mut capture);
  let Ok(()) = frames.finish().run(&mut capture);
  assert_eq!(capture.entries.len(), 2);
  assert_eq!(
    capture.entries.first().map(|entry| entry.what.as_str()),
    Some("frame")
  );
  let summary = capture
    .entries
    .last()
    .ok_or_else(|| io::Error::other("missing summary"))?;
  assert_eq!(number(summary, "timed_frames"), Ok(Some(2)));
  assert_eq!(number(summary, "frame_paint_us"), Ok(Some(2_000)));
  assert_eq!(
    number(summary, "frame_commit_to_present_us"),
    Ok(Some(17_000))
  );
  assert_eq!(number(summary, "responses"), Ok(Some(0)));
  Ok(())
}

#[test]
fn explicit_boundaries_keep_short_phases_and_exclude_reporting_time() -> io::Result<()> {
  let mut capture = Capture::default();
  let Ok(end) = capture.now();
  let start = end
    .checked_sub(Duration::from_micros(47))
    .ok_or_else(|| io::Error::other("clock"))?;
  let middle = end
    .checked_sub(Duration::from_micros(29))
    .ok_or_else(|| io::Error::other("clock"))?;
  let Ok(mut waiting) = crate::Waiting::at(
    crate::Wait {
      who: "test",
      what: "save",
    },
    start,
  );
  let Ok(()) = waiting.mark_at("lock", middle);
  let Ok(()) = waiting.mark_at("write", end);
  let Ok(()) = waiting.finish_at(end).run(&mut capture);
  let saved = capture
    .entries
    .first()
    .ok_or_else(|| io::Error::other("missing wait"))?;
  assert_eq!(saved.waited, Duration::from_micros(47));
  assert_eq!(
    saved.marks,
    [
      ("lock".to_owned(), Duration::from_micros(18)),
      ("write".to_owned(), Duration::from_micros(29)),
    ]
  );
  Ok(())
}

#[test]
fn fast_input_is_retained_and_the_budget_ends_at_presentation() -> io::Result<()> {
  let mut capture = Capture::default();
  let Ok(mut frames) = Frames::shown_at("test", None);

  for end in [1_000_000, 1_000_001] {
    let Ok(()) = frames.received_at(Duration::ZERO);
    let Ok(()) = frames.received_at(Duration::from_nanos(10));
    let Ok(()) = frames.handled_input_at(Some(Duration::from_micros(300)));
    let frame = commit(&mut frames, 500_000)?;
    let Ok(presentation) = shown(end);
    let Ok(()) = frames.presented(frame, presentation).run(&mut capture);
  }

  assert_eq!(
    (
      frames.responses,
      frames.over_presentation,
      frames.feedback.over_budget
    ),
    (2, 1, 0)
  );
  assert_eq!(capture.entries.len(), 2);
  let Ok(summary) = crate::interaction::summarize(&capture.entries);
  let Ok(text) = summary.report(None);
  assert_eq!(
    text
      .match_indices("input-present  2  1  0  1000.000  -  -  1000.001  Missed")
      .count(),
    1
  );
  assert_eq!(
    text
      .match_indices("input-dispatch  2  0  0  300.000")
      .count(),
    1
  );
  assert_eq!(
    text
      .match_indices("dispatch-commit  2  0  0  200.000")
      .count(),
    1
  );
  Ok(())
}

#[test]
fn preview_and_targets_must_both_be_ready_and_can_arrive_in_either_order() -> io::Result<()> {
  verify_ready(600_000)?;
  verify_ready(2_000_000)
}

fn verify_ready(ready: u64) -> io::Result<()> {
  let mut capture = Capture {
    at: Duration::from_nanos(ready),
    ..Capture::default()
  };
  let Ok(mut frames) = Frames::shown_at("test", Some(Duration::from_nanos(200_000)));
  let Ok(()) = frames.opening(Launch {
    pressed: Duration::ZERO,
    accepted: Duration::from_nanos(100_000),
  });
  let frame = commit(&mut frames, 500_000)?;

  match ready {
    0..=999_999 => {
      let Ok(()) = frames.targets_ready().run(&mut capture);
      assert_eq!(capture.entries.len(), 0);
    }
    1_000_000.. => {}
  }

  let Ok(presentation) = shown(1_000_000);
  let Ok(()) = frames.presented(frame, presentation).run(&mut capture);
  let Ok(()) = frames.targets_ready().run(&mut capture);
  let Ok(()) = frames.targets_ready().run(&mut capture);

  let (first, complete) = match capture.entries.as_slice() {
    [first, complete] => (first, complete),
    _ => return Err(io::Error::other("expected two records")),
  };

  assert_eq!(first.what, FIRST_PRESENTATION);
  assert_eq!(first.waited, Duration::from_micros(800));
  assert_eq!(number(first, "press_monotonic_ns"), Ok(Some(0)));
  assert_eq!(complete.what, "panel ready");
  assert_eq!(
    number(complete, "monotonic_ns"),
    Ok(Some(ready.max(1_000_000)))
  );
  assert_eq!(frames.opening, None);

  Ok(())
}

#[test]
fn discarded_reversed_and_previous_surface_frames_cannot_pass() -> io::Result<()> {
  let mut capture = Capture {
    at: Duration::from_nanos(50),
    ..Capture::default()
  };
  let Ok(mut frames) = Frames::shown_at("test", Some(Duration::from_nanos(10)));
  let Ok(()) = frames.opening(Launch {
    pressed: Duration::ZERO,
    accepted: Duration::from_nanos(5),
  });
  let stale = commit(&mut frames, 1)?;
  let Ok(presentation) = shown(30);
  let Ok(()) = frames.presented(stale, presentation).run(&mut capture);
  let Ok(()) = frames.handled_input_at(Some(Duration::from_nanos(15)));
  let discarded = commit(&mut frames, 20)?;
  let Ok(()) = frames.discarded(discarded);
  let Ok(()) = frames.targets_ready().run(&mut capture);
  let bad = commit(&mut frames, 40)?;
  let Ok(bad_time) = shown(39);
  let Ok(()) = frames.presented(bad, bad_time).run(&mut capture);
  assert_eq!(capture.entries.len(), 0);
  assert_eq!(
    (frames.discarded_responses, frames.invalid, frames.responses),
    (1, 1, 0)
  );
  let good = commit(&mut frames, 60)?;
  let Ok(good_time) = shown(70);
  let Ok(()) = frames.presented(good, good_time).run(&mut capture);
  assert_eq!(frames.opening, None);
  Ok(())
}

#[test]
fn old_exception_only_logs_do_not_enter_the_distribution() -> io::Result<()> {
  let Ok(old) = line::read(
    r#"{"who":"test","what":"interaction","at":1,"waited":51,"with":{"input_monotonic_ns":0,"monotonic_ns":51000000}}"#,
  );
  let entry = old.ok_or_else(|| io::Error::other("old record"))?;
  let Ok(report) = crate::interaction::summarize(&[entry]);
  let Ok(text) = report.report(None);
  assert_eq!(text.match_indices("No timed presentations").count(), 1);
  Ok(())
}

#[test]
fn queued_surface_names_preserve_utf8_at_the_inline_boundary() {
  for name in [
    "",
    "bar",
    "🎮".repeat(12).as_str(),
    "🎮".repeat(13).as_str(),
  ] {
    let Ok(captured) = SurfaceName::capture(name);
    assert_eq!(captured.text(), Ok(name));
  }
}
