//! Window controls share panel bindings without consuming input meant for page content.

use super::{Chord, Command, Controls, Focus, Job, Keyboard, Zoom, panel};
use crate::ui::focus::{self, FocusDirection};
use console_core_highlight::Heading;
use console_core_never::Never;
use console_draw_surface::{KeyPress, KeyPressKind, Keysym, PhysicalKeyPress};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
  Page,
  Toolbar,
  Address,
  Settings,
  Downloads,
  Search,
  Menu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowInput {
  Control(Control),
  Tool(Tool),
  Edit(KeyPress),
  Pass,
  Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagePress {
  Copy,
  Paste,
  Text(char),
  Key(Keysym),
  Ignore,
}

fn printable(key: Keysym) -> Result<Option<char>, Never> {
  let Ok(character) = key.char();
  Ok(match character {
    None | Some('\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}') => None,
    Some(text) => Some(text),
  })
}

impl PagePress {
  pub fn from_key(press: KeyPress) -> Result<Self, Never> {
    use panel::Edit;
    const ALT: u32 = 0x08;
    const SUPER: u32 = 0x40;

    let Ok(edit) = panel::edit(press);

    match edit {
      Edit::Copy => return Ok(Self::Copy),
      Edit::Paste => return Ok(Self::Paste),
      Edit::Cut | Edit::Undo | Edit::Redo | Edit::SelectAll | Edit::Menu | Edit::Other => {}
    }

    match press.modifiers & (KeyPress::CONTROL | ALT | SUPER) {
      0 => {
        let Ok(character) = printable(press.key);
        Ok(character.map_or(Self::Key(press.key), Self::Text))
      }
      _ => Ok(Self::Ignore),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
  Toggle,
  Cancel,
  Activate,
  Toward(Heading),
  PageUp,
  PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
  DarkReader,
  DesktopReader,
  Scale(Zoom),
  Refresh,
  Menu,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shortcut {
  Toolbar,
  DarkReader,
  DesktopReader,
  Refresh,
}

pub(super) const JOBS: [(Job, &str, Shortcut); 4] = [
  (
    Job {
      slug: "focus-toolbar",
      defaults: &[(Keyboard, &[], "f6")],
    },
    "Toggle toolbar focus",
    Shortcut::Toolbar,
  ),
  (
    Job {
      slug: "reader-dark",
      defaults: &[(Keyboard, &[], "f9")],
    },
    "Dark reader",
    Shortcut::DarkReader,
  ),
  (
    Job {
      slug: "reader-desktop",
      defaults: &[(Keyboard, &["shift"], "f9")],
    },
    "Desktop reader",
    Shortcut::DesktopReader,
  ),
  (
    Job {
      slug: "refresh-downloads",
      defaults: &[(Keyboard, &[], "f5")],
    },
    "Refresh downloads",
    Shortcut::Refresh,
  ),
];

impl Controls {
  pub fn window_input(
    &self,
    press: PhysicalKeyPress,
    target: Target,
  ) -> Result<WindowInput, Never> {
    let chord = Chord {
      code: press.code,
      depressed: press.depressed_modifiers,
    };
    let Ok(focus) = target.focus(press.translated);
    let Ok(shortcut) = self.window.action(chord, focus);
    let Ok(mapped) = target.shortcut(shortcut, press.translated.kind);

    match mapped {
      Some(input) => Ok(input),
      None => self.window_panel(press, target, focus, chord),
    }
  }

  fn window_panel(
    &self,
    press: PhysicalKeyPress,
    target: Target,
    focus: Focus,
    chord: Chord,
  ) -> Result<WindowInput, Never> {
    let Ok(panel) = self.tabs.panel_command(press, focus);
    let key = press.translated;

    match (target, panel) {
      (_, panel::Command::More) => initial(key.kind, WindowInput::Control(Control::Toggle)),
      (Target::Page, _) => Ok(WindowInput::Pass),
      (Target::Settings, _) => self.settings_input(chord, focus, key, panel),
      _ => target.panel(key, panel),
    }
  }

  fn settings_input(
    &self,
    chord: Chord,
    focus: Focus,
    key: KeyPress,
    input: panel::Command,
  ) -> Result<WindowInput, Never> {
    let Ok(command) = self.page.action(chord, focus);

    match command {
      Some(Command::Scale(zoom)) => Ok(WindowInput::Tool(Tool::Scale(zoom))),
      Some(Command::Find(_) | Command::Navigate(_)) | None => Target::Settings.panel(key, input),
    }
  }
}

fn initial(kind: KeyPressKind, input: WindowInput) -> Result<WindowInput, Never> {
  Ok(match kind {
    KeyPressKind::Initial => input,
    KeyPressKind::Repeated => WindowInput::Ignore,
  })
}

impl Target {
  fn focus(self, press: KeyPress) -> Result<Focus, Never> {
    let Ok(character) = printable(press.key);
    Ok(match (self, character) {
      (Self::Page | Self::Address | Self::Search, Some(_)) => Focus::Text,
      _ => Focus::Navigation,
    })
  }

  fn shortcut(
    self,
    shortcut: Option<Shortcut>,
    kind: KeyPressKind,
  ) -> Result<Option<WindowInput>, Never> {
    let input = match (self, shortcut) {
      (_, Some(Shortcut::Toolbar)) => WindowInput::Control(Control::Toggle),
      (Self::Settings, Some(Shortcut::DarkReader)) => WindowInput::Tool(Tool::DarkReader),
      (Self::Settings, Some(Shortcut::DesktopReader)) => WindowInput::Tool(Tool::DesktopReader),
      (Self::Downloads | Self::Search | Self::Menu, Some(Shortcut::Refresh)) => {
        WindowInput::Tool(Tool::Refresh)
      }
      _ => return Ok(None),
    };
    initial(kind, input).map(Some)
  }

  fn panel(self, press: KeyPress, input: panel::Command) -> Result<WindowInput, Never> {
    use panel::Command::*;

    match (input, self, press.key) {
      (Cancel, _, _) => initial(press.kind, WindowInput::Control(Control::Cancel)),
      (Activate, Self::Address | Self::Search | Self::Downloads, Keysym::space) => {
        self.unbound(press)
      }
      (Activate, _, _) => initial(press.kind, WindowInput::Control(Control::Activate)),
      _ => self.movement(press, input),
    }
  }

  fn movement(self, press: KeyPress, input: panel::Command) -> Result<WindowInput, Never> {
    use panel::Command::*;
    let Ok(tab) = focus::tab(press);

    match (tab, input) {
      (Some(FocusDirection::Next), _) => Ok(WindowInput::Control(Control::Toward(Heading::Next))),
      (Some(FocusDirection::Previous), _) => {
        Ok(WindowInput::Control(Control::Toward(Heading::Previous)))
      }
      (_, PageUp) => Ok(WindowInput::Control(Control::PageUp)),
      (_, PageDown) => Ok(WindowInput::Control(Control::PageDown)),
      _ => self.direction(press, input),
    }
  }

  fn direction(self, press: KeyPress, input: panel::Command) -> Result<WindowInput, Never> {
    use panel::Command::*;
    let heading = match (self, input) {
      (Self::Toolbar | Self::Settings | Self::Downloads | Self::Menu, Left) => Heading::Left,
      (Self::Toolbar | Self::Settings | Self::Downloads | Self::Menu, Right) => Heading::Right,
      (Self::Toolbar | Self::Settings | Self::Downloads | Self::Menu | Self::Search, Up) => {
        Heading::Up
      }
      (Self::Toolbar | Self::Settings | Self::Downloads | Self::Menu | Self::Search, Down) => {
        Heading::Down
      }
      _ => return self.unbound(press),
    };
    Ok(WindowInput::Control(Control::Toward(heading)))
  }

  fn unbound(self, press: KeyPress) -> Result<WindowInput, Never> {
    let Ok(edit) = panel::edit(press);
    Ok(match (self, edit) {
      (Self::Address | Self::Search, _) => WindowInput::Edit(press),
      (Self::Downloads, panel::Edit::Menu) => WindowInput::Tool(Tool::Menu),
      _ => WindowInput::Ignore,
    })
  }
}
