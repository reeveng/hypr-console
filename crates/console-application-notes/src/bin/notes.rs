//! The notes, and the note open on them.
//!
//!     notes
//!     notes ~/Notes/Groceries.md
//!
//! New Note is in the toolbar. The notes are listed newest first, each with
//! how it begins under its title.
//! The d-pad walks it, A opens what it is standing on, Y offers to put a note
//! in the trash, and B closes the app.
//!
//! A note open is a page and little else, set the way a book is: the same
//! column, the same face and size, on the paper and in the ink chosen for the
//! books, because a note is a page somebody is writing rather than a form being
//! filled in. Its first line is its title, as it is in Apple's Notes, so a new
//! note is a page with the caret on it and nothing to name first. The arrows
//! walk the caret, Page Up and Page Down turn a page of rows, and a finger puts
//! the caret where it lands. Writing past the foot of the page turns it, and
//! the number at the foot says which page this is of how many. Every change is
//! kept as it is made, and B goes back to the list, where the note is named
//! after its title. What that means on the disk is `console_application_notes::folder`'s.
//!
//! Diagrams opens a preview of the note's fenced Mermaid blocks. F5 or Y
//! switches between preview and writing; arrows and shoulders walk the
//! diagrams, and B returns to writing. A finger can use the toolbar and the
//! arrows below the preview. The source stays in the note, so another editor
//! can read and change it too.
//!
//! It is an app, and holds the lock an app holds: asked for again it is
//! brought forward, and asked for a note while it is up, the one up stands down
//! for it. It was a panel once, which is how a note came to be a list of
//! one-line questions: a panel's question is one line long, and that was the
//! only text a panel could take.

use console_core_places::LocalPlaces;
use console_core_places::session::LocalSessions;
use std::cmp::Ordering;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

use console_application_books::appearance::{self, Appearance, READING_EDGE};
use console_application_books::pages::Style;
use console_application_notes::diagrams::{self, DiagramError};
use console_application_notes::folder::{self, Destination, Leave, Note, OnDisk, Record};
use console_application_notes::pages;
use console_applications::service;
use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Presence, Takes, read,
};
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::read_text;
use console_core_color::Oklch;
use console_core_color::palette::LocalPalette;
use console_core_color::palette::{Wearing, WearingError};
use console_core_fonts::{EM, LETTERS};
use console_core_geometry::{Containment, Point, Size};
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32, whole_u32};
use console_core_time::monotonic_time;
use console_input_keyboard::remote::{self, AutomaticAction};
use console_input_text::area::row_at;
use console_panel_user_interface::keys::{Driving, Meaning, meaning};
use console_panel_user_interface::ui::canvas::{
  self, Area, AreaLayout, Canvas, Interaction, ROW_RADIUS, RowTone,
};
use console_panel_user_interface::ui::field::{
  Editor, Row, TextArea, Typed, Way, area, clipboard, gesture, menu,
};
use console_panel_user_interface::ui::painting::Run;
use console_panel_user_interface::ui::shapes::{
  Edge, Font, Panel, Picture, Pixels, Round, Shape, Text, Weight,
};
use console_panel_user_interface::ui::surface::standing::{PointerEvent, SurfaceError, Window};
use console_panel_user_interface::ui::surface::{
  Activation, KeyPress, KeyPressKind, Keysym, Surface,
};
use console_panel_user_interface::ui::{list, marks, strip, theme};
use console_panel_user_interface::window::{
  self, Responder, Update, handle_input, logical_size, merge,
};
use console_waiting::clock::SystemMonotonicClock;

const TITLE: &str = "Notes";

const NEW_NOTE: &str = "New Note";

const PLACEHOLDER: &str = "Title";

const TRASHED: &str = "It goes to the trash";

const ROW: u32 = (EM * 4).unsigned_abs();

const HEADER: u32 = strip::CONTENT_TOP.unsigned_abs();

const COMMAND_WIDTH: i32 = EM * 8;

const WORDS: u32 = EM.unsigned_abs();

const SMALL: u32 = (EM * 5 / 6).unsigned_abs();

const INSIDE: u32 = (EM * 2 / 3).unsigned_abs();

const MEASURING: u32 = 4096;

const CARET_AT: Flag = Flag {
  spelling: "--caret",
  takes: Takes::Value("POSITION"),
  about: "reopen the note with the caret at this character",
};

const AFTER_RENAME: Flag = Flag {
  spelling: "--renamed-to",
  takes: Takes::Value("PATH"),
  about: "look here if the previous filename is gone",
};

const DRAFT: Flag = Flag {
  spelling: "--draft",
  takes: Takes::None,
  about: "open an empty draft",
};
const SELECTED: Flag = Flag {
  spelling: "--selected-note",
  takes: Takes::Value("PATH"),
  about: "open the list with this note selected",
};
const DIAGRAM: Flag = Flag {
  spelling: "--diagram",
  takes: Takes::Value("INDEX"),
  about: "open the diagram preview at this item",
};

const COMMAND: Command = Command {
  name: env!("CARGO_BIN_NAME"),
  about: "the notes, and the note open on them; a note's first line is its title",
  flags: &[CARET_AT, AFTER_RENAME, DRAFT, SELECTED, DIAGRAM],
  operands: Operands::Optional("NOTE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prompt {
  None,
  Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
  List,
  Page,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Choice {
  Stay(Update),
  Open(Option<PathBuf>),
  Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
  Close,
  NewNote,
  Back,
  ToggleDiagrams,
  Step(i32),
}

struct List {
  folder: PathBuf,
  notes: Vec<Note>,
  selected: u32,
  first: u32,
  prompt: Prompt,
  pressed: Option<u32>,
}

#[derive(Clone, Copy)]
struct ListPosition {
  selected: u32,
  first: u32,
}

struct OpenNote {
  at: Option<PathBuf>,
  known: String,
  area: TextArea,
  mode: PageMode,
  list_position: ListPosition,
}

enum PageMode {
  Writing(area::Focus),
  Diagrams(Preview),
}

struct Preview {
  sources: Vec<String>,
  selected: u32,
  image: Result<Pixels, DiagramError>,
}

impl Preview {
  fn of(text: &str) -> Result<Preview, Never> {
    let Ok(sources) = diagrams::sources(text);
    let mut preview = Preview {
      sources,
      selected: 0,
      image: Err(DiagramError::NoDiagram),
    };
    let Ok(()) = preview.render();

    Ok(preview)
  }

  fn render(&mut self) -> Result<(), Never> {
    let Ok(at) = console_core_number_conversion::index(self.selected);

    self.image = match self.sources.get(at) {
      Some(source) => diagrams::drawn(
        source,
        Size {
          width: 2048,
          height: 1536,
        },
      ),
      None => Err(DiagramError::NoDiagram),
    };

    Ok(())
  }

  fn step(&mut self, by: i32) -> Result<Update, Never> {
    let Ok(count) = fitted::<_, u32>(self.sources.len());
    let selected = self
      .selected
      .saturating_add_signed(by)
      .min(count.saturating_sub(1));

    match ::core::primitive::bool::then_some(selected == self.selected, ()) {
      ::core::option::Option::Some(()) => Ok(Update::None),
      ::core::option::Option::None => {
        self.selected = selected;

        let Ok(()) = self.render();

        Ok(Update::Redraw)
      }
    }
  }
}

enum RenamedNote {
  Handled,
  Missing,
}

enum View {
  List(List),
  Page(Box<OpenNote>),
}

struct App {
  folder: PathBuf,
  wearing: Wearing,
  appearance: Appearance,
  view: View,
  clipboard: clipboard::Clipboard,
  edit_menu: menu::Menu,
  selection: gesture::Gesture,
  keyboard: fn(AutomaticAction) -> Result<(), Never>,
}

#[derive(Debug)]
enum NotesError {
  NoHome,
  Palette(WearingError),
  Surface(SurfaceError),
}

impl std::fmt::Display for NotesError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      NotesError::NoHome => write!(to, "HOME is not set, so there is no Notes folder"),
      NotesError::Palette(fault) => write!(to, "{fault}"),
      NotesError::Surface(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::error::Error for NotesError {}

fn main() -> ExitCode {
  let arguments: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = window::open(&arguments, InternalProgram::Notes, &COMMAND, run);
  let Ok(()) = LocalSessions::run(console_core_places::session::forget());

  code
}

fn run(arguments: &[String]) -> Result<(), NotesError> {
  let Ok(home) = LocalPlaces::run(console_core_places::home());
  let home_2 = home.ok_or(NotesError::NoHome)?;
  let wearing = LocalPalette::run(Wearing::worn()).map_err(NotesError::Palette)?;
  let Ok(appearance) = Appearance::current();
  let folder = home_2.join(folder::FOLDER);
  let Ok(list) = List::of(&folder, None);
  let mut app = App {
    folder,
    wearing,
    appearance,
    view: View::List(list),
    clipboard: clipboard::Clipboard::default(),
    edit_menu: menu::Menu::default(),
    selection: gesture::Gesture::default(),
    keyboard: |action| remote::LocalKeyboard::run(remote::apply_automatic(action)),
  };

  match read(&COMMAND, arguments) {
    Ok(line) => {
      let Ok(()) = app.restore(&line);
    }
    Err(fault) => console_core_logging::warn!("notes: restoring launch arguments: {fault}"),
  }

  let mut surface = Surface::run(Surface::connect()).map_err(NotesError::Surface)?;
  let Ok(()) = surface.accept_context_presses();
  let Ok(named) = InternalProgram::Notes.name();
  let window = Window {
    app_id: named.to_string(),
    title: TITLE.to_string(),
  };

  surface
    .perform(Surface::show_window(&window))
    .map_err(NotesError::Surface)?;

  let ended = event_loop(&mut app, &mut surface);
  let Ok(_left) = app.leave_page();

  ended
}

fn session_argument<T: FromStr>(
  line: &CommandLine<NoSubcommand>,
  flag: Flag,
) -> Result<Option<T>, Never> {
  match line.parsed(flag) {
    Ok(value) => Ok(value),
    Err(fault) => {
      console_core_logging::warn!("notes: restoring {}: {fault}", flag.spelling);
      Ok(None)
    }
  }
}

fn session_path(path: &Path) -> Result<Option<String>, Never> {
  match std::path::absolute(path) {
    Ok(at) => Ok(at.to_str().map(str::to_owned)),
    Err(fault) => {
      console_core_logging::warn!("notes: saving {}: {fault}", path.display());
      Ok(None)
    }
  }
}

fn event_loop(app: &mut App, surface: &mut Surface) -> Result<(), NotesError> {
  let mut reported = None;

  window::drive(
    app,
    surface,
    move |editor, drawing, update| {
      let Ok(location) = editor.location();
      let arguments = match location {
        Some(present) => present,
        None => Vec::new(),
      };

      match window::report_session(COMMAND.name, &mut reported, arguments) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("notes: saving the open document: {fault}"),
      }

      match update {
        Update::Redraw => draw(editor, drawing),
        Update::None | Update::Exit => Ok(()),
      }
    },
    |editor, drawing| {
      let Ok(clipboard) = editor.clipboard.descriptor();
      let available = window::wait(drawing, clipboard.as_slice(), None)?;
      let room = match available {
        Some(size) => size,
        None => return Ok(None),
      };
      let Ok(input) = handle_input(editor, drawing, room);
      let Ok(context) = editor.context_presses(drawing, room);
      let Ok(with_context) = merge(input, context);
      let Ok(focus) = drawing.keyboard_focus();
      let Ok(pasted) = editor.clipboard_replied(focus);
      let Ok(next) = merge(with_context, pasted);

      Ok(Some(next))
    },
  )
  .map_err(NotesError::Surface)
}

fn point_of(at: (f64, f64)) -> Result<Point<i32>, Never> {
  let Ok(across) = toward_zero_i32(at.0);
  let Ok(down) = toward_zero_i32(at.1);

  Ok(Point { x: across, y: down })
}

impl App {
  fn context_presses(&mut self, surface: &mut Surface, room: Size<u32>) -> Result<Update, Never> {
    let Ok(presses) = surface.context_presses();
    let at = match presses.last().copied() {
      Some(at) => at,
      None => return Ok(Update::None),
    };
    let Ok(point) = point_of(at);
    let Ok(place) = self.editor_menu_place(room);

    match place {
      Some((where_, _)) => match (point.y >= where_.y).then_some(()) {
        Some(()) => {
          let Ok(()) = self.edit_menu.open(point, room);
          Ok(Update::Redraw)
        }
        None => Ok(Update::None),
      },
      None => Ok(Update::None),
    }
  }

  fn editor_menu_place(&self, room: Size<u32>) -> Result<Option<(Point<i32>, Size<u32>)>, Never> {
    Ok(match &self.view {
      View::Page(note) => match &note.mode {
        PageMode::Writing(area::Focus::Editing) => {
          let Ok(top) = fitted::<_, i32>(HEADER);
          Some((Point { x: 0, y: top }, room))
        }
        PageMode::Writing(area::Focus::Reading) | PageMode::Diagrams(_) => None,
      },
      View::List(_) => None,
    })
  }

  fn clipboard_replied(
    &mut self,
    focus: console_panel_user_interface::ui::surface::KeyboardFocus,
  ) -> Result<Update, Never> {
    use console_panel_user_interface::ui::surface::KeyboardFocus;

    match focus {
      KeyboardFocus::Elsewhere => {
        let Ok(()) = self.clipboard.cancel();
      }
      KeyboardFocus::Here => {}
    }

    let Ok(reply) = self.clipboard.receive();

    match (&mut self.view, reply) {
      (View::Page(note), Some(change)) => match note.mode {
        PageMode::Writing(area::Focus::Editing) => {
          let Ok(typed) = Editor::Area(&mut note.area).change(change);
          note.edited(typed, &self.folder)
        }
        PageMode::Writing(area::Focus::Reading) | PageMode::Diagrams(_) => Ok(Update::None),
      },
      _ => Ok(Update::None),
    }
  }

  fn screen(&self) -> Result<Screen, Never> {
    Ok(match self.view {
      View::List(_) => Screen::List,
      View::Page(_) => Screen::Page,
    })
  }

  fn list_key(&mut self, key: Keysym, room: Size<u32>) -> Result<Update, Never> {
    let Ok(meant) = meaning(key, Driving::Panel);

    self.on_list(room, |list, shown| list.meant(meant, shown))
  }

  fn list_pointer(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never> {
    match event {
      PointerEvent::Down { at } => {
        let Ok(action) = self.control_at(at, room);

        match action {
          Some(control) => return self.control(control),
          None => {}
        }
      }
      PointerEvent::Moved { .. }
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. }
      | PointerEvent::Up
      | PointerEvent::Left => {}
    }

    self.on_list(room, |list, shown| list.pointed(event, shown, room))
  }

  fn on_list(
    &mut self,
    room: Size<u32>,
    answer: impl FnOnce(&mut List, Visible) -> Result<Choice, Never>,
  ) -> Result<Update, Never> {
    let Ok(shown) = shown(room);

    let choice = match &mut self.view {
      View::List(list) => answer(list, shown),
      View::Page(_) => return Ok(Update::None),
    };

    let Ok(choice_2) = choice;

    self.choose(choice_2)
  }

  fn choose(&mut self, choice: Choice) -> Result<Update, Never> {
    match choice {
      Choice::Stay(update) => Ok(update),
      Choice::Open(at) => self.open(at),
      Choice::Exit => Ok(Update::Exit),
    }
  }

  fn restore(&mut self, line: &CommandLine<NoSubcommand>) -> Result<(), Never> {
    let Ok(operands) = line.operands();
    let Ok(draft) = line.presence(DRAFT);
    let Ok(caret) = session_argument::<u32>(line, CARET_AT);

    match (operands.first(), draft) {
      (Some(path), _) => {
        let Ok(renamed) = session_argument::<PathBuf>(line, AFTER_RENAME);
        let Ok(()) = self.restore_path(PathBuf::from(path), renamed, caret);
      }
      (None, Presence::Present) => {
        let Ok(_opened) = self.open(None);
      }
      (None, Presence::Absent) => {
        let Ok(selected) = session_argument::<PathBuf>(line, SELECTED);

        match selected {
          Some(path) => {
            let Ok(list) = List::of(&self.folder, Some(&path));
            self.view = View::List(list);
          }
          None => {}
        }
      }
    }

    let page = match &mut self.view {
      View::Page(page) => page,
      View::List(_) => return Ok(()),
    };

    match caret {
      Some(position) => {
        let Ok(_moved) = page.area.placed(position);
      }
      None => {}
    }

    let Ok(diagram) = session_argument::<u32>(line, DIAGRAM);

    match diagram {
      Some(position) => {
        let Ok(request) = page.toggle_diagrams();
        let Ok(()) = (self.keyboard)(request);

        match &mut page.mode {
          PageMode::Diagrams(preview) => {
            let Ok(count) = fitted::<_, u32>(preview.sources.len());
            preview.selected = position.min(count.saturating_sub(1));
            let Ok(()) = preview.render();
          }
          PageMode::Writing(_) => {}
        }
      }
      None => {}
    }

    Ok(())
  }

  fn restore_path(
    &mut self,
    at: PathBuf,
    renamed: Option<PathBuf>,
    caret: Option<u32>,
  ) -> Result<(), Never> {
    let fault = match LocalFiles::run(read_text(&at)) {
      Ok(file) => return self.show_note(Some(at), file),
      Err(cause) => cause,
    };

    match (fault.kind(), renamed) {
      (io::ErrorKind::NotFound, Some(candidate)) => {
        let Ok(attempt) = self.restore_renamed(candidate);

        match attempt {
          RenamedNote::Handled => return Ok(()),
          RenamedNote::Missing => {}
        }
      }
      _ => {}
    }

    match (fault.kind(), caret) {
      (io::ErrorKind::NotFound, None) => self.show_note(Some(at), String::new()),
      (io::ErrorKind::NotFound | io::ErrorKind::IsADirectory, Some(_)) => Ok(()),
      _ => report_open_error(&at, &fault),
    }
  }

  fn restore_renamed(&mut self, candidate: PathBuf) -> Result<RenamedNote, Never> {
    let fault = match LocalFiles::run(read_text(&candidate)) {
      Ok(file) => {
        let Ok(()) = self.show_note(Some(candidate), file);

        return Ok(RenamedNote::Handled);
      }
      Err(fault) => fault,
    };
    let kind = fault.kind();
    let missing = kind.cmp(&io::ErrorKind::NotFound);
    let directory = kind.cmp(&io::ErrorKind::IsADirectory);

    match (missing, directory) {
      (std::cmp::Ordering::Equal, _) | (_, std::cmp::Ordering::Equal) => Ok(RenamedNote::Missing),
      (_, _) => {
        let Ok(()) = report_open_error(&candidate, &fault);

        Ok(RenamedNote::Handled)
      }
    }
  }

  fn location(&self) -> Result<Option<Vec<String>>, Never> {
    let page = match &self.view {
      View::Page(page) => page,
      View::List(list) => {
        let Ok(note) = list.note(list.selected);

        return match note {
          Some(selected) => {
            let Ok(path) = session_path(&selected.path);
            Ok(path.map(|selected_path| vec![SELECTED.spelling.to_owned(), selected_path]))
          }
          None => Ok(None),
        };
      }
    };
    let Ok(caret) = page.area.caret();
    let mut arguments = vec![CARET_AT.spelling.to_owned(), caret.to_string()];

    match &page.at {
      Some(path) => {
        let Ok(absolute) = session_path(path);
        let at = match absolute {
          Some(at) => at,
          None => return Ok(None),
        };

        let Ok(text) = page.area.text();
        let Ok(title) = folder::title(text);
        let Ok(rename) = self.rename_for_session(&title, Path::new(&at));

        match rename {
          Some(candidate) => arguments.extend([AFTER_RENAME.spelling.to_owned(), candidate]),
          None => {}
        }

        arguments.insert(0, at);
      }
      ::core::option::Option::None => {
        arguments.push(DRAFT.spelling.to_owned());
      }
    }

    match &page.mode {
      PageMode::Diagrams(preview) => {
        arguments.extend([DIAGRAM.spelling.to_owned(), preview.selected.to_string()]);
      }
      PageMode::Writing(_) => {}
    }

    Ok(Some(arguments))
  }

  fn rename_for_session(&self, title: &str, current: &Path) -> Result<Option<String>, Never> {
    let Ok(renamed) = folder::path(&self.folder, title);
    let candidate = match renamed.to_str().filter(|name| Path::new(*name) != current) {
      Some(candidate) => candidate,
      None => return Ok(None),
    };

    match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::link_metadata(&renamed),
    ) {
      Ok(_) => Ok(None),
      Err(fault) => match (fault.kind() == io::ErrorKind::NotFound).then_some(()) {
        Some(()) => Ok(Some(candidate.to_owned())),
        None => {
          console_core_logging::warn!("notes: checking {}: {fault}", renamed.display());
          Ok(None)
        }
      },
    }
  }

  fn open(&mut self, at: Option<PathBuf>) -> Result<Update, Never> {
    let file = match at.as_deref() {
      Some(path) => match LocalFiles::run(read_text(path)) {
        Ok(file) => file,
        Err(fault) => match (fault.kind() == io::ErrorKind::NotFound).then_some(()) {
          Some(()) => String::new(),
          None => {
            let Ok(()) = report_open_error(path, &fault);

            return Ok(Update::Redraw);
          }
        },
      },
      None => String::new(),
    };
    let Ok(()) = self.show_note(at, file);

    Ok(Update::Redraw)
  }

  fn show_note(&mut self, at: Option<PathBuf>, known: String) -> Result<(), Never> {
    let text = match &at {
      Some(path) => {
        let Ok(text) = folder::text(&known, path);

        text
      }
      None => String::new(),
    };
    let Ok(area) = TextArea::holding(&text);
    let list_position = match &self.view {
      View::List(list) => ListPosition {
        selected: list.selected,
        first: list.first,
      },
      View::Page(note) => note.list_position,
    };
    self.view = View::Page(Box::new(OpenNote {
      at,
      known,
      area,
      mode: PageMode::Writing(area::Focus::Editing),
      list_position,
    }));

    (self.keyboard)(AutomaticAction::Open)
  }

  fn page_key(&mut self, original: KeyPress, room: Size<u32>) -> Result<Update, Never> {
    let Ok(()) = self.selection.cancel();
    let Ok(place) = self.editor_menu_place(room);
    let Ok(input) = self.edit_menu.key(original, place);
    let press = match input {
      menu::Input::Continue(press) | menu::Input::Action(press) => press,
      menu::Input::Consumed => return Ok(Update::Redraw),
    };
    let key = press.key;
    let Ok(shortcut) = clipboard::shortcut(press);

    match (&mut self.view, shortcut) {
      (
        View::Page(note),
        clipboard::Shortcut::Copy
        | clipboard::Shortcut::Cut
        | clipboard::Shortcut::Paste
        | clipboard::Shortcut::Repeat,
      ) => {
        match note.mode {
          PageMode::Writing(area::Focus::Editing) => {
            let Ok(()) = Editor::Area(&mut note.area).clipboard(shortcut, &mut self.clipboard);
          }
          PageMode::Writing(area::Focus::Reading) | PageMode::Diagrams(_) => {}
        }

        return Ok(Update::None);
      }
      _ => {
        let Ok(()) = self.clipboard.cancel();
      }
    }

    match key {
      Keysym::F5 | Keysym::F18 | Keysym::XF86Launch9 => {
        return self.control(Control::ToggleDiagrams);
      }
      _ => {}
    }

    match (&mut self.view, key, press.kind) {
      (View::Page(writing), Keysym::Escape, KeyPressKind::Initial) => match writing.mode {
        PageMode::Writing(area::Focus::Editing) => {
          let Ok(()) = writing.focus(area::Focus::Reading);
          let Ok(()) = self.clipboard.cancel();
          let Ok(()) = self.selection.cancel();
          let Ok(()) = (self.keyboard)(AutomaticAction::Close);
          return Ok(Update::Redraw);
        }
        PageMode::Writing(area::Focus::Reading) => {
          return self.control(Control::Back);
        }
        PageMode::Diagrams(_) => {
          return self.control(Control::ToggleDiagrams);
        }
      },
      _ => {}
    }

    let appearance = self.appearance;

    let writing = match &mut self.view {
      View::Page(writing) => writing,
      View::List(_) => return Ok(Update::None),
    };

    match &mut writing.mode {
      PageMode::Diagrams(_) => {
        return match key {
          Keysym::Left | Keysym::Up | Keysym::Page_Up => self.control(Control::Step(-1)),
          Keysym::Right | Keysym::Down | Keysym::Page_Down => self.control(Control::Step(1)),
          Keysym::Return | Keysym::KP_Enter => self.control(Control::ToggleDiagrams),
          _ => Ok(Update::None),
        };
      }
      PageMode::Writing(area::Focus::Editing) => {}
      PageMode::Writing(area::Focus::Reading) => match key {
        Keysym::Return | Keysym::KP_Enter | Keysym::Tab => {
          let Ok(()) = writing.focus(area::Focus::Editing);
          let Ok(()) = (self.keyboard)(AutomaticAction::Open);
          return Ok(Update::Redraw);
        }
        _ => return Ok(Update::None),
      },
    }

    let Ok(rows) = rows_of(&writing.area, appearance, room);

    let Ok(typed) = match key {
      Keysym::Page_Up | Keysym::Page_Down => {
        let Ok(by) = a_page(&writing.area, &rows, appearance, room);

        let way = match ::core::primitive::bool::then_some(key == Keysym::Page_Up, ()) {
          ::core::option::Option::Some(()) => Way::Up,
          ::core::option::Option::None => Way::Down,
        };

        writing.area.stepped(&rows, way, by)
      }
      _ => writing.area.typed_press(press, &rows),
    };

    writing.edited(typed, &self.folder)
  }

  fn page_pointer(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never> {
    match event {
      PointerEvent::Moved { at } => return self.drag_text(at, room),
      PointerEvent::Up => {
        let Ok(when) = SystemMonotonicClock::run(monotonic_time());
        let Ok(held) = self.selection.released(when);

        match held {
          Some(point) => {
            let Ok(()) = self.edit_menu.open(point, room);
            return Ok(Update::Redraw);
          }
          None => return Ok(Update::None),
        }
      }
      PointerEvent::Left => {
        let Ok(()) = self.selection.cancel();
        return Ok(Update::None);
      }
      PointerEvent::Down { .. }
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. } => {}
    }

    match (&mut self.view, event) {
      (View::Page(writing), PointerEvent::Scrolled { by }) => match &mut writing.mode {
        PageMode::Diagrams(preview) => {
          let Ok(step) = toward_zero_i32(by.signum());

          return preview.step(step);
        }
        PageMode::Writing(_) => {}
      },
      _ => {}
    }

    let at = match event {
      PointerEvent::Down { at } => at,
      PointerEvent::Moved { .. }
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. }
      | PointerEvent::Up
      | PointerEvent::Left => return Ok(Update::None),
    };

    let Ok(at_2) = point_of(at);
    let Ok(menu) = self.edit_menu.click(at_2);

    match menu {
      Some(menu::Input::Action(press)) => {
        let Ok(update) = self.page_key(press, room);
        return merge(update, Update::Redraw);
      }
      Some(menu::Input::Continue(_) | menu::Input::Consumed) => return Ok(Update::Redraw),
      None => {}
    }

    let Ok(()) = self.clipboard.cancel();
    let Ok(action) = self.control_at(at, room);

    match action {
      Some(control) => {
        let Ok(()) = self.selection.cancel();
        return self.control(control);
      }
      None => {}
    }

    match (at.1 < f64::from(HEADER)).then_some(()) {
      Some(()) => return Ok(Update::None),
      None => {}
    }

    let appearance = self.appearance;

    let writing = match &mut self.view {
      View::Page(writing) => writing,
      View::List(_) => return Ok(Update::None),
    };

    match &mut writing.mode {
      PageMode::Diagrams(_) => return Ok(Update::None),
      PageMode::Writing(_) => {
        let Ok(()) = writing.focus(area::Focus::Editing);
      }
    }

    let Ok(caret) = caret_at(&writing.area, at_2, appearance, room);
    let Ok(when) = SystemMonotonicClock::run(monotonic_time());
    let Ok(select) = self.selection.pressed(at_2, when);
    let Ok(_moved) = Editor::Area(&mut writing.area).select(caret, select);
    let Ok(()) = (self.keyboard)(AutomaticAction::Open);

    Ok(Update::Redraw)
  }

  fn drag_text(&mut self, at: (f64, f64), room: Size<u32>) -> Result<Update, Never> {
    let Ok(point) = point_of(at);
    let Ok(gesture) = self.selection.moved(point);
    let (writing, select) = match (&mut self.view, gesture) {
      (View::Page(writing), Some(select)) => (writing, select),
      _ => return Ok(Update::None),
    };
    let Ok(caret) = caret_at(&writing.area, point, self.appearance, room);
    let Ok(typed) = Editor::Area(&mut writing.area).select(caret, select);
    writing.edited(typed, &self.folder)
  }

  fn control_at(&self, at: (f64, f64), room: Size<u32>) -> Result<Option<Control>, Never> {
    let in_header = (at.1 < f64::from(HEADER)).then_some(());
    let in_footer = (at.1 >= f64::from(room.height.saturating_sub(HEADER))).then_some(());

    match (&self.view, in_header, in_footer) {
      (_, Some(()), _) | (View::Page(_), _, Some(())) => {
        let Ok(canvas) = self.controls(room);
        canvas.frame.targets.action(Point::from(at))
      }
      _ => Ok(None),
    }
  }

  fn control(&mut self, action: Control) -> Result<Update, Never> {
    match action {
      Control::Close => Ok(Update::Exit),
      Control::NewNote => self.open(None),
      Control::Back => self.back(),
      Control::ToggleDiagrams => self.toggle_diagrams(),
      Control::Step(by) => match &mut self.view {
        View::Page(writing) => match &mut writing.mode {
          PageMode::Diagrams(preview) => preview.step(by),
          PageMode::Writing(_) => Ok(Update::None),
        },
        View::List(_) => Ok(Update::None),
      },
    }
  }

  fn toggle_diagrams(&mut self) -> Result<Update, Never> {
    let request = match &mut self.view {
      View::Page(writing) => {
        let Ok(request) = writing.toggle_diagrams();
        request
      }
      View::List(_) => return Ok(Update::None),
    };
    let Ok(()) = (self.keyboard)(request);

    Ok(Update::Redraw)
  }

  fn back(&mut self) -> Result<Update, Never> {
    let position = match &self.view {
      View::Page(writing) => writing.list_position,
      View::List(_) => return Ok(Update::None),
    };
    let Ok(left) = self.leave_page();
    let Ok(mut list) = List::of(&self.folder, left.as_deref());
    let Ok(last) = list.last();

    match list.selected {
      0 => list.selected = position.selected.min(last),
      1.. => {}
    }

    list.first = position.first.min(list.selected).max(1);

    self.view = View::List(list);

    Ok(Update::Redraw)
  }

  fn leave_page(&mut self) -> Result<Option<PathBuf>, Never> {
    let writing = match &self.view {
      View::Page(writing) => writing,
      View::List(_) => return Ok(None),
    };

    match writing.mode {
      PageMode::Writing(area::Focus::Editing) => {
        let Ok(()) = (self.keyboard)(AutomaticAction::Close);
      }
      PageMode::Writing(area::Focus::Reading) | PageMode::Diagrams(_) => {}
    }

    let at = match &writing.at {
      Some(at) => at.clone(),
      None => return Ok(None),
    };

    let Ok(text) = writing.area.text();

    let written = OnDisk {
      at: Some(&at),
      known: &writing.known,
    };

    Ok(
      match LocalFiles::run(folder::leave(&self.folder, written, text)) {
        Ok(Leave::Retain) => Some(at),
        Ok(Leave::Rename(to)) => Some(to),
        Ok(Leave::Remove) => None,
        Err(fault) => {
          eprintln!("notes: {fault}");

          Some(at)
        }
      },
    )
  }
}

impl Responder for App {
  fn key_pressed(&mut self, key: Keysym, room: Size<u32>) -> Result<Update, Never> {
    let Ok(press) = KeyPress::unmodified(key);

    self.key_pressed_with_modifiers(press, room)
  }

  fn key_pressed_with_modifiers(
    &mut self,
    press: KeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    match (press.key, press.kind) {
      (Keysym::Escape, KeyPressKind::Repeated) => return Ok(Update::None),
      _ => {}
    }

    let Ok(screen) = self.screen();

    match screen {
      Screen::List => self.list_key(press.key, room),
      Screen::Page => self.page_key(press, room),
    }
  }

  fn pointer_event(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never> {
    let Ok(screen) = self.screen();

    match screen {
      Screen::List => self.list_pointer(event, room),
      Screen::Page => self.page_pointer(event, room),
    }
  }
}

impl OpenNote {
  fn focus(&mut self, focus: area::Focus) -> Result<(), Never> {
    match &mut self.mode {
      PageMode::Writing(held) => *held = focus,
      PageMode::Diagrams(_) => {}
    }

    Ok(())
  }

  fn edited(&mut self, typed: Typed, folder: &Path) -> Result<Update, Never> {
    match typed {
      Typed::Edited => {
        let Ok(()) = self.kept(folder);
        Ok(Update::Redraw)
      }
      Typed::Moved => Ok(Update::Redraw),
      Typed::None => Ok(Update::None),
    }
  }

  fn toggle_diagrams(&mut self) -> Result<AutomaticAction, Never> {
    let (mode, keyboard) = match self.mode {
      PageMode::Writing(_) => {
        let Ok(text) = self.area.text();
        let Ok(preview) = Preview::of(text);

        (PageMode::Diagrams(preview), AutomaticAction::Close)
      }
      PageMode::Diagrams(_) => (
        PageMode::Writing(area::Focus::Editing),
        AutomaticAction::Open,
      ),
    };
    self.mode = mode;

    Ok(keyboard)
  }

  fn kept(&mut self, folder: &Path) -> Result<(), Never> {
    let Ok(text) = self.area.text();

    match (self.at.as_ref(), text.trim().is_empty()) {
      (None, true) => return Ok(()),
      (None, false) | (Some(_), _) => {}
    }

    let written = OnDisk {
      at: self.at.as_deref(),
      known: &self.known,
    };

    match LocalFiles::run(folder::save(folder, written, text)) {
      Ok(Record {
        at,
        known,
        destination,
      }) => {
        match destination {
          Destination::Copy => {
            let message = format!(
              "This note changed somewhere else. Your copy was saved as {}.",
              at.display()
            );
            let Ok(()) =
              console_notifications::LocalNotifications::run(console_notifications::notify(
                console_notifications::Application("Notes"),
                "Saved a copy of the note",
                Some(&message),
              ));
          }
          Destination::Original => {}
        }

        self.at = Some(at);
        self.known = known;
      }
      Err(fault) => {
        let Ok(()) =
          console_notifications::LocalNotifications::run(console_notifications::notify(
            console_notifications::Application("Notes"),
            "Could not save note",
            Some(&fault.to_string()),
          ));
      }
    }

    Ok(())
  }
}

fn report_open_error(at: &Path, fault: &io::Error) -> Result<(), Never> {
  console_notifications::LocalNotifications::run(console_notifications::notify(
    console_notifications::Application("Notes"),
    "Could not open note",
    Some(&format!("{}: {fault}", at.display())),
  ))
}

impl List {
  fn of(folder: &Path, standing: Option<&Path>) -> Result<List, Never> {
    let notes = match LocalFiles::run(folder::listed(folder)) {
      Ok(notes) => notes,
      Err(fault) => {
        let Ok(()) =
          console_notifications::LocalNotifications::run(console_notifications::notify(
            console_notifications::Application("Notes"),
            "Could not list notes",
            Some(&fault.to_string()),
          ));

        Vec::new()
      }
    };

    let found = (1_u32..)
      .zip(&notes)
      .find(|(_, note)| Some(note.path.as_path()) == standing);

    let selected = match found {
      Some((at, _)) => at,
      None => 0,
    };

    Ok(List {
      folder: folder.to_path_buf(),
      notes,
      selected,
      first: 1,
      prompt: Prompt::None,
      pressed: None,
    })
  }

  fn last(&self) -> Result<u32, Never> {
    fitted::<_, u32>(self.notes.len())
  }

  fn note(&self, row: u32) -> Result<Option<&Note>, Never> {
    let Ok(at) = console_core_number_conversion::index(row.saturating_sub(1));

    Ok(match row {
      0 => None,
      _ => self.notes.get(at),
    })
  }

  fn meant(&mut self, meant: Meaning, shown: Visible) -> Result<Choice, Never> {
    Ok(match (meant, self.prompt) {
      (Meaning::Step(by), Prompt::None) => {
        let Ok(last) = self.last();
        let Ok(()) = self.stand_on(self.selected.saturating_add_signed(by).min(last), shown);

        Choice::Stay(Update::Redraw)
      }
      (Meaning::Choose, Prompt::None) => {
        let Ok(choice) = self.choice(Activation::Focused);

        choice
      }
      (Meaning::More, Prompt::None) => {
        let Ok(note) = self.note(self.selected);

        match note {
          Some(_) => {
            self.prompt = Prompt::Delete;

            Choice::Stay(Update::Redraw)
          }
          None => Choice::Stay(Update::None),
        }
      }
      (Meaning::Close | Meaning::Abandon, Prompt::None) => Choice::Exit,
      (Meaning::Choose, Prompt::Delete) => {
        let Ok(()) = self.trash();

        Choice::Stay(Update::Redraw)
      }
      (Meaning::Close | Meaning::Abandon, Prompt::Delete) => {
        self.prompt = Prompt::None;

        Choice::Stay(Update::Redraw)
      }
      (Meaning::None | Meaning::Nudge(_) | Meaning::Tab(_), Prompt::None)
      | (
        Meaning::Step(_) | Meaning::More | Meaning::None | Meaning::Nudge(_) | Meaning::Tab(_),
        Prompt::Delete,
      ) => Choice::Stay(Update::None),
    })
  }

  fn pointed(
    &mut self,
    event: PointerEvent,
    shown: Visible,
    room: Size<u32>,
  ) -> Result<Choice, Never> {
    Ok(match event {
      PointerEvent::Down { at } => {
        let Ok(row) = self.row_under(at, shown, room);

        self.pressed = row;

        match row {
          Some(row_2) => {
            self.prompt = Prompt::None;

            let Ok(()) = self.stand_on(row_2, shown);

            Choice::Stay(Update::Redraw)
          }
          None => Choice::Stay(Update::None),
        }
      }
      PointerEvent::Up => {
        let pressed = self.pressed.take();
        let Ok(choice) = self.choice(Activation::At(pressed));

        choice
      }
      PointerEvent::Scrolled { by } => {
        let Ok(last) = self.last();
        let Ok(step) = toward_zero_i32(by.signum());

        match last {
          0 => Choice::Stay(Update::None),
          1.. => {
            let row = self.selected.saturating_add_signed(step).clamp(1, last);
            let Ok(()) = self.stand_on(row, shown);
            Choice::Stay(Update::Redraw)
          }
        }
      }
      PointerEvent::Left => {
        self.pressed = None;

        Choice::Stay(Update::None)
      }
      PointerEvent::Moved { .. } | PointerEvent::Pinched { .. } => Choice::Stay(Update::None),
    })
  }

  fn row_under(
    &self,
    at: (f64, f64),
    Visible(shown): Visible,
    room: Size<u32>,
  ) -> Result<Option<u32>, Never> {
    let Ok(point) = point_of(at);
    let slot = match point.y.max(0).cast_unsigned().checked_sub(HEADER) {
      Some(into) => into.saturating_div(ROW),
      None => return Ok(None),
    };
    let row = self.first.saturating_add(slot);
    let Ok(last) = self.last();
    let Ok(width) = fitted::<_, i32>(room.width);
    let Ok(header) = strip::window_area(width);
    let Ok(area) = row_area(header, slot);
    let Ok(contains) = area.contains_point(Point::from(at));

    Ok((slot < shown && row <= last && contains == Containment::Inside).then_some(row))
  }

  fn stand_on(&mut self, row: u32, shown: Visible) -> Result<(), Never> {
    let Visible(shown_2) = shown;

    self.selected = row;

    self.first = match (
      row.max(1).cmp(&self.first),
      row.cmp(&self.first.saturating_add(shown_2)),
    ) {
      (Ordering::Less, _) => row.max(1),
      (_, Ordering::Equal | Ordering::Greater) => row.saturating_add(1).saturating_sub(shown_2),
      (_, Ordering::Less) => self.first,
    };

    Ok(())
  }

  fn choice(&self, activation: Activation<Option<u32>>) -> Result<Choice, Never> {
    let Ok(selected_row) = activation.resolve(
      || Some(self.selected),
      |pressed| pressed.filter(|row| *row == self.selected),
    );
    let row = match selected_row {
      Some(row) => row,
      None => return Ok(Choice::Stay(Update::None)),
    };

    let Ok(note) = self.note(row);

    Ok(Choice::Open(note.map(|note_2| note_2.path.clone())))
  }

  fn trash(&mut self) -> Result<(), Never> {
    let Ok(note) = self.note(self.selected);

    let at = match note {
      Some(note_2) => &note_2.path,
      None => return Ok(()),
    };

    match console_operating_system_linux::gio::Gio::run(service::trash(at.as_path())) {
      Ok(()) => {}
      Err(fault) => {
        let Ok(()) =
          console_notifications::LocalNotifications::run(console_notifications::notify(
            console_notifications::Application("Notes"),
            "Could not trash note",
            Some(&fault.to_string()),
          ));
      }
    }

    let Ok(listed) = List::of(&self.folder, None);
    let Ok(last) = listed.last();

    *self = List {
      selected: self.selected.min(last),
      first: self.first.min(last).max(1),
      ..listed
    };

    Ok(())
  }
}

#[cfg(test)]
mod navigation_tests {
  use super::*;

  const ROOM: Size<u32> = Size {
    width: 960,
    height: 600,
  };

  fn app_in(folder: PathBuf, view: View) -> Result<App, WearingError> {
    let Ok(appearance) = Appearance::current();
    let Ok(palette) = console_core_color::palette::read(include_str!(
      "../../../../files/usr/local/lib/console/palette.sh"
    ));
    let wearing = Wearing::out_of(&palette)?;
    Ok(App {
      folder,
      wearing,
      appearance,
      clipboard: clipboard::Clipboard::default(),
      edit_menu: menu::Menu::default(),
      selection: gesture::Gesture::default(),
      keyboard: |_| Ok(()),
      view,
    })
  }

  #[test]
  fn toolbar_buttons_work_in_the_list_editor_and_preview()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("notes-toolbar"),
    )?;
    let Ok(list) = List::of(&folder, None);
    let mut app = app_in(folder, View::List(list))?;
    let y = f64::from(strip::WINDOW_TOP.saturating_add(strip::HEIGHT.saturating_div(2)));
    let close = PointerEvent::Down { at: (920.0, y) };
    let command = PointerEvent::Down { at: (820.0, y) };
    let back = PointerEvent::Down { at: (40.0, y) };
    let empty = PointerEvent::Down { at: (480.0, y) };

    assert_eq!(app.pointer_event(close, ROOM), Ok(Update::Exit));
    assert_eq!(app.pointer_event(command, ROOM), Ok(Update::Redraw));
    assert!(matches!(&app.view, View::Page(note) if note.at.is_none()));
    assert_eq!(app.pointer_event(close, ROOM), Ok(Update::Exit));
    assert_eq!(app.pointer_event(empty, ROOM), Ok(Update::None));
    assert_eq!(app.pointer_event(command, ROOM), Ok(Update::Redraw));
    assert!(matches!(&app.view, View::Page(note) if matches!(note.mode, PageMode::Diagrams(_))));
    assert_eq!(app.pointer_event(close, ROOM), Ok(Update::Exit));
    assert_eq!(app.pointer_event(command, ROOM), Ok(Update::Redraw));
    assert!(matches!(&app.view, View::Page(note) if matches!(note.mode, PageMode::Writing(_))));
    assert_eq!(app.pointer_event(back, ROOM), Ok(Update::Redraw));
    assert!(matches!(app.view, View::List(_)));
    assert_eq!(app.key_pressed(Keysym::Return, ROOM), Ok(Update::Redraw));
    assert!(matches!(&app.view, View::Page(note) if note.at.is_none()));
    Ok(())
  }

  #[test]
  fn escape_leaves_the_note_editor_before_restoring_the_list_viewport()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("notes-scroll"),
    )?;

    for row in 0_u32..8 {
      let Ok(at) = console_application_notes::folder::path(&folder, &format!("Note {row}"));
      LocalFiles::run(console_core_atomic_writes::whole(
        &at,
        format!("# Note {row}\n").as_bytes(),
      ))?;
    }

    let Ok(area) = TextArea::holding("");
    let mut app = app_in(
      folder,
      View::Page(Box::new(OpenNote {
        at: None,
        known: String::new(),
        area,
        mode: PageMode::Writing(area::Focus::Editing),
        list_position: ListPosition {
          first: 3,
          selected: 5,
        },
      })),
    )?;
    let Ok(_) = app.key_pressed(Keysym::Escape, ROOM);
    assert!(
      matches!(&app.view, View::Page(note) if matches!(note.mode, PageMode::Writing(area::Focus::Reading)))
    );
    let Ok(_) = app.key_pressed(Keysym::Escape, ROOM);
    let list = match app.view {
      View::List(list) => list,
      View::Page(_) => {
        return Err(Box::<dyn std::error::Error>::from(
          "Back did not return to the note list",
        ));
      }
    };

    assert_eq!((list.first, list.selected), (3, 5));
    Ok(())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Visible(u32);

fn shown(room: Size<u32>) -> Result<Visible, Never> {
  Ok(Visible(
    room
      .height
      .saturating_sub(HEADER)
      .saturating_div(ROW)
      .max(1),
  ))
}

fn style_of(paragraph: u32) -> Result<Style, Never> {
  Ok(match paragraph {
    0 => Style::Heading,
    _ => Style::Body,
  })
}

fn rows_of(area: &TextArea, appearance: Appearance, room: Size<u32>) -> Result<Vec<Row>, Never> {
  let Ok(column) = appearance::column(room);

  let wrap = |paragraph: u32, said: &str| -> Vec<String> {
    let Ok(style) = style_of(paragraph);
    let Ok((font, weight)) = appearance.styled(style);
    let Ok(lines) = console_panel_user_interface::ui::painting::wrapped(
      Run {
        said,
        weight,
        width: column.width,
      },
      &font,
    );

    lines
  };

  area.rows(&wrap)
}

struct Heights {
  heading: u32,
  body: u32,
}

impl Heights {
  fn of(appearance: Appearance) -> Result<Heights, Never> {
    let Ok(heading) = appearance.line_height(Style::Heading);
    let Ok(body) = appearance.line_height(Style::Body);

    Ok(Heights { heading, body })
  }

  fn row(&self, row: &Row) -> Result<u32, Never> {
    Ok(match row.paragraph {
      0 => self.heading,
      _ => self.body,
    })
  }
}

fn text_height(room: Size<u32>) -> Result<u32, Never> {
  Ok(
    room
      .height
      .saturating_sub(HEADER.saturating_add(READING_EDGE))
      .saturating_sub(WORDS),
  )
}

struct Layout {
  pages: Vec<std::ops::Range<u32>>,
  heights: Vec<u32>,
  page: u32,
}

fn layout(
  area: &TextArea,
  rows: &[Row],
  appearance: Appearance,
  room: Size<u32>,
) -> Result<Layout, Never> {
  let Ok(sized) = Heights::of(appearance);

  let heights: Vec<u32> = rows
    .iter()
    .map(|row| {
      let Ok(tall) = sized.row(row);

      tall
    })
    .collect();

  let Ok(room_2) = text_height(room);
  let Ok(stacked) = pages::pages(&heights, room_2);
  let Ok(caret) = area.caret();
  let Ok(standing) = row_at(rows, caret);

  let Ok(page) = pages::holding(
    &stacked,
    match standing {
      Some((at, _)) => at,
      None => 0,
    },
  );

  Ok(Layout {
    pages: stacked,
    heights,
    page,
  })
}

fn a_page(
  area: &TextArea,
  rows: &[Row],
  appearance: Appearance,
  room: Size<u32>,
) -> Result<u32, Never> {
  let Ok(layout) = layout(area, rows, appearance, room);
  let Ok(at) = console_core_number_conversion::index(layout.page);

  Ok(match layout.pages.get(at) {
    Some(page) => page.end.saturating_sub(page.start).max(1),
    None => 1,
  })
}

struct Placement {
  row: Row,
  top: u32,
  tall: u32,
}

fn placed(layout: &Layout, rows: &[Row]) -> Result<Vec<Placement>, Never> {
  let Ok(at) = console_core_number_conversion::index(layout.page);

  let page = match layout.pages.get(at) {
    Some(page) => page.clone(),
    None => return Ok(Vec::new()),
  };

  let mut top = HEADER;
  let mut found = Vec::new();

  for index in page {
    let Ok(at_2) = console_core_number_conversion::index(index);

    match (rows.get(at_2), layout.heights.get(at_2)) {
      (Some(row), Some(tall)) => {
        found.push(Placement {
          row: *row,
          top,
          tall: *tall,
        });
        top = top.saturating_add(*tall);
      }
      (Some(_) | None, Some(_) | None) => {}
    }
  }

  Ok(found)
}

fn small_width(said: &str) -> Result<u32, Never> {
  let font = Font {
    family: LETTERS.to_string(),
    height: SMALL,
  };
  let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
    Run {
      said,
      weight: Weight::Plain,
      width: MEASURING,
    },
    &font,
  );

  Ok(measured.width)
}

fn caret_at(
  area: &TextArea,
  at: Point<i32>,
  appearance: Appearance,
  room: Size<u32>,
) -> Result<u32, Never> {
  let Ok(rows) = rows_of(area, appearance, room);
  let Ok(layout) = layout(area, &rows, appearance, room);
  let Ok(lines) = editor_lines(&layout, &rows, appearance, room);
  area::View {
    area,
    lines: &lines,
    hint: PLACEHOLDER,
  }
  .caret_at(at)
}

fn editor_lines(
  layout: &Layout,
  rows: &[Row],
  appearance: Appearance,
  room: Size<u32>,
) -> Result<Vec<area::Line>, Never> {
  let Ok(column) = appearance::column(room);
  let Ok(left) = fitted::<u32, i32>(column.left);
  let Ok(visible) = placed(layout, rows);

  Ok(
    visible
      .into_iter()
      .map(|line| {
        let Ok(style) = style_of(line.row.paragraph);
        let Ok((font, weight)) = appearance.styled(style);
        let Ok(y) = fitted::<u32, i32>(line.top);
        area::Line {
          row: line.row,
          at: Point { x: left, y },
          size: Size {
            width: column.width.saturating_add(READING_EDGE),
            height: line.tall,
          },
          font,
          weight,
        }
      })
      .collect(),
  )
}

fn window_canvas(
  room: Size<u32>,
  wearing: &Wearing,
  focus: Option<Control>,
) -> Result<Canvas<Control>, Never> {
  let Ok(width) = fitted::<_, i32>(room.width);
  let Ok(height) = fitted::<_, i32>(room.height);
  let root = Area {
    origin: Point { x: 0, y: 0 },
    size: Size { width, height },
  };
  Canvas::new(
    root,
    canvas::Style::from(wearing),
    Interaction { focus, hover: None },
  )
}

fn toolbar_areas(header: Area, close: Area, leading_width: i32) -> Result<(Area, Area), Never> {
  let right = close
    .origin
    .x
    .saturating_sub(strip::GAP)
    .max(header.origin.x);
  let free = right.saturating_sub(header.origin.x);
  let reserved = leading_width.min(free.saturating_div(2));
  let width = free
    .saturating_sub(reserved)
    .saturating_sub(strip::GAP)
    .clamp(0, COMMAND_WIDTH);

  let command = Area {
    origin: Point {
      x: right.saturating_sub(width),
      ..header.origin
    },
    size: Size {
      width,
      ..header.size
    },
  };
  let leading = Area {
    size: Size {
      width: command
        .origin
        .x
        .saturating_sub(header.origin.x)
        .saturating_sub(strip::GAP)
        .max(0),
      ..header.size
    },
    ..header
  };
  Ok((leading, command))
}

impl App {
  fn controls(&self, room: Size<u32>) -> Result<Canvas<Control>, Never> {
    let focus = match &self.view {
      View::List(List { selected: 0, .. }) => Some(Control::NewNote),
      View::List(_) | View::Page(_) => None,
    };
    let Ok(mut canvas) = window_canvas(room, &self.wearing, focus);
    let Ok(width) = fitted::<_, i32>(room.width);
    let Ok(header) = strip::window_area(width);
    let Ok(close) = strip::close_area(header);

    match &self.view {
      View::List(_) => {
        let Ok((title, command)) = toolbar_areas(header, close, EM.saturating_mul(4));
        let Ok(()) = strip::title(&mut canvas.frame.shapes, title, TITLE, &self.wearing);
        let Ok(()) = strip::Button::Ready(Control::NewNote).place(
          &mut canvas,
          command,
          NEW_NOTE,
          &self.wearing,
        );
      }
      View::Page(note) => {
        let Ok((mut back, command)) = toolbar_areas(header, close, strip::HEIGHT);
        back.size.width = back.size.width.min(strip::HEIGHT);
        let Ok(()) = strip::Button::Ready(Control::Back).place(
          &mut canvas,
          back,
          marks::BEFORE,
          &self.wearing,
        );
        let label = match &note.mode {
          PageMode::Writing(_) => "Diagrams",
          PageMode::Diagrams(preview) => {
            let Ok(()) = diagram_controls(&mut canvas, header, preview, room, &self.wearing);
            "Back to Note"
          }
        };
        let Ok(()) = strip::Button::Ready(Control::ToggleDiagrams).place(
          &mut canvas,
          command,
          label,
          &self.wearing,
        );
      }
    }

    let Ok(()) =
      strip::Button::Ready(Control::Close).place(&mut canvas, close, marks::SHUT, &self.wearing);
    Ok(canvas)
  }
}

fn diagram_controls(
  canvas: &mut Canvas<Control>,
  header: Area,
  preview: &Preview,
  room: Size<u32>,
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(count) = fitted::<_, u32>(preview.sources.len());
  let top = room.height.saturating_sub(HEADER);

  match (count > 1 && top >= HEADER).then_some(()) {
    Some(()) => {}
    None => return Ok(()),
  }

  let Ok(y) = fitted::<_, i32>(top);
  let footer = Area {
    origin: Point { y, ..header.origin },
    ..header
  };
  let Ok(next) = strip::close_area(footer);
  let previous = Area {
    size: Size {
      width: strip::HEIGHT.min(footer.size.width.saturating_div(2)),
      ..footer.size
    },
    ..footer
  };

  for (area, label, step, enabled) in [
    (previous, marks::BEFORE, -1, preview.selected > 0),
    (
      next,
      marks::AFTER,
      1,
      preview.selected.saturating_add(1) < count,
    ),
  ] {
    let button = match enabled.then_some(()) {
      Some(()) => strip::Button::Ready(Control::Step(step)),
      None => strip::Button::Disabled,
    };
    let Ok(()) = button.place(canvas, area, label, wearing);
  }

  Ok(())
}

fn draw(app: &App, surface: &mut Surface) -> Result<(), Never> {
  let Ok(room) = logical_size(surface);

  let Ok(mut shapes) = match &app.view {
    View::List(list) => list_shapes(list, &app.wearing, room),
    View::Page(writing) => page_shapes(writing, &app.wearing, app.appearance, room),
  };
  let Ok(mut controls) = app.controls(room);
  shapes.append(&mut controls.frame.shapes);
  let Ok(()) = app.edit_menu.paint(&mut shapes, &app.wearing);

  let Ok(painting) = console_panel_user_interface::ui::painting::painter(room, &shapes, "notes");

  match surface.perform(Surface::redraw(painting)) {
    Ok(()) => {}
    Err(fault) => eprintln!("notes: {fault}"),
  }

  Ok(())
}

fn background(room: Size<u32>, fill: Oklch) -> Result<Shape, Never> {
  Ok(Shape::Panel(Panel {
    at: Point { x: 0, y: 0 },
    size: room,
    round: Round(0),
    fill,
    edge: Edge::None,
  }))
}

fn words(
  said: &str,
  at: (u32, u32),
  (tall, weight): (u32, Weight),
  (width, ink): (u32, Oklch),
) -> Result<Shape, Never> {
  let Ok(x) = fitted::<u32, i32>(at.0);
  let Ok(y) = fitted::<u32, i32>(at.1);

  Ok(Shape::Text(Text {
    at: Point { x, y },
    width,
    said: said.to_string(),
    weight,
    font: Font {
      family: LETTERS.to_string(),
      height: tall,
    },
    ink,
  }))
}

fn row_area(header: Area, slot: u32) -> Result<Area, Never> {
  let Ok(y) = fitted::<u32, i32>(HEADER.saturating_add(slot.saturating_mul(ROW)));
  Ok(Area {
    origin: Point { y, ..header.origin },
    size: Size {
      height: ROW.saturating_sub(strip::GAP.unsigned_abs()).cast_signed(),
      ..header.size
    },
  })
}

fn list_shapes(list: &List, wearing: &Wearing, room: Size<u32>) -> Result<Vec<Shape>, Never> {
  let Ok(fill) = theme::Surface::Window.color(wearing);
  let Ok(ground) = background(room, fill);
  let Ok(width) = fitted::<u32, i32>(room.width);
  let Ok(mut canvas) = window_canvas(room, wearing, None);
  canvas.frame.shapes.push(ground);
  let Ok(header) = strip::window_area(width);
  let Ok(Visible(shown)) = shown(room);
  let Ok(last) = list.last();

  for (slot, row) in (0..shown).zip(list.first..=last) {
    let Ok(area) = row_area(header, slot);
    let Ok(()) = note_row(&mut canvas, list, row, area, wearing);
  }

  Ok(canvas.frame.shapes)
}

fn note_row(
  canvas: &mut Canvas<Control>,
  list: &List,
  row: u32,
  area: Area,
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(note) = list.note(row);
  let (title, opening) = match note {
    Some(record) => (record.title.as_str(), record.opening.as_str()),
    None => return Ok(()),
  };
  let tone = match ((row == list.selected).then_some(()), list.prompt) {
    (Some(()), Prompt::None) => RowTone::Focused,
    (Some(()), Prompt::Delete) => RowTone::Destructive,
    (None, _) => RowTone::Normal,
  };

  let (heading, detail) = match tone {
    RowTone::Destructive => (format!("Delete “{title}”?"), TRASHED),
    RowTone::Focused | RowTone::Normal => (title.to_owned(), opening),
  };

  let Ok(colors) = tone.colors(wearing);
  let Ok(()) = canvas.panel(area, colors.fill, ROW_RADIUS, None);
  let Ok(inset) = fitted::<u32, i32>(INSIDE);
  let text_area = Area {
    origin: Point {
      x: area.origin.x.saturating_add(inset),
      ..area.origin
    },
    size: Size {
      width: area.size.width.saturating_sub(inset.saturating_mul(2)),
      ..area.size
    },
  };
  list::label(
    canvas,
    text_area,
    list::Label {
      title: &heading,
      detail,
    },
    &colors,
  )
}

fn page_shapes(
  writing: &OpenNote,
  wearing: &Wearing,
  appearance: Appearance,
  room: Size<u32>,
) -> Result<Vec<Shape>, Never> {
  let focus = match &writing.mode {
    PageMode::Diagrams(preview) => return diagram_shapes(preview, wearing, appearance, room),
    PageMode::Writing(focus) => *focus,
  };

  let Ok(paper) = appearance.ground(wearing);
  let Ok(ink) = appearance.ink(wearing);
  let Ok(ground) = background(room, paper);
  let Ok(chrome) = toolbar_background(room, wearing);
  let mut shapes = vec![ground, chrome];

  let Ok(rows) = rows_of(&writing.area, appearance, room);
  let Ok(layout) = layout(&writing.area, &rows, appearance, room);
  let Ok(lines) = editor_lines(&layout, &rows, appearance, room);
  let editor = area::View {
    area: &writing.area,
    lines: &lines,
    hint: PLACEHOLDER,
  };
  let Ok(()) = editor.paint(
    &mut shapes,
    area::Colors {
      text: ink,
      background: paper,
      caret: wearing.pink,
      placeholder: wearing.soft,
    },
    focus,
  );

  let Ok(count) = fitted::<_, u32>(layout.pages.len());

  match ::core::primitive::bool::then_some(count > 1, ()) {
    ::core::option::Option::Some(()) => {
      let folio = format!("{} of {count}", layout.page.saturating_add(1));
      let Ok(wide) = small_width(&folio);
      let across = room
        .width
        .saturating_sub(wide.min(room.width))
        .saturating_div(2);
      let foot = room
        .height
        .saturating_sub(READING_EDGE.saturating_div(2))
        .saturating_sub(SMALL);
      let Ok(number) = words(
        &folio,
        (across, foot),
        (SMALL, Weight::Plain),
        (MEASURING, ink),
      );

      shapes.push(number);
    }
    ::core::option::Option::None => {}
  }

  Ok(shapes)
}

fn diagram_shapes(
  preview: &Preview,
  wearing: &Wearing,
  appearance: Appearance,
  room: Size<u32>,
) -> Result<Vec<Shape>, Never> {
  let Ok(paper) = appearance.ground(wearing);
  let Ok(ink) = appearance.ink(wearing);
  let Ok(ground) = background(room, paper);
  let Ok(chrome) = toolbar_background(room, wearing);
  let mut shapes = vec![ground, chrome];
  let Ok(column) = appearance::column(room);
  let available = room.height.saturating_sub(HEADER.saturating_mul(2)).max(1);

  match &preview.image {
    Ok(pixels) => {
      let scale = (f64::from(column.width) / f64::from(pixels.width))
        .min(f64::from(available) / f64::from(pixels.height))
        .min(1.0);
      let Ok(width) = whole_u32(f64::from(pixels.width) * scale);
      let Ok(height) = whole_u32(f64::from(pixels.height) * scale);
      let Ok(x) = fitted::<u32, i32>(
        column
          .left
          .saturating_add(column.width.saturating_sub(width).saturating_div(2)),
      );
      let Ok(y) = fitted::<u32, i32>(
        HEADER.saturating_add(available.saturating_sub(height).saturating_div(2)),
      );
      let at = Point { x, y };
      let size = Size {
        width: width.max(1),
        height: height.max(1),
      };

      shapes.push(Shape::Panel(Panel {
        at,
        size,
        round: Round(0),
        fill: Oklch::WHITE,
        edge: Edge::None,
      }));
      let Ok(picture) = Picture::rectangular(at, size, pixels.clone());
      shapes.push(Shape::Picture(picture));
    }
    Err(fault) => {
      let said = match preview.sources.len() {
        0 => {
          "Add a fenced Mermaid block to the note to preview it here.".to_string()
        }
        1.. => fault.to_string(),
      };
      let Ok(message) = words(
        &said,
        (column.left, HEADER),
        (WORDS, Weight::Plain),
        (column.width, ink),
      );

      shapes.push(message);
    }
  }

  let Ok(count) = fitted::<_, u32>(preview.sources.len());

  match (count > 0 && room.height.saturating_sub(HEADER) >= HEADER).then_some(()) {
    ::core::option::Option::Some(()) => {
      let folio = format!("{} of {count}", preview.selected.saturating_add(1));
      let Ok(wide) = small_width(&folio);
      let across = room.width.saturating_sub(wide).saturating_div(2);
      let foot = room.height.saturating_sub(HEADER).saturating_add(
        strip::HEIGHT
          .unsigned_abs()
          .saturating_sub(SMALL)
          .saturating_div(2),
      );
      let Ok(number) = words(&folio, (across, foot), (SMALL, Weight::Plain), (wide, ink));

      shapes.push(number);
    }
    ::core::option::Option::None => {}
  }

  Ok(shapes)
}

fn toolbar_background(room: Size<u32>, wearing: &Wearing) -> Result<Shape, Never> {
  let Ok(fill) = theme::Surface::Window.color(wearing);
  background(
    Size {
      height: HEADER.min(room.height),
      ..room
    },
    fill,
  )
}
