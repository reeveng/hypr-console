//! Build the immediate-mode scene and input targets from the same visible rows.

use super::activation::selected_of;
use super::editing::{line_shapes, search_line};
use super::header::{TabWindow, header};
use super::measurement::Measured;
use super::navigation::row_highlight;
use super::pictures::{stage, zoom_on};
use super::prompts::{asked_about, question_shapes, sure_shapes};
use super::row::render_row;
use super::rows::{RowLayout, StackedText};
use super::viewport::scroll_limit;
use super::{
  Band, CARD_EDGE, CARD_ROUND, Card, Framing, Highlight, HitRegion, INSIDE_A_ROW, Lands, Leaving,
  OVER_ROWS, Opened, Panelled, RowPresentation, Standing, State, font, inside_left, inside_right,
  nth, pressed, scroll_room, width,
};
use crate::page::{Page, Row};
use crate::{fitting, strip};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Clip, Edge, Round, Shape, Text, Weight};

pub(crate) fn shapes(
  state: &State,
  card: &Card,
  fits: u32,
  measured: &Measured,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(card_wide_u) = fitted::<i32, u32>(card.width);
  let Ok(card_tall_u) = fitted::<i32, u32>(card.height);
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(inside_wide) = width(right.within_limits_subtract(left));

  let (round, fill, edge) = {
    let Ok(resolved) = shapes_wearing(state, wearing);
    resolved
  };

  shapes.push(Shape::Panel(console_core_shapes::Panel {
    at: Point {
      x: card.x,
      y: card.y,
    },
    size: Size {
      width: card_wide_u,
      height: card_tall_u,
    },
    round,
    fill,
    edge,
  }));

  let Ok(many) = fitted(state.pages.len());
  let Ok(run) = strip::visible_range(strip::Tabs {
    many,
    here: state.here,
    from: state.from_tab,
    fits,
  });
  let window = TabWindow {
    from: run.start,
    fits,
  };
  let Ok((header_shapes, header_touching)) = header(state, window, measured, card, wearing);

  touching.extend(header_touching);

  let over_the_rows = match state.opened {
    Opened::Expanded => header_shapes,
    Opened::No => {
      shapes.extend(header_shapes);

      Vec::new()
    }
  };

  let mut output = Panelled {
    shapes,
    touching,
    moving: None,
    scrollbar: None,
  };
  let Ok(dialog) = modal_shapes(state, measured, card, wearing);

  match dialog {
    Some((question, actions)) => {
      output.shapes.extend(question);
      output.touching.retain(|target| target.lands == Lands::Back);
      output.touching.extend(actions);
      return Ok(output);
    }
    None => {}
  }

  let view = PageDrawing {
    state,
    card,
    measured,
    wearing,
    left,
    width: inside_wide,
    card_width: card_wide_u,
  };
  let Ok(()) = view.draw(&mut output);

  let Ok(()) = measured.finish_frame();

  output.shapes.push(Shape::Clip(Clip::Lifted));
  output.shapes.extend(over_the_rows);
  let Ok(scrollbar) = list_scrollbar(state, card, &mut output.shapes, wearing);
  output.scrollbar = scrollbar;
  Ok(output)
}

fn modal_shapes(
  state: &State,
  measured: &Measured,
  card: &Card,
  wearing: &Wearing,
) -> Result<Option<(Vec<Shape>, Vec<HitRegion>)>, Never> {
  match (&state.asking, &state.sure) {
    (Some(asking), _) => question_shapes(asking, state, measured, card, wearing).map(Some),
    (None, Some(sure)) => sure_shapes(sure, measured, card, wearing).map(Some),
    (None, None) => Ok(None),
  }
}

struct PageDrawing<'a> {
  state: &'a State,
  card: &'a Card,
  measured: &'a Measured<'a>,
  wearing: &'a Wearing,
  left: i32,
  width: u32,
  card_width: u32,
}

impl PageDrawing<'_> {
  pub(super) fn draw(&self, output: &mut Panelled) -> Result<(), Never> {
    let state = self.state;
    let card = self.card;
    let Ok(found) = nth(&state.pages, state.here);
    let page = match found {
      Some(page) => page,
      None => return Ok(()),
    };
    let Ok(rows_start) = shapes_on_page(state, card, fitting::STRIP, page);
    let Ok(()) = self.search(page, output);
    let rows = &state.rows;
    let shapes = &mut output.shapes;
    let left = self.left;
    let inside_wide = self.width;
    let card_wide_u = self.card_width;
    let wearing = self.wearing;
    let Ok(layout) = state.layout();
    let Ok(breath) = shapes_for_page(state);
    let Ok(card_bounds) = card.bounds();
    let card_bottom = card_bounds.y1;
    let bottom = card_bottom.within_limits_subtract(breath);
    let Ok(stage) = stage(rows, bottom.within_limits_subtract(rows_start), layout);
    let Ok(list_tall) = fitted::<i32, u32>(card_bottom.within_limits_subtract(rows_start));

    shapes.push(Shape::Clip(Clip::To {
      at: Point {
        x: card.x,
        y: rows_start,
      },
      size: Size {
        width: card_wide_u,
        height: list_tall,
      },
    }));

    match state.row_presentation {
      RowPresentation::Loading => {
        let Ok(face) = font(TextStyle::Body);
        shapes.push(Shape::Text(Text {
          at: Point {
            x: left,
            y: rows_start.within_limits_add(INSIDE_A_ROW),
          },
          width: inside_wide,
          said: "Loading…".to_owned(),
          weight: Weight::Plain,
          font: face,
          ink: wearing.soft,
        }));
      }
      RowPresentation::Rows => {}
    }

    self.draw_rows(output, layout, (rows_start, card_bottom), stage)
  }

  pub(super) fn search(&self, page: &Page, output: &mut Panelled) -> Result<(), Never> {
    let Self {
      state,
      card,
      measured,
      wearing,
      ..
    } = *self;
    let search = page.sought.as_ref().map(|_| {
      let Ok(line) = search_line(card, state.opened);
      line
    });

    match search {
      Some((at, wide)) => {
        let Ok(line) = line_shapes(state, measured.typed, at, wide, wearing);

        output.shapes.extend(line);
        output.touching.push(HitRegion {
          lands: Lands::Search,
          panel: console_core_shapes::Panel {
            at,
            size: Size {
              width: wide,
              height: crate::field::HEIGHT.unsigned_abs(),
            },
            round: Round(strip::ROUND),
            fill: wearing.night,
            edge: Edge::None,
          },
        });
      }
      None => {}
    }

    Ok(())
  }

  pub(super) fn standing(
    &self,
    row: &Row,
    at: u32,
    stacked: Option<StackedText>,
  ) -> Result<Standing, Never> {
    let state = self.state;
    let Ok(focus) = row_highlight(state, row, at);
    let Ok(highlight) = shapes_for_row(state, focus);
    let Ok(press) = pressed(state, at, row);
    let Ok(zoom) = zoom_on(state, row);
    let Ok(selected) = selected_of(state, row);

    Ok(Standing {
      at,
      highlight,
      beside: state.beside,
      press,
      opened: state.opened,
      zoom,
      selected,
      stacked,
    })
  }

  fn draw_rows(
    &self,
    output: &mut Panelled,
    layout: &RowLayout,
    (rows_start, card_bottom): (i32, i32),
    stage: i32,
  ) -> Result<(), Never> {
    let Self {
      state,
      card,
      measured,
      wearing,
      left,
      width: inside_wide,
      ..
    } = *self;
    let rows = &state.rows;
    let Ok(count) = fitted::<_, u64>(rows.len());
    let Ok(window_2) = layout.visible(crate::row_window::RowViewport {
      count,
      height: card_bottom.within_limits_subtract(rows_start),
      scroll: state.scroll,
      stage,
      row: fitting::ROW,
    });
    let Ok(visible) = layout.contents(rows, window_2);

    for (index, content) in visible {
      let row: &Row = std::borrow::Borrow::borrow(&content);
      let Ok(index_2) = fitted::<u64, u32>(index);
      let Ok((row_band, stacked)) = layout.row(index);
      let Ok((below, this_tall)) = shapes_on_row(stage, index_2, row_band);
      let at_y = rows_start
        .within_limits_add(row_band.top)
        .within_limits_add(below)
        .within_limits_subtract(state.scroll);

      let row_bottom = at_y.within_limits_add(this_tall);

      let Ok(standing) = self.standing(row, index_2, stacked);
      let band = Band {
        top: at_y,
        height: this_tall,
      };
      let Ok(drawn) = render_row(row, (band, card), standing, measured, wearing);

      output.moving = output.moving.take().or(drawn.moving);
      output.shapes.extend(drawn.shapes);

      let (visible_top, visible_bottom) =
        match (at_y >= rows_start, row_bottom <= card_bottom, stacked) {
          (true, true, _) => {
            output.touching.extend(drawn.touching);
            (at_y, row_bottom)
          }
          (_, _, Some(_)) => (at_y.max(rows_start), row_bottom.min(card_bottom)),
          (_, _, None) => continue,
        };

      let Ok(tall) = width(visible_bottom.within_limits_subtract(visible_top));

      output.touching.push(HitRegion {
        lands: Lands::Row(index_2),
        panel: console_core_shapes::Panel {
          at: Point {
            x: left,
            y: visible_top,
          },
          size: Size {
            width: inside_wide,
            height: tall,
          },
          round: Round(0),
          fill: wearing.panel,
          edge: Edge::None,
        },
      });
    }

    Ok(())
  }
}

fn shapes_wearing(state: &State, wearing: &Wearing) -> Result<(Round, Oklch, Edge), Never> {
  Ok(match (state.opened, state.framing) {
    (Opened::Expanded, _) => (Round(0), wearing.night, Edge::None),
    (Opened::No, Framing::Window) => (Round(0), wearing.panel, Edge::None),
    (Opened::No, Framing::Card | Framing::Compact) => (
      Round(CARD_ROUND),
      wearing.panel,
      Edge::Of {
        wide: CARD_EDGE,
        color: wearing.pink,
      },
    ),
  })
}

fn shapes_on_page(
  state: &State,
  card: &Card,
  strip_tall: i32,
  page_2: &Page,
) -> Result<i32, Never> {
  let Ok(sought_tall) = asked_about(page_2);
  Ok(match state.opened {
    Opened::Expanded => card.y,
    Opened::No => card
      .y
      .within_limits_add(strip_tall)
      .within_limits_add(OVER_ROWS)
      .within_limits_add(sought_tall),
  })
}

fn shapes_for_page(state: &State) -> Result<i32, Never> {
  Ok(match state.opened {
    Opened::Expanded => 0,
    Opened::No => fitting::BREATH,
  })
}

fn shapes_on_row(stage: i32, index_2: u32, row_band: Band) -> Result<(i32, i32), Never> {
  Ok(match index_2 {
    0 => (0, row_band.height.within_limits_add(stage)),
    _ => (stage, row_band.height),
  })
}

fn shapes_for_row(state: &State, focus: Highlight) -> Result<Highlight, Never> {
  Ok(match state.leaving {
    Leaving::No => focus,
    Leaving::Standing => Highlight::No,
  })
}

fn list_scrollbar(
  state: &State,
  card: &Card,
  shapes: &mut Vec<Shape>,
  wearing: &Wearing,
) -> Result<Option<crate::ui::list::scrollbar::Scrollbar>, Never> {
  use crate::ui::list::scrollbar::{Scrollbar, Viewport};

  let Ok(room) = scroll_room(state, card);
  let Ok(count) = fitted::<_, u64>(state.rows.len());
  let Ok(layout) = state.layout();
  let Ok(maximum) = scroll_limit(layout, room, count);
  let area = crate::canvas::Area {
    origin: Point {
      x: card.x,
      y: card
        .y
        .within_limits_add(card.height)
        .within_limits_subtract(room),
    },
    size: Size {
      width: card.width,
      height: room,
    },
  };
  let Ok(bar) = Scrollbar::new(Viewport {
    area,
    scroll: state.scroll,
    maximum,
  });

  match bar {
    Some(scrollbar) => {
      let Ok(()) = scrollbar.paint(shapes, wearing);
    }
    None => {}
  }

  Ok(bar)
}
