//! Settings are drawn over the page and take input until dismissed.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_color::palette::Wearing;
use console_core_fonts::Font;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_highlight::{Actions, Heading, Press, Resolution, under};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_input_key_symbols::Keysym;
use console_panel_user_interface::ui::painting::{self, Frame};
use console_panel_user_interface::ui::shapes::{Edge, Shape, hover_indicator};

use crate::reader::{Mode, TextSize};
use crate::renderer::Renderer;
use crate::toolbar::{
  Action, CONTROL, HEIGHT, Navigation, NewTab, PageTool, SHIFT, Status, WindowCommand, measured,
  panel, words,
};

const ROW: i32 = 32;
const GAP: i32 = 4;
const INSET: i32 = 12;
const MAX_WIDTH: i32 = 320;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
  Engines,
  Engine(Renderer),
  PrivateTab,
  Reader(Option<Mode>),
  Text(TextSize),
}

#[derive(Clone, Copy, Default)]
enum View {
  #[default]
  Closed,
  Settings,
  EngineList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Visibility {
  Hidden,
  Visible,
}

#[derive(Default)]
pub(crate) struct Settings {
  view: View,
  focus: Option<u32>,
  bounds: Option<Rectangle<i32>>,
  frames: Vec<Rectangle<i32>>,
  controls: Vec<Control>,
}

impl Settings {
  #[must_use]
  pub(crate) fn visibility(&self) -> Result<Visibility, console_core_never::Never> {
    Ok(match self.view {
      View::Closed => Visibility::Hidden,
      View::Settings | View::EngineList => Visibility::Visible,
    })
  }

  pub(crate) fn open(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      self.view = View::Settings;
      self.focus = Some(0);
    };

    Ok(())
  }

  pub(crate) fn close(&mut self) -> core::result::Result<Action, console_core_never::Never> {
    self.view = View::Closed;
    self.focus = None;

    Ok(Action::View(PageTool::SettingsChanged))
  }

  pub(crate) fn tap(
    &mut self,
    point: Point<i32>,
    status: &Status,
  ) -> core::result::Result<Action, console_core_never::Never> {
    let Ok(resolve) = self.resolve(Press::Tap(point));

    Ok(match resolve {
      Resolution::Activate { target, action } => {
        self.focus = Some(target);
        let Ok(activate) = self.activate(action, status);

        activate
      }
      Resolution::Focus(_) | Resolution::Pass => {
        let inside = self.bounds.and_then(|frame| {
          let Ok(over) = under(point, &[frame]);
          over
        });

        match SettingsHit::from(inside.is_some()) {
          SettingsHit::Inside => Action::Handled,
          SettingsHit::Outside => {
            let Ok(close) = self.close();

            close
          }
        }
      }
    })
  }

  pub(crate) fn hover_area(
    &self,
    point: Point<i32>,
  ) -> Result<Option<Rectangle<i32>>, console_core_never::Never> {
    let Ok(hit) = under(point, &self.frames);

    Ok(hit.and_then(|position| {
      let Ok(index) = console_core_number_conversion::index(position);

      self.frames.get(index).copied()
    }))
  }

  pub(crate) fn key(&mut self, key: Keysym, mods: u32, status: &Status) -> Result<Action, Never> {
    match (mods, key) {
      (0, Keysym::Escape) => self.escape(),
      (0, Keysym::F6 | Keysym::F18 | Keysym::XF86Launch9) => self.close(),
      (0, Keysym::Return | Keysym::KP_Enter | Keysym::space) => self.select(status),
      _ => self.shortcut(key, mods, status),
    }
  }

  fn escape(&mut self) -> Result<Action, Never> {
    match self.view {
      View::EngineList => {
        let Ok(()) = self.open();
        Ok(Action::View(PageTool::SettingsChanged))
      }
      View::Closed | View::Settings => self.close(),
    }
  }

  fn select(&mut self, status: &Status) -> Result<Action, Never> {
    let Ok(selection) = self.resolve(Press::Select);

    match selection {
      Resolution::Activate { action, .. } => self.activate(action, status),
      Resolution::Focus(_) | Resolution::Pass => Ok(Action::Handled),
    }
  }

  fn shortcut(&mut self, key: Keysym, mods: u32, status: &Status) -> Result<Action, Never> {
    match (mods, key, status.reader) {
      (0, Keysym::F9, _) => self.activate(Control::Reader(Some(Mode::Dark)), status),
      (SHIFT, Keysym::F9, _) => self.activate(Control::Reader(Some(Mode::Desktop)), status),
      (CONTROL, Keysym::minus, Some(Mode::Dark)) => {
        self.activate(Control::Text(TextSize::Smaller), status)
      }
      (CONTROL, Keysym::equal, Some(Mode::Dark)) => {
        self.activate(Control::Text(TextSize::Larger), status)
      }
      _ => self.move_focus(key, mods),
    }
  }

  fn move_focus(&mut self, key: Keysym, mods: u32) -> Result<Action, Never> {
    let Ok(direction) = heading(key, mods);
    let toward = match direction {
      Some(target) => target,
      None => return Ok(Action::Handled),
    };
    let Ok(resolved) = self.resolve(Press::Toward(toward));

    match resolved {
      Resolution::Focus(target) => self.focus = Some(target),
      Resolution::Activate { .. } | Resolution::Pass => {}
    }

    Ok(Action::Handled)
  }

  #[must_use]
  fn resolve(
    &self,
    press: Press,
  ) -> core::result::Result<Resolution<Control>, console_core_never::Never> {
    Ok(match Actions::new(&self.frames, &self.controls) {
      Ok(actions) => {
        let Ok(resolution) = actions.resolve(press, self.focus);
        resolution
      }
      Err(fault) => {
        console_core_logging::error!(
          "browser settings layout does not match its controls: {fault:?}"
        );
        Resolution::Pass
      }
    })
  }

  fn activate(&mut self, control: Control, status: &Status) -> Result<Action, Never> {
    Ok(match control {
      Control::Engines => return self.toggle_engines(),
      Control::Engine(renderer) => {
        let Ok(()) = self.open();
        Action::Page(Navigation::Switch(renderer))
      }
      Control::PrivateTab => {
        let Ok(_) = self.close();
        Action::Window(WindowCommand::NewTab(NewTab::Private))
      }
      Control::Reader(mode) => return reader_action(mode, status),
      Control::Text(size) => Action::View(PageTool::ReaderText(size)),
    })
  }

  fn toggle_engines(&mut self) -> Result<Action, Never> {
    match self.view {
      View::EngineList => {
        let Ok(()) = self.open();
      }
      View::Settings | View::Closed => {
        self.view = View::EngineList;
        self.focus = Some(1);
      }
    }

    Ok(Action::View(PageTool::SettingsChanged))
  }

  pub(crate) fn paint(
    &mut self,
    pixels: &mut [u8],
    frame: Frame,
    style: Style<'_>,
    MenuState {
      status,
      renderers,
      pointer,
    }: MenuState<'_>,
  ) -> Result<(), painting::Cannot> {
    let Style { palette, font } = style;
    let choices = match self.view {
      View::Closed => return Ok(()),
      View::Settings => &[],
      View::EngineList => renderers,
    };
    self.frames.clear();
    self.controls.clear();
    let Ok(choice_count) = fitted::<_, u32>(choices.len());
    let Ok(bounds) = settings_bounds(frame.points, choice_count, status.reader);
    let Point { x: left, y: top } = bounds.origin;
    let wide = bounds.size.width;
    self.bounds = Some(bounds);
    let Ok(backdrop) = panel(
      bounds,
      10,
      palette.panel,
      Edge::Of {
        wide: 1,
        color: palette.edge,
      },
    );
    let mut shapes = vec![backdrop];
    let content = wide
      .within_limits_subtract(::core::primitive::i32::wrapping_mul(2, INSET))
      .max(1);
    let x = left.within_limits_add(INSET);
    let origin = Point {
      x,
      y: top.within_limits_add(INSET),
    };
    let Ok(reader_heading) = self.add_rows(origin, content, choices);
    let Ok(label) = self.engine_label(status);
    let Ok(()) = label_at(
      &mut shapes,
      reader_heading,
      "Reader",
      (font, palette.text),
      Alignment::Start,
    );

    match status.reader {
      Some(Mode::Dark) => {
        let row_pitch = ROW.within_limits_add(GAP);
        let y = reader_heading
          .origin
          .y
          .within_limits_add(row_pitch)
          .within_limits_add(row_pitch);
        let text_controls = content.within_limits_subtract(80).max(0);
        let Ok(()) = label_at(
          &mut shapes,
          {
            let Ok(explicit_value) = rectangle(
              Point { x, y },
              Size {
                width: text_controls,
                height: ROW,
              },
            );
            explicit_value
          },
          "Text size   Ctrl+− / Ctrl+=",
          (font, palette.text),
          Alignment::Start,
        );
        let buttons = x.within_limits_add(text_controls);
        let Ok(()) = self.add(Control::Text(TextSize::Smaller), {
          let Ok(explicit_value) = rectangle(
            Point { x: buttons, y },
            Size {
              width: 36,
              height: ROW,
            },
          );
          explicit_value
        });
        let Ok(()) = self.add(Control::Text(TextSize::Larger), {
          let Ok(explicit_value) = rectangle(
            Point {
              x: buttons.within_limits_add(40),
              y,
            },
            Size {
              width: 36,
              height: ROW,
            },
          );
          explicit_value
        });
      }
      None | Some(Mode::Desktop) => {}
    }

    let Ok(()) = self.paint_controls(&mut shapes, &label, style, status);
    let Ok(()) = self.paint_hover(&mut shapes, pointer, palette);
    painting::over(pixels, frame, &shapes)
  }

  fn paint_hover(
    &self,
    shapes: &mut Vec<Shape>,
    pointer: Option<Point<i32>>,
    palette: &Wearing,
  ) -> Result<(), console_core_never::Never> {
    let target = pointer.and_then(|point| {
      let Ok(hit) = self.hover_area(point);

      hit
    });

    match target {
      Some(area) => {
        let Ok(size) = console_panel_user_interface::canvas::AreaLayout::pixel_size(area);
        let Ok(indicator) = hover_indicator(area.origin, size, (palette.pink, palette.night));
        shapes.extend(indicator);
      }
      None => {}
    }

    Ok(())
  }

  fn add_rows(
    &mut self,
    origin: Point<i32>,
    content: i32,
    choices: &[Renderer],
  ) -> Result<Rectangle<i32>, console_core_never::Never> {
    let pitch = ROW.within_limits_add(GAP);
    let Point { x, mut y } = origin;
    let size = Size {
      width: content,
      height: ROW,
    };
    let Ok(engine) = rectangle(origin, size);
    let Ok(()) = self.add(Control::Engines, engine);
    y = y.within_limits_add(pitch);

    for renderer in choices {
      let Ok(area) = rectangle(Point { x, y }, size);
      let Ok(()) = self.add(Control::Engine(*renderer), area);
      y = y.within_limits_add(pitch);
    }

    let Ok(private) = rectangle(Point { x, y }, size);
    let Ok(()) = self.add(Control::PrivateTab, private);
    y = y.within_limits_add(pitch);
    let Ok(heading) = rectangle(Point { x, y }, size);
    y = y.within_limits_add(pitch);
    let segment = content
      .within_limits_subtract(::core::primitive::i32::wrapping_mul(2, GAP))
      .wrapping_div(3)
      .max(1);
    let choice_size = Size {
      width: segment,
      height: ROW,
    };

    for (offset, reader) in [
      (0_i32, None),
      (1, Some(Mode::Dark)),
      (2, Some(Mode::Desktop)),
    ] {
      let left =
        x.within_limits_add(offset.within_limits_multiply(segment.within_limits_add(GAP)));
      let Ok(area) = rectangle(Point { x: left, y }, choice_size);
      let Ok(()) = self.add(Control::Reader(reader), area);
    }

    Ok(heading)
  }

  fn engine_label(&self, status: &Status) -> Result<String, Never> {
    let Ok(engine) = status.renderer.label();
    let arrow = match self.view {
      View::EngineList => "▴",
      View::Settings | View::Closed => "▾",
    };

    Ok(format!("Engine   {engine} {arrow}"))
  }

  fn paint_controls(
    &self,
    shapes: &mut Vec<Shape>,
    engine_label: &str,
    style: Style<'_>,
    status: &Status,
  ) -> Result<(), Never> {
    for (index, (area, control)) in self.frames.iter().zip(&self.controls).enumerate() {
      let Ok(position) = fitted(index);
      let Ok(activity) = control.activity(status);
      let Ok(caption) = control.caption(engine_label);
      let edge = match activity {
        ControlActivity::Active => ControlEdge::Highlighted,
        ControlActivity::Inactive => ControlEdge::from(self.focus == Some(position)),
      };
      let Ok(()) = style.button(shapes, *area, activity, edge);
      let Ok(()) = caption.paint(shapes, *area, style);
    }

    Ok(())
  }

  fn add(
    &mut self,
    control: Control,
    frame: Rectangle<i32>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.controls.push(control);
      self.frames.push(frame);
    };

    Ok(())
  }
}

fn reader_action(mode: Option<Mode>, status: &Status) -> Result<Action, Never> {
  Ok(match ReaderControl::from(status.reader == mode) {
    ReaderControl::Unchanged => Action::Handled,
    ReaderControl::Modified => Action::View(mode.map_or(PageTool::PageView, PageTool::Reader)),
  })
}

pub(crate) fn heading(key: Keysym, mods: u32) -> Result<Option<Heading>, Never> {
  Ok(match (mods, key) {
    (0, Keysym::Tab) => Some(Heading::Next),
    (SHIFT, Keysym::Tab | Keysym::ISO_Left_Tab) => Some(Heading::Previous),
    (0, _) => return arrow(key),
    _ => None,
  })
}

pub(crate) fn arrow(key: Keysym) -> Result<Option<Heading>, Never> {
  Ok(match key {
    Keysym::Up => Some(Heading::Up),
    Keysym::Down => Some(Heading::Down),
    Keysym::Left => Some(Heading::Left),
    Keysym::Right => Some(Heading::Right),
    _ => None,
  })
}

#[derive(Clone, Copy)]
pub(crate) struct Style<'a> {
  pub palette: &'a Wearing,
  pub font: &'a Font,
}

#[derive(Clone, Copy)]
pub(crate) struct MenuState<'a> {
  pub status: &'a Status,
  pub renderers: &'a [Renderer],
  pub pointer: Option<Point<i32>>,
}

struct Caption<'a> {
  text: &'a str,
  shortcut: Option<&'static str>,
  alignment: Alignment,
}

impl Control {
  fn activity(self, status: &Status) -> Result<ControlActivity, Never> {
    Ok(match self {
      Self::Engine(renderer) => ControlActivity::from(renderer == status.renderer),
      Self::Reader(mode) => ControlActivity::from(mode == status.reader),
      Self::Engines | Self::PrivateTab | Self::Text(_) => ControlActivity::Inactive,
    })
  }

  fn caption(self, engine: &str) -> Result<Caption<'_>, Never> {
    let (text, shortcut, alignment) = match self {
      Self::Engines => (engine, None, Alignment::Start),
      Self::PrivateTab => ("New private tab", Some("Ctrl+Shift+P"), Alignment::Start),
      Self::Engine(renderer) => {
        let Ok(name) = renderer.label();
        (name, None, Alignment::Start)
      }
      Self::Reader(mode) => return Caption::reader(mode),
      Self::Text(size) => return Caption::text_size(size),
    };

    Ok(Caption {
      text,
      shortcut,
      alignment,
    })
  }
}

impl Style<'_> {
  fn button(
    self,
    shapes: &mut Vec<Shape>,
    area: Rectangle<i32>,
    activity: ControlActivity,
    highlight: ControlEdge,
  ) -> Result<(), Never> {
    let edge = match highlight {
      ControlEdge::Highlighted => Edge::Of {
        wide: 1,
        color: self.palette.pink,
      },
      ControlEdge::Plain => Edge::None,
    };
    let fill = match activity {
      ControlActivity::Active => self.palette.night,
      ControlActivity::Inactive => self.palette.fill,
    };
    let Ok(button) = panel(area, 6, fill, edge);
    shapes.push(button);
    Ok(())
  }
}

impl Caption<'_> {
  fn reader(mode: Option<Mode>) -> Result<Caption<'static>, Never> {
    let (text, shortcut) = match mode {
      None => ("Page", None),
      Some(Mode::Dark) => ("Dark", Some("F9")),
      Some(Mode::Desktop) => ("Desktop", Some("Shift+F9")),
    };

    Ok(Caption {
      text,
      shortcut,
      alignment: Alignment::Center,
    })
  }

  fn text_size(size: TextSize) -> Result<Caption<'static>, Never> {
    let text = match size {
      TextSize::Smaller => "A−",
      TextSize::Larger => "A+",
    };
    Ok(Caption {
      text,
      shortcut: None,
      alignment: Alignment::Center,
    })
  }

  fn paint(
    self,
    shapes: &mut Vec<Shape>,
    area: Rectangle<i32>,
    Style { palette, font }: Style<'_>,
  ) -> Result<(), Never> {
    let heading = match self.shortcut {
      Some(keys) => {
        let caption = Font {
          height: 11,
          family: font.family.clone(),
        };
        let Ok(hint) = rectangle(
          Point {
            x: area.origin.x,
            y: area.origin.y.within_limits_add(17),
          },
          Size {
            width: area.size.width,
            height: 14,
          },
        );
        let Ok(()) = label_at(shapes, hint, keys, (&caption, palette.soft), self.alignment);
        let Ok(title) = rectangle(
          area.origin,
          Size {
            width: area.size.width,
            height: 19,
          },
        );
        title
      }
      None => area,
    };

    label_at(
      shapes,
      heading,
      self.text,
      (font, palette.text),
      self.alignment,
    )
  }
}

#[derive(Clone, Copy)]
pub(crate) enum Alignment {
  Start,
  Center,
}

pub(crate) fn label_at(
  shapes: &mut Vec<Shape>,
  frame: Rectangle<i32>,
  label: &str,
  (font, color): (&Font, console_core_color::Oklch),
  alignment: Alignment,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let width = frame
      .size
      .width
      .within_limits_subtract(12)
      .max(0)
      .unsigned_abs();

    match width {
      0 => return Ok(()),
      _ => {}
    }

    let Ok(text) = painting::at_most(
      painting::Run {
        said: label,
        weight: console_core_fonts::Weight::Plain,
        width,
      },
      font,
      painting::Lines(1),
    );
    let Ok(size) = measured(&text, font);
    let Ok(tall) = fitted::<_, i32>(size.height);
    let Ok(wide) = fitted::<_, i32>(size.width);
    let offset = match alignment {
      Alignment::Start => 6,
      Alignment::Center => frame
        .size
        .width
        .within_limits_subtract(wide)
        .wrapping_div(2)
        .max(0),
    };
    let at = Point {
      x: frame.origin.x.within_limits_add(offset),
      y: frame.origin.y.within_limits_add(
        frame
          .size
          .height
          .within_limits_subtract(tall)
          .wrapping_div(2),
      ),
    };
    let Ok(shape) = words(&text, font, at, width, color);
    shapes.push(shape);
  };

  Ok(())
}

#[must_use]
fn settings_bounds(
  room: Size<u32>,
  choices: u32,
  reader: Option<Mode>,
) -> Result<Rectangle<i32>, console_core_never::Never> {
  let Ok(width) = fitted::<_, i32>(room.width);
  let Ok(height) = fitted::<_, i32>(room.height);
  let wide = width.within_limits_subtract(16).clamp(1, MAX_WIDTH);
  let Ok(choice_rows) = fitted::<_, i32>(choices);
  let text_rows = match reader {
    Some(Mode::Dark) => 1,
    None | Some(Mode::Desktop) => 0,
  };
  let rows = choice_rows
    .within_limits_add(text_rows)
    .within_limits_add(4);
  let tall = rows
    .within_limits_multiply(ROW.within_limits_add(GAP))
    .within_limits_add(::core::primitive::i32::wrapping_mul(2, INSET));
  let Ok(chrome_height) = fitted::<_, i32>(HEIGHT);
  let top = chrome_height
    .within_limits_add(6)
    .min(height.within_limits_subtract(::core::primitive::i32::wrapping_add(tall, 8)))
    .max(50);
  let left = width
    .within_limits_subtract(wide)
    .within_limits_subtract(8)
    .max(0);
  rectangle(
    Point { x: left, y: top },
    Size {
      width: wide,
      height: tall,
    },
  )
}

fn rectangle(
  origin: Point<i32>,
  size: Size<i32>,
) -> Result<Rectangle<i32>, console_core_never::Never> {
  Ok(Rectangle { origin, size })
}

enum SettingsHit {
  Inside,
  Outside,
}

impl From<bool> for SettingsHit {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

enum ReaderControl {
  Unchanged,
  Modified,
}

impl From<bool> for ReaderControl {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Unchanged,
      false => Self::Modified,
    }
  }
}

enum ControlEdge {
  Highlighted,
  Plain,
}

impl From<bool> for ControlEdge {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Highlighted,
      false => Self::Plain,
    }
  }
}

enum ControlActivity {
  Active,
  Inactive,
}

impl From<bool> for ControlActivity {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Active,
      false => Self::Inactive,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsSubtract;
  use console_core_color::palette;
  use console_core_fonts::TextStyle;
  use std::error::Error;

  #[test]
  fn engine_dropdown_opens_and_selects_an_available_renderer() -> Result<(), Box<dyn Error>> {
    let Ok(colors) = palette::read(include_str!(
      "../../../files/usr/local/lib/console/palette.sh"
    ));
    let palette = Wearing::out_of(&colors)?;
    let Ok(font) = TextStyle::Footnote.font();
    let size = Size {
      width: 640,
      height: 400,
    };
    let frame = Frame {
      points: size,
      device: size,
    };
    let mut pixels = vec![0; 1_024_000];
    let status = Status {
      renderer: Renderer::Servo,
      ..Status::default()
    };
    let available = &[Renderer::Servo, Renderer::Chromium];
    let style = Style {
      palette: &palette,
      font: &font,
    };
    let menu = MenuState {
      status: &status,
      renderers: available,
      pointer: None,
    };
    let mut settings = Settings::default();
    let Ok(()) = settings.open();
    settings.paint(&mut pixels, frame, style, menu)?;
    let Ok(key) = settings.key(Keysym::Return, 0, &status);
    assert_eq!(key, Action::View(PageTool::SettingsChanged),);
    settings.paint(&mut pixels, frame, style, menu)?;
    assert!(
      !settings
        .controls
        .contains(&Control::Engine(Renderer::WebKit))
    );
    let Ok(settings_key) = settings.key(Keysym::Down, 0, &status);
    assert_eq!(settings_key, Action::Handled);
    assert_eq!(
      ({
        let Ok(explicit_value) = settings.key(Keysym::Return, 0, &status);
        explicit_value
      }),
      Action::Page(Navigation::Switch(Renderer::Chromium)),
    );
    settings.paint(&mut pixels, frame, style, menu)?;
    assert!(
      !settings
        .controls
        .contains(&Control::Engine(Renderer::Chromium))
    );
    assert_eq!(settings.visibility(), Ok(Visibility::Visible));
    check_private_tab(&mut settings, &status)
  }

  fn check_private_tab(settings: &mut Settings, status: &Status) -> Result<(), Box<dyn Error>> {
    let button = settings
      .controls
      .iter()
      .zip(&settings.frames)
      .find_map(|(control, area)| (*control == Control::PrivateTab).then_some(area))
      .ok_or("missing private tab command")?;
    let Ok(center) = button.center();
    assert_eq!(
      settings.tap(center, status),
      Ok(Action::Window(WindowCommand::NewTab(NewTab::Private)))
    );
    assert_eq!(settings.visibility(), Ok(Visibility::Hidden));
    Ok(())
  }

  #[test]
  fn tab_glyphs_center_inside_their_buttons() -> Result<(), Box<dyn Error>> {
    let mut shapes = Vec::new();
    let Ok(font) = TextStyle::Footnote.font();
    let Ok(palette) = palette::read(include_str!(
      "../../../files/usr/local/lib/console/palette.sh"
    ));
    let colors = Wearing::out_of(&palette)?;
    let Ok(frame) = rectangle(
      Point { x: 12, y: 50 },
      Size {
        width: 28,
        height: 29,
      },
    );
    let Ok(()) = label_at(
      &mut shapes,
      frame,
      "+",
      (&font, colors.text),
      Alignment::Center,
    );
    let label = match shapes.as_slice() {
      [Shape::Text(label)] => label,
      _ => {
        return Err(Box::<dyn std::error::Error>::from(std::io::Error::other(
          "expected the plus glyph",
        )));
      }
    };
    let Ok(size) = measured("+", &font);
    let Ok(width) = fitted::<_, i32>(size.width);
    assert_eq!(
      label.at.x,
      ::core::primitive::i32::wrapping_add(
        12,
        28i32.within_limits_subtract(width).wrapping_div(2)
      )
    );
    Ok(())
  }
}
