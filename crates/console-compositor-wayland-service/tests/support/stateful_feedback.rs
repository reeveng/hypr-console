//! End-to-end stateful UI input-to-pixel benchmark against the nested compositor.

use super::super::{Failure, LocalTemporaryDirectories, Result, host, private};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_color::Oklch;
use console_core_computer_concepts::Equality;
use console_core_effect::budget::WorkerBudget;
use console_core_geometry::{Point, Size};
use console_core_interaction_measurements::list::{
  INDICATOR_HEIGHT, INDICATOR_WIDTH, INDICATOR_X, INDICATOR_Y_OFFSET, ListState, ROW_HEIGHT,
  ROWS, RowActive, SAMPLES, WIDTH,
};
use console_core_interaction_measurements::{
  EndToEndFeedback, FeedbackBudget, FeedbackTimestamps,
};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_shapes::{Edge, Font, Panel, Round, Shape, Text, Weight};
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_draw_painting::{Frame, onto, over};
use console_operating_system::wayland::surface::retained::{Area, Areas};
use console_operating_system::wayland::surface::{PointerEvent, Surface, Window};
use console_waiting::clock::{Instant, SystemMonotonicClock};
use std::path::Path;

const SURFACE_SIZE: Size<u32> = Size {
  width: WIDTH,
  height: ROWS * ROW_HEIGHT,
};

const BACKGROUND_FILL: Oklch = Oklch {
  lightness: 0.16,
  chroma: 0.01,
  hue: console_core_color::Hue(250.0),
};
const ROW_FILL: Oklch = Oklch {
  lightness: 0.22,
  chroma: 0.01,
  hue: console_core_color::Hue(250.0),
};
const SELECTED_ROW_FILL: Oklch = Oklch {
  lightness: 0.30,
  chroma: 0.04,
  hue: console_core_color::Hue(250.0),
};
const SELECTED_BORDER: Oklch = Oklch {
  lightness: 0.72,
  chroma: 0.12,
  hue: console_core_color::Hue(250.0),
};
const INK_COLOR: Oklch = Oklch {
  lightness: 0.92,
  chroma: 0.01,
  hue: console_core_color::Hue(250.0),
};

const PIXEL_ON: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
const PIXEL_OFF: [u8; 4] = [0x00, 0x00, 0x00, 0xff];

#[derive(Clone, Copy)]
struct PaintMode {
  name: &'static str,
  paint: fn(&mut Surface, &ListState, [u32; 2]) -> Result<()>,
}

fn row_shapes(state: &ListState, row: u32) -> Result<Vec<Shape>> {
  let item = state.row(row)?;
  let Ok(selected) = state.selected();
  let Ok(indicator_x) = fitted::<_, i32>(INDICATOR_X);
  let Ok(offset_y) = fitted::<_, i32>(INDICATOR_Y_OFFSET);
  let Ok(y) = fitted::<_, i32>(row.within_limits_multiply(ROW_HEIGHT));
  let is_selected = Equality::from(selected == row);
  let (fill, edge, weight) = match is_selected {
    Equality::Equal => (
      SELECTED_ROW_FILL,
      Edge::Of {
        wide: 2,
        color: SELECTED_BORDER,
      },
      Weight::Bold,
    ),
    Equality::Unequal => (ROW_FILL, Edge::None, Weight::Plain),
  };
  let indicator_fill = match item.active {
    RowActive::On => Oklch::WHITE,
    RowActive::Off => Oklch::BLACK,
  };

  Ok(vec![
    Shape::Panel(Panel {
      at: Point { x: 0, y },
      size: Size {
        width: SURFACE_SIZE.width,
        height: ROW_HEIGHT,
      },
      round: Round(0),
      fill: BACKGROUND_FILL,
      edge: Edge::None,
    }),
    Shape::Panel(Panel {
      at: Point {
        x: 12,
        y: y.within_limits_add(6),
      },
      size: Size {
        width: SURFACE_SIZE.width.within_limits_subtract(24),
        height: ROW_HEIGHT.within_limits_subtract(12),
      },
      round: Round(8),
      fill,
      edge,
    }),
    Shape::Panel(Panel {
      at: Point {
        x: indicator_x,
        y: y.within_limits_add(offset_y),
      },
      size: Size {
        width: INDICATOR_WIDTH,
        height: INDICATOR_HEIGHT,
      },
      round: Round(0),
      fill: indicator_fill,
      edge: Edge::None,
    }),
    Shape::Text(Text {
      at: Point {
        x: 28,
        y: y.within_limits_add(20),
      },
      width: 560,
      said: item.to_string(),
      weight,
      font: Font {
        family: "Noto Sans".to_owned(),
        height: 18,
      },
      ink: INK_COLOR,
    }),
  ])
}

fn all_shapes(state: &ListState) -> Result<Vec<Shape>> {
  let mut shapes = Vec::new();

  for row in 0..ROWS {
    let mut row_items = row_shapes(state, row)?;
    shapes.append(&mut row_items);
  }

  Ok(shapes)
}

fn row_area(row: u32, device: Size<u32>) -> std::result::Result<Area, Never> {
  let top = row.within_limits_multiply(ROW_HEIGHT).min(device.height);
  let bottom = row
    .within_limits_add(1)
    .within_limits_multiply(ROW_HEIGHT)
    .min(device.height);

  Ok(Area {
    left: 0,
    top,
    right: device.width,
    bottom,
  })
}

fn host_indicator_points() -> std::result::Result<Vec<Point<u32>>, Never> {
  let mut points = Vec::new();
  let logical_x = INDICATOR_X.within_limits_add(INDICATOR_WIDTH.div_euclid(2));

  for row in 0..ROWS {
    let logical_y = row
      .within_limits_multiply(ROW_HEIGHT)
      .within_limits_add(INDICATOR_Y_OFFSET)
      .within_limits_add(INDICATOR_HEIGHT.div_euclid(2));
    points.push(Point {
      x: logical_x.div_euclid(2),
      y: logical_y.div_euclid(2),
    });
  }

  Ok(points)
}

fn paint_full(surface: &mut Surface, state: &ListState) -> Result<()> {
  let shapes = all_shapes(state)?;
  let mut fault: Option<String> = None;
  let draw = Surface::replace_with(None, |error: &mut Option<String>, pixels, device, _| {
    let frame = Frame {
      device,
      points: SURFACE_SIZE,
    };

    match onto(pixels, frame, &shapes) {
      Ok(()) => {}
      Err(cannot) => *error = Some(cannot.to_string()),
    }

    Ok(())
  });
  console_operating_system::wayland::Effect::run(draw, &mut (surface, &mut fault))?;

  paint_fault(fault)
}

fn paint_dirty_rows(surface: &mut Surface, state: &ListState, changed: [u32; 2]) -> Result<()> {
  let [first, second] = changed;
  let mut shapes = row_shapes(state, first)?;

  let mut second_shapes = row_shapes(state, second)?;
  shapes.append(&mut second_shapes);

  let mut fault: Option<String> = None;
  let draw = Surface::draw_retained_with(|retained, device, error: &mut Option<String>| {
    let Ok(first_area) = row_area(first, device);
    let Ok(second_area) = row_area(second, device);
    let damage = Areas::Pair([first_area, second_area]);
    let frame = Frame {
      device,
      points: SURFACE_SIZE,
    };

    retained.paint_with(damage, error, |pixels, paint_error| {
      match over(pixels, frame, &shapes) {
        Ok(()) => {}
        Err(cannot) => *paint_error = Some(cannot.to_string()),
      }

      Ok(())
    })
  });
  let _visible =
    console_operating_system::wayland::Effect::run(draw, &mut (surface, &mut fault))?;

  paint_fault(fault)
}

fn paint_fault(fault: Option<String>) -> Result<()> {
  match fault {
    Some(message) => Err(Failure::from(message)),
    None => Ok(()),
  }
}

fn wait_for_surface_click(surface: &mut Surface) -> Result<()> {
  let Ok(began) = SystemMonotonicClock::observe();

  for _ in 0..4096 {
    let Ok(events) = surface.pointer_events();

    for event in events {
      match event {
        PointerEvent::Down { .. } => return Ok(()),
        PointerEvent::Moved { .. }
        | PointerEvent::Scrolled { .. }
        | PointerEvent::Pinched { .. }
        | PointerEvent::Up
        | PointerEvent::Cancelled
        | PointerEvent::Left => {}
      }
    }

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(began);
    let remaining = Duration::from_secs(5).within_limits_subtract(elapsed);

    match remaining.cmp(&Duration::ZERO) {
      std::cmp::Ordering::Equal | std::cmp::Ordering::Less => break,
      std::cmp::Ordering::Greater => {}
    }

    surface.perform(Surface::wait(&[], Some(remaining)))?;
  }

  Err(Failure::from(
    "timed out waiting for UI surface pointer click",
  ))
}

fn measure_click(
  mode: PaintMode,
  host: &host::Host,
  surface: &mut Surface,
  state: &mut ListState,
) -> Result<EndToEndFeedback> {
  let Ok(input_at) = SystemMonotonicClock::observe();
  host.send(host::Event::Click)?;
  wait_for_surface_click(surface)?;
  let Ok(dispatched_at) = SystemMonotonicClock::observe();
  let (next, active) = measure_active(mode, surface, state)?;

  let Ok(committed_at) = SystemMonotonicClock::observe();
  let expected = match active {
    RowActive::On => PIXEL_ON,
    RowActive::Off => PIXEL_OFF,
  };
  host.await_pixel(next, expected)?;
  let Ok(output_at) = SystemMonotonicClock::observe();
  feedback([input_at, dispatched_at, committed_at, output_at])
}

fn feedback(
  [input_at, dispatched_at, committed_at, output_at]: [Instant; 4],
) -> Result<EndToEndFeedback> {
  let since_input = |at: Instant| {
    at.checked_duration_since(input_at)
      .ok_or("clock reversed before input")
  };
  let dispatched = since_input(dispatched_at)?;
  let committed = since_input(committed_at)?;
  let output = since_input(output_at)?;
  let Ok(parsed) = EndToEndFeedback::from_timestamps(FeedbackTimestamps {
    input: Duration::ZERO,
    dispatched,
    committed,
    output,
  });

  parsed.ok_or_else(|| Failure::from("non-monotonic benchmark timestamps"))
}

fn measure_active(
  mode: PaintMode,
  surface: &mut Surface,
  state: &mut ListState,
) -> Result<(u32, RowActive)> {
  let [previous, next] = state.advance()?;
  let item = state.row(next)?;

  (mode.paint)(surface, state, [previous, next])?;

  Ok((next, item.active))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scheduled {
  running_ns: u64,
  runnable_ns: u64,
  slices: u64,
}

impl Scheduled {
  fn parse(text: &str) -> std::result::Result<Option<Self>, Never> {
    let mut counters = text
      .split_whitespace()
      .map(|field| match field.parse::<u64>() {
        Ok(value) => Some(value),
        Err(_invalid_counter) => None,
      });
    let fields = (
      counters.next().flatten(),
      counters.next().flatten(),
      counters.next().flatten(),
    );
    Ok(
      fields
        .0
        .zip(fields.1)
        .zip(fields.2)
        .map(|((running_ns, runnable_ns), slices)| Self {
          running_ns,
          runnable_ns,
          slices,
        }),
    )
  }

  fn read(path: &Path) -> std::result::Result<Option<Self>, Never> {
    match LocalFiles::run(filesystem::read_text(path)) {
      Ok(text) => Self::parse(&text),
      Err(_schedstat_unavailable) => Ok(None),
    }
  }

  fn change(
    before: Option<Self>,
    after: Option<Self>,
  ) -> std::result::Result<Option<Self>, Never> {
    Ok(before.zip(after).and_then(|(old, new)| {
      let running_ns = new.running_ns.checked_sub(old.running_ns)?;
      let runnable_ns = new.runnable_ns.checked_sub(old.runnable_ns)?;
      let slices = new.slices.checked_sub(old.slices)?;
      Some(Self {
        running_ns,
        runnable_ns,
        slices,
      })
    }))
  }
}

#[test]
fn scheduler_counters_require_two_complete_ordered_readings() {
  let Ok(before) = Scheduled::parse("10 200 4");
  let Ok(after) = Scheduled::parse("17 202 7\n");
  assert_eq!(
    Scheduled::change(before, after),
    Ok(Some(Scheduled {
      running_ns: 7,
      runnable_ns: 2,
      slices: 3
    }))
  );
  assert_eq!(Scheduled::change(after, before), Ok(None));
  assert_eq!(Scheduled::change(None, after), Ok(None));
  assert_eq!(Scheduled::parse("9 0"), Ok(None));
  assert_eq!(Scheduled::parse("9 -1 4"), Ok(None));
}

fn run_mode(mode: PaintMode) -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("stateful-feedback"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut server = super::benchmark_server(directory, Some(&socket))?;
  let (mut surface, connection) = server.drawing()?;
  let window = Window {
    app_id: "stateful-feedback-benchmark".to_owned(),
    title: "Stateful feedback benchmark".to_owned(),
  };
  surface.perform(Surface::show_window_sized(&window, SURFACE_SIZE))?;

  let Ok(points) = host_indicator_points();
  host.watch_pixels(points)?;
  let mut state = ListState::default();
  paint_full(&mut surface, &state)?;
  let _mapped = connection.roundtrip()?;
  host.await_pixel(0, PIXEL_OFF)?;

  host.send(host::Event::Enter { x: 100.0, y: 100.0 })?;
  let _entered = connection.roundtrip()?;
  let Ok(entered_events) = surface.pointer_events();
  drop(entered_events);

  let Ok(pid) = server.process.id();
  sample_clicks(mode, pid, &host, &mut surface, &mut state)?;

  drop(surface);
  server.stop()?;
  host.stop()
}

fn sample_clicks(
  mode: PaintMode,
  pid: u32,
  host: &host::Host,
  surface: &mut Surface,
  state: &mut ListState,
) -> Result<()> {
  let mode_name = mode.name;
  let mut budget = FeedbackBudget::new(SAMPLES)?;
  let compositor = std::path::PathBuf::from(format!("/proc/{pid}/schedstat"));
  let tasks = [
    Path::new("/proc/thread-self/schedstat"),
    compositor.as_path(),
  ];
  let Ok(scheduling) = WorkerBudget::new(Scheduled::read, Scheduled::change);
  let before = tasks.map(|task| scheduling.snapshot(task));

  for _ in 0..SAMPLES {
    let stages = measure_click(mode, host, surface, state)?;
    let Ok(()) = budget.record(stages);
  }

  let after = tasks.map(|task| scheduling.snapshot(task));

  for ((Ok(start), Ok(end)), task) in before.into_iter().zip(after).zip(["client", "compositor"])
  {
    let Ok(cost) = scheduling.compare(start, end);

    match cost {
      Some(delta) => println!(
        "stateful_ui[{mode_name}] {task} n={SAMPLES} cpu={:?} runnable_wait={:?} slices={}",
        Duration::from_nanos(delta.running_ns),
        Duration::from_nanos(delta.runnable_ns),
        delta.slices
      ),
      None => println!("stateful_ui[{mode_name}] {task} scheduler counters unavailable"),
    }
  }

  let Ok(rows) = budget.finish();

  for row in rows {
    println!("stateful_ui[{mode_name}] {row}");
  }

  Ok(())
}

#[test]
#[ignore = "opt-in end-to-end stateful UI input-to-pixel benchmark"]
fn benchmark_stateful_ui_feedback() -> Result<()> {
  compare_paint_modes()
}

fn compare_paint_modes() -> Result<()> {
  run_mode(PaintMode {
    name: "full_redraw",
    paint: |surface, state, _| paint_full(surface, state),
  })?;
  run_mode(PaintMode {
    name: "retained_dirty_rows",
    paint: paint_dirty_rows,
  })
}

#[test]
fn dirty_rows_cover_every_changed_label() -> Result<()> {
  let mut state = ListState::default();
  let mut expected = all_shapes(&state)?;

  for _ in 0..ROWS.within_limits_multiply(3) {
    let [old, new] = state.advance()?;

    replace_rows(&state, [old, new], &mut expected)?;
    let all = all_shapes(&state)?;
    assert_eq!(expected, all);
  }

  Ok(())
}

fn replace_rows(state: &ListState, changed_rows: [u32; 2], expected: &mut [Shape]) -> Result<()> {
  for row in changed_rows {
    let changed = row_shapes(state, row)?;
    let Ok(width) = console_core_number_conversion::fixed_index(changed.len());
    let first = u64::from(row).within_limits_multiply(width);
    let Ok(start) = index(first);
    let Ok(end) = index(first.within_limits_add(width));
    let destination = expected
      .get_mut(start..end)
      .ok_or("row outside the full scene")?;

    for (slot, shape) in destination.iter_mut().zip(changed) {
      *slot = shape;
    }
  }

  Ok(())
}

#[doc = "Pin the test and its children to one CPU for a reproducible contention run."]
#[test]
#[ignore = "opt-in nested compositor with a competing CPU worker"]
fn benchmark_contended_stateful_ui_feedback() -> Result<()> {
  use console_program_lifetime::threads::{LocalThreads, spawn};
  use std::sync::mpsc::sync_channel;
  use std::thread::Builder;

  let (stop, ending) = sync_channel::<()>(0);
  let (ready, started) = sync_channel(1);
  let worker = LocalThreads::run(spawn(Builder::new(), move || {
    let Ok(began) = SystemMonotonicClock::observe();
    let _sent = ready.send(());
    let Ok(elapsed) = compete(ending, began);
    elapsed
  }))?;
  started.recv_timeout(Duration::from_secs(5))?;
  let result = compare_paint_modes();
  drop(stop);
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "The worker checks cancellation every 4096 arithmetic operations and independently expires after 60 seconds."
    )
  )]
  let elapsed = worker.join().map_err(|_| "load worker failed")?;

  match elapsed.as_secs() {
    0..=59 => result,
    60.. => Err(Failure::from("load expired before the experiment ended")),
  }
}

fn compete(
  ending: std::sync::mpsc::Receiver<()>,
  began: console_waiting::clock::Instant,
) -> std::result::Result<Duration, Never> {
  use std::sync::mpsc::TryRecvError;

  for _ in 0..u32::MAX {
    let Ok(()) = compute_batch();

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(began);

    match ending.try_recv() {
      Err(TryRecvError::Empty) => match elapsed.as_secs() {
        0..=59 => continue,
        60.. => return Ok(elapsed),
      },
      Ok(()) | Err(TryRecvError::Disconnected) => return Ok(elapsed),
    }
  }

  Ok(Duration::MAX)
}

fn compute_batch() -> std::result::Result<(), Never> {
  for n in 0..4096_u32 {
    std::hint::black_box(n.wrapping_mul(31));
  }

  Ok(())
}
