//! Shared shortcuts for a document with a drawing canvas and text labels.

use crate::keys::{
  self,
  application::{Registry, register},
  bindings::{Chord, Focus, Input::Keyboard, Job, Shortcuts},
  panel,
};
use console_core_excalidraw::{Request, Selection, Tool};
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_draw_surface::{KeyPress, KeyPressKind, Keysym, PhysicalKeyPress};
use console_input_event_devices::KeyCode;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
  Edit(Request),
  Zoom(i32),
  Pan(Point<i32>),
  Leave,
}

#[derive(Clone, Copy)]
pub enum Canvas {
  Label,
  Selected,
  Ready,
}

impl Canvas {
  fn focus(self) -> Result<Focus, Never> {
    Ok(match self {
      Self::Label => Focus::Text,
      Self::Ready | Self::Selected => Focus::Navigation,
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
  Drawing,
  Diagrams,
}

#[derive(Clone, Copy)]
pub enum Document {
  Reading,
  Editing,
  Preview,
  Canvas(Canvas),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DocumentKey {
  ToggleDrawing,
  Draw(Action),
  Note(NoteKey),
  Ignore,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoteKey {
  Diagrams,
  Cancel,
  Step(i32),
  Edit,
  Type(Option<crate::ui::field::Way>),
}

pub struct Controls {
  pub navigation: panel::Keys,
  modes: Shortcuts<Mode>,
  tools: Shortcuts<Request>,
  selection: Shortcuts<Selection>,
}

const PLAIN: &[&str] = &[];
const CTRL: &[&str] = &["ctrl"];
const CTRL_SHIFT: &[&str] = &["ctrl", "shift"];

const MODES: [(Job, &str, Mode); 2] = [
  (
    Job {
      slug: "toggle-drawing",
      defaults: &[(Keyboard, PLAIN, "f6")],
    },
    "Toggle drawing",
    Mode::Drawing,
  ),
  (
    Job {
      slug: "toggle-diagrams",
      defaults: &[(Keyboard, PLAIN, "f5")],
    },
    "Toggle diagrams",
    Mode::Diagrams,
  ),
];

const TOOLS: [(Job, &str, Request); 14] = [
  (
    Job {
      slug: "draw-diamond",
      defaults: &[(Keyboard, PLAIN, "d")],
    },
    "Diamond",
    Request::Choose(Tool::Diamond),
  ),
  (
    Job {
      slug: "draw-frame",
      defaults: &[(Keyboard, PLAIN, "f")],
    },
    "Frame",
    Request::Choose(Tool::Frame),
  ),
  (
    Job {
      slug: "draw-text",
      defaults: &[(Keyboard, PLAIN, "t")],
    },
    "Text",
    Request::Choose(Tool::Text),
  ),
  (
    Job {
      slug: "draw-pen",
      defaults: &[(Keyboard, PLAIN, "p")],
    },
    "Pen",
    Request::Choose(Tool::Pen),
  ),
  (
    Job {
      slug: "draw-rectangle",
      defaults: &[(Keyboard, PLAIN, "r")],
    },
    "Rectangle",
    Request::Choose(Tool::Rectangle),
  ),
  (
    Job {
      slug: "draw-ellipse",
      defaults: &[(Keyboard, PLAIN, "o")],
    },
    "Ellipse",
    Request::Choose(Tool::Ellipse),
  ),
  (
    Job {
      slug: "draw-line",
      defaults: &[(Keyboard, PLAIN, "l")],
    },
    "Line",
    Request::Choose(Tool::Line),
  ),
  (
    Job {
      slug: "draw-arrow",
      defaults: &[(Keyboard, PLAIN, "a")],
    },
    "Arrow",
    Request::Choose(Tool::Arrow),
  ),
  (
    Job {
      slug: "draw-move",
      defaults: &[(Keyboard, PLAIN, "m"), (Keyboard, PLAIN, "v")],
    },
    "Move",
    Request::Choose(Tool::Move),
  ),
  (
    Job {
      slug: "draw-resize",
      defaults: &[(Keyboard, PLAIN, "s")],
    },
    "Resize",
    Request::Choose(Tool::Resize),
  ),
  (
    Job {
      slug: "draw-erase",
      defaults: &[(Keyboard, PLAIN, "delete"), (Keyboard, PLAIN, "e")],
    },
    "Erase",
    Request::Choose(Tool::Erase),
  ),
  (
    Job {
      slug: "draw-undo",
      defaults: &[(Keyboard, PLAIN, "z"), (Keyboard, CTRL, "z")],
    },
    "Undo",
    Request::Undo,
  ),
  (
    Job {
      slug: "draw-redo",
      defaults: &[
        (Keyboard, PLAIN, "y"),
        (Keyboard, CTRL_SHIFT, "z"),
        (Keyboard, CTRL, "y"),
      ],
    },
    "Redo",
    Request::Redo,
  ),
  (
    Job {
      slug: "draw-select-all",
      defaults: &[(Keyboard, CTRL, "a")],
    },
    "Select all",
    Request::Selection(Selection::All),
  ),
];

const SELECTED: [(Job, &str, Selection); 3] = [
  (
    Job {
      slug: "draw-duplicate",
      defaults: &[(Keyboard, CTRL, "d")],
    },
    "Duplicate selection",
    Selection::Duplicate,
  ),
  (
    Job {
      slug: "draw-group",
      defaults: &[(Keyboard, CTRL, "g")],
    },
    "Group selection",
    Selection::Group,
  ),
  (
    Job {
      slug: "draw-ungroup",
      defaults: &[(Keyboard, CTRL_SHIFT, "g")],
    },
    "Ungroup selection",
    Selection::Ungroup,
  ),
];

impl Controls {
  pub fn for_application(name: &str) -> Result<Self, Never> {
    keys::with_registry(name, Self::configured())
  }

  #[must_use]
  pub fn configured() -> impl Effect<Self, Never, Registry> {
    |registry: &mut Registry| {
      let Ok(navigation) = panel::configured().run(registry);
      let Ok(modes) = register(MODES).run(registry);
      let Ok(tools) = register(TOOLS).run(registry);
      let Ok(selection) = register(SELECTED).run(registry);
      Ok(Self {
        navigation,
        modes,
        tools,
        selection,
      })
    }
  }

  pub fn document(
    &self,
    press: PhysicalKeyPress,
    document: Document,
  ) -> Result<DocumentKey, Never> {
    let focus = match document {
      Document::Editing => Focus::Text,
      Document::Reading | Document::Preview => Focus::Navigation,
      Document::Canvas(canvas) => {
        let Ok(context) = canvas.focus();
        context
      }
    };
    let Ok(mode) = self.mode(press, focus);

    self.dispatch(press, document, mode, focus)
  }

  fn dispatch(
    &self,
    press: PhysicalKeyPress,
    document: Document,
    mode: Option<Mode>,
    focus: Focus,
  ) -> Result<DocumentKey, Never> {
    match (mode, document) {
      (Some(Mode::Drawing), _) => Ok(DocumentKey::ToggleDrawing),
      (_, Document::Canvas(Canvas::Label)) => self.draw(press, Canvas::Label),
      (Some(Mode::Diagrams), Document::Canvas(_)) => Ok(DocumentKey::ToggleDrawing),
      (None, Document::Canvas(canvas)) => self.draw(press, canvas),
      _ => self.page(press, document, mode, focus),
    }
  }

  fn draw(&self, press: PhysicalKeyPress, canvas: Canvas) -> Result<DocumentKey, Never> {
    let Ok(action) = self.action(press, canvas);
    Ok(action.map_or(DocumentKey::Ignore, DocumentKey::Draw))
  }

  fn page(
    &self,
    press: PhysicalKeyPress,
    document: Document,
    mode: Option<Mode>,
    focus: Focus,
  ) -> Result<DocumentKey, Never> {
    let key = press.translated.key;
    let Ok(command) = self.navigation.command(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      key,
      focus,
    );

    match (mode, command, press.translated.kind) {
      (Some(Mode::Diagrams), _, _) | (_, panel::Command::More, _) => {
        Ok(DocumentKey::Note(NoteKey::Diagrams))
      }
      (_, panel::Command::Cancel, KeyPressKind::Initial) => {
        Ok(DocumentKey::Note(NoteKey::Cancel))
      }
      (_, panel::Command::Cancel, KeyPressKind::Repeated) => Ok(DocumentKey::Ignore),
      _ => document_key(document, command, key),
    }
  }

  fn mode(&self, press: PhysicalKeyPress, focus: Focus) -> Result<Option<Mode>, Never> {
    let Ok(code) = code(press);
    let context = match (focus, press.translated.key) {
      (_, Keysym::F5 | Keysym::F6) => Focus::Navigation,
      _ => focus,
    };
    self.modes.action(
      Chord {
        code,
        depressed: press.depressed_modifiers,
      },
      context,
    )
  }

  fn action(&self, press: PhysicalKeyPress, canvas: Canvas) -> Result<Option<Action>, Never> {
    let Ok(focus) = canvas.focus();
    let Ok(command) = self.navigation.command(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      press.translated.key,
      focus,
    );

    match (command, press.translated.kind, canvas) {
      (panel::Command::Cancel, KeyPressKind::Repeated, _) => Ok(None),
      (_, _, Canvas::Label) => label(press.translated, command),
      (panel::Command::More, _, _) => Ok(Some(Action::Leave)),
      _ => self.canvas(press, canvas, command),
    }
  }

  fn canvas(
    &self,
    press: PhysicalKeyPress,
    canvas: Canvas,
    command: panel::Command,
  ) -> Result<Option<Action>, Never> {
    let Ok(code) = code(press);

    match canvas {
      Canvas::Selected => {
        let Ok(edit) = self.selected(code, press, command);

        match edit {
          Some(selection) => return Ok(Some(Action::Edit(Request::Selection(selection)))),
          None => {}
        }
      }
      Canvas::Ready | Canvas::Label => {}
    }

    self.tool(code, press, command, canvas)
  }

  fn tool(
    &self,
    code: u32,
    press: PhysicalKeyPress,
    navigation: panel::Command,
    canvas: Canvas,
  ) -> Result<Option<Action>, Never> {
    let Ok(command) = self.tools.action(
      Chord {
        code,
        depressed: press.depressed_modifiers,
      },
      Focus::Navigation,
    );

    match (command, canvas) {
      (Some(request), _) => Ok(Some(Action::Edit(request))),
      (None, Canvas::Selected) => {
        let Ok(step) = nudge(press.translated, navigation);

        match step {
          Some(motion) => Ok(Some(Action::Edit(Request::Selection(motion)))),
          None => canvas_motion(press.translated, navigation),
        }
      }
      (None, Canvas::Label | Canvas::Ready) => canvas_motion(press.translated, navigation),
    }
  }

  fn selected(
    &self,
    code: u32,
    press: PhysicalKeyPress,
    command: panel::Command,
  ) -> Result<Option<Selection>, Never> {
    let Ok(shortcut) = self.selection.action(
      Chord {
        code,
        depressed: press.depressed_modifiers,
      },
      Focus::Navigation,
    );

    match (shortcut, command, press.translated.key) {
      (Some(action), _, _) => Ok(Some(action)),
      (None, panel::Command::Cancel, _) => Ok(Some(Selection::Clear)),
      (None, panel::Command::Back, _) | (None, _, Keysym::Delete) => Ok(Some(Selection::Delete)),
      _ => Ok(None),
    }
  }
}

fn document_key(
  document: Document,
  command: panel::Command,
  key: Keysym,
) -> Result<DocumentKey, Never> {
  use panel::Command::*;

  match (document, command, key) {
    (Document::Editing, PageUp, _) => Ok(DocumentKey::Note(NoteKey::Type(Some(
      crate::ui::field::Way::Up,
    )))),
    (Document::Editing, PageDown, _) => Ok(DocumentKey::Note(NoteKey::Type(Some(
      crate::ui::field::Way::Down,
    )))),
    (Document::Editing, _, _) => Ok(DocumentKey::Note(NoteKey::Type(None))),
    (Document::Preview, _, _) => preview(command, key),
    _ => reading(command, key),
  }
}

fn reading(command: panel::Command, key: Keysym) -> Result<DocumentKey, Never> {
  Ok(match (command, key) {
    (panel::Command::Activate, Keysym::space) => DocumentKey::Ignore,
    (panel::Command::Activate, _) | (panel::Command::Other, Keysym::Tab) => {
      DocumentKey::Note(NoteKey::Edit)
    }
    _ => DocumentKey::Ignore,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keys::bindings::Tasks;

  fn press(code: KeyCode, key: Keysym, modifiers: u32) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) = KeyPress::with_modifiers(key, modifiers);
    Ok(PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: modifiers,
      translated,
    })
  }

  #[test]
  fn redo_uses_control_and_shift_while_plain_z_undoes() {
    let Ok(keys) = Controls::configured().run(&mut Registry::default());
    let Ok(plain) = press(KeyCode::KEY_Z, Keysym::z, 0);
    let Ok(shifted) = press(KeyCode::KEY_Z, Keysym::Z, KeyPress::CONTROL | 1);
    assert_eq!(
      keys.action(plain, Canvas::Ready),
      Ok(Some(Action::Edit(Request::Undo)))
    );
    assert_eq!(
      keys.action(shifted, Canvas::Ready),
      Ok(Some(Action::Edit(Request::Redo)))
    );
  }

  #[test]
  fn physical_shortcuts_do_not_replace_label_text() -> Result<(), Box<dyn std::error::Error>> {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.notes.draw-rectangle" = "keyboard: q"
      "app.notes.draw-pen" = ""
      "app.notes.panel-cancel" = ""
    "#,
    )?;
    let Ok(mut registry) = Registry::new("notes", tasks);
    let Ok(keys) = Controls::configured().run(&mut registry);
    let Ok(remapped) = press(KeyCode::KEY_Q, Keysym::a, 0);
    let Ok(original) = press(KeyCode::KEY_R, Keysym::r, 0);
    let Ok(disabled) = press(KeyCode::KEY_P, Keysym::p, 0);
    assert_eq!(
      keys.action(remapped, Canvas::Ready),
      Ok(Some(Action::Edit(Request::Choose(Tool::Rectangle))))
    );
    assert_eq!(
      keys.action(remapped, Canvas::Label),
      Ok(Some(Action::Edit(Request::Type('a'))))
    );
    assert_eq!(keys.action(original, Canvas::Ready), Ok(None));
    assert_eq!(keys.action(disabled, Canvas::Ready), Ok(None));
    let Ok(escape) = press(KeyCode::KEY_ESC, Keysym::Escape, 0);
    assert_eq!(keys.action(escape, Canvas::Ready), Ok(None));
    assert_eq!(keys.action(escape, Canvas::Selected), Ok(None));
    assert_eq!(keys.action(escape, Canvas::Label), Ok(None));
    Ok(())
  }

  #[test]
  fn arrows_pan_the_canvas_or_nudge_only_the_selection() {
    let Ok(keys) = Controls::configured().run(&mut Registry::default());
    let Ok(right) = press(KeyCode::KEY_RIGHT, Keysym::Right, 1);
    assert_eq!(
      keys.action(right, Canvas::Ready),
      Ok(Some(Action::Pan(Point { x: -60, y: 0 })))
    );
    assert_eq!(
      keys.action(right, Canvas::Selected),
      Ok(Some(Action::Edit(Request::Selection(Selection::Nudge(
        Point { x: 10, y: 0 }
      )))))
    );
  }
}

fn preview(command: panel::Command, key: Keysym) -> Result<DocumentKey, Never> {
  use panel::Command::*;
  Ok(match (command, key) {
    (Left | Up | PageUp, _) => DocumentKey::Note(NoteKey::Step(-1)),
    (Right | Down | PageDown, _) => DocumentKey::Note(NoteKey::Step(1)),
    (Activate, Keysym::space) => DocumentKey::Ignore,
    (Activate, _) => DocumentKey::Note(NoteKey::Diagrams),
    _ => DocumentKey::Ignore,
  })
}

fn label(press: KeyPress, command: panel::Command) -> Result<Option<Action>, Never> {
  let request = match (command, press.key) {
    (panel::Command::Cancel, _) => Request::Cancel,
    (panel::Command::Activate, Keysym::space) => Request::Type(' '),
    (panel::Command::Activate, _) => Request::Finish,
    (panel::Command::Back, _) => Request::Backspace,
    (_, letter) => {
      let Ok(character) = letter.char();
      return Ok(
        character
          .reject(|value| value.is_control())
          .map(|value| Action::Edit(Request::Type(value))),
      );
    }
  };
  Ok(Some(Action::Edit(request)))
}

fn canvas_motion(press: KeyPress, command: panel::Command) -> Result<Option<Action>, Never> {
  match (command, press.key) {
    (_, Keysym::plus | Keysym::equal) => Ok(Some(Action::Zoom(20))),
    (_, Keysym::minus) => Ok(Some(Action::Zoom(-20))),
    (panel::Command::Activate, symbol) => {
      Ok((symbol != Keysym::space).then_some(Action::Edit(Request::Finish)))
    }
    (panel::Command::Cancel, _) => Ok(Some(Action::Leave)),
    _ => {
      let Ok(motion) = offset(command, -60);
      Ok(motion.map(Action::Pan))
    }
  }
}

fn nudge(press: KeyPress, command: panel::Command) -> Result<Option<Selection>, Never> {
  let step = match press.modifiers & 1 {
    0 => 1,
    _ => 10,
  };
  let Ok(motion) = offset(command, step);
  Ok(motion.map(Selection::Nudge))
}

fn offset(key: panel::Command, step: i32) -> Result<Option<Point<i32>>, Never> {
  use console_core_arithmetic::SignedValue;
  use panel::Command::*;
  let reverse = step.within_limits_reverse_sign();
  Ok(match key {
    panel::Command::Left => Some(Point { x: reverse, y: 0 }),
    panel::Command::Right => Some(Point { x: step, y: 0 }),
    panel::Command::Up => Some(Point { x: 0, y: reverse }),
    panel::Command::Down => Some(Point { x: 0, y: step }),
    Cancel | Back | Activate | More | PageUp | PageDown | PreviousTab | NextTab | Prefix
    | Forward | Backward | Shift | Count(_) | Other => None,
  })
}

fn code(press: PhysicalKeyPress) -> Result<u32, Never> {
  match press.code {
    0 => synthetic_code(press.translated.key),
    physical => Ok(physical),
  }
}

fn synthetic_code(key: Keysym) -> Result<u32, Never> {
  let code = match key {
    Keysym::F5 => KeyCode::KEY_F5,
    Keysym::F6 => KeyCode::KEY_F6,
    Keysym::Delete => KeyCode::KEY_DELETE,
    _ => {
      let Ok(letter) = key.char();
      return letter_code(letter);
    }
  };
  Ok(u32::from(code.0))
}

fn letter_code(letter: Option<char>) -> Result<u32, Never> {
  use console_input_event_devices::codes::Code;

  let character = match letter {
    Some(value) => value.to_ascii_uppercase(),
    None => return Ok(0),
  };
  let name = format!("KEY_{character}");
  Ok(
    KeyCode::NAMED
      .iter()
      .find(|(candidate, _)| *candidate == name)
      .map_or(0, |(_, key)| u32::from(key.0)),
  )
}
