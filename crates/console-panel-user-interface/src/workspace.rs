//! A framed content area, compact navigation and labeled data rows for Console windows.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::palette::Wearing;
use console_core_geometry::{Point, Size};
use console_core_never::Never;

use crate::canvas::{Align, Area, AreaLayout, Canvas, Face, Frame, TextPaint};
use crate::icons::Icon;
use crate::strip;
use crate::ui::shapes::{Edge, Panel, Pixels, Round, Shape};

const HEADER_HEIGHT: i32 = 52;
const PANEL_RADIUS: u32 = 16;
const INSET: i32 = 16;

pub struct Workspace {
  pub bounds: Area,
  pub header: Area,
  pub content: Area,
}

impl Workspace {
  pub fn within(bounds: Area) -> Result<Self, Never> {
    let header = Area {
      origin: Point {
        x: bounds.origin.x.within_limits_add(INSET),
        ..bounds.origin
      },
      size: Size {
        width: bounds
          .size
          .width
          .within_limits_subtract(INSET.within_limits_multiply(2))
          .max(0),
        height: HEADER_HEIGHT,
      },
    };
    let content = Area {
      origin: Point {
        y: bounds.origin.y.within_limits_add(HEADER_HEIGHT),
        ..bounds.origin
      },
      size: Size {
        height: bounds
          .size
          .height
          .within_limits_subtract(HEADER_HEIGHT)
          .max(0),
        ..bounds.size
      },
    };

    Ok(Self {
      bounds,
      header,
      content,
    })
  }

  pub fn draw<A: Copy + PartialEq>(
    &self,
    canvas: &mut Canvas<A>,
    title: &str,
    close: A,
    colors: &Wearing,
  ) -> Result<(), Never> {
    let Ok(()) = canvas.panel(self.bounds, colors.panel, PANEL_RADIUS, Some(colors.fill));
    let Ok(()) = strip::title_bar(canvas, self.header, title, close, colors);
    let line = Point {
      x: self.content.origin.x.within_limits_add(1),
      y: self.content.origin.y,
    };

    rule(
      canvas,
      line,
      Width(self.content.size.width.within_limits_subtract(2)),
      colors,
    )
  }

  pub fn backdrop<A: Copy + PartialEq>(
    &self,
    canvas: &mut Canvas<A>,
    pixels: &Pixels,
  ) -> Result<(), Never> {
    let width = self.content.size.width.within_limits_subtract(4).max(0);
    let Ok(source_width) = console_core_number_conversion::fitted::<_, i32>(pixels.width);
    let Ok(source_height) = console_core_number_conversion::fitted::<_, i32>(pixels.height);
    let desired = width
      .within_limits_multiply(source_height)
      .within_limits_divide(source_width.max(1));
    let height = desired
      .min(self.content.size.height.within_limits_subtract(4))
      .max(0);
    let bottom = self
      .content
      .origin
      .y
      .within_limits_add(self.content.size.height);
    let picture = Area {
      origin: Point {
        x: self.content.origin.x.within_limits_add(2),
        y: bottom.within_limits_subtract(height.within_limits_add(2)),
      },
      size: Size { width, height },
    };

    canvas.cover(picture, pixels)
  }
}

#[derive(Clone, Copy)]
pub enum Selection {
  Current,
  Resting,
}

pub fn dock<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  dock: Area,
  colors: &Wearing,
) -> Result<(), Never> {
  canvas.panel(dock, colors.ground, 26, Some(colors.fill))
}

pub fn dock_entry<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  initials: &str,
  selection: Selection,
  colors: &Wearing,
) -> Result<(), Never> {
  let badge = Area {
    origin: Point {
      x: area.origin.x.within_limits_add(9),
      ..area.origin
    },
    size: Size {
      width: 40,
      height: 40,
    },
  };
  let Ok(()) = canvas.panel(badge, colors.fill, 14, None);

  match selection {
    Selection::Current => {
      let marker = Area {
        origin: Point {
          x: area.origin.x.within_limits_add(1),
          y: area.origin.y.within_limits_add(6),
        },
        size: Size {
          width: 3,
          height: 28,
        },
      };
      let Ok(()) = canvas.panel(marker, colors.text, 2, None);
    }
    Selection::Resting => {}
  }

  canvas.text(
    badge,
    initials,
    TextPaint {
      height: 13,
      face: Face::Medium,
      ink: colors.text,
    },
    Align::Center,
  )
}

pub enum SectionIcon<'a> {
  Symbol(Icon),
  Picture(&'a Pixels),
}

pub struct Section<'a, A> {
  pub title: &'a str,
  pub icon: Option<SectionIcon<'a>>,
  pub action: A,
  pub selection: Selection,
}

pub fn section<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  entry: Section<'_, A>,
  colors: &Wearing,
) -> Result<(), Never> {
  let ink = match entry.selection {
    Selection::Current => {
      let Ok(()) = canvas.panel(area, colors.pink, 10, None);
      colors.night
    }
    Selection::Resting => colors.text,
  };

  match entry.icon {
    Some(SectionIcon::Symbol(symbol)) => {
      let Ok(glyph) = symbol.glyph();
      let Ok(icon) = cell(area, 10, Width(18));
      let Ok(()) = canvas.text(
        icon,
        glyph,
        TextPaint {
          height: 20,
          face: Face::Symbol,
          ink,
        },
        Align::Center,
      );
    }
    Some(SectionIcon::Picture(pixels)) => {
      const ICON: i32 = 18;
      let origin = Point {
        x: area.origin.x.within_limits_add(10),
        y: area.origin.y.within_limits_add(
          area
            .size
            .height
            .within_limits_subtract(ICON)
            .max(0)
            .within_limits_divide(2),
        ),
      };
      let Ok(()) = canvas.cover(
        Area {
          origin,
          size: Size {
            width: ICON,
            height: ICON,
          },
        },
        pixels,
      );
    }
    None => {}
  }

  let Ok(label) = cell(area, 34, Width(area.size.width.within_limits_subtract(42)));
  let Ok(()) = canvas.text(
    label,
    entry.title,
    TextPaint {
      height: 13,
      face: Face::Medium,
      ink,
    },
    Align::Left,
  );

  canvas.hit(area, entry.action)
}

pub fn focus_outline<A: Copy + PartialEq>(
  frame: &mut Frame<A>,
  action: A,
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(target) = frame.targets.area_of(action);
  let area = match target {
    Some(target_area) => target_area,
    None => return Ok(()),
  };
  let Ok(size) = area.pixel_size();
  let Ok(existing) = focus_outline_existing(frame, area, size);

  match existing {
    Some(panel) => {
      panel.edge = Edge::Of {
        wide: 2,
        color: colors.text,
      };
      return Ok(());
    }
    None => {}
  }

  let panel = Panel {
    at: area.origin,
    size,
    round: Round(0),
    fill: colors.ground,
    edge: Edge::None,
  };
  let Ok(lines) = panel.focus_outline(colors.text);
  frame.shapes.extend(lines.map(Shape::Line));

  Ok(())
}

fn focus_outline_existing<A: Copy + PartialEq>(
  frame: &mut Frame<A>,
  area: console_core_geometry::Rectangle<i32>,
  size: Size<u32>,
) -> Result<Option<&mut Panel>, Never> {
  Ok(frame.shapes.iter_mut().rev().find_map(|shape| match shape {
    Shape::Panel(panel) => ((&panel.at, &panel.size) == (&area.origin, &size)).then_some(panel),
    Shape::Text(_) | Shape::Picture(_) | Shape::Cropped(_) | Shape::Line(_) | Shape::Clip(_) => {
      None
    }
  }))
}

#[derive(Clone, Copy)]
pub enum ColumnWidth {
  Fixed(i32),
  Flexible,
}

pub struct Column<'a> {
  pub heading: &'a str,
  pub width: ColumnWidth,
  pub align: Align,
}

pub struct Table<'a> {
  pub columns: &'a [Column<'a>],
}

pub struct TableRow<'a> {
  pub values: &'a [&'a str],
  pub selection: Selection,
}

struct CellStyle<'a> {
  colors: &'a Wearing,
  text_height: u32,
}

pub const TABLE_HEADER: i32 = 32;
const COLUMN_GAP: i32 = 10;

impl Table<'_> {
  pub fn draw<A: Copy + PartialEq>(
    &self,
    canvas: &mut Canvas<A>,
    area: Area,
    colors: &Wearing,
  ) -> Result<(), Never> {
    let Ok(()) = canvas.panel(area, colors.ground, 12, Some(colors.fill));
    let header = Area {
      size: Size {
        height: TABLE_HEADER,
        ..area.size
      },
      ..area
    };
    self.draw_cells(
      canvas,
      header,
      self.columns.iter().map(|column| column.heading),
      CellStyle {
        colors,
        text_height: 12,
      },
    )
  }

  pub fn row<A: Copy + PartialEq>(
    &self,
    canvas: &mut Canvas<A>,
    area: Area,
    row: TableRow<'_>,
    colors: &Wearing,
  ) -> Result<(), Never> {
    match row.selection {
      Selection::Current => {
        let Ok(inside) = cell(area, 1, Width(area.size.width.within_limits_subtract(2)));
        let Ok(()) = canvas.panel(inside, colors.fill, 0, None);
      }
      Selection::Resting => {}
    }

    let start = Point {
      x: area.origin.x.within_limits_add(1),
      ..area.origin
    };
    let Ok(()) = rule(
      canvas,
      start,
      Width(area.size.width.within_limits_subtract(2)),
      colors,
    );
    self.draw_cells(
      canvas,
      area,
      row.values.iter().copied(),
      CellStyle {
        colors,
        text_height: 13,
      },
    )
  }

  fn draw_cells<'a, A: Copy + PartialEq>(
    &self,
    canvas: &mut Canvas<A>,
    area: Area,
    values: impl Iterator<Item = &'a str>,
    style: CellStyle<'_>,
  ) -> Result<(), Never> {
    let CellStyle {
      colors,
      text_height,
    } = style;
    let Ok(count) = console_core_number_conversion::fitted::<_, i32>(self.columns.len());
    let mut remaining = area
      .size
      .width
      .within_limits_subtract(INSET.within_limits_multiply(2));
    let Ok(flexible) = self.draw_flexible(&mut remaining);

    let flexible_width = remaining
      .within_limits_subtract(
        count
          .within_limits_subtract(1)
          .within_limits_multiply(COLUMN_GAP),
      )
      .max(0)
      .within_limits_divide(flexible.max(1));
    let end = area.size.width.within_limits_subtract(INSET);
    let mut at = INSET;

    for (column, value) in self.columns.iter().zip(values) {
      let (width, ink) = match column.width {
        ColumnWidth::Fixed(width) => (width, colors.soft),
        ColumnWidth::Flexible => (flexible_width, colors.text),
      };
      let visible_width = width.clamp(0, end.within_limits_subtract(at).max(0));
      let Ok(place) = cell(area, at, Width(visible_width));
      let Ok(()) = canvas.text(
        place,
        value,
        TextPaint {
          height: text_height,
          face: Face::Body,
          ink,
        },
        column.align,
      );
      at = at.within_limits_add(visible_width.within_limits_add(COLUMN_GAP));
    }

    Ok(())
  }

  fn draw_flexible(&self, remaining: &mut i32) -> Result<i32, Never> {
    let mut flexible = 0i32;

    for column in self.columns {
      match column.width {
        ColumnWidth::Fixed(width) => *remaining = remaining.within_limits_subtract(width.max(0)),
        ColumnWidth::Flexible => flexible = flexible.within_limits_add(1),
      }
    }

    Ok(flexible)
  }
}

struct Width(i32);

fn cell(area: Area, offset: i32, Width(width): Width) -> Result<Area, Never> {
  Ok(Area {
    origin: Point {
      x: area.origin.x.within_limits_add(offset),
      ..area.origin
    },
    size: Size {
      width: width.max(0),
      ..area.size
    },
  })
}

pub const PROPERTY_HEIGHT: i32 = 54;

pub struct Property<'a, A> {
  pub label: &'a str,
  pub value: &'a str,
  pub edit: Option<A>,
}

pub fn properties<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  fields: &[Property<'_, A>],
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(()) = canvas.panel(area, colors.ground, 12, Some(colors.fill));
  let lines = area
    .size
    .height
    .max(0)
    .within_limits_divide(PROPERTY_HEIGHT);
  let Ok(visible) = console_core_number_conversion::index(lines.cast_unsigned());
  let mut y = area.origin.y.within_limits_add(9);
  let width = area
    .size
    .width
    .within_limits_subtract(INSET.within_limits_multiply(2))
    .max(0);
  let x = area.origin.x.within_limits_add(INSET);

  for field in fields.iter().take(visible) {
    let label = Area {
      origin: Point { x, y },
      size: Size { width, height: 16 },
    };
    let value = Area {
      origin: Point {
        x,
        y: y.within_limits_add(17),
      },
      size: Size { width, height: 22 },
    };
    let Ok(()) = canvas.text(
      label,
      field.label,
      TextPaint {
        height: 12,
        face: Face::Body,
        ink: colors.soft,
      },
      Align::Left,
    );
    let answer = match field.edit {
      Some(action) => {
        let Ok(()) = canvas.panel(value, colors.panel, 6, Some(colors.edge));
        let Ok(()) = canvas.hit(value, action);
        let Ok(inset) = cell(value, 9, Width(value.size.width.within_limits_subtract(18)));
        inset
      }
      None => value,
    };
    let Ok(()) = canvas.text(
      answer,
      field.value,
      TextPaint {
        height: 13,
        face: Face::Body,
        ink: colors.text,
      },
      Align::Left,
    );
    y = y.within_limits_add(PROPERTY_HEIGHT);
  }

  Ok(())
}

fn rule<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  origin: Point<i32>,
  Width(width): Width,
  colors: &Wearing,
) -> Result<(), Never> {
  let area = Area {
    origin,
    size: Size { width, height: 1 },
  };

  canvas.panel(area, colors.fill, 0, None)
}

pub struct Choice<'a, A> {
  pub label: &'a str,
  pub action: A,
  pub selection: Selection,
}

pub fn segmented<A: Copy + PartialEq>(
  canvas: &mut Canvas<A>,
  area: Area,
  choices: &[Choice<'_, A>],
  colors: &Wearing,
) -> Result<(), Never> {
  let Ok(count) = console_core_number_conversion::fitted::<_, i32>(choices.len());
  let width = area
    .size
    .width
    .within_limits_subtract(6)
    .within_limits_divide(count.max(1));
  let Ok(()) = canvas.panel(area, colors.ground, 10, Some(colors.fill));
  let mut at = Area {
    origin: Point {
      x: area.origin.x.within_limits_add(3),
      y: area.origin.y.within_limits_add(3),
    },
    size: Size {
      width,
      height: area.size.height.within_limits_subtract(6),
    },
  };

  for choice in choices {
    let ink = match choice.selection {
      Selection::Current => {
        let Ok(()) = canvas.panel(at, colors.fill, 7, None);
        colors.text
      }
      Selection::Resting => colors.soft,
    };
    let Ok(()) = canvas.text(
      at,
      choice.label,
      TextPaint {
        height: 12,
        face: Face::Medium,
        ink,
      },
      Align::Center,
    );
    let Ok(()) = canvas.hit(at, choice.action);
    at.origin.x = at.origin.x.within_limits_add(width);
  }

  Ok(())
}
