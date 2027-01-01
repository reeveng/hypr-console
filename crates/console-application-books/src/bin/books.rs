//! The library, and the book open on it.
//!
//!     books
//!     books ~/Books/Moby-Dick.epub
//!
//! The library is every book in `~/Books`, covers side by side with the title
//! across the foot of each and how far through it is in the corner, under a
//! line holding the name of the place and a search. The d-pad walks the
//! covers, A opens one where it was put down, B closes the book and then the
//! library, and the letters typed go into the search. The last cover is the
//! Book Store, which is the Books tab of the downloads panel.
//!
//! A book open is a page and little else: left and right turn it, and so do
//! the small bar at either side of it and a swipe across it. A tap on the page
//! itself turns nothing, because that is where a note goes. The two letters in
//! the top corner make the text smaller and larger, and so does a pinch.
//!
//! Down the left margin is what a finger on the page does. The hand with a line
//! through it is reading, where a touch on the words does nothing, so a book
//! held with a thumb on the glass marks nothing by accident. The marker
//! highlights: a drag runs over the words, a tap takes the word under it, and a
//! tap on a highlight takes it off again. The note types one: the words it is
//! dragged or tapped over are underlined, a card opens under them with the
//! keyboard, and what is typed is kept letter by letter. The cross on the card
//! closes it to an icon beside the line, and a tap on the icon opens it again
//! whatever is in the hand; a tap on the card writes in it. The pencil writes,
//! and the eraser rubs out the stroke, the highlight or the note under the
//! finger. Under them is whether handwriting is about the page or the
//! paragraph it is next to, and the two arrows take back the last change on
//! the page that is open and bring it back again -- never one on a page nobody
//! is looking at. Without a hand, Tab or Y walks the tools, and with the marker
//! or the note up and down pick a paragraph and A highlights the whole of it or
//! opens a note on it. B backs out of the writing, then out of the notes open
//! on the page, and only then out of the book. A mouse is a finger here. What
//! each of those means is `console_application_books::annotating`'s to decide; this
//! program measures where the finger is in the book's own terms and draws
//! what comes back. Every note of a book is in one Markdown file under
//! `~/Books/Notes`, which `console_application_books::notes` argues for.
//!
//! A PDF page and a comic page are pictures, and they are marked the same way:
//! their words come from the PDF's own text or, failing that, from tesseract
//! reading the picture, which `console_application_books::live_text` argues for. The
//! recognizing runs beside the reader, and the footer says so while it does,
//! so a turn to the next page never waits on it. A highlight on a picture is a
//! line under the words, because a picture drawn over cannot be seen through. Where it was left is written at every turn,
//! because the moment a reader stops reading is the moment nobody is going to
//! press anything to say so. Which book is open is written when it opens and
//! taken away when it is closed, so `books` with no book named comes back to the
//! page it was on when the machine went down rather than to the library.
//!
//! It is an app, and holds the lock an app holds: opened again on the same
//! book it is brought forward, and opened on another the one up stands down
//! for it. It is a window on a workspace of its own rather than a layer over
//! the whole screen, so a panel opens over it, a person can keep it on one
//! desktop and work on another, and the paddle closes it as it closes any
//! window in front.
//!
//! This is a surface of its own rather than a panel. A panel is a card of
//! rows and a library is a grid of pictures, which is the one arrangement the
//! panel surface does not draw; the home screen is the other grid on this
//! machine and is drawn the same way, as shapes placed by arithmetic that
//! `console_application_books::grid` does with no screen in the room.

use console_core_arithmetic::{
  Percent, WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system_atomic_writes::LocalFiles;
use std::collections::BTreeMap;
#[path = "books/recovery.rs"]
mod recovery;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use console_application_books::annotating::{
  Annotating, AnnotationEffect, AnnotationEvent, Annotations, Gesture, Made, RAIL, Rail, Target,
  Tool, Touch, Typed, Typing, Visible, VisibleLine,
};
use console_application_books::flow::{self, Block, Relative};
use console_application_books::grid::{self, Direction, Grid, ScrollOffset, Selection};
use console_application_books::library::{self, Book, FileName, Format, InvalidFileName};
use console_application_books::live_text::{self, Paragraph};
use console_application_books::notes::{self, Mark, Note, Popup, Scale, Scope, Spot, Stroke};
use console_application_books::open::{self, BookError, Comic, OpenPublication};
use console_application_books::pages::{self, Layout, Page, Style};
use console_application_books::portable_document;
use console_application_books::progress::{self, Fraction, Location, Position, SavedLocation};
use console_application_books::reading::{self, Destination, End, PagePosition, Turn};
use console_core_arguments::{Command, Flag, Operands, Presence, Takes};
use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_geometry::LineSegment;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_state_machine::MultiEffectMachine;
use console_device_events_client::subscription::Received;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::InternalProgram;
use console_input_keyboard_client::remote::{self, AutomaticAction};
use console_input_text::{InputDeletion, TextField};
use console_operating_system::program_lifetime::BoundToParent;
use console_panel_user_interface::page::ActionOutcome;
use console_panel_user_interface::pictures::{self, Side};
use console_panel_user_interface::reading::appearance::{
  self, Appearance, READING_EDGE, TextScale, TextSize,
};
use console_panel_user_interface::reading::input::{
  self, Controls, LibraryKey, Motion, PageKey, Writing,
};
use console_panel_user_interface::ui::canvas::{Area, AreaLayout, Canvas, Interaction};
use console_panel_user_interface::ui::painting::Run;
use console_panel_user_interface::ui::shapes::{
  Edge, Font, Panel, Picture, Pixels, Round, Shape, Text, Weight,
};
use console_panel_user_interface::ui::surface::standing::{PointerEvent, SurfaceError};
use console_panel_user_interface::ui::surface::{
  Activation, Composition, KeyPress, PhysicalKeyPress, Surface, TextInputChange, TextInputState,
};
use console_panel_user_interface::ui::{field, marks, strip, theme};
use console_panel_user_interface::window::{
  self, Document, Edits, Launch, Responder, Session, Update, background, logical_size, merge,
  point_of, session_path,
};
use console_program_contract::{Change, EventGroup};
use console_program_lifetime::Still;
use std::sync::mpsc::Receiver;

const RECOGNIZED_AT: u32 = 150;

const LIBRARY: &str = "Library";

const SEARCH: &str = "Search";

const BOOK_STORE: &str = "Book Store";

const STORE_TAB: &str = "Books";

const BACK: &str = "\u{2039}";

const FORWARD: &str = "\u{203a}";

const LETTER: &str = "A";

const TURN_BAR: Size<u32> = Size {
  width: 22,
  height: 64,
};

const CORNER: u32 = 72;

const READING: &str = "\u{f1831}";

const MARKER: &str = "\u{ee5a}";

const PENCIL: &str = "\u{f03eb}";

const NOTE: &str = "\u{f11d7}";

const ON_THE_PAGE: &str = "\u{f09ee}";

const ON_THE_PARAGRAPH: &str = "\u{f027d}";

const UNDO: &str = "\u{f054c}";

const REDO: &str = "\u{f044e}";

const RAIL_BUTTON: u32 = 36;

const RAIL_GAP: u32 = 10;

const RAIL_TOP: u32 = 96;

const PEN: u32 = 3;

const ERASER: &str = "\u{f01fe}";

const ERASER_REACH: u32 = 16;

const NOTE_ICON: u32 = 24;

const NOTE_WIDE: u32 = 420;

const NOTE_PADDING: u32 = 12;

const NOTE_TEXT: u32 = 16;

const CARET: &str = "|";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
  Close,
  Turn(Turn),
  Zoom(Zoom),
  Rail(Rail),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotePart {
  Icon,
  Close,
  Card,
}

#[derive(Debug, Clone, PartialEq)]
struct NoteFrame {
  at: Spot,
  shown: Shown,
}

#[derive(Debug, Clone, PartialEq)]
enum Shown {
  Icon(Panel),
  Card {
    card: Panel,
    close: Panel,
    lines: Vec<String>,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Underline {
  Filled,
  Ruled,
}

const SANS: &str = "Noto Sans";

const WAITING: Duration = Duration::from_millis(500);

const TITLE_LINES: u32 = 2;

fn font(family: &str, tall: u32) -> Result<Font, Never> {
  Ok(Font {
    family: family.to_string(),
    height: tall,
  })
}

enum SearchFocus {
  Covers,
  Field(Option<Composition>),
}

struct Library {
  home: PathBuf,
  books: library::Shelf,
  locations: BTreeMap<String, Location>,
  catalogue_changed: Option<SystemTime>,
  covers: Option<PathBuf>,
  covers_changed: Option<SystemTime>,
  search: TextField,
  edit_menu: field::menu::FieldMenu,
  search_focus: SearchFocus,
  selected: u32,
  scroll: ScrollOffset,
}

enum Content {
  Publication {
    book: OpenPublication,
    blocks: Vec<Block>,
    pages: Vec<Page>,
  },
  PortableDocument {
    pages: u32,
  },
  Comic(Comic),
}

struct Reader {
  book: Book,
  content: Content,
  section: u32,
  page: u32,
  layout_size: Size<u32>,
  appearance: Appearance,
  cached_picture: Option<((u32, u32), Pixels)>,
  restore: Restore,
  cache: PathBuf,
  notes_at: Option<PathBuf>,
  base: Option<[u8; 32]>,
  destination: recovery::Destination,
  edits: Edits,
  live: LiveText,
  languages: Option<String>,
}

enum Stage {
  Script { picture: PathBuf, base: PathBuf },
  Transcript,
}

enum Recognition<'a> {
  Script {
    picture: &'a Path,
    base: &'a Path,
  },
  Transcript {
    picture: &'a Path,
    base: &'a Path,
    languages: &'a str,
  },
}

enum LiveText {
  Unasked,
  Recognizing {
    section: u32,
    running: BoundToParent,
    out: PathBuf,
    stage: Stage,
  },
  Read {
    section: u32,
    paragraphs: Vec<Paragraph>,
  },
}

enum Marking {
  Select,
  Draw,
  Erase,
}

impl Marking {
  fn start(tool: Tool) -> Result<Option<Self>, Never> {
    Ok(match tool {
      Tool::Read => None,
      Tool::Highlight | Tool::Text => Some(Self::Select),
      Tool::Pen => Some(Self::Draw),
      Tool::Eraser => Some(Self::Erase),
    })
  }
}

enum View {
  Library,
  Reader(Box<Reader>),
}

struct App {
  drafts: window::Recovery<recovery::Draft>,
  controls: Controls,
  library: Library,
  view: View,
  wearing: Wearing,
  appearance: Appearance,
  pointer_down: Option<Point<i32>>,
  pointer_at: Option<Point<i32>>,
  pinch: Option<Pinch>,
  annotations: Annotations,
  keyboard: fn(AutomaticAction) -> Result<(), Never>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pinch {
  from: TextSize,
  by: TextScale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zoom {
  ZoomedOut,
  ZoomedIn,
}

const OPEN_LIBRARY: Flag = Flag {
  spelling: "--library",
  takes: Takes::None,
  about: "open the library",
};
const AT: Flag = Flag {
  spelling: "--resume-at",
  takes: Takes::Value("SECTION:FRACTION:PERCENT"),
  about: "open a book at a location saved by the desktop session",
};

fn saved_location(text: &str) -> Result<Option<Location>, Never> {
  let mut fields = text.split(':');
  let saved = match (fields.next(), fields.next(), fields.next(), fields.next()) {
    (Some(section), Some(fraction), Some(percent), None) => SavedLocation {
      section,
      fraction,
      percent,
    },
    _ => return Ok(None),
  };

  Ok(match saved.restore() {
    Ok(location) => Some(location),
    Err(fault) => {
      console_core_logging::warn!("books: reading saved position: {fault}");
      None
    }
  })
}

const COMMAND: Command = Command {
  name: env!("CARGO_BIN_NAME"),
  about: "the library, and the book open on it; with nothing, the book that was open when it was left",
  flags: &[OPEN_LIBRARY, AT],
  operands: Operands::Optional("BOOK"),
};

fn main() -> ExitCode {
  let arguments: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = window::open::<App>(&arguments, InternalProgram::Books, &COMMAND);
  code
}

impl Document for App {
  const TITLE: &'static str = "Books";
  type Snapshot = recovery::Draft;

  fn recovery(&mut self) -> &mut window::Recovery<Self::Snapshot> {
    &mut self.drafts
  }

  fn snapshot(&self) -> Result<Option<Self::Snapshot>, Never> {
    let reader = match &self.view {
      View::Reader(reader) => reader,
      View::Library => return Ok(None),
    };

    match reader.edits {
      Edits::Unsaved => {
        let Ok(markdown) = notes::serialize(&reader.book.title, &self.annotations.notes);
        Ok(Some(recovery::Draft {
          book: reader.book.path.as_os_str().as_bytes().to_vec(),
          base: reader.base,
          markdown,
        }))
      }
      Edits::Saved => Ok(None),
    }
  }

  fn start(launch: Launch) -> Result<Self, Never> {
    let Ok(appearance) = Appearance::current();
    let Ok(library) = Library::of(launch.home);
    let Ok(annotations) = Annotations::empty();
    let Ok(name) = InternalProgram::Books.name();
    let Ok(controls) = Controls::for_application(name);
    let Ok(drafts) = window::Recovery::open();
    let mut app = App {
      drafts,
      controls,
      library,
      view: View::Library,
      wearing: launch.wearing,
      appearance,
      pointer_down: None,
      pointer_at: None,
      pinch: None,
      annotations,
      keyboard: |action| remote::LocalKeyboard::run(remote::apply_automatic(action)),
    };

    let line = launch.line;
    let Ok(operands) = line.operands();
    let Ok(at) = line.value(AT);
    let Ok(library_open) = line.presence(OPEN_LIBRARY);

    match (operands.first(), library_open) {
      (Some(asked), _) => {
        let Ok(location) = at.map(saved_location).transpose();
        let Ok(()) = app.open_path_at(Path::new(asked), location.flatten());
      }
      (None, Presence::Absent) => {
        let Ok(()) = app.resume_open_book();
      }
      (None, Presence::Present) => {}
    }

    Ok(app)
  }

  fn clipboard(&self) -> Result<&field::clipboard::Clipboard, Never> {
    Ok(&self.library.edit_menu.clipboard)
  }

  fn position(&self) -> Result<Vec<String>, Never> {
    self.session_arguments()
  }

  fn drive(&mut self, surface: &mut Surface, session: &mut Session) -> Result<(), SurfaceError> {
    let Ok(shelf) = library::books_folder(&self.library.home);
    let Ok(encoded) = console_operating_system::files::file_paths::encode(&shelf);
    let Ok(changes) = console_device_events_client::subscription::LocalSubscriptions::run(
      console_device_events_client::subscription::connect(&[EventGroup::Path(encoded)]),
    );
    let Ok(arriving) = changes.received();

    let drive = window::drive(
      self,
      session,
      Some(WAITING),
      |reader, drawing, update| match update {
        Update::Redraw => draw(reader, drawing),
        Update::None | Update::Exit => Ok(()),
      },
      |reader, drawing, room, physical| {
        let Ok(composed) = reader.search_input(drawing);
        let Ok(input) = merge(physical, composed);
        let updates = [
          reader.search_menu(drawing, room),
          reader.reload_appearance(),
          reader.library.reload_if_changed(),
          reader.library.redraw_if_covers_changed(),
          receive(&mut reader.library, arriving),
          reader.poll_live_text(),
        ];
        let Ok(changed) = updates
          .into_iter()
          .try_fold(Update::None, |previous, Ok(update)| merge(previous, update));
        let next = match (input, changed) {
          (Update::Exit, _) => Update::Exit,
          (Update::Redraw, _) | (Update::None, Update::Redraw) => Update::Redraw,
          (Update::None, Update::None | Update::Exit) => Update::None,
        };

        Ok(next)
      },
    );
    console_operating_system::Effect::run(drive, surface)
  }

  fn edits(&self) -> Result<Edits, Never> {
    Ok(match &self.view {
      View::Library => Edits::Saved,
      View::Reader(reader) => reader.edits,
    })
  }

  fn finish(&mut self) -> Result<(), Never> {
    let Ok(edits) = self.edits();

    match (edits, &self.annotations.writing) {
      (Edits::Unsaved, Some(_)) => (self.keyboard)(AutomaticAction::Close),
      (Edits::Unsaved, None) => Ok(()),
      (Edits::Saved, _) => {
        let Ok(_update) = self.annotate(AnnotationEvent::Left);
        Ok(())
      }
    }
  }
}

fn receive(library: &mut Library, arriving: &Receiver<Received>) -> Result<Update, Never> {
  let landed = arriving.try_iter().find_map(|received| match received {
    Received::Event(change) => Some(change),
    Received::Connected => None,
  });

  match landed {
    Some(change) => library.apply_change(&change),
    None => Ok(Update::None),
  }
}

fn catalogue_path(home: &Path) -> Result<PathBuf, Never> {
  let Ok(cache) = library::cache_folder(home);

  Ok(cache.join(library::CATALOGUE))
}

fn modified(at: &Path) -> Result<Option<SystemTime>, Never> {
  Ok(
    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata(at),
    )
    .and_then(|found| found.modified())
    {
      Ok(when) => Some(when),
      Err(_absent) => None,
    },
  )
}

enum CatalogueCoverage {
  MissingBooks,
  Complete,
}

impl From<bool> for CatalogueCoverage {
  fn from(unseen: bool) -> Self {
    match unseen {
      true => Self::MissingBooks,
      false => Self::Complete,
    }
  }
}

enum Modification {
  Yes,
  No,
}

impl From<bool> for Modification {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl Library {
  fn of(home: PathBuf) -> Result<Library, Never> {
    let Ok(at) = progress::path(&home);
    let Ok(contents) = LocalFiles::run(console_operating_system_atomic_writes::read(&at));

    let locations = match contents.text() {
      Ok(Some(contents_2)) => {
        let Ok(read) = progress::parse(&contents_2);

        read
      }
      Ok(None) | Err(_) => BTreeMap::new(),
    };

    let Ok(covers) = pictures::store();

    let mut library = Library {
      home,
      books: library::Shelf::default(),
      locations,
      catalogue_changed: None,
      covers,
      covers_changed: None,
      search: TextField::default(),
      edit_menu: field::menu::FieldMenu::default(),
      search_focus: SearchFocus::Covers,
      selected: 0,
      scroll: ScrollOffset::default(),
    };

    let Ok(()) = library.reload();

    Ok(library)
  }

  fn reload(&mut self) -> Result<(), Never> {
    let Ok(folder) = library::books_folder(&self.home);
    let Ok(at) = catalogue_path(&self.home);
    let Ok(catalogue) = LocalFiles::run(library::catalogue(&at));
    let Ok(names) = LocalFiles::run(library::names(&folder));
    let Ok(books) = library::books(&folder, &names, &catalogue);
    let unseen = books.iter().any(|book| !catalogue.contains_key(&book.name));

    let Ok(shelf) = library::Shelf::new(books);
    self.books = shelf;
    let Ok(changed) = modified(&at);

    self.catalogue_changed = changed;

    match CatalogueCoverage::from(unseen) {
      CatalogueCoverage::MissingBooks => {
        let Ok(()) = spawn_detached(InternalProgram::BooksCatalogue, &[]);
      }
      CatalogueCoverage::Complete => {}
    }

    Ok(())
  }

  fn reload_if_changed(&mut self) -> Result<Update, Never> {
    let Ok(at) = catalogue_path(&self.home);
    let Ok(changed) = modified(&at);

    Ok(match changed.cmp(&self.catalogue_changed) {
      core::cmp::Ordering::Equal => Update::None,
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
        let Ok(()) = self.reload();

        Update::Redraw
      }
    })
  }

  fn redraw_if_covers_changed(&mut self) -> Result<Update, Never> {
    let changed = match &self.covers {
      Some(at) => {
        let Ok(changed) = modified(at);

        changed
      }
      None => None,
    };

    Ok(match changed.cmp(&self.covers_changed) {
      core::cmp::Ordering::Equal => Update::None,
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
        self.covers_changed = changed;

        Update::Redraw
      }
    })
  }

  fn apply_change(&mut self, change: &Change) -> Result<Update, Never> {
    let Ok(folder) = library::books_folder(&self.home);

    Ok(
      match (
        &change.event_group,
        Path::new(&change.text).starts_with(&folder),
      ) {
        (EventGroup::Path(_), true) => {
          let Ok(()) = self.reload();

          Update::Redraw
        }
        (EventGroup::Path(_), false)
        | (
          EventGroup::Compositor
          | EventGroup::Sound
          | EventGroup::Network
          | EventGroup::Wifi
          | EventGroup::Bluetooth
          | EventGroup::Battery
          | EventGroup::Notifications
          | EventGroup::Units
          | EventGroup::Default(_)
          | EventGroup::KeyboardShortcuts
          | EventGroup::Player,
          _,
        ) => Update::None,
      },
    )
  }

  fn visible_books(&self) -> Result<Vec<&Book>, Never> {
    let Ok(query) = self.search.text();
    self.books.search(query)
  }

  fn save_location(&mut self, name: &str, location: Location) -> Result<(), Never> {
    self.locations.insert(name.to_string(), location);

    let Ok(at) = progress::path(&self.home);
    let Ok(text) = progress::serialize(&self.locations);

    match LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
      &at,
      text.as_bytes(),
    )) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("books: where this book was left was not kept: {fault}");
      }
    }

    Ok(())
  }
}

fn spawn_detached(program: InternalProgram, arguments: &[&str]) -> Result<(), Never> {
  let Ok(mut command) =
    console_device_internal_programs::LocalInternalPrograms::run(program.command());

  command.args(arguments).stdout(std::process::Stdio::null());

  match console_program_lifetime::Effect::run(console_program_lifetime::let_go(), &mut command) {
    Ok(_let_go) => {}
    Err(fault) => {
      let Ok(name) = program.name();

      eprintln!("books: {name} would not start: {fault}");
    }
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
  Library,
  Reader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
  Book(u32),
  BookStore,
}

fn direction(motion: Motion) -> Result<Direction, Never> {
  Ok(match motion {
    Motion::Left => Direction::Left,
    Motion::Right => Direction::Right,
    Motion::Up => Direction::Up,
    Motion::Down => Direction::Down,
  })
}

impl App {
  fn screen(&self) -> Result<Screen, Never> {
    Ok(match &self.view {
      View::Library => Screen::Library,
      View::Reader(_) => Screen::Reader,
    })
  }

  fn session_arguments(&self) -> Result<Vec<String>, Never> {
    let reader = match &self.view {
      View::Reader(matched_reader) => matched_reader,
      View::Library => return Ok(vec![OPEN_LIBRARY.spelling.to_owned()]),
    };

    let Ok(absolute) = session_path(&reader.book.path);
    let path = match absolute {
      Some(path) => path,
      None => return Ok(Vec::new()),
    };

    let Ok(Location {
      section,
      fraction,
      percent,
    }) = reader.location();

    Ok(vec![
      path,
      AT.spelling.to_owned(),
      format!("{section}:{fraction}:{percent}"),
    ])
  }

  fn resume_open_book(&mut self) -> Result<(), Never> {
    let Ok(open) = progress::open_path(&self.library.home);

    match LocalFiles::run(console_operating_system_atomic_writes::read_bytes(&open)) {
      Ok(previous) => {
        let Ok(named) = Self::resume_open_book_named(&previous);
        self.open_path(Path::new(named))
      }
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        core::cmp::Ordering::Equal => Ok(()),
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
          console_core_logging::warn!("books: reading {}: {fault}", open.display());
          Ok(())
        }
      },
    }
  }

  fn resume_open_book_named(previous: &[u8]) -> Result<&OsStr, Never> {
    Ok(match std::str::from_utf8(previous) {
      Ok(text) => OsStr::new(text.trim_end()),
      Err(_path_is_not_utf8) => OsStr::from_bytes(previous),
    })
  }

  fn open_path(&mut self, at: &Path) -> Result<(), Never> {
    self.open_path_at(at, None)
  }

  fn open_path_at(&mut self, at: &Path, location: Option<Location>) -> Result<(), Never> {
    let name = match at.file_name().and_then(|name| name.to_str()) {
      Some(name) => name.to_string(),
      None => return Ok(()),
    };

    let Ok(format) = library::format_of(&name);

    let format_3 = match format {
      Some(format_2) => format_2,
      None => {
        eprintln!(
          "books: {}: this is not a book this reader opens",
          at.display()
        );

        return Ok(());
      }
    };

    let Ok(title) = console_core_file_names::title(&name);

    self.open_book_at(
      Book {
        path: at.to_path_buf(),
        name,
        format: format_3,
        title,
        cover: None,
      },
      location,
    )
  }

  fn open_book(&mut self, book: Book) -> Result<(), Never> {
    self.open_book_at(book, None)
  }

  fn open_book_at(&mut self, book: Book, at: Option<Location>) -> Result<(), Never> {
    let location = at.or_else(|| self.library.locations.get(&book.name).copied());
    let Ok(cache) = library::cache_folder(&self.library.home);
    let Ok(notes_at) = notes::path(&self.library.home, &book.title);

    let Ok(open) = progress::open_path(&self.library.home);
    let held = book.path.as_os_str().as_bytes().to_vec();

    match Reader::open(book, location, Stored { cache, notes_at }, self.appearance) {
      Ok(mut reader) => {
        let Ok(notes) = self.recovered_notes(&mut reader);

        self.view = View::Reader(Box::new(reader));

        let Ok(_update) = self.annotate(AnnotationEvent::Loaded(notes));

        match LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
          &open, &held,
        )) {
          Ok(()) => {}
          Err(fault) => {
            console_core_logging::warn!("books: which book is open was not kept: {fault}")
          }
        }
      }
      Err(fault) => eprintln!("books: {fault}"),
    }

    Ok(())
  }

  fn recovered_notes(&mut self, reader: &mut Reader) -> Result<Vec<Note>, Never> {
    let Ok(notes) = reader.read_notes();
    Ok(
      match recovery::offer(&mut self.drafts, &self.library.home, reader, window::review) {
        Ok(Some(draft)) => draft,
        Ok(None) => notes,
        Err(fault) => {
          console_core_logging::warn!("Books recovery unavailable: {fault}");
          notes
        }
      },
    )
  }

  fn close_book(&mut self) -> Result<Update, Never> {
    let Ok(_update) = self.annotate(AnnotationEvent::Left);

    self.put_book_away()
  }

  fn put_book_away(&mut self) -> Result<Update, Never> {
    let Ok(edits) = self.edits();
    let Ok(answer) = edits.confirm_close();

    match answer {
      ActionOutcome::Stay => return Ok(Update::Redraw),
      ActionOutcome::Close => match self.drafts.discard() {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("Books could not retire the annotation draft: {fault}");
          return Ok(Update::Redraw);
        }
      },
    }

    let Ok(open) = progress::open_path(&self.library.home);

    self.view = View::Library;

    Self::put_open(&open)
  }

  fn put_open(open: &PathBuf) -> Result<Update, Never> {
    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(open),
    ) {
      Ok(()) => {}
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => {}
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          eprintln!("books: {}: {fault}", open.display())
        }
      },
    }

    Ok(Update::Redraw)
  }

  fn library_key_pressed(
    &mut self,
    physical: PhysicalKeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    match self.library.search_focus {
      SearchFocus::Field(_) => {
        let Ok(area) = search_field(room);
        let Ok(handled) = self.library.edit_menu.key(
          &mut self.library.search,
          physical.translated,
          (area.origin, room),
        );

        match handled {
          Some(typed) => return self.menu_edited(typed),
          None => {}
        }
      }
      SearchFocus::Covers => {}
    }

    let Ok(search) = self.search_state();
    let Ok(command) = self.controls.library(physical, search);
    self.library_command(command, room)
  }

  fn search_state(&self) -> Result<input::Search, Never> {
    let Ok(text) = self.library.search.text();
    Ok(match (&self.library.search_focus, text.len()) {
      (SearchFocus::Field(_), _) => input::Search::Editing,
      (SearchFocus::Covers, 0) => input::Search::Empty,
      (SearchFocus::Covers, 1..) => input::Search::Filtered,
    })
  }

  fn library_command(
    &mut self,
    command: Option<LibraryKey>,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    match command {
      Some(LibraryKey::Open) => self.activate_cover(Activation::Focused),
      Some(LibraryKey::Exit) => Ok(Update::Exit),
      Some(LibraryKey::Move(motion)) => {
        let Ok(next) = direction(motion);
        self.library.search_focus = SearchFocus::Covers;
        self.move_selection(next, room)
      }
      Some(edit) => self.search_command(edit),
      None => Ok(Update::None),
    }
  }

  fn search_command(&mut self, command: LibraryKey) -> Result<Update, Never> {
    self.library.search_focus = match command {
      LibraryKey::Search => SearchFocus::Field(None),
      LibraryKey::Leave => SearchFocus::Covers,
      LibraryKey::Edit(press) => return self.edit_search(press),
      LibraryKey::Move(_) | LibraryKey::Open | LibraryKey::Exit => return Ok(Update::None),
    };
    Ok(Update::Redraw)
  }

  fn edit_search(&mut self, press: KeyPress) -> Result<Update, Never> {
    let Ok(edited) = self.library.search.typed_press(press);

    match edited {
      console_input_text::Typed::Edited => {
        self.library.search_focus = SearchFocus::Field(None);
        self.reset_selection()
      }
      console_input_text::Typed::Moved => Ok(Update::Redraw),
      console_input_text::Typed::None => Ok(Update::None),
    }
  }

  fn menu_edited(&mut self, typed: console_input_text::Typed) -> Result<Update, Never> {
    match typed {
      console_input_text::Typed::Edited => {
        self.library.search_focus = SearchFocus::Field(None);
        self.reset_selection()
      }
      console_input_text::Typed::Moved | console_input_text::Typed::None => Ok(Update::Redraw),
    }
  }

  fn search_menu(&mut self, surface: &mut Surface, room: Size<u32>) -> Result<Update, Never> {
    let Ok(place) = self.search_menu_place(room);
    let Ok(update) = self
      .library
      .edit_menu
      .poll(surface, &mut self.library.search, place);

    match update {
      field::menu::Update::Focus => {
        self.library.search_focus = SearchFocus::Field(None);
        self.pointer_down = None;
        Ok(Update::Redraw)
      }
      field::menu::Update::Redraw => Ok(Update::Redraw),
      field::menu::Update::Edited => self.menu_edited(console_input_text::Typed::Edited),
      field::menu::Update::None => Ok(Update::None),
    }
  }

  fn search_menu_place(
    &mut self,
    room: Size<u32>,
  ) -> Result<Option<(console_core_geometry::Rectangle<i32>, Size<u32>)>, Never> {
    Ok(match self.view {
      View::Library => {
        let Ok(area) = search_field(room);
        Some((area, room))
      }
      View::Reader(_) => None,
    })
  }

  fn search_input(&mut self, surface: &mut Surface) -> Result<Update, Never> {
    let Ok(changes) = surface.text_input_changes();
    let mut update = Update::None;

    for change in changes {
      let Ok(()) = self.library.edit_menu.cancel();
      let Ok(changed) = self.compose_search(change);
      let Ok(merged) = merge(update, changed);
      update = merged;
    }

    Ok(update)
  }

  fn compose_search(&mut self, change: TextInputChange) -> Result<Update, Never> {
    match (&self.view, &mut self.library.search_focus) {
      (View::Library, SearchFocus::Field(preedit)) => *preedit = change.preedit,
      (View::Reader(_), _) | (_, SearchFocus::Covers) => return Ok(Update::None),
    }

    let committed = match change.commit.as_deref() {
      Some(committed) => committed,
      None => "",
    };
    let Ok(typed) = self.library.search.apply_input(
      InputDeletion {
        before: change.delete_before,
        after: change.delete_after,
      },
      committed,
    );

    self.after_composition(typed)
  }

  fn after_composition(&mut self, typed: console_input_text::Typed) -> Result<Update, Never> {
    match typed {
      console_input_text::Typed::Edited => self.reset_selection(),
      console_input_text::Typed::Moved | console_input_text::Typed::None => Ok(Update::Redraw),
    }
  }

  fn reset_selection(&mut self) -> Result<Update, Never> {
    self.library.selected = 0;
    self.library.scroll = ScrollOffset::default();

    Ok(Update::Redraw)
  }

  fn move_selection(&mut self, direction: Direction, room: Size<u32>) -> Result<Update, Never> {
    let Ok(grid) = grid::layout(room);
    let Ok(visible) = self.library.visible_books();
    let Ok(count) = fitted::<_, u32>(visible.len());
    let selection = Selection {
      index: self.library.selected,
      count: count.within_limits_add(1),
    };
    let Ok(selected) = grid::step_selection(selection, grid.columns, direction);
    let Ok(scroll) = grid::scroll_offset(grid, selected, self.library.scroll);

    self.library.selected = selected;
    self.library.scroll = scroll;

    Ok(Update::Redraw)
  }

  fn selected_item(&self) -> Result<Item, Never> {
    let Ok(visible) = self.library.visible_books();
    let Ok(count) = fitted::<_, u32>(visible.len());

    Ok(match self.library.selected.cmp(&count) {
      core::cmp::Ordering::Less => Item::Book(self.library.selected),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => Item::BookStore,
    })
  }

  fn activate(&mut self, item: Item) -> Result<Update, Never> {
    match item {
      Item::Book(at) => {
        let Ok(visible) = self.library.visible_books();
        let Ok(at_2) = console_core_number_conversion::index(at);
        let book = visible.get(at_2).map(|book| (*book).clone());

        match book {
          Some(book_2) => {
            let Ok(()) = self.open_book(book_2);
          }
          None => {}
        }
      }
      Item::BookStore => {
        let Ok(()) = spawn_detached(InternalProgram::Downloads, &[STORE_TAB]);
      }
    }

    Ok(Update::Redraw)
  }

  fn reader_key_pressed(
    &mut self,
    press: PhysicalKeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    match Typing::from(self.annotations.writing.is_some()) {
      Typing::Yes => return self.write_key(press),
      Typing::No => {}
    }

    let Ok(command) = self.controls.page(press);
    self.reading_command(command, room)
  }

  fn reading_command(
    &mut self,
    command: Option<PageKey>,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    match command {
      Some(PageKey::Tools) => self.annotate(AnnotationEvent::Walked),
      Some(PageKey::Back) => self.reader_key_pressed_page(),
      Some(action) => self.page_action(action, room),
      None => Ok(Update::None),
    }
  }

  fn page_action(&mut self, action: PageKey, room: Size<u32>) -> Result<Update, Never> {
    match (self.annotations.tool, action) {
      (Tool::Highlight | Tool::Text, PageKey::Up) => self.move_cursor(Turn::Back),
      (Tool::Highlight | Tool::Text, PageKey::Down) => self.move_cursor(Turn::Forward),
      (tool @ (Tool::Highlight | Tool::Text), PageKey::Activate) => self.mark_cursor(tool),
      (_, page) => self.page_motion(page, room),
    }
  }

  fn page_motion(&mut self, action: PageKey, room: Size<u32>) -> Result<Update, Never> {
    let turn = match action {
      PageKey::Previous | PageKey::Up => Turn::Back,
      PageKey::Next | PageKey::Down | PageKey::Activate => Turn::Forward,
      PageKey::Back | PageKey::Tools => return Ok(Update::None),
    };
    self.reader_action(Activation::Focused, Some(Control::Turn(turn)), room)
  }

  fn reader_key_pressed_page(&mut self) -> Result<Update, Never> {
    let Ok(page) = self.visible();

    match page {
      Some(page_2) => self.annotate(AnnotationEvent::Backed(page_2)),
      None => self.close_book(),
    }
  }

  fn write_key(&mut self, press: PhysicalKeyPress) -> Result<Update, Never> {
    let Ok(written) = self.controls.writing(press);
    let typed = written.map(|edit| match edit {
      Writing::Finish => Typed::Finished,
      Writing::Delete => Typed::Backspace,
      Writing::DeleteWord => Typed::BackspaceWord,
      Writing::Newline => Typed::Newline,
      Writing::Character(letter) => Typed::Letter(letter),
    });
    self.write_typed(typed)
  }

  fn write_typed(&mut self, typed: Option<Typed>) -> Result<Update, Never> {
    match typed {
      Some(typed_2) => self.annotate(AnnotationEvent::Typed(typed_2)),
      None => Ok(Update::None),
    }
  }

  fn visible(&self) -> Result<Option<Visible>, Never> {
    match &self.view {
      View::Reader(reader) => reader.visible().map(Some),
      View::Library => Ok(None),
    }
  }

  fn annotate(&mut self, event: AnnotationEvent) -> Result<Update, Never> {
    let Ok(empty) = Annotations::empty();
    let state = std::mem::replace(&mut self.annotations, empty);
    let Ok(transition) = Annotating::transition(state, event);
    self.annotations = transition.state;
    let mut update = Update::Redraw;

    for effect in transition.effects {
      let Ok(change) = self.annotation_effect(effect);
      let Ok(merged) = merge(update, change);
      update = merged;
    }

    Ok(update)
  }

  fn annotation_effect(&mut self, effect: AnnotationEffect) -> Result<Update, Never> {
    match effect {
      AnnotationEffect::Save(notes) => {
        let Ok(()) = self.save_notes(&notes);
      }
      AnnotationEffect::ShowKeyboard => {
        let Ok(()) = (self.keyboard)(AutomaticAction::Open);
      }
      AnnotationEffect::HideKeyboard => {
        let Ok(()) = (self.keyboard)(AutomaticAction::Close);
      }
      AnnotationEffect::Back => return self.put_book_away(),
    }

    Ok(Update::None)
  }

  fn save_notes(&mut self, notes: &[Note]) -> Result<(), Never> {
    match &mut self.view {
      View::Reader(reader) => reader.save_notes(notes),
      View::Library => Ok(()),
    }
  }

  fn move_cursor(&mut self, way: Turn) -> Result<Update, Never> {
    let Ok(page) = self.visible();

    match page {
      Some(page_2) => self.annotate(AnnotationEvent::Picked { way, page: page_2 }),
      None => Ok(Update::None),
    }
  }

  fn mark_cursor(&mut self, tool: Tool) -> Result<Update, Never> {
    let (reader, block) = match (&self.view, self.annotations.cursor) {
      (View::Reader(reader), Some(block)) => (reader, block),
      (View::Library, _) | (_, None) => return Ok(Update::None),
    };
    let Ok(made) = reader.mark_block(tool, block);

    match made {
      Some(made_2) => self.annotate(AnnotationEvent::Made(made_2)),
      None => Ok(Update::None),
    }
  }

  fn turn_page(&mut self, turn: Turn, room: Size<u32>) -> Result<Update, Never> {
    let reader = match &mut self.view {
      View::Reader(reader) => reader,
      View::Library => return Ok(Update::None),
    };

    let Ok(()) = reader.ensure_layout(room);
    let Ok(destination) = reader.turn(turn, room);

    match destination {
      Destination::AtEnd => return Ok(Update::None),
      Destination::Page(_) | Destination::Section { .. } => {}
    }

    let Ok(location) = reader.location();
    let name = reader.book.name.clone();
    let Ok(()) = self.library.save_location(&name, location);

    self.annotate(AnnotationEvent::Left)
  }

  fn lifted(
    &mut self,
    from: Point<i32>,
    to: Point<i32>,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    let Ok(screen) = self.screen();
    let Ok(swiped) = reading::swipe(from, to);

    match (screen, swiped) {
      (Screen::Reader, Some(turn)) => self.turn_page(turn, room),
      (Screen::Reader, None) | (Screen::Library, _) => self.tap(from, room),
    }
  }

  fn pinched(&mut self, by: TextScale) -> Result<Update, Never> {
    let pinch = match self.pinch {
      Some(pinch) => Pinch {
        by: TextScale(pinch.by.0 * by.0),
        ..pinch
      },
      None => Pinch {
        from: self.appearance.text_size,
        by,
      },
    };

    self.pinch = Some(pinch);

    let Ok(size) = pinch.from.scaled(pinch.by);

    self.resize_text(size)
  }

  fn zoom(&mut self, zoom: Zoom) -> Result<Update, Never> {
    let Ok(size) = match zoom {
      Zoom::ZoomedOut => self.appearance.text_size.smaller(),
      Zoom::ZoomedIn => self.appearance.text_size.larger(),
    };

    self.resize_text(size)
  }

  fn resize_text(&mut self, size: TextSize) -> Result<Update, Never> {
    let reader = match &mut self.view {
      View::Reader(reader) => reader,
      View::Library => return Ok(Update::None),
    };

    let Ok(reflows) = reader.reflows(self.appearance.text_size, size);

    match reflows {
      Modification::Yes => {}
      Modification::No => return Ok(Update::None),
    }

    self.appearance.text_size = size;
    reader.appearance.text_size = size;
    reader.layout_size = Size {
      width: 0,
      height: 0,
    };

    let Ok(()) = size.choose();

    Ok(Update::Redraw)
  }

  fn tap(&mut self, at: Point<i32>, room: Size<u32>) -> Result<Update, Never> {
    let Ok(screen) = self.screen();
    let Ok(corner) = close_area(room);
    let Ok(on_corner) = corner.contains_point(Point {
      x: f64::from(at.x),
      y: f64::from(at.y),
    });

    match (screen, on_corner) {
      (Screen::Library, console_core_geometry::Containment::Inside) => Ok(Update::Exit),
      (Screen::Reader, console_core_geometry::Containment::Inside) => self.close_book(),
      (Screen::Library, console_core_geometry::Containment::Outside) => {
        self.library_tap(at, room)
      }
      (Screen::Reader, console_core_geometry::Containment::Outside) => self.reader_tap(at, room),
    }
  }

  fn reader_tap(&mut self, at: Point<i32>, room: Size<u32>) -> Result<Update, Never> {
    let Ok(on_a_note) = self.note_part_at(at, room);

    match on_a_note {
      Some((spot, NotePart::Icon)) => return self.annotate(AnnotationEvent::Opened(spot)),
      Some((spot, NotePart::Close)) => return self.annotate(AnnotationEvent::Closed(spot)),
      Some((spot, NotePart::Card)) => return self.annotate(AnnotationEvent::Tapped(spot)),
      None => {}
    }

    self.reader_action(Activation::At(at), None, room)
  }

  fn reader_action(
    &mut self,
    activation: Activation<Point<i32>>,
    focused: Option<Control>,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    let Ok(control) = activation.resolve(
      || focused,
      |point| {
        let Ok(hit) = control_at(point, room);

        hit
      },
    );

    match control {
      Some(Control::Close) => self.close_book(),
      Some(Control::Turn(turn)) => self.turn_page(turn, room),
      Some(Control::Zoom(zoom)) => self.zoom(zoom),
      Some(Control::Rail(rail)) => self.press(rail, room),
      None => self.finish_writing(),
    }
  }

  fn finish_writing(&mut self) -> Result<Update, Never> {
    match Typing::from(self.annotations.writing.is_some()) {
      Typing::Yes => self.annotate(AnnotationEvent::Dropped),
      Typing::No => Ok(Update::None),
    }
  }

  fn note_part_at(
    &self,
    at: Point<i32>,
    room: Size<u32>,
  ) -> Result<Option<(Spot, NotePart)>, Never> {
    let reader = match &self.view {
      View::Reader(reader) => reader,
      View::Library => return Ok(None),
    };

    let Ok(frames) = note_frames(reader, &self.annotations, room);

    note_part(&frames, at)
  }

  fn press(&mut self, rail: Rail, room: Size<u32>) -> Result<Update, Never> {
    let reader = match &mut self.view {
      View::Reader(reader) => reader,
      View::Library => return Ok(Update::None),
    };

    let Ok(()) = reader.ensure_layout(room);
    let Ok(page) = reader.visible();

    self.annotate(AnnotationEvent::Pressed { rail, page })
  }

  fn begin_marking(&mut self, at: Point<i32>, room: Size<u32>) -> Result<Update, Never> {
    let Ok(control) = control_at(at, room);
    let Ok(on_a_note) = self.note_part_at(at, room);
    let tool = match (on_a_note, control, self.annotations.tool) {
      (Some((spot, _)), _, Tool::Eraser) => {
        return self.annotate(AnnotationEvent::Touched(Touch::Erasing(Some(
          Target::Note(spot),
        ))));
      }
      (Some(_), _, _) | (None, Some(_), _) => return Ok(Update::None),
      (None, None, tool) => tool,
    };
    let Ok(marking) = Marking::start(tool);

    match marking {
      Some(start) => self.mark_at(start, at, room, AnnotationEvent::Touched),
      None => Ok(Update::None),
    }
  }

  fn continue_marking(&mut self, at: Point<i32>, room: Size<u32>) -> Result<Update, Never> {
    let marking = match self.annotations.gesture {
      Gesture::None => return Ok(Update::None),
      Gesture::Selecting { .. } => Marking::Select,
      Gesture::Drawing(_) => Marking::Draw,
      Gesture::Erasing => Marking::Erase,
    };
    self.mark_at(marking, at, room, AnnotationEvent::Moved)
  }

  fn mark_at(
    &mut self,
    marking: Marking,
    at: Point<i32>,
    room: Size<u32>,
    event: fn(Touch) -> AnnotationEvent,
  ) -> Result<Update, Never> {
    let reader = match &self.view {
      View::Reader(reader) => reader,
      View::Library => return Ok(Update::None),
    };
    let Ok(hit) = reader.marking_touch(marking, &self.annotations.notes, at, room);

    match hit {
      Some(touch) => self.annotate(event(touch)),
      None => Ok(Update::None),
    }
  }

  fn stop_marking(&mut self) -> Result<(), Never> {
    match self.annotations.gesture {
      Gesture::None => {}
      Gesture::Selecting { .. } | Gesture::Drawing(_) | Gesture::Erasing => {
        let Ok(_update) = self.annotate(AnnotationEvent::Dropped);
      }
    }

    Ok(())
  }

  fn finish_marking(&mut self, room: Size<u32>) -> Result<Option<Update>, Never> {
    let Ok(made) = match (&self.view, &self.annotations.gesture, self.annotations.tool) {
      (View::Library, _, _) | (_, Gesture::None, _) => return Ok(None),
      (View::Reader(reader), Gesture::Selecting { from, to }, tool) => {
        reader.made(tool, *from, *to)
      }
      (View::Reader(reader), Gesture::Drawing(stroke), _) => reader.handwriting(
        &self.annotations.notes,
        stroke,
        self.annotations.scope,
        room,
      ),
      (View::Reader(_), Gesture::Erasing, _) => Ok(None),
    };

    self.finish_made(made)
  }

  fn finish_made(&mut self, made: Option<Made>) -> Result<Option<Update>, Never> {
    let event = match made {
      Some(made_2) => AnnotationEvent::Made(made_2),
      None => AnnotationEvent::Dropped,
    };

    self.annotate(event).map(Some)
  }

  fn library_tap(&mut self, at: Point<i32>, room: Size<u32>) -> Result<Update, Never> {
    let Ok(search) = search_field(room);
    let Ok(on_search) = search.contains_point(Point {
      x: f64::from(at.x),
      y: f64::from(at.y),
    });

    match on_search {
      console_core_geometry::Containment::Inside => {
        self.library.search_focus = SearchFocus::Field(None);
        let Ok(()) = spawn_detached(InternalProgram::KeyboardToggle, &[]);
        return Ok(Update::Redraw);
      }
      console_core_geometry::Containment::Outside => {}
    }

    let cleared = match self.library.search_focus {
      SearchFocus::Field(_) => Update::Redraw,
      SearchFocus::Covers => Update::None,
    };
    self.library.search_focus = SearchFocus::Covers;
    let Ok(grid) = grid::layout(room);
    let Ok(visible) = self.library.visible_books();
    let Ok(count) = fitted::<_, u32>(visible.len());
    let Ok(hit) = cover_at(
      grid,
      at,
      Viewport {
        count: count.within_limits_add(1),
        scroll: self.library.scroll,
      },
    );

    let Ok(outcome) = self.activate_cover(Activation::At(hit));
    merge(cleared, outcome)
  }

  fn activate_cover(&mut self, activation: Activation<Option<u32>>) -> Result<Update, Never> {
    let cover = {
      let Ok(optional_cover) = activation.resolve(|| Some(self.library.selected), |hit| hit);

      match optional_cover {
        Some(matched_cover) => matched_cover,
        ::core::option::Option::None => return Ok(Update::None),
      }
    };

    self.library.selected = cover;
    let Ok(item) = self.selected_item();

    self.activate(item)
  }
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
      Screen::Library => self.library_key_pressed(press, room),
      Screen::Reader => self.reader_key_pressed(press, room),
    }
  }

  fn pointer_event(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never> {
    match event {
      PointerEvent::Down { at } => {
        let Ok(at_2) = point_of(at);

        self.pointer_event_for_down(room, at_2)
      }
      PointerEvent::Moved { at } => {
        let Ok(at_3) = point_of(at);

        self.pointer_at = Some(at_3);

        self.continue_marking(at_3, room)
      }
      PointerEvent::Up => {
        self.pinch = None;

        self.pointer_event_for_up(room)
      }
      PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. } => {
        self.interrupt_pointer(event)
      }
      PointerEvent::Scrolled { .. } => Ok(Update::None),
    }
  }
}

impl App {
  fn interrupt_pointer(&mut self, event: PointerEvent) -> Result<Update, Never> {
    self.pointer_down = None;
    let Ok(()) = self.stop_marking();

    match event {
      PointerEvent::Pinched { by } => self.pinched(TextScale(by)),
      PointerEvent::Cancelled | PointerEvent::Left => {
        self.pointer_at = None;
        self.pinch = None;
        Ok(Update::Redraw)
      }
      PointerEvent::Down { .. }
      | PointerEvent::Moved { .. }
      | PointerEvent::Up
      | PointerEvent::Scrolled { .. } => Ok(Update::None),
    }
  }

  fn pointer_event_for_down(
    &mut self,
    room: Size<u32>,
    at_2: Point<i32>,
  ) -> Result<Update, Never> {
    let Ok(handled) = self.library.edit_menu.click(&mut self.library.search, at_2);

    match handled {
      Some(typed) => {
        self.pointer_down = None;
        return self.menu_edited(typed);
      }
      None => {}
    }

    self.pointer_down = Some(at_2);
    self.pointer_at = Some(at_2);

    self.begin_marking(at_2, room)
  }

  fn pointer_event_for_up(&mut self, room: Size<u32>) -> Result<Update, Never> {
    let Ok(finished) = self.finish_marking(room);
    let lifted = (self.pointer_down.take(), self.pointer_at.take());

    match (finished, lifted) {
      (Some(update), _) => Ok(update),
      (None, (Some(from), Some(to))) => self.lifted(from, to, room),
      (None, (Some(from), None)) => self.tap(from, room),
      (None, (None, _)) => Ok(Update::None),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Viewport {
  count: u32,
  scroll: ScrollOffset,
}

fn visible_range(grid: Grid, viewport: Viewport) -> Result<std::ops::Range<u32>, Never> {
  let ScrollOffset(first_row) = viewport.scroll;
  let from = first_row.within_limits_multiply(grid.columns.get());
  let rows = grid.rows_seen.get().within_limits_add(1);
  let past = from
    .within_limits_add(rows.within_limits_multiply(grid.columns.get()))
    .min(viewport.count);

  Ok(from..past)
}

fn cover_panel(grid: Grid, at: Point<i32>) -> Result<Panel, Never> {
  Ok(Panel {
    at,
    size: grid.cover,
    round: Round(6),
    fill: Oklch::BLACK,
    edge: Edge::None,
  })
}

fn cover_at(grid: Grid, at: Point<i32>, viewport: Viewport) -> Result<Option<u32>, Never> {
  let Ok(range) = visible_range(grid, viewport);

  for index in range {
    let Ok(placed) = grid::position(grid, index, viewport.scroll);
    let Ok(panel) = cover_panel(grid, placed);
    let Ok(covers) = panel.covers(at);

    match covers {
      console_panel_user_interface::ui::shapes::Covers::Yes => return Ok(Some(index)),
      console_panel_user_interface::ui::shapes::Covers::No => {}
    }
  }

  Ok(None)
}

fn close_area(room: Size<u32>) -> Result<Area, Never> {
  let Ok(width) = fitted::<u32, i32>(room.width);
  let Ok(header) = strip::window_area(width);
  strip::close_area(header)
}

fn search_field(room: Size<u32>) -> Result<Area, Never> {
  let Ok(width) = fitted::<u32, i32>(room.width);
  let Ok(header) = strip::window_area(width);

  Ok(Area {
    origin: Point {
      y: strip::CONTENT_TOP,
      ..header.origin
    },
    size: Size {
      height: field::HEIGHT,
      ..header.size
    },
  })
}

fn control_at(at: Point<i32>, room: Size<u32>) -> Result<Option<Control>, Never> {
  let Ok(close) = close_area(room);
  let here = Point {
    x: f64::from(at.x),
    y: f64::from(at.y),
  };

  match close.contains_point(here) {
    Ok(console_core_geometry::Containment::Inside) => return Ok(Some(Control::Close)),
    Ok(console_core_geometry::Containment::Outside) => {}
  }

  let Ok(mut controls) = control_at_controls(room);

  for zoom in [Zoom::ZoomedOut, Zoom::ZoomedIn] {
    let Ok(button) = zoom_button(zoom);

    controls.push((button, Control::Zoom(zoom)));
  }

  Ok(
    controls
      .into_iter()
      .find_map(|(panel, control)| match panel.covers(at) {
        Ok(console_panel_user_interface::ui::shapes::Covers::Yes) => Some(control),
        Ok(console_panel_user_interface::ui::shapes::Covers::No) => None,
      }),
  )
}

fn control_at_controls(room: Size<u32>) -> Result<Vec<(Panel, Control)>, Never> {
  let mut controls = Vec::new();

  for (index, rail) in (0_u32..).zip(RAIL) {
    let Ok(button) = rail_button(room, index);

    controls.push((button, Control::Rail(rail)));
  }

  for turn in [Turn::Back, Turn::Forward] {
    let Ok(target) = turn_target(room, turn);

    controls.push((target, Control::Turn(turn)));
  }

  Ok(controls)
}

fn rail_button(room: Size<u32>, index: u32) -> Result<Panel, Never> {
  let Ok(column) = appearance::column(room);
  let Ok(across) = fitted::<u32, i32>(
    column
      .left
      .within_limits_subtract(RAIL_BUTTON)
      .within_limits_divide(2),
  );
  let Ok(down) = fitted::<u32, i32>(
    RAIL_TOP
      .within_limits_add(index.within_limits_multiply(RAIL_BUTTON.within_limits_add(RAIL_GAP))),
  );

  Ok(Panel {
    at: Point { x: across, y: down },
    size: Size {
      width: RAIL_BUTTON,
      height: RAIL_BUTTON,
    },
    round: Round(RAIL_BUTTON.within_limits_divide(2)),
    fill: Oklch::BLACK,
    edge: Edge::None,
  })
}

fn zoom_button(zoom: Zoom) -> Result<Panel, Never> {
  let across = match zoom {
    Zoom::ZoomedOut => 0,
    Zoom::ZoomedIn => CORNER,
  };
  let Ok(across_2) = fitted::<u32, i32>(across);

  Ok(Panel {
    at: Point { x: across_2, y: 0 },
    size: Size {
      width: CORNER,
      height: CORNER,
    },
    round: Round(0),
    fill: Oklch::BLACK,
    edge: Edge::None,
  })
}

fn turn_bar(room: Size<u32>, turn: Turn) -> Result<Panel, Never> {
  let Ok(column) = appearance::column(room);
  let inset = column
    .left
    .within_limits_subtract(TURN_BAR.width)
    .within_limits_divide(2);
  let across = match turn {
    Turn::Back => inset,
    Turn::Forward => room
      .width
      .within_limits_subtract(inset)
      .within_limits_subtract(TURN_BAR.width),
  };
  let Ok(across_2) = fitted::<u32, i32>(across);
  let centered = room
    .height
    .within_limits_subtract(TURN_BAR.height)
    .within_limits_divide(2);
  let Ok(rail) = fitted::<_, u32>(RAIL.len());
  let under_the_rail = RAIL_TOP
    .within_limits_add(rail.within_limits_multiply(RAIL_BUTTON.within_limits_add(RAIL_GAP)))
    .within_limits_add(TURN_BAR.height.within_limits_divide(2));
  let Ok(down) = fitted::<u32, i32>(centered.max(under_the_rail));

  Ok(Panel {
    at: Point {
      x: across_2,
      y: down,
    },
    size: TURN_BAR,
    round: Round(11),
    fill: Oklch::BLACK,
    edge: Edge::None,
  })
}

fn turn_target(room: Size<u32>, turn: Turn) -> Result<Panel, Never> {
  let Ok(column) = appearance::column(room);
  let Ok(bar) = turn_bar(room, turn);
  let tall = TURN_BAR.height.within_limits_multiply(2);
  let Ok(lift) = fitted::<u32, i32>(TURN_BAR.height.within_limits_divide(2));
  let across = match turn {
    Turn::Back => 0,
    Turn::Forward => column.left.within_limits_add(column.width),
  };
  let Ok(across_2) = fitted::<u32, i32>(across);

  Ok(Panel {
    at: Point {
      x: across_2,
      y: bar.at.y.within_limits_subtract(lift),
    },
    size: Size {
      width: room
        .width
        .within_limits_subtract(column.width)
        .within_limits_divide(2),
      height: tall,
    },
    ..bar
  })
}

fn text_height(room: Size<u32>) -> Result<u32, Never> {
  Ok(
    room
      .height
      .within_limits_subtract(READING_EDGE.within_limits_multiply(2))
      .within_limits_subtract(24),
  )
}

fn chapter_blocks(book: &OpenPublication, section: u32) -> Result<Vec<Block>, Never> {
  let Ok(at) = console_core_number_conversion::index(section);

  Ok(
    match book
      .publication
      .chapters
      .get(at)
      .map(|chapter| book.archive.text(chapter))
    {
      Some(Ok(text)) => {
        let Ok(blocks) = flow::blocks(&text);

        blocks
      }
      Some(Err(fault)) => vec![Block::Paragraph(format!(
        "This chapter could not be read: {fault}"
      ))],
      None => Vec::new(),
    },
  )
}

fn paginate_chapter(
  blocks: &[Block],
  room: Size<u32>,
  appearance: Appearance,
) -> Result<Vec<Page>, Never> {
  let Ok(column) = appearance::column(room);
  let Ok(height) = text_height(room);
  let Ok(line) = appearance.line_height(Style::Body);
  let Ok(heading) = appearance.line_height(Style::Heading);
  let layout = Layout {
    height,
    line_height: line,
    heading_height: heading,
  };

  let wrap = |text: &str, style: Style| -> Vec<String> {
    let Ok((font, weight)) = appearance.styled(style);
    let Ok(lines) = console_panel_user_interface::ui::painting::wrapped(
      Run {
        said: text,
        weight,
        width: column.width,
      },
      &font,
    );

    lines
  };

  pages::paginate(blocks, layout, &wrap)
}

fn document_page_count(at: &Path) -> Result<u32, BookError> {
  let document =
    console_operating_system_atomic_writes::LocalFiles::run(portable_document::opened(at))
      .map_err(|fault| BookError::Document(at.to_path_buf(), fault))?;
  let Ok(pages) = document.page_count();

  Ok(pages.max(1))
}

fn through_page(pages: &[Page], page: u32) -> Result<Fraction, Never> {
  let Ok(page_2) = console_core_number_conversion::index(page);
  let (before, total) =
    pages
      .iter()
      .enumerate()
      .fold((0_u64, 0_u64), |(before, total), (at, each)| {
        let Ok(letters) = pages::letters(each);

        match at.cmp(&page_2) {
          core::cmp::Ordering::Less => (
            before.within_limits_add(letters),
            total.within_limits_add(letters),
          ),
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
            (before, total.within_limits_add(letters))
          }
        }
      });

  progress::through_text(progress::Reached { before, total })
}

struct Stored {
  cache: PathBuf,
  notes_at: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restore {
  None,
  Edge(End),
  Fraction(Fraction),
}

enum TextHit {
  Inside,
  Outside,
}

impl From<bool> for TextHit {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

impl Content {
  fn open_book(book: &Book) -> Result<Self, BookError> {
    match book.format {
      Format::Publication => open::publication(&book.path).map(|opened| Self::Publication {
        book: opened,
        blocks: Vec::new(),
        pages: Vec::new(),
      }),
      Format::PortableDocument => {
        document_page_count(&book.path).map(|pages| Self::PortableDocument { pages })
      }
      Format::Comic => open::comic(&book.path).map(Self::Comic),
    }
  }
}

impl Restore {
  fn before_layout(self, pages: &[Page], page: u32) -> Result<Self, Never> {
    match self {
      Self::None => through_page(pages, page).map(Self::Fraction),
      Self::Edge(_) | Self::Fraction(_) => Ok(self),
    }
  }
}

impl Reader {
  fn open(
    book: Book,
    location: Option<Location>,
    kept: Stored,
    appearance: Appearance,
  ) -> Result<Reader, BookError> {
    let content = Content::open_book(&book)?;

    let (section, restore) = match location {
      Some(saved) => (saved.section, Restore::Fraction(saved.fraction)),
      None => (0, Restore::None),
    };

    let mut reader = Reader {
      book,
      content,
      section: 0,
      page: 0,
      layout_size: Size {
        width: 0,
        height: 0,
      },
      appearance,
      cached_picture: None,
      restore,
      cache: kept.cache,
      notes_at: Some(kept.notes_at),
      base: None,
      destination: recovery::Destination::Original,
      edits: Edits::Saved,
      live: LiveText::Unasked,
      languages: None,
    };

    let Ok(sections) = reader.sections();

    reader.section = section.min(sections.within_limits_subtract(1));

    Ok(reader)
  }

  fn sections(&self) -> Result<u32, Never> {
    let Ok(count) = match &self.content {
      Content::Publication { book, .. } => fitted::<_, u32>(book.publication.chapters.len()),
      Content::PortableDocument { pages } => Ok(*pages),
      Content::Comic(comic) => fitted::<_, u32>(comic.pages.len()),
    };

    Ok(count)
  }

  fn pages(&self) -> Result<u32, Never> {
    match &self.content {
      Content::Publication { pages, .. } => fitted::<_, u32>(pages.len()),
      Content::PortableDocument { .. } | Content::Comic(_) => Ok(1),
    }
  }

  fn letters(&self) -> Result<Vec<u64>, Never> {
    Ok(match &self.content {
      Content::Publication { pages, .. } => pages
        .iter()
        .map(|page| {
          let Ok(letters) = pages::letters(page);

          letters
        })
        .collect(),
      Content::PortableDocument { .. } | Content::Comic(_) => vec![1],
    })
  }

  fn ensure_layout(&mut self, room: Size<u32>) -> Result<(), Never> {
    match &mut self.content {
      Content::Publication {
        book,
        blocks,
        pages,
      } => {
        match (self.layout_size == room, pages.is_empty()) {
          (true, false) => return Ok(()),
          (true, true) | (false, _) => {}
        }

        let Ok(kept) = self.restore.before_layout(pages, self.page);
        let Ok(read) = chapter_blocks(book, self.section);
        let Ok(laid) = paginate_chapter(&read, room, self.appearance);

        *blocks = read;
        *pages = laid;
        self.restore = kept;
      }
      Content::PortableDocument { .. } | Content::Comic(_) => {}
    }

    self.layout_size = room;

    self.restore_position()
  }

  fn restore_position(&mut self) -> Result<(), Never> {
    let Ok(pages) = self.pages();

    self.page = match self.restore {
      Restore::None | Restore::Edge(End::First) => 0,
      Restore::Edge(End::Last) => pages.within_limits_subtract(1),
      Restore::Fraction(fraction) => {
        let Ok(letters) = self.letters();
        let Ok(page) = progress::page_holding(fraction, &letters);

        page.min(pages.within_limits_subtract(1))
      }
    };

    self.restore = Restore::None;

    Ok(())
  }

  fn turn(&mut self, turn: Turn, room: Size<u32>) -> Result<Destination, Never> {
    let Ok(sections) = self.sections();
    let Ok(pages) = self.pages();
    let position = PagePosition {
      section: Position {
        index: self.section,
        count: sections,
      },
      page: Position {
        index: self.page,
        count: pages,
      },
    };
    let Ok(destination) = reading::turn(position, turn);

    match destination {
      Destination::Page(page) => self.page = page,
      Destination::Section { section, end } => {
        self.section = section;
        self.restore = Restore::Edge(end);
        self.layout_size = Size {
          width: 0,
          height: 0,
        };

        let Ok(()) = self.ensure_layout(room);
      }
      Destination::AtEnd => {}
    }

    Ok(destination)
  }

  fn location(&self) -> Result<Location, Never> {
    let Ok(sections) = self.sections();
    let Ok(pages) = self.pages();
    let Ok(fraction) = match &self.content {
      Content::Publication { pages: pages_2, .. } => through_page(pages_2, self.page),
      Content::PortableDocument { .. } | Content::Comic(_) => Ok(Fraction::default()),
    };
    let Ok(read) = progress::fraction(Position {
      index: self.page.within_limits_add(1),
      count: pages,
    });
    let Ok(percent) = progress::percent(
      Position {
        index: self.section,
        count: sections,
      },
      read,
    );

    Ok(Location {
      section: self.section,
      fraction,
      percent,
    })
  }
}

fn text_shape(text: &str, at: Point<i32>, style: TextStyle, ink: Oklch) -> Result<Shape, Never> {
  let Ok(font) = font(SANS, style.size);

  Ok(Shape::Text(Text {
    at,
    width: style.width,
    said: text.to_string(),
    weight: style.weight,
    font,
    ink,
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TextStyle {
  size: u32,
  weight: Weight,
  width: u32,
}

fn offset(at: Point<i32>, by: Point<u32>) -> Result<Point<i32>, Never> {
  let Ok(across) = fitted::<u32, i32>(by.x);
  let Ok(down) = fitted::<u32, i32>(by.y);

  Ok(Point {
    x: at.x.within_limits_add(across),
    y: at.y.within_limits_add(down),
  })
}

fn centered_lines(
  text: &str,
  box_at: Point<i32>,
  box_wide: u32,
  style: TextStyle,
) -> Result<Vec<(String, Point<i32>)>, Never> {
  let Ok(font) = font(SANS, style.size);
  let Ok(lines) = console_panel_user_interface::ui::painting::wrapped(
    Run {
      said: text,
      weight: style.weight,
      width: box_wide,
    },
    &font,
  );
  let Ok(line) = line_height_of(&font, style.weight);
  let mut placed = Vec::new();

  for (row, line_text) in (0u32..).zip(lines.into_iter().take(2)) {
    let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
      Run {
        said: &line_text,
        weight: style.weight,
        width: box_wide,
      },
      &font,
    );
    let left = box_wide
      .within_limits_subtract(measured.width)
      .within_limits_divide(2);
    let Ok(at) = offset(
      box_at,
      Point {
        x: left,
        y: row.within_limits_multiply(line),
      },
    );

    placed.push((line_text, at));
  }

  Ok(placed)
}

fn line_height_of(font: &Font, weight: Weight) -> Result<u32, Never> {
  let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
    Run {
      said: "Ag",
      weight,
      width: 4096,
    },
    font,
  );

  Ok(measured.height)
}

struct CoverItem<'a> {
  book: &'a Book,
  at: Point<i32>,
  highlight: Highlight,
  percent: Option<Percent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Highlight {
  On,
  Off,
}

fn highlight_shape(grid: Grid, at: Point<i32>, fill: Oklch) -> Result<Shape, Never> {
  Ok(Shape::Panel(Panel {
    at: Point {
      x: at.x.within_limits_subtract(5),
      y: at.y.within_limits_subtract(5),
    },
    size: Size {
      width: grid.cover.width.within_limits_add(10),
      height: grid.cover.height.within_limits_add(10),
    },
    round: Round(10),
    fill,
    edge: Edge::None,
  }))
}

impl From<bool> for Highlight {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::On,
      false => Self::Off,
    }
  }
}

fn cover_shapes(
  drawing: &CoverItem<'_>,
  grid: Grid,
  side: Side,
  colors: &Wearing,
) -> Result<Vec<Shape>, Never> {
  let Ok(mut shapes) = cover_shapes_drawing(drawing, grid, colors);

  let pixels = match &drawing.book.cover {
    Some(cover) => {
      let Ok(pixels) = pictures::pixels_at(cover, side);

      pixels
    }
    None => None,
  };

  match pixels {
    Some(pixels_2) => {
      let Ok(picture) = Picture::rectangular(drawing.at, grid.cover, pixels_2);
      shapes.push(Shape::Picture(picture));
    }
    None => {
      let Ok(panel) = cover_panel(grid, drawing.at);

      shapes.push(Shape::Panel(Panel {
        fill: colors.panel,
        ..panel
      }));
    }
  }

  let Ok(title) = title_band(drawing, grid, colors);

  shapes.extend(title);

  let Ok(badge) = percent_badge(drawing, colors);

  shapes.extend(badge);

  Ok(shapes)
}

fn cover_shapes_drawing(
  drawing: &CoverItem<'_>,
  grid: Grid,
  colors: &Wearing,
) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();

  match drawing.highlight {
    Highlight::On => {
      let Ok(shape) = highlight_shape(grid, drawing.at, colors.pink);

      shapes.push(shape)
    }
    Highlight::Off => {}
  }

  Ok(shapes)
}

fn title_band(
  drawing: &CoverItem<'_>,
  grid: Grid,
  colors: &Wearing,
) -> Result<Vec<Shape>, Never> {
  let style = TextStyle {
    size: 13,
    weight: Weight::Bold,
    width: grid.cover.width.within_limits_subtract(12),
  };
  let Ok(font) = font(SANS, style.size);
  let Ok(line) = line_height_of(&font, style.weight);
  let band = line
    .within_limits_multiply(TITLE_LINES)
    .within_limits_add(12);
  let Ok(band_at) = offset(
    drawing.at,
    Point {
      x: 0,
      y: grid.cover.height.within_limits_subtract(band),
    },
  );
  let mut shapes = vec![Shape::Panel(Panel {
    at: band_at,
    size: Size {
      width: grid.cover.width,
      height: band,
    },
    round: Round(0),
    fill: colors.night,
    edge: Edge::None,
  })];
  let Ok(text_at) = offset(band_at, Point { x: 6, y: 6 });
  let Ok(lines) = centered_lines(&drawing.book.title, text_at, style.width, style);

  for (text, at) in lines {
    let Ok(shape) = text_shape(
      &text,
      at,
      TextStyle {
        width: style.width.within_limits_add(8),
        ..style
      },
      colors.text,
    );

    shapes.push(shape);
  }

  Ok(shapes)
}

fn percent_badge(drawing: &CoverItem<'_>, colors: &Wearing) -> Result<Vec<Shape>, Never> {
  let percent = match drawing.percent {
    Some(percent) => percent,
    None => return Ok(Vec::new()),
  };

  let Ok(badge_at) = offset(drawing.at, Point { x: 6, y: 0 });
  let Ok(text_at) = offset(badge_at, Point { x: 5, y: 3 });
  let style = TextStyle {
    size: 11,
    weight: Weight::Bold,
    width: 60,
  };
  let Ok(text) = text_shape(&format!("{percent}%"), text_at, style, colors.text);

  Ok(vec![
    Shape::Panel(Panel {
      at: badge_at,
      size: Size {
        width: 40,
        height: 20,
      },
      round: Round(0),
      fill: colors.night,
      edge: Edge::None,
    }),
    text,
  ])
}

fn store_tile(
  grid: Grid,
  at: Point<i32>,
  highlight: Highlight,
  colors: &Wearing,
) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();

  match highlight {
    Highlight::On => {
      let Ok(shape) = highlight_shape(grid, at, colors.pink);

      shapes.push(shape)
    }
    Highlight::Off => {}
  }

  let Ok(panel) = cover_panel(grid, at);

  shapes.push(Shape::Panel(Panel {
    fill: colors.panel,
    edge: Edge::Of {
      wide: 2,
      color: colors.soft,
    },
    ..panel
  }));

  let middle = grid.cover.height.within_limits_divide(2);
  let Ok(plus_at) = offset(
    at,
    Point {
      x: 0,
      y: middle.within_limits_subtract(60),
    },
  );
  let Ok(plus) = centered_lines(
    "+",
    plus_at,
    grid.cover.width,
    TextStyle {
      size: 48,
      weight: Weight::Plain,
      width: grid.cover.width,
    },
  );
  let Ok(named_at) = offset(
    at,
    Point {
      x: 0,
      y: middle.within_limits_add(8),
    },
  );
  let named_style = TextStyle {
    size: 15,
    weight: Weight::Bold,
    width: grid.cover.width,
  };
  let Ok(named) = centered_lines(BOOK_STORE, named_at, grid.cover.width, named_style);

  for (text, at_2) in plus {
    {
      let Ok(shape) = text_shape(
        &text,
        at_2,
        TextStyle {
          size: 48,
          weight: Weight::Plain,
          width: grid.cover.width,
        },
        colors.text,
      );

      shapes.push(shape)
    };
  }

  for (text, at_3) in named {
    {
      let Ok(shape) = text_shape(&text, at_3, named_style, colors.text);

      shapes.push(shape)
    };
  }

  Ok(shapes)
}

fn header(library: &Library, room: Size<u32>, colors: &Wearing) -> Result<Vec<Shape>, Never> {
  let Ok(width) = fitted::<u32, i32>(room.width);
  let Ok(height) = fitted::<u32, i32>(room.height);
  let root = Area {
    origin: Point { x: 0, y: 0 },
    size: Size { width, height },
  };
  let Ok(mut canvas) = Canvas::new(
    root,
    console_panel_user_interface::ui::canvas::Style::from(colors),
    Interaction {
      focus: None,
      hover: None,
    },
  );
  let Ok(area) = strip::window_area(width);
  let Ok(()) = strip::title_bar(&mut canvas, area, LIBRARY, Control::Close, colors);
  let Ok(search) = library.search_shapes(room, colors);
  canvas.frame.shapes.extend(search);

  Ok(canvas.frame.shapes)
}

impl Library {
  fn search_draft(&self, preedit: Option<&Composition>) -> Result<field::Draft, Never> {
    field::Draft::from_field(&self.search, preedit)
  }

  fn search_shapes(&self, room: Size<u32>, colors: &Wearing) -> Result<Vec<Shape>, Never> {
    let Ok(area) = search_field(room);
    let Ok(preedit) = self.search_shapes_preedit();
    let Ok(draft) = self.search_draft(preedit);
    let content = match draft.text.as_str() {
      "" => field::Content::Placeholder(SEARCH),
      query => field::Content::Value(query),
    };
    let editing = match &self.search_focus {
      SearchFocus::Field(_) => draft.editing,
      SearchFocus::Covers => field::Editing::Inactive,
    };
    let mut shapes = Vec::new();
    let Ok(_caret) = field::Field {
      area,
      trailing: 0,
      shortcut: field::FocusShortcut::Slash,
      content,
      editing,
    }
    .paint(&mut shapes, colors);
    Ok(shapes)
  }

  fn search_shapes_preedit(&self) -> Result<Option<&Composition>, Never> {
    Ok(match &self.search_focus {
      SearchFocus::Field(preedit) => preedit.as_ref(),
      SearchFocus::Covers => None,
    })
  }

  fn search_input_state(&self, room: Size<u32>) -> Result<Option<TextInputState>, Never> {
    let preedit = match &self.search_focus {
      SearchFocus::Field(preedit) => preedit.as_ref(),
      SearchFocus::Covers => return Ok(None),
    };
    let Ok(area) = search_field(room);
    let Ok(draft) = self.search_draft(preedit);
    let Ok(caret) = field::Field {
      area,
      trailing: 0,
      shortcut: field::FocusShortcut::Slash,
      content: field::Content::Value(&draft.text),
      editing: draft.editing,
    }
    .caret();
    let Ok(parts) = field::TextParts::from_field(&self.search);
    parts.plain_input(caret, 1).map(Some)
  }
}

fn request_missing_covers(visible: &[&Book], side: Side) -> Result<(), Never> {
  let wanted: Vec<String> = visible
    .iter()
    .flat_map(|book| book.cover.as_ref())
    .map(|cover| cover.display().to_string())
    .collect();
  let Ok(missing) = pictures::missing_at(&wanted, side);

  match missing.len() {
    0 => Ok(()),
    1.. => pictures::make_at(&missing, side),
  }
}

fn library_shapes(app: &App, room: Size<u32>, device: Size<u32>) -> Result<Vec<Shape>, Never> {
  let colors = &app.wearing;
  let library = &app.library;
  let Ok(grid) = grid::layout(room);
  let Ok(visible) = library.visible_books();
  let Ok(count) = fitted::<_, u32>(visible.len());
  let Ok(side) = cover_pixel_size(grid, room, device);
  let Ok(()) = request_missing_covers(&visible, side);
  let Ok(mut shapes) = header(library, room, colors);
  let viewport = Viewport {
    count: count.within_limits_add(1),
    scroll: library.scroll,
  };
  let Ok(range) = visible_range(grid, viewport);

  let Ok(fill) = theme::Surface::Window.color(colors);
  let Ok(ground) = background(room, fill);

  shapes.insert(0, ground);

  for index in range {
    let Ok(at) = grid::position(grid, index, library.scroll);
    let highlight = Highlight::from(index == library.selected);
    let Ok(position) = console_core_number_conversion::index(index);

    let drawn = match visible.get(position) {
      Some(book) => {
        let percent = library
          .locations
          .get(&book.name)
          .map(|location| location.percent);
        let drawing = CoverItem {
          book,
          at,
          highlight,
          percent,
        };

        cover_shapes(&drawing, grid, side, colors)
      }
      None => store_tile(grid, at, highlight, colors),
    };

    let Ok(drawn_2) = drawn;

    shapes.extend(drawn_2);
  }

  let Ok(()) = library.edit_menu.menu.paint(&mut shapes, colors);
  Ok(shapes)
}

fn cover_pixel_size(grid: Grid, room: Size<u32>, device: Size<u32>) -> Result<Side, Never> {
  let tall = u64::from(grid.cover.height).within_limits_multiply(u64::from(device.height));
  let scaled = tall.checked_div(u64::from(room.height)).map(u32::try_from);

  Ok(Side(match scaled {
    Some(Ok(tall_2)) => tall_2,
    None => grid.cover.height,
    Some(Err(_too_tall_to_count)) => grid.cover.height,
  }))
}

fn decode_image(
  cache: &Path,
  named: &str,
  bytes: &[u8],
  within: Size<u32>,
) -> Result<Option<Pixels>, Never> {
  let Ok(ending) = open::extension(named);
  let file_name = format!("page.{ending}");
  let checked = match FileName::new(&file_name) {
    Ok(checked) => checked,
    Err(InvalidFileName) => return Ok(None),
  };
  let at = cache.join(checked);

  match LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(cache))
    .map(|()| LocalFiles::run(console_operating_system_atomic_writes::whole(&at, bytes)))
  {
    Ok(Ok(())) => {}
    Ok(Err(fault)) => {
      eprintln!("books: {fault}");

      return Ok(None);
    }
    Err(fault) => {
      eprintln!("books: {}: {fault}", cache.display());

      return Ok(None);
    }
  }

  decode_cores(within, &at)
}

fn decode_cores(within: Size<u32>, at: &PathBuf) -> Result<Option<Pixels>, Never> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  Ok(
    match console_media_pictures::LocalPictureSources::run(console_media_pictures::decoded(cores, at, within))
    {
      Ok(pixels) => pixels,
      Err(fault) => {
        eprintln!("books: {fault}");

        None
      }
    },
  )
}

fn render_document_page(
  at: &Path,
  page: u32,
  within: Size<u32>,
) -> Result<Option<Pixels>, Never> {
  Ok(
    match console_operating_system_atomic_writes::LocalFiles::run(portable_document::opened(at)) {
      Ok(document) => match document.drawn(page, portable_document::Scale::Tall(within.height)) {
        Ok(drawn) => drawn,
        Err(fault) => {
          eprintln!("books: {}: {fault}", at.display());

          None
        }
      },
      Err(fault) => {
        eprintln!("books: {}: {fault}", at.display());

        None
      }
    },
  )
}

impl Reader {
  fn current_picture(&mut self, within: Size<u32>) -> Result<Option<Pixels>, Never> {
    let key = (self.section, self.page);

    match &self.cached_picture {
      Some((cached, pixels)) => match cached.cmp(&key) {
        core::cmp::Ordering::Equal => return Ok(Some(pixels.clone())),
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
      },
      None => {}
    }

    let Ok(pixels) = self.load_picture(within);

    self.cached_picture = pixels.clone().map(|pixels_2| (key, pixels_2));

    Ok(pixels)
  }

  fn load_picture(&self, within: Size<u32>) -> Result<Option<Pixels>, Never> {
    let Ok(section) = console_core_number_conversion::index(self.section);

    match &self.content {
      Content::PortableDocument { .. } => {
        render_document_page(&self.book.path, self.section, within)
      }
      Content::Comic(comic) => match comic.pages.get(section) {
        Some(name) => self.extract_picture(&comic.archive, name, within),
        None => Ok(None),
      },
      Content::Publication { book, pages, .. } => self.publication_picture(book, pages, within),
    }
  }

  fn publication_picture(
    &self,
    book: &OpenPublication,
    pages: &[Page],
    within: Size<u32>,
  ) -> Result<Option<Pixels>, Never> {
    let Ok(section) = console_core_number_conversion::index(self.section);
    let Ok(page) = console_core_number_conversion::index(self.page);

    match (pages.get(page), book.publication.chapters.get(section)) {
      (Some(Page::Picture(link)), Some(chapter)) => {
        let Ok(named) = flow::resolve(Relative {
          base: chapter,
          path: link,
        });
        self.extract_picture(&book.archive, &named, within)
      }
      (Some(Page::Text(_)) | None, _) | (_, None) => Ok(None),
    }
  }

  fn extract_picture(
    &self,
    archive: &open::Archive,
    named: &str,
    within: Size<u32>,
  ) -> Result<Option<Pixels>, Never> {
    match archive.extract(named) {
      Ok(bytes) => decode_image(&self.cache, named, &bytes, within),
      Err(fault) => {
        eprintln!("books: {fault}");

        Ok(None)
      }
    }
  }
}

impl Reader {
  fn read_notes(&mut self) -> Result<Vec<Note>, Never> {
    let at = match &self.notes_at {
      Some(at) => at.clone(),
      None => return Ok(Vec::new()),
    };

    let Ok(contents) = LocalFiles::run(console_operating_system_atomic_writes::read(&at));

    Ok(match contents.text() {
      Ok(Some(text)) => {
        let Ok(base) = console_core_checksums::sha256::of(text.as_bytes());
        self.base = Some(base);
        let Ok(read) = notes::parse(&text);

        read
      }
      Ok(None) => Vec::new(),
      Err(fault) => {
        eprintln!(
          "books: {}: {fault}; nothing will be written over it",
          at.display()
        );

        self.notes_at = None;

        Vec::new()
      }
    })
  }

  fn save_notes(&mut self, notes: &[Note]) -> Result<(), Never> {
    let Ok(text) = notes::serialize(&self.book.title, notes);
    let Ok(edits) = self.write_notes(&text);
    self.edits = edits;

    match edits {
      Edits::Saved => {
        let Ok(base) = console_core_checksums::sha256::of(text.as_bytes());
        self.base = Some(base);
        self.destination = recovery::Destination::Original;
      }
      Edits::Unsaved => {}
    }

    Ok(())
  }

  fn write_notes(&self, text: &str) -> Result<Edits, Never> {
    let at = match &self.notes_at {
      Some(at) => at,
      None => {
        eprintln!(
          "books: the notes were not kept, because the file already there could not be read"
        );

        return Ok(Edits::Unsaved);
      }
    };

    self.write_to(at, text)
  }

  fn write_to(&self, at: &Path, text: &str) -> Result<Edits, Never> {
    let result = match self.destination {
      recovery::Destination::Original => LocalFiles::run(
        console_operating_system_atomic_writes::whole_with_folders(at, text.as_bytes()),
      ),
      recovery::Destination::NewCopy => LocalFiles::run(
        console_operating_system_atomic_writes::whole_in_new_file_with_folders(
          at,
          text.as_bytes(),
        ),
      ),
    };

    match result {
      Ok(()) => Ok(Edits::Saved),
      Err(fault) => {
        console_core_logging::warn!("books: the notes were not kept: {fault}");
        Ok(Edits::Unsaved)
      }
    }
  }

  fn page_lines(&self) -> Result<Vec<pages::Line>, Never> {
    let Ok(lines) = self.text_lines();
    Ok(match lines {
      Some(text) => text.to_vec(),
      None => Vec::new(),
    })
  }

  fn text_lines(&self) -> Result<Option<&[pages::Line]>, Never> {
    let Ok(page) = console_core_number_conversion::index(self.page);

    Ok(match &self.content {
      Content::Publication { pages, .. } => match pages.get(page) {
        Some(Page::Text(lines)) => Some(lines.as_slice()),
        Some(Page::Picture(_)) | None => None,
      },
      Content::PortableDocument { .. } | Content::Comic(_) => None,
    })
  }

  fn block_text(&self, block: u32) -> Result<Option<&str>, Never> {
    let Ok(at) = console_core_number_conversion::index(block);

    Ok(match &self.content {
      Content::Publication { blocks, .. } => match blocks.get(at) {
        Some(Block::Heading(text) | Block::Paragraph(text)) => Some(text.as_str()),
        Some(Block::Picture(_)) | None => None,
      },
      Content::PortableDocument { .. } | Content::Comic(_) => {
        let Ok(paragraphs) = self.paragraphs();

        paragraphs
          .and_then(|paragraphs_2| paragraphs_2.get(at))
          .map(|paragraph| paragraph.text.as_str())
      }
    })
  }

  fn paragraphs(&self) -> Result<Option<&[Paragraph]>, Never> {
    Ok(match &self.live {
      LiveText::Read {
        section,
        paragraphs,
      } => match section.cmp(&self.section) {
        core::cmp::Ordering::Equal => Some(paragraphs.as_slice()),
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => None,
      },
      LiveText::Unasked | LiveText::Recognizing { .. } => None,
    })
  }

  fn picture_frame(&self, room: Size<u32>) -> Result<Option<Panel>, Never> {
    let key = (self.section, self.page);

    let pixels = match &self.cached_picture {
      Some((cached, pixels)) => match cached.cmp(&key) {
        core::cmp::Ordering::Equal => pixels,
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => return Ok(None),
      },
      None => return Ok(None),
    };

    let Ok(size) = console_media_pictures::fit_within(
      Size {
        width: pixels.width,
        height: pixels.height,
      },
      room,
    );
    let Ok(across) = fitted::<u32, i32>(
      room
        .width
        .within_limits_subtract(size.width)
        .within_limits_divide(2),
    );
    let Ok(down) = fitted::<u32, i32>(
      room
        .height
        .within_limits_subtract(size.height)
        .within_limits_divide(2),
    );

    Ok(Some(Panel {
      at: Point { x: across, y: down },
      size,
      round: Round(0),
      fill: Oklch::BLACK,
      edge: Edge::None,
    }))
  }

  fn on_the_picture(&self, at: Point<i32>, room: Size<u32>) -> Result<Option<Point<f64>>, Never> {
    let Ok(frame) = self.picture_frame(room);

    Ok(frame.map(|frame_2| Point {
      x: f64::from(at.x.within_limits_subtract(frame_2.at.x))
        / f64::from(frame_2.size.width.max(1)),
      y: f64::from(at.y.within_limits_subtract(frame_2.at.y))
        / f64::from(frame_2.size.height.max(1)),
    }))
  }

  fn heading(&self) -> Result<String, Never> {
    let number = self.section.within_limits_add(1);

    Ok(match &self.content {
      Content::Publication { blocks, .. } => match {
        let Ok(selected_find_map) = Self::heading_find_map(blocks);
        selected_find_map
      } {
        Some(heading) => heading,
        None => format!("Chapter {number}"),
      },
      Content::PortableDocument { .. } | Content::Comic(_) => format!("Page {number}"),
    })
  }

  fn heading_find_map(blocks: &[Block]) -> Result<Option<String>, Never> {
    Ok(blocks.iter().find_map(|block| match block {
      Block::Heading(text) => Some(text.replace('\n', " ")),
      Block::Paragraph(_) | Block::Picture(_) => None,
    }))
  }

  fn spot_at(&self, at: Point<i32>, room: Size<u32>) -> Result<Option<Spot>, Never> {
    match &self.content {
      Content::PortableDocument { .. } | Content::Comic(_) => {
        return self.spot_on_the_picture(at, room);
      }
      Content::Publication { .. } => {}
    }

    let Ok(lines) = self.page_lines();
    let Ok(line) = nearest_line(&lines, at, room, self.appearance);

    let line_3 = match line {
      Some(line_2) => line_2,
      None => return Ok(None),
    };

    let Ok(origin) = line_origin(line_3, room);
    let Ok(letter) = letter_at(
      line_3,
      at.x.within_limits_subtract(origin.x),
      self.appearance,
    );

    Ok(Some(Spot {
      section: self.section,
      block: line_3.block,
      start: line_3.start.within_limits_add(letter),
    }))
  }

  fn spot_on_the_picture(&self, at: Point<i32>, room: Size<u32>) -> Result<Option<Spot>, Never> {
    let Ok(paragraphs) = self.paragraphs();
    let Ok(share) = self.on_the_picture(at, room);

    let Ok(found) = match (paragraphs, share) {
      (Some(paragraphs_2), Some(share_2)) => live_text::word_at(paragraphs_2, share_2),
      (None, _) | (_, None) => Ok(None),
    };

    Ok(found.map(|found_2| Spot {
      section: self.section,
      block: found_2.paragraph,
      start: found_2.start,
    }))
  }

  fn visible(&self) -> Result<Visible, Never> {
    Ok(match &self.content {
      Content::Publication { .. } => {
        let Ok(lines) = self.page_lines();
        let lines_2 = lines
          .iter()
          .map(|line| {
            let Ok(wide) = length(&line.text);

            VisibleLine {
              block: line.block,
              start: line.start,
              end: line.start.within_limits_add(wide),
            }
          })
          .collect();

        Visible::Text {
          section: self.section,
          lines: lines_2,
        }
      }
      Content::PortableDocument { .. } | Content::Comic(_) => {
        let Ok(paragraphs) = self.paragraphs();
        let Ok(paragraphs_3) = match paragraphs {
          Some(paragraphs_2) => fitted::<_, u32>(paragraphs_2.len()),
          None => Ok(0),
        };

        Visible::Picture {
          section: self.section,
          paragraphs: paragraphs_3,
        }
      }
    })
  }

  fn reflows(&self, previous: TextSize, size: TextSize) -> Result<Modification, Never> {
    Ok(match self.content {
      Content::Publication { .. } => Modification::from(size != previous),
      Content::PortableDocument { .. } | Content::Comic(_) => Modification::No,
    })
  }

  fn marking_touch(
    &self,
    marking: Marking,
    notes: &[Note],
    at: Point<i32>,
    room: Size<u32>,
  ) -> Result<Option<Touch>, Never> {
    match marking {
      Marking::Select => self
        .spot_at(at, room)
        .map(|spot| spot.map(Touch::Selecting)),
      Marking::Draw => Ok(Some(Touch::Drawing(at))),
      Marking::Erase => {
        let Ok(target) = self.target_under(notes, at, room);
        Ok(Some(Touch::Erasing(target)))
      }
    }
  }

  fn mark_block(&self, tool: Tool, block: u32) -> Result<Option<Made>, Never> {
    let Ok(text) = self.block_text(block);
    let end = match text.map(length) {
      Some(Ok(end)) => end,
      None => return Ok(None),
    };
    let from = Spot {
      section: self.section,
      block,
      start: 0,
    };
    self.made(tool, from, Spot { start: end, ..from })
  }

  fn made(&self, tool: Tool, from: Spot, to: Spot) -> Result<Option<Made>, Never> {
    let Ok(text) = self.block_text(from.block);

    let text_3 = match text {
      Some(text_2) => text_2.to_string(),
      None => return Ok(None),
    };

    let Ok(end) = Self::made_block(from, to, &text_3);

    let tapped = (end == from.start).then_some(from);
    let Ok(run) = self.widen(from.block, from.start..end);
    let Ok(context) = notes::marked(&text_3, run.clone());
    let Ok(heading) = self.heading();
    let spot = Spot {
      start: run.start,
      ..from
    };

    Ok(match tool {
      Tool::Highlight => Some(Made::Highlight {
        tapped,
        note: Note {
          spot,
          mark: Mark::Highlight { end: run.end },
          heading,
          context,
        },
      }),
      Tool::Text => Some(Made::Text(Note {
        spot,
        mark: Mark::Text {
          end: run.end,
          text: String::new(),
          popup: Popup::Open,
        },
        heading,
        context,
      })),
      Tool::Read | Tool::Pen | Tool::Eraser => None,
    })
  }

  fn made_block(from: Spot, to: Spot, text_3: &str) -> Result<u32, Never> {
    match to.block.cmp(&from.block) {
      std::cmp::Ordering::Equal => Ok(to.start),
      std::cmp::Ordering::Greater => length(text_3),
      std::cmp::Ordering::Less => Ok(0),
    }
  }

  fn widen(&self, block: u32, run: std::ops::Range<u32>) -> Result<std::ops::Range<u32>, Never> {
    let Ok(at) = console_core_number_conversion::index(block);
    let Ok(paragraphs) = self.paragraphs();
    let Ok(text) = self.block_text(block);

    match (
      &self.content,
      paragraphs.and_then(|paragraphs_2| paragraphs_2.get(at)),
      text,
    ) {
      (Content::PortableDocument { .. } | Content::Comic(_), Some(paragraph), _) => {
        live_text::widen(paragraph, run)
      }
      (Content::Publication { .. }, _, Some(text_2))
      | (Content::PortableDocument { .. } | Content::Comic(_), None, Some(text_2)) => {
        notes::widen(text_2, run)
      }
      (_, _, None) => Ok(run),
    }
  }

  fn handwriting(
    &self,
    notes: &[Note],
    stroke: &Stroke,
    scope: Scope,
    room: Size<u32>,
  ) -> Result<Option<Made>, Never> {
    let Ok(placed) = self.anchor(stroke, scope, room);
    let Ok(measured) = self.measure(room);

    let (
      Placement {
        spot,
        origin,
        context,
        scope: scope_2,
      },
      now,
    ) = match (placed, measured) {
      (Some(placed_2), Some(now)) => (placed_2, now),
      (None, _) | (_, None) => return Ok(None),
    };

    let Ok(joining) = self.joining(
      notes,
      stroke,
      Joining {
        scope: scope_2,
        now,
        room,
      },
    );
    let Ok(joining_2) = match joining {
      Some((origin_2, written)) => relative(
        stroke,
        origin_2,
        Scale {
          written: now,
          now: written,
        },
      )
      .map(Some),
      None => Ok(None),
    };
    let Ok(kept) = relative(stroke, origin, Scale { written: now, now });
    let Ok(heading) = self.heading();
    let note = Note {
      spot,
      mark: Mark::Handwriting {
        scope: scope_2,
        size: now,
        strokes: vec![kept],
      },
      heading,
      context,
    };

    Ok(Some(Made::Handwriting {
      joining: joining_2,
      note,
    }))
  }

  fn joining(
    &self,
    notes: &[Note],
    stroke: &Stroke,
    asked: Joining,
  ) -> Result<Option<(Point<i32>, u32)>, Never> {
    let Joining { scope, now, room } = asked;
    let (spot, was, written) = match notes.last() {
      Some(Note {
        spot,
        mark: Mark::Handwriting {
          scope: scope_2,
          size,
          ..
        },
        ..
      }) => (*spot, *scope_2, *size),
      Some(Note {
        mark: Mark::Highlight { .. } | Mark::Text { .. },
        ..
      })
      | None => return Ok(None),
    };

    let Ok(origin) = self.origin_on_page(spot, room);
    let Ok(far) = fitted::<u32, i32>(now.within_limits_multiply(8));

    Ok(
      match (
        origin,
        stroke.0.first(),
        (&spot.section, &was) == (&self.section, &scope),
      ) {
        (Some(origin_2), Some(first), true) => (first
          .x
          .abs_diff(origin_2.x)
          .max(first.y.abs_diff(origin_2.y))
          <= far.unsigned_abs())
        .then_some((origin_2, written)),
        (None, _, _) | (_, None, _) | (_, _, false) => None,
      },
    )
  }

  fn measure(&self, room: Size<u32>) -> Result<Option<u32>, Never> {
    let Ok(frame) = self.picture_frame(room);

    Ok(match &self.content {
      Content::Publication { .. } => Some(self.appearance.text_size.0),
      Content::PortableDocument { .. } | Content::Comic(_) => {
        frame.map(|frame_2| frame_2.size.height)
      }
    })
  }

  fn anchor(
    &self,
    stroke: &Stroke,
    scope: Scope,
    room: Size<u32>,
  ) -> Result<Option<Placement>, Never> {
    let first = match stroke.0.first() {
      Some(first) => *first,
      None => return Ok(None),
    };

    match &self.content {
      Content::PortableDocument { .. } | Content::Comic(_) => {
        return self.anchor_on_the_picture(first, scope, room);
      }
      Content::Publication { .. } => {}
    }

    self.anchor_page_lines(scope, room, first)
  }

  fn anchor_page_lines(
    &self,
    scope: Scope,
    room: Size<u32>,
    first: Point<i32>,
  ) -> Result<Option<Placement>, Never> {
    let Ok(lines) = self.page_lines();
    let Ok(near) = self.spot_at(first, room);

    Ok(near.and_then(|near_3| {
      let Ok(paragraph) = self.block_text(near_3.block);
      let Ok(word) = match paragraph {
        Some(text) => notes::widen(text, near_3.start..near_3.start),
        None => Ok(near_3.start..near_3.start),
      };
      let spot = Spot {
        start: word.start,
        ..near_3
      };
      let Ok(origin) = self.origin_on_page(spot, room);

      let origin_3 = origin?;

      let context = match (scope, paragraph) {
        (Scope::Paragraph, Some(text)) => text.to_string(),
        (Scope::Paragraph, None) | (Scope::Page, _) => {
          let Ok(page) = page_text(&lines);

          page
        }
      };

      Some(Placement {
        spot,
        origin: origin_3,
        context,
        scope,
      })
    }))
  }

  fn origin_on_page(&self, spot: Spot, room: Size<u32>) -> Result<Option<Point<i32>>, Never> {
    let Ok(frame) = self.picture_frame(room);

    match (&self.content, spot.section == self.section) {
      (_, false) => return Ok(None),
      (Content::PortableDocument { .. } | Content::Comic(_), true) => {
        return Ok(frame.map(|frame_2| frame_2.at));
      }
      (Content::Publication { .. }, true) => {}
    }

    self.origin_on_page_lines(spot, room)
  }

  fn origin_on_page_lines(
    &self,
    spot: Spot,
    room: Size<u32>,
  ) -> Result<Option<Point<i32>>, Never> {
    let Ok(lines) = self.page_lines();
    let found = lines.iter().find(|line| {
      let Ok(wide) = length(&line.text);

      {
        let end = line
          .start
          .within_limits_add(wide)
          .max(line.start.within_limits_add(1));
        (line.block, (line.start..end).contains(&spot.start)) == (spot.block, true)
      }
    });

    Ok(found.map(|line| {
      let Ok(into) =
        console_core_number_conversion::index(spot.start.within_limits_subtract(line.start));
      let before = match line.text.get(..into) {
        Some(before) => before,
        None => "",
      };
      let Ok(across) = width_of(before, line.style, self.appearance);
      let Ok(origin) = line_origin(line, room);
      let Ok(at) = offset(origin, Point { x: across, y: 0 });

      at
    }))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Joining {
  scope: Scope,
  now: u32,
  room: Size<u32>,
}

impl Reader {
  fn target_under(
    &self,
    notes: &[Note],
    at: Point<i32>,
    room: Size<u32>,
  ) -> Result<Option<Target>, Never> {
    let Ok(stroke) = self.stroke_under(notes, at, room);

    match stroke {
      Some(Rubbed {
        note,
        stroke: stroke_2,
      }) => {
        return Ok(Some(Target::Stroke {
          note,
          stroke: stroke_2,
        }));
      }
      None => {}
    }

    let Ok(under) = self.letter_under(at, room);

    Ok(under.map(Target::Letter))
  }

  fn letter_under(&self, at: Point<i32>, room: Size<u32>) -> Result<Option<Spot>, Never> {
    match &self.content {
      Content::PortableDocument { .. } | Content::Comic(_) => {
        let Ok(paragraphs) = self.paragraphs();
        let Ok(share) = self.on_the_picture(at, room);
        let Ok(found) = match (paragraphs, share) {
          (Some(paragraphs_2), Some(share_2)) => live_text::word_under(paragraphs_2, share_2),
          (None, _) | (_, None) => Ok(None),
        };

        Ok(found.map(|found_2| Spot {
          section: self.section,
          block: found_2.paragraph,
          start: found_2.start,
        }))
      }
      Content::Publication { .. } => self.letter_under_for_publication(at, room),
    }
  }

  fn letter_under_for_publication(
    &self,
    at: Point<i32>,
    room: Size<u32>,
  ) -> Result<Option<Spot>, Never> {
    let Ok(lines) = self.page_lines();
    let Ok(line) = nearest_line(&lines, at, room, self.appearance);
    let Ok(on_it) = match line {
      Some(line_2) => {
        let Ok(origin) = line_origin(line_2, room);
        let Ok(tall) = self.appearance.line_height(line_2.style);
        let Ok(tall_2) = fitted::<u32, i32>(tall);

        Ok::<bool, Never>((origin.y..=origin.y.within_limits_add(tall_2)).contains(&at.y))
      }
      None => Ok(false),
    };

    match TextHit::from(on_it) {
      TextHit::Inside => self.spot_at(at, room),
      TextHit::Outside => Ok(None),
    }
  }

  fn stroke_under(
    &self,
    notes: &[Note],
    at: Point<i32>,
    room: Size<u32>,
  ) -> Result<Option<Rubbed>, Never> {
    let Ok(measured) = self.measure(room);

    let now = match measured {
      Some(now) => now,
      None => return Ok(None),
    };

    for (index, note) in (0_u32..)
      .zip(notes.iter())
      .reject(|(_, note)| note.spot.section != self.section)
    {
      let Ok(origin) = self.origin_on_page(note.spot, room);

      let Ok(hit) = rubbed_stroke(note, origin, now, at);

      match hit {
        Some(stroke) => {
          return Ok(Some(Rubbed {
            note: index,
            stroke,
          }));
        }
        None => {}
      }
    }

    Ok(None)
  }
}

fn rubbed_stroke(
  note: &Note,
  position: Option<Point<i32>>,
  now: u32,
  at: Point<i32>,
) -> Result<Option<u32>, Never> {
  let (strokes, origin, scale) = match (&note.mark, position) {
    (Mark::Handwriting { strokes, size, .. }, Some(point)) => (
      strokes,
      point,
      Scale {
        written: *size,
        now,
      },
    ),
    (Mark::Handwriting { .. }, None) | (Mark::Highlight { .. } | Mark::Text { .. }, _) => {
      return Ok(None);
    }
  };
  let Ok(reach) = fitted::<u32, i32>(ERASER_REACH);
  let found = (0_u32..).zip(strokes.iter()).find(|(_, stroke)| {
    let placed: Vec<Point<f64>> = stroke
      .0
      .iter()
      .map(|point| {
        let Ok(grown) = notes::scaled(*point, scale);

        Point {
          x: f64::from(grown.x.within_limits_add(origin.x)),
          y: f64::from(grown.y.within_limits_add(origin.y)),
        }
      })
      .collect();
    let lone = placed.first().map(|point| [*point, *point]);

    placed
      .windows(2)
      .flat_map(|pair| match pair {
        [from, to] => Some([*from, *to]),
        _ => None,
      })
      .chain(lone)
      .any(|pair| {
        let segment = LineSegment::from(pair);
        let Ok(away) = segment.distance_to(Point {
          x: f64::from(at.x),
          y: f64::from(at.y),
        });

        away <= f64::from(reach)
      })
  });

  Ok(found.map(|(index, _)| index))
}

impl Reader {
  fn run_place(&self, spot: Spot, end: u32, room: Size<u32>) -> Result<Option<RunPlace>, Never> {
    match &self.content {
      Content::Publication { .. } => self.text_run(spot, end, room),
      Content::PortableDocument { .. } | Content::Comic(_) => self.picture_run(spot, end, room),
    }
  }

  fn text_run(&self, spot: Spot, end: u32, room: Size<u32>) -> Result<Option<RunPlace>, Never> {
    let Ok(aside) = fitted::<u32, i32>(NOTE_ICON.within_limits_add(8));
    let Ok(lines) = self.page_lines();
    let covering: Vec<&pages::Line> = lines
      .iter()
      .reject(|line| {
        let Ok(wide) = length(&line.text);

        (
          line.block,
          spot.start < line.start.within_limits_add(wide),
          line.start < end,
        ) != (spot.block, true, true)
      })
      .collect();

    let (first, last) = match (covering.first(), covering.last()) {
      (Some(first), Some(last)) => (*first, *last),
      (None, _) | (_, None) => return Ok(None),
    };

    let Ok(top) = line_origin(first, room);
    let Ok(bottom) = line_origin(last, room);
    let Ok(tall) = self.appearance.line_height(last.style);
    let Ok(tall_2) = fitted::<u32, i32>(tall);

    Ok(Some(RunPlace {
      top: top.y,
      bottom: bottom.y.within_limits_add(tall_2),
      left: top.x,
      icon: Point {
        x: top.x.within_limits_subtract(aside),
        y: top.y,
      },
    }))
  }

  fn picture_run(
    &self,
    spot: Spot,
    end: u32,
    room: Size<u32>,
  ) -> Result<Option<RunPlace>, Never> {
    let Ok(icon) = fitted::<u32, i32>(NOTE_ICON);
    let Ok(paragraphs) = self.paragraphs();
    let Ok(frame) = self.picture_frame(room);
    let Ok(at) = console_core_number_conversion::index(spot.block);

    let (paragraph, frame_3) = match (
      paragraphs.and_then(|paragraphs_2| paragraphs_2.get(at)),
      frame,
    ) {
      (Some(paragraph), Some(frame_2)) => (paragraph, frame_2),
      (None, _) | (_, None) => return Ok(None),
    };

    let Ok(areas) = live_text::areas(paragraph, &(spot.start..end));

    let (first, last) = match (areas.first(), areas.last()) {
      (Some(first), Some(last)) => (*first, *last),
      (None, _) | (_, None) => return Ok(None),
    };

    let Ok((from, _)) = on_the_frame(first, frame_3);
    let Ok((_, to)) = on_the_frame(last, frame_3);
    let Ok(top) =
      console_core_number_conversion::whole_i32(first.top.0 * f64::from(frame_3.size.height));

    Ok(Some(RunPlace {
      top: frame_3.at.y.within_limits_add(top),
      bottom: to.y,
      left: from.x,
      icon: Point {
        x: to.x.within_limits_add(4),
        y: to.y.within_limits_subtract(icon),
      },
    }))
  }
}

#[derive(Debug, Clone, Copy)]
struct Rubbed {
  note: u32,
  stroke: u32,
}

fn relative(stroke: &Stroke, origin: Point<i32>, scale: Scale) -> Result<Stroke, Never> {
  Ok(Stroke(
    stroke
      .0
      .iter()
      .map(|at| {
        let Ok(kept) = notes::scaled(
          Point {
            x: at.x.within_limits_subtract(origin.x),
            y: at.y.within_limits_subtract(origin.y),
          },
          scale,
        );

        kept
      })
      .collect(),
  ))
}

impl Reader {
  fn anchor_on_the_picture(
    &self,
    first: Point<i32>,
    scope: Scope,
    room: Size<u32>,
  ) -> Result<Option<Placement>, Never> {
    let Ok(frame) = self.picture_frame(room);
    let Ok(paragraphs) = self.paragraphs();
    let Ok(near) = self.spot_on_the_picture(first, room);

    let origin = match frame {
      Some(frame_2) => frame_2.at,
      None => return Ok(None),
    };

    let Ok((block, context)) = Self::anchor_on_the_picture_block(scope, paragraphs, near);

    let (scope_3, context_3) = match (scope, context) {
      (scope_2, Some(context_2)) => (scope_2, context_2),
      (Scope::Page | Scope::Paragraph, None) => (Scope::Page, String::new()),
    };

    Ok(Some(Placement {
      spot: Spot {
        section: self.section,
        block,
        start: 0,
      },
      origin,
      context: context_3,
      scope: scope_3,
    }))
  }

  fn anchor_on_the_picture_block(
    scope: Scope,
    paragraphs: Option<&[Paragraph]>,
    near: Option<Spot>,
  ) -> Result<(u32, Option<String>), Never> {
    Ok(match (scope, near, paragraphs) {
      (Scope::Paragraph, Some(near_2), Some(paragraphs_2)) => {
        let Ok(at) = console_core_number_conversion::index(near_2.block);

        (
          near_2.block,
          paragraphs_2.get(at).map(|paragraph| paragraph.text.clone()),
        )
      }
      (Scope::Page, _, Some(paragraphs_3)) => (
        0,
        Some(
          paragraphs_3
            .iter()
            .map(|paragraph| paragraph.text.as_str())
            .collect::<Vec<&str>>()
            .join("\n"),
        ),
      ),
      (Scope::Paragraph, None, Some(_)) | (_, _, None) => (0, None),
    })
  }

  fn ask_live_text(&mut self, tool: Tool, notes: &[Note]) -> Result<(), Never> {
    let marked_here = notes.iter().any(|note| {
      matches!(
        (note.spot.section == self.section, &note.mark),
        (true, Mark::Highlight { .. } | Mark::Text { .. })
      )
    });
    let asked_here = match &self.live {
      LiveText::Read { section, .. } | LiveText::Recognizing { section, .. } => {
        *section == self.section
      }
      LiveText::Unasked => false,
    };

    let wanted = match (&self.content, tool, marked_here, asked_here) {
      (Content::Publication { .. }, _, _, _) | (_, _, _, true) => return Ok(()),
      (
        Content::PortableDocument { .. } | Content::Comic(_),
        Tool::Highlight | Tool::Text,
        _,
        false,
      )
      | (Content::PortableDocument { .. } | Content::Comic(_), _, true, false) => self.section,
      (
        Content::PortableDocument { .. } | Content::Comic(_),
        Tool::Read | Tool::Pen | Tool::Eraser,
        false,
        false,
      ) => return Ok(()),
    };

    self.load_live_text(wanted)
  }

  fn load_live_text(&mut self, wanted: u32) -> Result<(), Never> {
    let Ok(folder) = self.words_folder();
    let file_name = format!("{}-{wanted}", self.book.name);
    let checked = match FileName::new(&file_name) {
      Ok(checked) => checked,
      Err(InvalidFileName) => return Ok(()),
    };
    let base = folder.join(checked);
    let Ok(out) = beside(&base, "tsv");
    let Ok(kept) = LocalFiles::run(console_operating_system_atomic_writes::read(&out));

    match kept.text() {
      Ok(Some(table)) => {
        let Ok(paragraphs) = live_text::from_recognition(&table);

        self.live = LiveText::Read {
          section: wanted,
          paragraphs,
        };

        return Ok(());
      }
      Ok(None) => {}
      Err(fault) => eprintln!("books: {}: {fault}", out.display()),
    }

    self.ask_live_text_with_base(wanted, base, out)
  }

  fn ask_live_text_with_base(
    &mut self,
    wanted: u32,
    base: PathBuf,
    out: PathBuf,
  ) -> Result<(), Never> {
    let Ok(layered) = self.ask_live_text_layered(wanted);

    match layered.len() {
      1.. => {
        self.live = LiveText::Read {
          section: wanted,
          paragraphs: layered,
        };

        return Ok(());
      }
      0 => {}
    }

    let Ok(picture) = self.picture_for_recognition(&base);

    let picture_3 = match picture {
      Some(picture_2) => picture_2,
      None => {
        self.live = LiveText::Read {
          section: wanted,
          paragraphs: Vec::new(),
        };

        return Ok(());
      }
    };

    self.ask_live_text_with_picture(wanted, base, out, picture_3)
  }

  fn ask_live_text_layered(&mut self, wanted: u32) -> Result<Vec<Paragraph>, Never> {
    match &self.content {
      Content::PortableDocument { .. } => LocalFiles::run(text_layer(&self.book.path, wanted)),
      Content::Publication { .. } | Content::Comic(_) => Ok(Vec::new()),
    }
  }

  fn ask_live_text_with_picture(
    &mut self,
    wanted: u32,
    base: PathBuf,
    out: PathBuf,
    picture_3: PathBuf,
  ) -> Result<(), Never> {
    let Ok(started) = match &self.languages {
      Some(languages) => LocalRecognition::run(recognize(Recognition::Transcript {
        picture: &picture_3,
        base: &base,
        languages,
      })),
      None => LocalRecognition::run(recognize(Recognition::Script {
        picture: &picture_3,
        base: &base,
      })),
    };
    let Ok(asked) = beside(&base, "osd");

    self.live = match (started, self.languages.is_some()) {
      (Some(running), true) => LiveText::Recognizing {
        section: wanted,
        running,
        out,
        stage: Stage::Transcript,
      },
      (Some(running), false) => LiveText::Recognizing {
        section: wanted,
        running,
        out: asked,
        stage: Stage::Script {
          picture: picture_3,
          base,
        },
      },
      (None, _) => LiveText::Read {
        section: wanted,
        paragraphs: Vec::new(),
      },
    };

    Ok(())
  }

  fn words_folder(&self) -> Result<PathBuf, Never> {
    let folder = self.cache.join("words");

    match LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(&folder),
    ) {
      Ok(()) => {}
      Err(fault) => eprintln!("books: {}: {fault}", folder.display()),
    }

    Ok(folder)
  }

  fn picture_for_recognition(&self, base: &Path) -> Result<Option<PathBuf>, Never> {
    let Ok(section) = console_core_number_conversion::index(self.section);

    match &self.content {
      Content::PortableDocument { .. } => self.finish_portable_document(base),
      Content::Comic(comic) => {
        let named = match comic.pages.get(section) {
          Some(named) => named,
          None => return Ok(None),
        };
        Self::finish_comic(base, comic, named)
      }
      Content::Publication { .. } => Ok(None),
    }
  }

  fn finish_portable_document(&self, base: &Path) -> Result<Option<PathBuf>, Never> {
    let Ok(at) = beside(base, "png");
    let png = console_operating_system_atomic_writes::LocalFiles::run(portable_document::opened(
      &self.book.path,
    ))
    .and_then(|document| {
      document.png(
        self.section,
        portable_document::Scale::DotsPerInch(RECOGNIZED_AT),
      )
    });

    Ok(
      match png.map(|png_2| {
        png_2.map(|png_3| {
          LocalFiles::run(console_operating_system_atomic_writes::whole(&at, &png_3))
        })
      }) {
        Ok(Some(Ok(()))) => Some(at),
        Ok(Some(Err(fault))) => {
          eprintln!("books: {fault}");

          None
        }
        Ok(None) => None,
        Err(fault) => {
          eprintln!(
            "books: {}: drawing the page for reading: {fault}",
            self.book.path.display()
          );

          None
        }
      },
    )
  }

  fn finish_comic(base: &Path, comic: &Comic, named: &str) -> Result<Option<PathBuf>, Never> {
    let Ok(ending) = open::extension(named);
    let Ok(at) = beside(base, &ending);

    Ok(
      match comic
        .archive
        .extract(named)
        .map(|bytes| LocalFiles::run(console_operating_system_atomic_writes::whole(&at, &bytes)))
      {
        Ok(Ok(())) => Some(at),
        Ok(Err(fault)) => {
          eprintln!("books: {fault}");

          None
        }
        Err(fault) => {
          eprintln!("books: {fault}");

          None
        }
      },
    )
  }

  fn poll_live_text(&mut self) -> Result<Update, Never> {
    let (section, out) = match &mut self.live {
      LiveText::Recognizing {
        section,
        running,
        out,
        stage,
      } => {
        let Ok(still) = console_program_lifetime::LocalChildren::run(running.still());

        match (still, stage) {
          (Still::Running, _) => return Ok(Update::None),
          (Still::Ended, Stage::Script { picture, base }) => {
            let (section_2, picture_2, base_2, asked) =
              (*section, picture.clone(), base.clone(), out.clone());

            return self.read_in_its_script(
              section_2,
              Recognized {
                picture: picture_2,
                base: base_2,
                asked,
              },
            );
          }
          (Still::Ended, Stage::Transcript) => (*section, out.clone()),
        }
      }
      LiveText::Unasked | LiveText::Read { .. } => return Ok(Update::None),
    };

    let Ok(paragraphs) = Self::poll_live_text_paragraphs(&out);

    self.live = LiveText::Read {
      section,
      paragraphs,
    };

    Ok(Update::Redraw)
  }

  fn poll_live_text_paragraphs(out: &PathBuf) -> Result<Vec<Paragraph>, Never> {
    let Ok(kept) = LocalFiles::run(console_operating_system_atomic_writes::read(out));

    Ok(match kept.text() {
      Ok(Some(table)) => {
        let Ok(paragraphs) = live_text::from_recognition(&table);

        paragraphs
      }
      Ok(None) => Vec::new(),
      Err(fault) => {
        eprintln!("books: {}: {fault}", out.display());

        Vec::new()
      }
    })
  }
}

struct Recognized {
  picture: PathBuf,
  base: PathBuf,
  asked: PathBuf,
}

impl Reader {
  fn read_in_its_script(
    &mut self,
    section: u32,
    recognized: Recognized,
  ) -> Result<Update, Never> {
    let Recognized {
      picture,
      base,
      asked,
    } = recognized;
    let Ok(kept) = LocalFiles::run(console_operating_system_atomic_writes::read(&asked));

    let Ok(script) = match kept.text() {
      Ok(Some(answered)) => live_text::script(&answered),
      Ok(None) => Ok(None),
      Err(fault) => {
        eprintln!("books: {}: {fault}", asked.display());

        Ok(None)
      }
    };

    let Ok(installed) = LocalRecognition::run(installed_languages());
    let Ok(languages) = live_text::languages(script.as_deref(), &installed);
    let Ok(started) = LocalRecognition::run(recognize(Recognition::Transcript {
      picture: &picture,
      base: &base,
      languages: &languages,
    }));
    let Ok(out) = beside(&base, "tsv");

    self.languages = Some(languages);
    self.live = match started {
      Some(running) => LiveText::Recognizing {
        section,
        running,
        out,
        stage: Stage::Transcript,
      },
      None => LiveText::Read {
        section,
        paragraphs: Vec::new(),
      },
    };

    Ok(Update::None)
  }
}

trait RecognitionServices {
  fn capture(
    &mut self,
    command: &mut std::process::Command,
  ) -> std::io::Result<std::process::Output>;

  fn start(&mut self, command: &mut std::process::Command) -> std::io::Result<BoundToParent>;
}

struct LocalRecognition;

impl LocalRecognition {
  fn run<Value, Error>(
    effect: impl console_operating_system::Effect<Value, Error, Self>,
  ) -> Result<Value, Error> {
    console_operating_system::Effect::run(effect.provide(Self), &mut ())
  }
}

impl RecognitionServices for LocalRecognition {
  fn capture(
    &mut self,
    command: &mut std::process::Command,
  ) -> std::io::Result<std::process::Output> {
    console_program_lifetime::Effect::run(console_program_lifetime::capture_output(), command)
  }

  fn start(&mut self, command: &mut std::process::Command) -> std::io::Result<BoundToParent> {
    console_operating_system::Effect::run(
      console_operating_system::program_lifetime::alongside(),
      command,
    )
  }
}

#[must_use = "this effect does nothing until it is run"]
fn installed_languages<Dependency: RecognitionServices>()
-> impl console_operating_system::Effect<Vec<String>, Never, Dependency> {
  |recognizer: &mut Dependency| {
    let Ok(mut asking) = Program::Tesseract.command();

    Ok(match recognizer.capture(asking.arg("--list-langs")) {
      Ok(answered) => {
        let Ok(languages) = live_text::installed(&answered.stdout);

        languages
      }
      Err(fault) => {
        eprintln!("books: tesseract would not say which languages it has: {fault}");

        Vec::new()
      }
    })
  }
}

fn beside(base: &Path, ending: &str) -> Result<PathBuf, Never> {
  let mut named = base.as_os_str().to_owned();

  named.push(".");
  named.push(ending);

  Ok(PathBuf::from(named))
}

#[must_use = "this effect does nothing until it is run"]
fn text_layer<Dependency: console_operating_system_atomic_writes::filesystem::FileSystem>(
  at: &Path,
  section: u32,
) -> impl console_operating_system_atomic_writes::Effect<Vec<Paragraph>, Never, Dependency> {
  move |files: &mut Dependency| {
    Ok(
      match console_operating_system_atomic_writes::Effect::run(
        portable_document::opened(at),
        files,
      ) {
        Ok(document) => {
          let Ok(paragraphs) = document.text(section);

          paragraphs
        }
        Err(fault) => {
          eprintln!("books: {}: reading its words: {fault}", at.display());

          Vec::new()
        }
      },
    )
  }
}

#[must_use = "this effect does nothing until it is run"]
fn recognize<Dependency: RecognitionServices>(
  asked: Recognition<'_>,
) -> impl console_operating_system::Effect<Option<BoundToParent>, Never, Dependency> {
  move |recognizer: &mut Dependency| recognize_text(asked, recognizer)
}

fn recognize_text(
  asked: Recognition<'_>,
  recognizer: &mut impl RecognitionServices,
) -> Result<Option<BoundToParent>, Never> {
  let Ok(mut asking) = Program::Tesseract.command();

  match asked {
    Recognition::Script { picture, base } => asking
      .arg(picture)
      .arg(base)
      .args(["--psm", "0", "-l", "osd"]),
    Recognition::Transcript {
      picture,
      base,
      languages,
    } => asking.arg(picture).arg(base).args(["-l", languages, "tsv"]),
  };

  asking
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());

  Ok(match recognizer.start(&mut asking) {
    Ok(running) => Some(running),
    Err(fault) => {
      eprintln!("books: tesseract would not start: {fault}");

      None
    }
  })
}

struct Placement {
  spot: Spot,
  origin: Point<i32>,
  context: String,
  scope: Scope,
}

fn page_text(lines: &[pages::Line]) -> Result<String, Never> {
  let mut text = String::new();
  let mut last: Option<u32> = None;

  for line in lines {
    let between = match (text.is_empty(), last == Some(line.block)) {
      (true, _) => "",
      (false, true) => " ",
      (false, false) => "\n",
    };

    text.push_str(between);
    text.push_str(&line.text);
    last = Some(line.block);
  }

  Ok(text)
}

fn line_origin(line: &pages::Line, room: Size<u32>) -> Result<Point<i32>, Never> {
  let Ok(column) = appearance::column(room);
  let Ok(left) = fitted::<u32, i32>(column.left);
  let Ok(down) = fitted::<u32, i32>(READING_EDGE.within_limits_add(line.top));

  Ok(Point { x: left, y: down })
}

fn nearest_line(
  lines: &[pages::Line],
  at: Point<i32>,
  room: Size<u32>,
  appearance: Appearance,
) -> Result<Option<&pages::Line>, Never> {
  Ok(lines.iter().min_by_key(|line| {
    let Ok(origin) = line_origin(line, room);
    let Ok(tall) = appearance.line_height(line.style);
    let Ok(half) = fitted::<u32, i32>(tall.within_limits_divide(2));

    origin.y.within_limits_add(half).abs_diff(at.y)
  }))
}

fn width_of(text: &str, style: Style, appearance: Appearance) -> Result<u32, Never> {
  let Ok((font, weight)) = appearance.styled(style);
  let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
    Run {
      said: text,
      weight,
      width: 4096,
    },
    &font,
  );

  Ok(measured.width)
}

fn length(text: &str) -> Result<u32, Never> {
  fitted::<_, u32>(text.len())
}

fn letter_at(line: &pages::Line, across: i32, appearance: Appearance) -> Result<u32, Never> {
  let Ok(across_2) = fitted::<i32, u32>(across.max(0));
  let last = line
    .text
    .char_indices()
    .map(|(at, _)| at)
    .skip(1)
    .chain(std::iter::once(line.text.len()))
    .take_while(|end| {
      let before = match line.text.get(..*end) {
        Some(before) => before,
        None => "",
      };
      let Ok(wide) = width_of(before, line.style, appearance);

      wide <= across_2
    })
    .last()
    .map(fitted::<_, u32>);

  Ok(match last {
    Some(Ok(end)) => end,
    None => 0,
  })
}

fn centered_picture(pixels: Pixels, area: Size<u32>) -> Result<Shape, Never> {
  let Ok(size) = console_media_pictures::fit_within(
    Size {
      width: pixels.width,
      height: pixels.height,
    },
    area,
  );
  let Ok(across) = fitted::<u32, i32>(
    area
      .width
      .within_limits_subtract(size.width)
      .within_limits_divide(2),
  );
  let Ok(down) = fitted::<u32, i32>(
    area
      .height
      .within_limits_subtract(size.height)
      .within_limits_divide(2),
  );

  let Ok(picture) = Picture::rectangular(Point { x: across, y: down }, size, pixels);
  Ok(Shape::Picture(picture))
}

fn text_page_shapes(
  lines: &[pages::Line],
  room: Size<u32>,
  ink: Oklch,
  appearance: Appearance,
) -> Result<Vec<Shape>, Never> {
  let Ok(column) = appearance::column(room);
  let Ok(left) = fitted::<u32, i32>(column.left);
  let mut shapes = Vec::new();

  for line in lines {
    let Ok((font, weight)) = appearance.styled(line.style);
    let Ok(down) = fitted::<u32, i32>(READING_EDGE.within_limits_add(line.top));

    shapes.push(Shape::Text(Text {
      at: Point { x: left, y: down },
      width: column.width.within_limits_add(READING_EDGE),
      said: line.text.clone(),
      weight,
      font,
      ink,
    }));
  }

  Ok(shapes)
}

fn reader_shapes(
  reader: &mut Reader,
  annotations: &Annotations,
  look: Look,
  room: Size<u32>,
  device: Size<u32>,
) -> Result<Vec<Shape>, Never> {
  let Ok(()) = reader.ensure_layout(room);
  let Ok(()) = reader.ask_live_text(annotations.tool, &annotations.notes);
  let Ok(ground) = background(room, look.ground);
  let mut shapes = vec![ground];
  let Ok(lines) = reader.text_lines();

  match lines {
    Some(lines_2) => {
      let Ok(marked) = highlight_shapes(reader, annotations, lines_2, room, look);
      let Ok(cursor) = cursor_shapes(reader, annotations.cursor, lines_2, room, look);
      let Ok(text) = text_page_shapes(lines_2, room, look.ink, reader.appearance);

      shapes.extend(marked);
      shapes.extend(cursor);
      shapes.extend(text);
    }
    None => {
      let Ok(pixels) = reader.current_picture(device);

      match pixels {
        Some(pixels_2) => {
          let Ok(shape) = centered_picture(pixels_2, room);
          let Ok(marked) = picture_highlight_shapes(reader, annotations, room, look);

          shapes.push(shape);
          shapes.extend(marked);
        }
        None => {}
      }
    }
  }

  let Ok(written) = stroke_shapes(reader, annotations, room, look);
  let Ok(footer) = footer(reader, room, look);
  let Ok(frames) = note_frames(reader, annotations, room);
  let Ok(noted) = note_shapes(&frames, look);
  let Ok(rail) = rail_shapes(
    Tools {
      tool: annotations.tool,
      scope: annotations.scope,
    },
    room,
    look,
  );

  shapes.extend(written);
  shapes.extend(footer);
  shapes.extend(noted);
  shapes.extend(rail);

  Ok(shapes)
}

fn highlight_runs(
  reader: &Reader,
  annotations: &Annotations,
) -> Result<Vec<(u32, std::ops::Range<u32>, Underline)>, Never> {
  let mut runs: Vec<(u32, std::ops::Range<u32>, Underline)> = annotations
    .notes
    .iter()
    .reject(|note| note.spot.section != reader.section)
    .flat_map(|note| match note.mark {
      Mark::Highlight { end } => Some((note.spot.block, note.spot.start..end, Underline::Filled)),
      Mark::Text { end, .. } => Some((note.spot.block, note.spot.start..end, Underline::Ruled)),
      Mark::Handwriting { .. } => None,
    })
    .collect();

  match annotations.gesture {
    Gesture::Selecting { from, to } => {
      let Ok(text) = reader.block_text(from.block);
      let Ok(end) = highlight_runs_for_selecting(from, to, text);
      let Ok(run) = text.map_or_else(
        || Ok(from.start..end),
        |_| reader.widen(from.block, from.start..end),
      );

      runs.push((from.block, run, Underline::Filled));
    }
    Gesture::None | Gesture::Drawing(_) | Gesture::Erasing => {}
  }

  Ok(runs)
}

fn highlight_runs_for_selecting(from: Spot, to: Spot, text: Option<&str>) -> Result<u32, Never> {
  match (to.block.cmp(&from.block), text) {
    (std::cmp::Ordering::Equal, _) => Ok(to.start),
    (std::cmp::Ordering::Greater, Some(text_2)) => length(text_2),
    (std::cmp::Ordering::Greater, None) | (std::cmp::Ordering::Less, _) => Ok(0),
  }
}

fn highlight_shapes(
  reader: &Reader,
  annotations: &Annotations,
  lines: &[pages::Line],
  room: Size<u32>,
  look: Look,
) -> Result<Vec<Shape>, Never> {
  let Ok(runs) = highlight_runs(reader, annotations);
  let mut shapes = Vec::new();

  for line in lines {
    let Ok(wide) = length(&line.text);
    let ends = line.start..line.start.within_limits_add(wide);

    for (_, run, underline) in runs.iter().reject(|(block, _, _)| *block != line.block) {
      let Ok(from) = console_core_number_conversion::index(
        run.start.max(ends.start).within_limits_subtract(line.start),
      );
      let Ok(to) = console_core_number_conversion::index(
        run.end.min(ends.end).within_limits_subtract(line.start),
      );

      match (from < to, line.text.get(..from), line.text.get(..to)) {
        (true, Some(before), Some(through)) => {
          let Ok(left) = width_of(before, line.style, reader.appearance);
          let Ok(right) = width_of(through, line.style, reader.appearance);
          let Ok(tall) = reader.appearance.line_height(line.style);
          let Ok(origin) = line_origin(line, room);
          let Ok(at) = offset(origin, Point { x: left, y: 0 });

          let size = Size {
            width: right.within_limits_subtract(left),
            height: tall,
          };
          let Ok(shape) = marked_line_shape(underline, at, size, look);

          shapes.push(shape);
        }
        (false, _, _) | (true, None, _) | (true, _, None) => {}
      }
    }
  }

  Ok(shapes)
}

fn marked_line_shape(
  underline: &Underline,
  at: Point<i32>,
  size: Size<u32>,
  look: Look,
) -> Result<Shape, Never> {
  Ok(match underline {
    Underline::Filled => Shape::Panel(Panel {
      at,
      size,
      round: Round(3),
      fill: look.highlight,
      edge: Edge::None,
    }),
    Underline::Ruled => {
      let Ok(under) = offset(
        at,
        Point {
          x: 0,
          y: size.height.within_limits_subtract(2),
        },
      );
      let Ok(end) = offset(
        under,
        Point {
          x: size.width,
          y: 0,
        },
      );

      Shape::Line(console_panel_user_interface::ui::shapes::Line {
        from: under,
        to: end,
        width: 2,
        color: look.pen,
      })
    }
  })
}

fn highlight_color(underline: Underline, look: Look) -> Result<Oklch, Never> {
  Ok(match underline {
    Underline::Filled => look.highlight,
    Underline::Ruled => look.pen,
  })
}

fn picture_highlight_shapes(
  reader: &Reader,
  annotations: &Annotations,
  room: Size<u32>,
  look: Look,
) -> Result<Vec<Shape>, Never> {
  let Ok(runs) = highlight_runs(reader, annotations);
  let Ok(paragraphs) = reader.paragraphs();
  let Ok(frame) = reader.picture_frame(room);

  let (paragraphs_3, frame_3) = match (paragraphs, frame) {
    (Some(paragraphs_2), Some(frame_2)) => (paragraphs_2, frame_2),
    (None, _) | (_, None) => return Ok(Vec::new()),
  };

  let mut shapes = Vec::new();
  let cursor = annotations.cursor.map(|block| (block, 0..u32::MAX));
  let marked = runs
    .iter()
    .map(|(block, run, underline)| {
      let Ok(color) = highlight_color(*underline, look);

      (*block, run.clone(), color)
    })
    .chain(cursor.map(|(block, run)| (block, run, look.pen)));

  for (block, run, color) in marked {
    let Ok(covered) = covered_areas(paragraphs_3, block, run);

    for area in covered {
      let Ok(placed) = on_the_frame(area, frame_3);

      shapes.push(Shape::Line(
        console_panel_user_interface::ui::shapes::Line {
          from: placed.0,
          to: placed.1,
          width: 4,
          color,
        },
      ));
    }
  }

  Ok(shapes)
}

fn covered_areas(
  paragraphs: &[Paragraph],
  block: u32,
  run: std::ops::Range<u32>,
) -> Result<Vec<live_text::Area>, Never> {
  let Ok(at) = console_core_number_conversion::index(block);

  match paragraphs.get(at) {
    Some(paragraph) => live_text::areas(paragraph, &run),
    None => Ok(Vec::new()),
  }
}

fn on_the_frame(area: live_text::Area, frame: Panel) -> Result<(Point<i32>, Point<i32>), Never> {
  let wide = f64::from(frame.size.width);
  let tall = f64::from(frame.size.height);
  let Ok(left) = console_core_number_conversion::whole_i32(area.left.0 * wide);
  let Ok(right) = console_core_number_conversion::whole_i32((area.left.0 + area.width.0) * wide);
  let Ok(under) = console_core_number_conversion::whole_i32((area.top.0 + area.height.0) * tall);
  let down = frame.at.y.within_limits_add(under).within_limits_add(2);

  Ok((
    Point {
      x: frame.at.x.within_limits_add(left),
      y: down,
    },
    Point {
      x: frame.at.x.within_limits_add(right),
      y: down,
    },
  ))
}

fn cursor_shapes(
  reader: &Reader,
  cursor: Option<u32>,
  lines: &[pages::Line],
  room: Size<u32>,
  look: Look,
) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();

  for line in lines.iter().reject(|line| Some(line.block) != cursor) {
    let Ok(origin) = line_origin(line, room);
    let Ok(tall) = reader.appearance.line_height(line.style);

    shapes.push(Shape::Panel(Panel {
      at: Point {
        x: origin.x.within_limits_subtract(12),
        y: origin.y,
      },
      size: Size {
        width: 4,
        height: tall,
      },
      round: Round(2),
      fill: look.pen,
      edge: Edge::None,
    }));
  }

  Ok(shapes)
}

fn segments(stroke: &Stroke, origin: Point<i32>, color: Oklch) -> Result<Vec<Shape>, Never> {
  let points: Vec<Point<i32>> = stroke
    .0
    .iter()
    .map(|at| Point {
      x: at.x.within_limits_add(origin.x),
      y: at.y.within_limits_add(origin.y),
    })
    .collect();

  Ok(match points.as_slice() {
    [only] => vec![Shape::Line(
      console_panel_user_interface::ui::shapes::Line {
        from: *only,
        to: *only,
        width: PEN,
        color,
      },
    )],
    points_2 => points_2
      .windows(2)
      .flat_map(|pair| match pair {
        [from, to] => Some(Shape::Line(
          console_panel_user_interface::ui::shapes::Line {
            from: *from,
            to: *to,
            width: PEN,
            color,
          },
        )),
        _ => None,
      })
      .collect(),
  })
}

fn stroke_shapes(
  reader: &Reader,
  annotations: &Annotations,
  room: Size<u32>,
  look: Look,
) -> Result<Vec<Shape>, Never> {
  let Ok(measured) = reader.measure(room);
  let mut shapes = Vec::new();

  for note in annotations
    .notes
    .iter()
    .reject(|note| note.spot.section != reader.section)
  {
    let Ok(origin) = match note.mark {
      Mark::Handwriting { .. } => reader.origin_on_page(note.spot, room),
      Mark::Highlight { .. } | Mark::Text { .. } => Ok(None),
    };

    let Ok(()) = stroke_shapes_for_note(look, measured, &mut shapes, note, origin);
  }

  match &annotations.gesture {
    Gesture::Drawing(stroke) => {
      let Ok(drawn) = segments(stroke, Point { x: 0, y: 0 }, look.pen);

      shapes.extend(drawn);
    }
    Gesture::None | Gesture::Selecting { .. } | Gesture::Erasing => {}
  }

  Ok(shapes)
}

fn stroke_shapes_for_note(
  look: Look,
  measured: Option<u32>,
  shapes: &mut Vec<Shape>,
  note: &Note,
  origin: Option<Point<i32>>,
) -> Result<(), Never> {
  match (&note.mark, origin, measured) {
    (Mark::Handwriting { strokes, size, .. }, Some(origin_2), Some(now)) => {
      for stroke in strokes {
        let Ok(grown) = relative(
          stroke,
          Point { x: 0, y: 0 },
          Scale {
            written: *size,
            now,
          },
        );
        let Ok(drawn) = segments(&grown, origin_2, look.pen);

        shapes.extend(drawn);
      }
    }
    (Mark::Handwriting { .. } | Mark::Highlight { .. } | Mark::Text { .. }, _, _) => {}
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunPlace {
  top: i32,
  bottom: i32,
  left: i32,
  icon: Point<i32>,
}

fn note_font() -> Result<(Font, u32), Never> {
  let Ok(font) = font(SANS, NOTE_TEXT);
  let Ok(tall) = line_height_of(&font, Weight::Plain);

  Ok((font, tall.within_limits_multiply(5).within_limits_divide(4)))
}

fn card_lines(text: &str, writing: Typing, wide: u32) -> Result<Vec<String>, Never> {
  let Ok((font, _)) = note_font();
  let shown = match writing {
    Typing::Yes => format!("{text}{CARET}"),
    Typing::No => text.to_string(),
  };
  let mut lines = Vec::new();

  for paragraph in shown.split('\n') {
    let Ok(wrapped) = console_panel_user_interface::ui::painting::wrapped(
      Run {
        said: paragraph,
        weight: Weight::Plain,
        width: wide,
      },
      &font,
    );

    match wrapped.len() {
      0 => lines.push(String::new()),
      1.. => lines.extend(wrapped),
    }
  }

  Ok(lines)
}

fn note_frames(
  reader: &Reader,
  annotations: &Annotations,
  room: Size<u32>,
) -> Result<Vec<NoteFrame>, Never> {
  let Ok(column) = appearance::column(room);
  let Ok(left) = fitted::<u32, i32>(column.left);
  let Ok(edge) = fitted::<u32, i32>(READING_EDGE);
  let written = annotations.writing.as_ref().map(|writing| writing.at);
  let mut frames = Vec::new();

  for note in annotations
    .notes
    .iter()
    .reject(|note| note.spot.section != reader.section)
  {
    let (end, text, popup) = match &note.mark {
      Mark::Text { end, text, popup } => (*end, text, *popup),
      Mark::Highlight { .. } | Mark::Handwriting { .. } => continue,
    };
    let writing = Typing::from(written == Some(note.spot));
    let Ok(placed) = reader.run_place(note.spot, end, room);

    let Ok(position) = note_position(placed, writing, Point { x: left, y: edge });
    let place = match position {
      Some(place) => place,
      None => continue,
    };

    let Ok(shown) = note_frames_shown(room, text, popup, writing, place);

    frames.push(NoteFrame {
      at: note.spot,
      shown,
    });
  }

  Ok(frames)
}

fn note_position(
  placed: Option<RunPlace>,
  writing: Typing,
  fallback: Point<i32>,
) -> Result<Option<RunPlace>, Never> {
  Ok(match (placed, writing) {
    (Some(place), _) => Some(place),
    (None, Typing::Yes) => Some(RunPlace {
      top: fallback.y,
      bottom: fallback.y,
      left: fallback.x,
      icon: fallback,
    }),
    (None, Typing::No) => None,
  })
}

fn note_frames_shown(
  room: Size<u32>,
  text: &str,
  popup: Popup,
  writing: Typing,
  place: RunPlace,
) -> Result<Shown, Never> {
  Ok(match (popup, writing) {
    (Popup::Closed, Typing::No) => Shown::Icon(Panel {
      at: place.icon,
      size: Size {
        width: NOTE_ICON,
        height: NOTE_ICON,
      },
      round: Round(NOTE_ICON.within_limits_divide(2)),
      fill: Oklch::BLACK,
      edge: Edge::None,
    }),
    (Popup::Open, _) | (Popup::Closed, Typing::Yes) => {
      let Ok(card) = card(text, writing, place, room);

      card
    }
  })
}

fn card(text: &str, writing: Typing, place: RunPlace, room: Size<u32>) -> Result<Shown, Never> {
  let wide = NOTE_WIDE.min(
    room
      .width
      .within_limits_subtract(READING_EDGE.within_limits_multiply(2)),
  );
  let close = NOTE_ICON.within_limits_add(4);
  let Ok(lines) = card_lines(
    text,
    writing,
    wide
      .within_limits_subtract(NOTE_PADDING.within_limits_multiply(2))
      .within_limits_subtract(close),
  );
  let Ok((_, line)) = note_font();
  let Ok(count) = fitted::<_, u32>(lines.len());
  let tall = NOTE_PADDING
    .within_limits_multiply(2)
    .within_limits_add(line.within_limits_multiply(count.max(1)));
  let Ok(across) = fitted::<u32, i32>(room.width.within_limits_subtract(wide));
  let Ok(high) = fitted::<u32, i32>(tall);
  let Ok(floor) = fitted::<u32, i32>(room.height.within_limits_subtract(8));
  let below = place.bottom.within_limits_add(6);
  let down = match below.within_limits_add(high).cmp(&floor) {
    core::cmp::Ordering::Less | core::cmp::Ordering::Equal => below,
    core::cmp::Ordering::Greater => place
      .top
      .within_limits_subtract(6)
      .within_limits_subtract(high)
      .max(0),
  };
  let at = Point {
    x: place.left.min(across).max(0),
    y: down,
  };
  let Ok(close_at) = offset(
    at,
    Point {
      x: wide.within_limits_subtract(close).within_limits_subtract(4),
      y: 4,
    },
  );

  Ok(Shown::Card {
    card: Panel {
      at,
      size: Size {
        width: wide,
        height: tall,
      },
      round: Round(8),
      fill: Oklch::BLACK,
      edge: Edge::None,
    },
    close: Panel {
      at: close_at,
      size: Size {
        width: close,
        height: close,
      },
      round: Round(close.within_limits_divide(2)),
      fill: Oklch::BLACK,
      edge: Edge::None,
    },
    lines,
  })
}

fn note_part(frames: &[NoteFrame], at: Point<i32>) -> Result<Option<(Spot, NotePart)>, Never> {
  Ok(frames.iter().rev().find_map(|frame| {
    let part = match &frame.shown {
      Shown::Icon(icon) => match icon.covers(at) {
        Ok(console_panel_user_interface::ui::shapes::Covers::Yes) => Some(NotePart::Icon),
        Ok(console_panel_user_interface::ui::shapes::Covers::No) => None,
      },
      Shown::Card { card, close, .. } => {
        let Ok(hit) = card_part(card, close, at);
        hit
      }
    };

    part.map(|part_2| (frame.at, part_2))
  }))
}

fn card_part(card: &Panel, close: &Panel, at: Point<i32>) -> Result<Option<NotePart>, Never> {
  use console_panel_user_interface::ui::shapes::Covers;
  let Ok(on_close) = close.covers(at);
  let Ok(on_card) = card.covers(at);
  Ok(match (on_close, on_card) {
    (Covers::Yes, _) => Some(NotePart::Close),
    (Covers::No, Covers::Yes) => Some(NotePart::Card),
    (Covers::No, Covers::No) => None,
  })
}

fn note_shapes(frames: &[NoteFrame], look: Look) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();
  let Ok(icons) = font(console_core_fonts::ICONS, 20);
  let Ok((words, line)) = note_font();

  for frame in frames {
    match &frame.shown {
      Shown::Icon(icon) => {
        let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
          Run {
            said: NOTE,
            weight: Weight::Plain,
            width: NOTE_ICON,
          },
          &icons,
        );
        let Ok(at) = offset(
          icon.at,
          Point {
            x: NOTE_ICON
              .within_limits_subtract(measured.width)
              .within_limits_divide(2),
            y: NOTE_ICON
              .within_limits_subtract(measured.height)
              .within_limits_divide(2),
          },
        );

        shapes.push(Shape::Panel(Panel {
          fill: look.highlight,
          ..*icon
        }));
        shapes.push(Shape::Text(Text {
          at,
          width: NOTE_ICON,
          said: NOTE.to_string(),
          weight: Weight::Plain,
          font: icons.clone(),
          ink: look.ink,
        }));
      }
      Shown::Card { card, close, lines } => {
        let Ok(cross) = font(SANS, 14);
        let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
          Run {
            said: marks::SHUT,
            weight: Weight::Plain,
            width: close.size.width,
          },
          &cross,
        );
        let Ok(cross_at) = offset(
          close.at,
          Point {
            x: close
              .size
              .width
              .within_limits_subtract(measured.width)
              .within_limits_divide(2),
            y: close
              .size
              .height
              .within_limits_subtract(measured.height)
              .within_limits_divide(2),
          },
        );

        shapes.push(Shape::Panel(Panel {
          fill: look.highlight,
          edge: Edge::Of {
            wide: 1,
            color: look.ink,
          },
          ..*card
        }));
        shapes.push(Shape::Text(Text {
          at: cross_at,
          width: close.size.width,
          said: marks::SHUT.to_string(),
          weight: Weight::Plain,
          font: cross,
          ink: look.ink,
        }));

        for (row, said) in (0_u32..).zip(lines) {
          let Ok(at) = offset(
            card.at,
            Point {
              x: NOTE_PADDING,
              y: NOTE_PADDING.within_limits_add(row.within_limits_multiply(line)),
            },
          );

          shapes.push(Shape::Text(Text {
            at,
            width: card
              .size
              .width
              .within_limits_subtract(NOTE_PADDING.within_limits_multiply(2)),
            said: said.clone(),
            weight: Weight::Plain,
            font: words.clone(),
            ink: look.ink,
          }));
        }
      }
    }
  }

  Ok(shapes)
}

fn glyph(rail: Rail, scope: Scope) -> Result<&'static str, Never> {
  Ok(match (rail, scope) {
    (Rail::Tool(tool), _) => return tool_glyph(tool),
    (Rail::Scope, Scope::Page) => ON_THE_PAGE,
    (Rail::Scope, Scope::Paragraph) => ON_THE_PARAGRAPH,
    (Rail::Undo, _) => UNDO,
    (Rail::Redo, _) => REDO,
  })
}

fn tool_glyph(tool: Tool) -> Result<&'static str, Never> {
  Ok(match tool {
    Tool::Read => READING,
    Tool::Highlight => MARKER,
    Tool::Text => NOTE,
    Tool::Pen => PENCIL,
    Tool::Eraser => ERASER,
  })
}

fn rail_shapes(tools: Tools, room: Size<u32>, look: Look) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();

  for (index, rail) in (0_u32..).zip(RAIL) {
    let Ok(button) = rail_button(room, index);
    let (fill, ink) = match Highlight::from(rail == Rail::Tool(tools.tool)) {
      Highlight::On => (look.ink, look.ground),
      Highlight::Off => (look.ground, look.ink),
    };
    let Ok(said) = glyph(rail, tools.scope);
    let Ok(font) = font(console_core_fonts::ICONS, 20);
    let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
      Run {
        said,
        weight: Weight::Plain,
        width: RAIL_BUTTON,
      },
      &font,
    );
    let Ok(at) = offset(
      button.at,
      Point {
        x: RAIL_BUTTON
          .within_limits_subtract(measured.width)
          .within_limits_divide(2),
        y: RAIL_BUTTON
          .within_limits_subtract(measured.height)
          .within_limits_divide(2),
      },
    );

    shapes.push(Shape::Panel(Panel {
      fill,
      edge: Edge::Of {
        wide: 1,
        color: look.ink,
      },
      ..button
    }));
    shapes.push(Shape::Text(Text {
      at,
      width: RAIL_BUTTON,
      said: said.to_string(),
      weight: Weight::Plain,
      font,
      ink,
    }));
  }

  Ok(shapes)
}

fn footer(reader: &Reader, room: Size<u32>, look: Look) -> Result<Vec<Shape>, Never> {
  let Ok(location) = reader.location();
  let Ok(column) = appearance::column(room);
  let Ok(left) = fitted::<u32, i32>(column.left);
  let Ok(down) = fitted::<u32, i32>(room.height.within_limits_subtract(34));
  let Ok(reading) = footer_reading(reader);
  let text = format!("{}    {}%{reading}", reader.book.title, location.percent);
  let style = TextStyle {
    size: 13,
    weight: Weight::Plain,
    width: column.width,
  };
  let Ok(text_2) = text_shape(&text, Point { x: left, y: down }, style, look.ink);
  let Ok(close) = close_area(room);
  let mut shapes = vec![text_2];
  let Ok(()) = strip::paint_control(
    &mut shapes,
    close,
    marks::SHUT,
    strip::Control::Ready,
    &look.chrome,
  );

  for turn in [Turn::Back, Turn::Forward] {
    let Ok(bar) = turn_bar(room, turn);
    let Ok(drawn) = turn_bar_shapes(bar, turn, look);

    shapes.extend(drawn);
  }

  match reader.content {
    Content::Publication { .. } => {
      let Ok(letters) = zoom_shapes(look);

      shapes.extend(letters);
    }
    Content::PortableDocument { .. } | Content::Comic(_) => {}
  }

  Ok(shapes)
}

fn footer_reading(reader: &Reader) -> Result<&str, Never> {
  Ok(match &reader.live {
    LiveText::Recognizing { section, .. } => match section.cmp(&reader.section) {
      core::cmp::Ordering::Equal => "    Reading the page\u{2026}",
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => "",
    },
    LiveText::Unasked | LiveText::Read { .. } => "",
  })
}

fn turn_bar_shapes(bar: Panel, turn: Turn, look: Look) -> Result<Vec<Shape>, Never> {
  let arrow = match turn {
    Turn::Back => BACK,
    Turn::Forward => FORWARD,
  };
  let style = TextStyle {
    size: 20,
    weight: Weight::Plain,
    width: bar.size.width,
  };
  let Ok(font) = font(SANS, style.size);
  let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
    Run {
      said: arrow,
      weight: style.weight,
      width: style.width,
    },
    &font,
  );
  let Ok(at) = offset(
    bar.at,
    Point {
      x: bar
        .size
        .width
        .within_limits_subtract(measured.width)
        .within_limits_divide(2),
      y: bar
        .size
        .height
        .within_limits_subtract(measured.height)
        .within_limits_divide(2),
    },
  );
  let Ok(arrow_2) = text_shape(arrow, at, style, look.ink);

  Ok(vec![
    Shape::Panel(Panel {
      fill: look.ground,
      edge: Edge::Of {
        wide: 1,
        color: look.ink,
      },
      ..bar
    }),
    arrow_2,
  ])
}

fn zoom_shapes(look: Look) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();

  for (zoom, size) in [(Zoom::ZoomedOut, 15), (Zoom::ZoomedIn, 24)] {
    let Ok(button) = zoom_button(zoom);
    let style = TextStyle {
      size,
      weight: Weight::Plain,
      width: CORNER,
    };
    let Ok(font) = font(SANS, style.size);
    let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
      Run {
        said: LETTER,
        weight: style.weight,
        width: style.width,
      },
      &font,
    );
    let Ok(at) = offset(
      button.at,
      Point {
        x: CORNER
          .within_limits_subtract(measured.width)
          .within_limits_divide(2),
        y: CORNER
          .within_limits_subtract(measured.height)
          .within_limits_divide(2),
      },
    );
    let Ok(letter) = text_shape(LETTER, at, style, look.ink);

    shapes.push(letter);
  }

  Ok(shapes)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
  chrome: Wearing,
  ground: Oklch,
  ink: Oklch,
  pen: Oklch,
  highlight: Oklch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tools {
  tool: Tool,
  scope: Scope,
}

fn look(wearing: &Wearing, appearance: Appearance) -> Result<Look, Never> {
  let Ok(ground) = appearance.ground(wearing);
  let Ok(ink) = appearance.ink(wearing);
  let highlight = match appearance.background {
    appearance::Paint::Desktop => wearing.fill,
    appearance::Paint::Chosen(_) => {
      let Ok(tint) = wearing
        .fill
        .at(ground.lightness * 0.8 + wearing.fill.lightness * 0.2);
      tint
    }
  };

  Ok(Look {
    chrome: *wearing,
    ground,
    ink,
    pen: wearing.pink,
    highlight,
  })
}

impl App {
  fn poll_live_text(&mut self) -> Result<Update, Never> {
    match &mut self.view {
      View::Reader(reader) => reader.poll_live_text(),
      View::Library => Ok(Update::None),
    }
  }

  fn reload_appearance(&mut self) -> Result<Update, Never> {
    let Ok(chosen) = Appearance::current();

    Ok(match Modification::from(chosen != self.appearance) {
      Modification::No => Update::None,
      Modification::Yes => {
        self.appearance = chosen;

        match &mut self.view {
          View::Reader(reader) => {
            reader.appearance = chosen;
            reader.layout_size = Size {
              width: 0,
              height: 0,
            };
          }
          View::Library => {}
        }

        Update::Redraw
      }
    })
  }
}

fn draw(app: &mut App, surface: &mut Surface) -> Result<(), SurfaceError> {
  let Ok(room) = logical_size(surface);
  let Ok(scale) = surface.scale();
  let Ok(device) = scale.device(room);

  let shapes = match &mut app.view {
    View::Library => library_shapes(app, room, device),
    View::Reader(reader) => {
      let Ok(look) = look(&app.wearing, app.appearance);

      reader_shapes(reader, &app.annotations, look, room, device)
    }
  };

  let Ok(input) = match app.view {
    View::Library => app.library.search_input_state(room),
    View::Reader(_) => Ok(None),
  };
  let Ok(()) = surface.set_text_input(input);
  let Ok(shapes_2) = shapes;

  window::redraw(surface, room, &shapes_2, "books")
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
  use console_panel_user_interface::reading::appearance::Paint;
  use console_panel_user_interface::ui::surface::{KeyPressKind, Keysym};

  #[test]
  fn a_book_that_lands_in_books_while_the_library_is_open_is_on_the_shelf()
  -> Result<(), Box<dyn std::error::Error>> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("books-landing"),
    )?;
    let Ok(folder) = library::books_folder(&home);
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(&folder))?;
    let Ok(mut open) = Library::of(home.clone());

    let Ok(before) = open.visible_books();
    assert!(before.is_empty());

    let book = folder.join("Meditations [2680].epub");
    LocalFiles::run(console_operating_system_atomic_writes::whole(&book, b""))?;
    let Ok(music) = console_device_locations::LocalPlaces::run(
      console_device_locations::Folder::Music.under(&home),
    );
    let song = music.join("Africa [x].opus");

    let Ok(watched) = console_operating_system::files::file_paths::encode(&folder);
    let Ok(elsewhere) = open.apply_change(&Change {
      event_group: EventGroup::Path(watched.clone()),
      text: song.display().to_string(),
    });

    assert_eq!(elsewhere, Update::None, "a song is not a book");

    let Ok(landed) = open.apply_change(&Change {
      event_group: EventGroup::Path(watched.clone()),
      text: book.display().to_string(),
    });

    assert_eq!(
      landed,
      Update::Redraw,
      "the finished download went unnoticed"
    );
    let Ok(after) = open.visible_books();
    assert_eq!(after.len(), 1);

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[test]
  fn covers_made_while_the_library_is_open_are_drawn_without_a_press()
  -> Result<(), Box<dyn std::error::Error>> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("books-covers"),
    )?;
    let Ok(mut open) = Library::of(home.clone());
    let store = home.join("pictures");
    open.covers = Some(store.clone());

    assert_eq!(
      open.redraw_if_covers_changed(),
      Ok(Update::None),
      "nothing has been made yet"
    );

    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &store, b"covers",
    ))?;

    assert_eq!(
      open.redraw_if_covers_changed(),
      Ok(Update::Redraw),
      "the covers landed and the library went on showing blanks"
    );
    assert_eq!(
      open.redraw_if_covers_changed(),
      Ok(Update::None),
      "the same covers drawn twice"
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[test]
  fn a_book_is_read_on_the_page_and_in_the_ink_that_were_chosen()
  -> Result<(), Box<dyn std::error::Error>> {
    let palette = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../files/usr/local/lib/console/palette.sh"
      )),
    )?;
    let Ok(spent) = console_core_color::palette::read(&palette);
    let wearing = Wearing::out_of(&spent)?;
    let sepia = Oklch {
      lightness: 0.93,
      chroma: 0.045,
      hue: console_core_color::Hue(72.0),
    };
    let brown = Oklch {
      lightness: 0.42,
      chroma: 0.12,
      hue: console_core_color::Hue(36.0),
    };
    let chosen = Appearance {
      background: Paint::Chosen(sepia),
      text: Paint::Chosen(brown),
      ..Appearance::default()
    };

    let Ok(on_sepia) = look(&wearing, chosen);
    let Ok(on_the_desktop) = look(&wearing, Appearance::default());

    assert_eq!((on_sepia.ground, on_sepia.ink), (sepia, brown));
    assert_eq!(on_the_desktop.highlight, wearing.fill);
    assert_eq!(on_sepia.highlight.hue, wearing.fill.hue);
    assert_eq!(
      (on_the_desktop.ground, on_the_desktop.ink),
      (wearing.ground, wearing.text),
      "nothing chosen is the desktop's own"
    );

    Ok(())
  }

  #[test]
  fn the_bars_beside_the_page_turn_it_and_the_page_itself_is_left_for_notes()
  -> Result<(), &'static str> {
    let room = Size {
      width: 1280,
      height: 800,
    };
    let Ok(column) = appearance::column(room);
    let Ok(back) = turn_target(room, Turn::Back);
    let Ok(forward) = turn_target(room, Turn::Forward);
    let Ok(left) = fitted::<u32, i32>(column.left);
    let Ok(middle) = fitted::<u32, i32>(room.height.within_limits_divide(2));
    let Ok(page_middle) = fitted::<u32, i32>(
      column
        .left
        .within_limits_add(column.width.within_limits_divide(2)),
    );
    let Ok(right_edge) = fitted::<u32, i32>(room.width.within_limits_subtract(4));
    let Ok(back_bar) = turn_bar(room, Turn::Back);
    let Ok(half) = fitted::<u32, i32>(TURN_BAR.height.within_limits_divide(2));
    let beside_the_rail = back_bar.at.y.within_limits_add(half);

    assert_eq!(
      back.covers(Point {
        x: 4,
        y: beside_the_rail
      }),
      Ok(console_panel_user_interface::ui::shapes::Covers::Yes)
    );
    assert_eq!(
      forward.covers(Point {
        x: right_edge,
        y: beside_the_rail
      }),
      Ok(console_panel_user_interface::ui::shapes::Covers::Yes)
    );
    assert_eq!(
      back.covers(Point {
        x: left.within_limits_add(10),
        y: middle
      }),
      Ok(console_panel_user_interface::ui::shapes::Covers::No),
      "the text is not the bar"
    );
    assert_eq!(
      back.covers(Point { x: 4, y: 40 }),
      Ok(console_panel_user_interface::ui::shapes::Covers::No),
      "the bar is not the whole height"
    );
    assert!(
      back.size.height < room.height.within_limits_divide(4),
      "the bar is small"
    );

    for turn in [Turn::Back, Turn::Forward] {
      let Ok(target) = turn_target(room, turn);

      assert_eq!(
        target.covers(Point {
          x: page_middle,
          y: middle
        }),
        Ok(console_panel_user_interface::ui::shapes::Covers::No)
      );
    }

    Ok(())
  }

  #[test]
  fn the_tools_and_page_turn_rail_have_separate_targets() {
    for short in [
      ROOM,
      Size {
        width: 1280,
        height: 560,
      },
    ] {
      let Ok(bar) = turn_bar(short, Turn::Back);

      for index in (0_u32..).zip(RAIL).map(|(index, _)| index) {
        let Ok(button) = rail_button(short, index);

        assert!(
          button.at.y.within_limits_add(36) < bar.at.y,
          "the rail stands clear of the bar that turns back"
        );
      }
    }
  }

  const ROOM: Size<u32> = Size {
    width: 1280,
    height: 800,
  };

  #[derive(Debug)]
  enum Error {
    NotFound(&'static str),
    Disk(std::io::Error),
    TemporaryDirectory(console_operating_system_temporary_directories::Unmade),
    Palette(console_core_color::palette::PaletteError),
  }

  impl std::fmt::Display for Error {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      match self {
        Error::NotFound(what) => write!(to, "{what}"),
        Error::Disk(fault) => write!(to, "{fault}"),
        Error::TemporaryDirectory(fault) => write!(to, "{fault}"),
        Error::Palette(fault) => write!(to, "{fault}"),
      }
    }
  }

  impl From<&'static str> for Error {
    fn from(what: &'static str) -> Self {
      Error::NotFound(what)
    }
  }

  impl From<std::io::Error> for Error {
    fn from(fault: std::io::Error) -> Self {
      Error::Disk(fault)
    }
  }

  impl From<console_operating_system_temporary_directories::Unmade> for Error {
    fn from(fault: console_operating_system_temporary_directories::Unmade) -> Self {
      Error::TemporaryDirectory(fault)
    }
  }

  impl From<console_core_color::palette::PaletteError> for Error {
    fn from(fault: console_core_color::palette::PaletteError) -> Self {
      Error::Palette(fault)
    }
  }

  fn reading(named: &str) -> Result<(App, PathBuf), Error> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(named),
    )?;
    let palette = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../files/usr/local/lib/console/palette.sh"
      )),
    )?;
    let Ok(spent) = console_core_color::palette::read(&palette);
    let wearing = Wearing::out_of(&spent)?;
    let Ok(library) = Library::of(home.clone());
    let Ok(annotations) = Annotations::empty();
    let Ok(drafts) = window::Recovery::under(&home);
    let mut app = App {
      drafts,
      controls: Controls::default(),
      library,
      view: View::Library,
      wearing,
      appearance: Appearance::default(),
      pointer_down: None,
      pointer_at: None,
      pinch: None,
      annotations,
      keyboard: |_| Ok(()),
    };
    let Ok(()) = app.open_path(Path::new(concat!(
      env!("CARGO_MANIFEST_DIR"),
      "/../console-core-electronic-publication-files/tests/a-short-book.epub"
    )));

    match &mut app.view {
      View::Reader(reader) => {
        let Ok(()) = reader.ensure_layout(ROOM);
      }
      View::Library => return Err(Error::NotFound("the book did not open")),
    }

    Ok((app, home))
  }

  fn reader(app: &App) -> Result<&Reader, Error> {
    match &app.view {
      View::Reader(reader) => Ok(reader),
      View::Library => Err(Error::NotFound("the book closed")),
    }
  }

  #[test]
  fn escape_leaves_the_library_search_without_clearing_it() -> Result<(), Error> {
    let (mut app, home) = reading("books-escape-search")?;
    app.view = View::Library;
    let Ok(query) = TextField::holding("story");
    app.library.search = query;
    app.library.search_focus = SearchFocus::Field(None);
    assert_eq!(app.edits(), Ok(Edits::Saved));
    let Ok(escape) = KeyPress::unmodified(Keysym::Escape);

    assert!(matches!(
      app.key_pressed_with_modifiers(escape, ROOM),
      Ok(Update::Redraw)
    ));
    assert!(matches!(app.library.search_focus, SearchFocus::Covers));
    assert_eq!(app.library.search.text(), Ok("story"));
    let repeated = KeyPress {
      kind: KeyPressKind::Repeated,
      ..escape
    };
    assert!(matches!(
      app.key_pressed_with_modifiers(repeated, ROOM),
      Ok(Update::None)
    ));
    assert!(matches!(
      app.key_pressed_with_modifiers(escape, ROOM),
      Ok(Update::None)
    ));
    assert_eq!(app.library.search.text(), Ok("story"));
    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(home),
    )?;
    Ok(())
  }

  fn letter_on_the_page(app: &App, word: &str) -> Result<Point<i32>, Error> {
    let reader = reader(app)?;
    let Ok(lines) = reader.page_lines();
    let line = lines
      .iter()
      .find(|line| line.text.contains(word))
      .ok_or("the word is on the page")?;
    let before = line
      .text
      .split_once(word)
      .map(|(before, _)| before)
      .ok_or("the word is on the line")?;
    let Ok(across) = width_of(before, line.style, reader.appearance);
    let Ok(origin) = line_origin(line, ROOM);
    let Ok(at) = offset(
      origin,
      Point {
        x: across.within_limits_add(3),
        y: 10,
      },
    );

    Ok(at)
  }

  fn drag(app: &mut App, from: Point<i32>, to: Point<i32>) -> Result<(), Never> {
    let Ok(from_2) = from.map(f64::from);
    let Ok(to_2) = to.map(f64::from);

    for event in [
      PointerEvent::Down {
        at: (from_2.x, from_2.y),
      },
      PointerEvent::Moved {
        at: (to_2.x, to_2.y),
      },
      PointerEvent::Up,
    ] {
      let Ok(_update) = app.pointer_event(event, ROOM);
    }

    Ok(())
  }

  fn kept(app: &App) -> Result<String, Error> {
    let reader = reader(app)?;
    let at = reader.notes_at.as_ref().ok_or("the notes have a file")?;
    let text = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(at),
    )?;

    Ok(text)
  }

  #[test]
  fn a_hand_on_the_page_while_reading_marks_nothing() -> Result<(), Error> {
    let (mut app, home) = reading("books-reading-marks-nothing")?;
    let from = letter_on_the_page(&app, "years")?;
    let to = letter_on_the_page(&app, "precisely")?;
    let Ok(()) = drag(&mut app, from, to);
    let path = prepare_path(&app)?;
    let notes =
      LocalFiles::run(console_operating_system_atomic_writes::filesystem::link_metadata(path));
    assert!(
      matches!(notes, Err(fault) if fault.kind() == std::io::ErrorKind::NotFound),
      "nothing was written"
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[cfg(test)]
  fn prepare_path(app: &App) -> Result<&PathBuf, Error> {
    let reader = reader(app)?;

    assert_eq!(app.annotations.notes, Vec::new());
    assert_eq!(reader.page, 0, "a drag down the words is not a swipe");
    let path = reader.notes_at.as_ref().ok_or("the notes have a file")?;
    Ok(path)
  }

  #[test]
  fn the_marker_highlights_whole_words_into_the_file_and_a_tap_takes_it_off() -> Result<(), Error>
  {
    let (mut app, home) = reading("books-marker")?;
    let Ok(_update) = app.press(Rail::Tool(Tool::Highlight), ROOM);
    let taken_off = prepare_taken_off(&mut app)?;

    assert_eq!(
      app.annotations.notes,
      Vec::new(),
      "a tap on a highlight takes it off"
    );
    assert!(!taken_off.contains("=="), "{taken_off}");

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[cfg(test)]
  fn prepare_taken_off(app: &mut App) -> Result<String, Error> {
    let from = letter_on_the_page(app, "ars ago")?;
    let to = letter_on_the_page(app, "mind")?;
    let Ok(()) = drag(app, from, to);
    let highlighted = kept(app)?;

    assert!(
      highlighted.contains("> Some ==years ago, never mind== how long"),
      "{highlighted}"
    );
    assert!(
      highlighted.contains("## Loomings"),
      "the note says which chapter it is in"
    );

    let Ok(()) = drag(app, from, from);
    kept(app)
  }

  #[test]
  fn handwriting_is_kept_beside_its_paragraph_and_drawn_there_again() -> Result<(), Error> {
    let (mut app, home) = reading("books-pencil")?;
    let Ok(_update) = app.press(Rail::Tool(Tool::Pen), ROOM);
    let from = letter_on_the_page(&app, "money")?;
    let to = Point {
      x: from.x.within_limits_add(80),
      y: from.y.within_limits_add(4),
    };
    let Ok(()) = drag(&mut app, from, to);
    let written = kept(&app)?;

    assert!(
      written.contains(
        "> Some years ago, never mind how long precisely, having little or no money in my purse."
      ),
      "{written}"
    );
    assert!(written.contains("<svg"), "{written}");

    let Ok(read) = notes::parse(&written);
    let reader = reader(&app)?;

    assert_eq!(
      read, app.annotations.notes,
      "the file says everything the reader holds"
    );

    let look = Look {
      chrome: app.wearing,
      ground: app.wearing.ground,
      ink: app.wearing.text,
      pen: app.wearing.pink,
      highlight: app.wearing.ground,
    };
    let Ok(drawn) = stroke_shapes(reader, &app.annotations, ROOM, look);

    assert_eq!(
      drawn.first(),
      Some(&Shape::Line(
        console_panel_user_interface::ui::shapes::Line {
          from,
          to,
          width: PEN,
          color: look.pen
        }
      )),
      "the stroke is drawn where the hand was"
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  fn resize(app: &mut App, size: TextSize) -> Result<(), Never> {
    app.appearance.text_size = size;

    match &mut app.view {
      View::Reader(reader) => {
        reader.appearance.text_size = size;
        reader.layout_size = Size {
          width: 0,
          height: 0,
        };

        let Ok(()) = reader.ensure_layout(ROOM);
      }
      View::Library => {}
    }

    Ok(())
  }

  #[test]
  fn handwriting_stays_beside_its_word_when_the_text_is_resized() -> Result<(), Error> {
    let (mut app, home) = reading("books-pencil-resized")?;
    let Ok(_update) = app.press(Rail::Tool(Tool::Pen), ROOM);
    let from = letter_on_the_page(&app, "money")?;
    let Ok(()) = drag(
      &mut app,
      from,
      Point {
        x: from.x.within_limits_add(40),
        y: from.y,
      },
    );
    let before = reader(&app)?;
    let spot = app
      .annotations
      .notes
      .first()
      .map(|note| note.spot)
      .ok_or("a note was written")?;
    let Ok(was) = before.origin_on_page(spot, ROOM);
    let was_2 = was.ok_or("the word it was written beside is on the page")?;
    let Ok(()) = resize(&mut app, TextSize(33));
    check_note_position_after_resize(&app, &home, from, spot, was_2)
  }

  #[cfg(test)]
  fn check_note_position_after_resize(
    app: &App,
    home: &Path,
    from: Point<i32>,
    spot: Spot,
    was_2: Point<i32>,
  ) -> Result<(), Error> {
    let after = reader(app)?;
    let Ok(now) = after.origin_on_page(spot, ROOM);
    let now_2 = now.ok_or("the word is still on the page at the new size")?;
    let look = Look {
      chrome: app.wearing,
      ground: app.wearing.ground,
      ink: app.wearing.text,
      pen: app.wearing.pink,
      highlight: app.wearing.ground,
    };
    let Ok(drawn) = stroke_shapes(after, &app.annotations, ROOM, look);
    let Ok(offset) = notes::scaled(
      Point {
        x: from.x.within_limits_subtract(was_2.x),
        y: from.y.within_limits_subtract(was_2.y),
      },
      Scale {
        written: 22,
        now: 33,
      },
    );

    assert_ne!(was_2, now_2, "the word moved when the text grew");
    assert_eq!(
      drawn.first().map(|shape| match shape {
        Shape::Line(line) => Some(line.from),
        Shape::Panel(_)
        | Shape::Text(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Clip(_) => None,
      }),
      Some(Some(Point {
        x: now_2.x.within_limits_add(offset.x),
        y: now_2.y.within_limits_add(offset.y)
      })),
      "the stroke starts where it did beside the word, grown with the text"
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(home),
    )?;

    Ok(())
  }

  #[test]
  fn undo_and_redo_reach_only_the_page_that_is_open() -> Result<(), Error> {
    let (mut app, home) = reading("books-undo")?;
    let Ok(_update) = app.press(Rail::Tool(Tool::Highlight), ROOM);
    let at = letter_on_the_page(&app, "Ishmael")?;
    let Ok(()) = drag(&mut app, at, at);

    assert_eq!(app.annotations.notes.len(), 1);

    let Ok(_update) = app.turn_page(Turn::Forward, ROOM);
    let Ok(_update) = app.press(Rail::Undo, ROOM);

    assert_eq!(
      app.annotations.notes.len(),
      1,
      "undo on the next chapter left the note on the first alone"
    );

    let Ok(_update) = app.turn_page(Turn::Back, ROOM);
    let Ok(_update) = app.press(Rail::Undo, ROOM);

    assert_eq!(
      app.annotations.notes.len(),
      0,
      "undo on its own page took it back"
    );

    let Ok(_update) = app.turn_page(Turn::Forward, ROOM);
    let Ok(_update) = app.press(Rail::Redo, ROOM);

    assert_eq!(
      app.annotations.notes.len(),
      0,
      "redo on another page brought nothing back"
    );

    let Ok(_update) = app.turn_page(Turn::Back, ROOM);
    let Ok(_update) = app.press(Rail::Redo, ROOM);
    let restored = kept(&app)?;

    assert!(restored.contains("==Ishmael.=="), "{restored}");

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[test]
  fn a_highlight_taken_off_by_a_tap_comes_back_with_undo() -> Result<(), Error> {
    let (mut app, home) = reading("books-undo-tap")?;
    let Ok(_update) = app.press(Rail::Tool(Tool::Highlight), ROOM);
    let at = letter_on_the_page(&app, "Ishmael")?;
    let Ok(()) = drag(&mut app, at, at);
    let Ok(()) = drag(&mut app, at, at);

    assert_eq!(app.annotations.notes.len(), 0, "the second tap took it off");

    let Ok(_update) = app.press(Rail::Undo, ROOM);
    let restored = kept(&app)?;

    assert!(
      restored.contains("==Ishmael.=="),
      "undo put back what the tap took off: {restored}"
    );

    let Ok(_update) = app.press(Rail::Redo, ROOM);
    assert_eq!(app.annotations.notes.len(), 0, "redo took it off again");

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[test]
  fn the_eraser_takes_off_the_stroke_and_the_highlight_under_it() -> Result<(), Error> {
    let (mut app, home) = reading("books-eraser")?;
    let Ok(_update) = app.press(Rail::Tool(Tool::Pen), ROOM);
    let from = letter_on_the_page(&app, "money")?;
    let to = Point {
      x: from.x.within_limits_add(80),
      y: from.y,
    };
    let Ok(()) = drag(&mut app, from, to);
    let Ok(_update) = app.press(Rail::Tool(Tool::Highlight), ROOM);
    let word = letter_on_the_page(&app, "Ishmael")?;
    let Ok(()) = drag(&mut app, word, word);

    assert_eq!(app.annotations.notes.len(), 2);

    let Ok(_update) = app.press(Rail::Tool(Tool::Eraser), ROOM);
    let away = Point {
      x: from.x.within_limits_add(200),
      y: from.y.within_limits_subtract(60),
    };
    let Ok(()) = drag(&mut app, away, away);

    assert_eq!(
      app.annotations.notes.len(),
      2,
      "rubbing where nothing is written takes nothing"
    );

    let Ok(()) = drag(
      &mut app,
      Point {
        x: from.x.within_limits_add(40),
        y: from.y.within_limits_add(3),
      },
      word,
    );
    let rubbed = kept(&app)?;
    assert_eq!(app.annotations.notes, Vec::new(), "{rubbed}");

    let Ok(_update) = app.press(Rail::Undo, ROOM);
    assert_eq!(
      app.annotations.notes.len(),
      1,
      "undo put back the last thing rubbed out"
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[test]
  fn y_on_the_controller_walks_the_tools_the_way_tab_does() -> Result<(), Error> {
    let (mut app, home) = reading("books-y")?;
    let mut walked = Vec::new();

    for _ in 0..5 {
      let Ok(_update) = app.key_pressed(Keysym::F18, ROOM);

      walked.push(app.annotations.tool);
    }

    assert_eq!(
      walked,
      vec![
        Tool::Highlight,
        Tool::Text,
        Tool::Pen,
        Tool::Eraser,
        Tool::Read
      ]
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[test]
  fn without_a_hand_a_paragraph_is_picked_and_highlighted_whole() -> Result<(), Error> {
    let (mut app, home) = reading("books-keys")?;

    for key in [Keysym::Tab, Keysym::Down, Keysym::Down, Keysym::Return] {
      let Ok(_update) = app.key_pressed(key, ROOM);
    }

    let highlighted = kept(&app)?;

    assert!(
      highlighted.contains("> ==Call me Ishmael.=="),
      "{highlighted}"
    );
    let after = reader(&app)?;

    assert_eq!(
      after.page, 0,
      "down picked a paragraph rather than turning the page"
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  fn note_frames_now(app: &App) -> Result<Vec<NoteFrame>, Error> {
    let reader = reader(app)?;
    let Ok(frames) = note_frames(reader, &app.annotations, ROOM);

    Ok(frames)
  }

  fn middle(panel: Panel) -> Result<Point<i32>, Never> {
    offset(
      panel.at,
      Point {
        x: panel.size.width.within_limits_divide(2),
        y: panel.size.height.within_limits_divide(2),
      },
    )
  }

  #[test]
  fn an_interrupted_annotation_preserves_an_external_revision() -> Result<(), Error> {
    let (mut app, home) = reading("books-draft")?;
    let result = recover_annotation(&mut app, &home);
    drop(app);
    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(home),
    )?;
    result
  }

  fn checkpoint_annotation(app: &mut App) -> Result<PathBuf, Error> {
    let Ok(_) = app.press(Rail::Tool(Tool::Text), ROOM);
    let annotation = check_letter_on_the_page(app)?;
    let path = annotation.ok_or("missing annotation file")?;
    let Ok(_) = app.key_pressed(Keysym::a, ROOM);
    let Ok(projection) = app.snapshot();
    assert!(projection.is_some());
    app.drafts.update(projection)?;
    app.drafts.flush()?;
    Ok(path)
  }

  fn recover_annotation(app: &mut App, home: &Path) -> Result<(), Error> {
    let path = checkpoint_annotation(app)?;
    let expected = app.annotations.notes.clone();
    let Ok(fresh) = window::Recovery::under(home);
    app.drafts = fresh;
    restore_external(app, home, path, expected)?;
    let Ok(saved) = app.snapshot();
    app.drafts.update(saved)?;
    assert_eq!(app.drafts.id(), Ok(None));
    Ok(())
  }

  fn restore_external(
    app: &mut App,
    home: &Path,
    path: PathBuf,
    expected: Vec<Note>,
  ) -> Result<(), Error> {
    LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
      &path,
      b"# External\n",
    ))
    .map_err(std::io::Error::other)?;

    let reader = match &mut app.view {
      View::Reader(open) => open,
      View::Library => return Err(Error::from("reader closed")),
    };

    reader.notes_at = Some(path.clone());
    let Ok(_) = reader.read_notes();
    let offered = recovery::offer(&mut app.drafts, home, reader, |_| Ok(window::Review::Open))?;
    let restored = offered.ok_or("draft missing")?;
    assert_eq!(restored, expected);
    assert_eq!(reader.edits, Edits::Unsaved);
    assert_ne!(reader.notes_at.as_ref(), Some(&path));
    let Ok(()) = reader.save_notes(&restored);
    assert_eq!(reader.edits, Edits::Saved);
    check_external(&path)
  }

  fn check_external(path: &Path) -> Result<(), Error> {
    let external = LocalFiles::run(console_operating_system_atomic_writes::read_text(path))?;
    assert_eq!(external, "# External\n");
    Ok(())
  }

  #[test]
  fn annotation_save_failures_need_confirmation_until_saved() -> Result<(), Error> {
    let (mut app, home) = reading("books-unsaved")?;
    let Ok(_update) = app.press(Rail::Tool(Tool::Text), ROOM);
    let path = check_letter_on_the_page(&mut app)?;
    let Ok(_) = app.key_pressed(Keysym::a, ROOM);
    assert_eq!(app.edits(), Ok(Edits::Unsaved));

    match &mut app.view {
      View::Reader(open) => open.notes_at = path,
      View::Library => return Err(Error::NotFound("the book closed")),
    }

    let Ok(_) = app.key_pressed(Keysym::b, ROOM);
    assert_eq!(app.edits(), Ok(Edits::Saved));
    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(home),
    )?;
    Ok(())
  }

  #[cfg(test)]
  fn check_letter_on_the_page(app: &mut App) -> Result<Option<PathBuf>, Error> {
    let at = letter_on_the_page(app, "Ishmael")?;
    let Ok(()) = drag(app, at, at);
    Ok(match &mut app.view {
      View::Reader(open) => open.notes_at.take(),
      View::Library => return Err(Error::NotFound("the book closed")),
    })
  }

  #[test]
  fn a_typed_note_is_written_under_its_words_and_closed_to_its_icon() -> Result<(), Error> {
    let (mut app, home) = reading("books-typed")?;
    let Ok(_update) = app.press(Rail::Tool(Tool::Text), ROOM);
    let at = letter_on_the_page(&app, "Ishmael")?;
    let Ok(()) = drag(&mut app, at, at);

    let cross = prepare_cross(&mut app, at)?;
    let Ok(()) = drag(&mut app, cross, cross);
    let opened_frames = prepare_opened_frames(&mut app)?;

    assert!(
      matches!(
        opened_frames.as_slice(),
        [NoteFrame {
          shown: Shown::Card { .. },
          ..
        }]
      ),
      "a tap on the icon opens it, whatever is in the hand"
    );

    let Ok(_update) = app.key_pressed(Keysym::Escape, ROOM);
    check_note_frames_now(&mut app, &home)
  }

  #[cfg(test)]
  fn prepare_cross(app: &mut App, at: Point<i32>) -> Result<Point<i32>, Error> {
    for key in [
      Keysym::W,
      Keysym::h,
      Keysym::o,
      Keysym::x,
      Keysym::BackSpace,
      Keysym::question,
      Keysym::Escape,
    ] {
      let Ok(_update) = app.key_pressed(key, ROOM);
    }

    let written = kept(app)?;

    assert!(
      written.contains("> Call me ==Ishmael.==\n\nWho?\n"),
      "{written}"
    );
    assert!(written.contains("<!-- books text open "), "{written}");

    let frames = note_frames_now(app)?;
    let (card, close) = match frames.as_slice() {
      [
        NoteFrame {
          shown: Shown::Card { card, close, lines },
          ..
        },
      ] => {
        assert_eq!(
          lines,
          &vec!["Who?".to_string()],
          "the card shows what was typed, and backspace typed rather than closing the book"
        );

        (*card, *close)
      }
      _ => return Err(Error::NotFound("one card is up")),
    };

    assert!(card.at.y > at.y, "the card is under the words it is about");

    let Ok(cross) = middle(close);
    Ok(cross)
  }

  #[cfg(test)]
  fn prepare_opened_frames(app: &mut App) -> Result<Vec<NoteFrame>, Error> {
    let closed = kept(app)?;

    assert!(closed.contains("<!-- books text closed "), "{closed}");

    let closed_frames = note_frames_now(app)?;
    let icon = match closed_frames.as_slice() {
      [
        NoteFrame {
          shown: Shown::Icon(icon),
          ..
        },
      ] => *icon,
      _ => return Err(Error::NotFound("the note closed to its icon")),
    };
    let Ok(_update) = app.press(Rail::Tool(Tool::Read), ROOM);
    let Ok(tapped) = middle(icon);
    let Ok(()) = drag(app, tapped, tapped);
    note_frames_now(app)
  }

  #[cfg(test)]
  fn check_note_frames_now(app: &mut App, home: &PathBuf) -> Result<(), Error> {
    let escaped_frames = note_frames_now(app)?;

    assert!(
      matches!(
        escaped_frames.as_slice(),
        [NoteFrame {
          shown: Shown::Icon(_),
          ..
        }]
      ),
      "B put the open note away before the book"
    );

    let Ok(_update) = app.key_pressed(Keysym::Escape, ROOM);

    assert!(matches!(app.view, View::Library), "and then the book");

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(home),
    )?;

    Ok(())
  }

  fn opening(named: &str, book: FileName<'_>) -> Result<(App, PathBuf), Error> {
    let (mut app, home) = reading(named)?;
    let at = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests")
      .join(book);
    let Ok(()) = app.open_path(&at);
    let Ok(_update) = app.press(Rail::Tool(Tool::Highlight), ROOM);
    let Ok(()) = shown(&mut app);

    Ok((app, home))
  }

  fn shown(app: &mut App) -> Result<(), Never> {
    let Ok(look) = look(&app.wearing, app.appearance);

    match &mut app.view {
      View::Reader(reader) => {
        let Ok(_shapes) = reader_shapes(reader, &app.annotations, look, ROOM, ROOM);
      }
      View::Library => {}
    }

    Ok(())
  }

  fn word_on_the_picture(app: &App, word: &str) -> Result<Point<i32>, Error> {
    let reader = reader(app)?;
    let Ok(paragraphs) = reader.paragraphs();
    let Ok(frame) = reader.picture_frame(ROOM);
    let frame_2 = frame.ok_or("the page is drawn")?;
    let paragraphs_2 = paragraphs.ok_or("the page's words are read")?;
    let area = paragraphs_2
      .iter()
      .flat_map(|paragraph| paragraph.words.iter().map(move |each| (paragraph, each)))
      .find(|(paragraph, each)| {
        let Ok(start) = console_core_number_conversion::index(each.run.start);
        let Ok(end) = console_core_number_conversion::index(each.run.end);

        paragraph.text.get(start..end) == Some(word)
      })
      .map(|(_, each)| each.area)
      .ok_or("the word is on the page")?;
    let Ok((left, _)) = on_the_frame(area, frame_2);
    let Ok(tall) = fitted::<u32, i32>(frame_2.size.height);
    let Ok(top) = console_core_number_conversion::whole_i32(area.top.0 * f64::from(tall));

    Ok(Point {
      x: left.x.within_limits_add(4),
      y: frame_2.at.y.within_limits_add(top).within_limits_add(6),
    })
  }

  #[test]
  fn a_pdf_is_highlighted_by_the_words_it_carries() -> Result<(), Error> {
    let fixture =
      FileName::new("a-page.pdf").map_err(|_invalid| Error::NotFound("book fixture name"))?;
    let (mut app, home) = opening("books-pdf", fixture)?;
    let highlighted = check_word_on_the_picture(&mut app)?;

    assert!(highlighted.contains("## Page 1"), "{highlighted}");
    assert!(
      highlighted.contains("> Some ==years ago, never mind== how long precisely, having little."),
      "{highlighted}"
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    Ok(())
  }

  #[cfg(test)]
  fn check_word_on_the_picture(app: &mut App) -> Result<String, Error> {
    let from = word_on_the_picture(app, "years")?;
    let to = word_on_the_picture(app, "mind")?;
    let Ok(()) = drag(app, from, to);
    kept(app)
  }

  #[test]
  fn a_comic_is_read_off_the_picture_and_highlighted_the_same_way() -> Result<(), Error> {
    let fixture =
      FileName::new("a-comic.cbz").map_err(|_invalid| Error::NotFound("book fixture name"))?;
    let (mut app, home) = opening("books-comic", fixture)?;
    let Ok(patience) = console_operating_system_waiting::Schedule::asking_every(
      Duration::from_secs(30),
      Duration::from_millis(100),
    );
    let Ok(recognized) = console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until_handed(
      patience,
      &mut app,
      |app_2| {
        let Ok(update) = app_2.poll_live_text();

        Ok(match update {
          Update::Redraw => console_operating_system_waiting::Ready::Yes,
          Update::None | Update::Exit => console_operating_system_waiting::Ready::NotYet,
        })
      },
    ));

    assert_eq!(
      recognized,
      console_operating_system_waiting::Outcome::Happened,
      "tesseract read the page"
    );

    let at = word_on_the_picture(&app, "Ishmael.")?;
    let Ok(()) = drag(&mut app, at, at);
    check_home(&app, &home)
  }

  #[cfg(test)]
  fn check_home(app: &App, home: &Path) -> Result<(), Error> {
    let highlighted = kept(app)?;

    assert!(
      highlighted.contains("> Call me ==Ishmael.=="),
      "{highlighted}"
    );

    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(home),
    )?;

    Ok(())
  }

  #[test]
  fn the_library_search_uses_the_standard_field_height() {
    let Ok(search) = search_field(Size {
      width: 1024,
      height: 640,
    });
    assert_eq!(search.size.height, field::HEIGHT);
  }
}
