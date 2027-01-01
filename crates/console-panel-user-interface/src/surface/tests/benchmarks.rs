use super::*;
use crate::surface;
use console_core_effect::budget::WorkerBudget;

#[test]
#[ignore = "opt-in Criterion baseline for row geometry and immediate-mode scene building"]
fn benchmark_panel_rows() -> Result<(), Failure> {
  use criterion::{BenchmarkId, Criterion};
  use std::hint::black_box;

  let mut criterion = Criterion::default()
    .without_plots()
    .sample_size(20)
    .warm_up_time(Duration::from_millis(500))
    .measurement_time(Duration::from_secs(2));
  let mut group = criterion.benchmark_group("panel_rows");
  let card = Card {
    x: 0,
    y: 0,
    width: 640,
    height: 800,
  };
  let Ok(marks) = surface::measure_marks();
  let Ok(fits) = fits_for(&card);
  let Ok(width) = wide_of(&card);
  let wearing = sample_palette()?;
  let mut state = album_panel()?;
  let Ok(tabs) = measure_tabs(&state.pages, width);

  for count in [100_u32, 1_000] {
    let Ok(short) = short_albums(count);
    let Ok(()) = state.install_rows(short);
    let _uniform = group.bench_function(BenchmarkId::new("uniform_layout", count), |bench| {
      bench.iter(|| surface::RowLayout::measure(black_box(&state.rows), &card, marks));
    });

    let Ok(albums) = wrapped_albums(count);
    let Ok(()) = state.install_rows(albums);
    let _wrapped = group.bench_function(BenchmarkId::new("wrapped_layout", count), |bench| {
      bench.iter(|| surface::RowLayout::measure(black_box(&state.rows), &card, marks));
    });
    let Ok(()) = state.measure_rows(&card, marks);
    let _cached = group.bench_function(BenchmarkId::new("cached_layout", count), |bench| {
      let rows = &state.rows;
      let panel = &card;
      let mut layout = surface::LayoutCache::Unmeasured;
      let Ok(()) = layout.measure(rows, panel, marks);
      bench.iter(move || black_box(&mut layout).measure(rows, black_box(panel), marks));
    });

    let cache = surface::RowMeasurements::default();
    let Ok(measured) = surface::measured_now(&state, &tabs, &cache, marks);
    let Ok(_first) = shapes(&state, &card, fits, &measured, &wearing);
    let _scene = group.bench_function(BenchmarkId::new("warm_scene", count), |bench| {
      bench.iter(|| shapes(black_box(&state), &card, fits, &measured, &wearing));
    });
  }

  group.finish();
  Ok(())
}

pub(super) fn album_panel() -> Result<State, Failure> {
  let Ok(page) = page("Albums", &[]);
  state_of(vec![page])
}

fn short_albums(count: u32) -> Result<Vec<Row>, Never> {
  Ok(
    (0..count)
      .map(|id| {
        let Ok(row) = Row::text(&format!("Album {id}"), Aside("12 tracks"));
        row
      })
      .collect(),
  )
}

pub(super) fn wrapped_album(id: u64) -> Result<Row, Never> {
  let title =
    format!("Album {id} with a long title that wraps onto another line in a narrow panel");
  Row::stacked(Picture::None, &title, Aside("12 tracks"))
}

pub(super) fn wrapped_albums(count: u32) -> Result<Vec<Row>, Never> {
  (0..u64::from(count)).map(wrapped_album).collect()
}

#[test]
#[ignore = "one full layout per million-row fixture, then warm scenes at three offsets"]
fn million_panel_rows() -> Result<(), Failure> {
  const COUNT: u32 = 1_000_000;
  let wearing = sample_palette()?;
  let Ok(uniform) = short_albums(COUNT);
  measure_million("uniform", uniform, &wearing)?;
  let Ok(wrapped) = wrapped_albums(COUNT);
  measure_million("wrapped", wrapped, &wearing)
}

fn measure_million(kind: &str, rows: Vec<Row>, wearing: &Wearing) -> Result<(), Failure> {
  use console_core_time::ElapsedTime;
  use console_waiting::clock::SystemMonotonicClock;
  use std::hint::black_box;

  let Ok(clock) = WorkerBudget::new(
    |_: &()| SystemMonotonicClock::observe(),
    |start, end| Ok(end.time_since_or_zero(start)),
  );
  let card = Card {
    x: 0,
    y: 0,
    width: 640,
    height: 800,
  };
  let Ok(marks) = surface::measure_marks();
  let Ok(fits) = fits_for(&card);
  let Ok(width) = wide_of(&card);
  let mut state = album_panel()?;
  let Ok(tabs) = measure_tabs(&state.pages, width);
  let Ok(count) = fitted::<_, u64>(rows.len());
  let Ok(()) = state.install_rows(rows);
  let Ok(room) = surface::scroll_room(&state, &card);
  let Ok(started) = clock.snapshot(&());
  let Ok(()) = state.measure_rows(&card, marks);
  let Ok(built) = clock.snapshot(&());
  let Ok(elapsed) = clock.compare(started, built);
  println!("{kind} {count} rows: full layout {elapsed:?}");

  let Ok(checking) = clock.snapshot(&());

  for _ in 0..1_000_000 {
    let Ok(()) = black_box(&mut state).measure_rows(black_box(&card), marks);
  }

  let Ok(checked) = clock.snapshot(&());
  let Ok(reused) = clock.compare(checking, checked);
  println!("{kind}: 1,000,000 cache checks {reused:?}");
  let cache = surface::RowMeasurements::default();

  for at in [0_u64, 500_000, 999_999] {
    let Ok(layout) = state.layout();
    let Ok((band, _text)) = layout.row(at);
    let Ok(scroll) = surface::clamped_scroll(layout, Viewport { room, y: band.top }, count);
    state.scroll = scroll;
    let Ok(measured) = surface::measured_now(&state, &tabs, &cache, marks);
    let Ok(target) = fitted::<u64, u32>(at);
    let _hit = landing(&state, &card, Lands::Row(target))?;
    let Ok(_first) = shapes(&state, &card, fits, &measured, wearing);
    let Ok(ready) = clock.snapshot(&());

    for _ in 0..1_000 {
      let Ok(panel) = shapes(black_box(&state), &card, fits, &measured, wearing);
      black_box(panel);
    }

    let Ok(done) = clock.snapshot(&());
    let Ok(drawing) = clock.compare(ready, done);
    println!("{kind} at row {at}: 1,000 warm scenes {drawing:?}");
  }

  Ok(())
}

#[test]
#[ignore = "opt-in Criterion feedback benchmark"]
fn benchmark_panel_feedback() -> Result<(), Failure> {
  use criterion::Criterion;
  use std::hint::black_box;

  let Ok(choose) = Handler::and_stay(|_| {});
  let files = (1..=64)
    .map(|id| format!("Document {id}"))
    .map(|name| {
      let Ok(row) = Row::new(&name, Aside(""), choose.clone());
      row
    })
    .collect();
  let Ok(files_2) = Page::new("Files", Rows::Fixed(files));
  let Ok(recent) = page("Recent", &["Today", "Yesterday"]);
  let mut state = state_of(vec![files_2, recent])?;
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let Ok(marks) = surface::measure_marks();
  let Ok(()) = state.measure_rows(&card, marks);
  let Ok(wide) = wide_of(&card);
  let Ok(tabs) = measure_tabs(&state.pages, wide);
  let measured_rows = std::cell::RefCell::new(BTreeMap::new());
  let Ok(measured) = surface::measured_now(&state, &tabs, &measured_rows, marks);
  let Ok(fits) = fits_for(&card);
  let Ok(mut view) = shapes(&state, &card, fits, &measured, &wearing);
  let Ok(marker_start) = surface::hover_marker_start(&view);
  let (start, row) = prepare_row(&view, marker_start)?;
  let Ok(marker) = hover_indicator(row.panel.at, row.panel.size, (wearing.text, wearing.night));
  view.shapes.extend(marker);
  let origin = surface::Point {
    x: card.x,
    y: card.y,
  };
  let Ok(points) = Size {
    width: card.width,
    height: card.height,
  }
  .map(|side| {
    let Ok(unsigned) = fitted::<i32, u32>(side);
    unsigned
  });
  let Ok(place) = benchmark_feedback_place(origin, points);
  let mut criterion = Criterion::default()
    .without_plots()
    .sample_size(50)
    .warm_up_time(console_core_time::Duration::from_secs(1))
    .measurement_time(console_core_time::Duration::from_secs(3));
  let mut group = criterion.benchmark_group("panel_feedback");

  let _layout = group.bench_function("warm_layout", |bench| {
    bench.iter(|| shapes(black_box(&state), &card, fits, &measured, &wearing));
  });

  for (name, numerator, denominator) in [("1x", 1, 1), ("2_5x", 5, 2)] {
    benchmark_feedback_scale(
      &mut group,
      (name, numerator, denominator),
      FeedbackScene {
        view: &view,
        points,
        origin,
        place,
        start,
      },
    )?;
  }

  group.finish();

  Ok(())
}

#[cfg(test)]
fn prepare_row(view: &Panelled, marker_start: Option<u32>) -> Result<(u32, &HitRegion), Failure> {
  let start = marker_start.ok_or("fixture must support retained pointer feedback")?;
  let target = view
    .touching
    .iter()
    .find(|region| region.lands == Lands::Row(1));
  let row = target.ok_or("benchmark row must be visible")?;
  Ok((start, row))
}

fn benchmark_feedback_place(
  origin: surface::Point<i32>,
  points: Size<u32>,
) -> Result<surface::feedback::Place, Never> {
  Ok(surface::feedback::Place::Layer(surface::Part {
    at: origin,
    size: points,
  }))
}

struct FeedbackScene<'a> {
  view: &'a Panelled,
  points: Size<u32>,
  origin: surface::Point<i32>,
  place: surface::feedback::Place,
  start: u32,
}

#[cfg_attr(
  dylint_lib = "explicit047_no_captured_permission",
  expect(
    explicit047_no_captured_permission,
    reason = "Criterion Bencher callbacks have no fixture argument; this helper owns the pixel buffers and retained raster state it measures"
  )
)]
fn benchmark_feedback_scale<M: criterion::measurement::Measurement>(
  group: &mut criterion::BenchmarkGroup<'_, M>,
  (name, numerator, denominator): (&str, u32, u32),
  scene: FeedbackScene<'_>,
) -> Result<(), Failure> {
  use console_draw_painting::{Frame, onto_region};
  use criterion::BenchmarkId;
  use std::hint::black_box;

  let FeedbackScene {
    view,
    points,
    origin,
    place,
    start,
  } = scene;
  let Ok(device) =
    points.map(|side| side.within_limits_multiply(numerator).div_ceil(denominator));
  let frame = Frame { device, points };
  let Ok(bytes) = index(
    u64::from(device.width)
      .within_limits_multiply(u64::from(device.height))
      .within_limits_multiply(4),
  );
  let mut pixels = vec![0; bytes.min(16_384_000)];
  let mut backdrop = surface::feedback::Backdrop::default();
  let (damage, strokes) = feedback_damage(&scene, &mut pixels, frame, &mut backdrop)?;
  let _raster = group.bench_function(BenchmarkId::new("held_feedback_raster", name), |bench| {
    bench.iter(|| onto_region(black_box(&mut pixels), frame, &view.shapes, origin));
  });
  let _feedback =
    group.bench_function(BenchmarkId::new("held_feedback_retained", name), |bench| {
      bench.iter(|| backdrop.paint(black_box(&mut pixels), frame, place, &view.shapes));
    });
  let _partial = group.bench_function(BenchmarkId::new("held_feedback_damage", name), |bench| {
    bench.iter(|| backdrop.paint_damage(black_box(&mut pixels), Some(damage), strokes));
  });
  let Ok(shared_len) = console_core_number_conversion::fixed_index(bytes);
  benchmark_feedback_memory(
    group,
    name,
    FeedbackMemory {
      view,
      pixels: &mut pixels,
      backdrop: &mut backdrop,
      device,
      frame,
      place,
      damage,
      strokes,
      start,
      shared_len,
    },
  )?;

  Ok(())
}

struct FeedbackMemory<'a> {
  view: &'a Panelled,
  pixels: &'a mut Vec<u8>,
  backdrop: &'a mut surface::feedback::Backdrop,
  device: Size<u32>,
  frame: console_draw_painting::Frame,
  place: surface::feedback::Place,
  damage: console_draw_surface::retained::Area,
  strokes: &'a [Shape],
  start: u32,
  shared_len: u64,
}

impl FeedbackMemory<'_> {
  fn upload(
    &self,
  ) -> Result<
    (
      console_draw_surface::memory::Shared,
      console_draw_surface::retained::BufferRevision,
      console_draw_surface::retained::Retained,
    ),
    Failure,
  > {
    use console_draw_surface::memory::{LocalSharedMemory, Shared};
    use console_draw_surface::retained::{BufferRevision, Retained};

    let shared = LocalSharedMemory::run(Shared::of(self.shared_len))?;
    let mut revision = BufferRevision::default();
    let mut retained = Retained::default();
    retained.replace(self.device, self.pixels.clone())?;
    retained.copy_to(&shared, &mut revision)?;
    Ok((shared, revision, retained))
  }
}

#[cfg_attr(
  dylint_lib = "explicit047_no_captured_permission",
  expect(
    explicit047_no_captured_permission,
    reason = "Criterion Bencher callbacks have no fixture argument; this helper owns the measured retained buffer and feedback backdrop"
  )
)]
fn benchmark_feedback_memory<M: criterion::measurement::Measurement>(
  group: &mut criterion::BenchmarkGroup<'_, M>,
  name: &str,
  fixture: FeedbackMemory<'_>,
) -> Result<(), Failure> {
  use criterion::BenchmarkId;
  use std::hint::black_box;
  use std::io;

  let (shared, mut revision, mut retained) = fixture.upload()?;
  let FeedbackMemory {
    view,
    pixels,
    backdrop,
    device,
    frame,
    place,
    damage,
    strokes,
    start,
    ..
  } = fixture;
  let _upload = group.bench_function(BenchmarkId::new("held_feedback_full_shm", name), |bench| {
    bench.iter(|| -> io::Result<()> {
      let mut painted = Ok(());
      retained.repaint(device, |output| {
        painted = backdrop.paint(output, frame, place, &view.shapes);
        Ok(())
      })?;
      painted.map_err(io::Error::other)?;
      retained.copy_to(&shared, &mut revision)
    });
  });
  let _damage_upload = group.bench_function(
    BenchmarkId::new("held_feedback_damage_shm", name),
    |bench| {
      bench.iter(|| -> io::Result<()> {
        let mut painted = Ok(());
        retained.paint(damage, |output| {
          painted = backdrop.paint_damage(output, Some(damage), strokes);
          Ok(())
        })?;
        painted?;
        retained.copy_to(&shared, &mut revision)
      });
    },
  );
  let _rebuild = group.bench_function(BenchmarkId::new("held_feedback_rebuild", name), |bench| {
    bench.iter(|| {
      let Ok(()) = backdrop.scene(Some(start));
      backdrop.paint(black_box(pixels), frame, place, &view.shapes)
    });
  });

  Ok(())
}

fn feedback_damage<'a>(
  scene: &FeedbackScene<'a>,
  pixels: &mut [u8],
  frame: console_draw_painting::Frame,
  backdrop: &mut surface::feedback::Backdrop,
) -> Result<(console_draw_surface::retained::Area, &'a [Shape]), Failure> {
  use console_draw_painting::onto_region;

  let FeedbackScene {
    view,
    origin,
    start,
    place,
    ..
  } = *scene;
  onto_region(pixels, frame, &view.shapes, origin)?;
  let Ok(()) = backdrop.scene(Some(start));
  backdrop.paint(pixels, frame, place, &view.shapes)?;
  let Ok(start_index) = index(start);
  let strokes = view
    .shapes
    .get(start_index..)
    .ok_or("missing feedback strokes")?;
  let area = backdrop
    .marker_area(strokes)
    .map_err(|_| "feedback stroke has no bounds")?;
  let damage = area.ok_or("feedback stroke must touch the panel")?;

  Ok((damage, strokes))
}

#[test]
#[ignore = "synthetic focus benchmark through one million rows"]
fn focus_scaling() -> Result<(), Failure> {
  use console_waiting::clock::SystemMonotonicClock;
  use std::hint::black_box;

  let size = Card {
    x: 0,
    y: 0,
    width: 800,
    height: 600,
  };
  let wearing = sample_palette()?;
  let Ok(fits) = fits_for(&size);
  let Ok(page) = page("Files", &[]);
  let Ok(row) = Row::text("A directory entry", Aside("File"));
  let mut state = state_of(vec![page])?;
  let Ok(wide) = wide_of(&size);
  let Ok(tabs) = measure_tabs(&state.pages, wide);
  let Ok(marks) = surface::measure_marks();

  for count in [100_u32, 1_000, 10_000, 100_000, 1_000_000] {
    let Ok(count_index) = index(count);
    let rows = (0..count_index)
      .map(|entry| {
        let Ok(row_2) = row.clone().selectable(&format!("directory-entry-{entry}"));
        row_2
      })
      .collect();
    state.rows = rows;
    let measurements = std::cell::RefCell::new(BTreeMap::new());
    let middle = ::core::primitive::u32::wrapping_div(count, 2);
    let Ok(scroll) = console_core_number_conversion::fitted::<u32, i32>(middle);
    state.scroll = scroll.within_limits_multiply(crate::fitting::ROW);
    let mut samples = Vec::new();
    let mut visible = 0u32;

    for _ in 0..9 {
      state.at = Some(middle);
      let Ok(started) = SystemMonotonicClock::observe();
      let Ok(driving) = driving(&state);
      let Ok(meaning) = crate::keys::meaning(Keysym::Down, driving);
      let Ok(press) = surface::KeyPress::unmodified(Keysym::Down);
      let Ok(_outcome) = pressed_here(&mut state.model, &state.rows, press, meaning, driving);
      let Ok(measured) = surface::measured_now(&state, &tabs, &measurements, marks);
      let Ok(panel) = shapes(&state, &size, fits, &measured, &wearing);
      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
      assert_eq!(
        state.at,
        Some(::core::primitive::u32::wrapping_add(middle, 1))
      );
      let Ok(drawn_rows) = check_focus_benchmark_accessibility(&state, &panel);
      visible = drawn_rows;
      black_box(panel);
      samples.push(elapsed);
    }

    report_focus((count, visible), &mut samples, &measurements)?;
  }

  Ok(())
}

fn report_focus(
  (count, visible): (u32, u32),
  samples: &mut [Duration],
  measurements: &surface::RowMeasurements,
) -> Result<(), Failure> {
  samples.sort_unstable();
  let median = samples.get(4).ok_or("nine focus samples were recorded")?;
  let visible_measurements = measurements.try_borrow()?;
  let Ok(measured) = fitted::<_, u32>(visible_measurements.len());
  println!(
    "{count} rows, {visible} complete rows visible, {measured} measured, focus median {median:?}"
  );
  Ok(())
}

fn check_focus_benchmark_accessibility(state: &State, panel: &Panelled) -> Result<u32, Never> {
  let Ok(visible) = fitted::<_, u32>(
    panel
      .touching
      .iter()
      .reject(|hit| !matches!(hit.lands, Lands::Row(_)))
      .count(),
  );
  let ids = std::hash::RandomState::new();
  let empty = surface::accessibility::Snapshot::default();
  let Ok(snapshot) = surface::accessibility::Snapshot::from_panel(&ids, "Files", state, panel);
  let Ok(tree) = snapshot.changes(&empty, surface::accessibility::TreeChange::InitialTree);
  let Ok(nodes) = fitted::<_, u32>(tree.nodes.len());
  assert!(nodes <= visible.within_limits_add(4));
  Ok(visible)
}

#[test]
#[ignore = "measures scroll layout and painting on the host CPU"]
fn scroll_update_timing() -> Result<(), Failure> {
  use console_core_time::ElapsedTime;
  use console_waiting::clock::SystemMonotonicClock;

  let Ok(elapsed) = WorkerBudget::new(
    |_: &()| SystemMonotonicClock::observe(),
    |start, end| Ok(end.time_since_or_zero(start)),
  );
  let card = Card {
    x: 0,
    y: 0,
    width: 1280,
    height: 800,
  };
  let wearing = sample_palette()?;
  let Ok(fits) = fits_for(&card);
  let Ok(page) = page("Files", &[]);
  let mut state = state_of(vec![page])?;
  let Ok(entries) = scroll_rows();
  state.rows = entries;
  let Ok(width) = wide_of(&card);
  let Ok(tabs) = measure_tabs(&state.pages, width);
  let Ok(marks) = surface::measure_marks();
  let measurements = std::cell::RefCell::new(BTreeMap::new());
  let Ok(room) = surface::scroll_room(&state, &card);
  let Ok(()) = state.measure_rows(&card, marks);
  let points = surface::Size {
    width: 1280,
    height: 800,
  };
  let device = surface::Size {
    width: 1920,
    height: 1200,
  };
  let frame = Frame { points, device };
  let mut pixels = vec![0_u8; 9_216_000];

  let mut samples = [Vec::new(), Vec::new(), Vec::new()];

  for step in 0_i32..500 {
    let Ok(started) = elapsed.snapshot(&());
    let Ok(_dirty) = surface::scrolled_to(
      &mut state,
      surface::Viewport {
        room,
        y: step.within_limits_multiply(4),
      },
    );
    let Ok(_theme) = std::hint::black_box(surface::LocalPalette::run(
      surface::theme::current_settings(),
    ));
    let Ok(measured) = surface::measured_now(&state, &tabs, &measurements, marks);
    let Ok(panel) = shapes(&state, &card, fits, &measured, &wearing);
    let Ok(placed) = elapsed.snapshot(&());
    console_draw_painting::onto(&mut pixels, frame, &panel.shapes)?;
    let Ok(painted) = elapsed.snapshot(&());
    std::hint::black_box(&pixels);

    let Ok(layout) = elapsed.compare(started, placed);
    let Ok(total) = elapsed.compare(started, painted);
    let Ok(()) = record_scroll_sample(&mut samples, step, layout, total);
  }

  for (stage, times) in ["layout", "paint", "total"].into_iter().zip(&mut samples) {
    times.sort_unstable();
    let summary =
      [199, 379, 395, 399].map(|index| times.get(index).map_or(Duration::ZERO, |sample| *sample));
    println!("{stage} p50/p95/p99/max {summary:?}");
  }

  Ok(())
}

fn scroll_rows() -> Result<Vec<Row>, Never> {
  Ok(
    (0..1000)
      .map(|entry| {
        let Ok(row) = Row::text(
          &format!("Directory item {entry:04} with a file name"),
          Aside("Folder"),
        );
        row
      })
      .collect(),
  )
}

fn record_scroll_sample(
  samples: &mut [Vec<Duration>; 3],
  step: i32,
  laid_out: Duration,
  elapsed: Duration,
) -> Result<(), Never> {
  match step {
    ..100 => return Ok(()),
    100.. => {}
  }

  for (set, time) in
    samples
      .iter_mut()
      .zip([laid_out, elapsed.within_limits_subtract(laid_out), elapsed])
  {
    set.push(time);
  }

  Ok(())
}
