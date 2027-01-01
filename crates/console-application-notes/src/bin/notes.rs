//! The notes, and the note open on them.
//!
//!     notes
//!     notes ~/Notes/Groceries.md
//!
//! New Note is in the toolbar. The notes are listed newest first, each with
//! how it begins under its title.
//! The d-pad walks it, A opens what it is standing on, Y offers to put a note
//! in the trash. Opening Notes resumes the note left open at its last caret.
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
//! Draw or F6 edits the Excalidraw block at the caret or the first in the note.
//! A first stroke adds a fenced block when the note has no drawing.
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

use console_core_arithmetic::{
  SignedChange, WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_iteration::reject::*;
#[path = "notes/navigation.rs"]
mod navigation;
use console_core_state_machine::SingleEffectMachine;
use navigation::{ListAction, ListInput, Mode, Navigation, Rows};
#[path = "notes/recovery.rs"]
mod recovery;
#[path = "notes/sketch.rs"]
mod sketch;

use console_core_excalidraw::Request;
use std::cmp::Ordering;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

use console_application_notes::diagrams::{self, DiagramError};
use console_application_notes::folder::{self, Destination, Leave, Note, OnDisk, Record};
use console_application_notes::pages;
use console_device_applications::service;
use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Presence, Takes,
};
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::read_text;
use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_fonts::{EM, LETTERS};
use console_core_geometry::{Containment, Point, Size};
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32, whole_u32};

use console_core_time::monotonic_time;
use console_input_keyboard_client::remote::{self, AutomaticAction};
use console_input_text::area::row_at;
use console_panel_user_interface::keys::{
  Driving, Meaning, NavigationEffect, NavigationInput, NavigationKeys,
};
use console_panel_user_interface::notes::{self, LocalNotes};
use console_panel_user_interface::page::ActionOutcome;
use console_panel_user_interface::reading::Style;
use console_panel_user_interface::reading::appearance::{self, Appearance, READING_EDGE};
use console_panel_user_interface::ui::canvas::{
  self, Area, AreaLayout, Canvas, Interaction, ROW_RADIUS, RowTone,
};
use console_panel_user_interface::ui::drawing::{self, DocumentKey, NoteKey};
use console_panel_user_interface::ui::field::{
  Editor, Row, TextArea, Typed, Way, area, clipboard, gesture, menu,
};
use console_panel_user_interface::ui::painting::Run;
use console_panel_user_interface::ui::shapes::{
  Edge, Font, Panel, Picture, Pixels, Round, Shape, Text, Weight,
};
use console_panel_user_interface::ui::surface::standing::{PointerEvent, SurfaceError};
use console_panel_user_interface::ui::surface::{
  Activation, KeyPress, PhysicalKeyPress, Surface,
};
use console_panel_user_interface::ui::{list, marks, strip, theme};
use console_panel_user_interface::window::{
  self, Document, Edits, Launch, Responder, Session, Update, background, logical_size, merge,
  point_of, session_path,
};
use console_operating_system_waiting::clock::SystemMonotonicClock;

type MenuPlacement = (Point<i32>, Size<u32>);

#[cfg(not(test))]
type NoteNotifications = console_notifications_client::LocalNotifications;
#[cfg(test)]
type NoteNotifications = console_notifications_client::saying::RecordedNotifications;

fn notify(
  delivery: &mut NoteNotifications,
  summary: &str,
  body: Option<&str>,
) -> Result<(), Never> {
  let notice = console_notifications_client::notify(
    console_notifications_client::Application(App::TITLE),
    summary,
    body,
  );
  console_notifications_client::saying::Effect::run(notice, delivery)
}

const NEW_NOTE: &str = "New Note";

const LAST_NOTE: notes::Note<'static> = notes::Note {
  program: "notes",
  called: "last-note",
};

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
enum NoteCommand {
  Close,
  NewNote,
  Back,
  ToggleDiagrams,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
  Note(NoteCommand),
  ToggleDrawing,
  Sketch(Request),
  Zoom(i32),
  Pan(Point<i32>),
  Step(i32),
}

struct List {
  folder: PathBuf,
  notes: Vec<Note>,
  navigation: Navigation,
}

#[derive(Clone, Copy)]
struct ListPosition {
  selected: u32,
  first: u32,
}

struct OpenNote {
  notifications: NoteNotifications,
  at: Option<PathBuf>,
  known: String,
  edits: Edits,
  area: TextArea,
  mode: PageMode,
  list_position: ListPosition,
}

enum PageMode {
  Writing(area::Focus),
  Diagrams(Preview),
  Drawing(sketch::Sketch),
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
      .within_limits_add_signed(by)
      .min(count.within_limits_subtract(1));

    match selected.cmp(&self.selected) {
      core::cmp::Ordering::Equal => Ok(Update::None),
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
        self.selected = selected;

        let Ok(()) = self.render();

        Ok(Update::Redraw)
      }
    }
  }
}

enum RenamedNote {
  Handled,
  Absent,
}

enum View {
  List(List),
  Page(Box<OpenNote>),
}

struct App {
  drafts: window::Recovery<recovery::Draft>,
  controls: drawing::Controls,
  folder: PathBuf,
  wearing: Wearing,
  appearance: Appearance,
  view: View,
  clipboard: clipboard::Clipboard,
  edit_menu: menu::Menu,
  selection: gesture::Gesture,
  keyboard: fn(AutomaticAction) -> Result<(), Never>,
}

fn main() -> ExitCode {
  let arguments: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = window::open::<App>(&arguments, InternalProgram::Notes, &COMMAND);
  code
}

enum Departure {
  Read,
  Back,
  Diagrams,
}

fn document(mode: &PageMode) -> Result<drawing::Document, Never> {
  match mode {
    PageMode::Drawing(sketch) => sketch.canvas().map(drawing::Document::Canvas),
    PageMode::Diagrams(_) => Ok(drawing::Document::Preview),
    PageMode::Writing(area::Focus::Reading) => Ok(drawing::Document::Reading),
    PageMode::Writing(area::Focus::Editing) => Ok(drawing::Document::Editing),
  }
}

fn page_departure(mode: &PageMode) -> Result<Departure, Never> {
  Ok(match mode {
    PageMode::Writing(area::Focus::Editing) => Departure::Read,
    PageMode::Writing(area::Focus::Reading) => Departure::Back,
    PageMode::Drawing(_) | PageMode::Diagrams(_) => Departure::Diagrams,
  })
}

struct PagePress<'a> {
  press: KeyPress,
  way: Option<Way>,
  rows: &'a [Row],
  appearance: Appearance,
  room: Size<u32>,
}

fn typed_rows(writing: &mut OpenNote, page: PagePress<'_>) -> Result<Typed, Never> {
  match page.way {
    Some(way) => {
      let Ok(by) = a_page(&writing.area, page.rows, page.appearance, page.room);

      writing.area.stepped(page.rows, way, by)
    }
    None => writing.area.typed_press(page.press, page.rows),
  }
}

fn drawn_pointer(
  drawing: &sketch::Sketch,
  event: PointerEvent,
  room: Size<u32>,
) -> Result<Option<Control>, Never> {
  let Ok(gesture) = gesture_control(&event);

  match gesture {
    Some(control) => Ok(Some(control)),
    None => {
      let Ok(input) = drawing.pointer(event, room);

      Ok(input.map(Control::Sketch))
    }
  }
}

fn gesture_control(event: &PointerEvent) -> Result<Option<Control>, Never> {
  match event {
    PointerEvent::Pinched { by } => {
      let Ok(step) = toward_zero_i32((by - 1.0) * 100.0);

      Ok(Some(Control::Zoom(step)))
    }
    PointerEvent::Scrolled { by } => {
      let Ok(y) = toward_zero_i32(-by);

      Ok(Some(Control::Pan(Point { x: 0, y })))
    }
    PointerEvent::Down { .. }
    | PointerEvent::Moved { .. }
    | PointerEvent::Up
    | PointerEvent::Left
    | PointerEvent::Cancelled => Ok(None),
  }
}

impl Document for App {
  const TITLE: &'static str = "Notes";
  type Snapshot = recovery::Draft;

  fn recovery(&mut self) -> &mut window::Recovery<Self::Snapshot> {
    &mut self.drafts
  }

  fn snapshot(&self) -> Result<Option<Self::Snapshot>, Never> {
    match &self.view {
      View::Page(note) => match note.edits {
        Edits::Unsaved => note.draft(&self.folder).map(Some),
        Edits::Saved => Ok(None),
      },
      View::List(_) => Ok(None),
    }
  }

  fn start(launch: Launch) -> Result<Self, Never> {
    let Ok(appearance) = Appearance::current();
    let folder = launch.home.join(folder::FOLDER);
    let Ok(list) = List::of(&folder, None);
    let Ok(name) = InternalProgram::Notes.name();
    let Ok(controls) = drawing::Controls::for_application(name);
    let Ok(drafts) = window::Recovery::open();
    let mut app = App {
      drafts,
      controls,
      folder,
      wearing: launch.wearing,
      appearance,
      view: View::List(list),
      clipboard: clipboard::Clipboard::default(),
      edit_menu: menu::Menu::default(),
      selection: gesture::Gesture::default(),
      keyboard: |action| remote::LocalKeyboard::run(remote::apply_automatic(action)),
    };

    let Ok(()) = app.cold_start(&launch.line);

    Ok(app)
  }

  fn clipboard(&self) -> Result<&clipboard::Clipboard, Never> {
    Ok(&self.clipboard)
  }

  fn position(&self) -> Result<Vec<String>, Never> {
    let Ok(location) = self.location();
    Ok(match location {
      Some(arguments) => arguments,
      None => Vec::new(),
    })
  }

  fn drive(&mut self, surface: &mut Surface, session: &mut Session) -> Result<(), SurfaceError> {
    let drive = window::drive(
      self,
      session,
      None,
      |editor, drawing, update| match update {
        Update::Redraw => draw(editor, drawing),
        Update::None | Update::Exit => Ok(()),
      },
      |editor, drawing, room, input| {
        let Ok(context) = editor.context_presses(drawing, room);
        let Ok(with_context) = merge(input, context);
        let Ok(focus) = drawing.keyboard_focus();
        let Ok(pasted) = editor.clipboard_replied(focus);

        merge(with_context, pasted)
      },
    );
    console_operating_system::Effect::run(drive, surface)
  }

  fn edits(&self) -> Result<Edits, Never> {
    Ok(match &self.view {
      View::List(_) => Edits::Saved,
      View::Page(note) => note.edits,
    })
  }

  fn finish(&mut self) -> Result<(), Never> {
    let Ok(position) = self.finish_position();
    LocalNotes::run(notes::remember(LAST_NOTE, &position))
  }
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

impl App {
  fn context_presses(&mut self, surface: &mut Surface, room: Size<u32>) -> Result<Update, Never> {
    let Ok(presses) = surface.context_presses();
    let at = match presses.last().copied() {
      Some(at) => at,
      None => return Ok(Update::None),
    };
    let Ok(point) = point_of(at);
    let Ok(()) = self.selection.cancel();
    let Ok(()) = self.clipboard.cancel();
    let Ok(top) = fitted::<_, i32>(HEADER);
    let Ok(bottom) = fitted::<_, i32>(room.height.within_limits_subtract(HEADER));
    let body = Body::from((top..bottom).contains(&point.y));

    let Ok(opened) = self.context_menu(point, body, room);

    match opened {
      Some(update) => Ok(update),
      None => {
        let Ok(()) = self.edit_menu.close();

        Ok(Update::Redraw)
      }
    }
  }

  fn context_menu(
    &mut self,
    point: Point<i32>,
    body: Body,
    room: Size<u32>,
  ) -> Result<Option<Update>, Never> {
    match (&mut self.view, body) {
      (View::Page(note), Body::Inside) => match note.mode {
        PageMode::Writing(_) => {
          let Ok(()) = note.focus(area::Focus::Editing);
          let Ok(()) = self.edit_menu.open(point, room);

          Ok(Some(Update::Redraw))
        }
        PageMode::Drawing(_) | PageMode::Diagrams(_) => Ok(None),
      },
      (View::List(_), _) | (_, Body::Outside) => Ok(None),
    }
  }

  fn editor_menu_place(&self, room: Size<u32>) -> Result<Option<MenuPlacement>, Never> {
    Ok(match &self.view {
      View::Page(note) => match &note.mode {
        PageMode::Writing(area::Focus::Editing) => {
          let Ok(top) = fitted::<_, i32>(HEADER);
          Some((Point { x: 0, y: top }, room))
        }
        PageMode::Writing(area::Focus::Reading)
        | PageMode::Drawing(_)
        | PageMode::Diagrams(_) => None,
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
      KeyboardFocus::Elsewhere => self.clipboard_left(),
      KeyboardFocus::Here => self.clipboard_here(),
    }
  }

  fn clipboard_left(&mut self) -> Result<Update, Never> {
    let Ok(()) = self.clipboard.cancel();
    let Ok(open) = self.edit_menu.is_open();
    let Ok(()) = self.edit_menu.close();
    let Ok(_stale) = self.clipboard.receive();

    Ok(open.map_or(Update::None, |_| Update::Redraw))
  }

  fn clipboard_here(&mut self) -> Result<Update, Never> {
    let Ok(reply) = self.clipboard.receive();

    match (&mut self.view, reply) {
      (View::Page(note), Some(change)) => paste_change(note, change, &self.folder),
      _ => Ok(Update::None),
    }
  }

  fn screen(&self) -> Result<Screen, Never> {
    Ok(match self.view {
      View::List(_) => Screen::List,
      View::Page(_) => Screen::Page,
    })
  }

  fn list_key(&mut self, press: PhysicalKeyPress, room: Size<u32>) -> Result<Update, Never> {
    let Ok(input) = NavigationInput::configured(&self.controls.navigation, press, Driving::Panel);
    let Ok(turn) =
      NavigationKeys::handle(console_panel_user_interface::keys::Navigation::Ready, input);
    let meant = match turn.effect {
      Some(NavigationEffect::Apply(meaning)) => meaning,
      Some(NavigationEffect::Tab(_)) | None => return Ok(Update::None),
    };

    self.on_list(room, |list, shown| {
      list.advance(ListInput::Key(meant), shown)
    })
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
      | PointerEvent::Cancelled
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
    let Ok(()) = self.restore_operands(line, operands.first(), draft, caret);

    self.restore_position(caret, line)
  }

  fn restore_operands(
    &mut self,
    line: &CommandLine<NoSubcommand>,
    first: Option<&String>,
    draft: Presence,
    caret: Option<u32>,
  ) -> Result<(), Never> {
    match (first, draft) {
      (Some(path), _) => {
        let Ok(renamed) = session_argument::<PathBuf>(line, AFTER_RENAME);
        self.restore_path(PathBuf::from(path), renamed, caret)
      }
      (None, Presence::Present) => {
        let Ok(_opened) = self.open(None);

        Ok(())
      }
      (None, Presence::Absent) => self.restore_list(line),
    }
  }

  fn restore_list(&mut self, line: &CommandLine<NoSubcommand>) -> Result<(), Never> {
    let Ok(selected) = session_argument::<PathBuf>(line, SELECTED);

    match selected {
      Some(path) => {
        let Ok(list) = List::of(&self.folder, Some(&path));
        self.view = View::List(list);

        Ok(())
      }
      None => {
        let Ok(saved) = LocalNotes::run(notes::read(LAST_NOTE));

        self.resume_note(saved.as_deref())
      }
    }
  }

  fn restore_position(
    &mut self,
    caret: Option<u32>,
    line: &CommandLine<NoSubcommand>,
  ) -> Result<(), Never> {
    let Ok(()) = self.place_saved_caret(caret);
    let Ok(diagram) = session_argument::<u32>(line, DIAGRAM);

    match diagram {
      Some(position) => self.show_diagram(position),
      None => Ok(()),
    }
  }

  fn place_saved_caret(&mut self, caret: Option<u32>) -> Result<(), Never> {
    let page = match &mut self.view {
      View::Page(page) => page,
      View::List(_) => return Ok(()),
    };

    place_caret_arg(page, caret)
  }

  fn show_diagram(&mut self, position: u32) -> Result<(), Never> {
    let page = match &mut self.view {
      View::Page(page) => page,
      View::List(_) => return Ok(()),
    };
    let Ok(request) = page.toggle_diagrams();
    let Ok(()) = (self.keyboard)(request);

    apply_diagram(page, position)
  }

  fn resume_note(&mut self, saved: Option<&str>) -> Result<(), Never> {
    let Ok(parsed) = parsed_resume(saved);

    match parsed {
      Some((caret, name)) => self.reopen_named(caret, name),
      None => Ok(()),
    }
  }

  fn reopen_named(&mut self, caret: u32, name: &str) -> Result<(), Never> {
    let list = match &self.view {
      View::List(list) => list,
      View::Page(_) => return Ok(()),
    };
    let at = list
      .notes
      .iter()
      .find(|note| note.path.file_name().and_then(|leaf| leaf.to_str()) == Some(name));

    match at {
      Some(note) => self.reopen_found(note.path.clone(), caret),
      None => Ok(()),
    }
  }

  fn reopen_found(&mut self, path: PathBuf, caret: u32) -> Result<(), Never> {
    let Ok(()) = self.restore_path(path, None, Some(caret));

    match &mut self.view {
      View::Page(page) => {
        let Ok(_moved) = page.area.placed(caret);

        Ok(())
      }
      View::List(_) => Ok(()),
    }
  }

  fn finish_position(&mut self) -> Result<String, Never> {
    let caret = match &self.view {
      View::List(_) => return Ok(String::new()),
      View::Page(page) => {
        let Ok(caret) = page.area.caret();
        caret
      }
    };
    let Ok(left) = self.leave_page();
    let name = left
      .as_deref()
      .reject(|path| path.parent() != Some(self.folder.as_path()))
      .and_then(Path::file_name)
      .and_then(|leaf| leaf.to_str());

    Ok(match name {
      Some(leaf) => format!("{caret}\n{leaf}"),
      None => String::new(),
    })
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
    let Ok(tried) = self.try_renamed(fault.kind(), renamed);

    match tried {
      RenamedNote::Handled => Ok(()),
      RenamedNote::Absent => self.missing_note(at, &fault, caret),
    }
  }

  fn try_renamed(
    &mut self,
    kind: io::ErrorKind,
    renamed: Option<PathBuf>,
  ) -> Result<RenamedNote, Never> {
    match (kind, renamed) {
      (io::ErrorKind::NotFound, Some(candidate)) => self.restore_renamed(candidate),
      (_, None) | (_, Some(_)) => Ok(RenamedNote::Absent),
    }
  }

  fn missing_note(
    &mut self,
    at: PathBuf,
    fault: &std::io::Error,
    caret: Option<u32>,
  ) -> Result<(), Never> {
    match (fault.kind(), caret) {
      (io::ErrorKind::NotFound, None) => self.show_note(Some(at), String::new()),
      (io::ErrorKind::NotFound | io::ErrorKind::IsADirectory, Some(_)) => Ok(()),
      (_, None) | (_, Some(_)) => report_open_error(&at, fault),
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
      (std::cmp::Ordering::Equal, _) | (_, std::cmp::Ordering::Equal) => Ok(RenamedNote::Absent),
      (_, _) => {
        let Ok(()) = report_open_error(&candidate, &fault);

        Ok(RenamedNote::Handled)
      }
    }
  }

  fn location(&self) -> Result<Option<Vec<String>>, Never> {
    match &self.view {
      View::List(list) => list_location(list),
      View::Page(page) => self.page_location(page),
    }
  }

  fn page_location(&self, page: &OpenNote) -> Result<Option<Vec<String>>, Never> {
    let Ok(caret) = page.area.caret();
    let mut arguments = vec![CARET_AT.spelling.to_owned(), caret.to_string()];
    let Ok(kept) = note_path(page);

    match kept {
      NotePath::Draft => {
        arguments.push(DRAFT.spelling.to_owned());

        diagram_argument(page, arguments)
      }
      NotePath::Missing => Ok(None),
      NotePath::Original(at) => {
        arguments.insert(0, at);
        diagram_argument(page, arguments)
      }
      NotePath::At { at, title } => {
        let Ok(rename) = self.rename_for_session(&title, Path::new(&at));
        let Ok(()) = remember_rename(&mut arguments, at, rename);

        diagram_argument(page, arguments)
      }
    }
  }

  fn rename_for_session(&self, title: &str, current: &Path) -> Result<Option<String>, Never> {
    let Ok(renamed) = folder::path(&self.folder, title);

    match renamed.as_path().cmp(current) {
      Ordering::Equal => return Ok(None),
      Ordering::Less | Ordering::Greater => {}
    }

    match LocalFiles::run(folder::rename_hint(&renamed)) {
      Ok(hint) => Ok(hint.map(str::to_owned)),
      Err(fault) => {
        console_core_logging::warn!("notes: checking {}: {fault}", renamed.display());
        Ok(None)
      }
    }
  }

  fn open(&mut self, at: Option<PathBuf>) -> Result<Update, Never> {
    let Ok(file) = read_opened(at.as_deref());

    match file {
      Opened::File(file_2) => {
        let Ok(()) = self.show_note(at, file_2);

        Ok(Update::Redraw)
      }
      Opened::Failed => Ok(Update::Redraw),
    }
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
      View::List(list) => list.navigation.position,
      View::Page(note) => note.list_position,
    };
    self.view = View::Page(Box::new(OpenNote {
      notifications: NoteNotifications::default(),
      at,
      known,
      edits: Edits::Saved,
      area,
      mode: PageMode::Writing(area::Focus::Editing),
      list_position,
    }));

    (self.keyboard)(AutomaticAction::Open)
  }

  fn edit(&mut self, effect: menu::Effect) -> Result<Update, Never> {
    match &mut self.view {
      View::Page(note) => match note.mode {
        PageMode::Writing(area::Focus::Editing) => {
          let Ok(typed) = Editor::Area(&mut note.area).perform(effect, &mut self.clipboard);
          let Ok(update) = note.edited(typed, &self.folder);
          merge(update, Update::Redraw)
        }
        PageMode::Writing(area::Focus::Reading)
        | PageMode::Drawing(_)
        | PageMode::Diagrams(_) => Ok(Update::Redraw),
      },
      View::List(_) => Ok(Update::Redraw),
    }
  }

  fn page_key(&mut self, physical: PhysicalKeyPress, room: Size<u32>) -> Result<Update, Never> {
    let Ok(()) = self.selection.cancel();
    let Ok(place) = match &self.view {
      View::Page(page) => document(&page.mode),
      View::List(_) => return Ok(Update::None),
    };
    let Ok(key) = self.controls.document(physical, place);
    self.apply_document(key, physical.translated, room)
  }

  fn apply_document(
    &mut self,
    key: DocumentKey,
    press: KeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    match key {
      DocumentKey::ToggleDrawing => self.control(Control::ToggleDrawing),
      DocumentKey::Draw(action) => self.drawing_key(action),
      DocumentKey::Ignore => Ok(Update::None),
      DocumentKey::Note(note) => self.note_key(press, note, room),
    }
  }

  fn drawing_key(&mut self, action: drawing::Action) -> Result<Update, Never> {
    let control = match action {
      drawing::Action::Edit(request) => Control::Sketch(request),
      drawing::Action::Zoom(step) => Control::Zoom(step),
      drawing::Action::Pan(point) => Control::Pan(point),
      drawing::Action::Leave => Control::ToggleDrawing,
    };
    self.control(control)
  }

  fn note_key(
    &mut self,
    press: KeyPress,
    key: NoteKey,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    let Ok(place) = self.editor_menu_place(room);
    let Ok(command) = self.edit_menu.focused_key(press, place);

    match command {
      Some(effect) => self.edit(effect),
      None => {
        let Ok(()) = self.clipboard.cancel();
        self.after_menu(press, key, room)
      }
    }
  }

  fn after_menu(
    &mut self,
    press: KeyPress,
    key: NoteKey,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    match key {
      NoteKey::Diagrams => self.control(Control::Note(NoteCommand::ToggleDiagrams)),
      NoteKey::Cancel => self.leave_editor(),
      NoteKey::Step(by) => self.control(Control::Step(by)),
      NoteKey::Edit => self.begin_editing(),
      NoteKey::Type(way) => self.type_press(press, way, room),
    }
  }

  fn leave_editor(&mut self) -> Result<Update, Never> {
    let Ok(step) = self.departure();

    match step {
      Departure::Read => self.stop_editing(),
      Departure::Back => self.control(Control::Note(NoteCommand::Back)),
      Departure::Diagrams => self.control(Control::Note(NoteCommand::ToggleDiagrams)),
    }
  }

  fn departure(&self) -> Result<Departure, Never> {
    match &self.view {
      View::Page(writing) => page_departure(&writing.mode),
      View::List(_) => Ok(Departure::Back),
    }
  }

  fn stop_editing(&mut self) -> Result<Update, Never> {
    match &mut self.view {
      View::Page(writing) => {
        let Ok(()) = writing.focus(area::Focus::Reading);
        let Ok(()) = self.clipboard.cancel();
        let Ok(()) = self.selection.cancel();
        let Ok(()) = (self.keyboard)(AutomaticAction::Close);

        Ok(Update::Redraw)
      }
      View::List(_) => Ok(Update::None),
    }
  }

  fn begin_editing(&mut self) -> Result<Update, Never> {
    match &mut self.view {
      View::Page(writing) => {
        let Ok(()) = writing.focus(area::Focus::Editing);
        let Ok(()) = (self.keyboard)(AutomaticAction::Open);

        Ok(Update::Redraw)
      }
      View::List(_) => Ok(Update::None),
    }
  }

  fn type_press(
    &mut self,
    press: KeyPress,
    way: Option<Way>,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    let appearance = self.appearance;
    let writing = match &mut self.view {
      View::Page(writing) => writing,
      View::List(_) => return Ok(Update::None),
    };
    let Ok(rows) = rows_of(&writing.area, appearance, room);
    let Ok(typed) = typed_rows(
      writing,
      PagePress {
        press,
        way,
        rows: &rows,
        appearance,
        room,
      },
    );

    writing.edited(typed, &self.folder)
  }

  fn drawing_action(
    &self,
    drawing: &sketch::Sketch,
    event: PointerEvent,
    room: Size<u32>,
  ) -> Result<Option<Control>, Never> {
    let Ok(pressed) = self.pressed_control(&event, room);

    match pressed {
      Some(control) => Ok(Some(control)),
      None => drawn_pointer(drawing, event, room),
    }
  }

  fn pressed_control(
    &self,
    event: &PointerEvent,
    room: Size<u32>,
  ) -> Result<Option<Control>, Never> {
    match event {
      PointerEvent::Down { at } => self.control_at(*at, room),
      PointerEvent::Moved { .. }
      | PointerEvent::Up
      | PointerEvent::Left
      | PointerEvent::Cancelled
      | PointerEvent::Pinched { .. }
      | PointerEvent::Scrolled { .. } => Ok(None),
    }
  }

  fn page_pointer(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never> {
    let Ok(drawn) = self.pointer_drawing(event, room);

    match drawn {
      Some(update) => Ok(update),
      None => self.pointer_rest(event, room),
    }
  }

  fn pointer_drawing(
    &mut self,
    event: PointerEvent,
    room: Size<u32>,
  ) -> Result<Option<Update>, Never> {
    let Ok(press) = self.drawing_press(event, room);

    match press {
      DrawingPress::Act(control) => {
        let Ok(update) = self.control(control);

        Ok(Some(update))
      }
      DrawingPress::Idle => Ok(Some(Update::None)),
      DrawingPress::Elsewhere => Ok(None),
    }
  }

  fn drawing_press(&self, event: PointerEvent, room: Size<u32>) -> Result<DrawingPress, Never> {
    match &self.view {
      View::Page(note) => match &note.mode {
        PageMode::Drawing(drawing) => {
          let Ok(action) = self.drawing_action(drawing, event, room);

          acted(action)
        }
        PageMode::Writing(_) | PageMode::Diagrams(_) => Ok(DrawingPress::Elsewhere),
      },
      View::List(_) => Ok(DrawingPress::Elsewhere),
    }
  }

  fn pointer_rest(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never> {
    match event {
      PointerEvent::Moved { at } => self.drag_text(at, room),
      PointerEvent::Up => self.release_pointer(room),
      PointerEvent::Cancelled | PointerEvent::Left => {
        let Ok(()) = self.selection.cancel();

        Ok(Update::None)
      }
      PointerEvent::Down { .. }
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. } => self.pointer_down(event, room),
    }
  }

  fn release_pointer(&mut self, room: Size<u32>) -> Result<Update, Never> {
    let Ok(when) = SystemMonotonicClock::run(monotonic_time());
    let Ok(held) = self.selection.released(when);

    match held {
      Some(point) => {
        let Ok(()) = self.edit_menu.open(point, room);

        Ok(Update::Redraw)
      }
      None => Ok(Update::None),
    }
  }

  fn pointer_down(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never> {
    let Ok(scrolled) = self.scroll_preview(&event);

    match scrolled {
      Some(update) => Ok(update),
      None => self.press_page(event, room),
    }
  }

  fn scroll_preview(&mut self, event: &PointerEvent) -> Result<Option<Update>, Never> {
    match (&mut self.view, event) {
      (View::Page(writing), PointerEvent::Scrolled { by }) => {
        let Ok(step) = toward_zero_i32(by.signum());

        preview_scroll(writing, step)
      }
      _ => Ok(None),
    }
  }

  fn press_page(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never> {
    let at = match event {
      PointerEvent::Down { at } => at,
      PointerEvent::Moved { .. }
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. }
      | PointerEvent::Up
      | PointerEvent::Cancelled
      | PointerEvent::Left => return Ok(Update::None),
    };
    let Ok(at_2) = point_of(at);
    let Ok(menu) = self.edit_menu.click(at_2);

    match menu {
      Some(effect) => self.edit(effect),
      None => self.press_body(at, at_2, room),
    }
  }

  fn press_body(
    &mut self,
    at: (f64, f64),
    at_2: Point<i32>,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    let Ok(()) = self.clipboard.cancel();
    let Ok(action) = self.control_at(at, room);

    match action {
      Some(control) => {
        let Ok(()) = self.selection.cancel();

        self.control(control)
      }
      None => self.place_caret(at, at_2, room),
    }
  }

  fn place_caret(
    &mut self,
    at: (f64, f64),
    at_2: Point<i32>,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    match at.1.partial_cmp(&f64::from(HEADER)) {
      Some(core::cmp::Ordering::Less) => Ok(Update::None),
      Some(core::cmp::Ordering::Equal) | Some(core::cmp::Ordering::Greater) | None => {
        self.caret_in_note(at_2, room)
      }
    }
  }

  fn caret_in_note(&mut self, at_2: Point<i32>, room: Size<u32>) -> Result<Update, Never> {
    let appearance = self.appearance;
    let writing = match &mut self.view {
      View::Page(writing) => writing,
      View::List(_) => return Ok(Update::None),
    };

    match &mut writing.mode {
      PageMode::Drawing(_) | PageMode::Diagrams(_) => return Ok(Update::None),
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
    let in_footer = (at.1 >= f64::from(room.height.within_limits_subtract(HEADER))).then_some(());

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
      Control::Note(command) => self.note_command(command),
      Control::Sketch(request) => self.sketch_control(request),
      Control::Zoom(_) | Control::Pan(_) => self.navigate_control(action),
      Control::ToggleDrawing => self.toggle_drawing(),
      Control::Step(by) => self.step_control(by),
    }
  }

  fn note_command(&mut self, command: NoteCommand) -> Result<Update, Never> {
    match command {
      NoteCommand::Close => Ok(Update::Exit),
      NoteCommand::NewNote => self.open(None),
      NoteCommand::Back => self.back(),
      NoteCommand::ToggleDiagrams => self.toggle_diagrams(),
    }
  }

  fn sketch_control(&mut self, request: Request) -> Result<Update, Never> {
    let Ok(ran) = self.run_sketch(request);

    match ran {
      Some((before, after, update)) => {
        let Ok(()) = self.keyboard_for(before, after);

        Ok(update)
      }
      None => Ok(Update::None),
    }
  }

  fn run_sketch(
    &mut self,
    request: Request,
  ) -> Result<Option<(Option<()>, Option<()>, Update)>, Never> {
    let page = match &mut self.view {
      View::Page(page) => page,
      View::List(_) => return Ok(None),
    };
    let Ok(before) = page.label();
    let Ok(()) = finish_tool(page, before, &request, &self.folder);
    let Ok(update) = page.sketch_request(request, &self.folder);
    let Ok(after) = page.label();

    Ok(Some((before, after, update)))
  }

  fn keyboard_for(&mut self, before: Option<()>, after: Option<()>) -> Result<(), Never> {
    match (before, after) {
      (None, Some(())) => (self.keyboard)(AutomaticAction::Open),
      (Some(()), None) => (self.keyboard)(AutomaticAction::Close),
      (None, None) | (Some(()), Some(())) => Ok(()),
    }
  }

  fn navigate_control(&mut self, action: Control) -> Result<Update, Never> {
    match &mut self.view {
      View::Page(page) => page.navigate(action),
      View::List(_) => Ok(Update::None),
    }
  }

  fn step_control(&mut self, by: i32) -> Result<Update, Never> {
    match &mut self.view {
      View::Page(writing) => step_preview(writing, by),
      View::List(_) => Ok(Update::None),
    }
  }

  fn toggle_drawing(&mut self) -> Result<Update, Never> {
    let page = match &mut self.view {
      View::Page(page) => page,
      View::List(_) => return Ok(Update::None),
    };
    let Ok(()) = self.selection.cancel();
    let Ok(()) = self.clipboard.cancel();
    let Ok(()) = self.edit_menu.close();
    let Ok(_) = page.sketch_request(Request::Finish, &self.folder);
    let Ok(action) = page.toggle_drawing();
    let Ok(()) = (self.keyboard)(action);
    Ok(Update::Redraw)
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

    self.return_to_list(position)
  }

  fn return_to_list(&mut self, position: ListPosition) -> Result<Update, Never> {
    let Ok(edits) = self.edits();
    let Ok(answer) = edits.confirm_close();

    match answer {
      ActionOutcome::Stay => Ok(Update::Redraw),
      ActionOutcome::Close => match self.drafts.discard() {
        Ok(()) => self.show_list(position),
        Err(fault) => {
          let Ok(()) = recovery::report("Could not discard recovery copy", &fault);
          Ok(Update::Redraw)
        }
      },
    }
  }

  fn show_list(&mut self, position: ListPosition) -> Result<Update, Never> {
    let Ok(left) = self.leave_page();
    let Ok(mut list) = List::of(&self.folder, left.as_deref());
    let Ok(last) = list.last();

    let Ok(()) = list.navigation.restore(position, last);
    self.view = View::List(list);

    Ok(Update::Redraw)
  }

  fn leave_page(&mut self) -> Result<Option<PathBuf>, Never> {
    let Ok(()) = self.dismiss_keyboard();
    let Ok(held) = self.held_path();

    match held {
      Held::Absent => Ok(None),
      Held::Unsaved(at) => Ok(at),
      Held::Saved { at, known } => self.rename_left(at, known),
    }
  }

  fn dismiss_keyboard(&mut self) -> Result<(), Never> {
    let Ok(keys) = self.editor_keys();

    match keys {
      Keys::Close => (self.keyboard)(AutomaticAction::Close),
      Keys::Stay => Ok(()),
    }
  }

  fn editor_keys(&self) -> Result<Keys, Never> {
    match &self.view {
      View::Page(writing) => editor_keys_for(&writing.mode),
      View::List(_) => Ok(Keys::Stay),
    }
  }

  fn held_path(&self) -> Result<Held, Never> {
    let writing = match &self.view {
      View::Page(writing) => writing,
      View::List(_) => return Ok(Held::Absent),
    };

    saved_path(writing)
  }

  fn rename_left(&self, at: PathBuf, known: String) -> Result<Option<PathBuf>, Never> {
    let Ok(text) = self.page_text();

    match text {
      Some(text_2) => applied_leave(&self.folder, at, known, text_2),
      None => Ok(Some(at)),
    }
  }

  fn page_text(&self) -> Result<Option<&str>, Never> {
    let writing = match &self.view {
      View::Page(writing) => writing,
      View::List(_) => return Ok(None),
    };
    let Ok(text) = writing.area.text();

    Ok(Some(text))
  }
}

enum Held {
  Absent,
  Unsaved(Option<PathBuf>),
  Saved { at: PathBuf, known: String },
}

enum Keys {
  Close,
  Stay,
}

fn place_caret_arg(page: &mut OpenNote, caret: Option<u32>) -> Result<(), Never> {
  match caret {
    Some(position) => {
      let Ok(_moved) = page.area.placed(position);

      Ok(())
    }
    None => Ok(()),
  }
}

fn apply_diagram(page: &mut OpenNote, position: u32) -> Result<(), Never> {
  match &mut page.mode {
    PageMode::Diagrams(preview) => {
      let Ok(count) = fitted::<_, u32>(preview.sources.len());
      preview.selected = position.min(count.within_limits_subtract(1));
      let Ok(()) = preview.render();

      Ok(())
    }
    PageMode::Writing(_) | PageMode::Drawing(_) => Ok(()),
  }
}

fn parsed_resume(saved: Option<&str>) -> Result<Option<(u32, &str)>, Never> {
  match saved.and_then(|position| position.split_once('\n')) {
    Some(position) => parse_caret(position),
    None => Ok(None),
  }
}

fn parse_caret<'a>((at, name): (&str, &'a str)) -> Result<Option<(u32, &'a str)>, Never> {
  match at.parse::<u32>() {
    Ok(caret) => Ok(Some((caret, name))),
    Err(fault) => {
      console_core_logging::debug!("notes: restoring the caret: {fault}");

      Ok(None)
    }
  }
}

fn list_location(list: &List) -> Result<Option<Vec<String>>, Never> {
  let Ok(note) = list.note(list.navigation.position.selected);

  match note {
    Some(selected) => {
      let Ok(path) = session_path(&selected.path);

      Ok(path.map(|selected_path| vec![SELECTED.spelling.to_owned(), selected_path]))
    }
    None => Ok(None),
  }
}

enum NotePath {
  Original(String),
  Draft,
  Missing,
  At { at: String, title: String },
}

fn note_path(page: &OpenNote) -> Result<NotePath, Never> {
  match &page.at {
    Some(path) => path_note(page, path),
    None => Ok(NotePath::Draft),
  }
}

fn path_note(page: &OpenNote, path: &Path) -> Result<NotePath, Never> {
  let Ok(absolute) = session_path(path);
  let at = match absolute {
    Some(at) => at,
    None => return Ok(NotePath::Missing),
  };
  let title = match page.edits {
    Edits::Saved => {
      let Ok(text) = page.area.text();
      let Ok(title) = folder::title(text);
      title
    }
    Edits::Unsaved => return Ok(NotePath::Original(at)),
  };

  Ok(NotePath::At { at, title })
}

fn remember_rename(
  arguments: &mut Vec<String>,
  at: String,
  rename: Option<String>,
) -> Result<(), Never> {
  match rename {
    Some(candidate) => arguments.extend([AFTER_RENAME.spelling.to_owned(), candidate]),
    None => {}
  }

  arguments.insert(0, at);

  Ok(())
}

fn diagram_argument(
  page: &OpenNote,
  mut arguments: Vec<String>,
) -> Result<Option<Vec<String>>, Never> {
  match &page.mode {
    PageMode::Diagrams(preview) => {
      arguments.extend([DIAGRAM.spelling.to_owned(), preview.selected.to_string()]);
    }
    PageMode::Writing(_) | PageMode::Drawing(_) => {}
  }

  Ok(Some(arguments))
}

enum Opened {
  File(String),
  Failed,
}

fn read_opened(at: Option<&Path>) -> Result<Opened, Never> {
  match at {
    Some(path) => read_note_file(path),
    None => Ok(Opened::File(String::new())),
  }
}

fn read_note_file(path: &Path) -> Result<Opened, Never> {
  match LocalFiles::run(read_text(path)) {
    Ok(file) => Ok(Opened::File(file)),
    Err(fault) => opened_missing(path, fault),
  }
}

fn opened_missing(path: &Path, fault: std::io::Error) -> Result<Opened, Never> {
  match fault.kind().cmp(&io::ErrorKind::NotFound) {
    core::cmp::Ordering::Equal => Ok(Opened::File(String::new())),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
      let Ok(()) = report_open_error(path, &fault);

      Ok(Opened::Failed)
    }
  }
}

enum Body {
  Inside,
  Outside,
}

impl From<bool> for Body {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

fn paste_change(
  note: &mut OpenNote,
  change: clipboard::Change,
  folder: &Path,
) -> Result<Update, Never> {
  match note.mode {
    PageMode::Writing(area::Focus::Editing) => {
      let Ok(typed) = Editor::Area(&mut note.area).change(change);

      note.edited(typed, folder)
    }
    PageMode::Writing(area::Focus::Reading) | PageMode::Drawing(_) | PageMode::Diagrams(_) => {
      Ok(Update::None)
    }
  }
}

enum DrawingPress {
  Act(Control),
  Idle,
  Elsewhere,
}

fn acted(action: Option<Control>) -> Result<DrawingPress, Never> {
  Ok(match action {
    Some(control) => DrawingPress::Act(control),
    None => DrawingPress::Idle,
  })
}

fn preview_scroll(writing: &mut OpenNote, step: i32) -> Result<Option<Update>, Never> {
  match &mut writing.mode {
    PageMode::Diagrams(preview) => {
      let Ok(update) = preview.step(step);

      Ok(Some(update))
    }
    PageMode::Writing(_) | PageMode::Drawing(_) => Ok(None),
  }
}

fn finish_tool(
  page: &mut OpenNote,
  before: Option<()>,
  request: &Request,
  folder: &Path,
) -> Result<(), Never> {
  match (before, request) {
    (Some(()), Request::Choose(_)) => {
      let Ok(_) = page.sketch_request(Request::Finish, folder);

      Ok(())
    }
    (None, _) | (Some(()), _) => Ok(()),
  }
}

fn step_preview(writing: &mut OpenNote, by: i32) -> Result<Update, Never> {
  match &mut writing.mode {
    PageMode::Diagrams(preview) => preview.step(by),
    PageMode::Writing(_) | PageMode::Drawing(_) => Ok(Update::None),
  }
}

fn editor_keys_for(mode: &PageMode) -> Result<Keys, Never> {
  Ok(match mode {
    PageMode::Writing(area::Focus::Editing) => Keys::Close,
    PageMode::Writing(area::Focus::Reading) | PageMode::Drawing(_) | PageMode::Diagrams(_) => {
      Keys::Stay
    }
  })
}

fn saved_path(writing: &OpenNote) -> Result<Held, Never> {
  match writing.edits {
    Edits::Unsaved => Ok(Held::Unsaved(writing.at.clone())),
    Edits::Saved => named_path(writing),
  }
}

fn named_path(writing: &OpenNote) -> Result<Held, Never> {
  Ok(match &writing.at {
    Some(at) => Held::Saved {
      at: at.clone(),
      known: writing.known.clone(),
    },
    None => Held::Absent,
  })
}

fn applied_leave(
  folder: &Path,
  at: PathBuf,
  known: String,
  text: &str,
) -> Result<Option<PathBuf>, Never> {
  let written = OnDisk {
    at: Some(&at),
    known: &known,
  };

  Ok(
    match LocalFiles::run(folder::leave(folder, written, text)) {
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

impl Responder for App {
  fn key_pressed_with_modifiers(
    &mut self,
    press: KeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    self.physical_key_pressed(
      PhysicalKeyPress {
        code: 0,
        depressed_modifiers: press.modifiers,
        translated: press,
      },
      room,
    )
  }

  fn physical_key_pressed(
    &mut self,
    press: PhysicalKeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    let Ok(screen) = self.screen();

    match screen {
      Screen::List => self.list_key(press, room),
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
  fn toggle_drawing(&mut self) -> Result<AutomaticAction, Never> {
    let (mode, action) = match self.mode {
      PageMode::Drawing(_) => (
        PageMode::Writing(area::Focus::Editing),
        AutomaticAction::Open,
      ),
      PageMode::Diagrams(_) | PageMode::Writing(_) => {
        let Ok(drawing) = sketch::Sketch::open(&self.area);
        (PageMode::Drawing(drawing), AutomaticAction::Close)
      }
    };
    self.mode = mode;
    Ok(action)
  }

  fn focus(&mut self, focus: area::Focus) -> Result<(), Never> {
    match &mut self.mode {
      PageMode::Writing(held) => *held = focus,
      PageMode::Drawing(_) | PageMode::Diagrams(_) => {}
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
      PageMode::Drawing(_) | PageMode::Diagrams(_) => (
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
      (None, true) => {
        self.edits = Edits::Saved;
        return Ok(());
      }
      (None, false) | (Some(_), _) => {}
    }

    let written = OnDisk {
      at: self.at.as_deref(),
      known: &self.known,
    };

    match LocalFiles::run(folder::save(folder, written, text)) {
      Ok(record) => self.stored(record),
      Err(fault) => self.unkept(&fault),
    }
  }

  fn stored(&mut self, record: Record) -> Result<(), Never> {
    let Record {
      at,
      known,
      destination,
    } = record;

    match destination {
      Destination::Copy => {
        let message = format!(
          "This note changed somewhere else. Your copy was saved as {}.",
          at.display()
        );
        let Ok(()) = notify(
          &mut self.notifications,
          "Saved a copy of the note",
          Some(&message),
        );
      }
      Destination::Original => {}
    }

    self.at = Some(at);
    self.known = known;
    self.edits = Edits::Saved;
    Ok(())
  }

  fn unkept(&mut self, fault: &impl std::fmt::Display) -> Result<(), Never> {
    let Ok(text) = self.area.text();
    let Ok(current) = folder::file(text);
    self.edits = match current.cmp(&self.known) {
      Ordering::Equal => Edits::Saved,
      Ordering::Less | Ordering::Greater => Edits::Unsaved,
    };
    notify(
      &mut self.notifications,
      "Could not save note",
      Some(&fault.to_string()),
    )
  }
}

fn report_open_error(at: &Path, fault: &io::Error) -> Result<(), Never> {
  notify(
    &mut NoteNotifications::default(),
    "Could not open note",
    Some(&format!("{}: {fault}", at.display())),
  )
}

impl List {
  fn of(folder: &Path, standing: Option<&Path>) -> Result<List, Never> {
    let notes = match LocalFiles::run(folder::listed(folder)) {
      Ok(notes) => notes,
      Err(fault) => {
        let Ok(()) = notify(
          &mut NoteNotifications::default(),
          "Could not list notes",
          Some(&fault.to_string()),
        );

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

    let Ok(position) = ListPosition::initialize(&selected, None);
    let Ok(navigation) = Navigation::at(position.state);
    Ok(List {
      folder: folder.to_path_buf(),
      notes,
      navigation,
    })
  }

  fn last(&self) -> Result<u32, Never> {
    fitted::<_, u32>(self.notes.len())
  }

  fn note(&self, row: u32) -> Result<Option<&Note>, Never> {
    let Ok(at) = console_core_number_conversion::index(row.within_limits_subtract(1));

    Ok(match row {
      0 => None,
      _ => self.notes.get(at),
    })
  }

  fn advance(&mut self, input: ListInput, shown: Visible) -> Result<Choice, Never> {
    let Ok(last) = self.last();
    let Ok(action) = self.navigation.observe((input, Rows { last, shown }));

    match action {
      Some(ListAction::Open(row)) => {
        let Ok(note) = self.note(row);
        Ok(Choice::Open(note.map(|item| item.path.clone())))
      }
      Some(ListAction::Trash(row)) => {
        let Ok(()) = self.trash(row);
        Ok(Choice::Stay(Update::Redraw))
      }
      Some(ListAction::Exit) => Ok(Choice::Exit),
      Some(ListAction::Redraw) => Ok(Choice::Stay(Update::Redraw)),
      None => Ok(Choice::Stay(Update::None)),
    }
  }

  fn pointed(
    &mut self,
    event: PointerEvent,
    shown: Visible,
    room: Size<u32>,
  ) -> Result<Choice, Never> {
    let input = match event {
      PointerEvent::Down { at } => {
        let Ok(row) = self.row_under(at, shown, room);
        ListInput::Press(row)
      }
      PointerEvent::Up => ListInput::Release,
      PointerEvent::Scrolled { by } => {
        let Ok(step) = toward_zero_i32(by.signum());
        ListInput::Scroll(step)
      }
      PointerEvent::Cancelled | PointerEvent::Left => ListInput::Interrupted,
      PointerEvent::Moved { .. } | PointerEvent::Pinched { .. } => {
        return Ok(Choice::Stay(Update::None));
      }
    };

    self.advance(input, shown)
  }

  fn row_under(
    &self,
    at: (f64, f64),
    Visible(shown): Visible,
    room: Size<u32>,
  ) -> Result<Option<u32>, Never> {
    let Ok(point) = point_of(at);
    let slot = match point.y.max(0).cast_unsigned().checked_sub(HEADER) {
      Some(into) => into.within_limits_divide(ROW),
      None => return Ok(None),
    };
    let row = self.navigation.position.first.within_limits_add(slot);
    let Ok(last) = self.last();
    let Ok(width) = fitted::<_, i32>(room.width);
    let Ok(header) = strip::window_area(width);
    let Ok(area) = row_area(header, slot);
    let Ok(contains) = area.contains_point(Point::from(at));

    Ok(
      (matches!(
        (slot < shown, row <= last, contains),
        (true, true, Containment::Inside)
      ))
      .then_some(row),
    )
  }

  fn trash(&mut self, row: u32) -> Result<(), Never> {
    let Ok(note) = self.note(row);

    let at = match note {
      Some(note_2) => &note_2.path,
      None => return Ok(()),
    };

    match console_operating_system::gio::Gio::run(service::trash(at.as_path())) {
      Ok(()) => {}
      Err(fault) => {
        let Ok(()) = notify(
          &mut NoteNotifications::default(),
          "Could not trash note",
          Some(&fault.to_string()),
        );
      }
    }

    let Ok(mut listed) = List::of(&self.folder, None);
    let Ok(last) = listed.last();
    let Ok(()) = listed.navigation.restore(self.navigation.position, last);
    *self = listed;

    Ok(())
  }
}

#[cfg(test)]
mod navigation_tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide};
  use console_core_color::palette::PaletteError;
  use console_core_state_machine::portable::Effect;
  use console_panel_user_interface::ui::surface::Keysym;

  const ROOM: Size<u32> = Size {
    width: 960,
    height: 600,
  };

  fn app_in(folder: PathBuf, view: View) -> Result<App, PaletteError> {
    let Ok(appearance) = Appearance::current();
    let Ok(palette) = console_core_color::palette::read(include_str!(
      "../../../../files/usr/local/lib/console/palette.sh"
    ));
    let wearing = Wearing::out_of(&palette)?;
    let Ok(controls) = drawing::Controls::configured()
      .run(&mut console_panel_user_interface::keys::application::Registry::default());
    let Ok(drafts) = window::Recovery::under(&folder);
    Ok(App {
      drafts,
      controls,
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
  fn list_input_keeps_the_delete_highlight_on_the_confirmed_row() {
    let notes = ["One", "Two"]
      .into_iter()
      .map(|title| Note {
        title: title.to_owned(),
        opening: String::new(),
        path: PathBuf::from(title),
      })
      .collect();
    let Ok(navigation) = Navigation::at(ListPosition {
      selected: 1,
      first: 1,
    });
    let mut list = List {
      folder: PathBuf::new(),
      notes,
      navigation,
    };
    let Ok(visible) = shown(ROOM);
    let redraw = Choice::Stay(Update::Redraw);
    assert_eq!(
      list.advance(ListInput::Key(Meaning::More), visible),
      Ok(redraw.clone())
    );
    let wheel = PointerEvent::Scrolled { by: 1.0 };
    assert_eq!(
      list.pointed(wheel, visible, ROOM),
      Ok(Choice::Stay(Update::None))
    );
    assert!(matches!(row_tone(1, &list), Ok(RowTone::Destructive)));
    assert!(matches!(row_tone(2, &list), Ok(RowTone::Normal)));
    assert_eq!(
      list.advance(ListInput::Key(Meaning::Close), visible),
      Ok(redraw.clone())
    );
    assert_eq!(list.pointed(wheel, visible, ROOM), Ok(redraw));
    assert!(matches!(row_tone(2, &list), Ok(RowTone::Focused)));
    assert_eq!(
      list.advance(ListInput::Key(Meaning::Choose), visible),
      Ok(Choice::Open(Some(PathBuf::from("Two"))))
    );
  }

  #[test]
  fn failed_autosave_needs_confirmation_until_the_next_successful_save()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("notes-failed-save"),
    )?;
    let Ok(folder) =
      console_operating_system_atomic_writes::filesystem::TemporaryPath::directory(path, |_, fault| {
        console_core_logging::warn!("cleaning up autosave test: {fault}")
      });
    let Ok(list) = List::of(&folder, None);
    let mut app = app_in(folder.to_path_buf(), View::List(list))?;
    let Ok(_) = app.open(None);
    assert_eq!(app.edits(), Ok(Edits::Saved));
    app.folder = folder.join("blocked");
    LocalFiles::run(console_operating_system_atomic_writes::whole(&app.folder, b"file"))?;
    let Ok(_) = app.key_pressed(Keysym::a, ROOM);
    assert_eq!(app.edits(), Ok(Edits::Unsaved));
    check_save_notice(&app, &app.folder)?;
    app.folder = folder.to_path_buf();
    let Ok(_) = app.key_pressed(Keysym::b, ROOM);
    assert_eq!(app.edits(), Ok(Edits::Saved));
    assert_eq!(app.finish_position(), Ok(String::from("2\nab.md")));
    check_save_notice(&app, &folder.join("blocked"))
  }

  fn check_save_notice(app: &App, blocked: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let note = match &app.view {
      View::Page(note) => note,
      View::List(_) => return Err(Box::from("autosave closed the editor")),
    };
    let [notice] = <&[_; 1]>::try_from(note.notifications.posted.as_slice())?;
    let mut arguments = notice.get_args();
    let expected = ["--app-name=Notes", "--", "Could not save note"];
    assert!(arguments.by_ref().take(expected.len()).eq(expected));
    let body = arguments
      .next()
      .and_then(|text| text.to_str())
      .ok_or("missing save error")?;
    let path = blocked.display().to_string();
    assert!(body.starts_with(&path));
    assert_eq!(arguments.next(), None);
    Ok(())
  }

  fn recovery_root()
  -> Result<console_operating_system_atomic_writes::filesystem::TemporaryPath, Box<dyn std::error::Error>> {
    let path = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("notes-recovery"),
    )?;
    let Ok(folder) =
      console_operating_system_atomic_writes::filesystem::TemporaryPath::directory(path, |_, fault| {
        console_core_logging::warn!("cleaning up recovery test: {fault}")
      });
    Ok(folder)
  }

  fn checkpoint(app: &mut App) -> io::Result<()> {
    let Ok(snapshot) = app.snapshot();
    app.drafts.update(snapshot)?;
    app.drafts.flush()?;
    Ok(())
  }

  #[test]
  fn untitled_draft_survives_review_and_another_crash_until_autosave()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = recovery_root()?;
    checkpoint_untitled(&root)?;
    review_and_move_caret(&root)?;
    autosave_reopened(&root)?;
    check_retired(&root)?;
    Ok(())
  }

  #[test]
  fn review_reopens_only_the_matching_source_and_discard_does_not_save_or_resurrect_it()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = recovery_root()?;
    let original = root.join("Base.md");
    checkpoint_source(&root, &original)?;
    review_and_revise(&root, &original)?;
    discard_diverged(&root)?;
    verify_discard(&root, &original)
  }

  fn verify_discard(root: &Path, original: &Path) -> Result<(), Box<dyn std::error::Error>> {
    check_retired(root)?;
    let revised = LocalFiles::run(read_text(original))?;
    assert_eq!(revised, "# Revised\n");
    Ok(())
  }

  fn checkpoint_untitled(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = listed_app(root)?;
    let Ok(_) = app.open(None);
    app.folder = root.join("blocked");
    LocalFiles::run(console_operating_system_atomic_writes::whole(&app.folder, b"file"))?;
    let Ok(()) = type_keys(&mut app);
    checkpoint(&mut app)?;
    assert_eq!(app.edits(), Ok(Edits::Unsaved));

    Ok(())
  }

  fn review_and_move_caret(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut first = listed_app(root)?;
    let deferred = first.offer(|_| Ok(window::Review::Later))?;
    assert_eq!(deferred, None);
    let reopened = first.offer(|_| Ok(window::Review::Open))?;
    assert_eq!(reopened, Some(()));
    let Ok(_) = first.key_pressed(Keysym::Left, ROOM);
    checkpoint(&mut first)?;

    Ok(())
  }

  fn autosave_reopened(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut second = listed_app(root)?;
    let reopened = second.offer(|_| Ok(window::Review::Open))?;
    assert_eq!(reopened, Some(()));

    check_reopened(&second)?;
    let Ok(_) = second.key_pressed(Keysym::a, ROOM);
    assert_eq!(second.edits(), Ok(Edits::Saved));
    checkpoint(&mut second)?;
    let saved = LocalFiles::run(read_text(&root.join("aba.md")))?;
    assert_eq!(saved, "# aba\n\nc\n");
    Ok(())
  }

  fn check_reopened(second: &App) -> Result<(), Box<dyn std::error::Error>> {
    let note = match &second.view {
      View::Page(page) => page,
      View::List(_) => return Err(Box::<dyn std::error::Error>::from("missing recovered page")),
    };

    assert_eq!(note.edits, Edits::Unsaved);
    assert_eq!(note.area.caret(), Ok(2));
    assert_eq!(note.area.text(), Ok("ab\nc"));
    assert_eq!(note.at, None);
    Ok(())
  }

  fn checkpoint_source(root: &Path, original: &Path) -> Result<(), Box<dyn std::error::Error>> {
    LocalFiles::run(console_operating_system_atomic_writes::whole(original, b"# Base\n"))?;
    let mut app = listed_app(root)?;
    let Ok(_) = app.open(Some(original.to_owned()));

    let note = match &mut app.view {
      View::Page(page) => page,
      View::List(_) => return Err(Box::<dyn std::error::Error>::from("missing source page")),
    };

    let Ok(area) = TextArea::holding("Sensitive title\nbody");
    note.area = area;
    let Ok(()) = note.unkept(&"denied");
    let Ok(arguments) = app.location();
    assert!(
      !arguments
        .into_iter()
        .flatten()
        .any(|arg| arg.contains("Sensitive"))
    );
    checkpoint(&mut app)?;

    Ok(())
  }

  fn review_and_revise(root: &Path, original: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = listed_app(root)?;
    app.offer(|_| Ok(window::Review::Open))?;
    assert!(matches!(&app.view, View::Page(note) if note.at.as_deref() == Some(original)));
    let unchanged = LocalFiles::run(read_text(original))?;
    assert_eq!(unchanged, "# Base\n");
    drop(app);
    LocalFiles::run(console_operating_system_atomic_writes::whole(original, b"# Revised\n"))?;
    Ok(())
  }

  fn discard_diverged(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = listed_app(root)?;
    app.offer(|_| Ok(window::Review::Open))?;
    assert!(matches!(&app.view, View::Page(note) if note.at.is_none()));
    assert_eq!(app.page_text(), Ok(Some("Sensitive title\nbody")));
    app.drafts.discard()?;

    Ok(())
  }

  fn check_retired(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut other = listed_app(root)?;
    let retired = other.offer(|_| Ok(window::Review::Open))?;
    assert_eq!(retired, None);
    Ok(())
  }

  #[test]
  fn closing_an_editor_resumes_the_final_filename_and_caret()
  -> Result<(), Box<dyn std::error::Error>> {
    let (folder, saved) = saved_editor()?;
    let mut reopened = listed_app(&folder)?;

    check_resume(&mut reopened, &saved)
  }

  #[test]
  fn drawing_saves_only_completed_strokes_and_reopens_the_same_block()
  -> Result<(), Box<dyn std::error::Error>> {
    let (mut app, path, saved) = stroked_note()?;
    let second = second_block(&mut app, &path)?;
    let () = grouped(&mut app, &path, &second)?;

    undone(&mut app, &path, [&saved, &second])
  }

  #[test]
  fn toolbar_buttons_work_in_the_list_editor_and_preview()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-toolbar"),
    )?;
    let Ok(list) = List::of(&folder, None);
    let mut app = app_in(folder, View::List(list))?;
    let y = f64::from(strip::WINDOW_TOP.within_limits_add(strip::HEIGHT.within_limits_divide(2)));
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
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-scroll"),
    )?;
    let () = write_eight(&folder)?;
    let mut app = scrolled_page(folder)?;

    leave_to_list(&mut app)
  }

  fn saved_editor() -> Result<(PathBuf, String), Box<dyn std::error::Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-resume"),
    )?;
    let mut app = opened_app(folder.clone())?;
    let Ok(_) = app.open(None);
    let Ok(()) = type_keys(&mut app);
    let Ok(saved) = app.finish_position();
    assert_eq!(saved, "3\nab.md");

    Ok((folder, saved))
  }

  fn opened_app(folder: PathBuf) -> Result<App, Box<dyn std::error::Error>> {
    let Ok(list) = List::of(&folder, None);

    let app = app_in(folder, View::List(list))?;

    Ok(app)
  }

  fn type_keys(app: &mut App) -> Result<(), Never> {
    for key in [
      Keysym::a,
      Keysym::b,
      Keysym::Return,
      Keysym::c,
      Keysym::Left,
    ] {
      let Ok(_) = app.key_pressed(key, ROOM);
    }

    Ok(())
  }

  fn listed_app(folder: &Path) -> Result<App, Box<dyn std::error::Error>> {
    let Ok(updated) = List::of(folder, None);

    let app = app_in(folder.to_path_buf(), View::List(updated))?;

    Ok(app)
  }

  fn check_resume(app: &mut App, saved: &str) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(()) = reject_resumes(app);
    let Ok(()) = app.resume_note(Some(saved));
    let () = assert_page(app)?;
    let Ok(()) = leave_twice(app);
    assert_eq!(app.finish_position(), Ok(String::new()));

    Ok(())
  }

  fn reject_resumes(app: &mut App) -> Result<(), Never> {
    for invalid in ["", "3\nmissing.md", "3\n../ab.md", "invalid\nab.md"] {
      let Ok(()) = app.resume_note(Some(invalid));
      assert!(matches!(app.view, View::List(_)));
    }

    Ok(())
  }

  fn assert_page(app: &App) -> Result<(), Box<dyn std::error::Error>> {
    match &app.view {
      View::Page(note) => {
        assert_eq!(note.area.text(), Ok("ab\nc"));
        assert_eq!(note.area.caret(), Ok(3));

        Ok(())
      }
      View::List(_) => Err(Box::<dyn std::error::Error>::from(
        "saved note did not reopen",
      )),
    }
  }

  fn leave_twice(app: &mut App) -> Result<(), Never> {
    let Ok(_) = app.key_pressed(Keysym::Escape, ROOM);
    let Ok(_) = app.key_pressed(Keysym::Escape, ROOM);

    Ok(())
  }

  fn stroked_note() -> Result<(App, PathBuf, String), Box<dyn std::error::Error>> {
    let mut app = drawing_page()?;
    let path = finished_stroke(&mut app)?;
    let saved = LocalFiles::run(read_text(&path))?;
    assert!(saved.contains("freedraw"));

    Ok((app, path, saved))
  }

  fn drawing_page() -> Result<App, Box<dyn std::error::Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-drawing"),
    )?;
    let Ok(list) = List::of(&folder, None);
    let mut app = app_in(folder, View::List(list))?;
    let Ok(_) = app.open(None);
    let Ok(_) = app.key_pressed(Keysym::a, ROOM);
    let y = f64::from(strip::WINDOW_TOP.within_limits_add(strip::HEIGHT.within_limits_divide(2)));
    let Ok(_) = app.pointer_event(PointerEvent::Down { at: (680.0, y) }, ROOM);
    assert!(matches!(&app.view, View::Page(page) if matches!(page.mode, PageMode::Drawing(_))));

    Ok(app)
  }

  fn finished_stroke(app: &mut App) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let down = PointerEvent::Down { at: (80.0, 150.0) };
    let moved = PointerEvent::Moved { at: (220.0, 240.0) };

    for event in [down, moved, PointerEvent::Cancelled] {
      let Ok(_) = app.pointer_event(event, ROOM);
    }

    assert!(matches!(&app.view, View::Page(page) if page.area.text() == Ok("a")));

    for event in [down, moved, PointerEvent::Up] {
      let Ok(_) = app.pointer_event(event, ROOM);
    }

    page_path(app)
  }

  fn page_path(app: &App) -> Result<PathBuf, Box<dyn std::error::Error>> {
    match &app.view {
      View::Page(page) => match page.at.clone() {
        Some(path) => Ok(path),
        None => Err(Box::<dyn std::error::Error>::from("no saved note")),
      },
      View::List(_) => Err(Box::<dyn std::error::Error>::from("not on page")),
    }
  }

  fn second_block(app: &mut App, path: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let Ok(_) = app.open(Some(path.to_path_buf()));
    let Ok(_) = app.key_pressed(Keysym::F6, ROOM);
    let Ok(_) = app.key_pressed(Keysym::r, ROOM);
    let down = PointerEvent::Down { at: (80.0, 150.0) };
    let moved = PointerEvent::Moved { at: (220.0, 240.0) };

    for event in [down, moved, PointerEvent::Up] {
      let Ok(_) = app.pointer_event(event, ROOM);
    }

    let second = LocalFiles::run(read_text(path))?;
    assert_eq!(second.matches("```excalidraw").count(), 1);
    assert!(second.contains("freedraw"));
    assert!(second.contains("rectangle"));

    Ok(second)
  }

  fn grouped(app: &mut App, path: &Path, second: &str) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(select) = KeyPress::with_modifiers(Keysym::a, KeyPress::CONTROL);
    let Ok(_) = app.key_pressed_with_modifiers(select, ROOM);
    let selected = LocalFiles::run(read_text(path))?;
    assert_eq!(selected, second);

    for key in [Keysym::g, Keysym::d] {
      let Ok(press) = KeyPress::with_modifiers(key, KeyPress::CONTROL);
      let Ok(_) = app.key_pressed_with_modifiers(press, ROOM);
    }

    let Ok(_) = app.key_pressed(Keysym::Right, ROOM);
    let Ok(_) = app.key_pressed(Keysym::Delete, ROOM);
    let removed = LocalFiles::run(read_text(path))?;
    assert_eq!(removed.matches(r#""isDeleted":true"#).count(), 2);

    Ok(())
  }

  fn undone(
    app: &mut App,
    path: &Path,
    [saved, second]: [&str; 2],
  ) -> Result<(), Box<dyn std::error::Error>> {
    for _ in 0..4 {
      let Ok(_) = app.key_pressed(Keysym::z, ROOM);
    }

    let restored = LocalFiles::run(read_text(path))?;
    assert_eq!(restored, second);
    let Ok(_) = app.key_pressed(Keysym::z, ROOM);
    let undone = LocalFiles::run(read_text(path))?;
    assert_eq!(undone, saved);

    label_pen(app, path)
  }

  fn label_pen(app: &mut App, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(_) = app.key_pressed(Keysym::t, ROOM);
    let Ok(_) = app.pointer_event(PointerEvent::Down { at: (80.0, 150.0) }, ROOM);
    let Ok(_) = app.pointer_event(PointerEvent::Up, ROOM);

    for key in [Keysym::p, Keysym::e, Keysym::n, Keysym::Return] {
      let Ok(_) = app.key_pressed(key, ROOM);
    }

    let labeled = LocalFiles::run(read_text(path))?;
    assert!(labeled.contains(r#""originalText":"pen""#));

    Ok(())
  }

  fn write_eight(folder: &Path) -> Result<(), Box<dyn std::error::Error>> {
    for row in 0_u32..8 {
      let Ok(at) = console_application_notes::folder::path(folder, &format!("Note {row}"));
      LocalFiles::run(console_operating_system_atomic_writes::whole(
        &at,
        format!("# Note {row}\n").as_bytes(),
      ))?;
    }

    Ok(())
  }

  fn scrolled_page(folder: PathBuf) -> Result<App, Box<dyn std::error::Error>> {
    let Ok(area) = TextArea::holding("");

    let app = app_in(
      folder,
      View::Page(Box::new(OpenNote {
        notifications: NoteNotifications::default(),
        at: None,
        known: String::new(),
        edits: Edits::Saved,
        area,
        mode: PageMode::Writing(area::Focus::Editing),
        list_position: ListPosition {
          first: 3,
          selected: 5,
        },
      })),
    )?;

    Ok(app)
  }

  fn leave_to_list(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(_) = app.key_pressed(Keysym::Escape, ROOM);
    assert!(
      matches!(&app.view, View::Page(note) if matches!(note.mode, PageMode::Writing(area::Focus::Reading)))
    );
    let Ok(_) = app.key_pressed(Keysym::Escape, ROOM);
    assert_eq!(app.key_pressed(Keysym::Escape, ROOM), Ok(Update::None));

    match &app.view {
      View::List(list) => {
        let position = list.navigation.position;
        assert_eq!((position.first, position.selected), (3, 5));

        Ok(())
      }
      View::Page(_) => Err(Box::<dyn std::error::Error>::from(
        "Back did not return to the note list",
      )),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Visible(u32);

fn shown(room: Size<u32>) -> Result<Visible, Never> {
  Ok(Visible(
    room
      .height
      .within_limits_subtract(HEADER)
      .within_limits_divide(ROW)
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
      .within_limits_subtract(HEADER.within_limits_add(READING_EDGE))
      .within_limits_subtract(WORDS),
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
    Some(page) => page.end.within_limits_subtract(page.start).max(1),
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
        top = top.within_limits_add(*tall);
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
            width: column.width.within_limits_add(READING_EDGE),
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
    .within_limits_subtract(strip::GAP)
    .max(header.origin.x);
  let free = right.within_limits_subtract(header.origin.x);
  let minimum = leading_width.min(free.within_limits_divide(2));
  let width = free
    .within_limits_subtract(minimum)
    .within_limits_subtract(strip::GAP)
    .clamp(0, COMMAND_WIDTH);

  let command = Area {
    origin: Point {
      x: right.within_limits_subtract(width),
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
        .within_limits_subtract(header.origin.x)
        .within_limits_subtract(strip::GAP)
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
      View::List(list) => {
        (list.navigation.position.selected == 0).then_some(Control::Note(NoteCommand::NewNote))
      }
      View::Page(_) => None,
    };
    let Ok(mut canvas) = window_canvas(room, &self.wearing, focus);
    let Ok(width) = fitted::<_, i32>(room.width);
    let Ok(header) = strip::window_area(width);
    let Ok(close) = strip::close_area(header);

    let Ok(()) = self.toolbar(Toolbar {
      canvas: &mut canvas,
      header,
      close,
      room,
    });

    let Ok(()) = strip::Button::Ready(Control::Note(NoteCommand::Close)).place(
      &mut canvas,
      close,
      marks::SHUT,
      &self.wearing,
    );
    Ok(canvas)
  }

  fn toolbar(&self, mut bar: Toolbar<'_>) -> Result<(), Never> {
    match &self.view {
      View::List(_) => {
        let Ok((title, command)) =
          toolbar_areas(bar.header, bar.close, EM.within_limits_multiply(4));
        let Ok(()) = strip::title(
          &mut bar.canvas.frame.shapes,
          title,
          Self::TITLE,
          &self.wearing,
        );
        let Ok(()) = strip::Button::Ready(Control::Note(NoteCommand::NewNote)).place(
          bar.canvas,
          command,
          NEW_NOTE,
          &self.wearing,
        );

        Ok(())
      }
      View::Page(note) => self.page_toolbar(&mut bar, note),
    }
  }

  fn page_toolbar(&self, bar: &mut Toolbar<'_>, note: &OpenNote) -> Result<(), Never> {
    let Ok((mut back, command)) = toolbar_areas(bar.header, bar.close, strip::HEIGHT);
    let Ok((_, draw)) = toolbar_areas(back, command, strip::HEIGHT);
    back.size.width = back.size.width.min(strip::HEIGHT);
    let Ok(()) = strip::Button::Ready(Control::Note(NoteCommand::Back)).place(
      bar.canvas,
      back,
      marks::BEFORE,
      &self.wearing,
    );
    let (action, label) = match &note.mode {
      PageMode::Writing(_) => {
        let Ok(()) = strip::Button::Ready(Control::ToggleDrawing).place(
          bar.canvas,
          draw,
          "Draw",
          &self.wearing,
        );
        (Control::Note(NoteCommand::ToggleDiagrams), "Diagrams")
      }
      PageMode::Drawing(sketch) => {
        let Ok(()) = sketch.controls(bar.canvas, bar.header, bar.room, &self.wearing);
        (Control::ToggleDrawing, "Done")
      }
      PageMode::Diagrams(preview) => {
        let Ok(()) = diagram_controls(bar.canvas, bar.header, preview, bar.room, &self.wearing);
        (Control::Note(NoteCommand::ToggleDiagrams), "Back to Note")
      }
    };
    let Ok(()) = strip::Button::Ready(action).place(bar.canvas, command, label, &self.wearing);

    Ok(())
  }
}

struct Toolbar<'a> {
  canvas: &'a mut Canvas<Control>,
  header: Area,
  close: Area,
  room: Size<u32>,
}

fn diagram_controls(
  canvas: &mut Canvas<Control>,
  header: Area,
  preview: &Preview,
  room: Size<u32>,
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(count) = fitted::<_, u32>(preview.sources.len());
  let top = room.height.within_limits_subtract(HEADER);

  match (count, top) {
    (2.., HEADER..) => {}
    (0..=1, _) | (2.., 0..HEADER) => return Ok(()),
  }

  let Ok(y) = fitted::<_, i32>(top);
  let footer = Area {
    origin: Point { y, ..header.origin },
    ..header
  };
  let Ok(next) = strip::close_area(footer);
  let previous = Area {
    size: Size {
      width: strip::HEIGHT.min(footer.size.width.within_limits_divide(2)),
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
      preview.selected.within_limits_add(1) < count,
    ),
  ] {
    let button = enabled
      .then_some(Control::Step(step))
      .map_or(strip::Button::Disabled, strip::Button::Ready);
    let Ok(()) = button.place(canvas, area, label, wearing);
  }

  Ok(())
}

fn draw(app: &App, surface: &mut Surface) -> Result<(), SurfaceError> {
  let Ok(room) = logical_size(surface);

  let Ok(mut shapes) = match &app.view {
    View::List(list) => list_shapes(list, &app.wearing, room),
    View::Page(writing) => page_shapes(writing, &app.wearing, app.appearance, room),
  };
  let Ok(mut controls) = app.controls(room);
  shapes.append(&mut controls.frame.shapes);
  let Ok(()) = app.edit_menu.paint(&mut shapes, &app.wearing);

  window::redraw(surface, room, &shapes, "notes")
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
  let Ok(y) = fitted::<u32, i32>(HEADER.within_limits_add(slot.within_limits_multiply(ROW)));
  Ok(Area {
    origin: Point { y, ..header.origin },
    size: Size {
      height: ROW
        .within_limits_subtract(strip::GAP.unsigned_abs())
        .cast_signed(),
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

  for (slot, row) in (0..shown).zip(list.navigation.position.first..=last) {
    let Ok(area) = row_area(header, slot);
    let Ok(()) = note_row(&mut canvas, list, row, area, wearing);
  }

  Ok(canvas.frame.shapes)
}

fn row_tone(row: u32, list: &List) -> Result<RowTone, Never> {
  let navigation = list.navigation;
  Ok(
    match (row == navigation.position.selected, navigation.mode) {
      (true, Mode::Browsing | Mode::Pressed(_)) => RowTone::Focused,
      (true, Mode::Confirming(_)) => RowTone::Destructive,
      (false, _) => RowTone::Normal,
    },
  )
}

fn row_words(tone: RowTone, note: &Note) -> Result<(String, &str), Never> {
  Ok(match tone {
    RowTone::Destructive => (format!("Delete “{}”?", note.title), TRASHED),
    RowTone::Focused | RowTone::Normal => (note.title.clone(), &note.opening),
  })
}

fn note_row(
  canvas: &mut Canvas<Control>,
  list: &List,
  row: u32,
  area: Area,
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(note) = list.note(row);
  let record = match note {
    Some(record) => record,
    None => return Ok(()),
  };
  let Ok(tone) = row_tone(row, list);
  let Ok((heading, detail)) = row_words(tone, record);

  let Ok(colors) = tone.colors(wearing);
  let Ok(()) = canvas.panel(area, colors.fill, ROW_RADIUS, None);
  let Ok(inset) = fitted::<u32, i32>(INSIDE);
  let text_area = Area {
    origin: Point {
      x: area.origin.x.within_limits_add(inset),
      ..area.origin
    },
    size: Size {
      width: area
        .size
        .width
        .within_limits_subtract(inset.within_limits_multiply(2)),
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
    PageMode::Drawing(sketch) => return sketch.shapes(room, wearing),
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

  match count {
    2.. => {
      let folio = format!("{} of {count}", layout.page.within_limits_add(1));
      let Ok(wide) = small_width(&folio);
      let across = room
        .width
        .within_limits_subtract(wide.min(room.width))
        .within_limits_divide(2);
      let foot = room
        .height
        .within_limits_subtract(READING_EDGE.within_limits_divide(2))
        .within_limits_subtract(SMALL);
      let Ok(number) = words(
        &folio,
        (across, foot),
        (SMALL, Weight::Plain),
        (MEASURING, ink),
      );

      shapes.push(number);
    }
    0..=1 => {}
  }

  Ok(shapes)
}

fn place_diagram(
  shapes: &mut Vec<Shape>,
  preview: &Preview,
  column: &appearance::Column,
  available: u32,
  ink: Oklch,
) -> Result<(), Never> {
  match &preview.image {
    Ok(pixels) => {
      let scale = (f64::from(column.width) / f64::from(pixels.width))
        .min(f64::from(available) / f64::from(pixels.height))
        .min(1.0);
      let Ok(width) = whole_u32(f64::from(pixels.width) * scale);
      let Ok(height) = whole_u32(f64::from(pixels.height) * scale);
      let Ok(x) = fitted::<u32, i32>(
        column.left.within_limits_add(
          column
            .width
            .within_limits_subtract(width)
            .within_limits_divide(2),
        ),
      );
      let Ok(y) = fitted::<u32, i32>(
        HEADER.within_limits_add(
          available
            .within_limits_subtract(height)
            .within_limits_divide(2),
        ),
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
      let Ok(said) = diagram_fault(preview, fault);
      let Ok(message) = words(
        &said,
        (column.left, HEADER),
        (WORDS, Weight::Plain),
        (column.width, ink),
      );

      shapes.push(message);
    }
  }

  Ok(())
}

fn diagram_fault(preview: &Preview, fault: &impl std::fmt::Display) -> Result<String, Never> {
  Ok(match preview.sources.len() {
    0 => "Add a fenced Mermaid block to the note to preview it here.".to_string(),
    1.. => fault.to_string(),
  })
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
  let available = room
    .height
    .within_limits_subtract(HEADER.within_limits_multiply(2))
    .max(1);
  let Ok(()) = place_diagram(&mut shapes, preview, &column, available, ink);
  let Ok(count) = fitted::<_, u32>(preview.sources.len());

  match (count, room.height.within_limits_subtract(HEADER)) {
    (1.., HEADER..) => {
      let folio = format!("{} of {count}", preview.selected.within_limits_add(1));
      let Ok(wide) = small_width(&folio);
      let across = room
        .width
        .within_limits_subtract(wide)
        .within_limits_divide(2);
      let foot = room
        .height
        .within_limits_subtract(HEADER)
        .within_limits_add(
          strip::HEIGHT
            .unsigned_abs()
            .within_limits_subtract(SMALL)
            .within_limits_divide(2),
        );
      let Ok(number) = words(&folio, (across, foot), (SMALL, Weight::Plain), (wide, ink));

      shapes.push(number);
    }
    (0, _) | (1.., 0..HEADER) => {}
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
