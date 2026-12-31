//! Identical offscreen trial on the host and in the native preview. Each row has
//! its own borrowed screen so a dirty repaint cannot touch a neighbouring row.
//! Only the clock and the destination of the finished report vary by platform.
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_geometry::{Point, Size};
use console_core_interaction_measurements::list::{
  INDICATOR_HEIGHT, INDICATOR_WIDTH, INDICATOR_X, INDICATOR_Y_OFFSET, ListState, ROW_HEIGHT,
  ROWS, RowActive, SAMPLES, WIDTH,
};
use console_core_interaction_measurements::{
  EndToEndFeedback, FeedbackBudget, FeedbackTimestamps, StageSnapshot,
};
use console_core_never::Never;
use console_core_number_conversion::{index, indices};
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_time::Duration;
use console_kernel::events::KeyEdge;
use console_operating_system_consoleos::display::{DARK, LIT, Panel, Pixels, Screen};
use console_operating_system_consoleos::input::{BootReport, KeyQueue};
use core::fmt::{self, Write};
use core::hint::black_box;

const ROW_PIXELS: u32 = WIDTH * ROW_HEIGHT;
const DOWN: u8 = 0x51;

#[derive(Debug)]
pub(crate) enum Failure {
  Clock,
  Capacity,
  Input,
  Drawing,
  Pixel,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Mode {
  Full,
  Changed,
}

impl Mode {
  pub(crate) const BOTH: [Self; 2] = [Self::Full, Self::Changed];

  fn rows(self, changed: [u32; 2]) -> Result<impl Iterator<Item = u32>, Never> {
    let (all, pair) = match self {
      Self::Full => (0..ROWS, None),
      Self::Changed => (0..0, Some(changed)),
    };
    Ok(all.chain(pair.into_iter().flatten()))
  }
}

struct Label<'a, 'pixels> {
  screen: &'a mut Screen<'pixels>,
  x: u64,
}

impl Write for Label<'_, '_> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    for character in text.chars() {
      let Ok(()) = self
        .screen
        .letter(Point { x: self.x, y: 20 }, character, 2, LIT);
      self.x = self.x.within_limits_add(16);
    }

    Ok(())
  }
}

fn paint(pixels: &mut [u32], state: &ListState, row: u32) -> Result<(), Failure> {
  let panel = Panel {
    width: Pixels(u64::from(WIDTH)),
    height: Pixels(u64::from(ROW_HEIGHT)),
    scan_line: Pixels(u64::from(WIDTH)),
  };
  let mut screen = Screen::new(pixels, panel).map_err(|_| Failure::Drawing)?;
  let item = state.row(row).map_err(|_| Failure::Drawing)?;
  let Ok(selected) = state.selected();
  let Ok(selection) = Identity::SCHEMA.equivalent(&selected, &row);
  let fill = match selection {
    Equivalence::Equal => 0x00304060,
    Equivalence::Different => 0x00202020,
  };
  let Ok(()) = screen.rectangle(
    Point { x: 12, y: 6 },
    Size {
      width: 776,
      height: 48,
    },
    fill,
  );
  let Ok(()) = paint_indicator(&mut screen, item.active);
  let mut label = Label {
    screen: &mut screen,
    x: 28,
  };
  write!(label, "{item}").map_err(|_| Failure::Drawing)
}

fn paint_indicator(screen: &mut Screen<'_>, active: RowActive) -> Result<(), Never> {
  let indicator = match active {
    RowActive::On => LIT,
    RowActive::Off => DARK,
  };
  screen.rectangle(
    Point {
      x: u64::from(INDICATOR_X),
      y: u64::from(INDICATOR_Y_OFFSET),
    },
    Size {
      width: u64::from(INDICATOR_WIDTH),
      height: u64::from(INDICATOR_HEIGHT),
    },
    indicator,
  )
}

#[cfg_attr(
  all(target_os = "uefi", dylint_lib = "explicit066_no_heap_after_init"),
  expect(
    explicit066_no_heap_after_init,
    reason = "The preview reserves two fixed-size software frames during trial setup before admitting any input."
  )
)]
fn buffer() -> Result<Vec<u32>, Failure> {
  const PIXELS: u32 = ROWS * ROW_PIXELS;
  let Ok(count) = index(PIXELS);
  let mut pixels = Vec::new();
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "The size is the constant product of the fixed workload dimensions."
    )
  )]
  pixels
    .try_reserve_exact(count)
    .map_err(|_| Failure::Capacity)?;
  pixels.resize(count.min(pixels.capacity()), DARK);
  Ok(pixels)
}

struct Trial {
  input: KeyQueue<1>,
  state: ListState,
  client: Vec<u32>,
  host: Vec<u32>,
}

impl Trial {
  fn prepare() -> Result<Self, Failure> {
    let Ok(input) = KeyQueue::new();
    let client = buffer()?;
    let host = buffer()?;
    let mut trial = Self {
      input,
      state: ListState::default(),
      client,
      host,
    };
    trial.paint_rows(0..ROWS)?;
    trial.present(0..ROWS)?;
    Ok(trial)
  }

  fn dispatch(&mut self, report: BootReport, expected: KeyEdge) -> Result<(), Failure> {
    self.input.offer(report).map_err(|_| Failure::Input)?;
    let Ok(event) = self.input.take();
    let delivered = event.map(|change| (change.code, change.edge));
    let Ok(result) = Identity::SCHEMA.equivalent(&delivered, &Some((u16::from(DOWN), expected)));

    match result {
      Equivalence::Equal => Ok(()),
      Equivalence::Different => Err(Failure::Input),
    }
  }

  fn paint_rows(&mut self, rows: impl Iterator<Item = u32>) -> Result<(), Failure> {
    for row in rows {
      let start = row.within_limits_multiply(ROW_PIXELS);
      let Ok(range) = indices(start..start.within_limits_add(ROW_PIXELS));
      let pixels = self.client.get_mut(range).ok_or(Failure::Drawing)?;
      paint(pixels, &self.state, row)?;
    }

    Ok(())
  }

  fn present(&mut self, rows: impl Iterator<Item = u32>) -> Result<(), Failure> {
    for row in rows {
      let start = row.within_limits_multiply(ROW_PIXELS);
      let Ok(range) = indices(start..start.within_limits_add(ROW_PIXELS));
      let source = self.client.get(range.clone()).ok_or(Failure::Drawing)?;
      let destination = self.host.get_mut(range).ok_or(Failure::Drawing)?;
      #[cfg_attr(
        dylint_lib = "explicit056_no_hidden_panic_api",
        expect(
          explicit056_no_hidden_panic_api,
          reason = "The source and destination were both sliced with the same checked row range."
        )
      )]
      destination.copy_from_slice(source);
    }

    self.verify()
  }

  fn verify(&self) -> Result<(), Failure> {
    let Ok(row) = self.state.selected();
    let item = self.state.row(row).map_err(|_| Failure::Drawing)?;
    const CENTER: u32 =
      (INDICATOR_Y_OFFSET + INDICATOR_HEIGHT / 2) * WIDTH + INDICATOR_X + INDICATOR_WIDTH / 2;
    let Ok(at) = index(
      row
        .within_limits_multiply(ROW_PIXELS)
        .within_limits_add(CENTER),
    );

    match (item.active, black_box(&self.host).get(at).copied()) {
      (RowActive::On, Some(LIT)) | (RowActive::Off, Some(DARK)) => Ok(()),
      (RowActive::On | RowActive::Off, Some(_) | None) => Err(Failure::Pixel),
    }
  }

  fn press(&mut self) -> Result<(), Failure> {
    let Ok(report) = BootReport::read(black_box([0, 0, DOWN, 0, 0, 0, 0, 0]));
    let press = report.ok_or(Failure::Input)?;
    self.dispatch(press, KeyEdge::Press)
  }

  fn redraw(&mut self, mode: Mode) -> Result<[u32; 2], Failure> {
    let changed = self.state.advance().map_err(|_| Failure::Drawing)?;
    let Ok(rows) = mode.rows(changed);
    self.paint_rows(rows)?;
    Ok(changed)
  }

  fn client_frame(
    &mut self,
    mode: Mode,
    now: &mut impl FnMut() -> Result<Duration, Failure>,
  ) -> Result<(Duration, Duration, [u32; 2]), Failure> {
    let input = now()?;
    self.press()?;
    let dispatched = now()?;
    let changed = self.redraw(mode)?;
    Ok((input, dispatched, changed))
  }

  fn measure(
    &mut self,
    mode: Mode,
    now: &mut impl FnMut() -> Result<Duration, Failure>,
  ) -> Result<EndToEndFeedback, Failure> {
    let (input, dispatched, changed) = self.client_frame(mode, now)?;
    let committed = now()?;
    let Ok(rows) = mode.rows(changed);
    self.present(rows)?;
    let output = now()?;
    self.dispatch(BootReport::EMPTY, KeyEdge::Release)?;
    let Ok(feedback) = EndToEndFeedback::from_timestamps(FeedbackTimestamps {
      input,
      dispatched,
      committed,
      output,
    });
    feedback.ok_or(Failure::Clock)
  }
}

pub(crate) fn benchmark(
  mode: Mode,
  mut now: impl FnMut() -> Result<Duration, Failure>,
) -> Result<[StageSnapshot; 4], Failure> {
  let mut budget = FeedbackBudget::new(SAMPLES).map_err(|_| Failure::Capacity)?;
  let mut trial = Trial::prepare()?;

  for _ in 0..SAMPLES {
    let sample = trial.measure(mode, &mut now)?;
    let Ok(()) = budget.record(sample);
  }

  let Ok(summary) = budget.finish();
  Ok(summary)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn changed_rows_match_each_full_frame_across_wraps() -> Result<(), Failure> {
    let mut full = Trial::prepare()?;
    let mut changed = Trial::prepare()?;

    for _ in 0..ROWS.within_limits_multiply(3) {
      let _full_sample = full.measure(Mode::Full, &mut || Ok(Duration::ZERO))?;
      let _changed_sample = changed.measure(Mode::Changed, &mut || Ok(Duration::ZERO))?;
      assert_eq!(full.host, changed.host);
    }

    Ok(())
  }

  #[test]
  fn a_stale_pixel_or_failed_clock_aborts_the_trial() -> Result<(), Failure> {
    let mut trial = Trial::prepare()?;
    let _changed = trial.state.advance().map_err(|_| Failure::Drawing)?;
    assert!(matches!(trial.present(0..0), Err(Failure::Pixel)));
    let mut times = [1, 3, 2, 4].into_iter();
    let mut clock = move || times.next().map(Duration::from_nanos).ok_or(Failure::Clock);
    assert!(matches!(
      benchmark(Mode::Changed, &mut clock),
      Err(Failure::Clock)
    ));
    Ok(())
  }
}
