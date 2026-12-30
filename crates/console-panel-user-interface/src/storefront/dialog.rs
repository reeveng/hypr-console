//! Standalone layouts for package details, confirmation, and reports.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_color::palette::Wearing;
use console_core_geometry::{Insets, Point, Size};
use console_core_never::Never;
use console_draw_painting::Lines;

use crate::canvas::{Area, AreaLayout, Face, Interaction};

use super::{Button, Components, Frame, Link, Message, window};

pub struct Dialog<'a, A> {
  pub close: A,
  pub body: DialogBody<'a, A>,
}

pub enum DetailActions<'a, A> {
  WithHint {
    primary: Link<'a, A>,
    hint: &'a str,
  },
  PrimaryOrStatus {
    primary: Option<Link<'a, A>>,
    status: &'a str,
    secondary: Option<Link<'a, A>>,
  },
  Message(&'a str),
}

pub enum DialogBody<'a, A> {
  Details {
    title: &'a str,
    subtitle: &'a str,
    description: &'a str,
    footprint: &'a str,
    actions: DetailActions<'a, A>,
    feedback: Option<Message<'a>>,
  },
  Confirmation {
    title: &'a str,
    description: &'a str,
    confirm: Link<'a, A>,
    cancel: Link<'a, A>,
  },
  Report {
    title: &'a str,
    report: &'a str,
  },
}

#[must_use]
pub fn dialog<A: Copy + PartialEq>(
  view: &Dialog<'_, A>,
  room: Size<u32>,
  colors: Wearing,
  interaction: Interaction<A>,
) -> Result<Frame<A>, Never> {
  let Ok(root) = window(room);
  let Ok(mut components) = Components::new(root, colors, interaction);
  let Ok(()) = components.canvas.clip(root);
  let Ok(()) = components.canvas.panel(root, colors.panel, 0, None);
  let Ok(padding) = Insets::uniform(20);
  let Ok(content) = root.inset(padding);
  let Ok(right) = content.right();
  let Ok(()) = crate::strip::header_control(
    &mut components.canvas,
    Point {
      x: right.within_limits_subtract(crate::strip::HEIGHT),
      y: content.origin.y,
    },
    crate::marks::SHUT,
    Some(view.close),
    &colors,
  );
  let Ok(()) = components.dialog_body(content, &view.body);
  Ok(Frame {
    canvas: components.canvas.frame,
    caret: None,
    scroll_area: Area::default(),
    entries: Vec::new(),
  })
}

impl<A: Copy + PartialEq> Components<A> {
  fn dialog_body(&mut self, content: Area, body: &DialogBody<'_, A>) -> Result<(), Never> {
    let (x, y) = (content.origin.x, content.origin.y);
    let width = content.size.width;
    let mut heading = Area {
      origin: content.origin,
      size: Size {
        width: width.wrapping_sub(72),
        height: 42,
      },
    };
    let controls = y.within_limits_add(157);
    let colors = self.colors;

    match body {
      DialogBody::Details {
        title,
        subtitle,
        description,
        footprint,
        actions,
        feedback,
      } => {
        let Ok(()) = self.text(
          heading,
          title,
          super::TextPaint {
            height: 26,
            face: Face::Medium,
            ink: colors.text,
          },
          Lines(1),
        );
        let version = Area {
          origin: Point {
            x,
            y: y.within_limits_add(44),
          },
          size: Size { width, height: 22 },
        };
        let Ok(()) = self.text(
          version,
          subtitle,
          super::TextPaint {
            height: 13,
            face: Face::Body,
            ink: colors.soft,
          },
          Lines(1),
        );
        let detail = Area {
          origin: Point {
            x,
            y: y.within_limits_add(76),
          },
          size: Size { width, height: 74 },
        };
        let Ok(()) = self.text(
          detail,
          description,
          super::TextPaint {
            height: 16,
            face: Face::Body,
            ink: colors.text,
          },
          Lines(3),
        );
        let size = Area {
          origin: Point {
            x,
            y: y.within_limits_add(150),
          },
          size: Size { width, height: 32 },
        };
        let Ok(()) = self.text(
          size,
          footprint,
          super::TextPaint {
            height: 14,
            face: Face::Body,
            ink: colors.soft,
          },
          Lines(2),
        );
        let buttons = Area {
          origin: Point {
            x,
            y: y.within_limits_add(190),
          },
          size: Size { width, height: 41 },
        };
        let Ok(()) = self.detail_actions(buttons, actions);

        match feedback {
          Some(message) => self.detail_feedback(content, *message),
          None => Ok(()),
        }
      }
      DialogBody::Confirmation {
        title,
        description,
        confirm,
        cancel,
      } => {
        let Ok(()) = self.text(
          heading,
          title,
          super::TextPaint {
            height: 25,
            face: Face::Medium,
            ink: colors.text,
          },
          Lines(1),
        );
        let detail = Area {
          origin: Point {
            x,
            y: y.wrapping_add(73),
          },
          size: Size { width, height: 52 },
        };
        let Ok(()) = self.text(
          detail,
          description,
          super::TextPaint {
            height: 16,
            face: Face::Body,
            ink: colors.soft,
          },
          Lines(2),
        );
        let primary = Area {
          origin: Point { x, y: controls },
          size: Size {
            width: 148,
            height: 41,
          },
        };
        let Ok(()) = self.button(primary, *confirm, Button::Primary);
        let secondary = Area {
          origin: Point {
            x: x.wrapping_add(160),
            y: controls,
          },
          size: Size {
            width: 85,
            height: 41,
          },
        };
        self.button(secondary, *cancel, Button::Normal)
      }
      DialogBody::Report { title, report } => {
        heading.size.height = 44;
        let Ok(()) = self.text(
          heading,
          title,
          super::TextPaint {
            height: 19,
            face: Face::Medium,
            ink: colors.text,
          },
          Lines(2),
        );
        let surface = Area {
          origin: Point {
            x,
            y: y.wrapping_add(57),
          },
          size: Size {
            width,
            height: content.size.height.wrapping_sub(57),
          },
        };
        let Ok(()) = self.canvas.panel(surface, colors.night, 8, None);
        let Ok(padding) = Insets::uniform(11);
        let Ok(room) = surface.inset(padding);
        let lines = i32::cast_unsigned(room.size.height.wrapping_div(17).max(1));
        self.text(
          room,
          report,
          super::TextPaint {
            height: 12,
            face: Face::Body,
            ink: colors.soft,
          },
          Lines(lines),
        )
      }
    }
  }

  fn detail_feedback(&mut self, area: Area, message: Message<'_>) -> Result<(), Never> {
    let title = Area {
      origin: Point {
        y: area.origin.y.within_limits_add(240),
        ..area.origin
      },
      size: Size {
        height: 22,
        ..area.size
      },
    };
    let Ok(()) = self.text(
      title,
      message.title,
      super::TextPaint {
        height: 15,
        face: Face::Medium,
        ink: self.colors.text,
      },
      Lines(1),
    );

    match message.detail {
      Some(detail) => {
        let text = Area {
          origin: Point {
            y: title.origin.y.within_limits_add(25),
            ..title.origin
          },
          size: Size {
            height: 41,
            ..title.size
          },
        };
        self.text(
          text,
          detail,
          super::TextPaint {
            height: 14,
            face: Face::Body,
            ink: self.colors.soft,
          },
          Lines(2),
        )
      }
      None => Ok(()),
    }
  }

  fn detail_actions(&mut self, area: Area, actions: &DetailActions<'_, A>) -> Result<(), Never> {
    let (x, y) = (area.origin.x, area.origin.y);

    match actions {
      DetailActions::WithHint { primary, hint } => {
        let button = Area {
          origin: Point { x, y },
          size: Size {
            width: 97,
            height: 41,
          },
        };
        let Ok(()) = self.button(button, *primary, Button::Primary);
        let detail = Area {
          origin: Point {
            x: x.wrapping_add(112),
            y,
          },
          size: Size {
            width: area.size.width.wrapping_sub(112),
            height: 41,
          },
        };
        self.text(
          detail,
          hint,
          super::TextPaint {
            height: 14,
            face: Face::Body,
            ink: self.colors.soft,
          },
          Lines(1),
        )
      }
      DetailActions::PrimaryOrStatus {
        primary,
        status,
        secondary,
      } => {
        let button = Area {
          origin: Point { x, y },
          size: Size {
            width: 151,
            height: 41,
          },
        };

        let Ok(()) = self.detail_actions_for_primary_or_status(primary, status, button);

        match secondary {
          Some(link) => {
            let secondary_button = Area {
              origin: Point {
                x: x.wrapping_add(164),
                y,
              },
              size: Size {
                width: 98,
                height: 41,
              },
            };
            self.button(secondary_button, *link, Button::Normal)
          }
          None => Ok(()),
        }
      }
      DetailActions::Message(message) => {
        let room = Area {
          origin: Point { x, y },
          size: Size {
            width: area.size.width,
            height: 45,
          },
        };
        self.text(
          room,
          message,
          super::TextPaint {
            height: 14,
            face: Face::Body,
            ink: self.colors.soft,
          },
          Lines(2),
        )
      }
    }
  }

  fn detail_actions_for_primary_or_status(
    &mut self,
    primary: &Option<Link<'_, A>>,
    status: &&str,
    button: console_core_geometry::Rectangle<i32>,
  ) -> Result<(), Never> {
    match primary {
      Some(link) => {
        let Ok(()) = self.button(button, *link, Button::Primary);
      }
      None => {
        let Ok(()) = self.text(
          button,
          status,
          super::TextPaint {
            height: 15,
            face: Face::Medium,
            ink: self.colors.pink,
          },
          Lines(1),
        );
      }
    }

    Ok(())
  }
}
