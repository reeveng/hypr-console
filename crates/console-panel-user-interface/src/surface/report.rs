//! Describe the targets and content of a completed panel.

use super::navigation::row_highlight;
use super::{Highlight, Lands, Opened, Owner, Panelled, State, nth};
use crate::description;
use crate::page::{Bare, Beside, Heading, Row, Wears};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::Shape;
use console_draw_surface::KeyboardFocus;
use std::collections::BTreeMap;

fn drawn_in(panelled: &Panelled, at: u32) -> Result<Vec<String>, Never> {
  let band = panelled
    .touching
    .iter()
    .find(|touching| touching.lands == Lands::Row(at));

  let band_3 = match band {
    Some(band_2) => band_2.panel,
    None => return Ok(Vec::new()),
  };

  let Ok(bounds) = band_3.bounds();

  Ok(
    panelled
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        Shape::Text(text) => Some(text),
        Shape::Panel(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Line(_)
        | Shape::Clip(_) => None,
      })
      .reject(|text| !(bounds.y0..bounds.y1).contains(&text.at.y))
      .map(|text| text.said.clone())
      .collect(),
  )
}

pub(crate) fn what_it_drew(
  state: &State,
  panelled: &Panelled,
  rows: &[Row],
  room: (i32, i32),
) -> Result<description::Description, Never> {
  let Ok((card, on_rows)) = described_spots(panelled);
  let Ok(lines) = described_rows(state, panelled, rows, on_rows);
  let Ok(whose) = crate::whose::name();
  let Ok(page) = nth(&state.pages, state.here);

  Ok(description::Description {
    panel: whose,
    tab: match page {
      Some(page_2) => page_2.title.clone(),
      None => String::new(),
    },
    out: match state.opened {
      Opened::Expanded => description::Output::Yes,
      Opened::No => description::Output::No,
    },
    room,
    spots: card,
    lines,
    presses: 0,
    keyboard: KeyboardFocus::Elsewhere,
  })
}

type RowSpots = BTreeMap<u32, Vec<description::Spot>>;

fn described_spots(panelled: &Panelled) -> Result<(Vec<description::Spot>, RowSpots), Never> {
  let mut card: Vec<description::Spot> = Vec::new();
  let mut on_rows: RowSpots = BTreeMap::new();

  for touching in &panelled.touching {
    let Ok((name, whose)) = touching.lands.label_and_owner();
    let Ok(across) = fitted::<u32, i32>(touching.panel.size.width);
    let Ok(down) = fitted::<u32, i32>(touching.panel.size.height);

    let spot = description::Spot {
      name: name.to_string(),
      at: (touching.panel.at.x, touching.panel.at.y),
      big: (across, down),
      scrolls: match whose {
        Owner::Card => description::Scrolls::No,
        Owner::Row(_) => description::Scrolls::Yes,
      },
    };

    match whose {
      Owner::Card => card.push(spot),
      Owner::Row(at) => on_rows.entry(at).or_default().push(spot),
    }
  }

  Ok((card, on_rows))
}

fn described_rows(
  state: &State,
  panelled: &Panelled,
  rows: &[Row],
  on_rows: RowSpots,
) -> Result<Vec<description::Line>, Never> {
  let mut lines = Vec::new();

  for (at, spots) in on_rows {
    let Ok(found) = nth(rows, at);

    let row = match found {
      Some(row) => row,
      None => continue,
    };
    let Ok(line) = described_row(state, panelled, row, at, spots);
    lines.push(line);
  }

  Ok(lines)
}

fn row_flags(row: &Row) -> Result<(description::Bare, description::Heading), Never> {
  let Ok(bare) = crate::page::bare(row);
  let Ok(heading) = row.heading();
  let label = match bare {
    Bare::Yes => description::Bare::Yes,
    Bare::No => description::Bare::No,
  };
  let title = match heading {
    Heading::Yes => description::Heading::Yes,
    Heading::No => description::Heading::No,
  };
  Ok((label, title))
}

fn row_offers(row: &Row) -> Result<description::Offers, Never> {
  let Ok(wears) = crate::page::wears(row);
  Ok(match wears {
    Wears::WhatElse => description::Offers::Yes,
    Wears::None => description::Offers::No,
  })
}

fn described_row(
  state: &State,
  panelled: &Panelled,
  row: &Row,
  at: u32,
  spots: Vec<description::Spot>,
) -> Result<description::Line, Never> {
  let Ok((bare, heading)) = row_flags(row);
  let Ok(offers) = row_offers(row);
  let Ok(drew) = drawn_in(panelled, at);
  let Ok(highlight) = row_highlight(state, row, at);

  Ok(description::Line {
    at,
    says: row.says.clone(),
    aside: row.aside.clone(),
    offers,
    bare,
    heading,
    standing: match (highlight, state.beside) {
      (Highlight::Yes, Beside::Yes) => description::Standing::Beside,
      (Highlight::Yes, Beside::No) => description::Standing::On,
      (Highlight::No, _) => description::Standing::No,
    },
    spots,
    cells: row.cells.iter().map(|cell| cell.says.clone()).collect(),
    drew,
  })
}
