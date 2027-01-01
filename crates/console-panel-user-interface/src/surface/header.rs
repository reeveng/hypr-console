//! Place the title, navigation arrows and visible tabs.

use super::Span;
use super::buttons::{Button, button};
use super::measurement::Measured;
use super::{
  Band, Card, FINGER, Highlight, HitRegion, INSIDE_A_ROW, Lands, Leaving, NO_ROOM, Opened, State,
  TAB_ROUND, font, header_top, inside_left, inside_right, strip_room,
};
use crate::{marks, strip};
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_shapes::{Edge, Round, Shape};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TabWindow {
  pub(super) from: u32,
  pub(super) fits: u32,
}

fn title_shapes(
  state: &State,
  area: crate::canvas::Area,
  wearing: &Wearing,
) -> Result<Vec<Shape>, Never> {
  let page = match state.pages.first() {
    Some(page) => page,
    None => return Ok(Vec::new()),
  };
  let mut shapes = Vec::new();
  let Ok(()) = strip::title(&mut shapes, area, &page.title, wearing);

  Ok(shapes)
}

fn arrow_shapes(
  state: &State,
  measured: &Measured,
  band: Band,
  ends: Span,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(finger) = fitted::<i32, u32>(FINGER);
  let Ok(many) = fitted::<_, u32>(state.pages.len());
  let here = state.here;
  let arrows = [
    (
      here > 0,
      ends.from,
      marks::BEFORE,
      measured.marks.before,
      Lands::More(-1),
    ),
    (
      here.within_limits_add(1) < many,
      ends.to,
      marks::AFTER,
      measured.marks.after,
      Lands::More(1),
    ),
  ];

  for (available, at_x, said, said_size, lands) in arrows {
    let look = match available.then_some(strip::Control::Ready) {
      Some(ready) => ready,
      None => strip::Control::Unavailable,
    };
    let Ok((panel, words)) = strip::control(
      Point {
        x: at_x,
        y: band.top,
      },
      Size {
        width: finger,
        height: finger,
      },
      (said, said_size),
      look,
      wearing,
    );
    shapes.extend([Shape::Panel(panel), Shape::Text(words)]);

    match look {
      strip::Control::Ready | strip::Control::Primary | strip::Control::Focused => {
        touching.push(HitRegion { panel, lands })
      }
      strip::Control::Unavailable | strip::Control::Loading => {}
    }
  }

  Ok((shapes, touching))
}

pub(super) fn header(
  state: &State,
  window: TabWindow,
  measured: &Measured,
  card: &Card,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(top) = header_top(card);
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(finger) = fitted::<i32, u32>(FINGER);
  let square = Size {
    width: finger,
    height: finger,
  };
  let shut_x = right.within_limits_subtract(FINGER);

  let (drawn, reached) = button(
    Button {
      at: Point { x: shut_x, y: top },
      size: square,
      said: marks::SHUT,
      measured: measured.marks.shut,
      lands: Lands::Back,
      stood: {
        let Ok(selected_leaving) = header_leaving(state);
        selected_leaving
      },
    },
    wearing,
  )?;

  shapes.extend(drawn);
  touching.push(reached);

  match state.opened {
    Opened::Expanded => return Ok((shapes, touching)),
    Opened::No => {}
  }

  let Ok(many) = fitted::<_, u32>(state.pages.len());

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(many),
    &::core::convert::identity(1),
  ) {
    ::core::cmp::Ordering::Greater => {}
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {
      let x = left.within_limits_add(INSIDE_A_ROW);
      let area = crate::canvas::Area {
        origin: Point { x, y: top },
        size: Size {
          width: shut_x
            .within_limits_subtract(strip::GAP)
            .within_limits_subtract(x),
          height: FINGER,
        },
      };
      let Ok(title) = title_shapes(state, area, wearing);

      shapes.extend(title);

      return Ok((shapes, touching));
    }
  }

  let ends = Span {
    from: left,
    to: shut_x
      .within_limits_subtract(strip::GAP)
      .within_limits_subtract(FINGER),
  };
  let Ok((arrows, reached_2)) = arrow_shapes(
    state,
    measured,
    Band {
      top,
      height: FINGER,
    },
    ends,
    wearing,
  );

  shapes.extend(arrows);
  touching.extend(reached_2);

  let Ok((tabs, tabs_reached)) = tab_shapes(
    state,
    window,
    measured,
    (card, Point { x: left, y: top }),
    wearing,
  );
  shapes.extend(tabs);
  touching.extend(tabs_reached);

  Ok((shapes, touching))
}

fn header_leaving(state: &State) -> Result<Highlight, Never> {
  Ok(match state.leaving {
    Leaving::Standing => Highlight::Yes,
    Leaving::No => Highlight::No,
  })
}

fn tab_look(state: &State, tab: u32) -> Result<strip::TabFace, Never> {
  Ok(match (tab == state.here, state.leaving) {
    (true, Leaving::No) => strip::TabFace::Selected,
    (true, Leaving::Standing) => strip::TabFace::Leaving,
    (false, _) => strip::TabFace::Other,
  })
}

fn tab_shapes(
  state: &State,
  window: TabWindow,
  measured: &Measured<'_>,
  (card, origin): (&Card, Point<i32>),
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(many) = fitted::<_, u32>(state.pages.len());
  let showing = window.fits.min(many.within_limits_subtract(window.from));
  let Ok(finger) = fitted::<i32, u32>(FINGER);
  let Point { x: left, y: top } = origin;
  let Ok(strip_wide) = strip_room(card);
  let run_left = left
    .within_limits_add(FINGER)
    .within_limits_add(strip::GAP)
    .within_limits_add(strip::PAD);
  let tab_wide = strip_wide.within_limits_divide(showing.max(1));
  let Ok(tab_wide_i) = fitted::<u32, i32>(tab_wide);
  let Ok(from) = index(window.from);
  let Ok(showing_many) = index(showing);
  let Ok(tab_face) = font(TextStyle::Headline);

  for (index, (which, page)) in state
    .pages
    .iter()
    .enumerate()
    .skip(from)
    .take(showing_many)
    .enumerate()
  {
    let Ok(step) = fitted::<_, i32>(index);
    let Ok(tab) = fitted::<_, u32>(which);
    let here = tab == state.here;
    let cell = console_core_shapes::Panel {
      at: Point {
        x: run_left.within_limits_add(step.within_limits_multiply(tab_wide_i)),
        y: top,
      },
      size: Size {
        width: tab_wide,
        height: finger,
      },
      round: Round(TAB_ROUND),
      fill: wearing.panel,
      edge: Edge::None,
    };
    let said = match (measured.tabs.get(which), here) {
      (Some(measured_2), true) => measured_2.chosen,
      (Some(measured_3), false) => measured_3.title,
      (None, _) => NO_ROOM,
    };

    let Ok(look) = tab_look(state, tab);
    let Ok(()) = strip::tab_shapes(
      &mut shapes,
      cell,
      (&page.title, said, tab_face.clone()),
      look,
      wearing,
    );
    touching.push(HitRegion {
      lands: Lands::Tab(tab),
      panel: cell,
    });
  }

  Ok((shapes, touching))
}
