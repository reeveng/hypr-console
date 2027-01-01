//! Exercise the real panel with estimated off-screen heights.
mod source;
use super::benchmarks::{album_panel, wrapped_albums};
use super::*;
use crate::fitting;
use crate::surface::rows::window::{Anchor, Policy};
use crate::surface::{self, LayoutCache, RowLayout};

const PANEL: Card = Card {
  x: 0,
  y: 0,
  width: 640,
  height: 800,
};
const ESTIMATE: Policy = Policy {
  pitch: fitting::ROW,
  overscan: 4,
};

#[test]
fn jumps_keep_the_requested_row_visible() -> Result<(), Failure> {
  let mut state = album_panel()?;
  let Ok(rows) = wrapped_albums(200);
  let Ok(()) = state.install_rows(rows);
  let Ok(marks) = surface::measure_marks();

  for at in [0, 100, 103, 85, 199, 100, 0] {
    let Ok(()) = ESTIMATE.prepare(&mut state, &PANEL, marks, Anchor { at, offset: 0 });
    let Ok(target) = fitted::<_, u32>(at);
    let _hit = landing(&state, &PANEL, Lands::Row(target))?;
  }

  Ok(())
}

fn exact_range(state: &State) -> Result<std::ops::Range<u64>, Never> {
  let Ok(layout) = state.layout();
  Ok(match layout {
    RowLayout::Window(window) => window.range.clone(),
    RowLayout::Uniform | RowLayout::Wrapped(_) | RowLayout::Repeated(_) => 0..0,
  })
}

fn mixed_rows() -> Result<Vec<Row>, Never> {
  let Ok(mut rows) = wrapped_albums(160);

  for row in rows.iter_mut().step_by(3) {
    let Ok(short) = Row::text("Short", Aside(""));
    *row = short;
  }

  for row in rows.iter_mut().step_by(7) {
    let Ok(separated) = row.clone().with_space_above();
    *row = separated;
  }

  Ok(rows)
}

fn mixed_panels() -> Result<(State, State), Failure> {
  let mut expected = album_panel()?;
  let mut actual = album_panel()?;
  let Ok(rows) = mixed_rows();
  let Ok(()) = expected.install_rows(rows.clone());
  let Ok(()) = actual.install_rows(rows);
  Ok((expected, actual))
}

fn check_window(
  expected: &State,
  actual: &State,
  card: &Card,
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(reference) = drawn(expected, card, wearing);
  let Ok(view) = drawn(actual, card, wearing);
  assert_eq!(view.touching, reference.touching);
  let Ok(full) = expected.layout();
  let Ok(local) = actual.layout();
  let Ok(range) = exact_range(actual);
  let Ok(room) = surface::scroll_room(actual, card);

  for at in range {
    let Ok((mut band, text)) = full.row(at);
    let Ok((mut current, wrapped)) = local.row(at);
    band.top = band.top.within_limits_subtract(expected.scroll);
    current.top = current.top.within_limits_subtract(actual.scroll);
    assert_eq!((current, wrapped), (band, text), "row {at}");
    let Ok(row) = fitted::<_, u32>(at);
    let Ok(reference_y) = scrolled(
      Some(row),
      Viewport {
        room,
        y: expected.scroll,
      },
      full,
    );
    let Ok(local_y) = scrolled(
      Some(row),
      Viewport {
        room,
        y: actual.scroll,
      },
      local,
    );
    assert_eq!(
      local_y.within_limits_subtract(actual.scroll),
      reference_y.within_limits_subtract(expected.scroll),
      "focus on row {at}"
    );
  }

  Ok(())
}

#[test]
fn relative_positions_and_hit_targets_match_full_layout_after_corrections() -> Result<(), Failure>
{
  let (mut expected, mut actual) = mixed_panels()?;
  let Ok(marks) = surface::measure_marks();
  let wearing = sample_palette()?;

  for width in [640, 320, 640] {
    let card = Card { width, ..PANEL };
    let Ok(()) = expected.measure_rows(&card, marks);
    let Ok(room) = surface::scroll_room(&expected, &card);

    for at in [0, 7, 45, 50, 44, 37, 77, 78, 159, 4] {
      let Ok(full) = expected.layout();
      let Ok((band, _)) = full.row(at);
      let offset = 5;
      let y = band.top.within_limits_add(offset);
      let Ok(scroll) = surface::clamped_scroll(full, Viewport { room, y }, 160);
      expected.scroll = scroll;

      for pitch in [fitting::ROW, 120] {
        let policy = Policy { pitch, ..ESTIMATE };
        let Ok(()) = policy.prepare(&mut actual, &card, marks, Anchor { at, offset });
        let Ok(()) = check_window(&expected, &actual, &card, &wearing);
      }
    }
  }

  Ok(())
}

#[test]
fn replacing_rows_discards_old_geometry_even_at_the_same_width() -> Result<(), Failure> {
  let mut state = album_panel()?;
  let Ok(marks) = surface::measure_marks();
  let Ok(rows) = wrapped_albums(100);
  let Ok(()) = state.install_rows(rows);
  let anchor = Anchor { at: 60, offset: 0 };
  let Ok(()) = ESTIMATE.prepare(&mut state, &PANEL, marks, anchor);
  let Ok(()) = state.install_rows(Vec::new());
  let Ok(()) = ESTIMATE.prepare(&mut state, &PANEL, marks, anchor);
  assert_eq!(state.scroll, 0);
  assert_eq!(exact_range(&state), Ok(0..0));
  let Ok(single) = Row::text("New", Aside(""));
  let Ok(()) = state.install_rows(vec![single]);
  let Ok(()) = ESTIMATE.prepare(&mut state, &PANEL, marks, anchor);
  let Ok(layout) = state.layout();
  assert_eq!(layout.height(1), Ok(fitting::ROW));
  assert_eq!(state.scroll, 0);
  Ok(())
}

#[test]
#[ignore = "one million wrapped albums, changing the measured window and overscan"]
fn million_window() -> Result<(), Failure> {
  use console_core_effect::budget::WorkerBudget;
  use console_core_time::ElapsedTime;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  let Ok(clock) = WorkerBudget::new(
    |_: &()| SystemMonotonicClock::observe(),
    |start, end| Ok(end.time_since_or_zero(start)),
  );
  let mut state = album_panel()?;
  let Ok(start) = clock.snapshot(&());
  let Ok(rows) = wrapped_albums(1_000_000);
  let Ok(ready) = clock.snapshot(&());
  let Ok(()) = state.install_rows(rows);
  let Ok(installed) = clock.snapshot(&());
  let Ok(build) = clock.compare(start, ready);
  let Ok(install) = clock.compare(ready, installed);
  println!("build={build:?} install={install:?} percentiles=p50/p95/p99/max");
  let wearing = sample_palette()?;

  for overscan in [0_u64, 1, 4, 16] {
    let policy = Policy {
      overscan,
      ..ESTIMATE
    };
    state.row_layout = LayoutCache::Unmeasured;
    let Ok(()) = exercise(&mut state, policy, &wearing);
    let _hit = landing(&state, &PANEL, Lands::Row(999_999))?;
  }

  Ok(())
}

#[derive(Clone, Copy)]
enum Move {
  To(u64),
  By(i32),
}

fn exercise(state: &mut State, policy: Policy, wearing: &Wearing) -> Result<(), Never> {
  use Move::{By, To};

  let Ok(()) = sample(state, policy, wearing, "open", [To(0)]);
  let Ok(()) = sample(state, policy, wearing, "repeat", [To(0); 1_000]);
  let jumps = (1_u64..=100).map(|step| To(step.within_limits_multiply(9_999)));
  let Ok(()) = sample(state, policy, wearing, "jump", jumps);
  let Ok(()) = sample(state, policy, wearing, "position", [To(499_999)]);
  let Ok(()) = sample(
    state,
    policy,
    wearing,
    "advance",
    (500_000..501_000).map(To),
  );
  let Ok(()) = sample(
    state,
    policy,
    wearing,
    "reverse",
    (499_999..500_999).rev().map(To),
  );
  let Ok(()) = sample(
    state,
    policy,
    wearing,
    "scroll",
    std::iter::repeat_n(By(4), 4_000),
  );
  sample(state, policy, wearing, "end", [To(999_999)])
}

fn sample(
  state: &mut State,
  policy: Policy,
  wearing: &Wearing,
  motion: &str,
  positions: impl IntoIterator<Item = Move>,
) -> Result<(), Never> {
  use console_core_effect::budget::WorkerBudget;
  use console_core_time::ElapsedTime;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  let Ok(clock) = WorkerBudget::new(
    |_: &()| SystemMonotonicClock::observe(),
    |start, end| Ok(end.time_since_or_zero(start)),
  );
  let Ok(marks) = surface::measure_marks();
  let Ok(fits) = fits_for(&PANEL);
  let Ok(width) = wide_of(&PANEL);
  let Ok(tabs) = measure_tabs(&state.pages, width);
  let cache = surface::RowMeasurements::default();
  let mut layouts = Vec::new();
  let mut scenes = Vec::new();
  let mut retained = 0_u64;

  for step in positions {
    let Ok(start) = clock.snapshot(&());
    let anchor = match step {
      Move::To(at) => Anchor { at, offset: 0 },
      Move::By(delta) => {
        let Ok(next) = anchor_after(state, delta);
        next
      }
    };
    let Ok(()) = policy.prepare(state, &PANEL, marks, anchor);
    let Ok(placed) = clock.snapshot(&());
    let Ok(measured) = surface::measured_now(state, &tabs, &cache, marks);
    let Ok(panel) = shapes(state, &PANEL, fits, &measured, wearing);
    std::hint::black_box(panel);
    let Ok(end) = clock.snapshot(&());
    let Ok(layout) = clock.compare(start, placed);
    let Ok(total) = clock.compare(start, end);
    layouts.push(layout);
    scenes.push(total);
    let Ok(range) = exact_range(state);
    retained = retained.max(range.end.within_limits_subtract(range.start));
  }

  let Ok(layout) = summary(&mut layouts);
  let Ok(total) = summary(&mut scenes);
  println!(
    "extra={} {motion} retained={retained} layout={layout:?} total={total:?}",
    policy.overscan
  );
  Ok(())
}

fn summary(values: &mut [Duration]) -> Result<[Duration; 4], Never> {
  values.sort_unstable();
  let Ok(count) = fitted::<_, u64>(values.len());
  Ok([50_u64, 95, 99, 100].map(|percent| {
    let rank = count
      .within_limits_multiply(percent)
      .within_limits_add(99)
      .within_limits_divide(100);
    let Ok(slot) = index(rank.within_limits_subtract(1));
    values
      .get(slot)
      .copied()
      .map_or(Duration::ZERO, |sample| sample)
  }))
}

fn anchor_after(state: &State, motion: i32) -> Result<Anchor, Never> {
  let Ok(layout) = state.layout();
  let Ok(count) = fitted::<_, u64>(state.rows.len());
  let scroll = state.scroll.within_limits_add(motion);
  let Ok(visible) = layout.visible(crate::row_window::RowViewport {
    count,
    scroll,
    height: 1,
    stage: 0,
    row: fitting::ROW,
  });
  let at = visible.start;
  let Ok((band, _)) = layout.row(at);
  Ok(Anchor {
    at,
    offset: scroll.within_limits_subtract(band.top),
  })
}

#[test]
fn forward_and_reverse_pixel_scroll_keep_the_same_anchor_as_full_layout() -> Result<(), Failure> {
  let (mut expected, mut actual) = mixed_panels()?;
  let Ok(marks) = surface::measure_marks();
  let Ok(()) = expected.measure_rows(&PANEL, marks);
  let Ok(full) = expected.layout();
  let Ok((start, _)) = full.row(40);
  expected.scroll = start.top;
  let policy = Policy {
    overscan: 0,
    ..ESTIMATE
  };
  let Ok(()) = policy.prepare(&mut actual, &PANEL, marks, Anchor { at: 40, offset: 0 });

  for motion in [37_i32, -37] {
    for _ in 0..96 {
      let Ok(reference) = anchor_after(&expected, motion);
      let Ok(anchor) = anchor_after(&actual, motion);
      assert_eq!((anchor.at, anchor.offset), (reference.at, reference.offset));
      let Ok(()) = policy.prepare(&mut actual, &PANEL, marks, anchor);
      expected.scroll = expected.scroll.within_limits_add(motion);
    }
  }

  Ok(())
}

#[test]
#[ignore = "compare scrollbar estimates with the full wrapped geometry"]
fn height_estimates() -> Result<(), Never> {
  let Ok(mut albums) = wrapped_albums(1_024);
  let Ok(()) = estimates("wrapped", &albums);

  for row in albums.iter_mut().take(350) {
    let Ok(short) = Row::text("Short", Aside(""));
    *row = short;
  }

  estimates("350 short then 674 wrapped", &albums)
}

fn estimates(name: &str, rows: &[Row]) -> Result<(), Never> {
  let Ok(marks) = surface::measure_marks();
  let Ok(layout) = RowLayout::measure(rows, &PANEL, marks);
  let Ok(total) = layout.height(1_024);
  let Ok((middle, _)) = layout.row(512);
  let Ok((head, _)) = layout.row(16);
  let first = head.top.within_limits_multiply(64);
  let mut projected = 0_i32;
  let mut prefix = 0_i32;

  for at in (32_u64..1_024).step_by(64) {
    let Ok((band, _)) = layout.row(at);
    let extent = band.height.within_limits_multiply(64);
    projected = projected.within_limits_add(extent);

    match at {
      ..512 => prefix = prefix.within_limits_add(extent),
      512.. => {}
    }
  }

  let minimum = fitting::ROW.within_limits_multiply(1_024);
  let midpoint = projected.within_limits_divide(2);
  println!("{name}: height={total}, minimum={minimum}, first16={first}, spaced16={projected}");
  println!(
    "row 512: top={}, global mean={midpoint}, local blocks={prefix}",
    middle.top
  );
  Ok(())
}
