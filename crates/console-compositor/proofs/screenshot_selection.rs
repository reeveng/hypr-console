//! `just kani-laws console-compositor --harness screenshot_selection`
//!
//! Reference model for Print Screen. One output's history is ordered by actual
//! presentation time, in the same clock as keypresses. Its retained entries
//! contain immutable pixels. A presentation at the keypress timestamp is
//! eligible. Each frame has two symbolic pixels so the model can check that a
//! crop selected later comes from the same pixels shown in the selector.

use console_core_never::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Presented {
  at: u64,
  pixels: [u32; 2],
}

#[derive(Debug, PartialEq, Eq)]
struct HistoryUnavailable;

#[derive(Debug, PartialEq, Eq)]
struct Selection(Presented);

enum Column {
  Left,
  Right,
}

impl Selection {
  fn begin(pressed_at: u64, history: &[Presented]) -> Result<Self, HistoryUnavailable> {
    let frame = history.iter().rev().find(|frame| frame.at <= pressed_at);
    match frame {
      Some(frame) => Ok(Self(*frame)),
      None => Err(HistoryUnavailable),
    }
  }

  fn preview(&self) -> Result<&Presented, Never> {
    Ok(&self.0)
  }

  fn finish(self, column: Column) -> Result<u32, Never> {
    let [left, right] = self.0.pixels;
    Ok(match column {
      Column::Left => left,
      Column::Right => right,
    })
  }
}

#[kani::proof]
#[kani::unwind(9)]
fn a_press_selects_the_latest_presentation_at_or_before_it() {
  let [first, second, third, press]: [u64; 4] = kani::any();
  kani::assume(first < second && second < third);
  let oldest = Presented {
    at: first,
    pixels: kani::any(),
  };
  let middle = Presented {
    at: second,
    pixels: kani::any(),
  };
  let newest = Presented {
    at: third,
    pixels: kani::any(),
  };

  let expected = if press < first {
    Err(HistoryUnavailable)
  } else if press < second {
    Ok(Selection(oldest))
  } else if press < third {
    Ok(Selection(middle))
  } else {
    Ok(Selection(newest))
  };

  assert_eq!(Selection::begin(press, &[oldest, middle, newest]), expected);
  assert_eq!(Selection::begin(press, &[]), Err(HistoryUnavailable));
  kani::cover!(press < first);
  kani::cover!(press == second);
}

#[kani::proof]
#[kani::unwind(9)]
fn preview_and_saved_crop_keep_the_keypress_pixels_after_history_advances() {
  let [visible_at, press, next_at, overlay_at]: [u64; 4] = kani::any();
  kani::assume(visible_at <= press && press < next_at && next_at < overlay_at);
  let visible = Presented {
    at: visible_at,
    pixels: kani::any(),
  };
  let next = Presented {
    at: next_at,
    pixels: kani::any(),
  };
  let overlay = Presented {
    at: overlay_at,
    pixels: kani::any(),
  };

  let mut history = [visible, next];
  let selection = Selection::begin(press, &history).unwrap();
  history = [next, overlay];
  assert_eq!(Selection::begin(press, &history), Err(HistoryUnavailable));

  let Ok(preview) = selection.preview();
  assert_eq!(*preview, visible);

  let [left, right] = visible.pixels;
  let (column, expected) = if kani::any() {
    (Column::Left, left)
  } else {
    (Column::Right, right)
  };
  let Ok(saved) = selection.finish(column);
  assert_eq!(saved, expected);
  kani::cover!(
    visible.pixels != next.pixels && visible.pixels != overlay.pixels && left != right
  );
}
