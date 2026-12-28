//! End-to-end stateful UI input-to-pixel benchmark against the nested compositor.

use super::super::{Failure, LocalTemporaryDirectories, Result, host, private};
use super::report;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_color::Oklch;
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index};
use console_core_shapes::{Edge, Font, Panel, Round, Shape, Text, Weight};
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_draw_painting::{Frame, onto, over};
use console_operating_system::wayland::surface::retained::Area;
use console_operating_system::wayland::surface::{PointerEvent, Surface, Window};
use console_response_times::frames::{
  BudgetOutcome, EndToEndFeedback, FeedbackTimestamps, INPUT_FEEDBACK_BUDGET,
};
use console_waiting::clock::SystemMonotonicClock;

const ROWS: u32 = 8;
const ROW_HEIGHT: u32 = 60;
const SURFACE_SIZE: Size<u32> = Size {
  width: 800,
  height: ROWS * ROW_HEIGHT,
};
const INDICATOR_X: i32 = 680;
const INDICATOR_Y_OFFSET: i32 = 14;
const INDICATOR_WIDTH: u32 = 80;
const INDICATOR_HEIGHT: u32 = 32;
const SAMPLES: u32 = 1024;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowActive {
  Off,
  On,
}

impl RowActive {
  fn toggle(self) -> std::result::Result<Self, Never> {
    Ok(match self {
      Self::Off => Self::On,
      Self::On => Self::Off,
    })
  }

  fn fill(self) -> std::result::Result<Oklch, Never> {
    Ok(match self {
      Self::On => Oklch::WHITE,
      Self::Off => Oklch::BLACK,
    })
  }

  fn expected_pixel(self) -> std::result::Result<[u8; 4], Never> {
    Ok(match self {
      Self::On => PIXEL_ON,
      Self::Off => PIXEL_OFF,
    })
  }

  fn label(self) -> std::result::Result<&'static str, Never> {
    Ok(match self {
      Self::On => "Active",
      Self::Off => "Idle",
    })
  }
}

#[derive(Clone, Copy)]
enum PaintMode {
  FullRedraw,
  RetainedDirtyRows,
}

impl PaintMode {
  fn name(self) -> std::result::Result<&'static str, Never> {
    Ok(match self {
      Self::FullRedraw => "full_redraw",
      Self::RetainedDirtyRows => "retained_dirty_rows",
    })
  }
}

struct ListState {
  selected: u32,
  active: [RowActive; 8],
  turns: u64,
}

impl ListState {
  fn initial() -> std::result::Result<Self, Never> {
    Ok(Self {
      selected: 0,
      active: [RowActive::Off; 8],
      turns: 0,
    })
  }

  fn on_key(&mut self) -> std::result::Result<(u32, u32, RowActive), Never> {
    let previous = self.selected;
    let next = self.selected.wrapping_add(1).wrapping_rem(ROWS);
    self.selected = next;
    self.turns = self.turns.within_limits_add(1);
    let Ok(slot) = index(next);
    let toggled = match self.active.get_mut(slot) {
      Some(state) => {
        let Ok(flipped) = state.toggle();
        *state = flipped;
        flipped
      }
      None => RowActive::Off,
    };

    Ok((previous, next, toggled))
  }

  fn row_shapes(&self, row: u32) -> std::result::Result<Vec<Shape>, Never> {
    let Ok(slot) = index(row);
    let active = match self.active.get(slot).copied() {
      Some(state) => state,
      None => RowActive::Off,
    };
    let Ok(y) = fitted::<_, i32>(row.within_limits_multiply(ROW_HEIGHT));
    let is_selected = Equality::from(self.selected == row);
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
    let Ok(indicator_fill) = active.fill();
    let Ok(status) = active.label();
    let row_number = row.within_limits_add(1);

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
          x: INDICATOR_X,
          y: y.within_limits_add(INDICATOR_Y_OFFSET),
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
        said: format!("Item {row_number} — {status} (#{})", self.turns),
        weight,
        font: Font {
          family: "Noto Sans".to_owned(),
          height: 18,
        },
        ink: INK_COLOR,
      }),
    ])
  }

  fn all_shapes(&self) -> std::result::Result<Vec<Shape>, Never> {
    let mut shapes = Vec::new();

    for row in 0..ROWS {
      let Ok(mut row_items) = self.row_shapes(row);
      shapes.append(&mut row_items);
    }

    Ok(shapes)
  }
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
  let logical_x = INDICATOR_X
    .unsigned_abs()
    .within_limits_add(INDICATOR_WIDTH.div_euclid(2));

  for row in 0..ROWS {
    let logical_y = row
      .within_limits_multiply(ROW_HEIGHT)
      .within_limits_add(INDICATOR_Y_OFFSET.unsigned_abs())
      .within_limits_add(INDICATOR_HEIGHT.div_euclid(2));
    points.push(Point {
      x: logical_x.div_euclid(2),
      y: logical_y.div_euclid(2),
    });
  }

  Ok(points)
}

fn paint_full(surface: &mut Surface, state: &ListState) -> Result<()> {
  let Ok(shapes) = state.all_shapes();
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

  match fault {
    Some(message) => Err(Failure::from(message)),
    None => Ok(()),
  }
}

fn paint_dirty_rows(surface: &mut Surface, state: &ListState, changed: [u32; 2]) -> Result<()> {
  let [first, second] = changed;
  let Ok(mut shapes) = state.row_shapes(first);

  match Equality::from(first == second) {
    Equality::Equal => {}
    Equality::Unequal => {
      let Ok(mut second_shapes) = state.row_shapes(second);
      shapes.append(&mut second_shapes);
    }
  }

  let mut fault: Option<String> = None;
  let draw = Surface::draw_retained_with(|retained, device, error: &mut Option<String>| {
    let Ok(first_area) = row_area(first, device);
    let Ok(second_area) = row_area(second, device);
    let Ok(damage) = first_area.union(second_area);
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
    let clicked = events
      .into_iter()
      .any(|event| matches!(event, PointerEvent::Down { .. }));

    match Equality::from(clicked) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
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
  let Ok(expected) = active.expected_pixel();
  host.await_pixel(next, expected)?;
  let Ok(output_at) = SystemMonotonicClock::observe();
  let Ok(parsed) = EndToEndFeedback::from_timestamps(FeedbackTimestamps {
    input: Duration::ZERO,
    dispatched: dispatched_at.duration_since(input_at),
    committed: committed_at.duration_since(input_at),
    output: output_at.duration_since(input_at),
  });

  parsed.ok_or_else(|| Failure::from("non-monotonic benchmark timestamps"))
}

fn measure_active(
  mode: PaintMode,
  surface: &mut Surface,
  state: &mut ListState,
) -> Result<(u32, RowActive)> {
  let Ok((previous, next, active)) = state.on_key();

  match mode {
    PaintMode::FullRedraw => paint_full(surface, state)?,
    PaintMode::RetainedDirtyRows => paint_dirty_rows(surface, state, [previous, next])?,
  }

  Ok((next, active))
}

fn run_mode(mode: PaintMode) -> Result<()> {
  let Ok(mode_name) = mode.name();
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
  let Ok(mut state) = ListState::initial();
  paint_full(&mut surface, &state)?;
  let _mapped = connection.roundtrip()?;
  host.await_pixel(0, PIXEL_OFF)?;

  host.send(host::Event::Enter { x: 100.0, y: 100.0 })?;
  let _entered = connection.roundtrip()?;
  let Ok(entered_events) = surface.pointer_events();
  drop(entered_events);

  let mut deliveries = Vec::new();
  let mut clients = Vec::new();
  let mut compositings = Vec::new();
  let mut totals = Vec::new();
  let mut over_1ms: u64 = 0;

  for _ in 0..SAMPLES {
    let stages = measure_click(mode, &host, &mut surface, &mut state)?;
    let Ok(total) = stages.total();
    let Ok(outcome) = stages.outcome();

    match outcome {
      BudgetOutcome::WithinBudget => {}
      BudgetOutcome::OverBudget => over_1ms = over_1ms.within_limits_add(1),
    }

    deliveries.push(stages.delivery);
    clients.push(stages.client);
    compositings.push(stages.compositing);
    totals.push(total);
  }

  let Ok(client_over_1ms) = fixed_index(
    clients
      .iter()
      .reject(|elapsed| **elapsed <= INPUT_FEEDBACK_BUDGET)
      .count(),
  );
  println!(
    "stateful_ui[{mode_name}]: end_to_end_over_1ms={over_1ms}/{SAMPLES} client_over_1ms={client_over_1ms}/{SAMPLES}"
  );
  report(
    &format!("stateful_ui[{mode_name}] input->dispatch"),
    &mut deliveries,
  )?;
  report(
    &format!("stateful_ui[{mode_name}] dispatch->commit (state+paint)"),
    &mut clients,
  )?;
  report(
    &format!("stateful_ui[{mode_name}] commit->host pixel"),
    &mut compositings,
  )?;
  report(
    &format!("stateful_ui[{mode_name}] END-TO-END input->host pixel"),
    &mut totals,
  )?;

  drop(surface);
  server.stop()?;
  host.stop()
}

#[test]
#[ignore = "opt-in end-to-end stateful UI input-to-pixel benchmark"]
fn benchmark_stateful_ui_feedback() -> Result<()> {
  run_mode(PaintMode::FullRedraw)?;
  run_mode(PaintMode::RetainedDirtyRows)
}
