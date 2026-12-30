//! Shared shortcuts for a tabbed view with a location field, history and page search.

use crate::keys::{
  self,
  application::{Registry, register},
  bindings::{Chord, Focus, Input::Keyboard, Job, Shortcuts},
  panel,
};
use crate::ui::tabs;

mod window;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_draw_surface::{KeyPressKind, Keysym, PhysicalKeyPress};
pub use window::{Control, PagePress, Target, Tool, WindowInput};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Movement {
  Up,
  Down,
  PageUp,
  PageDown,
}

impl Movement {
  fn from_panel(input: panel::Command) -> Result<Option<Self>, Never> {
    use panel::Command::*;
    Ok(match input {
      Up => Some(Self::Up),
      Down => Some(Self::Down),
      PageUp => Some(Self::PageUp),
      PageDown => Some(Self::PageDown),
      Cancel | Back | Activate | More | Left | Right | PreviousTab | NextTab | Prefix
      | Forward | Backward | Shift | Count(_) | Other => None,
    })
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickerAction {
  Location,
  Cancel,
  Open,
  Move(Movement),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReaderAction {
  Start,
  End,
  Move(Movement),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
  Navigate(Navigation),
  Find(Search),
  Scale(Zoom),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Navigation {
  Location,
  Downloads,
  Reload,
  Back,
  Forward,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Search {
  Open,
  Next,
  Previous,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zoom {
  In,
  Out,
  Reset,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Context {
  Page,
  Prompt,
  Picker,
  Downloads,
  Settings,
}

use Command::{Find, Navigate, Scale};
use Navigation::{Back, Downloads, Forward, Location, Reload};

const CTRL: &[&str] = &["ctrl"];
const ALT: &[&str] = &["alt"];
const JOBS: [(Job, &str, Command); 11] = [
  (
    Job {
      slug: "open-location",
      defaults: &[(Keyboard, CTRL, "l")],
    },
    "Edit location",
    Navigate(Location),
  ),
  (
    Job {
      slug: "downloads",
      defaults: &[(Keyboard, CTRL, "j")],
    },
    "Show downloads",
    Navigate(Downloads),
  ),
  (
    Job {
      slug: "reload",
      defaults: &[(Keyboard, CTRL, "r")],
    },
    "Reload",
    Navigate(Reload),
  ),
  (
    Job {
      slug: "history-back",
      defaults: &[(Keyboard, ALT, "left")],
    },
    "Go back",
    Navigate(Back),
  ),
  (
    Job {
      slug: "history-forward",
      defaults: &[(Keyboard, ALT, "right")],
    },
    "Go forward",
    Navigate(Forward),
  ),
  (
    Job {
      slug: "find",
      defaults: &[(Keyboard, CTRL, "f")],
    },
    "Find in page",
    Find(Search::Open),
  ),
  (
    Job {
      slug: "find-next",
      defaults: &[(Keyboard, &[], "f3")],
    },
    "Next match",
    Find(Search::Next),
  ),
  (
    Job {
      slug: "find-previous",
      defaults: &[(Keyboard, &["shift"], "f3")],
    },
    "Previous match",
    Find(Search::Previous),
  ),
  (
    Job {
      slug: "zoom-in",
      defaults: &[(Keyboard, CTRL, "equal")],
    },
    "Zoom in",
    Scale(Zoom::In),
  ),
  (
    Job {
      slug: "zoom-out",
      defaults: &[(Keyboard, CTRL, "minus")],
    },
    "Zoom out",
    Scale(Zoom::Out),
  ),
  (
    Job {
      slug: "zoom-reset",
      defaults: &[(Keyboard, CTRL, "0")],
    },
    "Reset zoom",
    Scale(Zoom::Reset),
  ),
];

pub struct Controls {
  pub tabs: tabs::Controls,
  page: Shortcuts<Command>,
  window: Shortcuts<window::Shortcut>,
}

impl Controls {
  pub fn for_application(name: &str) -> Result<Self, Never> {
    keys::with_registry(name, Self::configured())
  }

  #[must_use]
  fn configured() -> impl Effect<Self, Never, Registry> {
    |registry: &mut Registry| {
      let Ok(tabs) = tabs::Controls::configured().run(registry);
      let Ok(page) = register(JOBS).run(registry);
      let Ok(window) = register(window::JOBS).run(registry);
      Ok(Self { tabs, page, window })
    }
  }

  pub fn picker(&self, press: PhysicalKeyPress) -> Result<Option<PickerAction>, Never> {
    let Ok(command) = self.command(press, Context::Picker);

    match command {
      Some(Navigate(Location)) => Ok(Some(PickerAction::Location)),
      Some(Navigate(_) | Find(_) | Scale(_)) | None => self.picker_navigation(press),
    }
  }

  fn picker_navigation(&self, press: PhysicalKeyPress) -> Result<Option<PickerAction>, Never> {
    let Ok(input) = self.tabs.panel_command(press, Focus::Navigation);
    let translated = press.translated;
    let Ok(movement) = Movement::from_panel(input);
    Ok(match (input, translated.kind, translated.key) {
      (panel::Command::Cancel, KeyPressKind::Initial, _) => Some(PickerAction::Cancel),
      (panel::Command::Activate, _, Keysym::space) => None,
      (panel::Command::Activate, KeyPressKind::Initial, _) => Some(PickerAction::Open),
      _ => movement.map(PickerAction::Move),
    })
  }

  pub fn reader(&self, press: PhysicalKeyPress) -> Result<Option<ReaderAction>, Never> {
    let Ok(input) = self.tabs.panel_command(press, Focus::Navigation);
    let Ok(movement) = Movement::from_panel(input);
    Ok(match (movement, input, press.translated.key) {
      (Some(step), _, _) => Some(ReaderAction::Move(step)),
      (None, panel::Command::Activate, Keysym::space) => {
        Some(ReaderAction::Move(Movement::PageDown))
      }
      (None, panel::Command::Other, Keysym::Home) => Some(ReaderAction::Start),
      (None, panel::Command::Other, Keysym::End) => Some(ReaderAction::End),
      _ => None,
    })
  }

  pub fn command(
    &self,
    press: PhysicalKeyPress,
    context: Context,
  ) -> Result<Option<Command>, Never> {
    let Ok(character) = press.translated.key.char();
    let focus = match character {
      Some(_text) => Focus::Text,
      None => Focus::Navigation,
    };
    let Ok(command) = self.page.action(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      focus,
    );

    Self::allowed(context, command)
  }

  fn allowed(context: Context, command: Option<Command>) -> Result<Option<Command>, Never> {
    Ok(match (context, command) {
      (Context::Page, _) | (Context::Prompt, Some(Navigate(_))) => command,
      (Context::Picker, Some(Navigate(Location))) => command,
      (Context::Settings | Context::Downloads, Some(Navigate(Downloads)))
      | (Context::Downloads, Some(Navigate(Location | Reload))) => command,
      _ => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keys::bindings::Tasks;
  use console_draw_surface::KeyPress;
  use console_input_event_devices::KeyCode;

  fn press(code: KeyCode, key: Keysym, mods: u32) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) = KeyPress::with_modifiers(key, mods);
    Ok(PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: mods,
      translated,
    })
  }

  #[test]
  fn picker_and_reader_share_overrides_without_changing_page_text()
  -> Result<(), Box<dyn std::error::Error>> {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.reader.panel-down" = "keyboard: x"
      "app.reader.panel-cancel" = ""
      "app.reader.panel-activate" = "keyboard: o"
    "#,
    )?;
    let Ok(mut registry) = Registry::new("reader", tasks);
    let Ok(controls) = Controls::configured().run(&mut registry);
    let Ok(step) = press(KeyCode::KEY_X, Keysym::b, 0);
    let Ok(old) = press(KeyCode::KEY_DOWN, Keysym::Down, 0);
    let Ok(cancel) = press(KeyCode::KEY_ESC, Keysym::Escape, 0);
    let Ok(mut open) = press(KeyCode::KEY_O, Keysym::u, 0);
    assert_eq!(
      controls.picker(step),
      Ok(Some(PickerAction::Move(Movement::Down)))
    );
    assert_eq!(
      controls.reader(step),
      Ok(Some(ReaderAction::Move(Movement::Down)))
    );
    assert_eq!(controls.command(step, Context::Page), Ok(None));
    assert_eq!(controls.picker(old), Ok(None));
    assert_eq!(controls.reader(old), Ok(None));
    assert_eq!(controls.picker(cancel), Ok(None));
    assert_eq!(controls.picker(open), Ok(Some(PickerAction::Open)));
    open.translated.kind = KeyPressKind::Repeated;
    assert_eq!(controls.picker(open), Ok(None));
    Ok(())
  }

  #[test]
  fn toolbar_focus_and_reader_tools_use_the_registered_physical_chords()
  -> Result<(), Box<dyn std::error::Error>> {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.reader.focus-toolbar" = "keyboard: f7"
      "app.reader.panel-more" = ""
      "app.reader.panel-activate" = ""
      "app.reader.panel-right" = "keyboard: x"
      "app.reader.reader-dark" = "keyboard: f8"
    "#,
    )?;
    let Ok(mut registry) = Registry::new("reader", tasks);
    let Ok(keys) = Controls::configured().run(&mut registry);
    let Ok(old) = press(KeyCode::KEY_F6, Keysym::F6, 0);
    let Ok(more) = press(KeyCode::KEY_F18, Keysym::XF86Launch9, 0);
    let Ok(mut toggle) = press(KeyCode::KEY_F7, Keysym::a, 0);
    let Ok(dark) = press(KeyCode::KEY_F8, Keysym::F8, 0);
    let Ok(enter) = press(KeyCode::KEY_ENTER, Keysym::Return, 0);
    let Ok(right) = press(KeyCode::KEY_X, Keysym::b, 0);
    assert_eq!(keys.window_input(old, Target::Page), Ok(WindowInput::Pass));
    assert_eq!(keys.window_input(more, Target::Page), Ok(WindowInput::Pass));
    assert_eq!(
      keys.window_input(enter, Target::Toolbar),
      Ok(WindowInput::Ignore)
    );
    assert_eq!(
      keys.window_input(toggle, Target::Toolbar),
      Ok(WindowInput::Control(Control::Toggle))
    );
    toggle.translated.kind = KeyPressKind::Repeated;
    assert_eq!(
      keys.window_input(toggle, Target::Toolbar),
      Ok(WindowInput::Ignore)
    );
    assert_eq!(
      keys.window_input(dark, Target::Settings),
      Ok(WindowInput::Tool(Tool::DarkReader))
    );
    assert_eq!(keys.window_input(dark, Target::Page), Ok(WindowInput::Pass));
    assert_eq!(
      keys.window_input(right, Target::Toolbar),
      Ok(WindowInput::Control(Control::Toward(
        console_core_highlight::Heading::Right
      )))
    );
    assert_eq!(
      keys.window_input(right, Target::Search),
      Ok(WindowInput::Edit(right.translated))
    );
    Ok(())
  }

  #[test]
  fn page_typing_preserves_text_and_named_keys_and_intercepts_shortcuts() {
    for (key, modifiers, expected) in [
      (Keysym::a, 0, PagePress::Text('a')),
      (Keysym::A, 1, PagePress::Text('A')),
      (Keysym::Return, 0, PagePress::Key(Keysym::Return)),
      (Keysym::Left, 1, PagePress::Key(Keysym::Left)),
      (Keysym::c, KeyPress::CONTROL, PagePress::Copy),
      (Keysym::v, KeyPress::CONTROL, PagePress::Paste),
      (Keysym::x, KeyPress::CONTROL, PagePress::Ignore),
      (Keysym::a, 0x08, PagePress::Ignore),
      (Keysym::a, 0x40, PagePress::Ignore),
    ] {
      let Ok(input) = KeyPress::with_modifiers(key, modifiers);
      assert_eq!(PagePress::from_key(input), Ok(expected));
    }
  }

  #[test]
  fn window_shortcuts_keep_typing_and_selection_in_the_editor() {
    let Ok(keys) = Controls::configured().run(&mut Registry::default());
    let Ok(toggle) = press(KeyCode::KEY_F6, Keysym::F6, 0);
    let Ok(more) = press(KeyCode::KEY_F18, Keysym::XF86Launch9, 0);
    let Ok(dark) = press(KeyCode::KEY_F9, Keysym::F9, 0);
    let Ok(desktop) = press(KeyCode::KEY_F9, Keysym::F9, 1);
    let Ok(left) = press(KeyCode::KEY_LEFT, Keysym::Left, 1);
    let Ok(space) = press(KeyCode::KEY_SPACE, Keysym::space, 0);
    let Ok(down) = press(KeyCode::KEY_J, Keysym::j, 0);
    let Ok(refresh) = press(KeyCode::KEY_F5, Keysym::F5, 0);
    assert_eq!(
      keys.window_input(toggle, Target::Page),
      Ok(WindowInput::Control(Control::Toggle))
    );
    assert_eq!(
      keys.window_input(more, Target::Settings),
      Ok(WindowInput::Control(Control::Toggle))
    );
    assert_eq!(
      keys.window_input(dark, Target::Settings),
      Ok(WindowInput::Tool(Tool::DarkReader))
    );
    assert_eq!(
      keys.window_input(desktop, Target::Settings),
      Ok(WindowInput::Tool(Tool::DesktopReader))
    );
    assert_eq!(
      keys.window_input(refresh, Target::Search),
      Ok(WindowInput::Tool(Tool::Refresh))
    );

    for press in [left, space, down] {
      assert_eq!(
        keys.window_input(press, Target::Address),
        Ok(WindowInput::Edit(press.translated))
      );
      assert_eq!(
        keys.window_input(press, Target::Search),
        Ok(WindowInput::Edit(press.translated))
      );
    }
  }

  #[test]
  fn space_advances_an_article_without_choosing_a_file() {
    let Ok(controls) = Controls::configured().run(&mut Registry::default());
    let Ok(space) = press(KeyCode::KEY_SPACE, Keysym::space, 0);
    let Ok(enter) = press(KeyCode::KEY_ENTER, Keysym::Return, 0);
    let Ok(location) = press(KeyCode::KEY_L, Keysym::l, KeyPress::CONTROL);
    assert_eq!(controls.picker(space), Ok(None));
    assert_eq!(
      controls.reader(space),
      Ok(Some(ReaderAction::Move(Movement::PageDown)))
    );
    assert_eq!(controls.picker(enter), Ok(Some(PickerAction::Open)));
    assert_eq!(controls.picker(location), Ok(Some(PickerAction::Location)));
    assert_eq!(controls.reader(enter), Ok(None));
  }

  #[test]
  fn page_shortcuts_follow_physical_keys_and_respect_the_active_view() {
    let Ok(controls) = Controls::configured().run(&mut Registry::default());
    let Ok(open) = press(KeyCode::KEY_L, Keysym::i, KeyPress::CONTROL);
    let Ok(next) = press(KeyCode::KEY_F3, Keysym::F3, 0);
    let Ok(previous) = press(KeyCode::KEY_F3, Keysym::F3, 1);
    let Ok(zoom) = press(KeyCode::KEY_EQUAL, Keysym::plus, KeyPress::CONTROL);
    let Ok(downloads) = press(KeyCode::KEY_J, Keysym::n, KeyPress::CONTROL);

    assert_eq!(
      controls.command(open, Context::Picker),
      Ok(Some(Navigate(Location)))
    );
    assert_eq!(controls.command(open, Context::Settings), Ok(None));
    assert_eq!(
      controls.command(downloads, Context::Page),
      Ok(Some(Navigate(Downloads)))
    );
    assert_eq!(
      controls.command(next, Context::Page),
      Ok(Some(Find(Search::Next)))
    );
    assert_eq!(
      controls.command(previous, Context::Page),
      Ok(Some(Find(Search::Previous)))
    );
    assert_eq!(controls.command(next, Context::Downloads), Ok(None));
    assert_eq!(
      controls.command(zoom, Context::Page),
      Ok(Some(Scale(Zoom::In)))
    );
    assert_eq!(controls.command(zoom, Context::Prompt), Ok(None));
  }

  #[test]
  fn overrides_disable_original_chords_and_leave_text_alone()
  -> Result<(), Box<dyn std::error::Error>> {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.reader.find" = "keyboard: ctrl + k"
      "app.reader.reload" = ""
      "app.reader.open-location" = "keyboard: l"
    "#,
    )?;
    let Ok(mut registry) = Registry::new("reader", tasks);
    let Ok(controls) = Controls::configured().run(&mut registry);
    let Ok(find) = press(KeyCode::KEY_K, Keysym::e, KeyPress::CONTROL);
    let Ok(old) = press(KeyCode::KEY_F, Keysym::f, KeyPress::CONTROL);
    let Ok(reload) = press(KeyCode::KEY_R, Keysym::r, KeyPress::CONTROL);
    let Ok(text) = press(KeyCode::KEY_L, Keysym::l, 0);

    assert_eq!(
      controls.command(find, Context::Page),
      Ok(Some(Find(Search::Open)))
    );
    assert_eq!(controls.command(old, Context::Page), Ok(None));
    assert_eq!(controls.command(reload, Context::Page), Ok(None));
    assert_eq!(controls.command(text, Context::Page), Ok(None));
    Ok(())
  }
}
