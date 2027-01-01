//! Check resident rows against the materialized list and measure each source
//! separately so the full-list fixture cannot inflate its peak memory.
use super::benchmarks::wrapped_album;
use super::*;
use crate::surface::rows::window::{Cached, Content, Geometry, Indexed, Repeated};
use std::num::NonZeroU8;

const MILLION: u64 = 1_000_000;
const MINIMUM: Policy = Policy {
  pitch: fitting::ROW,
  overscan: 0,
};

#[test]
fn indexed_rows_match_the_same_materialized_window() -> Result<(), Failure> {
  let mut expected = album_panel()?;
  let Ok(rows) = wrapped_albums(160);
  let Ok(()) = expected.install_rows(rows);
  let empty = album_panel()?;
  let Ok(mut actual) = Indexed::new(empty, 160, wrapped_album);
  let Ok(marks) = surface::measure_marks();
  let wearing = sample_palette()?;

  for width in [640, 320, 640] {
    let card = Card { width, ..PANEL };

    for at in [0, 1, 80, 81, 79, 159, 158, 16, 0] {
      let anchor = Anchor { at, offset: 0 };
      let Ok(()) = MINIMUM.prepare(&mut expected, &card, marks, anchor);
      let Ok(()) = actual.prepare(&card, marks, anchor);
      let Ok(state) = actual.state();
      let Ok(reference) = drawn(&expected, &card, &wearing);
      let Ok(current) = drawn(state, &card, &wearing);
      assert_eq!(current, reference, "row {at} at width {width}");
    }
  }

  Ok(())
}

#[test]
fn a_million_positions_retain_only_window_geometry() -> Result<(), Failure> {
  let empty = album_panel()?;
  let Ok(mut list) = Indexed::new(empty, MILLION, wrapped_album);
  let Ok(marks) = surface::measure_marks();

  for at in [0_u64, 0, 1, 2, 1, 500_000, 999_999] {
    let Ok(()) = list.prepare(&PANEL, marks, Anchor { at, offset: 0 });
    let Ok(state) = list.state();
    assert_eq!(state.rows.capacity(), 0);
    let Ok(range) = exact_range(state);
    assert!(matches!(
      range.end.within_limits_subtract(range.start),
      17..=18
    ));
    let Ok(target) = fitted::<_, u32>(at);
    let _hit = landing(state, &PANEL, Lands::Row(target))?;
  }

  Ok(())
}

#[test]
fn identical_rows_share_storage_but_keep_their_own_targets() -> Result<(), Failure> {
  let mut expected = album_panel()?;
  let mut actual = album_panel()?;
  let Ok(row) = wrapped_album(7);
  let Ok(marks) = surface::measure_marks();
  let Ok(()) = expected.install_rows(vec![row.clone(); 160]);
  let Ok(()) = expected.measure_rows(&PANEL, marks);
  let Ok(()) = Repeated::install(&mut actual, (&PANEL, marks), 160, row, Content::Identical);
  assert_eq!(actual.rows.len(), 1);
  let wearing = sample_palette()?;

  for at in [0, 80, 159] {
    let Ok(layout) = expected.layout();
    let Ok((band, _)) = layout.row(at);
    let Ok(room) = surface::scroll_room(&expected, &PANEL);
    let Ok(y) = surface::clamped_scroll(layout, Viewport { room, y: band.top }, 160);
    expected.scroll = y;
    actual.scroll = y;
    let Ok(reference) = drawn(&expected, &PANEL, &wearing);
    let Ok(view) = drawn(&actual, &PANEL, &wearing);
    assert_eq!(view, reference);
  }

  Ok(())
}

#[test]
fn shared_metrics_draw_the_same_scene_as_independent_measurements() -> Result<(), Failure> {
  let mut expected = album_panel()?;
  let mut generated = album_panel()?;
  let Ok(rows) = wrapped_albums(160);
  let Ok(()) = expected.install_rows(rows);
  let Ok(marks) = surface::measure_marks();
  let Ok(()) = expected.measure_rows(&PANEL, marks);
  let Ok(template) = wrapped_album(0);
  let Ok(()) = Repeated::install(
    &mut generated,
    (&PANEL, marks),
    160,
    template,
    Content::Generated(wrapped_album),
  );
  assert_eq!(generated.rows.capacity(), 0);
  let wearing = sample_palette()?;

  for scroll in [0, 25, 7_525, 10_400] {
    expected.scroll = scroll;
    generated.scroll = scroll;
    let Ok(reference) = drawn(&expected, &PANEL, &wearing);
    let Ok(view) = drawn(&generated, &PANEL, &wearing);
    assert_eq!(view, reference);
  }

  Ok(())
}

#[test]
fn shared_metrics_preserve_distinct_titles_at_each_digit_length() -> Result<(), Failure> {
  let mut panel = album_panel()?;
  let Ok(marks) = surface::measure_marks();
  let Ok(template) = wrapped_album(0);
  let Ok(()) = Repeated::install(
    &mut panel,
    (&PANEL, marks),
    MILLION,
    template,
    Content::Generated(wrapped_album),
  );
  let Ok(layout) = panel.layout();

  for at in [
    0_u64, 9, 10, 99, 100, 999, 1_000, 9_999, 10_000, 99_999, 100_000, 500_000, 999_999,
  ] {
    let Ok(row) = wrapped_album(at);
    let Ok(unit) = RowLayout::measure(std::slice::from_ref(&row), &PANEL, marks);
    let Ok((expected, text)) = unit.row(0);
    let Ok((band, stacked)) = layout.row(at);
    assert_eq!((band.height, stacked), (expected.height, text));
    let Ok(mut content) = layout.contents(&panel.rows, at..at.within_limits_add(1));
    let (_, rendered) = content.next().ok_or("missing generated row")?;
    assert_eq!(rendered.says, row.says);
  }

  Ok(())
}

const TRIO: Geometry = Geometry::Period(NonZeroU8::MIN.saturating_add(2));
const FIXED: Geometry = Geometry::Period(NonZeroU8::MIN);

fn mixed_album(at: u64) -> Result<Row, Never> {
  match at.rem_euclid(3) {
    0 => {
      let Ok(row) = Row::text(&format!("Group {at}"), Aside(""));
      row.with_space_above()
    }
    1 => wrapped_album(at),
    2.. => Row::text(&format!("Track {at}"), Aside("3:20")),
  }
}

fn stacked_album(at: u64) -> Result<Row, Never> {
  match at.rem_euclid(3) {
    0 => {
      let Ok(row) = Row::stacked(Picture::None, &format!("Group {at}"), Aside(""));
      row.with_space_above()
    }
    1 => wrapped_album(at),
    2.. => Row::stacked(Picture::None, &format!("Track {at}"), Aside("3:20")),
  }
}

#[test]
fn periodic_sources_match_full_scenes_including_gaps_and_partial_cycles() -> Result<(), Failure> {
  for count in [0_u64, 1, 2, 160, 161, 162] {
    check_period(count, mixed_album)?;
    check_period(count, stacked_album)?;
  }

  Ok(())
}

fn check_period(count: u64, build: Build) -> Result<(), Failure> {
  let Ok(marks) = surface::measure_marks();
  let wearing = sample_palette()?;
  let mut expected = album_panel()?;
  let Ok(rows) = (0..count).map(build).collect();
  let Ok(()) = expected.install_rows(rows);
  let empty = album_panel()?;
  let Ok(mut list) = Cached::new(empty, count, build, TRIO);

  for width in [640, 320, 640] {
    let card = Card { width, ..PANEL };
    let Ok(()) = expected.measure_rows(&card, marks);
    let Ok(room) = surface::scroll_room(&expected, &card);

    for at in [0, 1, 2, 81, 80, 79, 159, 161, 0] {
      let Ok(full) = expected.layout();
      let anchor = Anchor {
        at: at.min(count.within_limits_subtract(1)),
        offset: 0,
      };
      let Ok((band, _)) = full.row(anchor.at);
      let Ok(scroll) = surface::clamped_scroll(full, Viewport { room, y: band.top }, count);
      expected.scroll = scroll;
      let Ok(actual) = list.prepare(&card, marks, anchor);
      let Ok(reference) = drawn(&expected, &card, &wearing);
      let Ok(current) = drawn(actual, &card, &wearing);
      assert_eq!(current, reference, "row {at} of {count} at width {width}");
    }
  }

  Ok(())
}

#[test]
fn independent_cache_matches_individually_generated_rows() -> Result<(), Failure> {
  let empty = album_panel()?;
  let Ok(mut expected) = Indexed::new(empty, MILLION, mixed_album);
  let panel = album_panel()?;
  let Ok(mut list) = Cached::new(panel, MILLION, mixed_album, Geometry::Independent);
  let Ok(marks) = surface::measure_marks();
  let wearing = sample_palette()?;

  for (width, height) in [(640, 800), (640, 360), (320, 800), (640, 800)] {
    let card = Card {
      width,
      height,
      ..PANEL
    };

    for at in [82, 81, 80, 79, 500_000, 999_999, 80] {
      let anchor = Anchor { at, offset: 0 };
      let Ok(()) = expected.prepare(&card, marks, anchor);
      let Ok(state) = expected.state();
      let Ok(actual) = list.prepare(&card, marks, anchor);
      let Ok(reference) = drawn(state, &card, &wearing);
      let Ok(current) = drawn(actual, &card, &wearing);
      assert_eq!(current, reference, "row {at} at width {width}");
    }
  }

  Ok(())
}

#[test]
fn warm_views_build_nothing_and_one_step_builds_one_row() -> Result<(), Failure> {
  let calls = std::cell::Cell::new(0_u64);
  let counted = |at| {
    calls.set(calls.get().within_limits_add(1));
    wrapped_album(at)
  };
  let Ok(marks) = surface::measure_marks();
  let wearing = sample_palette()?;

  for geometry in [FIXED, Geometry::Independent] {
    let empty = album_panel()?;
    let Ok(mut list) = Cached::new(empty, MILLION, counted, geometry);
    let anchor = Anchor {
      at: 500_000,
      offset: 0,
    };
    let Ok(initial) = list.prepare(&PANEL, marks, anchor);
    let Ok(_first) = drawn(initial, &PANEL, &wearing);
    calls.set(0);

    for (at, expected) in [(500_000, 0), (500_001, 1), (500_000, 1)] {
      let Ok(state) = list.prepare(&PANEL, marks, Anchor { at, offset: 0 });
      let Ok(_scene) = drawn(state, &PANEL, &wearing);
      assert_eq!(calls.replace(0), expected);
    }
  }

  Ok(())
}

#[derive(Clone, Copy, Debug)]
enum Fixture {
  Identical,
  Fixed,
  Variable,
  Cached(Workload),
}

#[derive(Clone, Copy, Debug)]
enum Workload {
  Fixed,
  Variable,
  Mixed,
  Periodic,
  Stacked,
}

enum List {
  Indexed(Indexed),
  Cached(Cached<Build>),
  Shared(State),
}

type Build = fn(u64) -> Result<Row, Never>;

impl Workload {
  fn cached(self) -> Result<(Build, Geometry), Never> {
    Ok(match self {
      Self::Fixed => (wrapped_album, FIXED),
      Self::Stacked => (stacked_album, TRIO),
      Self::Periodic => (mixed_album, TRIO),
      Self::Mixed => (mixed_album, Geometry::Independent),
      Self::Variable => (wrapped_album, Geometry::Independent),
    })
  }
}

impl Fixture {
  fn check_storage(self, bytes: u64) -> Result<(), Never> {
    let limit = match self {
      Self::Variable | Self::Fixed | Self::Identical => 1_024,
      Self::Cached(_) => 13_312,
    };
    assert_ne!(bytes, 0);
    assert_eq!(bytes.min(limit), bytes, "{self:?} retained {bytes} bytes");
    Ok(())
  }

  fn start(self, mut state: State, marks: surface::MeasuredMarks) -> Result<List, Never> {
    let source = match self {
      Self::Identical => Content::Identical,
      Self::Fixed => Content::Generated(wrapped_album),
      Self::Cached(workload) => {
        let Ok((build, geometry)) = workload.cached();
        let Ok(list) = Cached::new(state, MILLION, build, geometry);
        return Ok(List::Cached(list));
      }
      Self::Variable => {
        let build: fn(u64) -> Result<Row, Never> = wrapped_album;
        let Ok(list) = Indexed::new(state, MILLION, build);
        return Ok(List::Indexed(list));
      }
    };
    let Ok(row) = wrapped_album(0);
    let Ok(()) = Repeated::install(&mut state, (&PANEL, marks), MILLION, row, source);
    Ok(List::Shared(state))
  }
}

impl List {
  fn show(&mut self, at: u64, marks: surface::MeasuredMarks) -> Result<&State, Never> {
    match self {
      Self::Cached(list) => list.prepare(&PANEL, marks, Anchor { at, offset: 0 }),
      Self::Indexed(list) => {
        let Ok(()) = list.prepare(&PANEL, marks, Anchor { at, offset: 0 });
        list.state()
      }
      Self::Shared(state) => {
        let Ok(room) = surface::scroll_room(state, &PANEL);
        let Ok(layout) = state.layout();
        let Ok((band, _)) = layout.row(at);
        let Ok(y) = surface::clamped_scroll(layout, Viewport { room, y: band.top }, MILLION);
        state.scroll = y;
        Ok(state)
      }
    }
  }
}

fn album_storage(state: &State) -> Result<u64, Never> {
  let Ok(layout) = state.layout();
  let Ok(geometry) = layout.storage();
  let Ok(slots) = fitted::<_, u64>(
    state
      .rows
      .capacity()
      .within_limits_multiply(size_of::<Row>()),
  );
  let Ok(header) = fitted::<_, u64>(size_of::<Vec<Row>>());
  let mut data = header.within_limits_add(slots);

  for row in &state.rows {
    let Ok(strings) =
      fitted::<_, u64>(row.says.capacity().within_limits_add(row.aside.capacity()));
    data = data.within_limits_add(strings);
  }

  let Ok(source) = fitted::<_, u64>(size_of::<List>().within_limits_subtract(size_of::<State>()));
  Ok(geometry.within_limits_add(data).within_limits_add(source))
}

#[test]
fn storage_is_bounded_by_the_viewport() -> Result<(), Failure> {
  let Ok(marks) = surface::measure_marks();

  for fixture in [
    Fixture::Variable,
    Fixture::Fixed,
    Fixture::Identical,
    Fixture::Cached(Workload::Fixed),
    Fixture::Cached(Workload::Variable),
    Fixture::Cached(Workload::Mixed),
    Fixture::Cached(Workload::Periodic),
    Fixture::Cached(Workload::Stacked),
  ] {
    let panel = album_panel()?;
    let Ok(mut list) = fixture.start(panel, marks);

    for at in [0, 500_000, 999_999] {
      let Ok(state) = list.show(at, marks);
      let Ok(bytes) = album_storage(state);
      let Ok(()) = fixture.check_storage(bytes);
      let Ok(target) = fitted::<_, u32>(at);
      let _hit = landing(state, &PANEL, Lands::Row(target))?;
    }
  }

  Ok(())
}

#[test]
#[ignore = "one million positions sharing one row"]
fn million_source_identical() -> Result<(), Failure> {
  benchmark(Fixture::Identical)
}

#[test]
#[ignore = "one million distinct labels with a shared fixed layout"]
fn million_source_fixed() -> Result<(), Failure> {
  benchmark(Fixture::Fixed)
}

#[test]
#[ignore = "one million independently measured labels generated by index"]
fn million_source_variable() -> Result<(), Failure> {
  benchmark(Fixture::Variable)
}

#[test]
#[ignore = "one million positions with viewport caching"]
fn million_source_cached_fixed() -> Result<(), Failure> {
  benchmark(Fixture::Cached(Workload::Fixed))
}

#[test]
#[ignore = "one million positions with viewport caching"]
fn million_source_cached_variable() -> Result<(), Failure> {
  benchmark(Fixture::Cached(Workload::Variable))
}

#[test]
#[ignore = "one million positions with viewport caching"]
fn million_source_cached_mixed() -> Result<(), Failure> {
  benchmark(Fixture::Cached(Workload::Mixed))
}

#[test]
#[ignore = "one million positions with viewport caching"]
fn million_source_periodic() -> Result<(), Failure> {
  benchmark(Fixture::Cached(Workload::Periodic))
}

#[test]
#[ignore = "one million positions with three repeating stacked layouts"]
fn million_source_stacked() -> Result<(), Failure> {
  benchmark(Fixture::Cached(Workload::Stacked))
}

fn benchmark(fixture: Fixture) -> Result<(), Failure> {
  use console_core_effect::budget::WorkerBudget;
  use console_core_time::ElapsedTime;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  let Ok(clock) = WorkerBudget::new(
    |_: &()| SystemMonotonicClock::observe(),
    |start, end| Ok(end.time_since_or_zero(start)),
  );
  let panel = album_panel()?;
  let wearing = sample_palette()?;
  let Ok(marks) = surface::measure_marks();
  let Ok(fits) = fits_for(&PANEL);
  let Ok(width) = wide_of(&PANEL);
  let Ok(tabs) = measure_tabs(&panel.pages, width);
  let cache = surface::RowMeasurements::default();
  let scene = |state: &State| {
    let Ok(measured) = surface::measured_now(state, &tabs, &cache, marks);
    let Ok(view) = shapes(state, &PANEL, fits, &measured, &wearing);
    std::hint::black_box(view);
    Ok::<_, Never>(())
  };

  let Ok(start) = clock.snapshot(&());
  let Ok(mut list) = fixture.start(panel, marks);
  let Ok(state) = list.show(0, marks);
  let Ok(placed) = clock.snapshot(&());
  let Ok(()) = scene(state);
  let Ok(drawn) = clock.snapshot(&());
  let Ok(setup) = clock.compare(start, placed);
  let Ok(first) = clock.compare(start, drawn);
  println!(
    "{fixture:?} setup={setup:?} first={first:?} row_size={}",
    size_of::<Row>()
  );

  for motion in [Motion::Repeat, Motion::Jump, Motion::Advance] {
    let Ok(length) = motion.samples();
    let Ok(initial) = motion.start();
    let Ok(_ready) = list.show(initial, marks);
    let mut times = Vec::new();
    let mut bytes = 0_u64;

    for step in 0..length {
      let Ok(at) = motion.position(step);
      let Ok(before) = clock.snapshot(&());
      let Ok(view) = list.show(at, marks);
      let Ok(()) = scene(view);
      let Ok(after) = clock.snapshot(&());
      let Ok(elapsed) = clock.compare(before, after);
      times.push(elapsed);
      let Ok(storage) = album_storage(view);
      bytes = bytes.max(storage);
    }

    let Ok(stats) = summary(&mut times);
    println!("{motion:?} count={length} retained={bytes} p50/p95/p99/max={stats:?}");
  }

  Ok(())
}

#[derive(Clone, Copy, Debug)]
enum Motion {
  Repeat,
  Jump,
  Advance,
}

impl Motion {
  fn start(self) -> Result<u64, Never> {
    Ok(match self {
      Self::Repeat | Self::Jump => 0,
      Self::Advance => 499_999,
    })
  }

  fn samples(self) -> Result<u64, Never> {
    Ok(match self {
      Self::Repeat | Self::Advance => 1_000,
      Self::Jump => 100,
    })
  }

  fn position(self, step: u64) -> Result<u64, Never> {
    Ok(match self {
      Self::Repeat => 0,
      Self::Jump => step.within_limits_add(1).within_limits_multiply(9_999),
      Self::Advance => step.within_limits_add(500_000),
    })
  }
}

#[test]
#[ignore = "one million indexed albums through CPU painting, without display synchronization"]
fn million_interaction_paint() -> Result<(), Failure> {
  use console_draw_painting::{Frame, onto};
  use console_program_response_times::InteractionBudget;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  let panel = album_panel()?;
  let wearing = sample_palette()?;
  let Ok(marks) = surface::measure_marks();
  let Ok(fits) = fits_for(&PANEL);
  let Ok(width) = wide_of(&PANEL);
  let Ok(tabs) = measure_tabs(&panel.pages, width);
  let cache = surface::RowMeasurements::default();
  let Ok(mut list) = Fixture::Cached(Workload::Fixed).start(panel, marks);
  let size = surface::Size {
    width: 640,
    height: 800,
  };
  let frame = Frame {
    device: size,
    points: size,
  };
  let mut pixels = vec![0_u8; 640 * 800 * 4];

  for motion in [Motion::Repeat, Motion::Jump, Motion::Advance] {
    let Ok(start) = motion.start();
    let Ok(_initial) = list.show(start, marks);
    let Ok(samples) = motion.samples();
    let Ok(count) = fitted::<_, u32>(samples);
    let Ok(mut scene) = InteractionBudget::new(count);
    let Ok(mut total) = InteractionBudget::new(count);
    for step in 0..samples {
      let Ok(at) = motion.position(step);
      let Ok(started) = SystemMonotonicClock::observe();
      let Ok(state) = list.show(at, marks);
      let Ok(measured) = surface::measured_now(state, &tabs, &cache, marks);
      let Ok(view) = shapes(state, &PANEL, fits, &measured, &wearing);
      let Ok(layout) = SystemMonotonicClock::elapsed_since(started);
      onto(&mut pixels, frame, &view.shapes)?;
      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
      std::hint::black_box(&pixels);
      let Ok(()) = scene.record(layout);
      let Ok(()) = total.record(elapsed);
    }
    let Ok(generated) = scene.snapshot();
    let Ok(painted) = total.snapshot();
    println!("{motion:?} scene={generated:?} through_cpu_paint={painted:?}");
  }
  Ok(())
}
