//! Which tabs the strip has room for.
//!
//! The card is one width whatever is written on its tabs, so a strip of five
//! long words cannot ask for more than the card was going to be. What will not
//! fit is reached with the arrows at either end, which are the shoulders said
//! in the other language.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::{Oklch, palette::Wearing};
use console_core_computer_concepts::Equality;
use console_core_fonts::{EM, TextStyle};
use console_core_geometry::{Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Edge, Font, Panel, Round, Shape, Text, Weight};
use console_draw_painting::{Lines, Run, at_most, measure_text};
use console_panel_user_interface_canvas::canvas::{Area, AreaLayout, Canvas};
use console_panel_user_interface_icons::marks;
use console_panel_user_interface_theme::theme::{Ink, Surface};
use std::ops::Range;

use crate::keys::TabMotion;

pub const HEIGHT: i32 = EM * 8 / 3;
#[doc(hidden)]
pub const ROUND: u32 = (EM * 2 / 3).unsigned_abs();
const LABEL_PAD: u32 = (EM * 8 / 9).unsigned_abs();
const MIN_TAB: i32 = EM * 40 / 9;

pub const GAP: i32 = EM * 2 / 9;
pub const MARGIN: i32 = EM * 7 / 9;
pub const PAD: i32 = EM / 3;

pub const PICTURE: i32 = EM * 16 / 9;

pub const SLEEVE: i32 = EM * 88 / 9;

pub const ANSWER: i32 = EM * 25 / 3;

pub const PRESSED: i32 = EM * 5 / 3;

pub const EDGE: i32 = EM / 6;

pub const WINDOW_INSET: i32 = EDGE + MARGIN;
pub const PANEL_HEIGHT: i32 = console_panel_user_interface_layout::fitting::STRIP;

pub const WINDOW_TOP: i32 = (PANEL_HEIGHT - HEIGHT) / 2;
pub const CONTENT_TOP: i32 = WINDOW_TOP + HEIGHT + GAP;

pub fn window_area(width: i32) -> Result<Area, Never> {
  let inset = WINDOW_INSET.min(
    width
      .within_limits_subtract(HEIGHT)
      .max(0)
      .within_limits_divide(2),
  );

  Ok(Area {
    origin: Point {
      x: inset,
      y: WINDOW_TOP,
    },
    size: Size {
      width: width
        .within_limits_subtract(inset.within_limits_multiply(2))
        .max(0),
      height: HEIGHT,
    },
  })
}

pub fn close_area(area: Area) -> Result<Area, Never> {
  let width = area.size.width.clamp(0, HEIGHT);
  let Ok(right) = area.right();

  Ok(Area {
    origin: Point {
      x: right.within_limits_subtract(width),
      y: area.origin.y,
    },
    size: Size {
      width,
      height: HEIGHT,
    },
  })
}

pub fn title(
  shapes: &mut Vec<Shape>,
  area: Area,
  said: &str,
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(size) = area.pixel_size();
  let Ok(font) = TextStyle::Headline.font();
  let run = Run {
    said,
    weight: Weight::Bold,
    width: size.width,
  };
  let Ok(visible) = at_most(run, &font, Lines(1));
  let Ok(measured) = measure_text(
    Run {
      said: &visible,
      ..run
    },
    &font,
  );
  let Ok(tall) = fitted::<u32, i32>(measured.height);

  shapes.push(Shape::Text(Text {
    at: Point {
      x: area.origin.x,
      y: area.origin.y.within_limits_add(
        area
          .size
          .height
          .within_limits_subtract(tall)
          .max(0)
          .within_limits_divide(2),
      ),
    },
    width: size.width,
    said: visible,
    weight: Weight::Bold,
    font,
    ink: colors.text,
  }));

  Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Control {
  Ready,
  Primary,
  Focused,
  Unavailable,
  Loading,
}

impl Control {
  #[doc(hidden)]
  pub fn colors(self, colors: &Wearing) -> Result<(Oklch, Oklch), Never> {
    let Ok(recessed) = Surface::Recessed.color(colors);
    let (fill, role) = match self {
      Self::Ready => (recessed, Ink::TEXT),
      Self::Primary | Self::Focused => (colors.pink, Ink::ON_ACCENT),
      Self::Unavailable => (recessed, Ink::DISABLED),
      Self::Loading => (colors.fill, Ink::TEXT),
    };
    let Ok(ink) = role.color(colors);

    Ok((fill, ink))
  }
}

#[derive(Clone, Copy)]
pub enum Button<A> {
  Ready(A),
  Primary(A),
  Disabled,
  Loading,
}

impl<A: Copy + PartialEq> Button<A> {
  pub fn action(self) -> Result<Option<A>, Never> {
    Ok(match self {
      Self::Ready(action) | Self::Primary(action) => Some(action),
      Self::Disabled | Self::Loading => None,
    })
  }

  pub fn face(self, focus: Option<A>) -> Result<Control, Never> {
    Ok(match self {
      Self::Ready(action) => {
        let Ok(selected_focus) = Self::face_focus(focus, action);
        selected_focus
      }
      Self::Primary(_) => Control::Primary,
      Self::Disabled => Control::Unavailable,
      Self::Loading => Control::Loading,
    })
  }

  fn face_focus(focus: Option<A>, action: A) -> Result<Control, Never> {
    Ok(match Equality::from(focus == Some(action)) {
      Equality::Equal => Control::Focused,
      Equality::Unequal => Control::Ready,
    })
  }

  pub fn place(
    self,
    canvas: &mut Canvas<A>,
    area: Area,
    label: &str,
    colors: &Wearing,
  ) -> Result<(), Never> {
    let Ok(action) = self.action();

    match action {
      Some(key) => {
        let Ok(()) = canvas.hit(area, key);
      }
      None => {}
    }

    let focus = action.reject(|key| {
      ![&canvas.interaction.focus, &canvas.interaction.hover].contains(&&Some(*key))
    });
    let Ok(face) = self.face(focus);

    paint_control(&mut canvas.frame.shapes, area, label, face, colors)
  }
}

#[doc(hidden)]
pub fn centred(
  (said, measured): (&str, Size<u32>),
  within: &Panel,
  weight: Weight,
  face: Font,
  ink: Oklch,
) -> Result<Text, Never> {
  let Ok(wide) = fitted::<u32, i32>(within.size.width);
  let Ok(tall) = fitted::<u32, i32>(within.size.height);
  let Ok(said_wide) = fitted::<u32, i32>(measured.width);
  let Ok(said_tall) = fitted::<u32, i32>(measured.height);
  let down = within.at.y.within_limits_add(
    tall
      .within_limits_subtract(said_tall)
      .within_limits_divide(2),
  );

  Ok(Text {
    at: Point {
      x: within.at.x.within_limits_add(
        wide
          .within_limits_subtract(said_wide)
          .max(0)
          .within_limits_divide(2),
      ),
      y: down,
    },
    width: measured.width.within_limits_add(2).min(within.size.width),
    said: said.to_string(),
    weight,
    font: face,
    ink,
  })
}

#[doc(hidden)]
pub fn control(
  at: Point<i32>,
  size: Size<u32>,
  (said, measured): (&str, Size<u32>),
  state: Control,
  colors: &Wearing,
) -> Result<(Panel, Text), Never> {
  let Ok((fill, ink)) = state.colors(colors);
  let panel = Panel {
    at,
    size,
    round: Round(ROUND),
    fill,
    edge: Edge::None,
  };
  let Ok(face) = TextStyle::Body.font();
  let Ok(words) = centred((said, measured), &panel, Weight::Bold, face, ink);
  Ok((panel, words))
}

pub fn paint_control(
  shapes: &mut Vec<Shape>,
  area: Area,
  label: &str,
  state: Control,
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(size) = area.pixel_size();
  let Ok(face) = TextStyle::Body.font();
  let run = Run {
    said: label,
    weight: Weight::Bold,
    width: size
      .width
      .within_limits_subtract(GAP.unsigned_abs().within_limits_multiply(2)),
  };
  let Ok(visible) = at_most(run, &face, Lines(1));
  let Ok(measured) = measure_text(
    Run {
      said: &visible,
      ..run
    },
    &face,
  );
  let Ok((panel, words)) = control(area.origin, size, (&visible, measured), state, colors);
  shapes.extend([Shape::Panel(panel), Shape::Text(words)]);
  Ok(())
}

#[derive(Clone, Copy)]
pub enum TabFace {
  Other,
  Selected,
  Focused,
  Leaving,
}

impl TabFace {
  fn weight(self) -> Result<Weight, Never> {
    Ok(match self {
      Self::Other => Weight::Plain,
      Self::Selected | Self::Focused | Self::Leaving => Weight::Bold,
    })
  }
}

#[doc(hidden)]
pub fn tab_shapes(
  shapes: &mut Vec<Shape>,
  cell: Panel,
  (said, measured, font): (&str, Size<u32>, Font),
  state: TabFace,
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok((fill, ink)) = tab_shapes_fill(state, colors);

  match fill {
    Some(tint) => {
      let wide = measured
        .width
        .within_limits_add(LABEL_PAD.within_limits_multiply(2))
        .min(cell.size.width);
      let Ok(offset) = fitted::<_, i32>(
        cell
          .size
          .width
          .within_limits_subtract(wide)
          .within_limits_divide(2),
      );
      shapes.push(Shape::Panel(Panel {
        at: Point {
          x: cell.at.x.within_limits_add(offset),
          y: cell.at.y,
        },
        size: Size {
          width: wide,
          height: cell.size.height,
        },
        fill: tint,
        ..cell
      }));
    }
    None => {}
  }

  let Ok(weight) = state.weight();
  let Ok(words) = centred((said, measured), &cell, weight, font, ink);
  shapes.push(Shape::Text(words));
  Ok(())
}

fn tab_shapes_fill(state: TabFace, colors: &Wearing) -> Result<(Option<Oklch>, Oklch), Never> {
  Ok(match state {
    TabFace::Other => (None, colors.soft),
    TabFace::Selected => (Some(colors.pink), colors.night),
    TabFace::Focused => (Some(colors.panel), colors.pink),
    TabFace::Leaving => (Some(colors.ground), colors.text),
  })
}

pub fn paint_tab(
  shapes: &mut Vec<Shape>,
  area: Area,
  label: &str,
  state: TabFace,
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(font) = TextStyle::Headline.font();
  let Ok(size) = area.pixel_size();
  let Ok(weight) = state.weight();
  let run = Run {
    said: label,
    weight,
    width: size
      .width
      .within_limits_subtract(LABEL_PAD.within_limits_multiply(2)),
  };
  let Ok(visible) = at_most(run, &font, Lines(1));
  let Ok(measured) = measure_text(
    Run {
      said: &visible,
      ..run
    },
    &font,
  );
  let panel = Panel {
    at: area.origin,
    size,
    round: Round(ROUND),
    fill: colors.panel,
    edge: Edge::None,
  };
  tab_shapes(shapes, panel, (&visible, measured, font), state, colors)
}

pub struct Header<'a, A> {
  pub title: &'a str,
  pub tabs: &'a [&'a str],
  pub selected: u32,
  pub select: fn(u32) -> A,
  pub previous: A,
  pub next: A,
  pub close: A,
}

pub fn header<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  header: &Header<'_, A>,
  colors: &Wearing,
) -> Result<(), Never> {
  match header.tabs {
    [] => title_bar(canvas, area, header.title, header.close, colors),
    [tab] => title_bar(canvas, area, tab, header.close, colors),
    [_, _, ..] => {
      let Ok(close) = close_area(area);
      let Ok(()) = tab_navigation(canvas, area, close, header, colors);

      header_button(canvas, close, marks::SHUT, Some(header.close), colors)
    }
  }
}

fn tab_areas(area: Area, close: Area) -> Result<[Area; 3], Never> {
  let y = area.origin.y;
  let room = close.origin.x.within_limits_subtract(area.origin.x);
  let arrow = room
    .within_limits_subtract(GAP.within_limits_multiply(3))
    .max(0)
    .within_limits_divide(4)
    .min(HEIGHT);
  let previous = Area {
    size: Size {
      width: arrow,
      ..area.size
    },
    ..area
  };
  let next_x = close
    .origin
    .x
    .within_limits_subtract(GAP)
    .within_limits_subtract(arrow);
  let next = Area {
    origin: Point { x: next_x, y },
    ..previous
  };
  let x = area
    .origin
    .x
    .within_limits_add(arrow)
    .within_limits_add(GAP);
  let tabs = Area {
    origin: Point { x, y },
    size: Size {
      width: next_x
        .within_limits_subtract(GAP)
        .within_limits_subtract(x)
        .max(0),
      height: HEIGHT,
    },
  };

  Ok([previous, tabs, next])
}

fn tab_navigation<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  close: Area,
  header: &Header<'_, A>,
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(many) = fitted::<_, u32>(header.tabs.len());
  let Ok([previous, tabs, next]) = tab_areas(area, close);
  let Ok(()) = header_button(
    canvas,
    previous,
    marks::BEFORE,
    (header.selected > 0).then_some(header.previous),
    colors,
  );
  let Ok(()) = header_tabs(
    canvas,
    tabs,
    header,
    Tabs {
      many,
      here: header.selected,
      from: 0,
      fits: tabs
        .size
        .width
        .within_limits_divide(MIN_TAB)
        .unsigned_abs()
        .max(1),
    },
    colors,
  );

  header_button(
    canvas,
    next,
    marks::AFTER,
    (header.selected.within_limits_add(1) < many).then_some(header.next),
    colors,
  )
}

pub fn title_bar<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  label: &str,
  action: A,
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(close) = close_area(area);
  let heading = Area {
    size: Size {
      width: close
        .origin
        .x
        .within_limits_subtract(area.origin.x)
        .within_limits_subtract(GAP)
        .max(0),
      ..area.size
    },
    ..area
  };
  let Ok(()) = title(&mut canvas.frame.shapes, heading, label, colors);

  header_button(canvas, close, marks::SHUT, Some(action), colors)
}

#[doc(hidden)]
pub fn header_control<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  at: Point<i32>,
  said: &str,
  action: Option<A>,
  colors: &Wearing,
) -> Result<(), Never> {
  let area = Area {
    origin: at,
    size: Size {
      width: HEIGHT,
      height: HEIGHT,
    },
  };
  header_button(canvas, area, said, action, colors)
}

fn header_button<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  said: &str,
  action: Option<A>,
  colors: &Wearing,
) -> Result<(), Never> {
  let button = match action {
    Some(key) => Button::Ready(key),
    None => Button::Disabled,
  };

  button.place(canvas, area, said, colors)
}

fn header_tabs<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  header: &Header<'_, A>,
  window: Tabs,
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(visible) = visible_range(window);
  let Ok(count) = fitted::<_, i32>(visible.end.within_limits_subtract(visible.start).max(1));
  let width = area.size.width.within_limits_divide(count);

  for (column, index) in (0_i32..).zip(visible) {
    let Ok(position) = console_core_number_conversion::index(index);
    let said = match header.tabs.get(position) {
      Some(said) => *said,
      None => break,
    };
    let cell = Area {
      origin: Point {
        x: area
          .origin
          .x
          .within_limits_add(width.within_limits_multiply(column)),
        y: area.origin.y,
      },
      size: Size {
        width,
        height: HEIGHT,
      },
    };
    let action = (header.select)(index);
    let Ok(state) = header_tabs_for_column(canvas, header, index, action);

    let Ok(()) = paint_tab(&mut canvas.frame.shapes, cell, said, state, colors);
    let Ok(()) = canvas.hit(cell, action);
  }

  Ok(())
}

fn header_tabs_for_column<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  header: &Header<'_, A>,
  index: u32,
  action: A,
) -> Result<TabFace, Never> {
  Ok(
    match (
      (index == header.selected).then_some(()),
      (canvas.interaction.focus == Some(action)).then_some(()),
    ) {
      (Some(()), _) => TabFace::Selected,
      (None, Some(())) => TabFace::Focused,
      (None, None) => TabFace::Other,
    },
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card {
  pub width: i32,
  pub spent: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell(pub i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tabs {
  pub many: u32,
  pub here: u32,
  pub from: u32,
  pub fits: u32,
}

pub fn room(card: Card) -> Result<i32, Never> {
  Ok(
    card
      .width
      .within_limits_subtract(2i32.within_limits_multiply(EDGE))
      .within_limits_subtract(2i32.within_limits_multiply(MARGIN))
      .within_limits_subtract(2i32.within_limits_multiply(PAD))
      .within_limits_subtract(card.spent),
  )
}

pub fn fits(room: i32, cell: Cell) -> Result<u32, Never> {
  let each = cell.0.within_limits_add(GAP);

  let Ok(many) = fitted(
    room
      .within_limits_add(GAP)
      .within_limits_divide(each)
      .max(1),
  );

  Ok(match ::core::cmp::PartialOrd::partial_cmp(&(each), &(0)) {
    Some(::core::cmp::Ordering::Greater) => many,
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => 1,
  })
}

pub fn visible_range(tabs: Tabs) -> Result<Range<u32>, Never> {
  match ::core::cmp::PartialOrd::partial_cmp(&(tabs.fits), &(tabs.many)) {
    Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
      return Ok(0..tabs.many);
    }
    Some(::core::cmp::Ordering::Less) | None => {}
  }

  let least = tabs
    .here
    .within_limits_add(1)
    .within_limits_subtract(tabs.fits);
  let first = tabs.from.min(tabs.here).max(least);
  let first_2 = first.min(tabs.many.within_limits_subtract(tabs.fits));

  Ok(first_2..first_2.within_limits_add(tabs.fits))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
  Tab(u32),
  Outside,
}

pub fn switched(tabs: u32, from: Stop, motion: TabMotion) -> Result<Option<u32>, Never> {
  let many = match std::num::NonZeroU32::new(tabs) {
    Some(many) => many,
    None => return Ok(None),
  };
  let (start, offset) = match motion {
    TabMotion::Number(number) => return Ok(number.checked_sub(1).reject(|index| *index >= tabs)),
    TabMotion::Next => (tabs.within_limits_subtract(1), 1),
    TabMotion::Previous(count) => (0, tabs.within_limits_subtract(count % many)),
  };

  from.shift(many, (start, offset))
}

impl Stop {
  fn shift(
    self,
    many: std::num::NonZeroU32,
    (start, offset): (u32, u32),
  ) -> Result<Option<u32>, Never> {
    let at = match self {
      Self::Outside => start,
      Self::Tab(index) => index.min(many.get().within_limits_subtract(1)),
    };

    let wrapped =
      u64::from(at).within_limits_add(u64::from(offset)) % std::num::NonZeroU64::from(many);
    let Ok(index) = fitted::<u64, u32>(wrapped);
    Ok(Some(index))
  }
}

#[cfg(test)]
mod switching {
  use super::*;

  #[test]
  fn next_and_previous_wrap_while_a_number_names_a_tab() {
    assert_eq!(switched(3, Stop::Tab(2), TabMotion::Next), Ok(Some(0)));
    assert_eq!(
      switched(3, Stop::Tab(0), TabMotion::Previous(1)),
      Ok(Some(2))
    );
    assert_eq!(
      switched(3, Stop::Tab(0), TabMotion::Previous(6)),
      Ok(Some(0))
    );
    assert_eq!(switched(3, Stop::Tab(1), TabMotion::Number(3)), Ok(Some(2)));
    assert_eq!(switched(3, Stop::Tab(1), TabMotion::Number(4)), Ok(None));
    assert_eq!(switched(0, Stop::Outside, TabMotion::Next), Ok(None));
    assert_eq!(switched(3, Stop::Outside, TabMotion::Next), Ok(Some(0)));
    assert_eq!(
      switched(3, Stop::Outside, TabMotion::Previous(1)),
      Ok(Some(2))
    );
    assert_eq!(switched(3, Stop::Tab(99), TabMotion::Next), Ok(Some(0)));
  }
}

#[cfg(test)]
mod chrome {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_panel_user_interface_canvas::canvas::{Interaction, Style};

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  enum Action {
    Tab(u32),
    Previous,
    Next,
    Close,
  }

  #[test]
  fn a_narrow_header_keeps_the_visible_tab_and_navigation_reachable()
  -> Result<(), console_core_color::palette::PaletteError> {
    let colors = console_panel_user_interface_theme::theme::bundled()?;
    let Ok(area) = window_area(210);
    let Ok(mut canvas) = Canvas::new(
      area,
      Style::from(&colors),
      Interaction {
        focus: Some(Action::Tab(1)),
        hover: None,
      },
    );
    let Ok(()) = header(
      &mut canvas,
      area,
      &Header {
        title: "Example",
        tabs: &["First", "Second", "Third"],
        selected: 1,
        select: Action::Tab,
        previous: Action::Previous,
        next: Action::Next,
        close: Action::Close,
      },
      &colors,
    );
    let targets = &canvas.frame.targets;
    let Ok(first) = targets.tab(
      None,
      console_panel_user_interface_canvas::canvas::FocusDirection::Next,
    );
    let Ok(second) = targets.tab(
      first,
      console_panel_user_interface_canvas::canvas::FocusDirection::Next,
    );
    let Ok(third) = targets.tab(
      second,
      console_panel_user_interface_canvas::canvas::FocusDirection::Next,
    );
    let Ok(fourth) = targets.tab(
      third,
      console_panel_user_interface_canvas::canvas::FocusDirection::Next,
    );
    assert_eq!(
      (first, second, third, fourth),
      (
        Some(Action::Previous),
        Some(Action::Tab(1)),
        Some(Action::Next),
        Some(Action::Close)
      )
    );

    let Ok(close) = close_area(area);
    let Ok(clicked) = targets.action(Point {
      x: f64::from(close.origin.x.within_limits_add(1)),
      y: f64::from(close.origin.y.within_limits_add(1)),
    });
    assert_eq!(clicked, Some(Action::Close));
    Ok(())
  }

  #[test]
  fn focus_and_selection_use_the_accent_on_opposite_sides_of_the_label()
  -> Result<(), console_core_color::palette::PaletteError> {
    let colors = console_panel_user_interface_theme::theme::bundled()?;
    let Ok(area) = window_area(160);

    for (state, fill, ink) in [
      (TabFace::Selected, colors.pink, colors.night),
      (TabFace::Focused, colors.panel, colors.pink),
    ] {
      let mut shapes = Vec::new();
      let Ok(()) = paint_tab(&mut shapes, area, "Tab", state, &colors);
      assert!(matches!(
        shapes.as_slice(),
        [Shape::Panel(panel), Shape::Text(label)] if (panel.fill, label.ink) == (fill, ink)
      ));
    }

    Ok(())
  }

  #[test]
  fn loading_and_unavailable_controls_have_distinct_palette_roles()
  -> Result<(), console_core_color::palette::PaletteError> {
    let colors = console_panel_user_interface_theme::theme::bundled()?;
    assert_eq!(Button::<Action>::Loading.action(), Ok(None));
    assert_eq!(Button::<Action>::Disabled.action(), Ok(None));
    let at = Point { x: 0, y: 0 };
    let size = Size {
      width: 128,
      height: 48,
    };
    let measured = Size {
      width: 48,
      height: 18,
    };
    let Ok((loading, label)) =
      control(at, size, ("Loading…", measured), Control::Loading, &colors);
    let Ok((unavailable, disabled)) =
      control(at, size, ("Open", measured), Control::Unavailable, &colors);
    assert_eq!((loading.fill, label.ink), (colors.fill, colors.text));
    assert_eq!(
      (unavailable.fill, disabled.ink),
      (colors.night, colors.edge)
    );
    Ok(())
  }
}

pub fn along(tabs: u32, from: Stop, step: i32) -> Result<Stop, Never> {
  let Ok(out) = fitted::<u32, i32>(tabs);

  let at = match from {
    Stop::Tab(index) => {
      let Ok(index_2) = fitted::<u32, i32>(index);

      index_2.min(out)
    }
    Stop::Outside => out,
  };

  let going = at.within_limits_add(step).clamp(0, out);

  Ok(match Equality::from(going == out) {
    Equality::Equal => Stop::Outside,
    Equality::Unequal => {
      let Ok(going_2) = fitted(going);

      Stop::Tab(going_2)
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsMultiply, WithinLimitsSubtract};

  #[test]
  fn a_strip_with_room_for_all_of_them_starts_at_the_first() {
    assert_eq!(
      visible_range(Tabs {
        many: 5,
        here: 3,
        from: 0,
        fits: 5
      }),
      Ok(0..5)
    );
    assert_eq!(
      visible_range(Tabs {
        many: 5,
        here: 3,
        from: 2,
        fits: 9
      }),
      Ok(0..5)
    );
  }

  #[test]
  fn the_run_moves_as_little_as_it_can() {
    let run = |here, from| {
      visible_range(Tabs {
        many: 5,
        here,
        from,
        fits: 3,
      })
    };

    assert_eq!(run(0, 0), Ok(0..3), "standing on the first");
    assert_eq!(run(2, 0), Ok(0..3), "the third is already showing");
    assert_eq!(run(3, 0), Ok(1..4), "one step, because it had to");
    assert_eq!(run(1, 2), Ok(1..4), "back the other way, one step");
  }

  #[test]
  fn the_run_never_hangs_off_either_end() {
    assert_eq!(
      visible_range(Tabs {
        many: 5,
        here: 4,
        from: 0,
        fits: 3
      }),
      Ok(2..5)
    );
    assert_eq!(
      visible_range(Tabs {
        many: 5,
        here: 4,
        from: 9,
        fits: 3
      }),
      Ok(2..5)
    );
  }

  #[test]
  fn a_tab_and_a_gap_is_what_a_tab_costs() {
    assert_eq!(
      fits(100, Cell(20)),
      Ok(4),
      "four tabs and the gaps between them"
    );
    assert_eq!(
      fits(0, Cell(20)),
      Ok(1),
      "somewhere to stand, whatever the room"
    );
  }

  #[test]
  fn the_room_is_the_card_less_everything_that_is_not_a_tab() {
    assert_eq!(
      room(Card {
        width: 900,
        spent: 120
      }),
      Ok(
        900_i32
          .within_limits_subtract(EDGE.within_limits_multiply(2))
          .within_limits_subtract(MARGIN.within_limits_multiply(2))
          .within_limits_subtract(PAD.within_limits_multiply(2))
          .within_limits_subtract(120)
      )
    );
  }

  #[test]
  fn a_shoulder_walks_the_tabs_and_then_the_way_out() {
    assert_eq!(along(3, Stop::Tab(0), 1), Ok(Stop::Tab(1)));
    assert_eq!(along(3, Stop::Tab(2), 1), Ok(Stop::Outside));
    assert_eq!(along(3, Stop::Outside, -1), Ok(Stop::Tab(2)));
  }

  #[test]
  fn the_walk_stops_at_both_ends() {
    assert_eq!(along(3, Stop::Tab(0), -1), Ok(Stop::Tab(0)));
    assert_eq!(along(3, Stop::Outside, 1), Ok(Stop::Outside));
  }

  #[test]
  fn the_way_out_is_there_on_a_panel_with_one_tab() {
    assert_eq!(along(1, Stop::Tab(0), 1), Ok(Stop::Outside));
    assert_eq!(along(1, Stop::Outside, -1), Ok(Stop::Tab(0)));
  }
}
