//! Layout for a searchable catalogue and its scrolling entries.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_color::palette::Wearing;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_draw_painting::Lines;
use console_draw_surface::{Composition, Part};

use crate::canvas::{Area, AreaLayout, Face, Interaction, ROW_RADIUS, RowTone};
use crate::ui::list;
use crate::{field, fitting, marks, strip};

use super::{Button, Components, Frame, Link, Message, Notice, window};

struct Scroll {
  bottom: i32,
  offset: i32,
}

enum NoticePlacement {
  Header,
  Results,
}

pub struct Search<'a, A> {
  pub edit: A,
  pub clear: A,
  pub placeholder: &'a str,
  pub field: &'a field::TextField,
  pub preedit: Option<&'a Composition>,
}

pub enum Introduction<'a, A> {
  Empty {
    message: Message<'a>,
    link: Option<Link<'a, A>>,
  },
  None,
}

pub struct Entry<'a, A> {
  pub title: &'a str,
  pub detail: &'a str,
  pub indicator: &'a str,
  pub action: A,
}

pub struct Catalogue<'a, A> {
  pub header: strip::Header<'a, A>,
  pub search: Search<'a, A>,
  pub notice: Option<Notice<'a, A>>,
  pub status: &'a str,
  pub advisory: Option<Message<'a>>,
  pub problem: Option<Notice<'a, A>>,
  pub introduction: Introduction<'a, A>,
  pub scroll: i32,
}

#[must_use]
pub fn catalogue<'a, A: Copy + PartialEq>(
  view: &Catalogue<'_, A>,
  room: Size<u32>,
  colors: Wearing,
  interaction: Interaction<A>,
  rows: impl IntoIterator<Item = Entry<'a, A>>,
) -> Result<Frame<A>, Never> {
  let Ok(root) = window(room);
  let Ok(mut components) = Components::new(root, colors, interaction);
  let Ok((viewport, content, caret)) = components.catalogue_header(root, view);
  let Ok(headed) = components.results_status(content, view.status);
  let Ok(with_notices) = components.results_notices(headed, view);
  let Ok(cards) = components.introduction(with_notices, &view.introduction);
  let Ok((bottom, entries)) = components.entries(cards, viewport, rows);
  let Ok(()) = components.scrollbar(
    root,
    viewport,
    Scroll {
      bottom,
      offset: view.scroll,
    },
  );
  Ok(Frame {
    canvas: components.canvas.frame,
    caret,
    scroll_area: viewport,
    entries,
  })
}

impl<A: Copy + PartialEq> Components<A> {
  fn catalogue_header(
    &mut self,
    root: Area,
    view: &Catalogue<'_, A>,
  ) -> Result<(Area, Area, Option<Part>), Never> {
    let colors = self.colors;
    let Ok(()) = self.canvas.panel(root, colors.panel, 0, None);
    let Ok(header) = strip::window_area(root.size.width);
    let Ok(()) = strip::header(&mut self.canvas, header, &view.header, &colors);
    let x = header.origin.x;
    let width = header.size.width;
    let search_y = strip::CONTENT_TOP;
    let search_area = Area {
      origin: Point { x, y: search_y },
      size: Size {
        width,
        height: strip::HEIGHT,
      },
    };
    let Ok(caret) = self.search(search_area, &view.search);
    let list_y = search_y
      .within_limits_add(strip::HEIGHT)
      .within_limits_add(strip::GAP);
    let top = match &view.notice {
      Some(notice) => {
        let area = Area {
          origin: Point { x, y: list_y },
          size: Size { width, height: 56 },
        };
        let Ok(()) = self.notice(area, notice, NoticePlacement::Header);
        list_y.within_limits_add(62)
      }
      None => list_y,
    };

    let viewport = Area {
      origin: Point { x: 0, y: top },
      size: Size {
        width: root.size.width,
        height: root.size.height.within_limits_subtract(top),
      },
    };
    let Ok(()) = self.canvas.clip(viewport);
    let y = top.wrapping_add(4).wrapping_sub(view.scroll);
    let content = Area {
      origin: Point { x, y },
      size: Size {
        width,
        height: viewport.size.height,
      },
    };
    Ok((viewport, content, caret))
  }

  fn search(&mut self, area: Area, search: &Search<'_, A>) -> Result<Option<Part>, Never> {
    let Ok(text) = search.field.text();
    let empty = text.is_empty();
    let Ok(draft) = field::Draft::from_field(search.field, search.preedit);
    let content = match draft.text.as_str() {
      "" => field::Content::Placeholder(search.placeholder),
      written => field::Content::Value(written),
    };
    let Ok(editing) = self.search_editing(search.edit, draft.editing);
    let clear = (!empty).then_some(search.clear);
    let button_width = match clear.map(|_| area.size.width.min(58)) {
      Some(width) => width,
      None => 0,
    };
    let Ok(cursor) = field::Field {
      area,
      trailing: button_width,
      shortcut: field::FocusShortcut::Slash,
      content,
      editing,
    }
    .paint(&mut self.canvas.frame.shapes, &self.colors);
    let Ok(()) = self.search_targets(area, button_width, search.edit, clear);
    Ok(cursor)
  }

  fn search_editing(&self, edit: A, editing: field::Editing) -> Result<field::Editing, Never> {
    let focused = self.canvas.interaction.focus == Some(edit);
    Ok(match focused.then_some(editing) {
      Some(active) => active,
      None => field::Editing::Inactive,
    })
  }

  fn search_targets(
    &mut self,
    area: Area,
    button_width: i32,
    edit_action: A,
    clear: Option<A>,
  ) -> Result<(), Never> {
    let Ok(right) = area.right();
    let button = Area {
      origin: Point {
        x: right.within_limits_subtract(button_width),
        y: area.origin.y.within_limits_add(6),
      },
      size: Size {
        width: button_width.within_limits_subtract(6),
        height: area.size.height.within_limits_subtract(12),
      },
    };

    match clear {
      None => {
        let Ok(()) = self.canvas.hit(area, edit_action);
      }
      Some(clear_action) => {
        let edit = Area {
          size: Size {
            width: area.size.width.within_limits_subtract(button_width),
            height: area.size.height,
          },
          ..area
        };
        let Ok(()) = self.canvas.hit(edit, edit_action);
        let Ok(()) = self.icon_button(button, marks::SHUT, clear_action);
      }
    }

    Ok(())
  }

  fn icon_button(&mut self, area: Area, icon: &str, action: A) -> Result<(), Never> {
    let highlighted = [
      &self.canvas.interaction.focus,
      &self.canvas.interaction.hover,
    ]
    .contains(&&Some(action));
    let state = match highlighted.then_some(strip::Control::Focused) {
      Some(control) => control,
      None => strip::Control::Ready,
    };
    let Ok(()) = strip::paint_control(
      &mut self.canvas.frame.shapes,
      area,
      icon,
      state,
      &self.colors,
    );
    self.canvas.hit(area, action)
  }

  fn notice(
    &mut self,
    area: Area,
    notice: &Notice<'_, A>,
    placement: NoticePlacement,
  ) -> Result<(), Never> {
    let colors = self.colors;
    let (x, y) = (area.origin.x, area.origin.y);
    let Ok(()) = self
      .canvas
      .panel(area, colors.ground, 10, Some(colors.panel));
    let reserve = match (placement, notice.details) {
      (NoticePlacement::Results, _) => 154,
      (NoticePlacement::Header, Some(_)) => 160,
      (NoticePlacement::Header, None) => 80,
    };
    let width = area
      .size
      .width
      .wrapping_sub(reserve)
      .wrapping_sub(20)
      .max(70);
    let title_y = y.wrapping_add(notice.message.detail.as_ref().map_or(16, |_| 6));
    let title = Area {
      origin: Point {
        x: x.wrapping_add(13),
        y: title_y,
      },
      size: Size { width, height: 22 },
    };
    let Ok(()) = self.text(
      title,
      notice.message.title,
      super::TextPaint {
        height: 15,
        face: Face::Medium,
        ink: colors.text,
      },
      Lines(1),
    );

    match notice.message.detail {
      Some(detail) => {
        let row = Area {
          origin: Point {
            x: x.wrapping_add(13),
            y: y.wrapping_add(29),
          },
          size: Size { width, height: 20 },
        };
        let Ok(()) = self.text(
          row,
          detail,
          super::TextPaint {
            height: 12,
            face: Face::Body,
            ink: colors.soft,
          },
          Lines(1),
        );
      }
      None => {}
    }

    self.notice_details(area, notice, y)
  }

  fn notice_details(&mut self, area: Area, notice: &Notice<'_, A>, y: i32) -> Result<(), Never> {
    let Ok(right) = area.right();

    match notice.details {
      Some(link) => {
        let button = Area {
          origin: Point {
            x: right.wrapping_sub(160),
            y: y.wrapping_add(11),
          },
          size: Size {
            width: 86,
            height: 34,
          },
        };
        let Ok(()) = self.button(button, link, Button::Normal);
      }
      None => {}
    }

    match notice.retry {
      Some(action) => {
        let button = Area {
          origin: Point {
            x: right.wrapping_sub(66),
            y: y.wrapping_add(11),
          },
          size: Size {
            width: 58,
            height: 34,
          },
        };
        let Ok(()) = self.icon_button(button, marks::RELOAD, action);
      }
      None => {}
    }

    Ok(())
  }

  fn results_status(&mut self, mut area: Area, status: &str) -> Result<Area, Never> {
    match status {
      "" => {}
      text => {
        let mut line = area;
        line.size.height = 28;
        let Ok(()) = self.text(
          line,
          text,
          super::TextPaint {
            height: 14,
            face: Face::Body,
            ink: self.colors.soft,
          },
          Lines(1),
        );
        area.origin.y = area.origin.y.within_limits_add(line.size.height);
      }
    }

    Ok(area)
  }

  fn results_notices(&mut self, mut area: Area, view: &Catalogue<'_, A>) -> Result<Area, Never> {
    let colors = self.colors;

    match view.advisory {
      Some(message) => {
        let (x, y) = (area.origin.x, area.origin.y);
        let width = area.size.width;
        let panel = Area {
          origin: Point { x, y },
          size: Size { width, height: 66 },
        };
        let Ok(()) = self.canvas.panel(panel, colors.ground, 9, None);
        let title = Area {
          origin: Point {
            x: x.wrapping_add(14),
            y: y.wrapping_add(8),
          },
          size: Size {
            width: width.wrapping_sub(28),
            height: 21,
          },
        };
        let Ok(()) = self.text(
          title,
          message.title,
          super::TextPaint {
            height: 15,
            face: Face::Medium,
            ink: colors.text,
          },
          Lines(1),
        );

        match message.detail {
          Some(detail) => {
            let row = Area {
              origin: Point {
                x: title.origin.x,
                y: y.wrapping_add(32),
              },
              size: Size {
                width: title.size.width,
                height: 22,
              },
            };
            let Ok(()) = self.text(
              row,
              detail,
              super::TextPaint {
                height: 13,
                face: Face::Body,
                ink: colors.soft,
              },
              Lines(1),
            );
          }
          None => {}
        }

        area.origin.y = y.wrapping_add(77);
      }
      None => {}
    }

    self.results_notices_problem(&mut area, view)
  }

  fn results_notices_problem(
    &mut self,
    area: &mut Area,
    view: &Catalogue<'_, A>,
  ) -> Result<Area, Never> {
    match &view.problem {
      Some(problem) => {
        let mut panel = *area;
        panel.size.height = 56;
        let Ok(()) = self.notice(panel, problem, NoticePlacement::Results);
        area.origin.y = area.origin.y.wrapping_add(67);
      }
      None => {}
    }

    Ok(*area)
  }

  fn introduction(&mut self, area: Area, intro: &Introduction<'_, A>) -> Result<Area, Never> {
    match intro {
      Introduction::Empty { message, link } => self.empty(area, *message, *link),
      Introduction::None => Ok(area),
    }
  }

  fn empty(
    &mut self,
    mut area: Area,
    message: Message<'_>,
    link: Option<Link<'_, A>>,
  ) -> Result<Area, Never> {
    let colors = self.colors;
    let (x, y) = (area.origin.x, area.origin.y);
    let panel = Area {
      origin: Point { x, y },
      size: Size {
        width: area.size.width,
        height: 92,
      },
    };
    let Ok(()) = self
      .canvas
      .panel(panel, colors.ground, 10, Some(colors.panel));
    let width = area.size.width.wrapping_sub(34);
    let title = Area {
      origin: Point {
        x: x.wrapping_add(17),
        y: y.wrapping_add(13),
      },
      size: Size { width, height: 25 },
    };
    let Ok(()) = self.text(
      title,
      message.title,
      super::TextPaint {
        height: 17,
        face: Face::Medium,
        ink: colors.text,
      },
      Lines(1),
    );

    match message.detail {
      Some(detail) => {
        let row = Area {
          origin: Point {
            x: title.origin.x,
            y: y.wrapping_add(47),
          },
          size: Size { width, height: 22 },
        };
        let Ok(()) = self.text(
          row,
          detail,
          super::TextPaint {
            height: 14,
            face: Face::Body,
            ink: colors.soft,
          },
          Lines(1),
        );
      }
      None => {}
    }

    area.origin.y = y.wrapping_add(105);

    match link {
      Some(next) => {
        let button = Area {
          origin: Point {
            x,
            y: area.origin.y,
          },
          size: Size {
            width: 95,
            height: 39,
          },
        };
        let Ok(()) = self.button(button, next, Button::Normal);
        area.origin.y = area.origin.y.wrapping_add(52);
      }
      None => {}
    }

    Ok(area)
  }

  fn entries<'a>(
    &mut self,
    mut area: Area,
    viewport: Area,
    rows: impl IntoIterator<Item = Entry<'a, A>>,
  ) -> Result<(i32, Vec<(A, Area)>), Never> {
    area.size.height = strip::HEIGHT;
    let mut entries = Vec::new();

    for entry in rows {
      entries.push((entry.action, area));
      let Ok(visible) = area.inside(viewport);

      match visible.map(|_| area) {
        Some(entry_area) => {
          let Ok(()) = self.entry(entry_area, &entry);
        }
        None => {}
      }

      area.origin.y = area.origin.y.within_limits_add(fitting::ROW);
    }

    Ok((area.origin.y, entries))
  }

  fn entry(&mut self, area: Area, entry: &Entry<'_, A>) -> Result<(), Never> {
    let colors = self.colors;
    let active = self.canvas.interaction.focus == Some(entry.action);
    let tone = match active.then_some(RowTone::Focused) {
      Some(focused) => focused,
      None => RowTone::Normal,
    };
    let Ok(row) = tone.colors(&colors);
    let Ok(()) = self.canvas.panel(area, row.fill, ROW_RADIUS, None);
    let (x, y) = (area.origin.x, area.origin.y);
    let left = x.within_limits_add(16);
    let width = area.size.width.within_limits_subtract(64);
    let label_area = Area {
      origin: Point {
        x: left,
        y: y.within_limits_add(2),
      },
      size: Size {
        width,
        height: area.size.height.within_limits_subtract(4),
      },
    };
    let Ok(()) = list::label(
      &mut self.canvas,
      label_area,
      list::Label {
        title: entry.title,
        detail: entry.detail,
      },
      &row,
    );
    let Ok(edge) = area.right();
    let mark = Area {
      origin: Point {
        x: edge.within_limits_subtract(37),
        y,
      },
      size: Size {
        width: 28,
        height: area.size.height,
      },
    };
    let Ok(()) = self.text(
      mark,
      entry.indicator,
      super::TextPaint {
        height: 19,
        face: Face::Body,
        ink: row.ink,
      },
      Lines(1),
    );
    self.canvas.hit(area, entry.action)
  }

  fn scrollbar(&mut self, root: Area, viewport: Area, scroll: Scroll) -> Result<(), Never> {
    let overflow = scroll
      .bottom
      .within_limits_add(scroll.offset)
      .within_limits_add(14)
      .within_limits_subtract(root.size.height)
      .max(0);
    self.canvas.frame.max_scroll = overflow;
    let Ok(()) = self.canvas.lift_clip(root);

    self
      .canvas
      .frame
      .add_scrollbar(viewport, scroll.offset, &self.colors)
  }
}
