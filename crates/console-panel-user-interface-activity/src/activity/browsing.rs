//! Browser history uses Console's standard list rows and date controls.

use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_panel_user_interface_canvas::canvas::{Align, Area, AreaLayout, ROW_RADIUS, RowTone};
use console_panel_user_interface_list::list::{self, Label};
use console_panel_user_interface_strip::strip;

use super::{
  BrowserHistory, Coverage, Lettering, SCOPE_WIDTH, Scene, VisitedPage, scope_choices,
};

const ROW: i32 = {
  let Ok(value) = WithinLimits(strip::HEIGHT).add(strip::PAD);
  value
};

pub(super) fn draw(scene: &mut Scene<'_>, column: Area) -> Result<i32, Never> {
  let Ok(right) = column.right();
  let (title_width, scope_top, header_height) =
    match ::core::cmp::PartialOrd::partial_cmp(&(column.size.width), &(500)) {
      Some(::core::cmp::Ordering::Less) => {
        (column.size.width, column.origin.y.within_limits_add(32), 86)
      }
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => (
        column.size.width.within_limits_subtract(SCOPE_WIDTH),
        column.origin.y,
        strip::HEIGHT.within_limits_add(strip::GAP),
      ),
    };
  let Ok(()) = scope_choices(
    scene,
    Point {
      x: right,
      y: scope_top,
    },
  );
  let Ok(()) = scene.text(
    Area {
      size: Size {
        height: 30,
        width: title_width,
      },
      ..column
    },
    "Most visited pages",
    Lettering {
      style: TextStyle::Headline,
      ink: scene.palette.ink,
      align: Align::Left,
    },
  );
  let rows = Area {
    origin: Point {
      y: column.origin.y.within_limits_add(header_height),
      ..column.origin
    },
    ..column
  };

  match scene.app.browser_history {
    BrowserHistory::Loading => message(scene, rows, "Reading browser history…"),
    BrowserHistory::Message(text) => message(scene, rows, text),
    BrowserHistory::Pages {
      ranked,
      ref coverage,
    } => {
      let Ok(y) = draw_pages(scene, rows, coverage);
      let remaining = Area {
        origin: Point { y, ..rows.origin },
        ..rows
      };

      draw_on_pages(scene, ranked, coverage, y, remaining)
    }
  }
}

fn draw_pages(
  scene: &mut Scene<'_>,
  rows: console_core_geometry::Rectangle<i32>,
  coverage: &Coverage,
) -> Result<i32, Never> {
  let notice = match coverage {
    Coverage::Loading => Some("Loading remaining browser profiles…"),
    Coverage::Complete => None,
    Coverage::Incomplete => Some("Some browser profiles could not be read"),
  };
  Ok(match notice {
    Some(text) => {
      let Ok(end) = message(scene, rows, text);
      end
    }
    None => rows.origin.y,
  })
}

fn draw_on_pages(
  scene: &mut Scene<'_>,
  ranked: &[VisitedPage],
  coverage: &Coverage,
  y: i32,
  remaining: console_core_geometry::Rectangle<i32>,
) -> Result<i32, Never> {
  match ranked {
    [] => match coverage {
      Coverage::Loading => Ok(y),
      Coverage::Complete | Coverage::Incomplete => {
        message(scene, remaining, "No page visits in this period")
      }
    },
    [_, ..] => list_pages(scene, remaining, ranked),
  }
}

fn message(scene: &mut Scene<'_>, area: Area, text: &str) -> Result<i32, Never> {
  let row = Area {
    size: Size {
      height: 34,
      ..area.size
    },
    ..area
  };
  let Ok(()) = scene.text(
    row,
    text,
    Lettering {
      style: TextStyle::Callout,
      ink: scene.palette.quiet,
      align: Align::Left,
    },
  );

  row.bottom()
}

fn list_pages(scene: &mut Scene<'_>, area: Area, pages: &[VisitedPage]) -> Result<i32, Never> {
  let stride = ROW.within_limits_add(strip::GAP);
  let y = area.origin.y;
  let Ok(visible) = scene.rows_on_screen(area.origin, stride);
  let Ok(skip) = index(visible.start);
  let Ok(take) = index(visible.end.within_limits_subtract(visible.start));
  let Ok(skipped) = fitted::<u32, i32>(visible.start);
  let mut row = Area {
    origin: Point {
      y: y.within_limits_add(skipped.within_limits_multiply(stride)),
      ..area.origin
    },
    size: Size {
      height: ROW,
      ..area.size
    },
  };

  for page in pages.iter().skip(skip).take(take) {
    let Ok(()) = page_row(scene, row, page);
    row.origin.y = row.origin.y.within_limits_add(stride);
  }

  let Ok(count) = fitted::<_, i32>(pages.len());
  Ok(y.within_limits_add(count.within_limits_multiply(stride)))
}

fn page_row(scene: &mut Scene<'_>, row: Area, page: &VisitedPage) -> Result<(), Never> {
  let Ok(colors) = RowTone::Normal.colors(&scene.palette.chrome);
  let Ok(()) = scene.canvas.panel(row, colors.fill, ROW_RADIUS, None);
  let inset = strip::PAD.within_limits_multiply(2);
  let width = row
    .size
    .width
    .within_limits_subtract(inset.within_limits_multiply(2));
  let count_width = 96;
  let area = Area {
    origin: Point {
      x: row.origin.x.within_limits_add(inset),
      ..row.origin
    },
    size: Size {
      width: width.within_limits_subtract(count_width),
      ..row.size
    },
  };
  let label = match page.title.trim() {
    "" => Label {
      title: &page.url,
      detail: "",
    },
    title => Label {
      title,
      detail: &page.url,
    },
  };
  let Ok(()) = list::label(&mut scene.canvas, area, label, &colors);
  let mut count = area;
  let Ok(right) = area.right();
  count.origin.x = right;
  count.size.width = count_width;
  let text = match page.visits {
    1 => String::from("1 visit"),
    visits => format!("{visits} visits"),
  };

  scene.text(
    count,
    &text,
    Lettering {
      style: TextStyle::Footnote,
      ink: colors.quiet,
      align: Align::Right,
    },
  )
}
