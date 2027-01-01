//! Measure tab and row labels and retain only the visual inputs to each cached result.

use super::editing::measured_line;
use super::labels::label_size;
use super::{ANYTHING_WIDE, NO_ROOM, State, font, glyphs};
use crate::marks;
use crate::page::{Page, Row};
use console_core_fonts::TextStyle;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_shapes::Weight;
use console_draw_painting::Run;
use std::cell::RefCell;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MeasuredTab {
  pub(super) title: Size<u32>,
  pub(super) chosen: Size<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MeasuredRow {
  pub(super) says: Size<u32>,
  pub(super) aside: Size<u32>,
  pub(super) less: Size<u32>,
  pub(super) more: Size<u32>,
  pub(super) cells: Vec<Size<u32>>,
  pub(super) presses: Vec<Size<u32>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum RowIdentity {
  Key(String),
  Position(u64),
}

impl RowIdentity {
  #[must_use]
  pub(super) fn of(row: &Row, at: u64) -> Result<Self, Never> {
    Ok(
      row
        .key
        .as_ref()
        .map_or(Self::Position(at), |key| Self::Key(key.clone())),
    )
  }
}

#[doc = "Measure labels without keeping a handler, actor or picture alive."]
pub(super) struct RowLabels {
  wide: u32,
  says: String,
  aside: String,
  weight: Weight,
  ends: Option<(String, String)>,
  cells: Vec<String>,
  presses: Vec<crate::page::Face>,
}

impl RowLabels {
  pub(super) fn capture(row: &Row, wide: u32) -> Result<Self, Never> {
    let Ok(weight) = weight_of(row);
    Ok(Self {
      wide,
      says: row.says.clone(),
      aside: row.aside.clone(),
      weight,
      ends: row.ends.clone(),
      cells: row.cells.iter().map(|cell| cell.says.clone()).collect(),
      presses: row
        .buttons
        .iter()
        .flat_map(|buttons| &buttons.presses)
        .map(|press| press.face)
        .collect(),
    })
  }

  pub(super) fn matches(&self, row: &Row, wide: u32) -> Result<crate::page::Same, Never> {
    let Ok(weight) = weight_of(row);
    let labels = (self.wide, self.weight, &self.says, &self.aside, &self.ends);
    let current = (wide, weight, &row.says, &row.aside, &row.ends);

    match crate::page::Same::from(labels == current) {
      crate::page::Same::No => return Ok(crate::page::Same::No),
      crate::page::Same::Yes => {}
    }

    let cells = self
      .cells
      .iter()
      .eq(row.cells.iter().map(|cell| &cell.says));

    match crate::page::Same::from(cells) {
      crate::page::Same::No => return Ok(crate::page::Same::No),
      crate::page::Same::Yes => {}
    }

    let same = self.presses.iter().copied().eq(
      row
        .buttons
        .iter()
        .flat_map(|buttons| &buttons.presses)
        .map(|press| press.face),
    );
    Ok(crate::page::Same::from(same))
  }
}

pub(super) struct CachedRow {
  labels: RowLabels,
  measured: MeasuredRow,
  used: bool,
}

impl CachedRow {
  fn new(row: &Row, wide: u32) -> Result<Self, Never> {
    let Ok(labels) = RowLabels::capture(row, wide);
    let Ok(measured) = measure_row(&labels);
    Ok(Self {
      labels,
      measured,
      used: true,
    })
  }
}

impl Measured<'_> {
  pub(super) fn finish_frame(&self) -> Result<(), Never> {
    let _a_nested_view_keeps_its_measurements = self
      .rows
      .try_borrow_mut()
      .map(|mut cache| cache.retain(|_, entry| std::mem::take(&mut entry.used)));
    Ok(())
  }
}

pub(super) type RowMeasurements = RefCell<BTreeMap<RowIdentity, CachedRow>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MeasuredMarks {
  pub(super) shut: Size<u32>,
  pub(super) before: Size<u32>,
  pub(super) after: Size<u32>,
  pub(super) into: Size<u32>,
  pub(super) offers: Size<u32>,
}

pub(crate) struct Measured<'a> {
  pub(super) tabs: &'a [MeasuredTab],
  pub(super) rows: &'a RowMeasurements,
  pub(super) marks: MeasuredMarks,
  pub(super) typed: crate::field::Editing,
  pub(super) answers: Vec<Size<u32>>,
  pub(super) reveal: Size<u32>,
}

pub(super) fn sized_as(said: &str, weight: Weight, style: TextStyle) -> Result<Size<u32>, Never> {
  let Ok(font) = font(style);

  console_draw_painting::measure_text(
    Run {
      said,
      weight,
      width: ANYTHING_WIDE,
    },
    &font,
  )
}

pub(super) fn weight_of(row: &Row) -> Result<Weight, Never> {
  Ok(match row.naming.then_some(Weight::Bold) {
    Some(heading) => heading,
    None => Weight::Plain,
  })
}

pub(super) fn measure_tabs(pages: &[Page], wide: u32) -> Result<Vec<MeasuredTab>, Never> {
  let mut measured = Vec::new();
  let font = font(TextStyle::Headline)?;

  for page in pages {
    let run = Run {
      said: &page.title,
      weight: Weight::Plain,
      width: wide,
    };
    let title = console_draw_painting::measure_text(run, &font)?;

    let run_2 = Run {
      said: &page.title,
      weight: Weight::Bold,
      width: wide,
    };
    let chosen = console_draw_painting::measure_text(run_2, &font)?;

    measured.push(MeasuredTab { title, chosen });
  }

  Ok(measured)
}

#[doc = "Measure natural widths before wrapping, since the controls determine the available space."]
fn measure_row(row: &RowLabels) -> Result<MeasuredRow, Never> {
  let Ok(row_font) = font(TextStyle::Body);
  let Ok(aside_font) = font(TextStyle::Callout);

  let weight = row.weight;

  let Ok(says) = label_size(&row.says, weight, &row_font);
  let Ok(aside) = label_size(&row.aside, Weight::Plain, &aside_font);

  let Ok((less, more)) = crate::page::ends_text(row.ends.as_ref());
  let Ok(less_2) = sized_as(less, Weight::Bold, TextStyle::Body);
  let Ok(more_2) = sized_as(more, Weight::Bold, TextStyle::Body);

  let mut cells = Vec::new();

  for cell in &row.cells {
    let Ok(said) = sized_as(cell, weight, TextStyle::Body);

    cells.push(said);
  }

  let mut presses = Vec::new();
  let Ok(glyph_font) = glyphs();

  for face in &row.presses {
    let Ok(said) = match *face {
      crate::page::Face::Glyph(icon) => {
        let Ok(glyph) = icon.glyph();
        let run = Run {
          said: glyph,
          weight: Weight::Plain,
          width: row.wide,
        };

        console_draw_painting::measure_text(run, &glyph_font)
      }
      crate::page::Face::Swatch(_) => Ok(NO_ROOM),
      crate::page::Face::Written(says_2) => sized_as(says_2, Weight::Plain, TextStyle::Title),
    };

    presses.push(said);
  }

  Ok(MeasuredRow {
    says,
    aside,
    less: less_2,
    more: more_2,
    cells,
    presses,
  })
}

pub(super) fn measure_marks() -> Result<MeasuredMarks, Never> {
  let Ok(shut) = sized_as(marks::SHUT, Weight::Bold, TextStyle::Body);
  let Ok(before) = sized_as(marks::BEFORE, Weight::Bold, TextStyle::Body);
  let Ok(after) = sized_as(marks::AFTER, Weight::Bold, TextStyle::Body);
  let Ok(into) = sized_as(marks::INTO, Weight::Plain, TextStyle::Body);
  let Ok(offers) = sized_as(marks::ELSE, Weight::Bold, TextStyle::Body);

  Ok(MeasuredMarks {
    shut,
    before,
    after,
    into,
    offers,
  })
}

pub(super) fn measured_now<'a>(
  state: &State,
  tabs: &'a [MeasuredTab],
  rows: &'a RowMeasurements,
  marks: MeasuredMarks,
) -> Result<Measured<'a>, Never> {
  let Ok(typed) = measured_line(state);
  let Ok(answers) = measured_now_answers(state);

  let offered = measured_now_offered(state)?;

  let reveal = match offered {
    Some(says) => sized_as(says, Weight::Bold, TextStyle::Body)?,
    None => NO_ROOM,
  };

  Ok(Measured {
    tabs,
    rows,
    marks,
    typed,
    answers,
    reveal,
  })
}

fn measured_now_answers(state: &State) -> Result<Vec<Size<u32>>, Never> {
  let mut answers = Vec::new();

  match &state.sure {
    Some(sure) => {
      for says in &sure.answers {
        let Ok(said_2) = sized_as(says, Weight::Bold, TextStyle::Body);

        answers.push(said_2);
      }
    }
    None => {}
  }

  Ok(answers)
}

fn measured_now_offered(state: &State) -> Result<Option<&str>, Never> {
  Ok(match &state.asking {
    Some(asking) => asking.secret.offered()?,
    None => None,
  })
}

#[doc = "Mark visible runs during lookup so the frame retains them without copying a second set of keys."]
pub(super) fn cached_measurement<'a>(
  rows: &'a mut BTreeMap<RowIdentity, CachedRow>,
  row: &Row,
  identity: RowIdentity,
  wide: u32,
) -> Result<&'a MeasuredRow, Never> {
  use std::collections::btree_map::Entry;
  let cached = match rows.entry(identity) {
    Entry::Vacant(slot) => {
      let Ok(new) = CachedRow::new(row, wide);
      slot.insert(new)
    }
    Entry::Occupied(slot) => {
      let current = slot.into_mut();
      let Ok(same) = current.labels.matches(row, wide);

      match same {
        crate::page::Same::Yes => current.used = true,
        crate::page::Same::No => {
          let Ok(new) = CachedRow::new(row, wide);
          *current = new;
        }
      }

      current
    }
  };

  Ok(&cached.measured)
}
