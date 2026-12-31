//! The panel drawn on a surface of our own, without GTK.
//!
//! Every surface over the desktop is GTK's today, and GTK is the last thing on
//! this device deciding something this tree has already decided better. What a
//! toolkit decides is what fits, what order a press moves in, what a press
//! means and what colour a thing is, and all four are answered here already, in
//! places a screen cannot reach. What is left underneath is a rectangle the
//! compositor is reading and the protocol to keep it there, which is this.
//!
//! The notification daemon already draws on `console-draw-surface`. The keyboard
//! does too. This module brings the panels onto the same surface, following the
//! same pattern: measure text, build shapes, draw, commit, handle input.
//!
//! **Measuring is separate from drawing and comes first.** How tall a wrapped
//! line is, is the one thing placement cannot work out for itself. A `Run` is
//! measured with no surface in the room, and the height is placed with
//! arithmetic afterwards.
//!
//! **The surface is stood up before the loop and not inside it.** A layer
//! surface has no size until the compositor has configured one, and it is
//! configured only once it exists, so a loop that waits for a size before
//! asking for a surface waits for ever: every panel the host drew was a panel
//! nobody could see. The size asked for is nothing at all, which on a surface
//! anchored to all four edges is how the protocol spells the whole screen.
//!
//! **A panel that put itself away says so by going quiet.** Every other way a
//! panel ends is something the host asked for and already knows about; B on the
//! pad is not, and the host is asleep in a poll. So the far end of a pipe is
//! held for as long as this draws and dropped when it stops, which is a hangup
//! on a descriptor the host is already watching one of.
//!
//! **The loop sleeps until something says so, and has no clock.** It used to
//! wake a tenth of a second at a time, and a sixtieth while a tab was being
//! read, because three things it answers to were things it had to go and look
//! at: the flag that shuts it, the pool's words about the tab in front, and the
//! rows a reading thread hands back. Each of those says so now on the socket in
//! `frames` that the wait already watches -- shutting tells it, a thread holds
//! the subscription's receiver and tells it when a word is worth reading the
//! tab again for, and a reading tells it when it lands -- so an open panel
//! nobody touches is a process asleep in `poll`. Which event group is wanted
//! and which words are worth a reading stay with the loop, because they are the
//! tab in front's and the loop is what knows which tab that is. While rows
//! are loading, the selected tab draws a cached preview or a loading message.
//!
//! **The shape list is closed.** `Panel`, `Text`, and `Picture` from
//! `console-core-shapes`. Drawing is a match, and 016 makes a shape added later
//! announce itself everywhere it matters.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_iteration::reject::*;
use console_core_time::Duration;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;
use std::sync::mpsc;

use console_actor::Actor;
use console_concurrency::{Worker, Workers};
use console_core_atomic_writes::LocalFiles;
use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_controls::{
  Adjustment, Asked, Choice, Lettering, Picker, Press, Range, Slider, Switch, Way,
};
use console_core_fonts::{EM, TextStyle};
use console_core_geometry::{Bounds, Containment, Point, Rectangle, Size};
use console_core_highlight::Activation;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_core_places::LocalPlaces;
use console_core_shapes::{
  Clip, Covers, Edge, Font, Pixels, Round, Shape, Text, Weight, hover_indicator,
};
use console_core_state_machine::SingleEffectMachine;
pub use console_draw_painting::text::LocalFontEnvironment;
use console_draw_painting::{Frame, Run};
pub use console_draw_surface::Drawing;
use console_draw_surface::standing::{AnimationFrame, DmaBufSupport, DrawingStatus};
pub use console_draw_surface::standing::{DrawingSender, drawing_notifications};
use console_events_client::again::Worth;
use console_events_client::subscription::{self, Delivery, Endpoint, Received, Subscriptions};
use console_input_text::{InputDeletion, TextField, Typed};
use console_panel_user_interface_theme::theme::{self, LocalPalette};
use console_program_contract::EventGroup;

#[cfg(test)]
use console_draw_surface::Keysym;
use console_draw_surface::{
  Anchor, Composition, Hover, InputContent, KeyPress, KeyPressKind, Keyboard, KeyboardFocus,
  Margin, Part, PointerCursor, RepaintHover, Room, Surface, TextInputState, Under, Visible,
  Wanted, Window,
};

use crate::description;
use crate::field::{Editor, clipboard, gesture, menu};
use crate::fitting;
use crate::frame_target;
use crate::keys::{Driving, Meaning, Navigation, NavigationInput, NavigationKeys};
use crate::marks;
use crate::page::{
  Action, ActionOutcome, Answer, AnswerError, Bare, Beside, Choices, Confirmation, Control,
  Handler, Heading, Holds, Nudged, Page, Picture, Progress, Row, Step, ValidatedAnswer,
  WakeOutcome, Wears, walked,
};
use crate::scrolling;
use crate::shape;
use crate::strip;
use crate::tasks::{self, Tasks};

mod accessibility;
mod effects;
mod feedback;
mod input;
mod media;
mod prepared;
mod presentation;
mod redraw;
mod refresh;
mod rows;

pub use prepared::{PreparedCard, Preparing};

use input::{handle_input, pointer_position};
use redraw::Redraw;
use refresh::RowRefresh;
use rows::{LayoutCache, RowLayout, StackedText};

const TAB_LEAST: i32 = EM * 40 / 9;
const OVER_ROWS: i32 = EM * 5 / 9;
const BEFORE_THE_FIRST_ROW: i32 = -1;
const COMMAND_MODIFIERS: u32 = KeyPress::CONTROL | (1 << 3) | (1 << 6);
const WHATEVER_THE_SCREEN_IS: Size<u32> = Size {
  width: 0,
  height: 0,
};
const FINGER: i32 = strip::HEIGHT;
const GLYPH: i32 = EM * 4 / 3;
const PRESS_WIDE: i32 = FINGER * 3 / 2;
const CONTROL_TALL: i32 = EM * 14 / 9;
const SLIDER_MOST: i32 = EM * 14;
const PICKER_MOST: i32 = EM * 22;
const CARD_ROUND: u32 = (EM * 8 / 9).unsigned_abs();
const CARD_EDGE: u32 = (EM / 9).unsigned_abs();
const TAB_ROUND: u32 = strip::ROUND;
const ROW_ROUND: u32 = crate::canvas::ROW_RADIUS;
const BETWEEN_ROWS: i32 = fitting::ROW - FINGER;
const INSIDE_A_ROW: i32 = EM * 8 / 9;
const COMPACT_WIDE: i32 = 640;
const COMPACT_ROWS: i32 = 3;
const COMPACT_HEIGHT: i32 =
  fitting::STRIP + OVER_ROWS + fitting::ROW * COMPACT_ROWS + fitting::BREATH;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
  Expanded,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
  Card,
  Compact,
  Window,
}

pub struct Close(mpsc::SyncSender<()>);

impl Close {
  pub fn shut(&self) -> Result<(), Never> {
    match self.0.try_send(()) {
      Ok(()) | Err(mpsc::TrySendError::Full(())) => {
        crate::frames::tell(crate::frames::Notice::Closed)
      }
      Err(mpsc::TrySendError::Disconnected(())) => Ok(()),
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopRequest {
  Open,
  Requested,
}

enum CloseWatch {
  Local,
  Listening {
    inbox: mpsc::Receiver<()>,
    state: std::cell::Cell<StopRequest>,
  },
}

impl CloseWatch {
  fn pair() -> Result<(Close, Self), Never> {
    let (close, inbox) = mpsc::sync_channel(1);

    Ok((
      Close(close),
      Self::Listening {
        inbox,
        state: std::cell::Cell::new(StopRequest::Open),
      },
    ))
  }

  fn local() -> Result<Self, Never> {
    Ok(Self::Local)
  }

  fn stop(&self) -> Result<StopRequest, Never> {
    let (inbox, state) = match self {
      Self::Local => return Ok(StopRequest::Open),
      Self::Listening { inbox, state } => (inbox, state),
    };

    match state.get() {
      StopRequest::Requested => Ok(StopRequest::Requested),
      StopRequest::Open => {
        let Ok(next) = Self::receive(inbox);
        state.set(next);
        Ok(next)
      }
    }
  }

  fn receive(inbox: &mpsc::Receiver<()>) -> Result<StopRequest, Never> {
    Ok(match inbox.try_recv() {
      Ok(()) => StopRequest::Requested,
      Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => StopRequest::Open,
    })
  }
}

const NO_ROOM: Size<u32> = Size {
  width: 0,
  height: 0,
};

const SWATCH_EDGE: u32 = 2;

const SELECTED_MARK: i32 = EM * 5 / 6;

const SELECT_ALL: &str = "Select All";

const DESELECT_ALL: &str = "Deselect All";
const ANYTHING_WIDE: u32 = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
struct MeasuredTab {
  title: Size<u32>,
  chosen: Size<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MeasuredRow {
  says: Size<u32>,
  aside: Size<u32>,
  less: Size<u32>,
  more: Size<u32>,
  cells: Vec<Size<u32>>,
  presses: Vec<Size<u32>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum RowIdentity {
  Key(String),
  Position(u64),
}

impl RowIdentity {
  #[must_use]
  fn of(row: &Row, at: u64) -> Result<Self, Never> {
    Ok(
      row
        .key
        .as_ref()
        .map_or(Self::Position(at), |key| Self::Key(key.clone())),
    )
  }
}

#[doc = "Measure labels without keeping a handler, actor or picture alive."]
struct RowLabels {
  wide: u32,
  says: String,
  aside: String,
  weight: Weight,
  ends: Option<(String, String)>,
  cells: Vec<String>,
  presses: Vec<crate::page::Face>,
}

impl RowLabels {
  fn capture(row: &Row, wide: u32) -> Result<Self, Never> {
    let Ok(weight) = weight_of(row);
    Ok(Self {
      wide,
      says: row.says.clone(),
      aside: row.aside.clone(),
      weight,
      ends: row.ends.clone(),
      cells: row.cells.iter().map(|cell| cell.says.clone()).collect(),
      presses: row
        .buttons
        .iter()
        .flat_map(|buttons| &buttons.presses)
        .map(|press| press.face)
        .collect(),
    })
  }

  fn matches(&self, row: &Row, wide: u32) -> Result<crate::page::Same, Never> {
    let Ok(weight) = weight_of(row);
    let labels = (self.wide, self.weight, &self.says, &self.aside, &self.ends);
    let current = (wide, weight, &row.says, &row.aside, &row.ends);

    match crate::page::Same::from(labels == current) {
      crate::page::Same::No => return Ok(crate::page::Same::No),
      crate::page::Same::Yes => {}
    }

    let cells = self
      .cells
      .iter()
      .eq(row.cells.iter().map(|cell| &cell.says));

    match crate::page::Same::from(cells) {
      crate::page::Same::No => return Ok(crate::page::Same::No),
      crate::page::Same::Yes => {}
    }

    let same = self.presses.iter().copied().eq(
      row
        .buttons
        .iter()
        .flat_map(|buttons| &buttons.presses)
        .map(|press| press.face),
    );
    Ok(crate::page::Same::from(same))
  }
}

struct CachedRow {
  labels: RowLabels,
  measured: MeasuredRow,
  used: bool,
}

impl CachedRow {
  fn new(row: &Row, wide: u32) -> Result<Self, Never> {
    let Ok(labels) = RowLabels::capture(row, wide);
    let Ok(measured) = measure_row(&labels);
    Ok(Self {
      labels,
      measured,
      used: true,
    })
  }
}

type RowMeasurements = RefCell<BTreeMap<RowIdentity, CachedRow>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MeasuredMarks {
  shut: Size<u32>,
  before: Size<u32>,
  after: Size<u32>,
  into: Size<u32>,
  offers: Size<u32>,
}

pub(crate) struct Measured<'a> {
  tabs: &'a [MeasuredTab],
  rows: &'a RowMeasurements,
  marks: MeasuredMarks,
  typed: crate::field::Editing,
  answers: Vec<Size<u32>>,
  reveal: Size<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TabWindow {
  from: u32,
  fits: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filled {
  Typed,
  Empty,
}

fn sized_as(said: &str, weight: Weight, style: TextStyle) -> Result<Size<u32>, Never> {
  let Ok(font) = font(style);

  console_draw_painting::measure_text(
    Run {
      said,
      weight,
      width: ANYTHING_WIDE,
    },
    &font,
  )
}

fn weight_of(row: &Row) -> Result<Weight, Never> {
  Ok(match row.naming.then_some(Weight::Bold) {
    Some(heading) => heading,
    None => Weight::Plain,
  })
}

fn measure_tabs(pages: &[Page], wide: u32) -> Result<Vec<MeasuredTab>, Never> {
  let mut measured = Vec::new();
  let font = font(TextStyle::Headline)?;

  for page in pages {
    let run = Run {
      said: &page.title,
      weight: Weight::Plain,
      width: wide,
    };
    let title = console_draw_painting::measure_text(run, &font)?;

    let run_2 = Run {
      said: &page.title,
      weight: Weight::Bold,
      width: wide,
    };
    let chosen = console_draw_painting::measure_text(run_2, &font)?;

    measured.push(MeasuredTab { title, chosen });
  }

  Ok(measured)
}

#[doc = "Measure natural widths before wrapping, since the controls determine the available space."]
fn measure_row(row: &RowLabels) -> Result<MeasuredRow, Never> {
  let Ok(row_font) = font(TextStyle::Body);
  let Ok(aside_font) = font(TextStyle::Callout);

  let weight = row.weight;

  let Ok(says) = label_size(&row.says, weight, &row_font);
  let Ok(aside) = label_size(&row.aside, Weight::Plain, &aside_font);

  let Ok((less, more)) = crate::page::ends_text(row.ends.as_ref());
  let Ok(less_2) = sized_as(less, Weight::Bold, TextStyle::Body);
  let Ok(more_2) = sized_as(more, Weight::Bold, TextStyle::Body);

  let mut cells = Vec::new();

  for cell in &row.cells {
    let Ok(said) = sized_as(cell, weight, TextStyle::Body);

    cells.push(said);
  }

  let mut presses = Vec::new();
  let Ok(glyph_font) = glyphs();

  for face in &row.presses {
    let Ok(said) = match *face {
      crate::page::Face::Glyph(icon) => {
        let Ok(glyph) = icon.glyph();
        let run = Run {
          said: glyph,
          weight: Weight::Plain,
          width: row.wide,
        };

        console_draw_painting::measure_text(run, &glyph_font)
      }
      crate::page::Face::Swatch(_) => Ok(NO_ROOM),
      crate::page::Face::Written(says_2) => sized_as(says_2, Weight::Plain, TextStyle::Title),
    };

    presses.push(said);
  }

  Ok(MeasuredRow {
    says,
    aside,
    less: less_2,
    more: more_2,
    cells,
    presses,
  })
}

fn measure_marks() -> Result<MeasuredMarks, Never> {
  let Ok(shut) = sized_as(marks::SHUT, Weight::Bold, TextStyle::Body);
  let Ok(before) = sized_as(marks::BEFORE, Weight::Bold, TextStyle::Body);
  let Ok(after) = sized_as(marks::AFTER, Weight::Bold, TextStyle::Body);
  let Ok(into) = sized_as(marks::INTO, Weight::Plain, TextStyle::Body);
  let Ok(offers) = sized_as(marks::ELSE, Weight::Bold, TextStyle::Body);

  Ok(MeasuredMarks {
    shut,
    before,
    after,
    into,
    offers,
  })
}

fn in_the_line(state: &State) -> Result<(String, String, Filled), Never> {
  match &state.asking {
    Some(asking) => {
      let Ok((typed, before)) = editing_line(&asking.typed, state.preedit.as_ref());
      let (said, before_2) = match asking.secret {
        Secret::Hidden => {
          let Ok(letters) = console_input_text::grapheme_count(&typed);
          let Ok(caret) = console_input_text::grapheme_count(&before);
          let Ok(letters_2) = index(letters);
          let Ok(caret_2) = index(caret);

          (
            marks::HIDDEN.repeat(letters_2),
            marks::HIDDEN.repeat(caret_2),
          )
        }
        Secret::Shown | Secret::No => (typed, before),
      };
      let Ok(filled) = in_the_line_for_asking(&said);

      return Ok((said, before_2, filled));
    }
    None => {}
  }

  in_the_line_editing_line(state)
}

fn in_the_line_for_asking(said: &str) -> Result<Filled, Never> {
  Ok(match said.len() {
    0 => Filled::Empty,
    1.. => Filled::Typed,
  })
}

fn in_the_line_editing_line(state: &State) -> Result<(String, String, Filled), Never> {
  let Ok(search) = state.search();
  let about = search.map(|sought| sought.about.clone());
  let Ok((typed, before)) = editing_line(&state.typed, state.preedit.as_ref());

  Ok(match (typed.is_empty(), about) {
    (false, _) => (typed, before, Filled::Typed),
    (true, Some(about_2)) => (about_2, String::new(), Filled::Empty),
    (true, None) => (String::new(), String::new(), Filled::Empty),
  })
}

fn editing_line(
  field: &TextField,
  preedit: Option<&Composition>,
) -> Result<(String, String), Never> {
  let Ok(text) = field.text();
  let Ok(prefix) = field.before_caret();

  let preedit_2 = match preedit {
    Some(matched_preedit) => matched_preedit,
    ::core::option::Option::None => return Ok((text.to_owned(), prefix.to_owned())),
  };

  let mut text_2 = text.to_owned();
  text_2.insert_str(prefix.len(), &preedit_2.text);
  let Ok(relative) = index(preedit_2.cursor_end.max(0));
  let before = match ::core::cmp::Ord::cmp(
    &::core::convert::identity(preedit_2.cursor_end),
    &::core::convert::identity(0),
  ) {
    ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => preedit_2
      .text
      .get(..relative)
      .map_or(preedit_2.text.as_str(), |composed| composed),
    ::core::cmp::Ordering::Less => preedit_2.text.as_str(),
  };
  Ok((text_2, format!("{prefix}{before}")))
}

fn input_content(field: &TextField, secret: Secret) -> Result<InputContent, Never> {
  match secret {
    Secret::Hidden | Secret::Shown => Ok(InputContent::Password),
    Secret::No => {
      let Ok(parts) = crate::field::TextParts::from_field(field);
      parts.plain_content()
    }
  }
}

#[must_use]
fn text_input_state(state: &State, card: &Card) -> Result<Option<TextInputState>, Never> {
  let (field, at, wide, secret, identity) = match (&state.sure, state.asking.as_ref()) {
    (Some(_), _) => return Ok(None),
    (None, Some(prompt)) => {
      let Ok(at) = asked_at(card);
      let Ok(wide) = asked_wide(card);
      let at_2 = Point {
        x: at.x,
        y: at.y.within_limits_add(fitting::ROW),
      };
      (
        &prompt.typed,
        at_2,
        wide,
        prompt.secret,
        ::core::primitive::u64::wrapping_shl(1_u64, 32_u32) | u64::from(prompt.identity),
      )
    }
    (None, None) => {
      let Ok(mode) = driving(state);

      match mode {
        Driving::Search => {}
        Driving::Panel | Driving::Question | Driving::Sure => return Ok(None),
      }

      let Ok((at, wide)) = search_line(card, state.opened);
      (&state.typed, at, wide, Secret::No, u64::from(state.here))
    }
  };
  let Ok(content) = input_content(field, secret);
  let Ok(typed) = measured_line(state);
  let Ok(area) = line_area(at, wide);
  let Ok(cursor) = crate::field::Field {
    area,
    trailing: 0,
    shortcut: crate::field::FocusShortcut::Slash,
    content: crate::field::Content::Value(""),
    editing: typed,
  }
  .caret();
  Ok(Some(TextInputState {
    content,
    cursor,
    identity,
  }))
}

fn apply_text_input(
  state: &mut State,
  change: console_draw_surface::TextInputChange,
) -> Result<Dirty, Never> {
  let Ok(driving) = driving(state);
  let changed = state.preedit != change.preedit;
  state.preedit = change.preedit;
  let composed = match change.commit.as_deref() {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => "",
  };
  let deletion = InputDeletion {
    before: change.delete_before,
    after: change.delete_after,
  };
  let Ok(edited) = apply_edited(state, driving, composed, deletion);
  Ok(match edited {
    Typed::Edited => Dirty::Yes,
    Typed::Moved | Typed::None => Dirty::from(changed),
  })
}

fn apply_edited(
  state: &mut State,
  driving: Driving,
  composed: &str,
  deletion: InputDeletion,
) -> Result<Typed, Never> {
  Ok(match (driving, state.asking.as_mut()) {
    (Driving::Question, Some(prompt)) => {
      let Ok(typed) = prompt.typed.apply_input(deletion, composed);

      typed
    }
    (Driving::Search, _) => {
      let Ok(typed) = state.typed.apply_input(deletion, composed);

      match typed {
        Typed::Edited => {
          let Ok(()) = narrowed(&mut state.model, &state.rows);
        }
        Typed::Moved | Typed::None => {}
      }

      typed
    }
    _ => {
      state.preedit = None;
      Typed::None
    }
  })
}

fn measured_now<'a>(
  state: &State,
  tabs: &'a [MeasuredTab],
  rows: &'a RowMeasurements,
  marks: MeasuredMarks,
) -> Result<Measured<'a>, Never> {
  let Ok(typed) = measured_line(state);
  let Ok(answers) = measured_now_answers(state);

  let offered = measured_now_offered(state)?;

  let reveal = match offered {
    Some(says) => sized_as(says, Weight::Bold, TextStyle::Body)?,
    None => NO_ROOM,
  };

  Ok(Measured {
    tabs,
    rows,
    marks,
    typed,
    answers,
    reveal,
  })
}

fn measured_now_answers(state: &State) -> Result<Vec<Size<u32>>, Never> {
  let mut answers = Vec::new();

  match &state.sure {
    Some(sure) => {
      for says in &sure.answers {
        let Ok(said_2) = sized_as(says, Weight::Bold, TextStyle::Body);

        answers.push(said_2);
      }
    }
    None => {}
  }

  Ok(answers)
}

fn measured_now_offered(state: &State) -> Result<Option<&str>, Never> {
  Ok(match &state.asking {
    Some(asking) => asking.secret.offered()?,
    None => None,
  })
}

fn preedit_underline(state: &State, preedit: &Composition) -> Result<(u32, u32), Never> {
  let (field, masked) = state
    .asking
    .as_ref()
    .map_or((&state.typed, false), |prompt| {
      (&prompt.typed, prompt.secret == Secret::Hidden)
    });
  let Ok(before) = field.before_caret();
  let through = format!("{before}{}", preedit.text);
  let width = |text: &str| -> Result<u32, Never> {
    let display = match masked.then_some(marks::HIDDEN) {
      Some(mark) => {
        let Ok(many) = console_input_text::grapheme_count(text);
        let Ok(many_2) = index(many);
        mark.repeat(many_2)
      }
      None => text.to_owned(),
    };
    let Ok(measured) = sized_as(&display, Weight::Plain, TextStyle::Body);
    Ok(measured.width)
  };
  let Ok(start) = width(before);
  let Ok(end) = width(&through);

  Ok((start, end))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Panelled {
  shapes: Vec<Shape>,
  touching: Vec<HitRegion>,
  moving: Option<Moving>,
  scrollbar: Option<crate::ui::list::scrollbar::Scrollbar>,
}

impl Panelled {
  fn row(
    shapes: Vec<Shape>,
    touching: Vec<HitRegion>,
    moving: Option<Moving>,
  ) -> Result<Self, Never> {
    Ok(Self {
      shapes,
      touching,
      moving,
      scrollbar: None,
    })
  }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Moving {
  of: std::path::PathBuf,
  at: Point<i32>,
  room: Size<u32>,
  inks: Inks,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Inks {
  ground: Oklch,
  words: Oklch,
}

console_core_state_machine::message_groups! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub(crate) enum Lands => enum HitTarget {
    RowHit {
      Row(at: u32),
      Nudge { row: u32, step: i32 },
      Else(row: u32),
      ButtonPress { row: u32, which: u32 },
    },
    TrackHit {
      Seek { row: u32, frame: Rectangle<i32> },
      Slider { row: u32, frame: Rectangle<i32> },
      Picker { row: u32, frame: Rectangle<i32> },
    },
    PageHit {
      Tab(which: u32),
      More(step: i32),
      Search,
    },
    PanelHit {
      Answer(which: u32),
      Back,
      Reveal,
    },
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
  Card,
  Row(u32),
}

impl Lands {
  fn label_and_owner(self) -> Result<(&'static str, Owner), Never> {
    match HitTarget::from(self) {
      HitTarget::RowHit(hit) => hit.label_and_owner(),
      HitTarget::TrackHit(hit) => hit.label_and_owner(),
      HitTarget::PageHit(hit) => hit.label_and_owner(),
      HitTarget::PanelHit(hit) => hit.label_and_owner(),
    }
  }
}

impl RowHit {
  fn label_and_owner(self) -> Result<(&'static str, Owner), Never> {
    Ok(match self {
      Self::Row(at) => ("press", Owner::Row(at)),
      Self::Nudge { row, .. } => ("step", Owner::Row(row)),
      Self::Else(row) => ("else", Owner::Row(row)),
      Self::ButtonPress { row, .. } => ("button", Owner::Row(row)),
    })
  }
}

impl TrackHit {
  fn label_and_owner(self) -> Result<(&'static str, Owner), Never> {
    Ok(match self {
      Self::Seek { row, .. } => ("seek", Owner::Row(row)),
      Self::Slider { row, .. } => ("slide", Owner::Row(row)),
      Self::Picker { row, .. } => ("pick", Owner::Row(row)),
    })
  }
}

impl PageHit {
  fn label_and_owner(self) -> Result<(&'static str, Owner), Never> {
    Ok(match self {
      Self::Tab(_) => ("tab", Owner::Card),
      Self::More(_) => ("more", Owner::Card),
      Self::Search => ("search", Owner::Card),
    })
  }
}

impl PanelHit {
  fn label_and_owner(self) -> Result<(&'static str, Owner), Never> {
    Ok(match self {
      Self::Answer(_) => ("answer", Owner::Card),
      Self::Back => ("shut", Owner::Card),
      Self::Reveal => ("reveal", Owner::Card),
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct HitRegion {
  lands: Lands,
  panel: console_core_shapes::Panel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PointerFeedback {
  region: HitRegion,
  feedback: crate::frame::Feedback,
}

fn font(style: TextStyle) -> Result<Font, Never> {
  style.font()
}

fn glyphs() -> Result<Font, Never> {
  let Ok(tall) = fitted::<i32, u32>(GLYPH);

  Ok(Font {
    family: console_core_fonts::ICONS.to_string(),
    height: tall,
  })
}

fn widest_tab(tabs: &[MeasuredTab]) -> Result<strip::Cell, Never> {
  let Ok(pad) = fitted::<i32, u32>(strip::PAD.within_limits_multiply(2));
  let widest = match tabs
    .iter()
    .map(|tab| tab.chosen.width.within_limits_add(pad))
    .max()
  {
    Some(widest) => widest,
    None => return Ok(strip::Cell(TAB_LEAST)),
  };
  let Ok(widest_2) = fitted::<u32, i32>(widest);

  Ok(strip::Cell(widest_2.max(TAB_LEAST)))
}

fn strip_room(card: &Card) -> Result<u32, Never> {
  let Ok(card_wide_u) = fitted::<i32, u32>(card.width);
  let Ok(edge) = fitted::<i32, i32>(strip::EDGE);
  let Ok(margin) = fitted::<i32, i32>(strip::MARGIN);
  let Ok(pad) = fitted::<i32, i32>(strip::PAD);

  let inner = card_wide_u
    .within_limits_subtract(edge.within_limits_multiply(2).unsigned_abs())
    .within_limits_subtract(margin.within_limits_multiply(2).unsigned_abs())
    .within_limits_subtract(pad.within_limits_multiply(2).unsigned_abs());

  let Ok(spent) = spent();

  Ok(inner.within_limits_subtract(spent.unsigned_abs()))
}

pub(crate) fn spent() -> Result<i32, Never> {
  Ok(
    FINGER
      .within_limits_add(strip::GAP)
      .within_limits_multiply(3),
  )
}

fn inside_left(card: &Card) -> Result<i32, Never> {
  Ok(
    card
      .x
      .within_limits_add(strip::EDGE)
      .within_limits_add(strip::MARGIN),
  )
}

fn inside_right(card: &Card) -> Result<i32, Never> {
  let Ok(bounds) = card.bounds();
  Ok(
    bounds
      .x1
      .within_limits_subtract(strip::EDGE)
      .within_limits_subtract(strip::MARGIN),
  )
}

fn header_top(card: &Card) -> Result<i32, Never> {
  Ok(
    card.y.within_limits_add(
      fitting::STRIP
        .within_limits_subtract(FINGER)
        .within_limits_divide(2),
    ),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Band {
  top: i32,
  height: i32,
}

fn middle(band: Band, said: Size<u32>) -> Result<i32, Never> {
  let Ok(said_tall) = fitted::<u32, i32>(said.height);

  Ok(
    band.top.within_limits_add(
      band
        .height
        .within_limits_subtract(said_tall)
        .within_limits_divide(2),
    ),
  )
}

fn width(wide: i32) -> Result<u32, Never> {
  fitted::<i32, u32>(wide.max(0))
}

struct Button<'a> {
  at: Point<i32>,
  size: Size<u32>,
  said: &'a str,
  measured: Size<u32>,
  lands: Lands,
  stood: Highlight,
}

fn button(button: Button<'_>, wearing: &Wearing) -> Result<(Vec<Shape>, HitRegion), Never> {
  let state = match button.stood {
    Highlight::Yes => strip::Control::Focused,
    Highlight::No => strip::Control::Ready,
  };
  let Ok((panel, words)) = strip::control(
    button.at,
    button.size,
    (button.said, button.measured),
    state,
    wearing,
  );

  Ok((
    vec![Shape::Panel(panel), Shape::Text(words)],
    HitRegion {
      lands: button.lands,
      panel,
    },
  ))
}

fn title_shapes(
  state: &State,
  area: crate::canvas::Area,
  wearing: &Wearing,
) -> Result<Vec<Shape>, Never> {
  let page = match state.pages.first() {
    Some(page) => page,
    None => return Ok(Vec::new()),
  };
  let mut shapes = Vec::new();
  let Ok(()) = strip::title(&mut shapes, area, &page.title, wearing);

  Ok(shapes)
}

fn arrow_shapes(
  state: &State,
  measured: &Measured,
  band: Band,
  ends: Span,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(finger) = fitted::<i32, u32>(FINGER);
  let Ok(many) = fitted::<_, u32>(state.pages.len());
  let here = state.here;
  let arrows = [
    (
      here > 0,
      ends.from,
      marks::BEFORE,
      measured.marks.before,
      Lands::More(-1),
    ),
    (
      here.within_limits_add(1) < many,
      ends.to,
      marks::AFTER,
      measured.marks.after,
      Lands::More(1),
    ),
  ];

  for (available, at_x, said, said_size, lands) in arrows {
    let look = match available.then_some(strip::Control::Ready) {
      Some(ready) => ready,
      None => strip::Control::Unavailable,
    };
    let Ok((panel, words)) = strip::control(
      Point {
        x: at_x,
        y: band.top,
      },
      Size {
        width: finger,
        height: finger,
      },
      (said, said_size),
      look,
      wearing,
    );
    shapes.extend([Shape::Panel(panel), Shape::Text(words)]);

    match look {
      strip::Control::Ready | strip::Control::Primary | strip::Control::Focused => {
        touching.push(HitRegion { panel, lands })
      }
      strip::Control::Unavailable | strip::Control::Loading => {}
    }
  }

  Ok((shapes, touching))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
  from: i32,
  to: i32,
}

fn header(
  state: &State,
  window: TabWindow,
  measured: &Measured,
  card: &Card,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(top) = header_top(card);
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(finger) = fitted::<i32, u32>(FINGER);
  let square = Size {
    width: finger,
    height: finger,
  };
  let shut_x = right.within_limits_subtract(FINGER);

  let (drawn, reached) = button(
    Button {
      at: Point { x: shut_x, y: top },
      size: square,
      said: marks::SHUT,
      measured: measured.marks.shut,
      lands: Lands::Back,
      stood: {
        let Ok(selected_leaving) = header_leaving(state);
        selected_leaving
      },
    },
    wearing,
  )?;

  shapes.extend(drawn);
  touching.push(reached);

  match state.opened {
    Opened::Expanded => return Ok((shapes, touching)),
    Opened::No => {}
  }

  let Ok(many) = fitted::<_, u32>(state.pages.len());

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(many),
    &::core::convert::identity(1),
  ) {
    ::core::cmp::Ordering::Greater => {}
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {
      let x = left.within_limits_add(INSIDE_A_ROW);
      let area = crate::canvas::Area {
        origin: Point { x, y: top },
        size: Size {
          width: shut_x
            .within_limits_subtract(strip::GAP)
            .within_limits_subtract(x),
          height: FINGER,
        },
      };
      let Ok(title) = title_shapes(state, area, wearing);

      shapes.extend(title);

      return Ok((shapes, touching));
    }
  }

  let ends = Span {
    from: left,
    to: shut_x
      .within_limits_subtract(strip::GAP)
      .within_limits_subtract(FINGER),
  };
  let Ok((arrows, reached_2)) = arrow_shapes(
    state,
    measured,
    Band {
      top,
      height: FINGER,
    },
    ends,
    wearing,
  );

  shapes.extend(arrows);
  touching.extend(reached_2);

  let Ok((tabs, tabs_reached)) = tab_shapes(
    state,
    window,
    measured,
    (card, Point { x: left, y: top }),
    wearing,
  );
  shapes.extend(tabs);
  touching.extend(tabs_reached);

  Ok((shapes, touching))
}

fn header_leaving(state: &State) -> Result<Highlight, Never> {
  Ok(match state.leaving {
    Leaving::Standing => Highlight::Yes,
    Leaving::No => Highlight::No,
  })
}

fn tab_look(state: &State, tab: u32) -> Result<strip::TabFace, Never> {
  Ok(match (tab == state.here, state.leaving) {
    (true, Leaving::No) => strip::TabFace::Selected,
    (true, Leaving::Standing) => strip::TabFace::Leaving,
    (false, _) => strip::TabFace::Other,
  })
}

fn tab_shapes(
  state: &State,
  window: TabWindow,
  measured: &Measured<'_>,
  (card, origin): (&Card, Point<i32>),
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(many) = fitted::<_, u32>(state.pages.len());
  let showing = window.fits.min(many.within_limits_subtract(window.from));
  let Ok(finger) = fitted::<i32, u32>(FINGER);
  let Point { x: left, y: top } = origin;
  let Ok(strip_wide) = strip_room(card);
  let run_left = left
    .within_limits_add(FINGER)
    .within_limits_add(strip::GAP)
    .within_limits_add(strip::PAD);
  let tab_wide = strip_wide.within_limits_divide(showing.max(1));
  let Ok(tab_wide_i) = fitted::<u32, i32>(tab_wide);
  let Ok(from) = index(window.from);
  let Ok(showing_many) = index(showing);
  let Ok(tab_face) = font(TextStyle::Headline);

  for (index, (which, page)) in state
    .pages
    .iter()
    .enumerate()
    .skip(from)
    .take(showing_many)
    .enumerate()
  {
    let Ok(step) = fitted::<_, i32>(index);
    let Ok(tab) = fitted::<_, u32>(which);
    let here = tab == state.here;
    let cell = console_core_shapes::Panel {
      at: Point {
        x: run_left.within_limits_add(step.within_limits_multiply(tab_wide_i)),
        y: top,
      },
      size: Size {
        width: tab_wide,
        height: finger,
      },
      round: Round(TAB_ROUND),
      fill: wearing.panel,
      edge: Edge::None,
    };
    let said = match (measured.tabs.get(which), here) {
      (Some(measured_2), true) => measured_2.chosen,
      (Some(measured_3), false) => measured_3.title,
      (None, _) => NO_ROOM,
    };

    let Ok(look) = tab_look(state, tab);
    let Ok(()) = strip::tab_shapes(
      &mut shapes,
      cell,
      (&page.title, said, tab_face.clone()),
      look,
      wearing,
    );
    touching.push(HitRegion {
      lands: Lands::Tab(tab),
      panel: cell,
    });
  }

  Ok((shapes, touching))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Highlight {
  Yes,
  No,
}

impl From<bool> for Highlight {
  fn from(highlight: bool) -> Self {
    match highlight {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Standing {
  at: u32,
  highlight: Highlight,
  beside: Beside,
  press: u32,
  opened: Opened,
  zoom: crate::zoom::Zoom,
  selected: Selected,
  stacked: Option<StackedText>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Selected {
  Yes,
  No,
}

impl From<bool> for Selected {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn beside_the_words(picture: &Picture) -> Result<i32, Never> {
  let room = strip::PICTURE.within_limits_add(strip::GAP.within_limits_multiply(2));

  Ok(match picture {
    Picture::Space | Picture::Named(_) | Picture::At(_) | Picture::Sleeve(Some(_)) => room,
    Picture::None
    | Picture::Sleeve(None)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => 0,
  })
}

fn wanted_of(picture: &Picture) -> Result<Option<&Path>, Never> {
  Ok(match picture {
    Picture::At(path) => Some(path.as_path()),
    Picture::Sleeve(Some(path)) => Some(path.as_path()),
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::Sleeve(None)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => None,
  })
}

fn asked_for(rows: &[Row]) -> Result<(), Never> {
  let mut wanted: Vec<String> = Vec::new();

  for row in rows {
    let Ok(of) = wanted_of(&row.picture);

    match of.and_then(Path::to_str) {
      Some(of_2) => wanted.push(of_2.to_string()),
      None => {}
    }
  }

  let Ok(missing) = crate::pictures::missing_pictures(&wanted);

  crate::pictures::make(&missing)
}

fn looked_at(picture: &Picture) -> Result<Option<&Path>, Never> {
  Ok(match picture {
    Picture::Showing(Some(path)) | Picture::Playing(Some(path)) => Some(path.as_path()),
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(None)
    | Picture::Playing(None)
    | Picture::Written(_)
    | Picture::Bar(_) => None,
  })
}

const SHARPEST: f64 = 4096.0;

fn sharper_room(room: Size<u32>, zoom: crate::zoom::Zoom) -> Result<Size<u32>, Never> {
  let Ok(wide) = console_core_number_conversion::toward_zero_u32(
    (f64::from(room.width) * zoom.by).min(SHARPEST),
  );
  let Ok(tall) = console_core_number_conversion::toward_zero_u32(
    (f64::from(room.height) * zoom.by).min(SHARPEST),
  );

  Ok(Size {
    width: wide,
    height: tall,
  })
}

fn zoomed_in(
  moving: &Moving,
  pixels: Pixels,
  zoom: crate::zoom::Zoom,
) -> Result<console_core_shapes::Cropped, Never> {
  let Ok(placed) = zoom.place(
    Size {
      width: pixels.width,
      height: pixels.height,
    },
    moving.room,
  );
  let Ok(across) = toward_zero_i32(placed.at.x);
  let Ok(down) = toward_zero_i32(placed.at.y);
  let Ok(wide) = console_core_number_conversion::toward_zero_u32(placed.size.width);
  let Ok(tall) = console_core_number_conversion::toward_zero_u32(placed.size.height);

  let Ok(picture) = console_core_shapes::Picture::rectangular(
    Point {
      x: moving.at.x.within_limits_add(across),
      y: moving.at.y.within_limits_add(down),
    },
    Size {
      width: wide,
      height: tall,
    },
    pixels,
  );

  Ok(console_core_shapes::Cropped {
    picture,
    from: placed.from,
    seen: placed.seen,
  })
}

fn place_picture<P: std::borrow::Borrow<Pixels>>(
  moving: &Moving,
  pixels: P,
) -> Result<console_core_shapes::Picture<P>, Never> {
  let source = pixels.borrow();
  let Ok(size) = source.size();
  let Ok(Part {
    at,
    size: fitted_size,
  }) = picture_part(moving, size);
  console_core_shapes::Picture::rectangular(at, fitted_size, pixels)
}

fn picture_part(moving: &Moving, source: Size<u32>) -> Result<Part, Never> {
  let Ok(size) = console_pictures::fit_within(source, moving.room);
  let Ok(spare_wide) = fitted::<u32, i32>(moving.room.width.within_limits_subtract(size.width));
  let Ok(spare_tall) = fitted::<u32, i32>(moving.room.height.within_limits_subtract(size.height));

  Ok(Part {
    at: Point {
      x: moving
        .at
        .x
        .within_limits_add(spare_wide.within_limits_divide(2)),
      y: moving
        .at
        .y
        .within_limits_add(spare_tall.within_limits_divide(2)),
    },
    size,
  })
}

fn said_over<P>(
  moving: &Moving,
  picture: &console_core_shapes::Picture<P>,
  said: &[String],
) -> Result<Vec<Shape>, Never> {
  match said.len() {
    0 => return Ok(Vec::new()),
    1.. => {}
  }

  let said_2 = said.join("\n");
  let Ok(face) = font(TextStyle::Body);
  let Ok(size) = picture.pixel_size();
  let wrap = size
    .width
    .within_limits_multiply(9)
    .within_limits_divide(10);
  let Ok(measured) = console_draw_painting::measure_text(
    Run {
      said: &said_2,
      weight: Weight::Plain,
      width: wrap,
    },
    &face,
  );
  let Ok(at) = picture.bottom_centered(measured, INSIDE_A_ROW);
  let pad = INSIDE_A_ROW.within_limits_divide(3);
  let Ok(padding) = fitted::<i32, u32>(pad.within_limits_multiply(2));
  let backing = console_core_shapes::Panel {
    at: Point {
      x: at.x.within_limits_subtract(pad),
      y: at.y.within_limits_subtract(pad),
    },
    size: Size {
      width: measured.width.within_limits_add(padding),
      height: measured.height.within_limits_add(padding),
    },
    round: Round(ROW_ROUND.within_limits_divide(2)),
    fill: moving.inks.ground,
    edge: Edge::None,
  };
  let words = Text {
    at,
    width: measured.width.within_limits_add(2),
    said: said_2,
    weight: Weight::Plain,
    font: face,
    ink: moving.inks.words,
  };

  Ok(vec![Shape::Panel(backing), Shape::Text(words)])
}

fn stirred(state: &State) -> Result<WakeOutcome, Never> {
  let Ok(page) = nth(&state.pages, state.here);

  Ok(match page.and_then(|page_2| page_2.stirs.as_ref()) {
    Some(stirs) => stirs(),
    None => WakeOutcome::AlreadyAwake,
  })
}

fn wait_for_turn(
  waking: &crate::frames::WakeReceiver,
  clipboard: Option<std::os::fd::BorrowedFd<'_>>,
  surface: &mut Surface,
  was: (Dirty, Stale),
  pending: &mut crate::frames::FrameReceived,
) -> Result<(Dirty, Stale), console_draw_surface::SurfaceError> {
  let (mut dirty, mut stale) = was;
  let Ok(descriptor) = waking.descriptor();
  let waited = match clipboard {
    Some(ready) => surface.perform(Surface::wait(&[descriptor, ready], None)),
    None => surface.perform(Surface::wait(&[descriptor], None)),
  };
  waited?;
  let Ok(woken) = wait_for_turn_woken(waking, &mut dirty, &mut stale);

  match woken.frame {
    crate::frames::FrameReceived::Yes => *pending = crate::frames::FrameReceived::Yes,
    crate::frames::FrameReceived::No => {}
  }

  Ok((dirty, stale))
}

fn wait_for_turn_woken(
  waking: &crate::frames::WakeReceiver,
  dirty: &mut Dirty,
  stale: &mut Stale,
) -> Result<crate::frames::WakeState, Never> {
  let Ok(woken) = waking.state();

  match woken.rows {
    crate::frames::FrameReceived::Yes => *stale = Stale::Yes,
    crate::frames::FrameReceived::No => {}
  }

  match woken.card {
    crate::frames::FrameReceived::Yes => *dirty = Dirty::Yes,
    crate::frames::FrameReceived::No => {}
  }

  Ok(woken)
}

fn paint_animation(
  surface: &mut Surface,
  panelled: &Panelled,
  logical: Size<u32>,
  dirty: Dirty,
  pending: &mut crate::frames::FrameReceived,
) -> Result<Dirty, console_draw_surface::SurfaceError> {
  let moved = match (*pending, dirty, &panelled.moving) {
    (crate::frames::FrameReceived::Yes, Dirty::No, Some(moving)) => moving,
    (crate::frames::FrameReceived::No, _, _)
    | (crate::frames::FrameReceived::Yes, Dirty::Yes, _)
    | (crate::frames::FrameReceived::Yes, Dirty::No, None) => {
      *pending = crate::frames::FrameReceived::No;

      return Ok(dirty);
    }
  };
  let Ok(available) = surface.animation_frame();

  match available {
    AnimationFrame::Waiting => return Ok(dirty),
    AnimationFrame::Ready => {}
  }

  *pending = crate::frames::FrameReceived::No;
  paint_moved(surface, logical, dirty, moved)
}

fn paint_moved(
  surface: &mut Surface,
  logical: Size<u32>,
  dirty: Dirty,
  moved: &Moving,
) -> Result<Dirty, console_draw_surface::SurfaceError> {
  let next = match repainted(surface, moved, logical) {
    Ok(Visible::Yes) => dirty,
    Ok(Visible::NotYet) => Dirty::Yes,
  };
  surface.perform(Surface::pace_animation())?;

  Ok(next)
}

fn repainted(
  surface: &mut Surface,
  moving: &Moving,
  logical: Size<u32>,
) -> Result<Visible, Never> {
  let Ok(device) = repaint_device(surface, moving);

  match device {
    Visible::Yes => return Ok(Visible::Yes),
    Visible::NotYet => {}
  }

  let Ok(painted) = crate::frames::with_current(
    &moving.of,
    moving.room,
    surface,
    |target, pixels, caption| repaint_layer(target, moving, logical, pixels, caption),
  );
  paint_visibility(painted)
}

fn repaint_device(surface: &mut Surface, moving: &Moving) -> Result<Visible, Never> {
  let frame = match crate::frames::device_frame(&moving.of) {
    Ok(Some(frame)) => frame,
    Ok(None) => return Ok(Visible::NotYet),
    Err(fault) => {
      console_core_logging::warn!("console-panel: borrowing a video frame: {fault}");
      let Ok(()) = retire_device(surface);
      return Ok(Visible::NotYet);
    }
  };

  present_device(surface, moving, frame)
}

fn present_device(
  surface: &mut Surface,
  moving: &Moving,
  frame: crate::frames::DeviceFrame,
) -> Result<Visible, Never> {
  let Ok(part) = picture_part(moving, frame.size);
  let imported = surface.present_dma_buf(
    part,
    console_draw_surface::DmaBufView {
      fd: frame.fd.as_fd(),
      size: frame.size,
      stride: frame.stride,
    },
  );

  match imported {
    Ok(Visible::Yes) => return Ok(Visible::Yes),
    Ok(Visible::NotYet) => {}
    Err(fault) => {
      console_core_logging::warn!("console-panel: importing the video frame: {fault}")
    }
  }

  let Ok(()) = retire_device(surface);
  Ok(Visible::NotYet)
}

fn repaint_layer(
  surface: &mut Surface,
  moving: &Moving,
  logical: Size<u32>,
  pixels: &Pixels,
  caption: &[String],
) -> Result<Visible, Never> {
  let Ok(size) = pixels.size();
  let Ok(part) = picture_part(moving, size);
  let Ok(picture) = console_core_shapes::Picture::rectangular(part.at, part.size, pixels);
  let Ok(local) = console_core_shapes::Picture::rectangular(Point::default(), part.size, pixels);
  let Ok(caption_here) = said_over(moving, &local, caption);

  match surface.perform(Surface::draw_layer(part, |target, buffer_size, _scale| {
    let _painted = console_draw_painting::over_picture(
      target,
      Frame {
        device: buffer_size,
        points: part.size,
      },
      local,
      &caption_here,
    );
    Ok(())
  })) {
    Ok(Visible::Yes) => return Ok(Visible::Yes),
    Ok(Visible::NotYet) => {
      let Ok(()) = surface.perform(Surface::clear_layer());
    }
    Err(fault) => {
      console_core_logging::warn!("console-panel: painting the video layer: {fault}");
      let Ok(()) = surface.perform(Surface::clear_layer());
    }
  }

  repaint_over(surface, moving, logical, (part, picture), caption)
}

fn repaint_over(
  surface: &mut Surface,
  moving: &Moving,
  logical: Size<u32>,
  (part, picture): (Part, console_core_shapes::Picture<&Pixels>),
  caption: &[String],
) -> Result<Visible, Never> {
  let Ok(caption_shapes) = said_over(moving, &picture, caption);
  let mut said = Vec::new();

  match caption_shapes.as_slice() {
    [] => {}
    [_, ..] => {
      said.push(Shape::Clip(Clip::To {
        at: part.at,
        size: part.size,
      }));
      said.extend(caption_shapes);
    }
  }

  Ok(
    match surface.perform(Surface::draw_over(part, |target, buffer_size, _scale| {
      let _painted = console_draw_painting::over_picture(
        target,
        Frame {
          device: buffer_size,
          points: logical,
        },
        picture,
        &said,
      );

      Ok(())
    })) {
      Ok(drawn) => drawn,
      Err(fault) => {
        console_core_logging::warn!("console-panel: the frame could not be repainted: {fault}");
        Visible::NotYet
      }
    },
  )
}

fn paint_visibility(painted: Option<Visible>) -> Result<Visible, Never> {
  Ok(match painted {
    Some(visible) => visible,
    None => Visible::Yes,
  })
}

fn retire_device(surface: &mut Surface) -> Result<(), Never> {
  let Ok(_retired) = crate::frames::set_device_target(None);

  surface.perform(Surface::clear_layer())
}

fn stage(rows: &[Row], room: i32, layout: &RowLayout) -> Result<i32, Never> {
  let first = match rows.first() {
    Some(first) => first,
    None => return Ok(0),
  };

  let Ok(many) = fitted::<_, u64>(rows.len());
  let Ok(height) = layout.height(many);
  let left_over = room.within_limits_subtract(height).max(0);

  stage_with_left_over(first, left_over)
}

fn stage_with_left_over(first: &Row, left_over: i32) -> Result<i32, Never> {
  match first.headline.as_ref().map(|_| left_over) {
    Some(headline_room) => return Ok(headline_room),
    None => {}
  }

  Ok(match &first.picture {
    Picture::Showing(_) | Picture::Playing(_) => left_over,
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Written(_)
    | Picture::Bar(_) => 0,
  })
}

fn shown(picture: &Picture) -> Result<Option<Pixels>, Never> {
  let wanted = wanted_of(picture)?;

  match wanted {
    Some(wanted_2) => crate::pictures::pixels(wanted_2),
    None => Ok(None),
  }
}

const LEVEL_SAID: u32 = (EM * 28 / 9).unsigned_abs();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lit {
  Row,
  Beside,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
  row: u32,
  top: i32,
  height: i32,
  far: i32,
  ink: Oklch,
}

fn row_shapes(
  row: &Row,
  (band, card): (Band, &Card),
  standing: Standing,
  measured: &Measured,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(RowSurface {
    frame,
    lit,
    ink,
    quiet,
    words_x,
    moving,
  }) = row_surface(row, (band, card), standing, wearing, &mut shapes);
  let RowFrame {
    top,
    tall,
    left,
    size,
    ..
  } = frame;
  let box_wide = size.width;

  let Ok(far) = row_end(
    row,
    (&frame, standing),
    (lit, quiet),
    (measured, wearing),
    RowDrawing {
      shapes: &mut shapes,
      touching: &mut touching,
    },
  );

  let Ok(far_2) = selected_mark(
    &mut shapes,
    standing.selected,
    Band { top, height: tall },
    (far, lit),
    wearing,
  );

  let text = RowText {
    band: Band { top, height: tall },
    words_x,
    far: far_2,
    width: box_wide,
    lit,
    ink,
    quiet,
  };

  match (standing.stacked, &row.buttons) {
    (Some(stacked), None) => {
      let Ok(()) = stacked.draw(row, text, &mut shapes);
      return Panelled::row(shapes, touching, moving);
    }
    (Some(_), Some(_)) | (None, _) => {}
  }

  let output = RowDrawing {
    shapes: &mut shapes,
    touching: &mut touching,
  };
  let Ok(()) = row_content(
    row,
    standing,
    (text, left),
    (card, measured, wearing),
    output,
  );
  Panelled::row(shapes, touching, moving)
}

fn row_content(
  row: &Row,
  standing: Standing,
  (text, left): (RowText, i32),
  (card, measured, wearing): (&Card, &Measured, &Wearing),
  drawing: RowDrawing<'_>,
) -> Result<(), Never> {
  let Ok(wide) = fitted::<i32, u32>(card.width);
  let mut checkout = measured.rows.try_borrow_mut();
  let mut fallback = BTreeMap::new();
  let rows = match checkout.as_deref_mut() {
    Ok(cached) => cached,
    Err(_another_view_holds_the_cache) => &mut fallback,
  };
  let Ok(identity) = RowIdentity::of(row, u64::from(standing.at));
  let Ok(measured_row_2) = cached_measurement(rows, row, identity, wide);

  match &row.buttons {
    Some(across) => {
      let strip = ButtonStrip {
        band: text.band,
        span: Span {
          from: left,
          to: text.far.within_limits_add(INSIDE_A_ROW),
        },
        standing,
        lit: text.lit,
      };
      let Ok((drawn, reached)) = press_shapes(across, measured_row_2, strip, wearing);

      drawing.shapes.extend(drawn);
      drawing.touching.extend(reached);
      Ok(())
    }
    None => row_words((row, measured_row_2), standing, text, wearing, drawing),
  }
}

fn row_end(
  row: &Row,
  (frame, standing): (&RowFrame, Standing),
  (lit, quiet): (Lit, Oklch),
  (measured, wearing): (&Measured, &Wearing),
  drawing: RowDrawing<'_>,
) -> Result<i32, Never> {
  let RowDrawing { shapes, touching } = drawing;
  let RowFrame {
    top, tall, right, ..
  } = *frame;
  let box_tall = frame.size.height;
  let mut far = right.within_limits_subtract(INSIDE_A_ROW);
  let Ok(wears) = crate::page::wears(row);

  match wears {
    Wears::WhatElse => {
      let Ok((drawn, reached)) = button(
        Button {
          at: Point {
            x: right.within_limits_subtract(FINGER),
            y: top,
          },
          size: Size {
            width: FINGER.unsigned_abs(),
            height: box_tall,
          },
          said: marks::ELSE,
          measured: measured.marks.offers,
          lands: Lands::Else(standing.at),
          stood: {
            let Ok(selected_lit) = row_shapes_lit(lit);
            selected_lit
          },
        },
        wearing,
      );

      shapes.extend(drawn);
      touching.push(reached);

      far = right
        .within_limits_subtract(FINGER)
        .within_limits_subtract(strip::GAP.within_limits_multiply(3));
    }
    Wears::None => {}
  }

  match row.opens.then_some(measured.marks.into) {
    Some(arrow) => {
      let Ok(into_wide) = fitted::<u32, i32>(arrow.width);
      let Ok(down) = middle(Band { top, height: tall }, arrow);

      let Ok(face_body) = font(TextStyle::Body);

      shapes.push(Shape::Text(Text {
        at: Point {
          x: far.within_limits_subtract(into_wide),
          y: down,
        },
        width: arrow.width.within_limits_add(2),
        said: marks::INTO.to_string(),
        weight: Weight::Plain,
        font: face_body,
        ink: quiet,
      }));

      far = far
        .within_limits_subtract(into_wide)
        .within_limits_subtract(strip::GAP.within_limits_multiply(3));
    }
    None => {}
  }

  Ok(far)
}

fn row_shapes_lit(lit: Lit) -> Result<Highlight, Never> {
  Ok(match lit {
    Lit::Beside => Highlight::Yes,
    Lit::Row | Lit::No => Highlight::No,
  })
}

#[doc = "Mark visible runs during lookup so the frame retains them without copying a second set of keys."]
fn cached_measurement<'a>(
  rows: &'a mut BTreeMap<RowIdentity, CachedRow>,
  row: &Row,
  identity: RowIdentity,
  wide: u32,
) -> Result<&'a MeasuredRow, Never> {
  use std::collections::btree_map::Entry;
  let cached = match rows.entry(identity) {
    Entry::Vacant(slot) => {
      let Ok(new) = CachedRow::new(row, wide);
      slot.insert(new)
    }
    Entry::Occupied(slot) => {
      let current = slot.into_mut();
      let Ok(same) = current.labels.matches(row, wide);

      match same {
        crate::page::Same::Yes => current.used = true,
        crate::page::Same::No => {
          let Ok(new) = CachedRow::new(row, wide);
          *current = new;
        }
      }

      current
    }
  };

  Ok(&cached.measured)
}

struct RowFrame {
  top: i32,
  tall: i32,
  left: i32,
  right: i32,
  size: Size<u32>,
}

struct RowSurface {
  frame: RowFrame,
  lit: Lit,
  ink: Oklch,
  quiet: Oklch,
  words_x: i32,
  moving: Option<Moving>,
}

fn row_surface(
  row: &Row,
  (band, card): (Band, &Card),
  standing: Standing,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<RowSurface, Never> {
  let Ok(looked) = looked_at(&row.picture);
  let Ok(bleeds) = row_surface_bleeds(standing, looked);
  let Ok(frame) = row_frame(bleeds, band, card);
  let RowFrame {
    left, top, tall, ..
  } = frame;
  let Size {
    width: box_wide,
    height: box_tall,
  } = frame.size;
  let Ok(heading) = row.heading();
  let Ok((lit, tone)) = row_surface_lit(standing);
  let Ok(row_colors) = tone.colors(wearing);
  let Ok(ground) = row_surface_ground(wearing, heading, lit, &row_colors);

  let Ok(ground_2) = row_surface_for_ground(row, bleeds, ground);

  match ground_2 {
    Some((fill, edge)) => shapes.push(Shape::Panel(console_core_shapes::Panel {
      at: Point { x: left, y: top },
      size: Size {
        width: box_wide,
        height: box_tall,
      },
      round: Round(ROW_ROUND),
      fill,
      edge,
    })),
    None => {}
  }

  let Ok(progress) = row.progress();
  let Ok((ink, quiet)) = row_surface_ink(heading, lit, &row_colors, progress);

  let Ok(taken) = beside_the_words(&row.picture);
  let words_x = left
    .within_limits_add(INSIDE_A_ROW)
    .within_limits_add(taken);
  let Ok(shown) = shown(&row.picture);

  match shown {
    Some(pixels) => {
      let Ok(square) = fitted::<i32, u32>(strip::PICTURE);

      let Ok(picture) = console_core_shapes::Picture::rectangular(
        Point {
          x: left
            .within_limits_add(INSIDE_A_ROW)
            .within_limits_subtract(strip::GAP),
          y: top.within_limits_add(
            tall
              .within_limits_subtract(strip::PICTURE)
              .within_limits_divide(2),
          ),
        },
        Size {
          width: square,
          height: square,
        },
        pixels,
      );
      shapes.push(Shape::Picture(picture));
    }
    None => {
      let Ok(named) = named_shapes(&row.picture, Band { top, height: tall }, left, lit, wearing);

      shapes.extend(named);
    }
  }

  let Ok(moving) = row_moving((looked, bleeds), &frame, standing, wearing, shapes);

  Ok(RowSurface {
    frame,
    lit,
    ink,
    quiet,
    words_x,
    moving,
  })
}

fn row_frame(bleeds: Bleeds, band: Band, card: &Card) -> Result<RowFrame, Never> {
  let (left, right, top, tall) = match bleeds {
    Bleeds::Yes => {
      let Ok(bounds) = card.bounds();
      (bounds.x0, bounds.x1, band.top, band.height)
    }
    Bleeds::No => {
      let Ok(left) = inside_left(card);
      let Ok(right) = inside_right(card);

      (
        left,
        right,
        band
          .top
          .within_limits_add(BETWEEN_ROWS.within_limits_divide(2)),
        band.height.within_limits_subtract(BETWEEN_ROWS),
      )
    }
  };
  let Ok(box_tall) = fitted::<i32, u32>(tall);
  let Ok(box_wide) = width(right.within_limits_subtract(left));
  Ok(RowFrame {
    top,
    tall,
    left,
    right,
    size: Size {
      width: box_wide,
      height: box_tall,
    },
  })
}

fn row_surface_bleeds(standing: Standing, looked: Option<&Path>) -> Result<Bleeds, Never> {
  Ok(match (standing.opened, looked) {
    (Opened::Expanded, Some(_)) => Bleeds::Yes,
    (Opened::Expanded, None) | (Opened::No, _) => Bleeds::No,
  })
}

fn row_surface_lit(
  standing: Standing,
) -> Result<(Lit, console_panel_user_interface_canvas::canvas::RowTone), Never> {
  let lit = match (standing.highlight, standing.beside) {
    (Highlight::Yes, Beside::No) => Lit::Row,
    (Highlight::Yes, Beside::Yes) => Lit::Beside,
    (Highlight::No, _) => Lit::No,
  };

  let tone = match lit {
    Lit::Row => crate::canvas::RowTone::Focused,
    Lit::Beside | Lit::No => crate::canvas::RowTone::Normal,
  };
  Ok((lit, tone))
}

fn row_surface_ground(
  wearing: &Wearing,
  heading: Heading,
  lit: Lit,
  row_colors: &console_panel_user_interface_canvas::canvas::RowColors,
) -> Result<Option<(Oklch, Edge)>, Never> {
  Ok(match (lit, heading) {
    (Lit::Row, _) => Some((row_colors.fill, Edge::None)),
    (Lit::Beside, _) => Some((
      row_colors.fill,
      Edge::Of {
        wide: CARD_EDGE,
        color: wearing.pink,
      },
    )),
    (Lit::No, Heading::No) => Some((row_colors.fill, Edge::None)),
    (Lit::No, Heading::Yes) => None,
  })
}

fn row_surface_for_ground(
  row: &Row,
  bleeds: Bleeds,
  ground: Option<(Oklch, Edge)>,
) -> Result<Option<(Oklch, Edge)>, Never> {
  Ok(match (bleeds, &row.buttons) {
    (Bleeds::No, None) => ground,
    (Bleeds::Yes, _) | (Bleeds::No, Some(_)) => None,
  })
}

fn row_surface_ink(
  heading: Heading,
  lit: Lit,
  row_colors: &console_panel_user_interface_canvas::canvas::RowColors,
  progress: Progress,
) -> Result<(Oklch, Oklch), Never> {
  Ok(match (lit, heading, progress) {
    (Lit::Row, _, _) => (row_colors.ink, row_colors.quiet),
    (Lit::Beside | Lit::No, Heading::Yes, _)
    | (Lit::Beside | Lit::No, Heading::No, Progress::Running) => {
      (row_colors.quiet, row_colors.quiet)
    }
    (Lit::Beside | Lit::No, Heading::No, Progress::Idle) => (row_colors.ink, row_colors.quiet),
  })
}

fn row_moving(
  (looked, bleeds): (Option<&Path>, Bleeds),
  frame: &RowFrame,
  standing: Standing,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<Option<Moving>, Never> {
  let left = frame.left;
  let top = frame.top;
  let Size {
    width: box_wide,
    height: box_tall,
  } = frame.size;
  let moving = match looked {
    Some(path) => {
      let Ok(edges) = row_moving_for_path(bleeds);
      let Ok(inset) = fitted::<u32, i32>(edges);
      let moving = Moving {
        of: path.to_path_buf(),
        inks: Inks {
          ground: wearing.night,
          words: wearing.text,
        },
        at: Point {
          x: left.within_limits_add(inset),
          y: top.within_limits_add(inset),
        },
        room: Size {
          width: box_wide.within_limits_subtract(edges.within_limits_multiply(2)),
          height: box_tall.within_limits_subtract(edges.within_limits_multiply(2)),
        },
      };
      let Ok(now) = crate::frames::snapshot(path, moving.room);

      match (now, standing.zoom.zoomed()) {
        (Some((pixels, caption)), Ok(crate::zoom::Zoomed::Whole)) => {
          let Ok(picture) = place_picture(&moving, pixels);
          let Ok(said) = said_over(&moving, &picture, &caption);

          shapes.push(Shape::Picture(picture));
          shapes.extend(said);
        }
        (Some((pixels, _caption)), Ok(crate::zoom::Zoomed::ZoomedIn)) => {
          let Ok(sharper) = sharper_room(moving.room, standing.zoom);
          let Ok(()) = crate::frames::sharpened(path, sharper);
          let Ok(picture) = zoomed_in(&moving, pixels, standing.zoom);

          shapes.push(Shape::Cropped(picture));
        }
        (None, _) => {}
      }

      Some(moving)
    }
    None => None,
  };

  Ok(moving)
}

fn row_moving_for_path(bleeds: Bleeds) -> Result<u32, Never> {
  Ok(match bleeds {
    Bleeds::Yes => 0,
    Bleeds::No => CARD_EDGE.within_limits_multiply(4),
  })
}

struct RowText {
  band: Band,
  words_x: i32,
  far: i32,
  width: u32,
  lit: Lit,
  ink: Oklch,
  quiet: Oklch,
}

struct RowDrawing<'a> {
  shapes: &'a mut Vec<Shape>,
  touching: &'a mut Vec<HitRegion>,
}

fn row_words(
  (row, measured_row_2): (&Row, &MeasuredRow),
  standing: Standing,
  text: RowText,
  wearing: &Wearing,
  drawing: RowDrawing<'_>,
) -> Result<(), Never> {
  let RowText {
    band: Band { top, height: tall },
    words_x,
    far: far_2,
    lit,
    ink,
    ..
  } = text;
  let line = Line {
    row: standing.at,
    top,
    height: tall,
    far: far_2,
    ink,
  };
  let Ok((said, pressed, far_3)) = row_controls(row, measured_row_2, line, &text, wearing);

  drawing.shapes.extend(said);
  drawing.touching.extend(pressed);

  let Ok(()) = bar_after_the_words(
    row,
    (&mut *drawing.shapes, &mut *drawing.touching),
    (Line { far: far_3, ..line }, words_x, lit),
    measured_row_2,
    wearing,
  );

  let Ok(cells_ink) = row_words_cells_ink(row, wearing, lit);
  let Ok(weight) = weight_of(row);
  let across_the_row = Span {
    from: words_x,
    to: far_3,
  };

  let Ok(cells) = cell_shapes(
    row,
    measured_row_2,
    text.band,
    across_the_row,
    Inked {
      ink: cells_ink,
      weight,
      wearing,
    },
  );

  drawing.shapes.extend(cells);

  row_title(
    drawing.shapes,
    &row.says,
    measured_row_2.says,
    weight,
    RowText { far: far_3, ..text },
  )
}

fn row_controls(
  row: &Row,
  measured_row: &MeasuredRow,
  line: Line,
  text: &RowText,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let RowText {
    words_x,
    width: box_wide,
    quiet,
    lit,
    ..
  } = *text;
  let Ok(holds) = crate::page::holds(row);

  match holds {
    Holds::Level => level_shapes(row, measured_row, line, wearing),
    Holds::Control(Control::Switch(switch)) => switch_shapes(switch, line, wearing),
    Holds::Control(Control::Slider(slider)) => {
      slider_shapes(slider, (row, measured_row), (line, words_x), (lit, wearing))
    }
    Holds::Choices => picker_shapes(row, measured_row, (line, words_x), wearing),
    Holds::None => {
      let Ok(available) = width(line.far.within_limits_subtract(words_x));
      let wide = box_wide.within_limits_divide(2).min(available);

      aside_shapes(row, measured_row, Line { ink: quiet, ..line }, wide)
    }
  }
}

fn row_title(
  shapes: &mut Vec<Shape>,
  title: &str,
  natural: Size<u32>,
  weight: Weight,
  text: RowText,
) -> Result<(), Never> {
  let Ok(available) = width(text.far.within_limits_subtract(text.words_x));
  let Ok(face) = font(TextStyle::Body);
  let run = Run {
    said: title,
    weight,
    width: available,
  };
  let Ok(label) = row_label(run, natural, &face);
  let (said, measured) = match label {
    Some(visible) => visible,
    None => return Ok(()),
  };
  let Ok(down) = middle(text.band, measured);

  shapes.push(Shape::Text(Text {
    at: Point {
      x: text.words_x,
      y: down,
    },
    width: available,
    said,
    weight,
    font: face,
    ink: text.ink,
  }));

  Ok(())
}

fn row_words_cells_ink(row: &Row, wearing: &Wearing, lit: Lit) -> Result<Oklch, Never> {
  Ok(match (lit, row.naming) {
    (Lit::Row, _) => wearing.night,
    (Lit::Beside | Lit::No, true) => wearing.soft,
    (Lit::Beside | Lit::No, false) => wearing.text,
  })
}

fn bar_after_the_words(
  row: &Row,
  (shapes, touching): (&mut Vec<Shape>, &mut Vec<HitRegion>),
  (line, words_x, lit): (Line, i32, Lit),
  measured_row: &MeasuredRow,
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(worn) = console_core_controls::Inks::worn(wearing);
  let (set, knob) = match lit {
    Lit::Row => (wearing.night, wearing.night),
    Lit::Beside | Lit::No => (wearing.pink, wearing.text),
  };
  let inks = console_core_controls::Inks {
    track: wearing.soft,
    set,
    knob,
    ..worn
  };
  let Ok(says_wide) = fitted::<u32, i32>(measured_row.says.width);
  let mut track = Span {
    from: words_x
      .within_limits_add(says_wide)
      .within_limits_add(strip::GAP.within_limits_multiply(3)),
    to: line.far,
  };
  let Ok(bars) = bars(row);
  let Ok(holds) = crate::page::holds(row);
  let Ok((less, _more)) = crate::page::ends_of(row);

  match (bars, holds, less.is_empty()) {
    (Bars::Yes, Holds::Level, false) => {
      let less_2 = Nudge {
        said: less,
        measured: measured_row.less,
        step: -1,
      };
      let Ok(()) = nudge_shapes(
        (&mut *shapes, &mut *touching),
        less_2,
        (line, track.from),
        wearing,
      );

      track.from = track
        .from
        .within_limits_add(FINGER)
        .within_limits_add(strip::GAP.within_limits_multiply(2));
    }
    (Bars::Yes, Holds::Level, true)
    | (Bars::Yes, Holds::Control(_) | Holds::Choices | Holds::None, _)
    | (Bars::No, _, _) => {}
  }

  let Ok((drawn, reached)) = bar_shapes(row, (line, inks), track);

  shapes.extend(drawn);
  touching.extend(reached);

  Ok(())
}

fn selected_mark(
  shapes: &mut Vec<Shape>,
  selected: Selected,
  band: Band,
  (far, lit): (i32, Lit),
  wearing: &Wearing,
) -> Result<i32, Never> {
  match selected {
    Selected::No => return Ok(far),
    Selected::Yes => {}
  }

  let Ok(side) = fitted::<i32, u32>(SELECTED_MARK);
  let mark = Shape::Panel(console_core_shapes::Panel {
    at: Point {
      x: far.within_limits_subtract(SELECTED_MARK),
      y: band.top.within_limits_add(
        band
          .height
          .within_limits_subtract(SELECTED_MARK)
          .within_limits_divide(2),
      ),
    },
    size: Size {
      width: side,
      height: side,
    },
    round: Round(side.within_limits_divide(2)),
    fill: match lit {
      Lit::Row => wearing.night,
      Lit::Beside | Lit::No => wearing.pink,
    },
    edge: Edge::None,
  });

  shapes.push(mark);

  Ok(
    far
      .within_limits_subtract(SELECTED_MARK)
      .within_limits_subtract(strip::GAP.within_limits_multiply(3)),
  )
}

fn named_shapes(
  picture: &Picture,
  band: Band,
  left: i32,
  lit: Lit,
  wearing: &Wearing,
) -> Result<Option<Shape>, Never> {
  let icon = match picture {
    Picture::Named(icon) => *icon,
    Picture::None
    | Picture::Space
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => return Ok(None),
  };
  let Ok(square) = fitted::<i32, u32>(strip::PICTURE);
  let within = console_core_shapes::Panel {
    at: Point {
      x: left
        .within_limits_add(INSIDE_A_ROW)
        .within_limits_subtract(strip::GAP),
      y: band.top.within_limits_add(
        band
          .height
          .within_limits_subtract(strip::PICTURE)
          .within_limits_divide(2),
      ),
    },
    size: Size {
      width: square,
      height: square,
    },
    round: Round(0),
    fill: wearing.ground,
    edge: Edge::None,
  };
  let Ok(glyph) = icon.glyph();
  let Ok(face) = glyphs();
  let Ok(measured) = measured_in(glyph, Weight::Plain, &face);
  let ink = match lit {
    Lit::Row => wearing.night,
    Lit::Beside | Lit::No => wearing.pink,
  };
  let Ok(drawn) = strip::centred((glyph, measured), &within, Weight::Plain, face, ink);

  Ok(Some(Shape::Text(drawn)))
}

const BIG: u32 = (EM * 4).unsigned_abs();
const BIG_GLYPH: u32 = (EM * 2).unsigned_abs();

fn measured_in(said: &str, weight: Weight, face: &Font) -> Result<Size<u32>, Never> {
  console_draw_painting::measure_text(
    Run {
      said,
      weight,
      width: ANYTHING_WIDE,
    },
    face,
  )
}

fn text_shape(
  said: &str,
  at: Point<i32>,
  weight: Weight,
  face: Font,
  ink: Oklch,
) -> Result<(Shape, Size<u32>), Never> {
  let Ok(measured) = measured_in(said, weight, &face);

  Ok((
    Shape::Text(Text {
      at,
      width: measured.width.within_limits_add(2),
      said: said.to_string(),
      weight,
      font: face,
      ink,
    }),
    measured,
  ))
}

fn render_row(
  row: &Row,
  (band, card): (Band, &Card),
  standing: Standing,
  measured: &Measured<'_>,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  match &row.headline {
    Some(headline) => match headline.alignment {
      crate::page::Alignment::Leading => headline_shapes(headline, row, band, card, wearing),
      crate::page::Alignment::Trailing => trailing_headline_shapes(headline, band, card, wearing),
    },
    None => row_shapes(row, (band, card), standing, measured, wearing),
  }
}

fn headline_shapes(
  headline: &crate::page::Headline,
  row: &Row,
  band: Band,
  card: &Card,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  let Ok(looked) = looked_at(&row.picture);
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(wide) = width(right.within_limits_subtract(left));
  let Ok(tall) = width(band.height.within_limits_subtract(BETWEEN_ROWS));
  let within = console_core_shapes::Panel {
    at: Point {
      x: left,
      y: band
        .top
        .within_limits_add(BETWEEN_ROWS.within_limits_divide(2)),
    },
    size: Size {
      width: wide,
      height: tall,
    },
    round: Round(ROW_ROUND),
    fill: wearing.ground,
    edge: Edge::None,
  };
  let mut shapes = vec![Shape::Panel(within)];
  let Ok(box_wide) = fitted::<u32, i32>(within.size.width);
  let Ok(box_tall) = fitted::<u32, i32>(within.size.height);
  let Ok(bounds) = within.bounds();
  let left_2 = bounds.x0.within_limits_add(INSIDE_A_ROW);
  let top = bounds.y0.within_limits_add(INSIDE_A_ROW);
  let bottom = bounds.y1.within_limits_subtract(INSIDE_A_ROW);

  let Ok(()) = headline_titles(headline, Point { x: left_2, y: top }, wearing, &mut shapes);
  let Ok(()) = headline_summary(
    headline,
    Point {
      x: left_2,
      y: bottom,
    },
    wearing,
    &mut shapes,
  );

  let moving = match looked {
    Some(path) => {
      let Ok(inset) = fitted::<u32, i32>(CARD_EDGE.within_limits_multiply(4));
      let wide_2 = box_wide.within_limits_multiply(9).within_limits_divide(20);
      let Ok(room_wide) = width(wide_2.within_limits_subtract(inset));
      let Ok(room_tall) = width(box_tall.within_limits_subtract(inset.within_limits_multiply(2)));
      let moving = Moving {
        of: path.to_path_buf(),
        inks: Inks {
          ground: wearing.night,
          words: wearing.text,
        },
        at: Point {
          x: bounds.x1.within_limits_subtract(wide_2),
          y: bounds.y0.within_limits_add(inset),
        },
        room: Size {
          width: room_wide,
          height: room_tall,
        },
      };
      let Ok(now) = crate::frames::snapshot(path, moving.room);

      match now {
        Some((pixels, caption)) => {
          let Ok(picture) = place_picture(&moving, pixels);
          let Ok(said) = said_over(&moving, &picture, &caption);

          shapes.push(Shape::Picture(picture));
          shapes.extend(said);
        }
        None => {}
      }

      Some(moving)
    }
    None => None,
  };

  Ok(Panelled {
    shapes,
    touching: Vec::new(),
    moving,
    scrollbar: None,
  })
}

fn headline_titles(
  headline: &crate::page::Headline,
  origin: Point<i32>,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Point { x: left_2, y: top } = origin;
  let Ok(title_face) = font(TextStyle::Title);
  let Ok((title, title_said)) = text_shape(
    &headline.title,
    Point { x: left_2, y: top },
    Weight::Bold,
    title_face,
    wearing.text,
  );
  let Ok(title_tall) = fitted::<u32, i32>(title_said.height);
  let Ok(subtitle_face) = font(TextStyle::Footnote);
  let Ok((subtitle, _)) = text_shape(
    &headline.subtitle,
    Point {
      x: left_2,
      y: top.within_limits_add(title_tall),
    },
    Weight::Plain,
    subtitle_face,
    wearing.soft,
  );

  shapes.push(title);
  shapes.push(subtitle);

  Ok(())
}

fn headline_summary(
  headline: &crate::page::Headline,
  base: Point<i32>,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Point {
    x: left_2,
    y: bottom,
  } = base;
  let big_face = Font {
    family: console_core_fonts::LETTERS.to_string(),
    height: BIG,
  };
  let Ok(big_said) = measured_in(&headline.big, Weight::Plain, &big_face);
  let Ok(big_tall) = fitted::<u32, i32>(big_said.height);
  let Ok(big_wide) = fitted::<u32, i32>(big_said.width);
  let big_top = bottom.within_limits_subtract(big_tall);
  let Ok((big, _)) = text_shape(
    &headline.big,
    Point {
      x: left_2,
      y: big_top,
    },
    Weight::Plain,
    big_face,
    wearing.text,
  );

  shapes.push(big);

  let beside = left_2
    .within_limits_add(big_wide)
    .within_limits_add(INSIDE_A_ROW.within_limits_multiply(2));
  headline_details(
    headline,
    beside,
    Band {
      top: big_top,
      height: big_tall,
    },
    wearing,
    shapes,
  )
}

fn headline_details(
  headline: &crate::page::Headline,
  beside: i32,
  band: Band,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Band {
    top: big_top,
    height: big_tall,
  } = band;
  let glyph_face = Font {
    family: console_core_fonts::ICONS.to_string(),
    height: BIG_GLYPH,
  };
  let glyph = match headline.icon {
    Some(icon) => icon.glyph()?,
    None => "",
  };
  let Ok(glyph_said) = measured_in(glyph, Weight::Plain, &glyph_face);
  let Ok(says_face) = font(TextStyle::Headline);
  let Ok(says_said) = measured_in(&headline.says, Weight::Bold, &says_face);
  let Ok(aside_face) = font(TextStyle::Callout);
  let Ok(aside_said) = measured_in(&headline.aside, Weight::Plain, &aside_face);
  let Ok(line_tall) = fitted::<u32, i32>(glyph_said.height.max(says_said.height));
  let Ok(aside_tall) = fitted::<u32, i32>(aside_said.height);
  let block = line_tall.within_limits_add(aside_tall);
  let block_top = big_top.within_limits_add(
    big_tall
      .within_limits_subtract(block)
      .within_limits_divide(2),
  );
  let Ok(glyph_wide) = fitted::<u32, i32>(BIG_GLYPH);
  let words = beside
    .within_limits_add(glyph_wide)
    .within_limits_add(strip::GAP.within_limits_multiply(3));
  let line = Band {
    top: block_top,
    height: line_tall,
  };
  let Ok(glyph_down) = middle(line, glyph_said);
  let Ok(says_down) = middle(line, says_said);
  let Ok((glyph_2, _)) = text_shape(
    glyph,
    Point {
      x: beside,
      y: glyph_down,
    },
    Weight::Plain,
    glyph_face,
    wearing.pink,
  );
  let Ok((says, _)) = text_shape(
    &headline.says,
    Point {
      x: words,
      y: says_down,
    },
    Weight::Bold,
    says_face,
    wearing.text,
  );
  let Ok((aside, _)) = text_shape(
    &headline.aside,
    Point {
      x: words,
      y: block_top.within_limits_add(line_tall),
    },
    Weight::Plain,
    aside_face,
    wearing.soft,
  );

  shapes.push(glyph_2);
  shapes.push(says);
  shapes.push(aside);

  Ok(())
}

fn trailing_headline_shapes(
  headline: &crate::page::Headline,
  band: Band,
  card: &Card,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(wide) = width(right.within_limits_subtract(left));
  let thin = CARD_EDGE.max(1);
  let rule_at = band
    .top
    .within_limits_add(band.height)
    .within_limits_subtract(INSIDE_A_ROW);
  let rule = console_core_shapes::Panel {
    at: Point {
      x: left,
      y: rule_at,
    },
    size: Size {
      width: wide,
      height: thin,
    },
    round: Round(0),
    fill: wearing.edge,
    edge: Edge::None,
  };
  let end = right.within_limits_subtract(strip::GAP);

  let Ok(title_face) = font(TextStyle::Title);
  let Ok(title_said) = measured_in(&headline.title, Weight::Plain, &title_face);
  let Ok(title_tall) = fitted::<u32, i32>(title_said.height);
  let room = rule_at
    .within_limits_subtract(band.top)
    .within_limits_subtract(INSIDE_A_ROW);
  let Ok(room_2) = width(room);
  let big_face = Font {
    family: console_core_fonts::LETTERS.to_string(),
    height: BIG.within_limits_multiply(3).min(room_2).max(1),
  };
  let Ok(big_said) = measured_in(&headline.big, Weight::Plain, &big_face);
  let Ok(big_tall) = fitted::<u32, i32>(big_said.height);
  let Ok(big_wide) = fitted::<u32, i32>(big_said.width);
  let big_top = rule_at
    .within_limits_subtract(INSIDE_A_ROW)
    .within_limits_subtract(big_tall);
  let Ok((big, _)) = text_shape(
    &headline.big,
    Point {
      x: end.within_limits_subtract(big_wide),
      y: big_top,
    },
    Weight::Plain,
    big_face,
    wearing.text,
  );
  let title_top = big_top
    .within_limits_add(big_tall)
    .within_limits_subtract(title_tall);
  let Ok((title, _)) = text_shape(
    &headline.title,
    Point {
      x: left.within_limits_add(strip::GAP),
      y: title_top,
    },
    Weight::Plain,
    title_face,
    wearing.soft,
  );

  Ok(Panelled {
    shapes: vec![title, big, Shape::Panel(rule)],
    touching: Vec::new(),
    moving: None,
    scrollbar: None,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bleeds {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy)]
struct ButtonStrip {
  band: Band,
  span: Span,
  standing: Standing,
  lit: Lit,
}

fn press_edge(
  stood: Highlight,
  style: crate::page::ButtonStyle,
  original: Edge,
  wearing: &Wearing,
) -> Result<Edge, Never> {
  use crate::page::ButtonStyle;

  let edge = match (stood, style) {
    (Highlight::Yes, ButtonStyle::Filled) => Edge::Of {
      wide: CARD_EDGE,
      color: wearing.night,
    },
    (Highlight::Yes, ButtonStyle::Gray | ButtonStyle::Tinted) | (Highlight::No, _) => original,
  };

  Ok(edge)
}

fn swatch_edge(
  stood: Highlight,
  active: crate::page::Active,
  wearing: &Wearing,
) -> Result<Edge, Never> {
  Ok(match (stood, active) {
    (Highlight::Yes, _) => Edge::Of {
      wide: SWATCH_EDGE.within_limits_multiply(2),
      color: wearing.pink,
    },
    (Highlight::No, crate::page::Active::Yes) => Edge::Of {
      wide: SWATCH_EDGE,
      color: wearing.text,
    },
    (Highlight::No, crate::page::Active::No) => Edge::None,
  })
}

struct PressLayout {
  each: i32,
  first: i32,
  gap: i32,
  corner: i32,
  top: i32,
  size: Size<u32>,
}

impl PressLayout {
  fn measure(strip: ButtonStrip, buttons: &crate::page::Across) -> Result<Self, Never> {
    let Ok(many) = fitted::<_, i32>(
      buttons
        .presses
        .iter()
        .reject(|press| press.placed != crate::page::Placed::Among)
        .count(),
    );
    let gap = strip::GAP.within_limits_multiply(2);
    let room = strip.span.to.within_limits_subtract(strip.span.from);
    let spacing = many
      .within_limits_subtract(1)
      .max(0)
      .within_limits_multiply(gap);

    let each = match buttons.presses.first().map(|press| press.face) {
      Some(crate::page::Face::Swatch(_)) => FINGER,
      Some(crate::page::Face::Glyph(_)) | None => PRESS_WIDE,
      Some(crate::page::Face::Written(_)) => {
        match room.within_limits_subtract(spacing).checked_div(many) {
          Some(shared) => shared.max(PRESS_WIDE),
          None => PRESS_WIDE,
        }
      }
    };
    let whole = many.within_limits_multiply(each).within_limits_add(spacing);
    let first = strip.span.from.within_limits_add(
      room
        .within_limits_subtract(whole)
        .max(0)
        .within_limits_divide(2),
    );
    let Ok(wide) = width(each);
    let Ok(tall) = width(strip.band.height.within_limits_subtract(gap));

    Ok(Self {
      each,
      first,
      gap,
      corner: strip.span.to.within_limits_subtract(each),
      top: strip.band.top.within_limits_add(strip::GAP),
      size: Size {
        width: wide,
        height: tall,
      },
    })
  }

  fn position(&self, placed: crate::page::Placed, step: &mut i32) -> Result<Point<i32>, Never> {
    let x = match placed {
      crate::page::Placed::Among => {
        let stride = self.each.within_limits_add(self.gap);
        let across = self
          .first
          .within_limits_add(step.within_limits_multiply(stride));
        *step = step.within_limits_add(1);

        across
      }
      crate::page::Placed::Frame => self.corner,
    };

    Ok(Point { x, y: self.top })
  }
}

fn press_shapes(
  strip_of: &crate::page::Across,
  measured_row: &MeasuredRow,
  strip: ButtonStrip,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(layout) = PressLayout::measure(strip, strip_of);
  let mut step = 0;

  for (at, press) in strip_of.presses.iter().enumerate() {
    let Ok(which) = fitted::<_, u32>(at);
    let Ok(position) = layout.position(press.placed, &mut step);
    let base = console_core_shapes::Panel {
      at: position,
      size: layout.size,
      round: Round(TAB_ROUND),
      fill: wearing.night,
      edge: Edge::None,
    };
    let stood = match (strip.lit, which == strip.standing.press) {
      (Lit::Row, true) => Highlight::Yes,
      (Lit::Row, false) | (Lit::Beside | Lit::No, _) => Highlight::No,
    };
    let Ok((panel, label)) = draw_press(
      base,
      press,
      measured_row.presses.get(at),
      (stood, strip.standing.opened),
      wearing,
    );
    shapes.push(Shape::Panel(panel));
    shapes.extend(label.map(Shape::Text));
    touching.push(HitRegion {
      lands: Lands::ButtonPress {
        row: strip.standing.at,
        which,
      },
      panel: match press.face {
        crate::page::Face::Swatch(_) => base,
        crate::page::Face::Glyph(_) | crate::page::Face::Written(_) => panel,
      },
    });
  }

  Ok((shapes, touching))
}

fn draw_press(
  base: console_core_shapes::Panel,
  press: &crate::page::ButtonPress,
  measurement: Option<&Size<u32>>,
  (stood, opened): (Highlight, Opened),
  wearing: &Wearing,
) -> Result<(console_core_shapes::Panel, Option<Text>), Never> {
  use crate::page::Face;

  let (label, typeface) = match press.face {
    Face::Swatch(color) => {
      let Ok(edge) = swatch_edge(stood, press.now, wearing);
      let swatch = console_core_shapes::Panel {
        fill: color,
        edge,
        ..base
      };
      return Ok((swatch, None));
    }
    Face::Written(says) => {
      let Ok(title) = font(TextStyle::Title);
      (says, title)
    }
    Face::Glyph(icon) => {
      let Ok(glyph) = press_glyph(icon, opened);
      let Ok(symbols) = glyphs();
      (glyph, symbols)
    }
  };
  let Ok((panel, ink)) = press_face(base, press, stood, wearing);
  let measured = match measurement {
    Some(size) => *size,
    None => NO_ROOM,
  };
  let Ok(words) = strip::centred((label, measured), &panel, Weight::Plain, typeface, ink);

  Ok((panel, Some(words)))
}

fn press_glyph(icon: crate::icons::Icon, opened: Opened) -> Result<&'static str, Never> {
  use crate::icons::Icon;

  match (icon, opened) {
    (Icon::FullScreen, Opened::Expanded) => Icon::LeaveFullScreen.glyph(),
    (other, Opened::Expanded | Opened::No) => other.glyph(),
  }
}

fn resting_press_colors(
  press: &crate::page::ButtonPress,
  wearing: &Wearing,
) -> Result<(Oklch, Oklch), Never> {
  use crate::page::{Active, ButtonStyle};

  match (press.now, press.style) {
    (_, ButtonStyle::Filled) => strip::Control::Primary.colors(wearing),
    (Active::Yes, ButtonStyle::Gray) => Ok((wearing.night, wearing.pink)),
    (Active::Yes, ButtonStyle::Tinted) => Ok((wearing.ground, wearing.pink)),
    (Active::No, ButtonStyle::Gray) => strip::Control::Ready.colors(wearing),
    (Active::No, ButtonStyle::Tinted) => Ok((wearing.ground, wearing.text)),
  }
}

fn press_face(
  panel: console_core_shapes::Panel,
  press: &crate::page::ButtonPress,
  stood: Highlight,
  wearing: &Wearing,
) -> Result<(console_core_shapes::Panel, Oklch), Never> {
  let Ok((fill, ink)) = match stood {
    Highlight::Yes => strip::Control::Focused.colors(wearing),
    Highlight::No => resting_press_colors(press, wearing),
  };
  let Ok(edge) = press_edge(stood, press.style, panel.edge, wearing);

  Ok((
    console_core_shapes::Panel {
      fill,
      edge,
      ..panel
    },
    ink,
  ))
}

fn bar_shapes(
  row: &Row,
  (line, inks): (Line, console_core_controls::Inks),
  track: Span,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let bar = match &row.picture {
    Picture::Bar(bar) => *bar,
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_) => return Ok((Vec::new(), Vec::new())),
  };

  let wide = track.to.within_limits_subtract(track.from);

  match wide {
    ..=0 => return Ok((Vec::new(), Vec::new())),
    1.. => {}
  }

  let Ok(slider) = bar.slider();
  let Ok(frame) = control_frame(
    Line {
      far: track.to,
      ..line
    },
    wide,
  );
  let Ok(shapes) = slider.shapes(frame, inks);

  let seek = row.seek.as_ref().map(|_| Lands::Seek {
    row: line.row,
    frame,
  });
  let Ok(touching) = seek_regions(seek, line, (track.from, wide), inks.track);
  Ok((shapes, touching))
}

fn seek_regions(
  seek: Option<Lands>,
  line: Line,
  (left, wide): (i32, i32),
  fill: Oklch,
) -> Result<Vec<HitRegion>, Never> {
  Ok(match seek {
    Some(lands) => {
      let Ok(tall) = width(line.height);
      let Ok(across) = width(wide);

      vec![HitRegion {
        lands,
        panel: console_core_shapes::Panel {
          at: Point {
            x: left,
            y: line.top,
          },
          size: Size {
            width: across,
            height: tall,
          },
          round: Round(0),
          fill,
          edge: Edge::None,
        },
      }]
    }
    None => Vec::new(),
  })
}

struct Inked<'a> {
  ink: Oklch,
  weight: Weight,
  wearing: &'a Wearing,
}

fn cell_shapes(
  row: &Row,
  measured_row: &MeasuredRow,
  band: Band,
  span: Span,
  inked: Inked<'_>,
) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();
  let Ok(many) = fitted::<_, i32>(row.cells.len());
  let each = match many {
    0 => return Ok(shapes),
    many_2 => span
      .to
      .within_limits_subtract(span.from)
      .within_limits_divide(many_2),
  };
  let Ok(wide) = width(each);
  let Ok(tall) = width(band.height);
  let Ok(face) = font(TextStyle::Body);
  let lit_wide = wide.min(tall);
  let Ok(lit_wide_i) = fitted::<u32, i32>(lit_wide);

  for (at, cell) in row.cells.iter().enumerate() {
    let Ok(step) = fitted::<_, i32>(at);
    let from = span
      .from
      .within_limits_add(step.within_limits_multiply(each));
    let said = measured_row.cells.get(at).map_or(NO_ROOM, |said| *said);

    match cell.icon {
      Some(icon) => {
        let Ok(glyph) = icon.glyph();
        let Ok(glyph_face) = glyphs();
        let Ok(glyph_said) = measured_in(glyph, Weight::Plain, &glyph_face);
        let Ok(glyph_wide) = fitted::<u32, i32>(glyph_face.height);
        let Ok(said_wide) = fitted::<u32, i32>(said.width);
        let gap = strip::GAP.within_limits_multiply(2);
        let whole = glyph_wide
          .within_limits_add(gap)
          .within_limits_add(said_wide);
        let start = from.within_limits_add(
          each
            .within_limits_subtract(whole)
            .max(0)
            .within_limits_divide(2),
        );
        let Ok(glyph_down) = middle(band, glyph_said);
        let Ok(said_down) = middle(band, said);
        let Ok((drawn_glyph, _)) = text_shape(
          glyph,
          Point {
            x: start,
            y: glyph_down,
          },
          Weight::Plain,
          glyph_face,
          inked.wearing.pink,
        );
        let Ok((drawn_said, _)) = text_shape(
          &cell.says,
          Point {
            x: start.within_limits_add(glyph_wide).within_limits_add(gap),
            y: said_down,
          },
          inked.weight,
          face.clone(),
          inked.ink,
        );

        shapes.push(drawn_glyph);
        shapes.push(drawn_said);

        continue;
      }
      None => {}
    }

    let within = console_core_shapes::Panel {
      at: Point {
        x: from.within_limits_add(
          each
            .within_limits_subtract(lit_wide_i)
            .within_limits_divide(2),
        ),
        y: band.top,
      },
      size: Size {
        width: lit_wide,
        height: tall,
      },
      round: Round(lit_wide.within_limits_divide(2)),
      fill: inked.wearing.pink,
      edge: Edge::None,
    };
    let Ok(ink) = cell_background(&mut shapes, within, cell.now, &inked);
    let Ok(words) = strip::centred((&cell.says, said), &within, inked.weight, face.clone(), ink);

    shapes.push(Shape::Text(words));
  }

  Ok(shapes)
}

fn cell_background(
  shapes: &mut Vec<Shape>,
  within: console_core_shapes::Panel,
  now: crate::page::Active,
  inked: &Inked<'_>,
) -> Result<Oklch, Never> {
  Ok(match now {
    crate::page::Active::Yes => {
      shapes.push(Shape::Panel(within));
      inked.wearing.night
    }
    crate::page::Active::No => inked.ink,
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Bars {
  Yes,
  No,
}

fn bars(row: &Row) -> Result<Bars, Never> {
  Ok(match &row.picture {
    Picture::Bar(_) => Bars::Yes,
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_) => Bars::No,
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Nudge<'a> {
  said: &'a str,
  measured: Size<u32>,
  step: i32,
}

fn nudge_shapes(
  (shapes, touching): (&mut Vec<Shape>, &mut Vec<HitRegion>),
  nudge: Nudge<'_>,
  (line, x): (Line, i32),
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(tall) = fitted::<i32, u32>(line.height);
  let (drawn, reached) = button(
    Button {
      at: Point { x, y: line.top },
      size: Size {
        width: FINGER.unsigned_abs(),
        height: tall,
      },
      said: nudge.said,
      measured: nudge.measured,
      lands: Lands::Nudge {
        row: line.row,
        step: nudge.step,
      },
      stood: Highlight::No,
    },
    wearing,
  )?;

  shapes.extend(drawn);
  touching.push(reached);

  Ok(())
}

fn level_said_shapes(
  shapes: &mut Vec<Shape>,
  row: &Row,
  measured_row: &MeasuredRow,
  line: Line,
) -> Result<i32, Never> {
  match row.aside.len() {
    0 => return Ok(line.far),
    1.. => {}
  }

  let Ok(aside_wide) = fitted::<u32, i32>(measured_row.aside.width);
  let Ok(kept) = fitted::<u32, i32>(measured_row.aside.width.max(LEVEL_SAID));
  let Ok(down) = middle(
    Band {
      top: line.top,
      height: line.height,
    },
    measured_row.aside,
  );

  let Ok(face_callout) = font(TextStyle::Callout);

  shapes.push(Shape::Text(Text {
    at: Point {
      x: line.far.within_limits_subtract(aside_wide),
      y: down,
    },
    width: measured_row.aside.width.within_limits_add(2),
    said: row.aside.clone(),
    weight: Weight::Plain,
    font: face_callout,
    ink: line.ink,
  }));

  Ok(
    line
      .far
      .within_limits_subtract(kept)
      .within_limits_subtract(strip::GAP.within_limits_multiply(2)),
  )
}

fn level_shapes(
  row: &Row,
  measured_row: &MeasuredRow,
  line: Line,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok((less, more)) = crate::page::ends_of(row);
  let Ok(bars) = bars(row);
  let Ok(right) = match bars {
    Bars::Yes => level_said_shapes(&mut shapes, row, measured_row, line),
    Bars::No => Ok(line.far),
  };
  let increase = Nudge {
    said: more,
    measured: measured_row.more,
    step: 1,
  };
  let Ok(after_more) = increase.draw(
    (&mut shapes, &mut touching),
    Line { far: right, ..line },
    wearing,
  );

  match bars {
    Bars::Yes => Ok((shapes, touching, after_more)),
    Bars::No => {
      let Ok(before) = level_said_shapes(
        &mut shapes,
        row,
        measured_row,
        Line {
          far: after_more,
          ..line
        },
      );
      let decrease = Nudge {
        said: less,
        measured: measured_row.less,
        step: -1,
      };
      let Ok(far) = decrease.draw(
        (&mut shapes, &mut touching),
        Line {
          far: before,
          ..line
        },
        wearing,
      );
      Ok((shapes, touching, far))
    }
  }
}

impl Nudge<'_> {
  fn draw(
    self,
    output: (&mut Vec<Shape>, &mut Vec<HitRegion>),
    line: Line,
    wearing: &Wearing,
  ) -> Result<i32, Never> {
    match self.said {
      "" => return Ok(line.far),
      _ => {}
    }

    let left = line.far.within_limits_subtract(FINGER);
    let Ok(()) = nudge_shapes(output, self, (line, left), wearing);
    let gaps = match self.step {
      ..=0 => 3,
      1.. => 2,
    };
    Ok(left.within_limits_subtract(strip::GAP.within_limits_multiply(gaps)))
  }
}

fn control_frame(line: Line, wide: i32) -> Result<Rectangle<i32>, Never> {
  let top = line.top.within_limits_add(
    line
      .height
      .within_limits_subtract(CONTROL_TALL)
      .within_limits_divide(2),
  );

  Ok(Rectangle {
    origin: Point {
      x: line.far.within_limits_subtract(wide),
      y: top,
    },
    size: Size {
      width: wide,
      height: CONTROL_TALL,
    },
  })
}

fn switch_shapes(
  switch: Switch,
  line: Line,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let Ok(tall) = width(CONTROL_TALL);
  let Ok(sized) = Switch::sized(tall);
  let Ok(wide) = fitted::<u32, i32>(sized.width);
  let Ok(frame) = control_frame(line, wide);
  let Ok(inks) = console_core_controls::Inks::worn(wearing);
  let Ok(shapes) = switch.shapes(frame, inks);

  Ok((
    shapes,
    Vec::new(),
    frame
      .origin
      .x
      .within_limits_subtract(strip::GAP.within_limits_multiply(4)),
  ))
}

fn slider_shapes(
  slider: Slider,
  (row, measured_row): (&Row, &MeasuredRow),
  (line, words_x): (Line, i32),
  (lit, wearing): (Lit, &Wearing),
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let mut shapes = Vec::new();
  let Ok(far) = level_said_shapes(&mut shapes, row, measured_row, line);
  let Ok(says_wide) = fitted::<u32, i32>(measured_row.says.width);
  let from = words_x
    .within_limits_add(says_wide)
    .within_limits_add(strip::GAP.within_limits_multiply(3));
  let wide = far.within_limits_subtract(from).clamp(0, SLIDER_MOST);
  let Ok(frame) = control_frame(Line { far, ..line }, wide);
  let Ok(worn) = console_core_controls::Inks::worn(wearing);

  let inks = match lit {
    Lit::Row => console_core_controls::Inks {
      knob: wearing.night,
      ..worn
    },
    Lit::Beside | Lit::No => worn,
  };

  let Ok(drawn) = slider.shapes(frame, inks);
  let Ok(across) = width(wide);
  let Ok(tall) = width(line.height);
  let reached = HitRegion {
    lands: Lands::Slider {
      row: line.row,
      frame,
    },
    panel: console_core_shapes::Panel {
      at: Point {
        x: frame.origin.x,
        y: line.top,
      },
      size: Size {
        width: across,
        height: tall,
      },
      round: Round(0),
      fill: wearing.panel,
      edge: Edge::None,
    },
  };

  shapes.extend(drawn);

  Ok((
    shapes,
    vec![reached],
    frame
      .origin
      .x
      .within_limits_subtract(strip::GAP.within_limits_multiply(3)),
  ))
}

fn choices_of(choices: &Choices) -> Result<Vec<Choice<'_>>, Never> {
  let Ok(face) = font(TextStyle::Body);

  Ok(
    choices
      .said
      .iter()
      .map(|said| {
        let Ok(measured) = measured_in(said, Weight::Plain, &face);

        Choice {
          said,
          wide: measured.width,
        }
      })
      .collect(),
  )
}

fn picker_frame(picker: &Picker<'_>, (line, from): (Line, i32)) -> Result<Rectangle<i32>, Never> {
  let Ok(tall) = width(CONTROL_TALL);
  let Ok(wanted) = picker.segmented_wide(tall);
  let Ok(wanted_2) = fitted::<u32, i32>(wanted);
  let room = line.far.within_limits_subtract(from).max(0);

  let wide = match ::core::cmp::Ord::cmp(
    &::core::convert::identity(wanted_2),
    &::core::convert::identity(room),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => wanted_2,
    ::core::cmp::Ordering::Greater => room.min(PICKER_MOST),
  };

  control_frame(line, wide)
}

fn picker_shapes(
  row: &Row,
  measured_row: &MeasuredRow,
  (line, words_x): (Line, i32),
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let choices = match &row.choices {
    Some(choices) => choices,
    None => return Ok((Vec::new(), Vec::new(), line.far)),
  };

  let Ok(measured) = choices_of(choices);
  let picker = Picker {
    choices: &measured,
    chosen: choices.chosen,
  };
  let Ok(says_wide) = fitted::<u32, i32>(measured_row.says.width);
  let from = words_x
    .within_limits_add(says_wide)
    .within_limits_add(strip::GAP.within_limits_multiply(3));
  let Ok(frame) = picker_frame(&picker, (line, from));
  let Ok(face) = font(TextStyle::Body);
  let lettering = Lettering {
    font: face,
    weight: Weight::Plain,
    tall: measured_row.says.height,
  };
  let Ok(inks) = console_core_controls::Inks::worn(wearing);
  let Ok(shapes) = picker.shapes(frame, inks, &lettering);
  let Ok(across) = width(frame.size.width);
  let Ok(tall) = width(line.height);
  let reached = HitRegion {
    lands: Lands::Picker {
      row: line.row,
      frame,
    },
    panel: console_core_shapes::Panel {
      at: Point {
        x: frame.origin.x,
        y: line.top,
      },
      size: Size {
        width: across,
        height: tall,
      },
      round: Round(0),
      fill: wearing.panel,
      edge: Edge::None,
    },
  };

  Ok((
    shapes,
    vec![reached],
    frame
      .origin
      .x
      .within_limits_subtract(strip::GAP.within_limits_multiply(3)),
  ))
}

fn aside_shapes(
  row: &Row,
  measured_row: &MeasuredRow,
  line: Line,
  available: u32,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  match row.aside.len() {
    0 => return Ok((Vec::new(), Vec::new(), line.far)),
    1.. => {}
  }

  let Ok(face_callout) = font(TextStyle::Callout);
  let run = Run {
    said: &row.aside,
    weight: Weight::Plain,
    width: available,
  };
  let Ok(label) = row_label(run, measured_row.aside, &face_callout);
  let (said, measured) = match label {
    Some(visible) => visible,
    None => return Ok((Vec::new(), Vec::new(), line.far)),
  };
  let Ok(wide_i) = fitted::<u32, i32>(measured.width);
  let Ok(down) = middle(
    Band {
      top: line.top,
      height: line.height,
    },
    measured,
  );

  let text = Shape::Text(Text {
    at: Point {
      x: line.far.within_limits_subtract(wide_i),
      y: down,
    },
    width: measured.width.within_limits_add(2),
    said,
    weight: Weight::Plain,
    font: face_callout,
    ink: line.ink,
  });

  Ok((
    vec![text],
    Vec::new(),
    line
      .far
      .within_limits_subtract(wide_i)
      .within_limits_subtract(strip::GAP.within_limits_multiply(4)),
  ))
}

fn label_size(said: &str, weight: Weight, face: &Font) -> Result<Size<u32>, Never> {
  console_draw_painting::measure_text(
    Run {
      said,
      weight,
      width: u32::MAX,
    },
    face,
  )
}

fn row_label(
  run: Run<'_>,
  natural: Size<u32>,
  face: &Font,
) -> Result<Option<(String, Size<u32>)>, Never> {
  match (natural.width <= run.width, run.said.contains(['\n', '\r'])) {
    (true, false) => return Ok(Some((run.said.to_owned(), natural))),
    (false, _) | (true, true) => {}
  }

  let ellipsis = console_draw_painting::CUT.to_string();
  let Ok(measured_ellipsis) = label_size(&ellipsis, run.weight, face);

  match run.width.cmp(&measured_ellipsis.width) {
    std::cmp::Ordering::Less => return Ok(None),
    std::cmp::Ordering::Equal => return Ok(Some((ellipsis, measured_ellipsis))),
    std::cmp::Ordering::Greater => {}
  }

  truncated_label(run, face, (ellipsis, measured_ellipsis))
}

#[doc = "Reserve room for the ellipsis before the shaper chooses the line break."]
fn truncated_label(
  run: Run<'_>,
  face: &Font,
  (ellipsis, measured_ellipsis): (String, Size<u32>),
) -> Result<Option<(String, Size<u32>)>, Never> {
  let Ok(lines) = console_draw_painting::wrapped(
    Run {
      width: run.width.within_limits_subtract(measured_ellipsis.width),
      ..run
    },
    face,
  );
  let first = match lines.first() {
    Some(line) => line,
    None => return Ok(Some((ellipsis, measured_ellipsis))),
  };
  let shortened = format!("{first}{ellipsis}");
  let Ok(measured) = label_size(&shortened, run.weight, face);

  Ok(match measured.width.cmp(&run.width) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => Some((shortened, measured)),
    std::cmp::Ordering::Greater => Some((ellipsis, measured_ellipsis)),
  })
}

fn measured_line(state: &State) -> Result<crate::field::Editing, Never> {
  let Ok(mode) = driving(state);

  match mode {
    Driving::Panel | Driving::Sure => return Ok(crate::field::Editing::Inactive),
    Driving::Question | Driving::Search => {}
  }

  let Ok((said, before, _)) = in_the_line(state);
  let Ok(measured) = crate::field::measure(&before);
  let field = state
    .asking
    .as_ref()
    .map_or(&state.typed, |prompt| &prompt.typed);
  let Ok(selection) = field.selection();

  match (state.preedit.as_ref(), selection) {
    (None, Some(range)) => {
      let Ok(start) = console_input_text::between(&said, 0..range.start);
      let Ok(end) = console_input_text::between(&said, 0..range.end);
      let Ok(from) = crate::field::measure(start);
      let Ok(through) = crate::field::measure(end);
      return Ok(crate::field::Editing::Range {
        caret: measured.width,
        start: from.width,
        end: through.width,
      });
    }
    _ => {}
  }

  measured_line_preedit(state, measured)
}

fn measured_line_preedit(
  state: &State,
  measured: Size<u32>,
) -> Result<crate::field::Editing, Never> {
  let (caret, preedit) = match state.preedit.as_ref() {
    Some(preedit) => {
      let Ok(underline) = preedit_underline(state, preedit);
      let visibility =
        (preedit.cursor_begin.max(preedit.cursor_end) >= 0).then_some(measured.width);
      (visibility, Some(underline))
    }
    None => (Some(measured.width), None),
  };
  Ok(crate::field::Editing::Active { caret, preedit })
}

fn line_area(at: Point<i32>, wide: u32) -> Result<crate::canvas::Area, Never> {
  let Ok(width) = fitted::<u32, i32>(wide);
  Ok(crate::canvas::Area {
    origin: at,
    size: Size {
      width,
      height: crate::field::HEIGHT,
    },
  })
}

fn search_line(card: &Card, opened: Opened) -> Result<(Point<i32>, u32), Never> {
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(wide) = width(right.within_limits_subtract(left));
  let top = match opened {
    Opened::Expanded => card.y.within_limits_subtract(fitting::ROW),
    Opened::No => card
      .y
      .within_limits_add(fitting::STRIP)
      .within_limits_add(OVER_ROWS),
  };

  Ok((
    Point {
      x: left,
      y: top.within_limits_add(BETWEEN_ROWS.within_limits_divide(2)),
    },
    wide,
  ))
}

fn line_shapes(
  state: &State,
  typed: crate::field::Editing,
  at: Point<i32>,
  wide: u32,
  wearing: &Wearing,
) -> Result<Vec<Shape>, Never> {
  let Ok((said, _, filled)) = in_the_line(state);
  let content = match filled {
    Filled::Typed => crate::field::Content::Value(&said),
    Filled::Empty => crate::field::Content::Placeholder(&said),
  };
  let Ok(area) = line_area(at, wide);
  let mut shapes = Vec::new();
  let Ok(_cursor) = crate::field::Field {
    area,
    trailing: 0,
    shortcut: crate::field::FocusShortcut::Slash,
    content,
    editing: typed,
  }
  .paint(&mut shapes, wearing);
  Ok(shapes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Card {
  pub x: i32,
  pub y: i32,
  pub width: i32,
  pub height: i32,
}

impl Card {
  fn bounds(&self) -> Result<Bounds<i32>, Never> {
    Rectangle {
      origin: Point {
        x: self.x,
        y: self.y,
      },
      size: Size {
        width: self.width,
        height: self.height,
      },
    }
    .bounds()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leaving {
  Standing,
  No,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowPresentation {
  Rows,
  Loading,
}

#[derive(Clone, Copy)]
enum PanelKeys {
  Navigating(Navigation),
  Typing,
}

impl PanelKeys {
  fn navigation(self) -> Result<Navigation, Never> {
    Ok(match self {
      Self::Navigating(pending) => pending,
      Self::Typing => Navigation::Ready,
    })
  }
}

pub(crate) struct State {
  rows: Vec<Row>,
  task_rows: tasks::TaskRows,
  row_layout: LayoutCache,
  model: CardModel,
  row_presentation: RowPresentation,
  keys: PanelKeys,
  shortcuts: Option<crate::keys::panel::Keys>,
  wheel: scrolling::Position,
  scrollbar_drag: crate::ui::list::scrollbar::Drag,
  clipboard: clipboard::Clipboard,
  edit_menu: menu::Menu,
  selection: gesture::Gesture,
}

#[derive(Clone, Copy)]
enum Reveal {
  Focus,
  Scrolled,
}

#[derive(Clone, Copy, Default)]
struct PageViewport {
  at: Option<u32>,
  scroll: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchFocus {
  Input,
  Rows,
}

impl State {
  fn editor(
    &mut self,
    act: impl FnOnce(Editor<'_>, &mut clipboard::Clipboard) -> Result<Typed, Never>,
  ) -> Result<Dirty, Never> {
    let Ok(mode) = driving(self);
    let editor = match (mode, self.model.asking.as_mut()) {
      (Driving::Search, _) => Editor::Field(&mut self.model.typed),
      (Driving::Question, Some(prompt)) => match prompt.secret {
        Secret::No => Editor::Field(&mut prompt.typed),
        Secret::Hidden | Secret::Shown => Editor::Password(&mut prompt.typed),
      },
      _ => return Ok(Dirty::No),
    };
    let Ok(typed) = act(editor, &mut self.clipboard);

    self.editor_with_typed(mode, typed)
  }

  fn editor_with_typed(&mut self, mode: Driving, typed: Typed) -> Result<Dirty, Never> {
    Ok(match (typed, mode) {
      (Typed::Edited, Driving::Search) => {
        let Ok(()) = narrowed(&mut self.model, &self.rows);
        Dirty::Yes
      }
      (Typed::Edited | Typed::Moved, _) => Dirty::Yes,
      (Typed::None, _) => Dirty::No,
    })
  }

  fn cancel_navigation(&mut self) -> Result<(), Never> {
    let Ok(pending) = self.keys.navigation();
    let Ok(turn) = NavigationKeys::handle(pending, NavigationInput::Cancel);
    self.keys = PanelKeys::Navigating(turn.state);
    Ok(())
  }

  fn layout(&self) -> Result<&RowLayout, Never> {
    self.row_layout.layout()
  }

  fn measure_rows(&mut self, card: &Card, marks: MeasuredMarks) -> Result<(), Never> {
    self.row_layout.measure(&self.rows, card, marks)
  }

  fn install_rows(&mut self, rows: Vec<Row>) -> Result<(), Never> {
    let Ok(()) = self.task_rows.track(&rows);
    self.rows = rows;
    self.row_layout = LayoutCache::Unmeasured;
    let Ok(_installed) = self.refresh_task_rows();

    Ok(())
  }

  fn refresh_task_rows(&mut self) -> Result<Dirty, Never> {
    use console_core_effect::portable::Effect;
    let Ok(changes) = self
      .task_rows
      .update(&mut self.rows)
      .run(&mut &self.model.tasks);

    Ok(match changes {
      tasks::RowChanges::Unchanged => Dirty::No,
      tasks::RowChanges::Paint => Dirty::Yes,
      tasks::RowChanges::Layout => {
        self.row_layout = LayoutCache::Unmeasured;
        Dirty::Yes
      }
    })
  }

  fn reveal_focus(&mut self) -> Result<(), Never> {
    self.reveal = Reveal::Focus;
    self.wheel = scrolling::Position::default();
    Ok(())
  }

  fn visible_scroll(&self, viewport: Viewport) -> Result<i32, Never> {
    let Ok(layout) = self.layout();

    match (self.reveal, self.at) {
      (Reveal::Scrolled, _) | (Reveal::Focus, None) => {
        let Ok(count) = fitted::<_, u64>(self.rows.len());
        clamped_scroll(layout, viewport, count)
      }
      (Reveal::Focus, Some(_)) => scrolled(self.at, viewport, layout),
    }
  }
}

pub(crate) struct CardModel {
  pages: Vec<Page>,
  page_viewports: Vec<PageViewport>,
  leaving: Leaving,
  here: u32,
  at: Option<u32>,
  opened: Opened,
  from_tab: u32,
  scroll: i32,
  reveal: Reveal,
  search_focus: SearchFocus,
  typed: TextField,
  preedit: Option<Composition>,
  prompt_identity: u32,
  beside: Beside,
  asking: Option<Prompt>,
  sure: Option<Sure>,
  pressing: Option<(u32, u32)>,
  zoom: Option<(std::path::PathBuf, crate::zoom::Zoom)>,
  shown: Option<Moving>,
  selected: Vec<String>,
  framing: Framing,
  tasks: Actor<Tasks>,
  after_close: Option<AfterClose>,
  adjustment: Option<HeldLevel>,
}

enum AfterClose {
  Command(Vec<String>),
  Work(crate::page::Handoff),
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  allow(
    explicit081_no_shared_ownership,
    reason = "the page keeps its handler for a future opening while the close effect owns a separate callback to run after this surface is gone"
  )
)]
fn after_close(work: &crate::page::Handoff) -> Result<AfterClose, Never> {
  Ok(AfterClose::Work(work.clone()))
}

impl AfterClose {
  fn run(self) -> Result<(), Never> {
    match self {
      Self::Command(arguments) => {
        crate::running::pressed(crate::running::left_running(&arguments))
      }
      Self::Work(work) => work(),
    }
  }
}

enum RowActivation {
  Outcome(ActionOutcome),
  Handoff(AfterClose),
}

impl CardModel {
  fn dismiss<Dependency>(
    &mut self,
    dependency: &mut Dependency,
    hide: impl FnOnce(&mut Dependency) -> Result<(), Never>,
  ) -> Result<Option<AfterClose>, Never> {
    let Ok(()) = hide(dependency);

    Ok(self.after_close.take())
  }

  fn search(&self) -> Result<Option<&crate::page::Sought>, Never> {
    let Ok(page) = nth(&self.pages, self.here);
    Ok(page.and_then(|current| current.sought.as_ref()))
  }

  fn focus_search(&mut self, focus: SearchFocus) -> Result<(), Never> {
    self.search_focus = focus;
    self.preedit = None;
    Ok(())
  }
}

impl std::ops::Deref for State {
  type Target = CardModel;

  fn deref(&self) -> &Self::Target {
    &self.model
  }
}

impl std::ops::DerefMut for State {
  fn deref_mut(&mut self) -> &mut Self::Target {
    &mut self.model
  }
}

fn still_of(picture: &Picture) -> Result<Option<&Path>, Never> {
  Ok(match picture {
    Picture::Showing(Some(path)) => Some(path.as_path()),
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(None)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => None,
  })
}

fn zoom_on(state: &CardModel, row: &Row) -> Result<crate::zoom::Zoom, Never> {
  let Ok(still) = still_of(&row.picture);

  Ok(match (still, &state.zoom) {
    (Some(still_2), Some((on, zoom))) => {
      match ::core::cmp::Ord::cmp(
        &::core::convert::identity(still_2),
        &::core::convert::identity(on.as_path()),
      ) {
        ::core::cmp::Ordering::Equal => *zoom,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          crate::zoom::Zoom::default()
        }
      }
    }
    (Some(_) | None, _) => crate::zoom::Zoom::default(),
  })
}

fn zoomed_to(
  state: &mut CardModel,
  rows: &[Row],
  zooming: impl Fn(crate::zoom::Zoom) -> crate::zoom::Zoom,
) -> Result<(), Never> {
  let found = rows.iter().find_map(|row| {
    let Ok(still) = still_of(&row.picture);

    still.map(|still_2| (still_2.to_path_buf(), row))
  });

  let (still, row) = match found {
    Some(found_2) => found_2,
    None => return Ok(()),
  };

  let Ok(was) = zoom_on(state, row);

  state.zoom = Some((still, zooming(was)));

  Ok(())
}

fn panning(
  state: &State,
  moving: Option<&Moving>,
  hit: Point<i32>,
) -> Result<Option<(std::path::PathBuf, crate::zoom::Zoom, Size<u32>)>, Never> {
  Ok(moving.and_then(|moving_3| {
    let Ok(room) = Rectangle::from_pixels(moving_3.at, moving_3.room);
    let Ok(inside) = room.contains(hit);

    match (inside, &state.zoom) {
      (Containment::Inside, Some((still, zoom))) => {
        match (still == &moving_3.of, zoom.zoomed()) {
          (true, Ok(crate::zoom::Zoomed::ZoomedIn)) => {
            Some((still.clone(), *zoom, moving_3.room))
          }
          (true, Ok(crate::zoom::Zoomed::Whole)) | (false, _) => None,
        }
      }
      (Containment::Inside, None) | (Containment::Outside, _) => None,
    }
  }))
}

fn pressed(state: &CardModel, at: u32, row: &Row) -> Result<u32, Never> {
  let across = match &row.buttons {
    Some(across) => across,
    None => return Ok(0),
  };
  pressed_with_across(state, at, across)
}

fn pressed_with_across(
  state: &CardModel,
  at: u32,
  across: &crate::page::Across,
) -> Result<u32, Never> {
  let Ok(last) = fitted::<_, u32>(across.presses.len().within_limits_subtract(1));

  Ok(match state.pressing {
    Some((on, which)) => match ::core::cmp::Ord::cmp(
      &::core::convert::identity(on),
      &::core::convert::identity(at),
    ) {
      ::core::cmp::Ordering::Equal => which.min(last),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => across.at.min(last),
    },
    None => across.at.min(last),
  })
}

fn drawn_in(panelled: &Panelled, at: u32) -> Result<Vec<String>, Never> {
  let band = panelled
    .touching
    .iter()
    .find(|touching| touching.lands == Lands::Row(at));

  let band_3 = match band {
    Some(band_2) => band_2.panel,
    None => return Ok(Vec::new()),
  };

  let Ok(bounds) = band_3.bounds();

  Ok(
    panelled
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        Shape::Text(text) => Some(text),
        Shape::Panel(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Line(_)
        | Shape::Clip(_) => None,
      })
      .reject(|text| !(bounds.y0..bounds.y1).contains(&text.at.y))
      .map(|text| text.said.clone())
      .collect(),
  )
}

pub(crate) fn what_it_drew(
  state: &State,
  panelled: &Panelled,
  rows: &[Row],
  room: (i32, i32),
) -> Result<description::Description, Never> {
  let Ok((card, on_rows)) = described_spots(panelled);
  let Ok(lines) = described_rows(state, panelled, rows, on_rows);
  let Ok(whose) = crate::whose::name();
  let Ok(page) = nth(&state.pages, state.here);

  Ok(description::Description {
    panel: whose,
    tab: match page {
      Some(page_2) => page_2.title.clone(),
      None => String::new(),
    },
    out: match state.opened {
      Opened::Expanded => description::Output::Yes,
      Opened::No => description::Output::No,
    },
    room,
    spots: card,
    lines,
    presses: 0,
    keyboard: KeyboardFocus::Elsewhere,
  })
}

type RowSpots = BTreeMap<u32, Vec<description::Spot>>;

fn described_spots(panelled: &Panelled) -> Result<(Vec<description::Spot>, RowSpots), Never> {
  let mut card: Vec<description::Spot> = Vec::new();
  let mut on_rows: RowSpots = BTreeMap::new();

  for touching in &panelled.touching {
    let Ok((name, whose)) = touching.lands.label_and_owner();
    let Ok(across) = fitted::<u32, i32>(touching.panel.size.width);
    let Ok(down) = fitted::<u32, i32>(touching.panel.size.height);

    let spot = description::Spot {
      name: name.to_string(),
      at: (touching.panel.at.x, touching.panel.at.y),
      big: (across, down),
      scrolls: match whose {
        Owner::Card => description::Scrolls::No,
        Owner::Row(_) => description::Scrolls::Yes,
      },
    };

    match whose {
      Owner::Card => card.push(spot),
      Owner::Row(at) => on_rows.entry(at).or_default().push(spot),
    }
  }

  Ok((card, on_rows))
}

fn described_rows(
  state: &State,
  panelled: &Panelled,
  rows: &[Row],
  on_rows: RowSpots,
) -> Result<Vec<description::Line>, Never> {
  let mut lines = Vec::new();

  for (at, spots) in on_rows {
    let Ok(found) = nth(rows, at);

    let row = match found {
      Some(row) => row,
      None => continue,
    };
    let Ok(line) = described_row(state, panelled, row, at, spots);
    lines.push(line);
  }

  Ok(lines)
}

fn row_flags(row: &Row) -> Result<(description::Bare, description::Heading), Never> {
  let Ok(bare) = crate::page::bare(row);
  let Ok(heading) = row.heading();
  let label = match bare {
    Bare::Yes => description::Bare::Yes,
    Bare::No => description::Bare::No,
  };
  let title = match heading {
    Heading::Yes => description::Heading::Yes,
    Heading::No => description::Heading::No,
  };
  Ok((label, title))
}

fn row_offers(row: &Row) -> Result<description::Offers, Never> {
  let Ok(wears) = crate::page::wears(row);
  Ok(match wears {
    Wears::WhatElse => description::Offers::Yes,
    Wears::None => description::Offers::No,
  })
}

fn described_row(
  state: &State,
  panelled: &Panelled,
  row: &Row,
  at: u32,
  spots: Vec<description::Spot>,
) -> Result<description::Line, Never> {
  let Ok((bare, heading)) = row_flags(row);
  let Ok(offers) = row_offers(row);
  let Ok(drew) = drawn_in(panelled, at);
  let Ok(highlight) = row_highlight(state, row, at);

  Ok(description::Line {
    at,
    says: row.says.clone(),
    aside: row.aside.clone(),
    offers,
    bare,
    heading,
    standing: match (highlight, state.beside) {
      (Highlight::Yes, Beside::Yes) => description::Standing::Beside,
      (Highlight::Yes, Beside::No) => description::Standing::On,
      (Highlight::No, _) => description::Standing::No,
    },
    spots,
    cells: row.cells.iter().map(|cell| cell.says.clone()).collect(),
    drew,
  })
}

pub(crate) fn shapes(
  state: &State,
  card: &Card,
  fits: u32,
  measured: &Measured,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(card_wide_u) = fitted::<i32, u32>(card.width);
  let Ok(card_tall_u) = fitted::<i32, u32>(card.height);
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(inside_wide) = width(right.within_limits_subtract(left));

  let (round, fill, edge) = {
    let Ok(resolved) = shapes_wearing(state, wearing);
    resolved
  };

  shapes.push(Shape::Panel(console_core_shapes::Panel {
    at: Point {
      x: card.x,
      y: card.y,
    },
    size: Size {
      width: card_wide_u,
      height: card_tall_u,
    },
    round,
    fill,
    edge,
  }));

  let Ok(many) = fitted(state.pages.len());
  let Ok(run) = strip::visible_range(strip::Tabs {
    many,
    here: state.here,
    from: state.from_tab,
    fits,
  });
  let window = TabWindow {
    from: run.start,
    fits,
  };
  let Ok((header_shapes, header_touching)) = header(state, window, measured, card, wearing);

  touching.extend(header_touching);

  let over_the_rows = match state.opened {
    Opened::Expanded => header_shapes,
    Opened::No => {
      shapes.extend(header_shapes);

      Vec::new()
    }
  };

  let mut output = Panelled {
    shapes,
    touching,
    moving: None,
    scrollbar: None,
  };
  let Ok(dialog) = modal_shapes(state, measured, card, wearing);

  match dialog {
    Some((question, actions)) => {
      output.shapes.extend(question);
      output.touching.retain(|target| target.lands == Lands::Back);
      output.touching.extend(actions);
      return Ok(output);
    }
    None => {}
  }

  let view = PageDrawing {
    state,
    card,
    measured,
    wearing,
    left,
    width: inside_wide,
    card_width: card_wide_u,
  };
  let Ok(()) = view.draw(&mut output);

  let _a_nested_view_keeps_its_measurements = measured
    .rows
    .try_borrow_mut()
    .map(|mut cache| cache.retain(|_, entry| std::mem::take(&mut entry.used)));

  output.shapes.push(Shape::Clip(Clip::Lifted));
  output.shapes.extend(over_the_rows);
  let Ok(scrollbar) = list_scrollbar(state, card, &mut output.shapes, wearing);
  output.scrollbar = scrollbar;
  Ok(output)
}

fn modal_shapes(
  state: &State,
  measured: &Measured,
  card: &Card,
  wearing: &Wearing,
) -> Result<Option<(Vec<Shape>, Vec<HitRegion>)>, Never> {
  match (&state.asking, &state.sure) {
    (Some(asking), _) => question_shapes(asking, state, measured, card, wearing).map(Some),
    (None, Some(sure)) => sure_shapes(sure, measured, card, wearing).map(Some),
    (None, None) => Ok(None),
  }
}

struct PageDrawing<'a> {
  state: &'a State,
  card: &'a Card,
  measured: &'a Measured<'a>,
  wearing: &'a Wearing,
  left: i32,
  width: u32,
  card_width: u32,
}

impl PageDrawing<'_> {
  fn draw(&self, output: &mut Panelled) -> Result<(), Never> {
    let state = self.state;
    let card = self.card;
    let Ok(found) = nth(&state.pages, state.here);
    let page = match found {
      Some(page) => page,
      None => return Ok(()),
    };
    let Ok(rows_start) = shapes_on_page(state, card, fitting::STRIP, page);
    let Ok(()) = self.search(page, output);
    let rows = &state.rows;
    let shapes = &mut output.shapes;
    let left = self.left;
    let inside_wide = self.width;
    let card_wide_u = self.card_width;
    let wearing = self.wearing;
    let Ok(layout) = state.layout();
    let Ok(breath) = shapes_for_page(state);
    let Ok(card_bounds) = card.bounds();
    let card_bottom = card_bounds.y1;
    let bottom = card_bottom.within_limits_subtract(breath);
    let Ok(stage) = stage(rows, bottom.within_limits_subtract(rows_start), layout);
    let Ok(list_tall) = fitted::<i32, u32>(card_bottom.within_limits_subtract(rows_start));

    shapes.push(Shape::Clip(Clip::To {
      at: Point {
        x: card.x,
        y: rows_start,
      },
      size: Size {
        width: card_wide_u,
        height: list_tall,
      },
    }));

    match state.row_presentation {
      RowPresentation::Loading => {
        let Ok(face) = font(TextStyle::Body);
        shapes.push(Shape::Text(Text {
          at: Point {
            x: left,
            y: rows_start.within_limits_add(INSIDE_A_ROW),
          },
          width: inside_wide,
          said: "Loading…".to_owned(),
          weight: Weight::Plain,
          font: face,
          ink: wearing.soft,
        }));
      }
      RowPresentation::Rows => {}
    }

    self.draw_rows(output, layout, (rows_start, card_bottom), stage)
  }

  fn search(&self, page: &Page, output: &mut Panelled) -> Result<(), Never> {
    let Self {
      state,
      card,
      measured,
      wearing,
      ..
    } = *self;
    let search = page.sought.as_ref().map(|_| {
      let Ok(line) = search_line(card, state.opened);
      line
    });

    match search {
      Some((at, wide)) => {
        let Ok(line) = line_shapes(state, measured.typed, at, wide, wearing);

        output.shapes.extend(line);
        output.touching.push(HitRegion {
          lands: Lands::Search,
          panel: console_core_shapes::Panel {
            at,
            size: Size {
              width: wide,
              height: crate::field::HEIGHT.unsigned_abs(),
            },
            round: Round(strip::ROUND),
            fill: wearing.night,
            edge: Edge::None,
          },
        });
      }
      None => {}
    }

    Ok(())
  }

  fn standing(
    &self,
    row: &Row,
    at: u32,
    stacked: Option<StackedText>,
  ) -> Result<Standing, Never> {
    let state = self.state;
    let Ok(focus) = row_highlight(state, row, at);
    let Ok(highlight) = shapes_for_row(state, focus);
    let Ok(press) = pressed(state, at, row);
    let Ok(zoom) = zoom_on(state, row);
    let Ok(selected) = selected_of(state, row);

    Ok(Standing {
      at,
      highlight,
      beside: state.beside,
      press,
      opened: state.opened,
      zoom,
      selected,
      stacked,
    })
  }

  fn draw_rows(
    &self,
    output: &mut Panelled,
    layout: &RowLayout,
    (rows_start, card_bottom): (i32, i32),
    stage: i32,
  ) -> Result<(), Never> {
    let Self {
      state,
      card,
      measured,
      wearing,
      left,
      width: inside_wide,
      ..
    } = *self;
    let rows = &state.rows;
    let Ok(count) = fitted::<_, u64>(rows.len());
    let Ok(window_2) = layout.visible(crate::row_window::RowViewport {
      count,
      height: card_bottom.within_limits_subtract(rows_start),
      scroll: state.scroll,
      stage,
      row: fitting::ROW,
    });
    let Ok(first) = index(window_2.start);
    let Ok(last) = index(window_2.end);
    let visible = rows.get(first..last).into_iter().flatten();

    for (offset, row) in visible.enumerate() {
      let ::core::result::Result::Ok(index) =
        ::console_core_number_conversion::fixed_index(first.within_limits_add(offset));
      let Ok(index_2) = fitted::<u64, u32>(index);
      let Ok((row_band, stacked)) = layout.row(index);
      let Ok((below, this_tall)) = shapes_on_row(stage, index_2, row_band);
      let at_y = rows_start
        .within_limits_add(row_band.top)
        .within_limits_add(below)
        .within_limits_subtract(state.scroll);

      let row_bottom = at_y.within_limits_add(this_tall);

      let Ok(standing) = self.standing(row, index_2, stacked);
      let band = Band {
        top: at_y,
        height: this_tall,
      };
      let Ok(drawn) = render_row(row, (band, card), standing, measured, wearing);

      output.moving = output.moving.take().or(drawn.moving);
      output.shapes.extend(drawn.shapes);

      let (visible_top, visible_bottom) =
        match (at_y >= rows_start, row_bottom <= card_bottom, stacked) {
          (true, true, _) => {
            output.touching.extend(drawn.touching);
            (at_y, row_bottom)
          }
          (_, _, Some(_)) => (at_y.max(rows_start), row_bottom.min(card_bottom)),
          (_, _, None) => continue,
        };

      let Ok(tall) = width(visible_bottom.within_limits_subtract(visible_top));

      output.touching.push(HitRegion {
        lands: Lands::Row(index_2),
        panel: console_core_shapes::Panel {
          at: Point {
            x: left,
            y: visible_top,
          },
          size: Size {
            width: inside_wide,
            height: tall,
          },
          round: Round(0),
          fill: wearing.panel,
          edge: Edge::None,
        },
      });
    }

    Ok(())
  }
}

fn shapes_wearing(state: &State, wearing: &Wearing) -> Result<(Round, Oklch, Edge), Never> {
  Ok(match (state.opened, state.framing) {
    (Opened::Expanded, _) => (Round(0), wearing.night, Edge::None),
    (Opened::No, Framing::Window) => (Round(0), wearing.panel, Edge::None),
    (Opened::No, Framing::Card | Framing::Compact) => (
      Round(CARD_ROUND),
      wearing.panel,
      Edge::Of {
        wide: CARD_EDGE,
        color: wearing.pink,
      },
    ),
  })
}

fn shapes_on_page(
  state: &State,
  card: &Card,
  strip_tall: i32,
  page_2: &Page,
) -> Result<i32, Never> {
  let Ok(sought_tall) = asked_about(page_2);
  Ok(match state.opened {
    Opened::Expanded => card.y,
    Opened::No => card
      .y
      .within_limits_add(strip_tall)
      .within_limits_add(OVER_ROWS)
      .within_limits_add(sought_tall),
  })
}

fn shapes_for_page(state: &State) -> Result<i32, Never> {
  Ok(match state.opened {
    Opened::Expanded => 0,
    Opened::No => fitting::BREATH,
  })
}

fn shapes_on_row(stage: i32, index_2: u32, row_band: Band) -> Result<(i32, i32), Never> {
  Ok(match index_2 {
    0 => (0, row_band.height.within_limits_add(stage)),
    _ => (stage, row_band.height),
  })
}

fn shapes_for_row(state: &State, focus: Highlight) -> Result<Highlight, Never> {
  Ok(match state.leaving {
    Leaving::No => focus,
    Leaving::Standing => Highlight::No,
  })
}

fn list_scrollbar(
  state: &State,
  card: &Card,
  shapes: &mut Vec<Shape>,
  wearing: &Wearing,
) -> Result<Option<crate::ui::list::scrollbar::Scrollbar>, Never> {
  use crate::ui::list::scrollbar::{Scrollbar, Viewport};

  let Ok(room) = scroll_room(state, card);
  let Ok(count) = fitted::<_, u64>(state.rows.len());
  let Ok(layout) = state.layout();
  let Ok(maximum) = scroll_limit(layout, room, count);
  let area = crate::canvas::Area {
    origin: Point {
      x: card.x,
      y: card
        .y
        .within_limits_add(card.height)
        .within_limits_subtract(room),
    },
    size: Size {
      width: card.width,
      height: room,
    },
  };
  let Ok(bar) = Scrollbar::new(Viewport {
    area,
    scroll: state.scroll,
    maximum,
  });

  match bar {
    Some(scrollbar) => {
      let Ok(()) = scrollbar.paint(shapes, wearing);
    }
    None => {}
  }

  Ok(bar)
}

pub(crate) fn asked_about(page: &Page) -> Result<i32, Never> {
  Ok(page.sought.as_ref().map_or(0, |_| fitting::ROW))
}

fn asked_at(card: &Card) -> Result<Point<i32>, Never> {
  let Ok(edge) = fitted::<i32, i32>(strip::EDGE);
  let Ok(margin) = fitted::<i32, i32>(strip::MARGIN);
  let Ok(strip_tall) = fitted::<i32, i32>(fitting::STRIP);

  Ok(Point {
    x: card.x.within_limits_add(edge).within_limits_add(margin),
    y: card
      .y
      .within_limits_add(strip_tall)
      .within_limits_add(OVER_ROWS),
  })
}

fn asked_wide(card: &Card) -> Result<u32, Never> {
  let Ok(edge) = fitted::<i32, i32>(strip::EDGE);
  let Ok(margin) = fitted::<i32, i32>(strip::MARGIN);

  fitted::<i32, u32>(
    card
      .width
      .within_limits_subtract(edge.within_limits_multiply(2))
      .within_limits_subtract(margin.within_limits_multiply(2)),
  )
}

fn question_shapes(
  asking: &Prompt,
  state: &State,
  measured: &Measured,
  card: &Card,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(at) = asked_at(card);
  let Ok(wide) = asked_wide(card);

  let Ok(face_body) = font(TextStyle::Body);

  shapes.push(Shape::Text(Text {
    at,
    width: wide,
    said: asking.question.clone(),
    weight: Weight::Bold,
    font: face_body,
    ink: wearing.text,
  }));

  let line_at = Point {
    x: at.x,
    y: at.y.within_limits_add(fitting::ROW),
  };

  let Ok(line) = line_shapes(state, measured.typed, line_at, wide, wearing);

  shapes.extend(line);

  let Ok(offered) = asking.secret.offered();

  match offered {
    Some(says) => {
      let Ok(finger) = fitted::<i32, u32>(FINGER);
      let (drawn, reached) = button(
        Button {
          at: Point {
            x: at.x,
            y: at
              .y
              .within_limits_add(fitting::ROW.within_limits_multiply(3)),
          },
          size: Size {
            width: wide,
            height: finger,
          },
          said: says,
          measured: measured.reveal,
          lands: Lands::Reveal,
          stood: Highlight::No,
        },
        wearing,
      )?;

      shapes.extend(drawn);
      touching.push(reached);
    }
    None => {}
  }

  Ok((shapes, touching))
}

fn sure_shapes(
  sure: &Sure,
  measured: &Measured,
  card: &Card,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let row_font = font(TextStyle::Body)?;
  let Ok(at) = asked_at(card);
  let Ok(wide) = asked_wide(card);

  shapes.push(Shape::Text(Text {
    at,
    width: wide,
    said: sure.question.clone(),
    weight: Weight::Bold,
    font: row_font.clone(),
    ink: wearing.text,
  }));

  shapes.push(Shape::Text(Text {
    at: Point {
      x: at.x,
      y: at.y.within_limits_add(fitting::ROW),
    },
    width: wide,
    said: sure.about.clone(),
    weight: Weight::Plain,
    font: row_font,
    ink: wearing.soft,
  }));

  let Ok(many_across) = fitted::<_, u32>(sure.answers.len());

  match many_across {
    0 => return Ok((shapes, touching)),
    _ => {}
  }

  let Ok(gap) = fitted::<i32, u32>(strip::GAP.within_limits_multiply(2));
  let answer_wide = wide
    .within_limits_subtract(gap.within_limits_multiply(many_across.within_limits_subtract(1)))
    .within_limits_divide(many_across);
  let Ok(answer_wide_i) = fitted::<u32, i32>(answer_wide);
  let Ok(gap_i) = fitted::<u32, i32>(gap);
  let answers_y = at
    .y
    .within_limits_add(fitting::ROW.within_limits_multiply(3));
  let Ok(finger) = fitted::<i32, u32>(FINGER);

  for (which, says) in sure.answers.iter().enumerate() {
    let Ok(step) = fitted::<_, i32>(which);
    let Ok(which_2) = fitted::<_, u32>(which);
    let Ok(slot) = index(which_2);
    let said = measured.answers.get(slot).map_or(NO_ROOM, |said| *said);
    let (drawn, reached) = button(
      Button {
        at: Point {
          x: at.x.within_limits_add(
            step.within_limits_multiply(answer_wide_i.within_limits_add(gap_i)),
          ),
          y: answers_y,
        },
        size: Size {
          width: answer_wide,
          height: finger,
        },
        said: says,
        measured: said,
        lands: Lands::Answer(which_2),
        stood: Highlight::from(which_2 == sure.at),
      },
      wearing,
    )?;

    shapes.extend(drawn);
    touching.push(reached);
  }

  Ok((shapes, touching))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Secret {
  Hidden,
  Shown,
  No,
}

impl Secret {
  fn toggle(self) -> Result<Secret, Never> {
    Ok(match self {
      Secret::Hidden => Secret::Shown,
      Secret::Shown => Secret::Hidden,
      Secret::No => Secret::No,
    })
  }

  fn offered(self) -> Result<Option<&'static str>, Never> {
    Ok(match self {
      Secret::Hidden => Some(marks::SHOW),
      Secret::Shown => Some(marks::HIDE),
      Secret::No => None,
    })
  }
}

fn toggle_secret(state: &mut CardModel) -> Result<(), Never> {
  match state.asking.as_mut() {
    Some(asking) => {
      let Ok(secret) = asking.secret.toggle();

      asking.secret = secret;
    }
    None => {}
  }

  Ok(())
}

pub(crate) struct Prompt {
  question: String,
  typed: TextField,
  initial: String,
  secret: Secret,
  then: PromptAnswer,
  identity: u32,
}

enum PromptAnswer {
  Plain(Answer),
  Validated(ValidatedAnswer),
}

impl Prompt {
  fn edits(&self) -> Result<crate::window::Edits, Never> {
    use crate::window::Edits;

    match self.secret {
      Secret::Shown | Secret::Hidden => Ok(Edits::Saved),
      Secret::No => {
        let Ok(current) = self.typed.text();
        Ok(match current.cmp(&self.initial) {
          std::cmp::Ordering::Equal => Edits::Saved,
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Edits::Unsaved,
        })
      }
    }
  }

  fn hidden(question: &str, then: PromptAnswer) -> Result<Self, Never> {
    Ok(Self {
      question: question.to_string(),
      typed: TextField::default(),
      initial: String::new(),
      secret: Secret::Hidden,
      then,
      identity: 0,
    })
  }
}

pub(crate) struct Sure {
  question: String,
  about: String,
  answers: Vec<String>,
  at: u32,
  then: Confirmed,
}

enum Confirmed {
  Run(Confirmation),
  Discard(Box<Prompt>),
}

fn request_close(state: &mut CardModel) -> Result<ActionOutcome, Never> {
  match &state.sure {
    Some(Sure {
      then: Confirmed::Discard(_),
      ..
    }) => return Ok(ActionOutcome::Stay),
    Some(_) | None => {}
  }

  let prompt = match state.asking.take() {
    Some(input) => input,
    None => return Ok(ActionOutcome::Close),
  };
  close_prompt(state, prompt)
}

fn close_prompt(state: &mut CardModel, prompt: Prompt) -> Result<ActionOutcome, Never> {
  use crate::window::Edits;
  let Ok(edits) = prompt.edits();

  match edits {
    Edits::Saved => Ok(ActionOutcome::Close),
    Edits::Unsaved => {
      state.preedit = None;
      state.sure = Some(Sure {
        question: "Discard unsaved changes?".to_string(),
        about: prompt.question.clone(),
        answers: vec!["Keep editing".to_string(), "Discard changes".to_string()],
        at: 0,
        then: Confirmed::Discard(Box::new(prompt)),
      });
      Ok(ActionOutcome::Stay)
    }
  }
}

fn cancel_confirmation(state: &mut CardModel) -> Result<(), Never> {
  match state.sure.take().map(|sure| sure.then) {
    Some(Confirmed::Discard(prompt)) => state.asking = Some(*prompt),
    Some(Confirmed::Run(_)) | None => {}
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
  None,
  Redrawn,
  Activate(u32, Selection),
  Picked { row: u32, which: u32 },
  Back,
  Closing,
}

#[must_use]
pub(crate) fn stepped_onto(
  meaning: Meaning,
  before: Option<u32>,
  state: &State,
) -> Result<Option<u32>, Never> {
  let moved = state.at.reject(|at| Some(*at) == before);

  Ok(match meaning {
    Meaning::Step(_) => moved,
    Meaning::None
    | Meaning::Choose
    | Meaning::More
    | Meaning::Nudge(_)
    | Meaning::Tab(_)
    | Meaning::Close
    | Meaning::Abandon => None,
  })
}

pub(crate) fn apply_meaning(
  state: &mut CardModel,
  meaning: Meaning,
  rows: &[Row],
) -> Result<Outcome, Never> {
  match meaning {
    Meaning::None => Ok(Outcome::None),
    Meaning::Close | Meaning::Abandon => close_selection(state, rows),
    Meaning::Tab(step) => step_tab(state, step),
    Meaning::Choose => activate_focus(state),
    Meaning::Step(_) | Meaning::Nudge(_) | Meaning::More => adjust_focus(state, rows, meaning),
  }
}

fn activate_focus(state: &mut CardModel) -> Result<Outcome, Never> {
  match state.leaving {
    Leaving::Standing => Ok(Outcome::Closing),
    Leaving::No => choose_focus(state),
  }
}

fn adjust_focus(state: &mut CardModel, rows: &[Row], meaning: Meaning) -> Result<Outcome, Never> {
  match (state.leaving, meaning) {
    (Leaving::Standing, _) => {
      state.leaving = Leaving::No;
      Ok(Outcome::Redrawn)
    }
    (Leaving::No, Meaning::Step(step)) => step_row(state, rows, step),
    (Leaving::No, Meaning::Nudge(step)) => nudge_focus(state, rows, step),
    (Leaving::No, Meaning::More) => row_action(Activation::Focused, state.at, Selection::Else),
    (Leaving::No, _) => Ok(Outcome::None),
  }
}

fn close_selection(state: &mut CardModel, rows: &[Row]) -> Result<Outcome, Never> {
  let Ok(restored) = restore_running(&mut state.adjustment, rows);

  match restored {
    Restored::Yes => return Ok(Outcome::Redrawn),
    Restored::No => {}
  }

  let Ok(mode) = selecting(state, rows);

  Ok(match (mode, state.opened) {
    (Selecting::Yes, _) => {
      state.selected = Vec::new();

      Outcome::Redrawn
    }
    (Selecting::No, Opened::Expanded) => {
      state.opened = Opened::No;

      Outcome::Redrawn
    }
    (Selecting::No, Opened::No) => {
      let Ok(page) = nth(&state.pages, state.here);

      page
        .and_then(|page_2| page_2.back.as_ref())
        .map_or(Outcome::Closing, |_| Outcome::Back)
    }
  })
}

fn step_row(state: &mut CardModel, rows: &[Row], step: i32) -> Result<Outcome, Never> {
  state.adjustment = None;
  let from = match state.at {
    Some(at) => {
      let Ok(from) = fitted::<u32, i32>(at);

      from
    }
    None => BEFORE_THE_FIRST_ROW,
  };
  let Ok(going) = walked(rows, from, Step(step));
  let landed = match u32::try_from(going) {
    Ok(landed) => landed,
    Err(_before_first) => return Ok(Outcome::None),
  };

  state.at = Some(landed);
  state.beside = Beside::No;

  let Ok(()) = column_kept(state, rows, landed);

  Ok(Outcome::Redrawn)
}

fn step_tab(state: &mut CardModel, step: i32) -> Result<Outcome, Never> {
  state.adjustment = None;
  let from = match state.leaving {
    Leaving::Standing => strip::Stop::Outside,
    Leaving::No => strip::Stop::Tab(state.here),
  };
  let Ok(many) = fitted(state.pages.len());
  let Ok(going) = strip::along(many, from, step);

  match going {
    strip::Stop::Outside => state.leaving = Leaving::Standing,
    strip::Stop::Tab(index) => {
      let Ok(()) = stood_on(state, index);
    }
  }

  Ok(Outcome::Redrawn)
}

fn choose_focus(state: &mut CardModel) -> Result<Outcome, Never> {
  let selection = match state.beside {
    Beside::Yes => Selection::Else,
    Beside::No => Selection::Chose,
  };

  let at = match state.at {
    Some(index) => {
      state.beside = Beside::No;
      Some(index)
    }
    None => None,
  };

  row_action(Activation::Focused, at, selection)
}

fn nudge_focus(state: &mut CardModel, rows: &[Row], step: i32) -> Result<Outcome, Never> {
  let Ok(focus) = match state.at {
    Some(at) => Ok(Some(at)),
    None => first_selectable_row(rows),
  };

  match focus {
    None => Ok(Outcome::None),
    Some(at) => {
      state.at = Some(at);

      nudge_row(state, rows, at, step)
    }
  }
}

fn nudge_row(state: &mut CardModel, rows: &[Row], at: u32, step: i32) -> Result<Outcome, Never> {
  let Ok(found) = nth(rows, at);
  let row = match found {
    Some(row) => row,
    None => return Ok(Outcome::None),
  };

  match &row.buttons {
    Some(across) => {
      let Ok(from) = pressed(state, at, row);
      let Ok(last) = fitted::<_, u32>(across.presses.len().within_limits_subtract(1));

      nudge_button(state, at, step, (from, last))
    }
    None => {
      let Ok(wears) = crate::page::wears(row);
      let Ok(holds) = crate::page::holds(row);
      let Ok(nudged) = crate::page::nudged(state.beside, wears, holds, step);

      apply_nudge(state, rows, at, step, nudged)
    }
  }
}

fn nudge_button(
  state: &mut CardModel,
  at: u32,
  step: i32,
  (from, last): (u32, u32),
) -> Result<Outcome, Never> {
  let going = match step.cmp(&0) {
    std::cmp::Ordering::Greater => from.within_limits_add(1).min(last),
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => from.within_limits_subtract(1),
  };
  state.pressing = Some((at, going));

  Ok(match going.cmp(&from) {
    std::cmp::Ordering::Equal => Outcome::None,
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Outcome::Redrawn,
  })
}

fn apply_nudge(
  state: &mut CardModel,
  rows: &[Row],
  at: u32,
  step: i32,
  nudged: Nudged,
) -> Result<Outcome, Never> {
  match nudged {
    Nudged::Stand => {
      state.beside = Beside::Yes;
      Ok(Outcome::Redrawn)
    }
    Nudged::Back => {
      state.beside = Beside::No;
      Ok(Outcome::Redrawn)
    }
    Nudged::None => Ok(Outcome::None),
    Nudged::Level => nudge_level(rows, at, step, &mut state.adjustment),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Viewport {
  room: i32,
  y: i32,
}

fn scrolled(at: Option<u32>, viewport: Viewport, layout: &RowLayout) -> Result<i32, Never> {
  let selected = match at {
    Some(at_2) => at_2,
    None => return Ok(0),
  };

  let Ok((band, stacked)) = layout.row(u64::from(selected));

  match (stacked, band.height > viewport.room) {
    (Some(_), true) => viewport.show_tall(band),
    (Some(_), false) | (None, _) => viewport.show_row(band),
  }
}

impl Viewport {
  fn show_tall(self, Band { top, height }: Band) -> Result<i32, Never> {
    let under = top.within_limits_add(height);
    let end = self.y.within_limits_add(self.room);
    Ok(match (top < end, under > self.y) {
      (true, true) => self.y,
      _ => top,
    })
  }

  fn show_row(self, Band { top, height }: Band) -> Result<i32, Never> {
    let under = top.within_limits_add(height);
    let end = self.y.within_limits_add(self.room);
    Ok(match (top < self.y, under > end) {
      (true, _) => top,
      (false, true) => under.within_limits_subtract(self.room),
      (false, false) => self.y,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Selection {
  Chose,
  Else,
}

fn first_selectable_row(rows: &[Row]) -> Result<Option<u32>, Never> {
  let Ok(first) = walked(rows, BEFORE_THE_FIRST_ROW, Step(1));

  Ok(match first {
    BEFORE_THE_FIRST_ROW => None,
    _ => {
      let Ok(at) = fitted::<i32, u32>(first);

      Some(at)
    }
  })
}

fn selectable_row(rows: &[Row], at: u32) -> Result<Option<u32>, Never> {
  let Ok(candidate) = nth(rows, at);
  let Ok(interaction) = match candidate {
    Some(row) => row.interaction(),
    None => Ok(Action::None),
  };

  Ok(match interaction {
    Action::Yes => Some(at),
    Action::None => None,
  })
}

fn row_highlight(state: &State, row: &Row, at: u32) -> Result<Highlight, Never> {
  let Ok(interaction) = row.interaction();

  Ok(match (state.at == Some(at), interaction) {
    (true, Action::Yes) => Highlight::Yes,
    (false, _) | (true, Action::None) => Highlight::No,
  })
}

#[must_use]
fn row_action(
  activation: Activation<u32>,
  focused: Option<u32>,
  selection: Selection,
) -> Result<Outcome, Never> {
  let Ok(target) = activation.resolve(|| focused, Some);

  Ok(match (target, selection) {
    (Some(row), Selection::Chose) => Outcome::Activate(row, Selection::Chose),
    (Some(row), Selection::Else) => Outcome::Activate(row, Selection::Else),
    (None, _) => Outcome::None,
  })
}

pub(crate) fn driving(state: &State) -> Result<Driving, Never> {
  match (&state.sure, &state.asking) {
    (Some(_), _) => return Ok(Driving::Sure),
    (None, Some(_)) => return Ok(Driving::Question),
    (None, None) => {}
  }

  let Ok(search) = state.search();

  Ok(match (search, state.search_focus) {
    (Some(_), SearchFocus::Input) => Driving::Search,
    (None, _) | (Some(_), SearchFocus::Rows) => Driving::Panel,
  })
}

#[doc = "Escape may navigate back or dismiss a picker, even when the same Back handler would close an app at its root."]
fn pressed_here(
  state: &mut CardModel,
  rows: &[Row],
  press: KeyPress,
  meaning: Meaning,
  driving: Driving,
) -> Result<ActionOutcome, Never> {
  match (press.kind, meaning) {
    (
      KeyPressKind::Repeated,
      Meaning::Abandon | Meaning::Choose | Meaning::Close | Meaning::More,
    ) => return Ok(ActionOutcome::Stay),
    _ => {}
  }

  match driving {
    Driving::Question => question_press(state, rows, press, meaning),
    Driving::Sure => confirmation_press(state, rows, meaning),
    Driving::Panel | Driving::Search => panel_press(state, rows, press, (meaning, driving)),
  }
}

fn question_press(
  state: &mut CardModel,
  rows: &[Row],
  press: KeyPress,
  meaning: Meaning,
) -> Result<ActionOutcome, Never> {
  match meaning {
    Meaning::Abandon => state.asking = None,
    Meaning::Choose => {
      let Ok(()) = submit_answer(state, rows);
    }
    Meaning::More => {
      let Ok(()) = toggle_secret(state);
    }
    Meaning::None => {
      let Ok(()) = type_answer(state, press);
    }
    Meaning::Close | Meaning::Nudge(_) | Meaning::Step(_) | Meaning::Tab(_) => {}
  }

  Ok(ActionOutcome::Stay)
}

fn type_answer(state: &mut CardModel, press: KeyPress) -> Result<(), Never> {
  match &mut state.asking {
    Some(prompt) => {
      let Ok(_changed) = prompt.typed.typed_press(press);
    }
    None => {}
  }

  Ok(())
}

fn confirmation_press(
  state: &mut CardModel,
  rows: &[Row],
  meaning: Meaning,
) -> Result<ActionOutcome, Never> {
  match meaning {
    Meaning::Abandon => {
      let Ok(()) = cancel_confirmation(state);
    }
    Meaning::Nudge(step) => {
      let Ok(()) = leaned(state, step);
    }
    Meaning::Choose => return answered(state, rows, Activation::Focused),
    Meaning::Close | Meaning::None | Meaning::More | Meaning::Step(_) | Meaning::Tab(_) => {}
  }

  Ok(ActionOutcome::Stay)
}

fn panel_press(
  state: &mut CardModel,
  rows: &[Row],
  press: KeyPress,
  (meaning, driving): (Meaning, Driving),
) -> Result<ActionOutcome, Never> {
  match (meaning, driving) {
    (Meaning::Abandon, Driving::Search) => {
      let Ok(()) = state.focus_search(SearchFocus::Rows);
    }
    (Meaning::None, _) => {
      let Ok(()) = search_key(state, rows, press);
    }
    _ => return pressed_here_apply_meaning(state, rows, meaning),
  }

  Ok(ActionOutcome::Stay)
}

fn pressed_here_apply_meaning(
  state: &mut CardModel,
  rows: &[Row],
  meaning: Meaning,
) -> Result<ActionOutcome, Never> {
  match (&state.asking, &state.sure) {
    (None, None) => {}
    (Some(_), _) | (None, Some(_)) => return Ok(ActionOutcome::Stay),
  }

  let Ok(told) = apply_meaning(state, meaning, rows);
  let Ok(outcome) = carried_out(state, rows, told);

  Ok(match (meaning, state.framing) {
    (Meaning::Abandon, Framing::Window) => ActionOutcome::Stay,
    _ => outcome,
  })
}

fn search_key(state: &mut CardModel, rows: &[Row], press: KeyPress) -> Result<(), Never> {
  let Ok(search) = state.search();
  let focus = search.map(|_| state.search_focus);

  match focus {
    Some(active) => search_press(state, rows, press, active),
    None => Ok(()),
  }
}

fn search_press(
  state: &mut CardModel,
  rows: &[Row],
  press: KeyPress,
  search_focus: SearchFocus,
) -> Result<(), Never> {
  use crate::keys::panel::{self, Search};
  let Ok(shortcut) = panel::search(press);

  match (search_focus, shortcut, press.kind) {
    (focus, Search::Next | Search::Previous, KeyPressKind::Initial) => {
      search_key_for_initial(state, focus)
    }
    (SearchFocus::Rows, Search::Start, KeyPressKind::Initial) => {
      state.focus_search(SearchFocus::Input)
    }
    (SearchFocus::Input, _, _) => {
      let Ok(changed) = state.typed.typed_press(press);

      search_key_with_changed(state, rows, changed)
    }
    (SearchFocus::Rows, _, _) => Ok(()),
  }
}

fn search_key_for_initial(state: &mut CardModel, focus: SearchFocus) -> Result<(), Never> {
  let next = match focus {
    SearchFocus::Input => SearchFocus::Rows,
    SearchFocus::Rows => SearchFocus::Input,
  };
  state.focus_search(next)
}

fn search_key_with_changed(
  state: &mut CardModel,
  rows: &[Row],
  changed: Typed,
) -> Result<(), Never> {
  match changed {
    Typed::Edited => narrowed(state, rows),
    Typed::Moved | Typed::None => Ok(()),
  }
}

fn column_kept(state: &mut CardModel, rows: &[Row], landed: u32) -> Result<(), Never> {
  let Ok(row) = nth(rows, landed);
  let across = row.and_then(|row_2| row_2.buttons.as_ref());

  match (state.pressing, across) {
    (Some((_, which)), Some(across_2)) => {
      let Ok(last) = fitted::<_, u32>(across_2.presses.len().within_limits_subtract(1));

      state.pressing = Some((landed, which.min(last)));
    }
    (Some(_), None) | (None, _) => {}
  }

  Ok(())
}

fn stood_on(state: &mut CardModel, which: u32) -> Result<(), Never> {
  let Ok(former) = index(state.here);
  let Ok(next) = index(which);

  match state.page_viewports.get_mut(former) {
    Some(view) => {
      *view = PageViewport {
        at: state.at,
        scroll: state.scroll,
      }
    }
    None => {}
  }

  let restored = match state.page_viewports.get(next) {
    Some(view) => *view,
    None => PageViewport::default(),
  };
  state.opened = Opened::No;
  state.leaving = Leaving::No;
  state.here = which;
  state.at = restored.at;
  state.scroll = restored.scroll;
  state.reveal = restored.at.map_or(Reveal::Focus, |_| Reveal::Scrolled);
  state.beside = Beside::No;
  state.selected = Vec::new();
  let Ok(()) = state.focus_search(SearchFocus::Input);

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabGrowth {
  Grew,
  Unchanged,
}

enum TabSelection {
  Stayed,
  Moved(u32),
  Replaced,
}

fn update_tabs(state: &mut CardModel) -> Result<TabGrowth, Never> {
  let update = match state
    .pages
    .first()
    .and_then(|page| page.tab_updates.as_ref())
  {
    Some(update) => update,
    None => return Ok(TabGrowth::Unchanged),
  };
  let Ok(pending) = update();

  match pending {
    Some(change) => replace_tabs(state, change),
    None => Ok(TabGrowth::Unchanged),
  }
}

fn replace_tabs(
  state: &mut CardModel,
  change: crate::page::TabUpdate,
) -> Result<TabGrowth, Never> {
  let changes = change.pages;
  let former = (0_u32..)
    .zip(&changes)
    .find_map(|(slot, (_, previous))| (*previous == Some(state.here)).then_some(slot));
  let Ok(selection) = update_selection(state, former);
  let (mut pages, viewports): (Vec<_>, Vec<_>) = changes
    .into_iter()
    .map(|(page, previous)| {
      let Ok(viewport) = tab_viewport(state, previous);

      (page, viewport)
    })
    .unzip();

  match pages.first_mut() {
    Some(first) => {
      first.tab_updates = state
        .pages
        .first_mut()
        .and_then(|page| page.tab_updates.take())
    }
    None => return Ok(TabGrowth::Unchanged),
  }

  let Ok(()) = select_updated_tab(state, &viewports, selection);

  state.from_tab = 0;
  state.pages = pages;
  state.page_viewports = viewports;

  Ok(TabGrowth::Grew)
}

fn select_updated_tab(
  state: &mut CardModel,
  viewports: &[PageViewport],
  selection: TabSelection,
) -> Result<(), Never> {
  match selection {
    TabSelection::Stayed => {}
    TabSelection::Moved(next) => state.here = next,
    TabSelection::Replaced => {
      let Ok(viewport) = update_replaced(viewports);
      state.here = 0;
      state.typed = TextField::default();
      state.zoom = None;
      state.shown = None;
      state.at = viewport.at;
      state.scroll = viewport.scroll;
      state.reveal = viewport.at.map_or(Reveal::Focus, |_| Reveal::Scrolled);
      state.beside = Beside::No;
      state.selected.clear();
      let Ok(()) = state.focus_search(SearchFocus::Input);
    }
  }

  update_tabs_for_selection(state, selection)
}

fn update_selection(state: &mut CardModel, former: Option<u32>) -> Result<TabSelection, Never> {
  Ok(match former {
    Some(slot) => match slot.cmp(&state.here) {
      core::cmp::Ordering::Equal => TabSelection::Stayed,
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => TabSelection::Moved(slot),
    },
    None => TabSelection::Replaced,
  })
}

fn update_replaced(viewports: &[PageViewport]) -> Result<PageViewport, Never> {
  Ok(match viewports.first() {
    Some(home) => *home,
    None => PageViewport::default(),
  })
}

fn update_tabs_for_selection(
  state: &mut CardModel,
  selection: TabSelection,
) -> Result<(), Never> {
  match selection {
    TabSelection::Stayed => {}
    TabSelection::Moved(_) | TabSelection::Replaced => {
      state.asking = None;
      state.sure = None;
      state.pressing = None;
    }
  }

  Ok(())
}

fn tab_viewport(state: &CardModel, previous: Option<u32>) -> Result<PageViewport, Never> {
  let slot = match previous {
    Some(slot) => slot,
    None => return Ok(PageViewport::default()),
  };

  match slot.cmp(&state.here) {
    core::cmp::Ordering::Equal => Ok(PageViewport {
      at: state.at,
      scroll: state.scroll,
    }),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
      let Ok(remembered) = nth(&state.page_viewports, slot);

      tab_viewport_with_remembered(remembered)
    }
  }
}

fn tab_viewport_with_remembered(
  remembered: Option<&PageViewport>,
) -> Result<PageViewport, Never> {
  Ok(match remembered {
    Some(saved) => *saved,
    None => PageViewport::default(),
  })
}

fn extend_tabs(state: &mut CardModel, shown: Option<u32>) -> Result<TabGrowth, Never> {
  use crate::page::Neighbor;

  let selected = state.here;

  match shown.cmp(&Some(selected)) {
    std::cmp::Ordering::Equal => return Ok(TabGrowth::Unchanged),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
  }

  let Ok(last) = fitted::<_, u32>(state.pages.len().within_limits_subtract(1));
  let edge = match (selected == 0, selected == last) {
    (true, _) => Neighbor::Before,
    (false, true) => Neighbor::After,
    (false, false) => return Ok(TabGrowth::Unchanged),
  };
  add_neighbor(state, edge)
}

fn add_neighbor(state: &mut CardModel, edge: crate::page::Neighbor) -> Result<TabGrowth, Never> {
  use crate::page::Neighbor;
  let selected = state.here;
  let Ok(selected_page) = nth(&state.pages, selected);
  let adjacent = match selected_page.and_then(|page| page.adjacent.as_ref()) {
    Some(adjacent) => adjacent,
    None => return Ok(TabGrowth::Unchanged),
  };
  let Ok(neighbor) = adjacent(edge);

  Ok(match (edge, neighbor) {
    (Neighbor::Before, Some(page)) => {
      state.pages.insert(0, page);
      state.page_viewports.insert(0, PageViewport::default());
      state.here = selected.within_limits_add(1);
      TabGrowth::Grew
    }
    (Neighbor::After, Some(page)) => {
      state.pages.push(page);
      state.page_viewports.push(PageViewport::default());
      TabGrowth::Grew
    }
    (_, None) => TabGrowth::Unchanged,
  })
}

struct HeldLevel {
  row: u32,
  adjustment: Adjustment,
  refused: Option<&'static str>,
}

struct SliderLevel<'a> {
  slider: Slider,
  most: std::num::NonZeroU32,
  level: &'a crate::page::Level,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restored {
  Yes,
  No,
}

fn continuing(held: &Option<HeldLevel>, row: u32) -> Result<Option<Adjustment>, Never> {
  Ok(match held {
    Some(level) => match level.row.cmp(&row) {
      std::cmp::Ordering::Equal => Some(level.adjustment),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => None,
    },
    None => None,
  })
}

fn resumed(held: &Option<HeldLevel>, row: u32, slider: Slider) -> Result<Adjustment, Never> {
  let Ok(previous) = continuing(held, row);

  match previous {
    Some(adjustment) => Ok(adjustment),
    None => {
      let Ok(current) = slider.at();

      Adjustment::kept(current)
    }
  }
}

fn drag_from(adjustment: Adjustment) -> Result<Adjustment, Never> {
  match adjustment {
    Adjustment::Running { .. } => Ok(adjustment),
    Adjustment::Kept { at } => Adjustment::running(at),
  }
}

fn way_of(step: i32) -> Result<Option<Way>, Never> {
  Ok(match step.cmp(&0) {
    std::cmp::Ordering::Greater => Some(Way::More),
    std::cmp::Ordering::Less => Some(Way::Less),
    std::cmp::Ordering::Equal => None,
  })
}

fn carry_out(level: &crate::page::Level, asked: Asked) -> Result<(), Never> {
  match asked {
    Asked::For(arguments) => level(arguments.step),
    Asked::Refused(_) | Asked::Unmoved => {}
  }

  Ok(())
}

fn remember(
  held: &mut Option<HeldLevel>,
  row: u32,
  adjustment: Adjustment,
  asked: Asked,
) -> Result<(), Never> {
  *held = Some(HeldLevel {
    row,
    adjustment,
    refused: match asked {
      Asked::Refused(why) => Some(why),
      Asked::For(_) | Asked::Unmoved => None,
    },
  });

  Ok(())
}

fn outcome_of(asked: Asked) -> Result<Outcome, Never> {
  Ok(match asked {
    Asked::For(_) => Outcome::Redrawn,
    Asked::Refused(_) | Asked::Unmoved => Outcome::None,
  })
}

fn nudge_slider(
  held: &mut Option<HeldLevel>,
  at: u32,
  step: i32,
  slider: Slider,
  level: &crate::page::Level,
) -> Result<Outcome, Never> {
  let Ok(way) = way_of(step);
  let way_3 = match way {
    Some(way_2) => way_2,
    None => return Ok(Outcome::None),
  };
  let Ok(most) = slider.most();
  let Ok(range) = Range::through(most);
  let Ok(base) = resumed(held, at, slider);
  let Ok((adjustment, asked)) = base.step(range, way_3);
  let Ok(()) = carry_out(level, asked);
  let Ok(()) = remember(held, at, adjustment, asked);

  outcome_of(asked)
}

fn nudge_level(
  rows: &[Row],
  at: u32,
  step: i32,
  held: &mut Option<HeldLevel>,
) -> Result<Outcome, Never> {
  let Ok(found) = nth(rows, at);

  let row = match found {
    Some(row) => row,
    None => {
      *held = None;

      return Ok(Outcome::None);
    }
  };

  nudge_control(row, at, step, held)
}

fn nudge_control(
  row: &Row,
  at: u32,
  step: i32,
  held: &mut Option<HeldLevel>,
) -> Result<Outcome, Never> {
  let Ok(holds) = crate::page::holds(row);
  let Ok(toward) = heading(step);

  match holds {
    Holds::Control(Control::Slider(slider)) => adjust_slider(row, slider, at, step, held),
    Holds::Control(Control::Switch(switch)) => {
      *held = None;
      let Ok(answer) = switch.moved(toward);
      switch_outcome(answer, at)
    }
    Holds::Choices => {
      *held = None;
      let Ok(answer) = chosen_toward(row, toward);
      choice_outcome(answer, at)
    }
    Holds::Level => {
      *held = None;
      adjust_level(row, step)
    }
    Holds::None => {
      *held = None;
      Ok(Outcome::None)
    }
  }
}

fn adjust_slider(
  row: &Row,
  slider: Slider,
  at: u32,
  step: i32,
  held: &mut Option<HeldLevel>,
) -> Result<Outcome, Never> {
  match row.level.as_ref() {
    Some(level) => nudge_slider(held, at, step, slider, level),
    None => {
      *held = None;
      Ok(Outcome::None)
    }
  }
}

fn heading(step: i32) -> Result<console_core_highlight::Heading, Never> {
  let toward = match ::core::cmp::Ord::cmp(
    &::core::convert::identity(step),
    &::core::convert::identity(0),
  ) {
    ::core::cmp::Ordering::Greater => console_core_highlight::Heading::Right,
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {
      console_core_highlight::Heading::Left
    }
  };

  Ok(toward)
}

fn adjust_level(row: &Row, step: i32) -> Result<Outcome, Never> {
  match row.level.as_ref() {
    Some(level) => {
      level(step);

      Ok(Outcome::Redrawn)
    }
    None => Ok(Outcome::None),
  }
}

fn switch_outcome<T>(
  answer: console_core_controls::Answer<T>,
  at: u32,
) -> Result<Outcome, Never> {
  Ok(match answer {
    console_core_controls::Answer::Now(_) => Outcome::Activate(at, Selection::Chose),
    console_core_controls::Answer::Same | console_core_controls::Answer::Passes => Outcome::None,
  })
}

fn choice_outcome(answer: console_core_controls::Answer<u32>, at: u32) -> Result<Outcome, Never> {
  Ok(match answer {
    console_core_controls::Answer::Now(which) => Outcome::Picked { row: at, which },
    console_core_controls::Answer::Same | console_core_controls::Answer::Passes => Outcome::None,
  })
}

fn chosen_toward(
  row: &Row,
  toward: console_core_highlight::Heading,
) -> Result<console_core_controls::Answer<u32>, Never> {
  match &row.choices {
    Some(choices) => {
      let Ok(measured) = choices_of(choices);

      Picker {
        choices: &measured,
        chosen: choices.chosen,
      }
      .moved(toward)
    }
    None => Ok(console_core_controls::Answer::Passes),
  }
}

fn chosen_under(
  row: &Row,
  (press, frame): (Press, Rectangle<i32>),
) -> Result<console_core_controls::Answer<u32>, Never> {
  match &row.choices {
    Some(choices) => {
      let Ok(measured) = choices_of(choices);

      Picker {
        choices: &measured,
        chosen: choices.chosen,
      }
      .pressed(press, frame)
    }
    None => Ok(console_core_controls::Answer::Passes),
  }
}

fn press_picker(
  state: &mut CardModel,
  rows: &[Row],
  row: u32,
  (press, frame): (Press, Rectangle<i32>),
) -> Result<(), Never> {
  state.at = Some(row);
  state.beside = Beside::No;
  let Ok(found) = nth(rows, row);

  match found {
    Some(found_2) => {
      let Ok(answer) = chosen_under(found_2, (press, frame));

      match answer {
        console_core_controls::Answer::Now(which) => {
          let Ok(()) = picked(state, rows, PickedArguments { at: row, which });
        }
        console_core_controls::Answer::Same | console_core_controls::Answer::Passes => {}
      }
    }
    ::core::option::Option::None => {}
  }

  Ok(())
}

fn picked(
  state: &mut CardModel,
  rows: &[Row],
  PickedArguments { at, which }: PickedArguments,
) -> Result<(), Never> {
  let Ok(found) = nth(rows, at);
  let choose = found
    .and_then(|row| row.choices.as_ref())
    .map(|choices| &choices.choose);

  match choose {
    Some(choose_2) => effects::dispatch(state, rows, effects::Source::Focused, |showing, _| {
      choose_2(showing, which);
    }),
    None => Ok(()),
  }
}

struct PickedArguments {
  at: u32,
  which: u32,
}

fn slider_and_level(rows: &[Row], at: u32) -> Result<Option<SliderLevel<'_>>, Never> {
  let Ok(row) = nth(rows, at);
  let carried = row.map(|row_2| (row_2.control, row_2.level.as_ref()));

  Ok(match carried {
    Some((Some(Control::Slider(slider)), Some(level))) => {
      let Ok(most) = slider.most();

      Some(SliderLevel {
        slider,
        most,
        level,
      })
    }
    Some((Some(Control::Slider(_)), None) | (Some(Control::Switch(_)) | None, _)) | None => None,
  })
}

fn slide(
  rows: &[Row],
  at: u32,
  (press, frame): (Press, Rectangle<i32>),
  held: &mut Option<HeldLevel>,
) -> Result<Option<u32>, Never> {
  let Ok(found) = slider_and_level(rows, at);
  let found_3 = match found {
    Some(found_2) => found_2,
    None => return Ok(None),
  };
  let Ok(previous) = resumed(held, at, found_3.slider);
  let Ok(current) = previous.at();
  let Ok(standing) = Slider::new(current, found_3.most);
  let Ok(answer) = standing.pressed(press, frame);
  let landed = match answer {
    console_core_controls::Answer::Now(now) => {
      let Ok(landed) = now.at();

      landed
    }
    console_core_controls::Answer::Same | console_core_controls::Answer::Passes => {
      return Ok(None);
    }
  };
  let Ok(base) = drag_from(previous);
  let Ok(range) = Range::through(found_3.most);
  let Ok((adjustment, asked)) = base.place(range, landed);
  let Ok(()) = carry_out(found_3.level, asked);
  let Ok(()) = remember(held, at, adjustment, asked);

  slider_destination(asked)
}

fn slider_destination(asked: Asked) -> Result<Option<u32>, Never> {
  Ok(match asked {
    Asked::For(arguments) => Some(arguments.at),
    Asked::Refused(_) | Asked::Unmoved => None,
  })
}

#[cfg(test)]
fn slid(
  rows: &[Row],
  at: u32,
  press: (Press, Rectangle<i32>),
  held: Option<u32>,
) -> Result<Option<u32>, Never> {
  let mut remembered = match held {
    Some(step) => {
      let Ok(adjustment) = Adjustment::running(step);

      Some(HeldLevel {
        row: at,
        adjustment,
        refused: None,
      })
    }
    None => None,
  };

  slide(rows, at, press, &mut remembered)
}

fn keep_adjustment(held: &mut Option<HeldLevel>) -> Result<(), Never> {
  match held.as_mut() {
    Some(level) => {
      let Ok(kept) = level.adjustment.keep();

      level.adjustment = kept;
      level.refused = None;
    }
    None => {}
  }

  Ok(())
}

fn restore_running(held: &mut Option<HeldLevel>, rows: &[Row]) -> Result<Restored, Never> {
  let (row, running) = match held.as_ref() {
    Some(level) => (level.row, level.adjustment),
    None => return Ok(Restored::No),
  };
  let Ok(restored) = running.restore();

  Ok(match restored {
    Some((adjustment, arguments)) => {
      let Ok(found) = nth(rows, row);

      let callback = found.and_then(|selected| selected.level.as_ref());
      let Ok(()) = restore_level(callback, arguments.step);

      *held = Some(HeldLevel {
        row,
        adjustment,
        refused: None,
      });

      Restored::Yes
    }
    None => Restored::No,
  })
}

fn restore_level(callback: Option<&crate::page::Level>, step: i32) -> Result<(), Never> {
  match callback {
    Some(level) => level(step),
    None => {}
  }

  Ok(())
}

fn sliding_under(lands: Option<Lands>) -> Result<Option<(u32, Rectangle<i32>)>, Never> {
  Ok(match lands {
    Some(Lands::Slider { row, frame }) => Some((row, frame)),
    Some(
      Lands::Row(_)
      | Lands::Answer(_)
      | Lands::Nudge { .. }
      | Lands::Else(_)
      | Lands::ButtonPress { .. }
      | Lands::Seek { .. }
      | Lands::Picker { .. }
      | Lands::Tab(_)
      | Lands::More(_)
      | Lands::Back
      | Lands::Search
      | Lands::Reveal,
    )
    | None => None,
  })
}

fn sought_under(
  rows: &[Row],
  at: u32,
  (hit, frame): (Point<i32>, Rectangle<i32>),
) -> Result<Option<f64>, Never> {
  let Ok(row) = nth(rows, at);

  let bar = match row.map(|row_2| &row_2.picture) {
    Some(Picture::Bar(bar)) => *bar,
    Some(
      Picture::None
      | Picture::Space
      | Picture::Named(_)
      | Picture::At(_)
      | Picture::Sleeve(_)
      | Picture::Showing(_)
      | Picture::Playing(_)
      | Picture::Written(_),
    )
    | None => return Ok(None),
  };

  let Ok(slider) = bar.slider();
  let Ok(answer) = slider.pressed(
    Press::Tap(Point {
      x: hit.x,
      y: frame.origin.y,
    }),
    frame,
  );

  Ok(match answer {
    console_core_controls::Answer::Now(landed) => {
      let Ok(fraction) = crate::page::fraction(landed);

      Some(fraction)
    }
    console_core_controls::Answer::Same | console_core_controls::Answer::Passes => None,
  })
}

fn leaned(state: &mut CardModel, step: i32) -> Result<(), Never> {
  let sure = match state.sure.as_mut() {
    Some(sure) => sure,
    None => return Ok(()),
  };

  let Ok(last) = fitted::<_, i32>(sure.answers.len().within_limits_subtract(1));
  let Ok(at) = fitted::<u32, i32>(sure.at);
  let Ok(landed) = fitted::<i32, u32>(at.within_limits_add(step).clamp(0, last));

  sure.at = landed;

  Ok(())
}

fn took(state: &mut CardModel, rows: &[Row], at: u32) -> Result<ActionOutcome, Never> {
  let which = match at.checked_sub(1) {
    Some(index) => index,
    None => {
      let Ok(()) = cancel_confirmation(state);
      return Ok(ActionOutcome::Stay);
    }
  };

  match state.sure.take().map(|sure| sure.then) {
    None => Ok(ActionOutcome::Stay),
    Some(Confirmed::Discard(_)) => Ok(ActionOutcome::Close),
    Some(Confirmed::Run(then)) => {
      let Ok(()) = effects::dispatch(state, rows, effects::Source::Focused, |showing, _| {
        then(showing, which);
      });
      Ok(ActionOutcome::Stay)
    }
  }
}

fn submit_answer(state: &mut CardModel, rows: &[Row]) -> Result<(), Never> {
  let asking = match state.asking.take() {
    Some(asking) => asking,
    None => return Ok(()),
  };

  let Ok(answered) = submit_answer_answered(state, rows, &asking);

  match answered {
    Ok(()) => {}
    Err(AnswerError(question)) => {
      let _ = state.asking.get_or_insert(Prompt { question, ..asking });
    }
  }

  Ok(())
}

fn submit_answer_answered(
  state: &mut CardModel,
  rows: &[Row],
  asking: &Prompt,
) -> Result<Result<(), AnswerError>, Never> {
  let Ok(typed) = asking.typed.text();
  effects::dispatch(
    state,
    rows,
    effects::Source::Focused,
    |showing, _| match &asking.then {
      PromptAnswer::Plain(then) => {
        then(showing, typed);

        Ok(())
      }
      PromptAnswer::Validated(then) => then(showing, typed),
    },
  )
}

fn narrowed(state: &mut CardModel, rows: &[Row]) -> Result<(), Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let sought = page.and_then(|page_2| page_2.sought.clone());

  let sought_3 = match sought {
    Some(sought_2) => sought_2,
    None => return Ok(()),
  };

  let Ok(()) = effects::dispatch(state, rows, effects::Source::Focused, |showing, model| {
    let Ok(typed) = model.typed.text();
    (sought_3.then)(showing, typed);
  });

  state.at = None;
  state.scroll = 0;

  Ok(())
}

fn carried_out(
  state: &mut CardModel,
  rows: &[Row],
  told: Outcome,
) -> Result<ActionOutcome, Never> {
  match told {
    Outcome::Closing => Ok(ActionOutcome::Close),
    Outcome::Back => back_action(state, rows),
    Outcome::Activate(at, selection) => acted(state, rows, at, selection),
    Outcome::Picked { row, which } => {
      let Ok(()) = picked(state, rows, PickedArguments { at: row, which });
      Ok(ActionOutcome::Stay)
    }
    Outcome::Redrawn | Outcome::None => Ok(ActionOutcome::Stay),
  }
}

fn back_action(state: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let back = page.and_then(|current| current.back.clone());

  match back {
    Some(callback) => effects::dispatch(state, rows, effects::Source::Focused, |showing, _| {
      callback(showing)
    }),
    None => Ok(ActionOutcome::Close),
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the seek position is a dimensionless fraction of a recording's duration"
  )
)]
fn sought(state: &mut CardModel, rows: &[Row], at: u32, fraction: f64) -> Result<(), Never> {
  let Ok(row) = nth(rows, at);

  let seek = match row.and_then(|row_2| row_2.seek.as_ref()) {
    Some(seek) => seek,
    None => return Ok(()),
  };

  effects::dispatch(state, rows, effects::Source::Focused, |showing, _| {
    seek(showing, fraction);
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Selecting {
  Yes,
  No,
}

impl From<bool> for Selecting {
  fn from(selecting: bool) -> Self {
    match selecting {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn selected_of(state: &CardModel, row: &Row) -> Result<Selected, Never> {
  Ok(Selected::from(
    row
      .key
      .as_ref()
      .is_some_and(|key| state.selected.contains(key)),
  ))
}

fn still_selected(state: &CardModel, rows: &[Row]) -> Result<Vec<String>, Never> {
  let there: std::collections::BTreeSet<&String> =
    rows.iter().flat_map(|row| row.key.as_ref()).collect();

  Ok(
    state
      .selected
      .iter()
      .reject(|key| !there.contains(key))
      .cloned()
      .collect(),
  )
}

fn selecting(state: &CardModel, rows: &[Row]) -> Result<Selecting, Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let acts = page.is_some_and(|page_2| !page_2.selecting.is_empty());
  let Ok(still) = still_selected(state, rows);

  Ok(match still.as_slice() {
    [] => Selecting::No,
    [_, ..] => Selecting::from(acts),
  })
}

fn toggled(state: &mut CardModel, key: &str) -> Result<(), Never> {
  match Selected::from(state.selected.iter().any(|held| held == key)) {
    Selected::Yes => state.selected.retain(|held| held != key),
    Selected::No => state.selected.push(key.to_string()),
  }

  Ok(())
}

fn asked_what_to_do(state: &mut CardModel, rows: &[Row]) -> Result<(), Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let acts: Vec<crate::page::Selecting> = match page {
    Some(page_2) => page_2.selecting.clone(),
    None => return Ok(()),
  };
  let Ok(keys) = still_selected(state, rows);
  let every: Vec<String> = rows.iter().flat_map(|row| row.key.clone()).collect();
  let answers = std::iter::once(marks::CANCEL.to_string())
    .chain(acts.iter().map(|act| act.says.clone()))
    .chain([SELECT_ALL.to_string(), DESELECT_ALL.to_string()])
    .collect();
  let question = format!("{} Selected", keys.len());

  let then: Confirmation = Box::new(move |showing, which| {
    let Ok(which_2) = index(which);

    match (acts.get(which_2), which_2 == acts.len()) {
      (Some(act), _) => {
        (act.act)(showing, &keys);
        showing.select(Vec::new());
      }
      (None, true) => showing.select(every),
      (None, false) => showing.select(Vec::new()),
    }
  });

  state.sure = Some(Sure {
    question,
    about: String::new(),
    answers,
    at: 0,
    then: Confirmed::Run(then),
  });

  Ok(())
}

fn acted(
  state: &mut CardModel,
  rows: &[Row],
  at: u32,
  what: Selection,
) -> Result<ActionOutcome, Never> {
  let Ok(target) = nth(rows, at);
  let row = match target {
    Some(row) => row,
    None => return Ok(ActionOutcome::Stay),
  };
  let Ok(mode) = selecting(state, rows);

  match (mode, what, &row.key) {
    (Selecting::Yes, Selection::Chose, Some(key)) => {
      let Ok(()) = toggled(state, key);
      Ok(ActionOutcome::Stay)
    }
    (Selecting::Yes, Selection::Else, _) => {
      let Ok(()) = asked_what_to_do(state, rows);
      Ok(ActionOutcome::Stay)
    }
    (Selecting::Yes, Selection::Chose, None) | (Selecting::No, _, _) => {
      activate_row(state, rows, (at, row), what)
    }
  }
}

fn activate_row(
  state: &mut CardModel,
  rows: &[Row],
  (at, row): (u32, &Row),
  what: Selection,
) -> Result<ActionOutcome, Never> {
  let Ok(which) = pressed(state, at, row);
  let Ok(slot) = index(which);
  let press = row
    .buttons
    .as_ref()
    .and_then(|across| across.presses.get(slot));
  let Ok(activation) = effects::dispatch(state, rows, effects::Source::Row(row), |showing, _| {
    let Ok(result) = RowActivation::resolve(row, what, press, showing);
    result
  });

  Ok(match activation {
    RowActivation::Outcome(outcome) => outcome,
    RowActivation::Handoff(work) => {
      state.after_close = Some(work);
      ActionOutcome::Close
    }
  })
}

impl RowActivation {
  fn resolve(
    row: &Row,
    what: Selection,
    press: Option<&crate::page::ButtonPress>,
    showing: &dyn crate::page::Showing,
  ) -> Result<Self, Never> {
    Ok(match (what, press) {
      (Selection::Chose, Some(button)) => Self::Outcome((button.does)(showing)),
      (Selection::Chose, None) => return Self::primary(row, showing),
      (Selection::Else, _) => Self::Outcome(
        row
          .more
          .as_ref()
          .map_or(ActionOutcome::Stay, |more| more(showing)),
      ),
    })
  }

  fn primary(row: &Row, showing: &dyn crate::page::Showing) -> Result<Self, Never> {
    Ok(match &row.does {
      Some(Handler::Call(act)) => Self::Outcome(act(showing)),
      Some(Handler::Run(arguments)) => Self::Handoff(AfterClose::Command(arguments.clone())),
      Some(Handler::AfterClose(work)) => {
        let Ok(next) = after_close(work);
        Self::Handoff(next)
      }
      None => Self::Outcome(ActionOutcome::Stay),
    })
  }
}

pub struct FontCatalogue {
  fonts: console_draw_painting::text::FontCatalogue,
  marks: MeasuredMarks,
}

impl FontCatalogue {
  pub fn for_draw_thread(&self) -> Result<Self, Never> {
    let Ok(fonts) = self.fonts.for_draw_thread();
    Ok(Self {
      fonts,
      marks: self.marks,
    })
  }
}

pub struct HostedDrawing {
  pub fonts: FontCatalogue,
  pub while_it_is_up: OwnedFd,
  pub opening: HostedOpening,
}

pub struct HostedOpening {
  first_frame: FirstFrame,
  preparation: Preparing,
}

pub struct Connected(Surface);

pub struct Configuring(Surface);

impl Connected {
  pub fn request(mut self, who: &str) -> Result<Configuring, console_draw_surface::SurfaceError> {
    let Ok(wanted) = covering(who.to_owned(), Keyboard::OnDemand);
    let Ok(()) = self.0.accept_context_presses();
    self.0.perform(Surface::request_layer(&wanted))?;
    Ok(Configuring(self.0))
  }

  pub fn run<Value, Failure>(
    effect: impl console_draw_surface::Effect<Value, Failure, console_draw_surface::LocalSurfaces>,
  ) -> Result<Value, Failure> {
    Surface::run(effect)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn open<Dependency: console_draw_surface::SurfaceProvider>()
  -> impl console_draw_surface::Effect<Self, console_draw_surface::SurfaceError, Dependency> {
    move |provider: &mut Dependency| {
      let mut surface = console_draw_surface::Effect::run(Surface::connect(), provider)?;
      surface.perform(Surface::prepare_input())?;
      Ok(Self(surface))
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn prepare_fonts<Dependency: console_draw_painting::text::FontEnvironment>()
-> impl console_draw_painting::text::Effect<FontCatalogue, Never, Dependency> {
  move |environment: &mut Dependency| {
    let discover = console_draw_painting::text::FontCatalogue::discover_with(measure_marks);
    let Ok((fonts, Ok(marks))) = console_draw_painting::text::Effect::run(discover, environment);
    Ok(FontCatalogue { fonts, marks })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<'drawing, Dependency: Workers>(
  who: &'drawing str,
  (build, tasks): (crate::card::Build, Actor<Tasks>),
  start: Option<&'drawing str>,
  drawing: HostedDrawing,
  tells: Option<String>,
) -> impl console_concurrency::Effect<(Close, Worker), Dependency::StartError, Dependency> {
  move |workers: &mut Dependency| {
    let Ok((handle_shut, shut)) = CloseWatch::pair();

    let who_2 = who.to_string();
    let start_2 = start.map(str::to_string);

    let Ok(handed) = crate::opening::handing();

    let handle = workers.start("panel surface drawing".to_string(), move || {
      let Ok(()) = crate::opening::handed(handed);
      let HostedDrawing {
        fonts,
        while_it_is_up,
        opening,
      } = drawing;
      let Ok(()) = fonts.fonts.use_on_draw_thread();
      let drawn = serve(
        (&who_2, start_2.as_deref()),
        (build, tasks),
        Framing::Card,
        shut,
        Reported {
          first_frame: opening.first_frame,
          preparation: Some(opening.preparation),
          marks: Some(fonts.marks),
          backdrop: feedback::Backdrop::default(),
          tells,
          presses: 0,
          told_presses: 0,
          keyboard: KeyboardFocus::Elsewhere,
          told_keyboard: KeyboardFocus::Elsewhere,
        },
      );

      drop(while_it_is_up);

      let Ok(()) = drawn;
    })?;

    Ok((handle_shut, handle))
  }
}

pub fn show(
  build: impl FnOnce() -> Vec<Page> + Send + 'static,
  _column: i32,
  start: Option<&str>,
) -> Result<(), Never> {
  let Ok(()) = show_local(Box::new(build), start, FirstFrame::LocalPicker);
  crate::picker::local_closed()
}

pub(crate) fn show_modal(
  build: impl FnOnce() -> Vec<Page> + Send + 'static,
) -> Result<(), Never> {
  show_local(Box::new(build), None, FirstFrame::Modal)
}

fn show_local(
  build: crate::card::Build,
  start: Option<&str>,
  first_frame: FirstFrame,
) -> Result<(), Never> {
  let Ok(whose) = crate::whose::name();
  let Ok(()) = crate::opening::started(&whose);
  let Ok(waited) = crate::picker::waited_for_screen();
  let Ok(()) = crate::opening::taking("screen", waited);

  let Ok(tells) = description::where_to();

  with_tasks_of_its_own(|tasks| {
    let Ok(shut) = CloseWatch::local();

    serve(
      (&whose, start),
      (build, tasks),
      Framing::Card,
      shut,
      Reported {
        first_frame,
        preparation: None,
        marks: None,
        backdrop: feedback::Backdrop::default(),
        tells,
        presses: 0,
        told_presses: 0,
        keyboard: KeyboardFocus::Elsewhere,
        told_keyboard: KeyboardFocus::Elsewhere,
      },
    )
  })
}

pub fn app(who: &str, card: crate::card::Card) -> Result<(), Never> {
  let crate::card::Card {
    build,
    column: _,
    start,
    done,
  } = card;
  let Ok(()) = crate::whose::set_owner(who);
  let Ok(()) = crate::opening::started(who);
  let Ok(tells) = description::where_to();
  let Ok(()) = with_tasks_of_its_own(|tasks| {
    let Ok(shut) = CloseWatch::local();

    serve(
      (who, start.as_deref()),
      (build, tasks),
      Framing::Window,
      shut,
      Reported {
        first_frame: FirstFrame::Reported,
        preparation: None,
        marks: None,
        backdrop: feedback::Backdrop::default(),
        tells,
        presses: 0,
        told_presses: 0,
        keyboard: KeyboardFocus::Elsewhere,
        told_keyboard: KeyboardFocus::Elsewhere,
      },
    )
  });

  done()
}

pub fn drawn_here(who: &str, card: crate::card::Card) -> Result<(), Never> {
  let crate::card::Card {
    build,
    column,
    start,
    done,
  } = card;

  let Ok(()) = crate::whose::set_owner(who);
  let Ok(()) = show(build, column, start.as_deref());

  done()
}

fn opened_on(
  pages: Vec<Page>,
  start: Option<&str>,
  framing: Framing,
  tasks: Actor<Tasks>,
) -> Result<State, Never> {
  let page_viewports = vec![PageViewport::default(); pages.len()];

  Ok(State {
    rows: Vec::new(),
    task_rows: tasks::TaskRows::default(),
    row_layout: LayoutCache::Unmeasured,
    row_presentation: RowPresentation::Rows,
    keys: PanelKeys::Navigating(Navigation::Ready),
    shortcuts: None,
    wheel: scrolling::Position::default(),
    scrollbar_drag: crate::ui::list::scrollbar::Drag::Idle,
    clipboard: clipboard::Clipboard::default(),
    edit_menu: menu::Menu::default(),
    selection: gesture::Gesture::default(),
    model: CardModel {
      here: match crate::page::find(&pages, start) {
        Ok(index) => index,
        Err(never) => match never {},
      },
      pages,
      page_viewports,
      leaving: Leaving::No,
      at: None,
      opened: Opened::No,
      from_tab: 0,
      scroll: 0,
      reveal: Reveal::Focus,
      search_focus: SearchFocus::Input,
      typed: TextField::default(),
      preedit: None,
      prompt_identity: 0,
      beside: Beside::No,
      asking: None,
      sure: None,
      pressing: None,
      zoom: None,
      shown: None,
      selected: Vec::new(),
      framing,
      tasks,
      after_close: None,
      adjustment: None,
    },
  })
}

fn card_taking(
  surface: &mut Surface,
  size: &Size<i32>,
  opened: Opened,
  framing: Framing,
) -> Result<Card, Never> {
  let room = match opened {
    Opened::Expanded => Room::Over,
    Opened::No => Room::Around,
  };
  let Ok(()) = surface.room(room);

  card_on(size, opened, framing)
}

fn card_on(surface: &Size<i32>, opened: Opened, framing: Framing) -> Result<Card, Never> {
  match (opened, framing) {
    (Opened::Expanded, _) | (Opened::No, Framing::Window) => {
      return Ok(Card {
        x: 0,
        y: 0,
        width: surface.width,
        height: surface.height,
      });
    }
    (Opened::No, Framing::Card | Framing::Compact) => {}
  }

  let Ok(standard_wide) = shape::part_of(surface.width);
  let Ok(standard_tall) = shape::tall_part_of(surface.height);
  let (wide, tall) = match framing {
    Framing::Compact => (
      standard_wide.min(COMPACT_WIDE),
      standard_tall.min(COMPACT_HEIGHT),
    ),
    Framing::Card | Framing::Window => (standard_wide, standard_tall),
  };

  let Ok(x) = fitted::<i32, i32>(
    surface
      .width
      .within_limits_subtract(wide)
      .within_limits_divide(2),
  );
  let Ok(y) = fitted::<i32, i32>(
    surface
      .height
      .within_limits_subtract(tall)
      .within_limits_divide(2),
  );

  Ok(Card {
    x,
    y,
    width: wide,
    height: tall,
  })
}

fn covering(whose: String, requested: Keyboard) -> Result<Wanted, Never> {
  use console_core_schema::{Equivalence, Identity, Schema};

  let Ok(settings) = console_core_internal_programs::InternalProgram::SettingsPanel.name();
  let Ok(owner) = Identity::SCHEMA.equivalent(&whose.as_str(), &settings);
  let keyboard = match (requested, owner) {
    (Keyboard::OnDemand, Equivalence::Equal) => Keyboard::Takes,
    (Keyboard::OnDemand, Equivalence::Different)
    | (Keyboard::Takes | Keyboard::Declines, Equivalence::Equal | Equivalence::Different) => {
      requested
    }
  };

  Ok(Wanted {
    namespace: whose,
    anchor: Anchor::Whole,
    size: WHATEVER_THE_SCREEN_IS,
    margin: Margin {
      top: 0,
      right: 0,
      bottom: 0,
      left: 0,
    },
    keyboard,
    room: Room::Around,
    under: Under::None,
  })
}

fn windowed() -> Result<Window, Never> {
  let Ok(whose) = crate::whose::name();

  Ok(Window {
    app_id: whose.clone(),
    title: whose,
  })
}

fn nth<T>(list: &[T], at: u32) -> Result<Option<&T>, Never> {
  let Ok(at_2) = index(at);

  Ok(list.get(at_2))
}

fn sized(logical: Size<u32>) -> Result<Size<i32>, Never> {
  let Ok(wide) = fitted::<u32, i32>(logical.width);
  let Ok(tall) = fitted::<u32, i32>(logical.height);

  Ok(Size {
    width: wide,
    height: tall,
  })
}

fn scroll_room(state: &State, card: &Card) -> Result<i32, Never> {
  let Ok(strip_tall) = fitted::<i32, i32>(fitting::STRIP);
  let Ok(page) = nth(&state.pages, state.here);
  let sought_tall = match page {
    Some(page_2) => asked_about(page_2)?,
    None => 0,
  };

  Ok(
    card
      .height
      .within_limits_subtract(strip_tall)
      .within_limits_subtract(OVER_ROWS)
      .within_limits_subtract(sought_tall),
  )
}

fn hit_test(touching: &[HitRegion], hit: Point<i32>) -> Result<Option<Lands>, Never> {
  let Ok(region) = hit_region(touching, hit);

  Ok(region.map(|region_2| region_2.lands))
}

fn hit_region(touching: &[HitRegion], hit: Point<i32>) -> Result<Option<HitRegion>, Never> {
  Ok(
    touching
      .iter()
      .find(|region| region.panel.covers(hit) == Ok(Covers::Yes))
      .copied(),
  )
}

fn hover_region(
  view: &Panelled,
  rows: &[Row],
  pointer: Option<Point<i32>>,
) -> Result<Option<HitRegion>, Never> {
  Ok(pointer.and_then(|point| {
    let Ok(hit) = hit_region(&view.touching, point);

    hit.reject(|region| !match region.lands {
      Lands::Row(index) => {
        let Ok(selectable) = selectable_row(rows, index);

        selectable.is_some()
      }
      Lands::Answer(_)
      | Lands::Nudge { .. }
      | Lands::Else(_)
      | Lands::ButtonPress { .. }
      | Lands::Seek { .. }
      | Lands::Slider { .. }
      | Lands::Picker { .. }
      | Lands::Tab(_)
      | Lands::More(_)
      | Lands::Back
      | Lands::Reveal => true,
      Lands::Search => false,
    })
  }))
}

fn pointer_feedback(
  view: &Panelled,
  rows: &[Row],
  pointer: Option<Point<i32>>,
  finger: Option<&Touch>,
) -> Result<Option<PointerFeedback>, Never> {
  use crate::frame::Frame;

  let Ok(over) = hover_region(view, rows, pointer);
  let region = match over {
    Some(region) => region,
    None => return Ok(None),
  };
  let Ok(touch) = feedback_input(finger);
  let input = match touch {
    Some(input) => input,
    None => return Ok(None),
  };
  let frame = Frame { pointer, input };
  pointer_response(frame, region)
}

fn feedback_input(finger: Option<&Touch>) -> Result<Option<crate::frame::Input<Lands>>, Never> {
  use crate::frame::Input;
  Ok(match finger {
    Some(touch) => touch.lands.map(Input::Pressed),
    None => Some(Input::Resting),
  })
}

fn pointer_response(
  frame: crate::frame::Frame<Lands>,
  region: HitRegion,
) -> Result<Option<PointerFeedback>, Never> {
  use crate::frame::Feedback;
  let Ok(feedback) = frame.response(Some(&region.lands));

  Ok(match feedback {
    Feedback::Hovered | Feedback::Pressed => Some(PointerFeedback { region, feedback }),
    Feedback::Idle | Feedback::Activated => None,
  })
}

fn decorate_hover(
  view: &mut Panelled,
  surface: &mut Surface,
  (hover, wearing): (Option<PointerFeedback>, &Wearing),
) -> Result<(), Never> {
  let cursor = match hover {
    Some(pointer) => {
      let ink = match pointer.feedback {
        crate::frame::Feedback::Pressed => wearing.text,
        crate::frame::Feedback::Idle
        | crate::frame::Feedback::Hovered
        | crate::frame::Feedback::Activated => wearing.pink,
      };

      let Ok(indicator) = hover_indicator(
        pointer.region.panel.at,
        pointer.region.panel.size,
        (ink, wearing.night),
      );
      view.shapes.extend(indicator);

      PointerCursor::Hand
    }
    None => PointerCursor::Default,
  };

  surface.set_pointer_cursor(cursor)
}

const FRONT_EVENTS: u16 = 32;

struct InFront {
  watching: crate::watch::Watches,
  subscriptions: Subscriptions,
  now: BTreeSet<EventGroup>,
  events: mpsc::Receiver<Received>,
}

impl InFront {
  fn none() -> Result<Self, Never> {
    Self::on(Endpoint::Default)
  }

  fn on(endpoint: Endpoint<'_>) -> Result<Self, Never> {
    let Ok(capacity) = index(FRONT_EVENTS);
    let (tell, events) = mpsc::sync_channel(capacity);
    let Ok(subscriptions) = subscription::LocalSubscriptions::run(subscription::connect_with(
      endpoint,
      &[],
      move |event| match tell.try_send(event) {
        Ok(()) | Err(mpsc::TrySendError::Full(_)) => {
          let Ok(()) = crate::frames::subscription_ready();
          Delivery::Sent
        }
        Err(mpsc::TrySendError::Disconnected(_)) => Delivery::Closed,
      },
    ));

    Ok(InFront {
      watching: crate::watch::Watches::default(),
      subscriptions,
      now: BTreeSet::new(),
      events,
    })
  }

  fn listen(&mut self, page: Option<&Page>) -> Result<(), Never> {
    self.now.retain(|group| {
      page
        .and_then(|current| current.listens.get(group))
        .map_or_else(
          || {
            let Ok(()) = self.subscriptions.unsubscribe(group);

            false
          },
          |_| true,
        )
    });

    for group in page.into_iter().flat_map(|current| current.listens.keys()) {
      let new_group = (!self.now.contains(group)).then_some(group);

      match new_group {
        Some(add) => {
          let Ok(()) = self.subscriptions.subscribe(add);
          let _ = self.now.insert(add.clone());
        }
        None => {}
      }
    }

    Ok(())
  }

  fn observe(&mut self, page: Option<&Page>, stale: &mut Stale) -> Result<(), Never> {
    let Ok(()) = self.listen(page);
    let Ok(changed) = self.changed(page);

    match changed {
      Worth::Querying => {
        match page.and_then(|shown| shown.subscription_refresh.as_ref()) {
          Some(refresh) => refresh(),
          None => {}
        }

        *stale = Stale::Yes;
      }
      Worth::Ignoring => {}
    }

    Ok(())
  }

  fn changed(&self, page: Option<&Page>) -> Result<Worth, Never> {
    let Ok(batch) = index(FRONT_EVENTS);
    let mut count = 0u16;
    let mut changed = Worth::Ignoring;

    for event in self.events.try_iter().take(batch) {
      count = count.within_limits_add(1);
      let Ok(wanted) = Self::changed_for_try_iter(page, &event);

      match wanted {
        Worth::Querying => changed = Worth::Querying,
        Worth::Ignoring => {}
      }
    }

    Ok(match (count, self.now.is_empty(), page) {
      (FRONT_EVENTS, false, Some(shown)) => {
        let Ok(()) = shown.subscription_gap();
        Worth::Querying
      }
      _ => changed,
    })
  }

  fn changed_for_try_iter(page: Option<&Page>, event: &Received) -> Result<Worth, Never> {
    match page {
      Some(current) => worth(event, current),
      None => Ok(Worth::Ignoring),
    }
  }
}

fn worth(event: &Received, page: &Page) -> Result<Worth, Never> {
  match event {
    Received::Connected => worth_for_connected(page),
    Received::Event(change) => match page.listens.get(&change.event_group) {
      Some(interest) => interest(&change.text),
      None => Ok(Worth::Ignoring),
    },
  }
}

fn worth_for_connected(page: &Page) -> Result<Worth, Never> {
  let Ok(()) = page.subscription_gap();
  Ok(match page.listens.is_empty().then_some(Worth::Ignoring) {
    Some(ignoring) => ignoring,
    None => Worth::Querying,
  })
}

struct Reading {
  arrived: mpsc::Receiver<crate::page::LoadedRows>,
}

#[derive(Default)]
struct RowReader {
  worker: Option<console_concurrency::LatestValue<RowRead>>,
}

struct RowRead {
  rows: crate::page::Rows,
  send: mpsc::SyncSender<crate::page::LoadedRows>,
}

impl RowReader {
  fn read(&mut self, page: &Page) -> Result<Reading, Never> {
    let (send, arrived) = mpsc::sync_channel(1);
    let request = RowRead {
      rows: page.rows.clone(),
      send,
    };

    match self.submit(request) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-panel: could not submit row read: {fault}");
        let Ok(()) = crate::frames::tell(crate::frames::Notice::Card);
      }
    }

    Ok(Reading { arrived })
  }

  fn submit(&mut self, request: RowRead) -> std::io::Result<()> {
    use console_concurrency::{LatestValue, WorkerStopped};

    let worker = match &mut self.worker {
      Some(worker) => worker,
      empty @ None => {
        let started = crate::background_work::PROCESS_JOBS.run(LatestValue::start(
          String::from("panel row reader"),
          RowRead::fetch,
        ))?;

        empty.insert(started)
      }
    };

    match worker.submit(request) {
      Ok(()) => Ok(()),
      Err(WorkerStopped) => {
        self.worker = None;
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
      }
    }
  }
}

impl Drop for RowReader {
  fn drop(&mut self) {
    match self.worker.as_mut() {
      Some(worker) => {
        let Ok(()) = worker.clear_pending();
      }
      None => {}
    }
  }
}

impl RowRead {
  fn fetch(self) -> Result<(), Never> {
    let Self { rows, send } = self;
    let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rows.fetch()));

    match loaded {
      Ok(Ok(loaded_2)) => match send.send(loaded_2) {
        Ok(()) => {}
        Err(_panel_closed_or_changed_page) => return Ok(()),
      },
      Err(panic) => {
        let fault = console_program_lifetime::Defect::Panic(panic);
        console_core_logging::error!("console-panel: row reader {fault}");
      }
    }

    drop(send);

    crate::frames::tell(crate::frames::Notice::Card)
  }
}

fn meanwhile(page: Option<&Page>) -> Result<Vec<Row>, Never> {
  Ok(match page.and_then(|page_2| page_2.meanwhile.clone()) {
    Some(at_once) => at_once(),
    None => Vec::new(),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dirty {
  Yes,
  No,
}

impl From<bool> for Dirty {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stale {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dragged {
  Yes,
  No,
}

#[derive(Debug, Clone, PartialEq)]
struct Touch {
  from: (f64, f64),
  latest: (f64, f64),
  scroll: i32,
  dragged: Dragged,
  lands: Option<Lands>,
  picker_drag: Option<Point<i32>>,
  pans: Option<(std::path::PathBuf, crate::zoom::Zoom, Size<u32>)>,
}

enum Down {
  Woke,
  Touched(Touch),
}

fn finger_down(state: &State, panelled: &Panelled, at: (f64, f64)) -> Result<Down, Never> {
  let Ok(stirred) = stirred(state);

  match stirred {
    WakeOutcome::Woke => return Ok(Down::Woke),
    WakeOutcome::AlreadyAwake => {}
  }

  let Ok(across_at) = toward_zero_i32(at.0);
  let Ok(down_at) = toward_zero_i32(at.1);
  let Ok(lands) = hit_test(
    &panelled.touching,
    Point {
      x: across_at,
      y: down_at,
    },
  );
  let Ok(pans) = panning(
    state,
    panelled.moving.as_ref(),
    Point {
      x: across_at,
      y: down_at,
    },
  );

  Ok(Down::Touched(Touch {
    from: at,
    latest: at,
    scroll: state.scroll,
    dragged: Dragged::No,
    lands,
    picker_drag: None,
    pans,
  }))
}

fn outside(card: &Card, hit: Point<i32>) -> Result<Covers, Never> {
  let Ok(bounds) = card.bounds();
  let Ok(inside) = bounds.contains(hit);
  Ok(match inside {
    Containment::Inside => Covers::No,
    Containment::Outside => Covers::Yes,
  })
}

fn scrolled_to(state: &mut State, viewport: Viewport) -> Result<Dirty, Never> {
  let Ok(count) = fitted::<_, u64>(state.rows.len());
  let Ok(layout) = state.layout();
  let Ok(y) = clamped_scroll(layout, viewport, count);

  match y.cmp(&state.scroll) {
    std::cmp::Ordering::Equal => return Ok(Dirty::No),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
  }

  let Ok((first, last)) = scroll_focus(layout, Viewport { y, ..viewport }, count);

  state.scroll = y;
  state.reveal = Reveal::Scrolled;

  let Ok(at) = scrolled_to_fitted(state);

  let wanted = match (at < first, at > last) {
    (true, _) => walked(&state.rows, first.within_limits_subtract(1), Step(1)),
    (false, true) => walked(&state.rows, last.within_limits_add(1), Step(-1)),
    (false, false) => return Ok(Dirty::Yes),
  };
  let Ok(wanted_2) = wanted;
  scrolled_to_with_wanted(state, wanted_2)
}

fn scrolled_to_fitted(state: &mut State) -> Result<i32, Never> {
  fitted::<u32, i32>(match state.at {
    Some(at) => at,
    None => 0,
  })
}

fn scrolled_to_with_wanted(state: &mut State, wanted_2: i32) -> Result<Dirty, Never> {
  let landed = match u32::try_from(wanted_2) {
    Ok(landed) => landed,
    Err(_before_first) => return Ok(Dirty::Yes),
  };
  let Ok(focus) = selectable_row(&state.rows, landed);

  match focus {
    Some(visible_row) => {
      state.at = Some(visible_row);
      state.beside = Beside::No;
    }
    None => {}
  }

  Ok(Dirty::Yes)
}

fn clamped_scroll(layout: &RowLayout, viewport: Viewport, count: u64) -> Result<i32, Never> {
  let Ok(limit) = scroll_limit(layout, viewport.room, count);

  Ok(viewport.y.clamp(0, limit))
}

fn scroll_limit(layout: &RowLayout, room: i32, count: u64) -> Result<i32, Never> {
  let Ok(height) = layout.height(count);

  Ok(height.within_limits_subtract(room).max(0))
}

fn scroll_focus(layout: &RowLayout, viewport: Viewport, count: u64) -> Result<(i32, i32), Never> {
  let Viewport { room, y } = viewport;

  Ok(match layout {
    RowLayout::Uniform => (
      y.within_limits_add(fitting::ROW)
        .within_limits_subtract(1)
        .within_limits_divide(fitting::ROW),
      y.within_limits_add(room)
        .within_limits_divide(fitting::ROW)
        .within_limits_subtract(1),
    ),
    RowLayout::Wrapped(_) => {
      let Ok(visible) = layout.visible(crate::row_window::RowViewport {
        count,
        height: room,
        scroll: y,
        stage: 0,
        row: fitting::ROW,
      });
      let Ok(first) = fitted::<u64, i32>(visible.start);
      let Ok(end) = fitted::<u64, i32>(visible.end);
      (first, end.within_limits_subtract(1))
    }
  })
}

fn tapped(
  state: &mut State,
  lands: Option<Lands>,
  hit: Point<i32>,
  card: &Card,
) -> Result<ActionOutcome, Never> {
  let Ok(()) = state.reveal_focus();
  let rows = &state.rows;
  let model = &mut state.model;

  match lands.map(HitTarget::from) {
    Some(HitTarget::RowHit(target)) => target.tap(model, rows),
    Some(HitTarget::TrackHit(target)) => target.tap(model, rows, hit),
    Some(HitTarget::PageHit(target)) => target.tap(model, rows),
    Some(HitTarget::PanelHit(target)) => target.tap(model, rows),
    None => {
      let Ok(away) = outside(card, hit);
      tapped_stay(rows, model, away)
    }
  }
}

impl RowHit {
  fn tap(self, model: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
    match self {
      Self::Row(landed) => {
        let Ok(focus) = selectable_row(rows, landed);
        Self::choose(model, rows, focus)
      }
      Self::Nudge { row, step } => {
        model.at = Some(row);
        model.beside = Beside::No;
        let Ok(moved) = nudge_level(rows, row, step, &mut model.adjustment);
        carried_out(model, rows, moved)
      }
      Self::Else(row) => {
        model.at = Some(row);
        let Ok(action) = row_action(Activation::At(row), model.at, Selection::Else);
        carried_out(model, rows, action)
      }
      Self::ButtonPress { row, which } => {
        model.pressing = Some((row, which));
        Self::choose(model, rows, Some(row))
      }
    }
  }

  fn choose(
    model: &mut CardModel,
    rows: &[Row],
    focus: Option<u32>,
  ) -> Result<ActionOutcome, Never> {
    let at = match focus {
      Some(at) => at,
      None => return Ok(ActionOutcome::Stay),
    };
    model.at = Some(at);
    model.beside = Beside::No;
    let Ok(action) = row_action(Activation::At(at), model.at, Selection::Chose);
    carried_out(model, rows, action)
  }
}

impl TrackHit {
  fn tap(
    self,
    model: &mut CardModel,
    rows: &[Row],
    hit: Point<i32>,
  ) -> Result<ActionOutcome, Never> {
    Ok(match self {
      Self::Seek { row, frame } => {
        model.at = Some(row);
        model.beside = Beside::No;

        let Ok(landed) = sought_under(rows, row, (hit, frame));

        let Ok(()) = tapped_for_seek(rows, model, row, landed);

        ActionOutcome::Stay
      }
      Self::Slider { row, frame } => {
        model.at = Some(row);
        model.beside = Beside::No;

        let on_the_track = Point {
          x: hit.x,
          y: frame.origin.y,
        };
        let Ok(_moved) = slide(
          rows,
          row,
          (Press::Tap(on_the_track), frame),
          &mut model.adjustment,
        );
        let Ok(()) = keep_adjustment(&mut model.adjustment);

        ActionOutcome::Stay
      }
      Self::Picker { row, frame } => {
        let on_the_picker = Point {
          x: hit.x,
          y: frame.origin.y,
        };
        let Ok(()) = press_picker(model, rows, row, (Press::Tap(on_the_picker), frame));

        ActionOutcome::Stay
      }
    })
  }
}

impl PageHit {
  fn tap(self, model: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
    Ok(match self {
      Self::Tab(which) => {
        let Ok(()) = stood_on(model, which);

        ActionOutcome::Stay
      }
      Self::More(step) => {
        let Ok(_turned) = apply_meaning(model, Meaning::Tab(step), rows);

        ActionOutcome::Stay
      }
      Self::Search => {
        let Ok(()) = model.focus_search(SearchFocus::Input);

        ActionOutcome::Stay
      }
    })
  }
}

impl PanelHit {
  fn tap(self, model: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
    match self {
      Self::Answer(which) => answered(model, rows, Activation::At(which)),
      Self::Back => Self::back(model, rows),
      Self::Reveal => {
        let Ok(()) = toggle_secret(model);
        Ok(ActionOutcome::Stay)
      }
    }
  }

  fn back(model: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
    model.leaving = Leaving::No;

    Ok(match (model.framing, &model.asking, &model.sure) {
      (Framing::Window, Some(_), _) => return request_close(model),
      (_, None, None) => {
        let Ok(said) = apply_meaning(model, Meaning::Close, rows);
        let Ok(gone) = carried_out(model, rows, said);

        gone
      }
      (Framing::Card | Framing::Compact, Some(_), _) | (_, None, Some(_)) => {
        model.asking = None;
        let Ok(()) = cancel_confirmation(model);
        ActionOutcome::Stay
      }
    })
  }
}

fn tapped_for_seek(
  rows: &[Row],
  model: &mut CardModel,
  row: u32,
  landed: Option<f64>,
) -> Result<(), Never> {
  match landed {
    Some(fraction) => {
      let Ok(()) = sought(model, rows, row, fraction);
    }
    None => {}
  }

  Ok(())
}

fn tapped_stay(
  rows: &[Row],
  model: &mut CardModel,
  away: Covers,
) -> Result<ActionOutcome, Never> {
  Ok(match (away, &model.asking, &model.sure) {
    (Covers::No, _, _) => ActionOutcome::Stay,
    (Covers::Yes, Some(_), _) | (Covers::Yes, None, Some(_)) => {
      model.asking = None;
      let Ok(()) = cancel_confirmation(model);

      ActionOutcome::Stay
    }
    (Covers::Yes, None, None) => {
      let Ok(said) = apply_meaning(model, Meaning::Close, rows);
      let Ok(gone) = carried_out(model, rows, said);

      gone
    }
  })
}

fn answered(
  state: &mut CardModel,
  rows: &[Row],
  activation: Activation<u32>,
) -> Result<ActionOutcome, Never> {
  let Ok(answer) = activation.resolve(|| state.sure.as_ref().map(|sure| sure.at), Some);

  match answer {
    Some(which) => took(state, rows, which),
    None => Ok(ActionOutcome::Stay),
  }
}

fn with_tasks_of_its_own(
  drawing: impl FnOnce(Actor<Tasks>) -> Result<(), Never>,
) -> Result<(), Never> {
  let booted = match crate::background_work::PROCESS_JOBS.run(console_actor::boot::<Tasks, _>(()))
  {
    Ok(booted) => booted,
    Err(fault) => {
      console_core_logging::warn!(
        "console-panel: nothing to keep what a press starts in, so nothing is drawn: {fault}"
      );

      return Ok(());
    }
  };
  let console_actor::Booted {
    actor,
    scope,
    effects: _nothing_runs_before_a_press,
  } = booted;
  let Ok(()) = drawing(actor);

  crate::background_work::PROCESS_JOBS.run(scope.close())
}

fn serve(
  (who, start): (&str, Option<&str>),
  (build, tasks): (crate::card::Build, Actor<Tasks>),
  framing: Framing,
  shut: CloseWatch,
  reported: Reported,
) -> Result<(), Never> {
  let mut reported_2 = reported;
  let waking = match crate::frames::WakeReceiver::open() {
    Ok(waking) => waking,
    Err(fault) => {
      console_core_logging::warn!("console-panel: cannot create a wake queue: {fault}");
      return Ok(());
    }
  };
  serving(
    (who, start),
    (build, tasks),
    framing,
    (shut, &waking),
    &mut reported_2,
  )
}

fn built(build: crate::card::Build) -> Result<Vec<Page>, Never> {
  let pages = build();
  let Ok(()) = crate::opening::mark("built");

  Ok(pages)
}

fn first_drawn(rows: u64) -> Result<(), Never> {
  let Ok(running) = crate::opening::running();

  match running {
    crate::opening::Running::Yes => {}
    crate::opening::Running::No => return Ok(()),
  }

  let Ok(()) = crate::opening::counted("rows", rows);
  let Ok(()) = crate::opening::mark("frame");

  crate::opening::finish()
}

enum FirstFrame {
  Hosted(DrawingSender),
  Submitted(Vec<Shape>),
  LocalPicker,
  Modal,
  Reported,
}

impl FirstFrame {
  fn draw<Context, Fault>(
    &mut self,
    context: &mut Context,
    draw: impl FnOnce(&mut Context, Option<DrawingSender>) -> Result<(), Fault>,
    mark_picker: impl FnOnce(&mut Context) -> Result<(), Never>,
  ) -> Result<(), Fault> {
    match std::mem::replace(self, Self::Reported) {
      Self::Hosted(finished) => draw(context, Some(finished)),
      Self::LocalPicker => {
        let drawn = draw(context, None);
        drawn?;
        let Ok(()) = mark_picker(context);

        Ok(())
      }
      Self::Reported | Self::Modal | Self::Submitted(_) => draw(context, None),
    }
  }
}

struct Reported {
  first_frame: FirstFrame,
  preparation: Option<Preparing>,
  marks: Option<MeasuredMarks>,
  backdrop: feedback::Backdrop,
  tells: Option<String>,
  presses: u64,
  told_presses: u64,
  keyboard: KeyboardFocus,
  told_keyboard: KeyboardFocus,
}

fn tell(
  state: &State,
  panelled: &Panelled,
  room: (i32, i32),
  presses: u64,
  reported: &mut Reported,
) -> Result<(), Never> {
  let path = match reported.tells.as_deref() {
    Some(path) => path,
    None => return Ok(()),
  };
  let Ok(told) = what_it_drew(state, panelled, &state.rows, room);
  let told_2 = description::Description {
    presses,
    keyboard: reported.keyboard,
    ..told
  };
  let Ok(()) = description::wrote(&told_2, Some(path));

  reported.told_presses = presses;
  reported.told_keyboard = reported.keyboard;

  Ok(())
}

fn in_front(page: Option<&Page>) -> Result<(), Never> {
  let Ok(owner) = crate::whose::name();
  let Ok(reported) = settings_tab(&owner, page.map(|shown| shown.title.as_str()));
  let title = match reported {
    Some(active) => active,
    None => return Ok(()),
  };

  match console_core_state_machine::portable::Effect::run(
    console_onscreen::write_tab(title),
    &mut (LocalPlaces, LocalFiles),
  ) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!(
      "console-panel: the tab in front could not be written down: {fault}"
    ),
  }

  Ok(())
}

fn settings_tab<'a>(owner: &str, title: Option<&'a str>) -> Result<Option<&'a str>, Never> {
  let Ok(settings) = console_core_internal_programs::InternalProgram::SettingsPanel.name();

  Ok((owner == settings).then_some(title).flatten())
}

fn entered(state: &mut CardModel) -> Result<ActionOutcome, Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let arrive = page.and_then(|page_2| page_2.entered.clone());

  match arrive {
    Some(arrive_2) => effects::dispatch(state, &[], effects::Source::Page, |showing, _| {
      arrive_2(showing)
    }),
    None => Ok(ActionOutcome::Stay),
  }
}

fn serving(
  (who, start): (&str, Option<&str>),
  (build, tasks): (crate::card::Build, Actor<Tasks>),
  framing: Framing,
  (shut, waking): (CloseWatch, &crate::frames::WakeReceiver),
  reported: &mut Reported,
) -> Result<(), Never> {
  let Ok(()) = crate::whose::set_owner(who);

  let Ok(opening) = open_panel(build, tasks, start, framing, reported);
  let (mut surface, mut state, palette) = match opening {
    Some(ready) => ready,
    None => return Ok(()),
  };

  let Ok(launch) = crate::opening::launch();
  match launch {
    Some(stamp) => {
      let Ok(()) = surface.opening_from(stamp);
    }
    None => {}
  }

  let Ok(shortcuts) = crate::keys::for_application(who);
  state.shortcuts = Some(shortcuts);
  let Ok(()) = crate::opening::mark("surface");
  let preview = present_preview(
    &mut surface,
    &state,
    palette.colors,
    reported,
    (&shut, waking),
  );
  let OpeningPreview {
    submitted,
    panelled,
    preview_rows,
  } = match preview {
    Ok(Some(ready)) => ready,
    Ok(None) => return Ok(()),
    Err(fault) => {
      console_core_logging::warn!("console-panel: presenting the prepared opening: {fault}");
      return Ok(());
    }
  };

  let Ok(()) = crate::arrivals::follow();
  let Ok(marks_measured) = serving_marks_measured(reported);
  let Ok(()) = crate::opening::mark("fonts");
  let Ok(none) = InFront::none();
  let Ok(accessibility) = accessibility::Bridge::new(who);
  let Ok(frame) = frame_target::Frame::initialize(&submitted, None);
  let Ok(reads) = RowRefresh::new();
  let turning = Turning {
    surface,
    palette,
    accessibility,
    state,
    frame: frame.state,
    front: none,
    rows_of: None,
    preview_rows,
    reads,
    row_reader: RowReader::default(),
    stale: Stale::No,
    dirty: Dirty::Yes,
    sized_for: None,
    measured_tabs: Vec::new(),
    measured_rows: RefCell::new(BTreeMap::new()),
    fits: 1,
    panelled,
    hover: Hover::default(),
    pending_animation: crate::frames::FrameReceived::No,
    finger: None,
    reported,
  };
  let still = Still {
    shut: &shut,
    marks_measured,
    waking,
  };

  run_surface(turning, still)
}

fn open_panel(
  build: crate::card::Build,
  tasks: Actor<Tasks>,
  start: Option<&str>,
  framing: Framing,
  reported: &mut Reported,
) -> Result<Option<(Surface, State, theme::Snapshot)>, Never> {
  let pending = match request_surface(framing, reported) {
    Ok(surface) => surface,
    Err(fault) => {
      console_core_logging::warn!("console-panel: no surface: {fault}");

      return Ok(None);
    }
  };

  let Ok(pages) = built(build);
  let Ok(chosen_framing) = serving_chosen_framing(framing, &pages);
  let palette = match LocalPalette::run(theme::Snapshot::load()) {
    Ok(loaded) => loaded,
    Err(why) => {
      console_core_logging::warn!("console-panel: no palette: {why}");

      return Ok(None);
    }
  };

  let Ok(state) = opened_on(pages, start, chosen_framing, tasks.clone());
  configured_panel(pending, chosen_framing, state, palette)
}

fn configured_panel(
  pending: PendingSurface,
  chosen_framing: Framing,
  state: State,
  palette: theme::Snapshot,
) -> Result<Option<(Surface, State, theme::Snapshot)>, Never> {
  let surface = match pending.configured(chosen_framing) {
    Ok(surface) => surface,
    Err(fault) => {
      console_core_logging::warn!("console-panel: configuring the surface: {fault}");
      return Ok(None);
    }
  };

  Ok(Some((surface, state, palette)))
}

struct OpeningPreview {
  submitted: Option<frame_target::Target>,
  panelled: Panelled,
  preview_rows: Option<Vec<Row>>,
}

fn present_preview(
  surface: &mut Surface,
  state: &State,
  colors: Wearing,
  reported: &mut Reported,
  (shut, waking): (&CloseWatch, &crate::frames::WakeReceiver),
) -> Result<Option<OpeningPreview>, console_draw_surface::SurfaceError> {
  let Ok(initial_target) = frame_target::Target::current(surface);
  let Ok(preview_rows) = serving_preview_rows(reported, state);
  let initial = prepared_opening(surface, state, colors, reported, preview_rows.as_deref())?;
  let ready = finish_preview(surface, initial, initial_target, (shut, waking))?;
  Ok(ready.map(|(submitted, panelled)| OpeningPreview {
    submitted,
    panelled,
    preview_rows,
  }))
}

fn finish_preview(
  surface: &mut Surface,
  initial: Option<Panelled>,
  initial_target: Option<frame_target::Target>,
  (shut, waking): (&CloseWatch, &crate::frames::WakeReceiver),
) -> Result<Option<(Option<frame_target::Target>, Panelled)>, console_draw_surface::SurfaceError>
{
  let (submitted, panelled) = match initial {
    Some(preview) => {
      let Ok(clock) = console_waiting::clock::LiveClock::started();

      let stop = dispatch_opening(surface, shut, waking, &clock)?;

      match stop {
        StopRequest::Open => {}
        StopRequest::Requested => return Ok(None),
      }

      (initial_target, preview)
    }
    None => (
      None,
      Panelled {
        shapes: Vec::new(),
        touching: Vec::new(),
        moving: None,
        scrollbar: None,
      },
    ),
  };

  Ok(Some((submitted, panelled)))
}

fn serving_chosen_framing(framing: Framing, pages: &Vec<Page>) -> Result<Framing, Never> {
  Ok(match (framing, pages.as_slice()) {
    (Framing::Card, [page]) => match page.extent {
      crate::page::Extent::Standard => Framing::Card,
      crate::page::Extent::Compact => Framing::Compact,
    },
    (mode, _) => mode,
  })
}

fn serving_preview_rows(
  reported: &mut Reported,
  state: &State,
) -> Result<Option<Vec<Row>>, Never> {
  match &reported.preparation {
    Some(preparation) => preparation.read_preview(state),
    None => Ok(None),
  }
}

fn serving_marks_measured(reported: &mut Reported) -> Result<MeasuredMarks, Never> {
  Ok(match reported.marks {
    Some(prepared) => prepared,
    None => measure_marks()?,
  })
}

fn run_surface(turning: Turning<'_>, still: Still<'_>) -> Result<(), Never> {
  match console_core_iteration::iterate(turning, |turning_2| turned(turning_2, still)) {
    Ok(Some(work)) => {
      let Ok(()) = work.run();
    }
    Ok(None) => {}
    Err(fault) => console_core_logging::warn!("console-panel: the event loop stopped: {fault:?}"),
  }

  Ok(())
}

#[doc = "Dispatch first-presentation feedback ahead of layout within one bounded wait."]
fn dispatch_opening(
  surface: &mut Surface,
  shut: &CloseWatch,
  waking: &crate::frames::WakeReceiver,
  clock: &impl console_waiting::clock::Clock,
) -> Result<StopRequest, console_draw_surface::SurfaceError> {
  const FEEDBACK_BUDGET: Duration = Duration::from_millis(17);

  let stopped = console_core_iteration::iterate(surface, |drawing_surface| {
    let Ok(stop) = shut.stop();
    let Ok(drawing) = drawing_surface.drawing_status();
    let Ok(elapsed) = clock.elapsed();
    let remaining = FEEDBACK_BUDGET
      .checked_sub(elapsed)
      .reject(|delay| delay.is_zero());

    match (stop, drawing, remaining) {
      (StopRequest::Requested, _, _)
      | (StopRequest::Open, DrawingStatus::Ready, _)
      | (StopRequest::Open, DrawingStatus::AwaitingFeedback, None) => {
        Ok(console_core_iteration::Step::Halt(Ok(stop)))
      }
      (StopRequest::Open, DrawingStatus::AwaitingFeedback, Some(delay)) => {
        await_frame(drawing_surface, waking, delay)
      }
    }
  });

  match stopped {
    Ok(outcome) => outcome,
    Err(_endless) => Ok(StopRequest::Open),
  }
}

fn await_frame<'a>(
  surface: &'a mut Surface,
  waking: &crate::frames::WakeReceiver,
  delay: Duration,
) -> Result<
  console_core_iteration::Step<
    &'a mut Surface,
    Result<StopRequest, console_draw_surface::SurfaceError>,
  >,
  Never,
> {
  let Ok(descriptor) = waking.descriptor();

  match surface.perform(Surface::wait(&[descriptor], Some(delay))) {
    Ok(()) => {
      let Ok(_opening_can_only_be_woken_to_close) = waking.state();
      Ok(console_core_iteration::Step::Again(surface))
    }
    Err(fault) => Ok(console_core_iteration::Step::Halt(Err(fault))),
  }
}

#[doc = "Only replay the tab strip and loading message for a computed page without a preview."]
fn opening_identity(state: &State) -> Result<Option<prepared::Identity>, Never> {
  match (state.framing, state.opened) {
    (Framing::Window, _) | (_, Opened::Expanded) => return Ok(None),
    (Framing::Card | Framing::Compact, Opened::No) => {}
  }

  let Ok(current) = nth(&state.pages, state.here);
  let page = match current {
    Some(page) => page,
    None => return Ok(None),
  };

  page_identity(state, page)
}

fn page_identity(state: &State, page: &Page) -> Result<Option<prepared::Identity>, Never> {
  use crate::page::{OpeningRead, Rows};

  match (state.pages.as_slice(), page.opening) {
    ([_], Some(identity)) => return Ok(Some(prepared::Identity::Fixed(identity))),
    (_, _) => {}
  }

  match (
    state.framing,
    &page.rows,
    page.opening_read,
    &page.meanwhile,
    &page.entered,
    &page.sought,
    state.rows.as_slice(),
  ) {
    (Framing::Card, Rows::Computed(_), OpeningRead::Immediate, None, None, None, []) => {}
    _ => return Ok(None),
  }

  let loading = state
    .pages
    .iter()
    .all(|tab| matches!((&tab.tab_updates, &tab.adjacent), (None, None)));

  Ok(loading.then(|| prepared::Identity::Loading {
    tabs: state.pages.iter().map(|tab| tab.title.clone()).collect(),
    selected: state.here,
  }))
}

fn fixed_appearance(
  state: &State,
  logical: Size<u32>,
  wearing: Wearing,
) -> Result<Option<prepared::Appearance>, Never> {
  let Ok(opening) = opening_identity(state);
  let Ok(candidate) = match (opening, state.opened, state.framing) {
    (None, Opened::No, Framing::Card | Framing::Compact) => {
      prepared::preview_identity(state, &state.rows)
    }
    (identity, _, _) => Ok(identity),
  };
  Ok(candidate.map(|identity| prepared::Appearance {
    identity,
    framing: state.framing,
    logical,
    wearing,
  }))
}

fn prepared_opening(
  surface: &mut Surface,
  state: &State,
  wearing: Wearing,
  reported: &mut Reported,
  preview_rows: Option<&[Row]>,
) -> Result<Option<Panelled>, console_draw_surface::SurfaceError> {
  match &mut reported.first_frame {
    FirstFrame::Submitted(shapes) => {
      let panel = Panelled {
        shapes: std::mem::take(shapes),
        touching: Vec::new(),
        moving: None,
        scrollbar: None,
      };
      reported.first_frame = FirstFrame::Reported;
      reported.preparation = None;
      return Ok(Some(panel));
    }
    FirstFrame::Hosted(_) => {}
    FirstFrame::Reported | FirstFrame::Modal | FirstFrame::LocalPicker => return Ok(None),
  }

  let Ok(logical) = surface.logical();
  let Ok(candidate) = prepared_appearance(logical, state, wearing, preview_rows);

  match candidate {
    Some(key) => reported.present_opening(surface, key),
    None => Ok(None),
  }
}

fn prepared_appearance(
  logical: Option<Size<u32>>,
  state: &State,
  wearing: Wearing,
  preview_rows: Option<&[Row]>,
) -> Result<Option<prepared::Appearance>, Never> {
  let size = match logical {
    Some(size) => size,
    None => return Ok(None),
  };

  match preview_rows {
    Some(rows) => {
      let Ok(preview) = prepared::preview_identity(state, rows);
      Ok(preview.map(|identity| prepared::Appearance {
        identity,
        logical: size,
        wearing,
        framing: state.framing,
      }))
    }
    None => fixed_appearance(state, size, wearing),
  }
}

impl Reported {
  fn present_opening(
    &mut self,
    surface: &mut Surface,
    key: prepared::Appearance,
  ) -> Result<Option<Panelled>, console_draw_surface::SurfaceError> {
    let preparation = match self.preparation.as_mut() {
      Some(preparation) => preparation,
      None => return Ok(None),
    };
    let previous = std::mem::replace(&mut self.first_frame, FirstFrame::Reported);
    let mut finished = match previous {
      FirstFrame::Hosted(sender) => Some(sender),
      other @ (FirstFrame::LocalPicker
      | FirstFrame::Modal
      | FirstFrame::Reported
      | FirstFrame::Submitted(_)) => {
        self.first_frame = other;
        return Ok(None);
      }
    };
    let ready = preparation.preview(surface, key, &mut finished)?;
    self.first_frame = finished.map_or(FirstFrame::Reported, FirstFrame::Hosted);

    self.finish_opening(ready)
  }

  fn finish_opening(
    &mut self,
    ready: Option<prepared::Preview>,
  ) -> Result<Option<Panelled>, console_draw_surface::SurfaceError> {
    match ready {
      Some(opening) => {
        self.preparation = None;

        let Ok(()) = opening.record();

        Ok(Some(opening.panel))
      }
      None => Ok(None),
    }
  }
}

enum PendingSurface {
  Spare(Configuring),
  New(Surface),
}

impl PendingSurface {
  fn configured(self, framing: Framing) -> Result<Surface, console_draw_surface::SurfaceError> {
    match self {
      Self::Spare(Configuring(mut surface)) => match surface.perform(Surface::configured()) {
        Ok(()) => {
          let Ok(()) = crate::opening::counted("prepared_connection", 1);
          Ok(surface)
        }
        Err(fault) => {
          console_core_logging::debug!("reconnecting the panel to Wayland: {fault}");
          let replacement = new_surface(framing, Keyboard::OnDemand)?;
          Self::configure_new(replacement)
        }
      },
      Self::New(surface) => Self::configure_new(surface),
    }
  }

  fn configure_new(mut surface: Surface) -> Result<Surface, console_draw_surface::SurfaceError> {
    surface.perform(Surface::configured())?;
    Ok(surface)
  }
}

fn request_surface(
  framing: Framing,
  reported: &mut Reported,
) -> Result<PendingSurface, console_draw_surface::SurfaceError> {
  let connected = reported
    .preparation
    .as_mut()
    .and_then(|preparation| preparation.connected.take());
  let keyboard = match reported.first_frame {
    FirstFrame::Modal => Keyboard::Takes,
    FirstFrame::Hosted(_)
    | FirstFrame::Submitted(_)
    | FirstFrame::LocalPicker
    | FirstFrame::Reported => Keyboard::OnDemand,
  };

  match connected {
    Some(pending) => Ok(PendingSurface::Spare(pending)),
    None => new_surface(framing, keyboard).map(PendingSurface::New),
  }
}

fn new_surface(
  framing: Framing,
  keyboard: Keyboard,
) -> Result<Surface, console_draw_surface::SurfaceError> {
  let mut surface = Surface::run(Surface::connect())?;
  let Ok(()) = surface.accept_context_presses();

  match framing {
    Framing::Card | Framing::Compact => {
      let Ok(whose) = crate::whose::name();
      let Ok(wanted) = covering(whose, keyboard);
      surface.perform(Surface::request_layer(&wanted))?;
    }
    Framing::Window => {
      let Ok(window) = windowed();
      surface.perform(Surface::request_window(&window))?;
    }
  }

  Ok(surface)
}

struct Turning<'a> {
  surface: Surface,
  palette: theme::Snapshot,
  accessibility: accessibility::Bridge,
  state: State,
  frame: frame_target::Frame,
  front: InFront,
  rows_of: Option<u32>,
  preview_rows: Option<Vec<Row>>,
  reads: RowRefresh,
  row_reader: RowReader,
  stale: Stale,
  dirty: Dirty,
  sized_for: Option<(Size<u32>, u32)>,
  measured_tabs: Vec<MeasuredTab>,
  measured_rows: RowMeasurements,
  fits: u32,
  panelled: Panelled,
  hover: Hover<PointerFeedback>,
  pending_animation: crate::frames::FrameReceived,
  finger: Option<Touch>,
  reported: &'a mut Reported,
}

#[derive(Clone, Copy)]
struct Still<'a> {
  shut: &'a CloseWatch,
  marks_measured: MeasuredMarks,
  waking: &'a crate::frames::WakeReceiver,
}

fn turned<'a>(
  mut turning: Turning<'a>,
  still: Still<'_>,
) -> Result<console_core_iteration::Step<Turning<'a>, Option<AfterClose>>, Never> {
  let Ok(outcome) = turn_once(&mut turning, still);

  Ok(match outcome {
    ActionOutcome::Close => {
      let Ok(answer) = turned_for_close(&mut turning);

      match answer {
        ActionOutcome::Stay => {
          turning.dirty = Dirty::Yes;
          return Ok(console_core_iteration::Step::Again(turning));
        }
        ActionOutcome::Close => {}
      }

      let Ok(work) = turning
        .state
        .model
        .dismiss(&mut turning.surface, |surface| {
          surface.perform(Surface::hide())
        });
      console_core_iteration::Step::Halt(work)
    }
    ActionOutcome::Stay => console_core_iteration::Step::Again(turning),
  })
}

fn turned_for_close<'a>(turning: &mut Turning<'a>) -> Result<ActionOutcome, Never> {
  let Ok(request) = turning.surface.take_window_close_request();

  match request {
    console_draw_surface::WindowCloseRequest::Pending => request_close(&mut turning.state),
    console_draw_surface::WindowCloseRequest::Absent => Ok(ActionOutcome::Close),
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PageVisit {
  Entering,
  Continuing,
}

impl From<bool> for PageVisit {
  fn from(entered: bool) -> Self {
    match entered {
      true => Self::Entering,
      false => Self::Continuing,
    }
  }
}

fn update_row_presentation(
  state: &mut State,
  reading: Option<&Reading>,
  dirty: &mut Dirty,
) -> Result<(), Never> {
  let presentation = match (reading, state.rows.as_slice()) {
    (Some(_), []) => RowPresentation::Loading,
    (None, _) | (Some(_), [_, ..]) => RowPresentation::Rows,
  };

  match Dirty::from(state.row_presentation != presentation) {
    Dirty::Yes => {
      state.row_presentation = presentation;
      *dirty = Dirty::Yes;
    }
    Dirty::No => {}
  }

  Ok(())
}

enum PagePreparation {
  Close,
  Display(PageVisit, DeferredRows),
}

impl PageVisit {
  fn begin(self, model: &mut CardModel) -> Result<ActionOutcome, Never> {
    match self {
      Self::Entering => entered(model),
      Self::Continuing => Ok(ActionOutcome::Stay),
    }
  }
}

fn prepare_page(turning: &mut Turning<'_>, growth: TabGrowth) -> Result<PagePreparation, Never> {
  let Turning {
    state,
    frame,
    front,
    rows_of,
    preview_rows,
    reads,
    stale,
    dirty,
    measured_rows,
    ..
  } = turning;

  let Ok(visit) = prepare_visit(growth, state, rows_of);
  let Ok(outcome) = visit.begin(&mut state.model);

  match outcome {
    ActionOutcome::Close => return Ok(PagePreparation::Close),
    ActionOutcome::Stay => {}
  }

  let Ok(page) = nth(&state.model.pages, state.model.here);
  let Ok(()) = front.observe(page, stale);
  match (visit, page) {
    (PageVisit::Entering, Some(shown)) => {
      let Ok(()) = shown.subscription_gap();
    }
    (PageVisit::Continuing, _) | (PageVisit::Entering, None) => {}
  }
  let Ok(visible) = frame.visible();
  let Ok(defer_rows) = DeferredRows::for_page(state.framing, visible, page);

  match visit {
    PageVisit::Continuing => {}
    PageVisit::Entering => {
      let Ok(()) = front
        .watching
        .select(page.and_then(|shown| shown.watch.as_ref()));
      let Ok(()) = in_front(page);
      let Ok(first) = preview_rows.take().map_or_else(|| meanwhile(page), Ok);
      let Ok(()) = state.install_rows(first);

      state.model.at = state.at.or_else(|| {
        let Ok(first_focus) = first_selectable_row(&state.rows);
        first_focus
      });

      measured_rows.get_mut().clear();
      *rows_of = Some(state.here);
      let Ok(()) = reads.leave();
      *stale = Stale::Yes;
      *dirty = Dirty::Yes;
    }
  }

  Ok(PagePreparation::Display(visit, defer_rows))
}

fn prepare_visit(
  growth: TabGrowth,
  state: &mut State,
  rows_of: &mut Option<u32>,
) -> Result<PageVisit, Never> {
  Ok(match growth {
    TabGrowth::Grew => PageVisit::Entering,
    TabGrowth::Unchanged => PageVisit::from(*rows_of != Some(state.here)),
  })
}

fn turn_once(turning: &mut Turning<'_>, still: Still<'_>) -> Result<ActionOutcome, Never> {
  let Ok(readiness) = surface_readiness(turning, still);
  let logical = match readiness {
    SurfaceReadiness::Ready(size) => size,
    SurfaceReadiness::Waiting => return Ok(ActionOutcome::Stay),
    SurfaceReadiness::Closed => return Ok(ActionOutcome::Close),
  };
  let Ok(layout) = measure_turn(turning, logical);
  let Ok(preparation) = prepare_page(turning, layout.growth);

  match preparation {
    PagePreparation::Close => Ok(ActionOutcome::Close),
    PagePreparation::Display(visit, timing) => turning.display(&layout, still, visit, timing),
  }
}

impl Turning<'_> {
  fn refresh_rows(&mut self) -> Result<(), Never> {
    self.reads.update(
      &mut self.state,
      &mut self.row_reader,
      &mut self.stale,
      &mut self.dirty,
    )
  }

  fn prepare_rows(&mut self, timing: DeferredRows) -> Result<(), Never> {
    match timing {
      DeferredRows::ReadNow => {
        let Ok(()) = self.refresh_rows();
      }
      DeferredRows::AfterFirstFrame => {}
    }

    let Ok(changes) = self.state.refresh_task_rows();

    match changes {
      Dirty::Yes => self.dirty = Dirty::Yes,
      Dirty::No => {}
    }

    Ok(())
  }

  fn display(
    &mut self,
    layout: &TurnLayout,
    still: Still<'_>,
    visit: PageVisit,
    timing: DeferredRows,
  ) -> Result<ActionOutcome, Never> {
    let Ok(()) = self.prepare_rows(timing);
    let Ok(stop) = still.shut.stop();

    match stop {
      StopRequest::Requested => return Ok(ActionOutcome::Close),
      StopRequest::Open => {}
    }

    let Ok(room) = scroll_room(&self.state, &layout.card);
    let Ok(()) = self.state.measure_rows(&layout.card, still.marks_measured);
    let Ok(pending) = self.reads.pending();
    let Ok(()) = update_row_presentation(&mut self.state, pending, &mut self.dirty);
    let presentation = presentation::Presentation {
      layout,
      visit,
      room,
      marks: still.marks_measured,
    };
    let change = match self.present(presentation) {
      Ok(change) => change,
      Err(fault) => {
        console_core_logging::warn!("console-panel: the frame could not be drawn: {fault}");
        return Ok(ActionOutcome::Close);
      }
    };

    let Ok(()) = timing.after_presentation(self);
    let Ok(pending) = self.reads.pending();
    match (pending, self.state.row_presentation) {
      (None, RowPresentation::Rows) => {
        let Ok(()) = self.surface.targets_ready();
      }
      (Some(_), _) | (None, RowPresentation::Loading) => {}
    }

    handle_input(self, layout, room, change, still.waking)
  }
}

impl DeferredRows {
  fn after_presentation(self, turning: &mut Turning<'_>) -> Result<(), Never> {
    match self {
      Self::AfterFirstFrame => turning.refresh_rows(),
      Self::ReadNow => Ok(()),
    }
  }
}

struct TurnLayout {
  target: frame_target::Target,
  surface_size: Size<i32>,
  card: Card,
  growth: TabGrowth,
}

fn tab_layout(pages: &[Page], card: &Card, width: u32) -> Result<(Vec<MeasuredTab>, u32), Never> {
  let Ok(spent) = spent();
  let room = strip::room(strip::Card {
    width: card.width,
    spent,
  })?;

  let Ok(tabs) = measure_tabs(pages, width);
  let Ok(cell) = widest_tab(&tabs);
  let Ok(fitting_tabs) = strip::fits(room, cell);

  Ok((tabs, fitting_tabs))
}

fn measure_turn(turning: &mut Turning<'_>, logical: Size<u32>) -> Result<TurnLayout, Never> {
  let Turning {
    surface,
    state,
    frame,
    rows_of,
    dirty,
    sized_for,
    measured_tabs,
    measured_rows,
    fits,
    ..
  } = turning;

  let Ok(target) = frame_target::Target::at(surface, logical);
  let Ok(geometry) = frame_target::Frame::handle(
    *frame,
    frame_target::Request::Display(target, frame_target::Scene::Same),
  );

  match geometry.effect.map(|_| Dirty::Yes) {
    Some(redraw) => *dirty = redraw,
    None => {}
  }

  let Ok(surface_size) = sized(logical);
  let Ok(card) = card_taking(surface, &surface_size, state.opened, state.framing);
  let card_wide_u32 = fitted::<i32, u32>(card.width)?;

  let Ok(changed) = update_tabs(&mut state.model);
  let Ok(growth) = measure_changed(state, rows_of, changed);
  let sizing = (logical, card_wide_u32);

  match (growth, *sized_for == Some(sizing)) {
    (TabGrowth::Unchanged, true) => {}
    (TabGrowth::Grew, _) | (TabGrowth::Unchanged, false) => {
      let Ok((tabs, fitting_tabs)) = tab_layout(&state.pages, &card, card_wide_u32);
      *measured_tabs = tabs;
      *fits = fitting_tabs;
      measured_rows.get_mut().clear();
      *sized_for = Some(sizing);
      *dirty = Dirty::Yes;
    }
  }

  Ok(TurnLayout {
    target,
    surface_size,
    card,
    growth,
  })
}

fn measure_changed(
  state: &mut State,
  rows_of: &mut Option<u32>,
  changed: TabGrowth,
) -> Result<TabGrowth, Never> {
  match changed {
    TabGrowth::Grew => Ok(changed),
    TabGrowth::Unchanged => extend_tabs(&mut state.model, *rows_of),
  }
}

enum SurfaceReadiness {
  Ready(Size<u32>),
  Waiting,
  Closed,
}

fn surface_readiness(
  turning: &mut Turning<'_>,
  still: Still<'_>,
) -> Result<SurfaceReadiness, Never> {
  let Ok(stop) = still.shut.stop();
  let Ok(closed) = turning.surface.closed();

  match (stop, closed) {
    (StopRequest::Requested, _) | (_, console_draw_surface::Closed::Yes) => {
      return Ok(SurfaceReadiness::Closed);
    }
    (StopRequest::Open, console_draw_surface::Closed::No) => {}
  }

  match turning.surface.logical() {
    Ok(Some(logical)) => return Ok(SurfaceReadiness::Ready(logical)),
    Ok(None) => {}
    Err(_closed) => return Ok(SurfaceReadiness::Closed),
  }

  let Ok(descriptor) = still.waking.descriptor();

  surface_readiness_with_descriptor(turning, still, descriptor)
}

fn surface_readiness_with_descriptor(
  turning: &mut Turning<'_>,
  still: Still<'_>,
  descriptor: std::os::fd::BorrowedFd<'_>,
) -> Result<SurfaceReadiness, Never> {
  match turning.surface.perform(Surface::wait(&[descriptor], None)) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("console-panel: waiting for the initial size: {fault}");

      return Ok(SurfaceReadiness::Closed);
    }
  }

  let Ok(woken) = still.waking.state();

  match woken.rows {
    crate::frames::FrameReceived::Yes => turning.stale = Stale::Yes,
    crate::frames::FrameReceived::No => {}
  }

  turning.dirty = Dirty::Yes;

  Ok(SurfaceReadiness::Waiting)
}

fn observe_hover(
  surface: &Surface,
  panelled: &Panelled,
  rows: &[Row],
  finger: Option<&Touch>,
  hover: &mut Hover<PointerFeedback>,
) -> Result<(Option<Point<i32>>, Option<RepaintHover>), Never> {
  let Ok(position) = surface.pointer_pixel();
  let pointer = match finger {
    Some(touch) => match touch.dragged {
      Dragged::Yes => None,
      Dragged::No => {
        let Ok(current) = pointer_position(touch.latest);

        Some(current)
      }
    },
    None => position,
  };
  let Ok(hovered) = pointer_feedback(panelled, rows, pointer, finger);
  let Ok(feedback) = hover.observe(hovered);

  Ok((pointer, feedback))
}

fn hover_marker_start(drawn: &Panelled) -> Result<Option<u32>, Never> {
  let clip = drawn.shapes.iter().rev().find_map(|shape| match shape {
    Shape::Clip(clip) => Some(clip),
    Shape::Panel(_) | Shape::Text(_) | Shape::Picture(_) | Shape::Cropped(_) | Shape::Line(_) => {
      None
    }
  });
  let Ok(length) = fitted::<_, u32>(drawn.shapes.len());

  Ok(match (clip, &drawn.moving) {
    (Some(Clip::Lifted) | None, None) => Some(length),
    (Some(Clip::To { .. }), _) | (_, Some(_)) => None,
  })
}

#[derive(Clone, Copy)]
enum DeferredRows {
  AfterFirstFrame,
  ReadNow,
}

impl DeferredRows {
  fn for_page(framing: Framing, painted: Visible, page: Option<&Page>) -> Result<Self, Never> {
    let rows = page.map(|current| &current.rows);
    let fixed = page.and_then(|current| current.opening);
    let opening_read = page.map(|current| current.opening_read);

    Ok(match (framing, painted, rows, fixed, opening_read) {
      (
        _,
        Visible::NotYet,
        Some(crate::page::Rows::Computed(_)),
        _,
        Some(crate::page::OpeningRead::AfterFirstFrame),
      )
      | (Framing::Compact, Visible::NotYet, Some(crate::page::Rows::Computed(_)), _, _)
      | (Framing::Card, Visible::NotYet, Some(crate::page::Rows::Computed(_)), Some(_), _) => {
        Self::AfterFirstFrame
      }
      (_, _, _, _, _) => Self::ReadNow,
    })
  }
}

fn record_position(state: &State) -> Result<(), Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let positions = match page.and_then(|visible| visible.positions.as_ref()) {
    Some(positions) => positions,
    None => return Ok(()),
  };
  let key = state.at.and_then(|at| {
    let Ok(row) = nth(&state.rows, at);
    row.and_then(|selected| selected.key.clone())
  });
  (positions.changed)(crate::page::PagePosition {
    key,
    scroll: state.scroll,
  });

  Ok(())
}

fn card_region(card: &Card) -> Result<Part, Never> {
  let Ok(width) = fitted::<i32, u32>(card.width);
  let Ok(height) = fitted::<i32, u32>(card.height);
  Ok(Part {
    at: Point {
      x: card.x,
      y: card.y,
    },
    size: Size { width, height },
  })
}

fn redraw_card(
  surface: &mut Surface,
  (state, panelled): (&State, &Panelled),
  (points, wearing, hover): (Size<u32>, Wearing, Option<PointerFeedback>),
  card: &Card,
  reported: &mut Reported,
) -> Result<(), console_draw_surface::standing::SurfaceError> {
  let Ok(()) = surface.resize(points);
  let Ok(part) = redraw_card_part(surface, state, panelled, card);

  let preparation = reported.preparation.take();
  let Ok(candidate) = match (&preparation, hover) {
    (Some(_), None) => fixed_appearance(state, points, wearing),
    (None, _) | (_, Some(_)) => Ok(None),
  };
  let Ok(rows) = fitted::<_, u64>(state.rows.len());
  let fixed =
    candidate.and_then(
      |appearance| match (&appearance.identity, state.row_presentation) {
        (prepared::Identity::Loading { .. }, RowPresentation::Rows) => None,
        (prepared::Identity::Loading { .. }, RowPresentation::Loading)
        | (prepared::Identity::Preview { .. }, _)
        | (prepared::Identity::Fixed(_), _) => Some(prepared::Fixed { appearance, rows }),
      },
    );
  let mut context = (surface, &mut reported.backdrop);
  let drawn = reported.first_frame.draw(
    &mut context,
    |(surface_2, backdrop), finished| {
      paint_card(
        surface_2,
        panelled,
        (points, part),
        (finished, preparation, fixed),
        backdrop,
      )
    },
    |(_surface, _backdrop)| crate::picker::mark_drawn(),
  );
  drawn?;
  let Ok(()) = first_drawn(rows);

  Ok(())
}

fn redraw_card_part(
  surface: &mut Surface,
  state: &State,
  panelled: &Panelled,
  card: &Card,
) -> Result<Option<Part>, Never> {
  let Ok(layer) = surface.layer_support();
  Ok(
    match (state.framing, state.opened, layer, &panelled.moving) {
      (Framing::Compact, Opened::No, console_draw_surface::LayerSupport::Available, _)
      | (Framing::Card, Opened::No, console_draw_surface::LayerSupport::Available, None) => {
        let Ok(region) = card_region(card);
        Some(region)
      }
      (Framing::Compact | Framing::Card, Opened::Expanded, _, _) => {
        let Ok(()) = surface.perform(Surface::clear_layer());
        None
      }
      (
        Framing::Compact | Framing::Card,
        Opened::No,
        console_draw_surface::LayerSupport::Unavailable,
        _,
      )
      | (Framing::Card, Opened::No, console_draw_surface::LayerSupport::Available, Some(_))
      | (Framing::Window, _, _, _) => None,
    },
  )
}

fn paint_card(
  surface: &mut Surface,
  panelled: &Panelled,
  (points, part): (Size<u32>, Option<Part>),
  (mut finished, preparation, fixed): (
    Option<DrawingSender>,
    Option<Preparing>,
    Option<prepared::Fixed>,
  ),
  backdrop: &mut feedback::Backdrop,
) -> Result<(), console_draw_surface::standing::SurfaceError> {
  match part {
    Some(region) => {
      let visible = paint_layer(
        surface,
        (region, panelled),
        (preparation, fixed),
        &mut finished,
        backdrop,
      )?;

      match visible {
        Visible::Yes => return Ok(()),
        Visible::NotYet => {}
      }
    }
    None => {}
  }

  let paint = |backdrop_3: &mut feedback::Backdrop, pixels: &mut [u8], device, _scale| {
    let frame = Frame { device, points };

    paint_with_feedback(
      backdrop_3,
      pixels,
      frame,
      feedback::Place::Window,
      &panelled.shapes,
    )
  };

  let draw = Surface::replace_with(finished, paint);

  console_draw_surface::Effect::run(draw, &mut (surface, backdrop))
}

fn paint_layer(
  surface: &mut Surface,
  (region, panelled): (Part, &Panelled),
  (preparation, fixed): (Option<Preparing>, Option<prepared::Fixed>),
  finished: &mut Option<DrawingSender>,
  backdrop: &mut feedback::Backdrop,
) -> Result<Visible, console_draw_surface::standing::SurfaceError> {
  match preparation {
    Some(ready) => ready.draw(surface, (region, panelled, fixed), finished),
    None => {
      let draw = Surface::replace_layer_on_backdrop_with(
        region,
        finished,
        |backdrop_2: &mut feedback::Backdrop, pixels, device, _scale| {
          let frame = Frame {
            device,
            points: region.size,
          };
          paint_with_feedback(
            backdrop_2,
            pixels,
            frame,
            feedback::Place::Layer(region),
            &panelled.shapes,
          )
        },
      );

      console_draw_surface::Effect::run(draw, &mut (surface, backdrop))
    }
  }
}

fn paint_with_feedback(
  backdrop: &mut feedback::Backdrop,
  pixels: &mut [u8],
  frame: Frame,
  place: feedback::Place,
  shapes: &[Shape],
) -> Result<(), Never> {
  match backdrop.paint(pixels, frame, place, shapes) {
    Ok(()) => {}
    Err(fault) => {
      pixels.fill(0);
      console_core_logging::warn!("console-panel: painting the card: {fault}");
    }
  }

  Ok(())
}

fn paint_region(
  pixels: &mut [u8],
  device: Size<u32>,
  (part, shapes): (Part, &[Shape]),
) -> Result<(), Never> {
  let frame = Frame {
    device,
    points: part.size,
  };

  match console_draw_painting::onto_region(pixels, frame, shapes, part.at) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("console-panel: painting the card region: {fault}"),
  }

  Ok(())
}

fn apply_rows(state: &mut State, read: Vec<Row>) -> Result<(), Never> {
  let Ok(()) = state.install_rows(read);

  let Ok(()) = asked_for(&state.rows);

  let Ok(page) = nth(&state.pages, state.here);

  match page
    .and_then(|page_2| page_2.positions.as_ref())
    .and_then(|positions| (positions.read)())
  {
    Some(position) => {
      let focused = position.key.as_deref().and_then(|key| {
        (0_u32..)
          .zip(&state.rows)
          .find_map(|(at, row)| (row.key.as_deref() == Some(key)).then_some(at))
      });

      match focused {
        Some(index) => state.at = Some(index),
        None => {}
      }

      state.scroll = position.scroll.max(0);
      state.reveal = Reveal::Scrolled;
      state.wheel = scrolling::Position::default();
    }
    ::core::option::Option::None => {}
  }

  apply_focus(state)
}

fn apply_focus(state: &mut State) -> Result<(), Never> {
  let Ok(focus) = match state.at {
    Some(at) => selectable_row(&state.rows, at),
    None => Ok(None),
  };

  let (at, beside) = match focus.map(|_| (state.at, state.beside)) {
    Some(current) => current,
    None => {
      let Ok(first) = first_selectable_row(&state.rows);
      (first, Beside::No)
    }
  };
  state.at = at;
  state.beside = beside;

  Ok(())
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::{
    WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
  };
  use console_core_atomic_writes::LocalFiles;
  use console_core_color::palette::{self, Wearing};
  use console_core_geometry::Size;
  use console_core_iteration::reject::*;
  use console_core_never::Never;
  use console_core_time::DurationArithmetic;

  use super::{RowPresentation, Selection, stage};
  use crate::page::{ActionOutcome, Aside, Handler, Page, Picture, Row, Rows};
  use crate::surface::{HitRegion, Panelled, what_it_drew};
  use console_core_number_conversion::{fitted, index};
  use console_core_shapes::{Clip, Shape};
  use console_core_time::Duration;
  use std::path::PathBuf;

  use std::sync::mpsc;

  type Failure = Box<dyn std::error::Error>;

  const SAMPLE_PALETTE: &str = "edge=333333\nfill=222222\nground=111111\nnight=0a0a0a\npanel=1a1a1a\npink=ffb0d0\ncoral=ff6b6b\nsoft=999999\ntext=eeeeee";

  const SCREEN: Size<i32> = Size {
    width: 1024,
    height: 640,
  };

  use super::{
    Beside, Card, Driving, Keysym, Lands, Meaning, Opened, Outcome, Path, State, TextField,
    Viewport, apply_meaning, beside_the_words, carried_out, driving, measure_tabs, pressed_here,
    scrolled, shapes, stepped_onto, wanted_of,
  };

  #[test]
  #[ignore = "opt-in Criterion feedback benchmark"]
  fn benchmark_panel_feedback() -> Result<(), Failure> {
    use criterion::Criterion;
    use std::hint::black_box;

    let Ok(choose) = Handler::and_stay(|_| {});
    let files = (1..=64)
      .map(|id| format!("Document {id}"))
      .map(|name| {
        let Ok(row) = Row::new(&name, Aside(""), choose.clone());
        row
      })
      .collect();
    let Ok(files_2) = Page::new("Files", Rows::Fixed(files));
    let Ok(recent) = page("Recent", &["Today", "Yesterday"]);
    let mut state = state_of(vec![files_2, recent])?;
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let Ok(marks) = super::measure_marks();
    let Ok(()) = state.measure_rows(&card, marks);
    let Ok(wide) = wide_of(&card);
    let Ok(tabs) = measure_tabs(&state.pages, wide);
    let measured_rows = super::RefCell::new(super::BTreeMap::new());
    let Ok(measured) = super::measured_now(&state, &tabs, &measured_rows, marks);
    let Ok(fits) = fits_for(&card);
    let Ok(mut view) = shapes(&state, &card, fits, &measured, &wearing);
    let Ok(marker_start) = super::hover_marker_start(&view);
    let (start, row) = prepare_row(&view, marker_start)?;
    let Ok(marker) =
      super::hover_indicator(row.panel.at, row.panel.size, (wearing.text, wearing.night));
    view.shapes.extend(marker);
    let origin = super::Point {
      x: card.x,
      y: card.y,
    };
    let Ok(points) = Size {
      width: card.width,
      height: card.height,
    }
    .map(|side| {
      let Ok(unsigned) = fitted::<i32, u32>(side);
      unsigned
    });
    let Ok(place) = benchmark_feedback_place(origin, points);
    let mut criterion = Criterion::default()
      .without_plots()
      .sample_size(50)
      .warm_up_time(console_core_time::Duration::from_secs(1))
      .measurement_time(console_core_time::Duration::from_secs(3));
    let mut group = criterion.benchmark_group("panel_feedback");

    let _layout = group.bench_function("warm_layout", |bench| {
      bench.iter(|| shapes(black_box(&state), &card, fits, &measured, &wearing));
    });

    for (name, numerator, denominator) in [("1x", 1, 1), ("2_5x", 5, 2)] {
      benchmark_feedback_scale(
        &mut group,
        (name, numerator, denominator),
        FeedbackScene {
          view: &view,
          points,
          origin,
          place,
          start,
        },
      )?;
    }

    group.finish();

    Ok(())
  }

  #[cfg(test)]
  fn prepare_row(
    view: &Panelled,
    marker_start: Option<u32>,
  ) -> Result<(u32, &HitRegion), Failure> {
    let start = marker_start.ok_or("fixture must support retained pointer feedback")?;
    let target = view
      .touching
      .iter()
      .find(|region| region.lands == Lands::Row(1));
    let row = target.ok_or("benchmark row must be visible")?;
    Ok((start, row))
  }

  fn benchmark_feedback_place(
    origin: super::Point<i32>,
    points: Size<u32>,
  ) -> Result<super::feedback::Place, Never> {
    Ok(super::feedback::Place::Layer(super::Part {
      at: origin,
      size: points,
    }))
  }

  struct FeedbackScene<'a> {
    view: &'a Panelled,
    points: Size<u32>,
    origin: super::Point<i32>,
    place: super::feedback::Place,
    start: u32,
  }

  #[cfg_attr(
    dylint_lib = "explicit047_no_captured_permission",
    expect(
      explicit047_no_captured_permission,
      reason = "Criterion Bencher callbacks have no fixture argument; this helper owns the pixel buffers and retained raster state it measures"
    )
  )]
  fn benchmark_feedback_scale<M: criterion::measurement::Measurement>(
    group: &mut criterion::BenchmarkGroup<'_, M>,
    (name, numerator, denominator): (&str, u32, u32),
    scene: FeedbackScene<'_>,
  ) -> Result<(), Failure> {
    use console_draw_painting::{Frame, onto_region};
    use criterion::BenchmarkId;
    use std::hint::black_box;

    let FeedbackScene {
      view,
      points,
      origin,
      place,
      start,
    } = scene;
    let Ok(device) =
      points.map(|side| side.within_limits_multiply(numerator).div_ceil(denominator));
    let frame = Frame { device, points };
    let Ok(bytes) = index(
      u64::from(device.width)
        .within_limits_multiply(u64::from(device.height))
        .within_limits_multiply(4),
    );
    let mut pixels = vec![0; bytes.min(16_384_000)];
    let mut backdrop = super::feedback::Backdrop::default();
    let (damage, strokes) = feedback_damage(&scene, &mut pixels, frame, &mut backdrop)?;
    let _raster = group.bench_function(BenchmarkId::new("held_feedback_raster", name), |bench| {
      bench.iter(|| onto_region(black_box(&mut pixels), frame, &view.shapes, origin));
    });
    let _feedback =
      group.bench_function(BenchmarkId::new("held_feedback_retained", name), |bench| {
        bench.iter(|| backdrop.paint(black_box(&mut pixels), frame, place, &view.shapes));
      });
    let _partial =
      group.bench_function(BenchmarkId::new("held_feedback_damage", name), |bench| {
        bench.iter(|| backdrop.paint_damage(black_box(&mut pixels), Some(damage), strokes));
      });
    let Ok(shared_len) = console_core_number_conversion::fixed_index(bytes);
    benchmark_feedback_memory(
      group,
      name,
      FeedbackMemory {
        view,
        pixels: &mut pixels,
        backdrop: &mut backdrop,
        device,
        frame,
        place,
        damage,
        strokes,
        start,
        shared_len,
      },
    )?;

    Ok(())
  }

  struct FeedbackMemory<'a> {
    view: &'a Panelled,
    pixels: &'a mut Vec<u8>,
    backdrop: &'a mut super::feedback::Backdrop,
    device: Size<u32>,
    frame: console_draw_painting::Frame,
    place: super::feedback::Place,
    damage: console_draw_surface::retained::Area,
    strokes: &'a [Shape],
    start: u32,
    shared_len: u64,
  }

  impl FeedbackMemory<'_> {
    fn upload(
      &self,
    ) -> Result<
      (
        console_draw_surface::memory::Shared,
        console_draw_surface::retained::BufferRevision,
        console_draw_surface::retained::Retained,
      ),
      Failure,
    > {
      use console_draw_surface::memory::{LocalSharedMemory, Shared};
      use console_draw_surface::retained::{BufferRevision, Retained};

      let shared = LocalSharedMemory::run(Shared::of(self.shared_len))?;
      let mut revision = BufferRevision::default();
      let mut retained = Retained::default();
      retained.replace(self.device, self.pixels.clone())?;
      retained.copy_to(&shared, &mut revision)?;
      Ok((shared, revision, retained))
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit047_no_captured_permission",
    expect(
      explicit047_no_captured_permission,
      reason = "Criterion Bencher callbacks have no fixture argument; this helper owns the measured retained buffer and feedback backdrop"
    )
  )]
  fn benchmark_feedback_memory<M: criterion::measurement::Measurement>(
    group: &mut criterion::BenchmarkGroup<'_, M>,
    name: &str,
    fixture: FeedbackMemory<'_>,
  ) -> Result<(), Failure> {
    use criterion::BenchmarkId;
    use std::hint::black_box;
    use std::io;

    let (shared, mut revision, mut retained) = fixture.upload()?;
    let FeedbackMemory {
      view,
      pixels,
      backdrop,
      device,
      frame,
      place,
      damage,
      strokes,
      start,
      ..
    } = fixture;
    let _upload =
      group.bench_function(BenchmarkId::new("held_feedback_full_shm", name), |bench| {
        bench.iter(|| -> io::Result<()> {
          let mut painted = Ok(());
          retained.repaint(device, |output| {
            painted = backdrop.paint(output, frame, place, &view.shapes);
            Ok(())
          })?;
          painted.map_err(io::Error::other)?;
          retained.copy_to(&shared, &mut revision)
        });
      });
    let _damage_upload = group.bench_function(
      BenchmarkId::new("held_feedback_damage_shm", name),
      |bench| {
        bench.iter(|| -> io::Result<()> {
          let mut painted = Ok(());
          retained.paint(damage, |output| {
            painted = backdrop.paint_damage(output, Some(damage), strokes);
            Ok(())
          })?;
          painted?;
          retained.copy_to(&shared, &mut revision)
        });
      },
    );
    let _rebuild =
      group.bench_function(BenchmarkId::new("held_feedback_rebuild", name), |bench| {
        bench.iter(|| {
          let Ok(()) = backdrop.scene(Some(start));
          backdrop.paint(black_box(pixels), frame, place, &view.shapes)
        });
      });

    Ok(())
  }

  fn feedback_damage<'a>(
    scene: &FeedbackScene<'a>,
    pixels: &mut [u8],
    frame: console_draw_painting::Frame,
    backdrop: &mut super::feedback::Backdrop,
  ) -> Result<(console_draw_surface::retained::Area, &'a [Shape]), Failure> {
    use console_draw_painting::onto_region;

    let FeedbackScene {
      view,
      origin,
      start,
      place,
      ..
    } = *scene;
    onto_region(pixels, frame, &view.shapes, origin)?;
    let Ok(()) = backdrop.scene(Some(start));
    backdrop.paint(pixels, frame, place, &view.shapes)?;
    let Ok(start_index) = index(start);
    let strokes = view
      .shapes
      .get(start_index..)
      .ok_or("missing feedback strokes")?;
    let area = backdrop
      .marker_area(strokes)
      .map_err(|_| "feedback stroke has no bounds")?;
    let damage = area.ok_or("feedback stroke must touch the panel")?;

    Ok((damage, strokes))
  }

  #[test]
  fn a_local_picker_is_marked_open_after_its_first_frame() {
    let mut frame = super::FirstFrame::LocalPicker;
    let mut calls = Vec::new();
    let draw = |record: &mut Vec<&str>, finished: Option<super::DrawingSender>| {
      assert!(finished.is_none());
      record.push("draw");

      Ok::<(), Never>(())
    };
    let mark_picker = |record: &mut Vec<&str>| {
      record.push("mark open");

      Ok(())
    };

    let Ok(()) = frame.draw(&mut calls, draw, mark_picker);
    let Ok(()) = frame.draw(&mut calls, draw, mark_picker);

    assert_eq!(calls, ["draw", "mark open", "draw"]);
  }

  #[test]
  fn a_failed_first_frame_leaves_the_local_picker_unmarked() {
    let mut frame = super::FirstFrame::LocalPicker;
    let mut marked = false;
    let drawn = frame.draw(
      &mut marked,
      |_, _| Err("draw failed"),
      |seen| {
        *seen = true;

        Ok(())
      },
    );

    assert_eq!(drawn, Err("draw failed"));
    assert!(!marked);
  }

  #[test]
  fn removing_the_active_tab_falls_back_and_keeps_other_tab_viewports() -> Result<(), Failure> {
    let Ok(home) = page("Home", &["Documents"]);
    let Ok(first) = home.updating_tabs(|| {
      let Ok(kept_home) = page("Home", &["Documents"]);
      let Ok(other) = page("Other drive", &["Photos"]);

      Ok(Some(crate::page::TabUpdate {
        pages: vec![(kept_home, Some(0)), (other, Some(2))],
      }))
    });
    let Ok(removed) = page("Removed drive", &["Videos"]);
    let Ok(other) = page("Other drive", &["Photos"]);
    let mut state = state_of(vec![first, removed, other])?;
    state.model.at = Some(0);
    state.model.scroll = 37;
    let Ok(()) = super::stood_on(&mut state.model, 2);
    state.model.scroll = 72;
    let Ok(()) = super::stood_on(&mut state.model, 1);

    assert_eq!(
      super::update_tabs(&mut state.model),
      Ok(super::TabGrowth::Grew)
    );
    assert_eq!(state.model.here, 0);
    assert_eq!(state.model.at, Some(0));
    assert_eq!(state.model.scroll, 37);
    let Ok(()) = super::stood_on(&mut state.model, 1);
    assert_eq!(state.model.scroll, 72);

    Ok(())
  }

  #[test]
  fn choosing_an_edge_tab_extends_its_neighbor_without_changing_the_selection()
  -> Result<(), Failure> {
    use crate::page::Neighbor;

    let Ok(first) = page("October 2026", &["October"]);
    let Ok(with_earlier) = first.with_neighbors(|direction| match direction {
      Neighbor::Before => {
        let Ok(earlier) = page("September 2026", &["September"]);
        Ok(Some(earlier))
      }
      Neighbor::After => Ok(None),
    });
    let Ok(last) = page("November 2026", &["November"]);
    let Ok(with_later) = last.with_neighbors(|direction| match direction {
      Neighbor::Before => Ok(None),
      Neighbor::After => {
        let Ok(later) = page("December 2026", &["December"]);
        Ok(Some(later))
      }
    });
    let mut state = state_of(vec![with_earlier, with_later])?;
    let Ok(()) = super::stood_on(&mut state.model, 0);
    assert_eq!(
      super::extend_tabs(&mut state.model, None),
      Ok(super::TabGrowth::Grew)
    );
    assert_eq!(state.here, 1);
    let Ok(()) = super::stood_on(&mut state.model, 2);
    assert_eq!(
      super::extend_tabs(&mut state.model, None),
      Ok(super::TabGrowth::Grew)
    );
    assert_eq!(state.here, 2);
    let titles: Vec<_> = state.pages.iter().map(|page| page.title.as_str()).collect();
    assert_eq!(
      titles,
      [
        "September 2026",
        "October 2026",
        "November 2026",
        "December 2026"
      ]
    );

    Ok(())
  }

  #[test]
  fn a_tab_without_rows_displays_loading_and_keeps_its_tab_controls() -> Result<(), Failure> {
    let Ok(sound) = page("Sound", &["Speakers"]);
    let Ok(battery) = page("Battery", &[]);
    let mut state = state_of(vec![sound, battery])?;
    state.here = 1;
    state.rows.clear();
    state.row_presentation = RowPresentation::Loading;
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let Ok(panelled) = drawn(&state, &card, &wearing);

    for mark in [crate::marks::BEFORE, crate::marks::AFTER] {
      assert!(panelled.shapes.iter().any(|shape| {
        matches!(shape, console_core_shapes::Shape::Text(text) if text.said == mark)
      }));
    }

    assert!(panelled.shapes.iter().any(|shape| {
      matches!(shape, console_core_shapes::Shape::Text(text) if text.said == "Loading…")
    }));
    assert!(
      panelled
        .touching
        .iter()
        .any(|region| region.lands == Lands::Tab(0))
    );
    assert!(
      !panelled
        .touching
        .iter()
        .any(|region| matches!(region.lands, Lands::Row(_)))
    );

    Ok(())
  }

  fn plain_inks() -> Result<super::Inks, Never> {
    let ground = console_core_color::Oklch::BLACK;
    let words = console_core_color::Oklch::WHITE;

    Ok(super::Inks { ground, words })
  }

  fn sample_palette() -> Result<Wearing, Failure> {
    let Ok(spent) = palette::read(SAMPLE_PALETTE);
    let wearing = Wearing::out_of(&spent)?;

    Ok(wearing)
  }

  fn collected<T>(reports: &mpsc::Receiver<T>) -> Result<Vec<T>, Never> {
    Ok(reports.try_iter().take(32).collect())
  }

  fn empty_answer() -> Result<crate::page::Answer, Never> {
    let Ok(answer) = crate::page::retained(|_: &dyn crate::page::Showing, _: &str| {});
    Ok(answer)
  }

  fn ignored_choice() -> Result<crate::page::OnChosen, Never> {
    let Ok(choice) = crate::page::retained(|_: &dyn crate::page::Showing, _: u32| {});
    Ok(choice)
  }

  fn rows_start(card: &Card) -> Result<i32, Never> {
    Ok(
      card
        .y
        .within_limits_add(crate::fitting::STRIP)
        .within_limits_add(super::OVER_ROWS),
    )
  }

  fn highlighted_rows(
    panelled: &super::Panelled,
    card: &Card,
    wearing: &Wearing,
  ) -> Result<Vec<i32>, Never> {
    let Ok(start) = rows_start(card);

    Ok(
      panelled
        .shapes
        .iter()
        .flat_map(|shape| match shape {
          console_core_shapes::Shape::Panel(panel) => Some(panel),
          console_core_shapes::Shape::Text(_)
          | console_core_shapes::Shape::Picture(_)
          | console_core_shapes::Shape::Cropped(_)
          | console_core_shapes::Shape::Line(_)
          | console_core_shapes::Shape::Clip(_) => None,
        })
        .reject(|panel| panel.fill != wearing.pink)
        .reject(|panel| !(panel.at.y >= start))
        .map(|panel| panel.at.y)
        .collect(),
    )
  }

  fn said_row(says: &str) -> Result<Row, Never> {
    Row::text(says, Aside(""))
  }

  #[test]
  fn input_method_preedit_is_provisional_and_passwords_keep_surrounding_text_private()
  -> Result<(), Failure> {
    let Ok(page) = page("Files", &[]);
    let mut state = state_of(vec![page])?;
    let Ok(answer) = empty_answer();
    let Ok(()) = super::effects::dispatch(
      &mut state.model,
      &state.rows,
      super::effects::Source::Focused,
      |showing, _| showing.ask("Password", answer),
    );

    let pending = console_draw_surface::Composition {
      text: "仮名".to_owned(),
      cursor_begin: 3,
      cursor_end: 3,
    };
    let Ok(changed) = super::apply_text_input(
      &mut state,
      console_draw_surface::TextInputChange {
        preedit: Some(pending),
        ..Default::default()
      },
    );
    assert_eq!(changed, super::Dirty::Yes);
    let asking = state.asking.as_ref().ok_or("missing password prompt")?;
    assert_eq!(asking.typed.text(), Ok(""));
    let Ok((shown, before, _)) = super::in_the_line(&state);
    assert_eq!(shown, crate::marks::HIDDEN.repeat(2));
    assert_eq!(before, crate::marks::HIDDEN);

    let Ok(_changed) = super::apply_text_input(
      &mut state,
      console_draw_surface::TextInputChange {
        commit: Some("仮名".to_owned()),
        ..Default::default()
      },
    );
    assert!(state.preedit.is_none());
    let asking_2 = state.asking.as_ref().ok_or("missing password prompt")?;
    assert_eq!(asking_2.typed.text(), Ok("仮名"));
    let Ok(card) = card();
    let Ok(active) = super::text_input_state(&state, &card);
    let input = active.ok_or("missing input state")?;
    assert_eq!(input.content, console_draw_surface::InputContent::Password);
    Ok(())
  }

  #[test]
  fn a_row_keeps_its_measurement_identity_when_moved_but_text_changes_invalidate_it() {
    let Ok(original) = Row::text("Old name", Aside("file"));
    let Ok(row) = original.selectable("file-id");
    let Ok(renamed) = Row::text("New name", Aside("file"));
    let Ok(new) = renamed.selectable("file-id");
    assert!(super::RowIdentity::of(&row, 2) == super::RowIdentity::of(&new, 5));
    let Ok(labels) = super::RowLabels::capture(&row, 200);
    assert_eq!(labels.matches(&row, 200), Ok(crate::page::Same::Yes));
    assert_eq!(labels.matches(&new, 200), Ok(crate::page::Same::No));
    assert_eq!(labels.matches(&row, 199), Ok(crate::page::Same::No));
  }

  #[test]
  fn measurements_release_handlers_and_expire_after_the_last_visible_frame() -> Result<(), Failure>
  {
    let (send, received) = mpsc::sync_channel(1);
    let Ok(action) = Handler::and_stay(move |_| {
      let _sent = send.try_send(());
    });
    let Ok(row) = Row::new("Open", Aside("file"), action);
    let Ok(first) = row.selectable("first");
    let Ok(other) = Row::text("Other", Aside("file"));
    let Ok(second) = other.selectable("second");
    let Ok(empty) = page("Files", &[]);
    let mut state = state_of(vec![empty])?;
    let Ok(()) = state.install_rows(vec![first, second]);
    let Ok(card) = card();
    let Ok(width) = wide_of(&card);
    let Ok(tabs) = measure_tabs(&state.pages, width);
    let Ok(marks) = super::measure_marks();
    let Ok(fits) = fits_for(&card);
    let cache = super::RefCell::new(super::BTreeMap::new());
    let wearing = sample_palette()?;
    let Ok(measured) = super::measured_now(&state, &tabs, &cache, marks);
    let Ok(initial) = shapes(&state, &card, fits, &measured, &wearing);

    {
      let visible = cache.try_borrow()?;
      assert_eq!(visible.len(), 2);
    }

    let Ok(repeated) = shapes(&state, &card, fits, &measured, &wearing);
    assert_eq!(initial, repeated);
    let Ok(replacement) = Row::text("Changed", Aside("file"));
    let Ok(kept) = replacement.selectable("second");
    let Ok(()) = state.install_rows(vec![kept]);
    assert_eq!(received.try_recv(), Err(mpsc::TryRecvError::Disconnected));

    let Ok(updated) = shapes(&state, &card, fits, &measured, &wearing);
    let Ok(reference) = drawn(&state, &card, &wearing);
    assert_eq!(updated, reference);

    {
      let visible = cache.try_borrow()?;
      assert_eq!(visible.len(), 1);
    }

    Ok(())
  }

  #[test]
  fn accessibility_updates_focus_without_resending_rows_and_checks_action_targets()
  -> Result<(), Failure> {
    use super::accessibility::{Snapshot, TreeChange};
    use accesskit::{Action, ActionRequest, Role, TreeId};
    use std::hash::RandomState;

    let Ok(first) = Row::text("First file", Aside("File"));
    let Ok(first_2) = first.selectable("/files/one");
    let Ok(second) = Row::text("Second file", Aside("File"));
    let Ok(second_2) = second.selectable("/files/two");
    let Ok(detail) = Row::text("Available space", Aside("8 GB"));
    let Ok(page) = Page::new("Files", Rows::Fixed(vec![first_2, second_2, detail]));
    let mut state = state_of(vec![page])?;
    let Ok(card) = card();
    let wearing = sample_palette()?;
    let ids = RandomState::new();
    state.at = Some(0);
    let Ok(view) = drawn(&state, &card, &wearing);
    let Ok(initial) = Snapshot::from_panel(&ids, "Files", &state, &view);
    let Ok(update) = initial.changes(&Snapshot::default(), TreeChange::InitialTree);
    assert!(update.nodes.iter().any(|(id, node)| {
      (*id, node.role(), node.label()) == (update.focus, Role::ListItem, Some("First file"))
    }));
    let (_, detail_node) = update
      .nodes
      .iter()
      .find(|(_, node)| node.label() == Some("Available space"))
      .ok_or("read-only detail missing from the accessibility tree")?;
    assert!(!detail_node.supports_action(Action::Focus));

    state.at = Some(1);
    let Ok(view_2) = drawn(&state, &card, &wearing);
    let Ok(next) = Snapshot::from_panel(&ids, "Files", &state, &view_2);
    let Ok(moved) = next.changes(&initial, TreeChange::ChangedNodes);
    assert_ne!(moved.focus, update.focus);
    assert!(moved.nodes.is_empty());
    let request = |action| ActionRequest {
      action,
      target_tree: TreeId::ROOT,
      target_node: moved.focus,
      data: None,
    };
    let Ok(focus) = next.action(request(Action::Focus), &view_2);
    let Ok(edit) = next.action(request(Action::SetValue), &view_2);
    assert!(focus.is_some());
    assert!(edit.is_none());
    let hidden = Panelled {
      touching: Vec::new(),
      ..view_2
    };
    let Ok(hidden_focus) = next.action(request(Action::Focus), &hidden);
    assert!(hidden_focus.is_none());
    Ok(())
  }

  #[test]
  fn accessibility_keeps_a_revealed_password_out_of_the_tree() -> Result<(), Failure> {
    use super::accessibility::{Snapshot, TreeChange};
    use accesskit::Role;

    let Ok(page) = page("Network", &[]);
    let mut state = state_of(vec![page])?;
    let Ok(answer) = empty_answer();
    let Ok(()) = super::effects::dispatch(
      &mut state.model,
      &state.rows,
      super::effects::Source::Focused,
      |showing, _| showing.ask("Password", answer),
    );
    let prompt = state.asking.as_mut().ok_or("missing password prompt")?;
    let Ok(typed) = TextField::holding("this must stay private");
    prompt.typed = typed;
    prompt.secret = super::Secret::Shown;
    let Ok(card) = card();
    let wearing = sample_palette()?;
    let Ok(view) = drawn(&state, &card, &wearing);
    let ids = std::hash::RandomState::new();
    let Ok(snapshot) = Snapshot::from_panel(&ids, "Network", &state, &view);
    let Ok(update) = snapshot.changes(&Snapshot::default(), TreeChange::InitialTree);
    let (_, input) = update
      .nodes
      .iter()
      .find(|(id, _)| *id == update.focus)
      .ok_or("missing field")?;
    assert_eq!(input.role(), Role::PasswordInput);
    assert_eq!(input.value(), None);
    assert!(!format!("{update:?}").contains("this must stay private"));
    Ok(())
  }

  #[test]
  #[ignore = "synthetic focus benchmark through one million rows"]
  fn focus_scaling() -> Result<(), Failure> {
    use console_waiting::clock::SystemMonotonicClock;
    use std::hint::black_box;

    let size = Card {
      x: 0,
      y: 0,
      width: 800,
      height: 600,
    };
    let wearing = sample_palette()?;
    let Ok(fits) = fits_for(&size);
    let Ok(page) = page("Files", &[]);
    let Ok(row) = Row::text("A directory entry", Aside("File"));
    let mut state = state_of(vec![page])?;
    let Ok(wide) = wide_of(&size);
    let Ok(tabs) = measure_tabs(&state.pages, wide);
    let Ok(marks) = super::measure_marks();

    for count in [100_u32, 1_000, 10_000, 100_000, 1_000_000] {
      let Ok(count_index) = index(count);
      let rows = (0..count_index)
        .map(|entry| {
          let Ok(row_2) = row.clone().selectable(&format!("directory-entry-{entry}"));
          row_2
        })
        .collect();
      state.rows = rows;
      let measurements = super::RefCell::new(super::BTreeMap::new());
      let middle = ::core::primitive::u32::wrapping_div(count, 2);
      let Ok(scroll) = console_core_number_conversion::fitted::<u32, i32>(middle);
      state.scroll = scroll.within_limits_multiply(crate::fitting::ROW);
      let mut samples = Vec::new();
      let mut visible = 0u32;

      for _ in 0..9 {
        state.at = Some(middle);
        let Ok(started) = SystemMonotonicClock::observe();
        let Ok(driving) = driving(&state);
        let Ok(meaning) = crate::keys::meaning(Keysym::Down, driving);
        let Ok(press) = super::KeyPress::unmodified(Keysym::Down);
        let Ok(_outcome) = pressed_here(&mut state.model, &state.rows, press, meaning, driving);
        let Ok(measured) = super::measured_now(&state, &tabs, &measurements, marks);
        let Ok(panel) = shapes(&state, &size, fits, &measured, &wearing);
        let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
        assert_eq!(
          state.at,
          Some(::core::primitive::u32::wrapping_add(middle, 1))
        );
        let Ok(drawn_rows) = check_focus_benchmark_accessibility(&state, &panel);
        visible = drawn_rows;
        black_box(panel);
        samples.push(elapsed);
      }

      report_focus((count, visible), &mut samples, &measurements)?;
    }

    Ok(())
  }

  fn report_focus(
    (count, visible): (u32, u32),
    samples: &mut [Duration],
    measurements: &super::RowMeasurements,
  ) -> Result<(), Failure> {
    samples.sort_unstable();
    let median = samples.get(4).ok_or("nine focus samples were recorded")?;
    let visible_measurements = measurements.try_borrow()?;
    let Ok(measured) = fitted::<_, u32>(visible_measurements.len());
    println!(
      "{count} rows, {visible} complete rows visible, {measured} measured, focus median {median:?}"
    );
    Ok(())
  }

  fn check_focus_benchmark_accessibility(state: &State, panel: &Panelled) -> Result<u32, Never> {
    let Ok(visible) = fitted::<_, u32>(
      panel
        .touching
        .iter()
        .reject(|hit| !matches!(hit.lands, Lands::Row(_)))
        .count(),
    );
    let ids = std::hash::RandomState::new();
    let empty = super::accessibility::Snapshot::default();
    let Ok(snapshot) = super::accessibility::Snapshot::from_panel(&ids, "Files", state, panel);
    let Ok(tree) = snapshot.changes(&empty, super::accessibility::TreeChange::InitialTree);
    let Ok(nodes) = fitted::<_, u32>(tree.nodes.len());
    assert!(nodes <= visible.within_limits_add(4));
    Ok(visible)
  }

  #[test]
  #[ignore = "measures scroll layout and painting on the host CPU"]
  fn scroll_update_timing() -> Result<(), Failure> {
    use console_core_time::Duration;
    use console_waiting::clock::SystemMonotonicClock;

    let card = Card {
      x: 0,
      y: 0,
      width: 1280,
      height: 800,
    };
    let wearing = sample_palette()?;
    let Ok(fits) = fits_for(&card);
    let Ok(page) = page("Files", &[]);
    let mut state = state_of(vec![page])?;
    state.rows = (0..1000)
      .map(|entry| {
        let Ok(row) = Row::text(
          &format!("Directory item {entry:04} with a file name"),
          Aside("Folder"),
        );
        row
      })
      .collect();
    let Ok(width) = wide_of(&card);
    let Ok(tabs) = measure_tabs(&state.pages, width);
    let Ok(marks) = super::measure_marks();
    let measurements = super::RefCell::new(super::BTreeMap::new());
    let Ok(room) = super::scroll_room(&state, &card);
    let Ok(()) = state.measure_rows(&card, marks);
    let points = super::Size {
      width: 1280,
      height: 800,
    };
    let device = super::Size {
      width: 1920,
      height: 1200,
    };
    let frame = super::Frame { points, device };
    let mut pixels = vec![0_u8; 9_216_000];

    let mut samples = [Vec::new(), Vec::new(), Vec::new()];

    for step in 0_i32..500 {
      let Ok(started) = SystemMonotonicClock::observe();
      let Ok(_dirty) = super::scrolled_to(
        &mut state,
        super::Viewport {
          room,
          y: step.within_limits_multiply(4),
        },
      );
      let Ok(_theme) =
        std::hint::black_box(super::LocalPalette::run(super::theme::current_settings()));
      let Ok(measured) = super::measured_now(&state, &tabs, &measurements, marks);
      let Ok(panel) = shapes(&state, &card, fits, &measured, &wearing);
      let Ok(laid_out) = SystemMonotonicClock::elapsed_since(started);
      console_draw_painting::onto(&mut pixels, frame, &panel.shapes)?;
      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
      std::hint::black_box(&pixels);

      let Ok(()) = record_scroll_sample(&mut samples, step, laid_out, elapsed);
    }

    for (stage, times) in ["layout", "paint", "total"].into_iter().zip(&mut samples) {
      times.sort_unstable();
      let summary = [199, 379, 395, 399]
        .map(|index| times.get(index).map_or(Duration::ZERO, |sample| *sample));
      println!("{stage} p50/p95/p99/max {summary:?}");
    }

    Ok(())
  }

  fn record_scroll_sample(
    samples: &mut [Vec<Duration>; 3],
    step: i32,
    laid_out: Duration,
    elapsed: Duration,
  ) -> Result<(), Never> {
    match step {
      ..100 => return Ok(()),
      100.. => {}
    }

    for (set, time) in
      samples
        .iter_mut()
        .zip([laid_out, elapsed.within_limits_subtract(laid_out), elapsed])
    {
      set.push(time);
    }

    Ok(())
  }

  fn wide_of(card: &Card) -> Result<u32, Never> {
    console_core_number_conversion::fitted::<i32, u32>(card.width)
  }

  #[test]
  fn switching_panels_restores_each_panels_scroll_and_focus() -> Result<(), Failure> {
    let Ok(first) = page("Files", &[]);
    let Ok(second) = page("Downloads", &[]);
    let mut state = state_of(vec![first, second])?;
    state.at = Some(12);
    state.scroll = 483;

    let Ok(()) = super::stood_on(&mut state.model, 1);
    assert_eq!((state.at, state.scroll), (None, 0));
    state.at = Some(9);
    state.scroll = 372;

    let Ok(()) = super::stood_on(&mut state.model, 0);
    assert_eq!((state.at, state.scroll), (Some(12), 483));
    let Ok(()) = super::stood_on(&mut state.model, 1);
    assert_eq!((state.at, state.scroll), (Some(9), 372));

    Ok(())
  }

  #[test]
  fn panels_focus_the_first_control_and_skip_passive_rows() -> Result<(), Failure> {
    let Ok(page) = page("Display", &[]);
    let mut state = state_of(vec![page])?;
    let Ok(heading) = Row::naming("Built-in display", Aside(""));
    let Ok(choose) = Handler::and_stay(|_| {});
    let Ok(resolution) = Row::new("Resolution", Aside("1920 × 1200"), choose.clone());
    let Ok(refresh) = Row::text("Refresh Rate", Aside("60 Hz"));
    let Ok(brightness) = Row::new("Brightness", Aside("40%"), choose);
    let passive = vec![heading.clone(), refresh.clone()];
    let Ok(()) = super::apply_rows(&mut state, passive.clone());
    assert_eq!(state.at, None);

    let rows = vec![heading, resolution, refresh, brightness];
    let Ok(()) = super::apply_rows(&mut state, rows.clone());
    assert_eq!(state.at, Some(1));

    let Ok(_up) = apply_meaning(&mut state.model, Meaning::Step(-1), &rows);
    assert_eq!(state.at, Some(1));

    let Ok(card) = card();
    let hit = landing(&state, &card, Lands::Row(2))?;
    let wearing = sample_palette()?;
    let Ok(view) = drawn(&state, &card, &wearing);
    assert_eq!(
      super::hover_region(&view, &state.rows, Some(hit.panel.at)),
      Ok(None)
    );
    let brightness_hit = landing(&state, &card, Lands::Row(3))?;
    assert_eq!(
      super::hover_region(&view, &state.rows, Some(brightness_hit.panel.at)),
      Ok(Some(brightness_hit))
    );
    assert_eq!(super::hover_region(&view, &state.rows, None), Ok(None));
    assert_eq!(state.at, Some(1));
    let Ok(_tap) = super::tapped(&mut state, Some(hit.lands), hit.panel.at, &card);
    assert_eq!(state.at, Some(1));

    let Ok(_down) = apply_meaning(&mut state.model, Meaning::Step(1), &rows);
    let Ok(()) = super::apply_rows(&mut state, rows);
    assert_eq!(state.at, Some(3));

    let Ok(()) = super::apply_rows(&mut state, passive.clone());
    let Ok(_over_passive_rows) = apply_meaning(&mut state.model, Meaning::Step(1), &passive);
    let Ok(_right) = apply_meaning(&mut state.model, Meaning::Nudge(1), &passive);
    assert_eq!(state.at, None);

    Ok(())
  }

  #[test]
  fn returning_to_loaded_rows_keeps_the_saved_pixel_offset() -> Result<(), Failure> {
    let position = crate::page::PagePosition {
      key: None,
      scroll: 73,
    };
    let Ok(page) = page("Files", &[]);
    let Ok(remembering) = page.remembering_position(move || Some(position.clone()), |_| {});
    let mut state = state_of(vec![remembering])?;
    let Ok(row) = said_row("File");
    let Ok(()) = super::apply_rows(&mut state, vec![row; 20]);

    assert_eq!(
      state.visible_scroll(super::Viewport {
        room: 300,
        y: state.scroll
      }),
      Ok(73)
    );

    Ok(())
  }

  fn fits_for(card: &Card) -> Result<u32, Never> {
    let Ok(room) = crate::strip::room(crate::strip::Card {
      width: card.width,
      spent: 0,
    });

    crate::strip::fits(room, crate::strip::Cell(80))
  }

  fn opening_for(
    page: Page,
    geometry: (Size<u32>, console_draw_surface::Scale),
    wearing: Wearing,
    marks: super::MeasuredMarks,
  ) -> Result<Option<super::prepared::PreparedCard>, Failure> {
    let state = state_of(vec![page])?;
    let frame = super::prepared::initial_frame(state, geometry, wearing, marks)?;
    Ok(frame)
  }

  #[test]
  fn a_prepared_opening_requires_the_same_content_geometry_scale_and_palette()
  -> Result<(), Failure> {
    use super::prepared::{Appearance, Identity};
    use console_draw_surface::Scale;

    let Ok(rows) = Rows::computed(Vec::new);
    let Ok(base) = Page::new("Menu", rows);
    let Ok(fixed) = base.clone().fixed_opening("first");
    let Ok(page) = fixed.meanwhile(|| {
      let Ok(row) = Row::placeholder("Loading");
      vec![row]
    });
    let logical = Size {
      width: 800,
      height: 480,
    };
    let wearing = sample_palette()?;
    let Ok(marks) = super::measure_marks();
    let geometry = (logical, Scale::ONE);
    let unprepared = opening_for(base, geometry, wearing, marks)?;
    assert!(unprepared.is_none());
    let prepared = opening_for(page, geometry, wearing, marks)?;
    let frame = prepared.ok_or("fixed page should have a prepared frame")?;
    let mut key = Appearance {
      identity: Identity::Fixed("first"),
      logical,
      wearing,
      framing: super::Framing::Card,
    };
    assert_eq!(frame.matching_rows(&key, Scale::ONE), Ok(Some(1)));
    let Ok(larger) = Scale::of(180);
    assert_eq!(frame.matching_rows(&key, larger), Ok(None));
    key.identity = Identity::Fixed("other");
    assert_eq!(frame.matching_rows(&key, Scale::ONE), Ok(None));
    key.identity = Identity::Fixed("first");
    key.logical.height = 481;
    assert_eq!(frame.matching_rows(&key, Scale::ONE), Ok(None));
    key.logical = logical;
    key.wearing.panel = wearing.text;
    assert_eq!(frame.matching_rows(&key, Scale::ONE), Ok(None));
    Ok(())
  }

  #[test]
  fn a_preview_requires_the_same_day_controls_and_tabs() -> Result<(), Failure> {
    use super::prepared::preview_identity;
    use crate::page::{Active, Cell, Control};
    let Ok(computed) = Rows::computed(Vec::new);
    let Ok(base) = Page::new("Calendar", computed);
    let Ok(page) = base.meanwhile(Vec::new);
    let mut state = state_of(vec![page])?;
    let Ok(cell) = Cell::new("1", Active::Yes);
    let Ok(mut row) = Row::celled(vec![cell]);
    let Ok(original) = preview_identity(&state, std::slice::from_ref(&row));
    assert!(original.is_some());
    let Ok(unchanged) = preview_identity(&state, std::slice::from_ref(&row));
    assert!(original == unchanged);
    let today = row.cells.first_mut().ok_or("no day")?;
    today.now = Active::No;
    let Ok(tomorrow) = preview_identity(&state, std::slice::from_ref(&row));
    assert!(original != tomorrow);
    row.control = Some(Control::Switch(super::Switch::On));
    let Ok(enabled) = preview_identity(&state, std::slice::from_ref(&row));
    row.control = Some(Control::Switch(super::Switch::Off));
    let Ok(disabled) = preview_identity(&state, std::slice::from_ref(&row));
    assert!(enabled != disabled);
    let tab = state.pages.first_mut().ok_or("no tab")?;
    tab.title = String::from("Renamed");
    let Ok(renamed) = preview_identity(&state, std::slice::from_ref(&row));
    assert!(disabled != renamed);
    row.picture = crate::page::Picture::At(std::path::PathBuf::from("external"));
    let Ok(external) = preview_identity(&state, &[row]);
    assert!(external.is_none());
    Ok(())
  }

  #[test]
  fn a_loading_frame_is_specific_to_empty_rows_and_its_visible_tabs() -> Result<(), Failure> {
    let Ok(rows) = Rows::computed(Vec::new);
    let Ok(first) = Page::new("Waiting", rows.clone());
    let Ok(second) = Page::new("History", rows);
    let mut state = state_of(vec![first, second])?;
    let Ok(original) = super::opening_identity(&state);
    assert!(original.is_some());
    state.here = 1;
    let Ok(changed) = super::opening_identity(&state);
    assert!(original != changed);
    state.here = 0;
    let Ok(row) = said_row("Private result");
    let Ok(()) = state.install_rows(vec![row]);
    let Ok(loaded) = super::opening_identity(&state);
    assert!(loaded.is_none());
    let Ok(()) = state.install_rows(Vec::new());
    let first_tab = state.pages.first_mut().ok_or("missing first page")?;
    first_tab.title = String::from("Renamed");
    let Ok(renamed) = super::opening_identity(&state);
    assert!(original != renamed);
    let page = state.pages.first_mut().ok_or("missing first page")?;
    let Ok(preview) = page.clone().meanwhile(Vec::new);
    *page = preview;
    let Ok(dynamic) = super::opening_identity(&state);
    assert!(dynamic.is_none());
    Ok(())
  }

  fn state_of(pages: Vec<Page>) -> Result<State, Failure> {
    let Ok(rows) = first_rows(&pages);
    let booted = crate::background_work::PROCESS_JOBS
      .run(console_actor::boot::<crate::tasks::Tasks, _>(()))?;
    let page_viewports = vec![super::PageViewport::default(); pages.len()];

    let mut state = State {
      rows: Vec::new(),
      task_rows: crate::tasks::TaskRows::default(),
      row_layout: super::LayoutCache::Unmeasured,
      wheel: super::scrolling::Position::default(),
      scrollbar_drag: crate::ui::list::scrollbar::Drag::Idle,
      clipboard: super::clipboard::Clipboard::default(),
      edit_menu: super::menu::Menu::default(),
      selection: super::gesture::Gesture::default(),
      row_presentation: RowPresentation::Rows,
      keys: super::PanelKeys::Navigating(super::Navigation::Ready),
      shortcuts: None,
      model: super::CardModel {
        leaving: super::Leaving::No,
        pages,
        page_viewports,
        here: 0,
        at: None,
        opened: Opened::No,
        from_tab: 0,
        scroll: 0,
        reveal: super::Reveal::Focus,
        search_focus: super::SearchFocus::Input,
        typed: TextField::default(),
        preedit: None,
        prompt_identity: 0,
        beside: Beside::No,
        asking: None,
        sure: None,
        pressing: None,
        zoom: None,
        shown: None,
        selected: Vec::new(),
        framing: super::Framing::Card,
        tasks: booted.actor,
        after_close: None,
        adjustment: None,
      },
    };
    let Ok(()) = state.install_rows(rows);

    Ok(state)
  }

  fn page(title: &str, says: &[&str]) -> Result<Page, Never> {
    let rows: Vec<Row> = says
      .iter()
      .map(|text| {
        let Ok(row) = Row::text(text, Aside(""));

        row
      })
      .collect();

    Page::new(title, Rows::Fixed(rows))
  }

  fn card() -> Result<Card, Never> {
    super::card_on(&SCREEN, Opened::No, super::Framing::Card)
  }

  fn first_rows(pages: &[Page]) -> Result<Vec<Row>, Never> {
    match pages.first() {
      Some(page) => page.rows.read(),
      None => Ok(Vec::new()),
    }
  }

  fn rendered_page(page: Page) -> Result<(State, Card, Wearing, Panelled), Failure> {
    let state = state_of(vec![page])?;
    let Ok(card) = card();
    let wearing = sample_palette()?;
    let Ok(view) = drawn(&state, &card, &wearing);
    Ok((state, card, wearing, view))
  }

  fn drawn(state: &State, card: &Card, wearing: &Wearing) -> Result<Panelled, Never> {
    let Ok(wide) = wide_of(card);
    let Ok(tabs) = measure_tabs(&state.pages, wide);
    let Ok(marks) = super::measure_marks();
    let rows = super::RefCell::new(super::BTreeMap::new());
    let Ok(measured) = super::measured_now(state, &tabs, &rows, marks);
    let Ok(fits) = fits_for(card);

    shapes(state, card, fits, &measured, wearing)
  }

  fn painted(state: &State, into: &std::path::Path) -> Result<(), Failure> {
    let Ok(spent) = palette::read(include_str!(
      "../../../files/usr/local/lib/console/palette.sh"
    ));
    let wearing = Wearing::out_of(&spent)?;
    let Ok(card) = card();
    let Ok(wide) = wide_of(&card);
    let Ok(measured_tabs) = measure_tabs(&state.pages, wide);
    let measured_rows = super::RefCell::new(super::BTreeMap::new());
    let Ok(marks) = super::measure_marks();
    let Ok(measured) = super::measured_now(state, &measured_tabs, &measured_rows, marks);
    let Ok(fits) = fits_for(&card);
    let Ok(panelled) = shapes(state, &card, fits, &measured, &wearing);
    let device = console_core_geometry::Size {
      width: 2560_u32,
      height: 1600_u32,
    };
    let points = console_core_geometry::Size {
      width: 1024_u32,
      height: 640_u32,
    };
    let mut pixels = vec![0; 16_384_000];

    console_draw_painting::onto(
      &mut pixels,
      console_draw_painting::Frame { device, points },
      &panelled.shapes,
    )?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      into, &pixels,
    ))?;

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    allow(
      explicit026_env_read_once,
      reason = "the picture is asked for by whoever runs this by hand, and nothing else reads the name"
    )
  )]
  fn paint_single_page(rows: &[Row], into: &std::path::Path) -> Result<(), Failure> {
    let Ok(single) = Page::new("Downloads", Rows::Fixed(rows.to_vec()));
    let mut state = state_of(vec![single])?;

    state.at = Some(4);
    state.beside = Beside::Yes;
    painted(&state, &into.join("single.bgra"))
  }

  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    expect(
      explicit026_env_read_once,
      reason = "This test alone owns CONSOLE_PANEL_PICTURE, the optional directory for exporting the panel fixtures"
    )
  )]
  #[test]
  fn a_picture_of_a_panel_is_written_when_someone_asks_for_one() -> Result<(), Failure> {
    let into = match std::env::var("CONSOLE_PANEL_PICTURE") {
      Ok(into) => PathBuf::from(into),
      Err(_no_one_wants_to_look_at_one) => return Ok(()),
    };
    paint_panel_examples(into)
  }

  fn paint_panel_examples(into: PathBuf) -> Result<(), Failure> {
    let Ok(output) = Row::naming("Output", Aside(""));
    let Ok(volume) = Row::text("Volume", Aside("40%"));
    let Ok(volume_2) = volume.adjusting(|_step| {});
    let Ok(speakers) = Row::text("Speakers", Aside("In use"));
    let Ok(bluetooth) = Row::text("Bluetooth", Aside(""));
    let Ok(bluetooth_2) = bluetooth.opening();
    let Ok(ferry) = Row::text("Ferry.jpg", Aside("2.1 MB"));
    let Ok(ferry_2) = ferry.offering(|_showing| ActionOutcome::Stay);
    let rows = vec![output, volume_2, speakers, bluetooth_2, ferry_2];
    let Ok(sound) = Page::new("Sound", Rows::Fixed(rows.clone()));
    let Ok(network) = Page::new("Network", Rows::Fixed(Vec::new()));
    let Ok(display) = Page::new("Display", Rows::Fixed(Vec::new()));
    let mut state = state_of(vec![sound, network, display])?;

    state.at = Some(1);
    painted(&state, &into.join("tabs.bgra"))?;

    paint_single_page(&rows, &into)?;

    let Ok(sought) = Page::new("Menu", Rows::Fixed(rows));
    let Ok(sought_2) = sought.searching("Type to narrow the list", |_showing, _word| {});
    let mut state_3 = state_of(vec![sought_2])?;

    let Ok(typed) = TextField::holding("fir");

    state_3.typed = typed;
    state_3.at = Some(2);
    check_sync_channel(into, &state_3)
  }

  #[cfg(test)]
  fn check_sync_channel(into: PathBuf, state_3: &State) -> Result<(), Failure> {
    painted(state_3, &into.join("search.bgra"))?;

    let (turns, _turned) = mpsc::sync_channel(8);
    let (steps, _heard) = mpsc::sync_channel(8);
    let Ok(wifi) = switched("Wi-Fi", console_core_controls::Switch::On, &turns);
    let Ok(bluetooth_3) = switched("Bluetooth", console_core_controls::Switch::Off, &turns);
    let Ok(speakers_2) = slid(6, &steps);
    let Ok(night) = switched("Night Shift", console_core_controls::Switch::On, &turns);
    let Ok(settings) = Page::new(
      "Settings",
      Rows::Fixed(vec![wifi, bluetooth_3, speakers_2, night]),
    );
    let mut state_4 = state_of(vec![settings])?;

    state_4.at = Some(0);
    painted(&state_4, &into.join("controls.bgra"))?;

    state_4.at = Some(2);
    painted(&state_4, &into.join("controls-slider.bgra"))?;

    paint_choice_example(&into)
  }

  fn paint_choice_example(into: &std::path::Path) -> Result<(), Failure> {
    let (choices, _chosen) = mpsc::sync_channel(8);
    let Ok(nothing) = Handler::and_stay(|_| {});
    let Ok(scrub) = Row::new("0:25", Aside("1:40"), nothing);
    let Ok(scrub_2) = scrub.picturing(Picture::Bar(crate::page::Bar { at: 25, of: 100 }));
    let Ok(scrub_3) = scrub_2.seeking(|_, _fraction| {});
    let Ok(power) = picking(1, &choices);
    let Ok(choose_zoom) = ignored_choice();
    let zoom = crate::page::Choices {
      said: ["Smallest", "Smaller", "Default", "Larger", "Largest"]
        .iter()
        .map(|said| (*said).to_string())
        .collect(),
      chosen: 2,
      choose: choose_zoom,
    };
    let Ok(zoom_2) = Row::picking("Display Zoom", zoom);
    let Ok(choose_rotation) = ignored_choice();
    let ways = crate::page::Choices {
      said: ["Rotated Left", "Standard", "Rotated Right", "Upside Down"]
        .iter()
        .map(|said| (*said).to_string())
        .collect(),
      chosen: 1,
      choose: choose_rotation,
    };
    let Ok(ways_2) = Row::picking("Rotation", ways);
    let Ok(chosen_page) = Page::new(
      "Settings",
      Rows::Fixed(vec![scrub_3, power, zoom_2, ways_2]),
    );
    let mut state_5 = state_of(vec![chosen_page])?;

    state_5.at = Some(1);
    painted(&state_5, &into.join("choices.bgra"))?;

    Ok(())
  }

  #[test]
  fn every_visible_row_gets_a_touching_entry() -> Result<(), Failure> {
    let Ok(test) = page("test", &["alpha", "bravo", "charlie"]);
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![test])?;
    let Ok(panelled) = drawn(&state, &card, &wearing);
    let Ok(rows) = landing_on_rows(&panelled);

    assert_eq!(rows.len(), 3, "one touching per row");

    Ok(())
  }

  #[test]
  fn a_row_scrolled_half_out_of_view_is_drawn_and_cut_at_the_edge() -> Result<(), Failure> {
    let says: Vec<String> = (0..30).map(|n| format!("row {n}")).collect();
    let said: Vec<&str> = says.iter().map(String::as_str).collect();
    let Ok(test) = page("test", &said);
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let mut state = state_of(vec![test])?;

    state.scroll = crate::fitting::ROW.within_limits_divide(2);

    let Ok(panelled) = drawn(&state, &card, &wearing);
    let drawn: Vec<&str> = panelled
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        Shape::Text(words) => Some(words.said.as_str()),
        Shape::Panel(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Line(_)
        | Shape::Clip(_) => None,
      })
      .collect();

    assert!(
      drawn.contains(&"row 0"),
      "the first row is half in view and was not drawn: {drawn:?}"
    );

    let Ok((clips, first_top)) = prepare_clips(&panelled);
    let Ok(start) = rows_start(&card);

    assert_eq!(
      first_top,
      Some(start),
      "the rows are cut to the list: {clips:?}"
    );
    assert_eq!(
      clips.last(),
      Some(&&Clip::Lifted),
      "the clip is lifted before whatever stands over the rows"
    );

    let Ok(rows) = landing_on_rows(&panelled);
    let Ok(card_bounds) = card.bounds();

    for row in &rows {
      let Ok(bounds) = row.panel.bounds();
      let top = bounds.y0;
      let bottom = bounds.y1;

      assert!(
        bottom <= card_bounds.y1,
        "row extends past card at {bottom}"
      );
      assert!(
        top >= start,
        "a row cut by the edge answers a finger: {top}..{bottom}"
      );
    }

    let Ok(rows_drawn) = fitted::<_, u32>(
      drawn
        .iter()
        .reject(|said_2| !said_2.starts_with("row "))
        .count(),
    );
    let Ok(rows_touched) = fitted::<_, u32>(rows.len());

    assert_eq!(
      rows_drawn,
      rows_touched.within_limits_add(2),
      "the rows cut at the top and at the bottom are both drawn: {drawn:?}"
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_clips(panelled: &Panelled) -> Result<(Vec<&Clip>, Option<i32>), Never> {
    let clips: Vec<&Clip> = panelled
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        Shape::Clip(clip) => Some(clip),
        Shape::Panel(_)
        | Shape::Text(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Line(_) => None,
      })
      .collect();

    let first_top = clips.first().and_then(|clip| match clip {
      Clip::To { at, .. } => Some(at.y),
      Clip::Lifted => None,
    });
    Ok((clips, first_top))
  }

  #[test]
  fn rows_are_placed_at_expected_positions() -> Result<(), Failure> {
    let Ok(test) = page("test", &["one", "two", "three"]);
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let rows_start = card
      .y
      .within_limits_add(crate::fitting::STRIP)
      .within_limits_add(10);
    let row_tall = crate::fitting::ROW;
    let state = state_of(vec![test])?;
    let Ok(panelled) = drawn(&state, &card, &wearing);
    let Ok(rows) = landing_on_rows(&panelled);

    for (index, touching) in rows.iter().enumerate() {
      let Ok(step) = console_core_number_conversion::fitted::<_, i32>(index);
      let expected_y = rows_start.within_limits_add(step.within_limits_multiply(row_tall));

      assert_eq!(
        touching.panel.at.y, expected_y,
        "row {index} should be at y={expected_y}"
      );
    }

    Ok(())
  }

  #[test]
  fn highlight_selects_the_right_row() -> Result<(), Failure> {
    let Ok(first) = Row::naming("Storage", Aside(""));
    let Ok(choose) = Handler::and_stay(|_| {});
    let Ok(second) = Row::new("Browse files", Aside(""), choose);
    let Ok(third) = Row::text("Available space", Aside("8 GB"));
    let Ok(test) = Page::new("test", Rows::Fixed(vec![first, second, third]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let mut state = state_of(vec![test])?;

    state.at = Some(1);

    let Ok(panelled) = drawn(&state, &card, &wearing);
    let Ok(highlights) = highlighted_rows(&panelled, &card, &wearing);

    assert_eq!(
      highlights.len(),
      1,
      "exactly one row is standing under the highlight"
    );

    let under_the_second_row = highlights
      .first()
      .ok_or("the highlight was counted and then could not be found")?;
    let Ok(start) = rows_start(&card);

    assert_eq!(
      *under_the_second_row,
      start
        .within_limits_add(crate::fitting::ROW)
        .within_limits_add(super::BETWEEN_ROWS.within_limits_divide(2)),
      "the highlight is behind the row the pad is standing on"
    );

    state.at = Some(2);
    let Ok(passive) = drawn(&state, &card, &wearing);
    let Ok(no_highlights) = highlighted_rows(&passive, &card, &wearing);
    assert!(no_highlights.is_empty());

    Ok(())
  }

  #[test]
  fn no_highlight_when_at_is_none() -> Result<(), Failure> {
    let Ok(test) = page("test", &["x", "y"]);
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![test])?;
    let Ok(panelled) = drawn(&state, &card, &wearing);
    let Ok(highlights) = highlighted_rows(&panelled, &card, &wearing);

    assert_eq!(
      highlights.len(),
      0,
      "nothing is standing under a highlight until something is standing on a row"
    );

    Ok(())
  }

  #[test]
  fn the_dpad_lands_on_a_row_that_does_something_and_steps_over_the_heading_over_it()
  -> Result<(), Failure> {
    let Ok(heading) = Row::placeholder("Sound");
    let Ok(volume) = Handler::run(&["console-volume"]);
    let Ok(balance) = Handler::run(&["console-balance"]);
    let Ok(first) = Row::new("Volume", Aside(""), volume);
    let Ok(second) = Row::new("Balance", Aside(""), balance);
    let rows = vec![heading, first, second];
    let Ok(page) = Page::new("Settings", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(down) = apply_meaning(&mut state, Meaning::Step(1), &rows);

    assert_eq!(down, Outcome::Redrawn);
    assert_eq!(state.at, Some(1), "the first press skips the heading");

    let Ok(_again) = apply_meaning(&mut state, Meaning::Step(1), &rows);

    assert_eq!(state.at, Some(2));

    let Ok(_at_the_end) = apply_meaning(&mut state, Meaning::Step(1), &rows);

    assert_eq!(
      state.at,
      Some(2),
      "the list does not wrap past its last row"
    );

    Ok(())
  }

  #[test]
  fn a_step_is_heard_only_when_it_lands_somewhere_else() -> Result<(), Failure> {
    let Ok(volume) = Handler::run(&["console-volume"]);
    let Ok(balance) = Handler::run(&["console-balance"]);
    let Ok(first) = Row::new("Volume", Aside(""), volume);
    let Ok(second) = Row::new("Balance", Aside(""), balance);
    let rows = vec![first, second];
    let Ok(page) = Page::new("Settings", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let before = state.at;
    let Ok(_down) = apply_meaning(&mut state, Meaning::Step(1), &rows);

    assert_eq!(stepped_onto(Meaning::Step(1), before, &state), Ok(Some(0)));

    let before_2 = state.at;
    let Ok(_down) = apply_meaning(&mut state, Meaning::Step(1), &rows);

    assert_eq!(
      stepped_onto(Meaning::Step(1), before_2, &state),
      Ok(Some(1))
    );

    let before_3 = state.at;
    let Ok(_at_the_end) = apply_meaning(&mut state, Meaning::Step(1), &rows);

    assert_eq!(
      stepped_onto(Meaning::Step(1), before_3, &state),
      Ok(None),
      "the end of the list is silent"
    );
    assert_eq!(
      stepped_onto(Meaning::Tab(1), Some(0), &state),
      Ok(None),
      "a tab is not a step"
    );

    Ok(())
  }

  #[test]
  fn a_is_the_row_doing_what_it_says_it_does() -> Result<(), Failure> {
    let (report, pressed) = mpsc::sync_channel(1);
    let Ok(does) = Handler::and_stay(move |_showing| {
      let _test_collects_the_press = report.try_send(());
    });
    let Ok(row) = Row::new("Rename", Aside(""), does);
    let rows = vec![row];
    let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(_down) = apply_meaning(&mut state, Meaning::Step(1), &rows);
    let Ok(chose) = apply_meaning(&mut state, Meaning::Choose, &rows);

    assert_eq!(chose, Outcome::Activate(0, Selection::Chose));

    let Ok(gone) = carried_out(&mut state, &rows, chose);

    assert_eq!(
      gone,
      ActionOutcome::Stay,
      "a row that stays leaves the panel up"
    );
    assert_eq!(
      pressed.try_recv(),
      Ok(()),
      "the row was chosen and nothing ran"
    );

    Ok(())
  }

  #[test]
  fn primary_secondary_and_button_actions_can_close_the_panel() -> Result<(), Failure> {
    let Ok(closes) = Handler::call(|_| ActionOutcome::Close);
    let Ok(row) = Row::new("Close", Aside(""), closes);
    let Ok(offering) = row.offering(|_| ActionOutcome::Close);
    let Ok(press) = crate::page::ButtonPress::labelled("Close", crate::page::Active::No, |_| {});
    let Ok(close_button) =
      crate::page::retained(|_: &dyn crate::page::Showing| ActionOutcome::Close);
    let Ok(button) = Row::pressing(
      vec![crate::page::ButtonPress {
        does: close_button,
        ..press
      }],
      0,
    );
    let rows = vec![offering, button];
    let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    for picked in [
      Outcome::Activate(0, Selection::Chose),
      Outcome::Activate(0, Selection::Else),
      Outcome::Activate(1, Selection::Chose),
    ] {
      let Ok(outcome) = carried_out(&mut state, &rows, picked);

      assert_eq!(outcome, ActionOutcome::Close);
    }

    Ok(())
  }

  #[test]
  fn an_application_handoff_runs_after_the_panel_is_dismissed() -> Result<(), Failure> {
    let (observed, events) = mpsc::sync_channel(2);
    let launched = observed.clone();
    let Ok(handler) = Handler::after_close(move || {
      assert_eq!(launched.try_send("launch"), Ok(()));
      Ok(())
    });
    let Ok(row) = Row::new("Open", Aside(""), handler);
    let rows = vec![row];
    let Ok(page) = Page::new("Menu", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;
    state.at = Some(0);

    let Ok(outcome) = pressed(&mut state, &rows, Keysym::Return);
    assert_eq!(outcome, ActionOutcome::Close);
    assert_eq!(events.try_recv(), Err(mpsc::TryRecvError::Empty));

    let mut dependency = ();
    let Ok(work) = state.model.dismiss(&mut dependency, |_| {
      assert_eq!(observed.try_send("hidden"), Ok(()));
      Ok(())
    });
    let Ok(()) = { work.ok_or("the panel dropped the launch request")? }.run();

    assert_eq!(events.try_recv(), Ok("hidden"));
    assert_eq!(events.try_recv(), Ok("launch"));
    let Ok(repeated) = state.model.dismiss(&mut dependency, |_| Ok(()));
    assert!(repeated.is_none());

    Ok(())
  }

  #[test]
  fn touching_a_command_row_carries_its_words_out_of_the_panel() -> Result<(), Failure> {
    let words = vec![String::from("viewer"), String::from("a file")];
    let Ok(row) = Row::new("Open", Aside(""), Handler::Run(words.clone()));
    let Ok(page) = Page::new("Files", Rows::Fixed(vec![row]));
    let mut state = state_of(vec![page])?;
    let Ok(card) = card();

    let Ok(outcome) = super::tapped(
      &mut state,
      Some(Lands::Row(0)),
      super::Point::default(),
      &card,
    );
    assert_eq!(outcome, ActionOutcome::Close);
    let mut dependency = ();
    let Ok(work) = state.model.dismiss(&mut dependency, |_| Ok(()));
    assert!(matches!(work, Some(super::AfterClose::Command(arguments)) if arguments == words));

    Ok(())
  }

  #[test]
  #[ignore = "opt-in Criterion benchmark of panel launch acceptance"]
  #[cfg_attr(
    dylint_lib = "explicit047_no_captured_permission",
    expect(
      explicit047_no_captured_permission,
      reason = "Criterion Bencher callbacks have no fixture argument; the launch benchmark owns its local panel state"
    )
  )]
  fn benchmark_panel_launch_acceptance() -> Result<(), Failure> {
    use std::hint::black_box;

    let Ok(handler) = Handler::run(&["viewer", "a file"]);
    let Ok(row) = Row::new("Open", Aside(""), handler);
    let rows = vec![row];
    let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;
    state.at = Some(0);
    let mut dependency = ();
    let mut criterion = criterion::Criterion::default().without_plots();
    let _elapsed = criterion.bench_function("panel_launch_acceptance", |bench| {
      bench.iter(|| {
        let Ok(outcome) = pressed(black_box(&mut state), &rows, Keysym::Return);
        let Ok(work) = state.model.dismiss(&mut dependency, |_| Ok(()));
        black_box((outcome, work))
      });
    });

    Ok(())
  }

  struct Door {
    path: PathBuf,
    room: console_core_atomic_writes::filesystem::TemporaryPath,
  }

  fn fixture_room(
    directory: PathBuf,
  ) -> Result<console_core_atomic_writes::filesystem::TemporaryPath, Never> {
    console_core_atomic_writes::filesystem::TemporaryPath::directory(directory, |room, fault| {
      console_core_logging::warn!("could not remove panel fixture {}: {fault}", room.display())
    })
  }

  fn wait_for_tasks(
    tasks: &console_actor::Actor<crate::tasks::Tasks>,
  ) -> Result<console_waiting::Outcome, Never> {
    let Ok(patience) = console_waiting::Schedule::of(Duration::from_secs(10));
    let Ok(ended) =
      console_waiting::clock::LiveClock::run(console_waiting::until(patience, || {
        let Ok(running) = crate::tasks::running_now(tasks);

        Ok(match running.started.len() {
          0 => console_waiting::Ready::Yes,
          1.. => console_waiting::Ready::NotYet,
        })
      }));
    Ok(ended)
  }

  fn wait_for_exit_notification(
    waking: &crate::frames::WakeReceiver,
  ) -> Result<console_waiting::Outcome, Never> {
    let Ok(patience) = console_waiting::Schedule::of(Duration::from_secs(10));
    let Ok(told) =
      console_waiting::clock::LiveClock::run(console_waiting::until(patience, || {
        let Ok(woken) = waking.state();

        Ok(match woken.rows {
          crate::frames::FrameReceived::Yes => console_waiting::Ready::Yes,
          crate::frames::FrameReceived::No => console_waiting::Ready::NotYet,
        })
      }));

    Ok(told)
  }

  fn ended_quietly(
    door: Door,
    tasks: &console_actor::Actor<crate::tasks::Tasks>,
    waking: &crate::frames::WakeReceiver,
  ) -> Result<(), Failure> {
    let Ok(mut launch) = console_core_external_programs::Program::Sh.command();
    launch.args(["-c", ": > \"$1\"", "sh"]).arg(&door.path);
    let opening = console_operating_system::Effect::run(
      console_operating_system::program_lifetime::alongside(),
      &mut launch,
    )?;
    let Ok(ended) = wait_for_tasks(tasks);
    drop(opening);

    match ended {
      console_waiting::Outcome::Happened => {}
      console_waiting::Outcome::RanOut => {
        return Err(Failure::from("the panel task stayed at the fixture FIFO"));
      }
    }

    let Ok(told) = wait_for_exit_notification(waking);
    let Ok(()) = LocalFiles::run(door.room.cleanup());

    match told {
      console_waiting::Outcome::Happened => Ok(()),
      console_waiting::Outcome::RanOut => Err(Failure::from(
        "the panel was not notified when the fixture task exited",
      )),
    }
  }

  fn a_door_held_shut(named: &str) -> Result<Door, Box<dyn std::error::Error>> {
    let room = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(named),
    )?;
    let Ok(owner) = fixture_room(room);
    let door = Door {
      path: owner.join("held"),
      room: owner,
    };
    let Ok(mut making) = console_core_external_programs::Program::Sh.command();
    let made = console_program_lifetime::Effect::run(
      console_program_lifetime::wait_for_exit(),
      making.args(["-c", "mkfifo \"$1\"", "sh"]).arg(&door.path),
    )?;

    match (made).code() {
      ::core::option::Option::Some(0) => Ok(door),
      ::core::option::Option::Some(_) | ::core::option::Option::None => {
        Err(Failure::from(format!("no fifo at {}", door.path.display())))
      }
    }
  }

  fn waiting_at(
    door: &std::path::Path,
    word: &str,
  ) -> Result<console_program_contract::Command, Failure> {
    let at = door.to_str().ok_or("the fixture door path must be UTF-8")?;

    let Ok(command) = console_program_contract::Command::external(
      console_core_external_programs::Program::Sh,
      &["-c", "cat \"$1\" >/dev/null", "sh", at, word],
    );

    Ok(command)
  }

  fn pairing_row(
    names: &console_program_contract::Command,
    runs: &console_program_contract::Command,
  ) -> Result<Row, Never> {
    let running = runs.clone();
    let Ok(does) = Handler::and_stay(move |showing| {
      let Ok(task) = crate::tasks::Task::of(running.clone());

      showing.run(task);
    });
    let Ok(row) = Row::new("Pair", Aside(""), does);

    row.while_running(names, "Pairing")
  }

  fn pairing_fixture() -> Result<(crate::frames::WakeReceiver, Door, State), Failure> {
    let waking = crate::frames::WakeReceiver::open()?;
    let door = a_door_held_shut("progress-during-row-read")?;
    let named = waiting_at(&door.path, "row")?;
    let pairing = waiting_at(&door.path, "process")?;
    let Ok(row) = pairing_row(&named, &pairing);
    let catalogue = vec![row.clone()];
    let Ok(computed) = Rows::computed(move || catalogue.clone());
    let Ok(page) = Page::new("Bluetooth", computed);
    let state = state_of(vec![page])?;
    Ok((waking, door, state))
  }

  #[test]
  fn an_active_task_row_updates_while_a_new_listing_is_still_pending() -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let (waking, door, mut state) = pairing_fixture()?;
    let Ok(mut reads) = super::RowRefresh::new();
    let mut reader = TestReader::default();
    let mut dirty = super::Dirty::No;
    let Ok(()) = reads.update(&mut state, &mut reader, &mut super::Stale::Yes, &mut dirty);
    let Ok(card) = card();
    let Ok(marks) = super::measure_marks();
    let Ok(()) = state.measure_rows(&card, marks);
    let Ok(outcome) = super::tapped(
      &mut state,
      Some(Lands::Row(0)),
      super::Point::default(),
      &card,
    );
    assert_eq!(outcome, ActionOutcome::Stay);

    let Ok(started) = waking.state();
    assert_eq!(started.rows, crate::frames::FrameReceived::Yes);
    let Ok(()) = reads.update(&mut state, &mut reader, &mut super::Stale::No, &mut dirty);
    assert_eq!(dirty, super::Dirty::No);
    let Ok(pending) = reads.pending();
    assert!(pending.is_some());
    assert_eq!(state.refresh_task_rows(), Ok(super::Dirty::Yes));
    assert!(matches!(
      state.row_layout,
      super::LayoutCache::Measured { .. }
    ));
    let active_row = state.rows.first().ok_or("missing pairing row")?;
    assert_eq!(active_row.says, "Pairing");
    assert!(active_row.does.is_none());
    assert!(active_row.more.is_some());
    let wearing = sample_palette()?;
    let Ok(active) = drawn(&state, &card, &wearing);
    let Ok(words) = visible_words(&active.shapes);
    assert!(words.contains(&"Pairing"));
    assert_eq!(state.refresh_task_rows(), Ok(super::Dirty::No));

    ended_quietly(door, &state.tasks, &waking)?;
    assert_eq!(state.refresh_task_rows(), Ok(super::Dirty::Yes));
    let ended_row = state.rows.first().ok_or("missing completed row")?;
    assert_eq!(ended_row.says, "Pair");
    assert!(ended_row.does.is_some());
    assert!(ended_row.more.is_none());
    let Ok(still_pending) = reads.pending();
    assert!(still_pending.is_some());

    Ok(())
  }

  #[test]
  fn a_row_pressed_again_while_what_it_started_runs_starts_nothing()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let waking = crate::frames::WakeReceiver::open()?;
    check_waking(&waking)
  }

  #[cfg(test)]
  fn check_waking(
    waking: &crate::frames::WakeReceiver,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let door = a_door_held_shut("pressed-twice")?;
    let pairing = waiting_at(&door.path, "")?;
    let Ok(row) = pairing_row(&pairing, &pairing);
    let rows = vec![row];
    let Ok(page) = Page::new("Bluetooth", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;
    let Ok(_gone) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
    let Ok(_again) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
    let Ok(running) = crate::tasks::running_now(&state.tasks);
    let started: Vec<_> = running
      .started
      .iter()
      .map(|started| (&started.command, &started.row))
      .collect();

    assert_eq!(
      started,
      vec![(&pairing, &pairing)],
      "a second press started a second pairing"
    );

    let Ok(shown) = crate::tasks::shown(rows, &running);
    let lit = shown.first().ok_or("no row")?;

    assert_eq!(
      (lit.says.as_str(), lit.aside.as_str(), lit.does.is_none()),
      ("Pairing", crate::page::YET, true)
    );

    ended_quietly(door, &state.tasks, waking)?;

    Ok(())
  }

  #[test]
  fn a_row_in_progress_asks_whether_to_stop_and_stopping_ends_what_it_started()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let (waking, door, pairing) = task_fixture(("stopped-from-its-row", ""))?;
    let Ok(row) = pairing_row(&pairing, &pairing);
    let rows = vec![row];
    let Ok(page) = Page::new("Bluetooth", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(_gone) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
    let Ok(running) = crate::tasks::running_now(&state.tasks);
    let Ok(lit) = crate::tasks::shown(rows, &running);
    let Ok(_asked) = carried_out(&mut state, &lit, Outcome::Activate(0, Selection::Else));
    let asked = state
      .sure
      .as_ref()
      .map(|sure| (sure.question.clone(), sure.answers.clone()));

    assert_eq!(
      asked,
      Some((
        "Stop Pairing?".to_string(),
        vec![
          crate::marks::CANCEL.to_string(),
          crate::tasks::STOP.to_string()
        ]
      )),
      "the row in progress did not ask whether to stop"
    );

    let Ok(_outcome) = super::took(&mut state.model, &state.rows, 1);
    let Ok(stopped) = wait_for_tasks(&state.tasks);

    assert_eq!(
      stopped,
      console_waiting::Outcome::Happened,
      "the pairing ran on behind a door nobody opened"
    );

    ended_quietly(door, &state.tasks, &waking)?;

    Ok(())
  }

  fn task_fixture(
    (name, argument): (&str, &str),
  ) -> Result<
    (
      crate::frames::WakeReceiver,
      Door,
      console_program_contract::Command,
    ),
    Failure,
  > {
    let waking = crate::frames::WakeReceiver::open()?;
    let door = a_door_held_shut(name)?;
    let command = waiting_at(&door.path, argument)?;
    Ok((waking, door, command))
  }

  #[test]
  fn what_a_question_from_a_row_starts_is_that_row_in_progress()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let (waking, door, plain) = task_fixture(("asked-from-a-row", ""))?;
    let typed = waiting_at(&door.path, "1234")?;
    let answering = typed.clone();
    let Ok(asks) = Handler::and_stay(move |showing| {
      let answering_2 = answering.clone();

      let Ok(answer) =
        crate::page::retained(move |confirmed: &dyn crate::page::Showing, _: &str| {
          let Ok(task) = crate::tasks::Task::of(answering_2.clone());
          confirmed.run(task);
        });

      showing.ask("PIN", answer);
    });
    let Ok(question) = Row::new("Pair", Aside(""), asks);
    let Ok(row) = question.while_running(&plain, "Pairing");
    let rows = vec![row];
    let Ok(page) = Page::new("Bluetooth", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(_gone) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

    state.at = Some(0);

    let Ok(()) = super::submit_answer(&mut state.model, &state.rows);
    let Ok(running) = crate::tasks::running_now(&state.tasks);
    let Ok(shown) = crate::tasks::shown(rows, &running);
    let lit = shown.first().ok_or("no row")?;

    let started: Vec<_> = running
      .started
      .iter()
      .map(|started| (&started.command, &started.row))
      .collect();

    assert_eq!(started, vec![(&typed, &plain)]);
    assert_eq!(
      lit.progress(),
      Ok(crate::page::Progress::Running),
      "the row the PIN was typed for is not in progress"
    );

    ended_quietly(door, &state.tasks, &waking)?;

    Ok(())
  }

  #[test]
  fn what_a_row_asks_for_while_it_runs_is_what_the_panel_does_next() -> Result<(), Failure> {
    let Ok(does) = Handler::and_stay(|showing| {
      showing.turn_to(1);
    });
    let Ok(row) = Row::new("Copy", Aside(""), does);
    let rows = vec![row];
    let Ok(here) = Page::new("Files", Rows::Fixed(rows.clone()));
    let Ok(there) = Page::new("Places", Rows::Fixed(Vec::new()));
    let mut state = state_of(vec![here, there])?;

    let Ok(_gone) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

    assert_eq!(state.here, 1, "the row asked for the tab beside it");

    Ok(())
  }

  #[test]
  fn entering_a_page_and_backing_out_of_it_apply_their_callbacks() -> Result<(), Failure> {
    let Ok(page) = page("Settings", &["First", "Second"]);
    let (record, callbacks) = mpsc::sync_channel(3);
    let arriving = record.clone();
    let Ok(page_2) = page.on_arriving(move |_| {
      let _sent = arriving.try_send("Arrived");
    });
    let Ok(page_3) = page_2.on_back(move |showing| {
      let _sent = record.try_send("Back");
      showing.replace(1);
      ActionOutcome::Stay
    });
    let mut state = state_of(vec![page_3])?;
    let Ok(outcome) = super::entered(&mut state.model);
    assert_eq!(outcome, ActionOutcome::Stay);
    assert_eq!(callbacks.try_recv(), Ok("Arrived"));

    let rows = state.rows.clone();
    let Ok(outcome_2) = pressed(&mut state, &rows, Keysym::Escape);
    assert_eq!(outcome_2, ActionOutcome::Stay);
    assert_eq!(callbacks.try_recv(), Ok("Back"));
    assert_eq!(state.at, Some(1));

    let Ok(card) = card();
    let back = landing(&state, &card, Lands::Back)?;
    let Ok(outcome_3) = super::tapped(&mut state, Some(back.lands), back.panel.at, &card);
    assert_eq!(outcome_3, ActionOutcome::Stay);
    assert_eq!(callbacks.try_recv(), Ok("Back"));
    Ok(())
  }

  #[test]
  fn tapping_back_dismisses_the_prompt_without_running_the_pages_back_action()
  -> Result<(), Failure> {
    let Ok(page) = page("Settings", &["First"]);
    let Ok(page_2) = page.on_back(|_| ActionOutcome::Close);
    let mut state = state_of(vec![page_2])?;
    let Ok(answer) = empty_answer();
    let Ok(()) = super::effects::dispatch(
      &mut state.model,
      &[],
      super::effects::Source::Page,
      |showing, _| showing.ask("Password", answer),
    );
    let Ok(card) = card();
    let back = landing(&state, &card, Lands::Back)?;

    let Ok(outcome) = super::tapped(&mut state, Some(back.lands), back.panel.at, &card);
    assert_eq!(outcome, ActionOutcome::Stay);
    assert!(state.asking.is_none());
    Ok(())
  }

  #[test]
  fn b_over_a_picture_puts_the_picture_away_and_not_the_panel() -> Result<(), Failure> {
    let Ok(one) = page("One", &["a"]);
    let mut state = state_of(vec![one])?;

    state.opened = Opened::Expanded;

    let Ok(back) = apply_meaning(&mut state, Meaning::Close, &[]);

    assert_eq!(back, Outcome::Redrawn);
    assert_eq!(state.opened, Opened::No);

    let Ok(away) = apply_meaning(&mut state, Meaning::Close, &[]);

    assert_eq!(away, Outcome::Closing, "the second press is the panel's");

    Ok(())
  }

  #[test]
  fn b_puts_the_panel_away_and_the_shoulders_turn_the_page() -> Result<(), Failure> {
    let Ok(one) = page("One", &["a"]);
    let Ok(two) = page("Two", &["b"]);
    let mut state = state_of(vec![one, two])?;

    let Ok(along) = apply_meaning(&mut state, Meaning::Tab(1), &[]);

    assert_eq!(along, Outcome::Redrawn);
    assert_eq!(state.here, 1);

    let Ok(away) = apply_meaning(&mut state, Meaning::Close, &[]);

    assert_eq!(away, Outcome::Closing);

    Ok(())
  }

  #[test]
  fn a_highlight_under_the_card_brings_the_list_up_to_it() {
    let room = crate::fitting::ROW.within_limits_multiply(4);
    let layout = &super::RowLayout::Uniform;

    let top = Viewport { room, y: 0 };

    assert_eq!(scrolled(None, top, layout), Ok(0));
    assert_eq!(
      scrolled(Some(2), top, layout),
      Ok(0),
      "a row already in the room does not move it"
    );
    assert_eq!(
      scrolled(Some(5), top, layout),
      Ok(crate::fitting::ROW.within_limits_multiply(2)),
      "the sixth row of four is two rows down"
    );
    assert_eq!(
      scrolled(
        Some(1),
        Viewport {
          room,
          y: crate::fitting::ROW.within_limits_multiply(3)
        },
        layout,
      ),
      Ok(crate::fitting::ROW),
      "stepping back up brings the row to the top"
    );
  }

  #[test]
  fn a_long_window_title_wraps_above_the_next_row() -> Result<(), Failure> {
    let title = "Workspace 2 — A window with a long document title that needs several lines \
      to show its name, location, and the rest of its text on the handheld screen";
    let Ok(row) = Row::stacked(Picture::None, "Writer", Aside(title));
    let Ok(handler) = Handler::and_stay(|_| {});
    let Ok(row_2) = row.choosing(handler);
    let Ok(opening) = row_2.opening();
    let Ok(next) = said_row("Next window");
    let Ok(page) = Page::new("Task Manager", Rows::Fixed(vec![opening, next]));
    let mut state = state_of(vec![page])?;
    let card = Card {
      x: 0,
      y: 0,
      width: 360,
      height: 520,
    };
    let Ok(marks) = super::measure_marks();
    let Ok(()) = state.measure_rows(&card, marks);
    let wearing = sample_palette()?;
    let Ok(panelled) = drawn(&state, &card, &wearing);
    check_panelled(title, &state, &panelled)
  }

  #[cfg(test)]
  fn check_panelled(title: &str, state: &State, panelled: &Panelled) -> Result<(), Failure> {
    let text = |said: &str| {
      panelled.shapes.iter().find_map(|shape| match shape {
        super::Shape::Text(text) => (text.said == said).then_some(text),
        super::Shape::Panel(_)
        | super::Shape::Picture(_)
        | super::Shape::Cropped(_)
        | super::Shape::Line(_)
        | super::Shape::Clip(_) => None,
      })
    };
    let name = text("Writer").ok_or("missing application name")?;
    let detail = text(title).ok_or("missing complete window title")?;
    let next_text = text("Next window").ok_or("missing next window")?;
    let Ok(lines) = console_draw_painting::wrapped(
      super::Run {
        said: &detail.said,
        weight: detail.weight,
        width: detail.width,
      },
      &detail.font,
    );
    let Ok(size) = console_draw_painting::measure_text(
      super::Run {
        said: &detail.said,
        weight: detail.weight,
        width: detail.width,
      },
      &detail.font,
    );
    let Ok(height) = fitted::<u32, i32>(size.height);
    let Ok(layout) = state.layout();
    let Ok((second, _)) = layout.row(1);

    assert!(lines.len() > 2);
    assert_eq!(name.at.x, detail.at.x);
    assert!(name.at.y < detail.at.y);
    assert!(detail.at.y.within_limits_add(height) < next_text.at.y);
    assert!(second.top > crate::fitting::ROW);
    assert_eq!(
      scrolled(
        Some(1),
        Viewport {
          room: second.height,
          y: 0
        },
        layout
      ),
      Ok(second.top)
    );
    Ok(())
  }

  #[test]
  fn a_page_that_can_be_searched_is_driven_as_a_search_line() -> Result<(), Failure> {
    let Ok(plain) = Page::new("Settings", Rows::Fixed(Vec::new()));
    let Ok(sought) = Page::new("Menu", Rows::Fixed(Vec::new()));
    let Ok(sought_2) = sought.searching("Type to narrow the list", |_showing, _word| {});
    let plain_2 = state_of(vec![plain])?;
    let sought_3 = state_of(vec![sought_2])?;

    assert_eq!(driving(&plain_2), Ok(Driving::Panel));
    assert_eq!(driving(&sought_3), Ok(Driving::Search));

    Ok(())
  }

  fn drawn_text<'a>(panel: &'a Panelled, words: &str) -> Result<&'a super::Text, Failure> {
    let Ok(mut runs) = console_core_shapes::text_runs(&panel.shapes);
    runs
      .find(|text| text.said == words)
      .ok_or_else(|| Failure::from(format!("missing text {words:?}")))
  }

  fn check_caption(panelled: &Panelled) -> Result<(), Failure> {
    let picture = panelled.shapes.iter().find_map(|shape| match shape {
      Shape::Picture(picture) => Some(picture.clone()),
      Shape::Panel(_) | Shape::Text(_) | Shape::Cropped(_) | Shape::Line(_) | Shape::Clip(_) => {
        None
      }
    });
    let picture_drawn = picture.as_ref().ok_or("the frame was never drawn")?;
    let caption_drawn = drawn_text(panelled, "Where are we?")?;
    let Ok(left) = picture_drawn.left();
    let Ok(middle) = left.midpoint();
    let caption_y = f64::from(caption_drawn.at.y);
    assert!(caption_y < left.end.y, "caption extends below picture");

    assert!(
      caption_y > middle.y,
      "the words are not over the foot of the picture: {caption_drawn:?} on {picture:?}"
    );

    Ok(())
  }

  #[test]
  fn what_a_film_says_is_drawn_over_the_foot_of_its_picture_and_goes_when_it_stops()
  -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let film = PathBuf::from("/nowhere/said-over.mkv");
    let Ok(playing) = Row::picture(Picture::Playing(Some(film.clone())));
    let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![playing]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![page])?;
    let frame = super::Pixels {
      width: 4,
      height: 3,
      stride: 16,
      bytes: vec![9; 48],
    };
    let Ok(_first_look) = drawn(&state, &card, &wearing);
    let Ok(()) = crate::frames::insert(&film, frame.clone(), vec![String::from("Where are we?")]);
    let Ok(panelled) = drawn(&state, &card, &wearing);

    check_caption(&panelled)?;

    let Ok(()) = crate::frames::insert(&film, frame, Vec::new());
    let Ok(panelled_2) = drawn(&state, &card, &wearing);
    let Ok(remaining) = visible_words(&panelled_2.shapes);
    let still_said = remaining.contains(&"Where are we?");

    assert!(
      !still_said,
      "the words stayed after the film stopped saying them"
    );

    Ok(())
  }

  #[test]
  fn a_picture_being_looked_at_is_drawn_across_the_card_with_its_rows_still_under_it()
  -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("panel-looked-at"),
    )?;
    let at = folder.join("panel-looked-at.png");
    crate::frames::a_red_picture(
      &at,
      console_core_geometry::Size {
        width: 400,
        height: 300,
      },
    )?;

    let Ok(looked) = Row::picture(Picture::Showing(Some(at.clone())));
    let Ok(name) = said_row("red.png");
    let Ok(place) = said_row("1 of 3");
    let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![looked, name, place]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![page])?;
    let Ok(initial) = drawn(&state, &card, &wearing);
    let moving = initial
      .moving
      .ok_or("the looked-at picture has no layout")?;
    let Ok(_ready) = crate::frames::current(&moving.of, moving.room);
    check_patience(&at, wearing, card, &state)
  }

  #[cfg(test)]
  fn check_patience(
    at: &Path,
    wearing: Wearing,
    card: Card,
    state: &State,
  ) -> Result<(), Failure> {
    let Ok(patience) = console_waiting::Schedule::of(Duration::from_secs(20));

    let Ok(looked_at) =
      console_waiting::clock::LiveClock::run(console_waiting::until_some(patience, || {
        let Ok(panelled) = drawn(state, &card, &wearing);

        Ok(panelled.shapes.iter().find_map(|shape| match shape {
          Shape::Picture(picture) => {
            let Ok(size) = picture.pixel_size();
            Some(size)
          }
          Shape::Panel(_)
          | Shape::Text(_)
          | Shape::Cropped(_)
          | Shape::Line(_)
          | Shape::Clip(_) => None,
        }))
      }));
    LocalFiles::run(console_core_atomic_writes::filesystem::remove_file(at))?;

    let drawn_picture = looked_at.ok_or("the picture being looked at was never drawn")?;
    let Ok(row_tall) = fitted::<i32, u32>(crate::fitting::ROW);

    assert!(
      drawn_picture.height > row_tall.within_limits_multiply(3),
      "a picture looked at is drawn the size of a row: {looked_at:?}"
    );
    assert!(
      drawn_picture
        .width
        .within_limits_multiply(3)
        .abs_diff(drawn_picture.height.within_limits_multiply(4))
        <= 4,
      "the picture is stretched: {looked_at:?}"
    );

    let Ok(panelled) = drawn(state, &card, &wearing);
    let Ok(rows) = landing_on_rows(&panelled);
    let Ok(card_bounds) = card.bounds();

    assert_eq!(
      rows.len(),
      3,
      "every row under the picture is still on the card"
    );

    for row in rows {
      let Ok(bounds) = row.panel.bounds();

      assert!(
        bounds.y1 <= card_bounds.y1,
        "a row fell off the card: {row:?}"
      );
    }

    Ok(())
  }

  #[test]
  fn a_film_on_the_card_says_where_its_frames_go_and_a_frame_of_any_shape_fits_there()
  -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let Ok(playing) = Row::picture(Picture::Playing(Some(PathBuf::from("/nowhere/a-film.mkv"))));
    let Ok(name) = said_row("a-film.mkv");
    let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![playing, name]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![page])?;

    let Ok(panelled) = drawn(&state, &card, &wearing);
    let moving = panelled
      .moving
      .ok_or("a film on the card says where its frames go")?;
    let Ok(row_tall) = fitted::<i32, u32>(crate::fitting::ROW);

    assert!(
      moving.room.height > row_tall.within_limits_multiply(3),
      "{moving:?}"
    );

    for (wide, tall) in [(1920, 1080), (1080, 1920), (16, 16)] {
      let pixels = console_core_shapes::Pixels {
        width: wide,
        height: tall,
        stride: 4,
        bytes: Vec::new(),
      };
      let Ok(picture) = super::place_picture(&moving, pixels);
      let Ok(room) = super::Rectangle::from_pixels(moving.at, moving.room);
      let Ok(room_bounds) = room.bounds();
      let Ok(bounds) = picture.bounds();
      let Ok(size) = picture.pixel_size();

      assert!(bounds.x0 >= f64::from(room_bounds.x0), "{picture:?}");
      assert!(bounds.y0 >= f64::from(room_bounds.y0), "{picture:?}");
      assert!(
        bounds.x1 <= f64::from(room_bounds.x1),
        "{picture:?} spills out of {moving:?}"
      );
      assert!(
        bounds.y1 <= f64::from(room_bounds.y1),
        "{picture:?} spills out of {moving:?}"
      );
      assert!(
        u64::from(size.width)
          .within_limits_multiply(u64::from(tall))
          .abs_diff(u64::from(size.height).within_limits_multiply(u64::from(wide)))
          <= u64::from(wide.max(tall)),
        "{wide}x{tall} drawn {size:?}"
      );
    }

    Ok(())
  }

  #[test]
  fn only_a_page_that_opens_on_a_picture_gives_its_first_row_the_room() {
    let Ok(looked) = Row::picture(Picture::Showing(None));
    let Ok(playing) = Row::picture(Picture::Playing(None));
    let Ok(a) = said_row("a");
    let Ok(b) = said_row("b");
    let room = crate::fitting::ROW.within_limits_multiply(10);
    let layout = &super::RowLayout::Uniform;

    assert_eq!(
      stage(&[looked, a.clone(), b.clone()], room, layout),
      Ok(crate::fitting::ROW.within_limits_multiply(7))
    );
    assert_eq!(
      stage(&[playing], room, layout),
      Ok(crate::fitting::ROW.within_limits_multiply(9))
    );
    assert_eq!(stage(&[a, b], room, layout), Ok(0));
    assert_eq!(stage(&[], room, layout), Ok(0));
  }

  #[test]
  fn a_search_edits_and_notifies_with_control_backspace() -> Result<(), Failure> {
    let (sent, heard) = mpsc::sync_channel(1);
    let Ok(page) = Page::new("Menu", Rows::Fixed(Vec::new()));
    let Ok(searchable) = page.searching("Search", move |_, query| {
      assert!(matches!(sent.try_send(query.to_owned()), Ok(())));
    });
    let mut state = state_of(vec![searchable])?;
    let Ok(typed) = TextField::holding("one two");
    state.model.typed = typed;
    let Ok(press) = super::KeyPress::with_modifiers(Keysym::BackSpace, super::KeyPress::CONTROL);
    let Ok(driving) = driving(&state);
    let Ok(meaning) = crate::keys::meaning(press.key, driving);

    let Ok(outcome) = pressed_here(&mut state.model, &[], press, meaning, driving);
    let query = heard.try_recv()?;

    assert_eq!(outcome, ActionOutcome::Stay);
    assert_eq!(state.model.typed.text(), Ok("one "));
    assert_eq!(query, "one ");

    Ok(())
  }

  fn search_key_press(
    code: console_input_event_devices::KeyCode,
    symbol: Keysym,
    kind: super::KeyPressKind,
  ) -> Result<console_draw_surface::PhysicalKeyPress, Never> {
    Ok(console_draw_surface::PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: 0,
      translated: super::KeyPress {
        key: symbol,
        kind,
        modifiers: 0,
      },
    })
  }

  #[test]
  fn direct_input_precedes_counts_and_navigation_restores_focused_enter() -> Result<(), Failure> {
    use super::KeyPressKind::Initial;
    use crate::page::KeyOutcome;
    use console_input_event_devices::KeyCode;

    let (record, chosen) = mpsc::sync_channel(2);
    let Ok(buttons) = transport(&record);
    let (typed, received) = mpsc::sync_channel(4);
    let Ok(page) = Page::new("Keys", Rows::Fixed(vec![buttons]));
    let Ok(keypad) = page.on_key(move |key| match key {
      Keysym::_3 | Keysym::plus | Keysym::Return => {
        assert_eq!(typed.try_send(key), Ok(()));
        Ok(KeyOutcome::Handled)
      }
      _ => Ok(KeyOutcome::Ignored),
    });
    let mut state = state_of(vec![keypad])?;
    state.at = Some(0);
    let Ok(card) = card();
    let wearing = sample_palette()?;
    let Ok(view) = drawn(&state, &card, &wearing);
    let Ok(mut reported) = focused_report();
    let mut input = super::input::PanelInput {
      state: &mut state,
      step_sound: &mut |_| Ok(()),
      view: &view,
      card: &card,
      room: card.height,
      finger: &mut None,
      reported: &mut reported,
      dirty: &mut super::Dirty::No,
      stale: &mut super::Stale::No,
    };
    let Ok(enter) = search_key_press(KeyCode::KEY_ENTER, Keysym::Return, Initial);
    let Ok(three) = search_key_press(KeyCode::KEY_3, Keysym::_3, Initial);
    let mut shortcut = three;
    shortcut.translated.modifiers = super::KeyPress::CONTROL;
    shortcut.depressed_modifiers = super::KeyPress::CONTROL;
    let Ok(mut plus) = search_key_press(KeyCode::KEY_EQUAL, Keysym::plus, Initial);
    plus.translated.modifiers = 1;
    plus.depressed_modifiers = 1;
    let Ok(right) = search_key_press(KeyCode::KEY_RIGHT, Keysym::Right, Initial);

    assert_eq!(input.key(enter), Ok(ActionOutcome::Stay));
    assert_eq!(chosen.try_recv(), Ok(1));
    *input.stale = super::Stale::No;
    assert_eq!(input.key(three), Ok(ActionOutcome::Stay));
    assert_eq!(*input.stale, super::Stale::Yes);
    assert_eq!(received.try_recv(), Ok(Keysym::_3));
    assert_eq!(input.key(plus), Ok(ActionOutcome::Stay));
    assert_eq!(received.try_recv(), Ok(Keysym::plus));
    assert_eq!(input.key(shortcut), Ok(ActionOutcome::Stay));
    assert_eq!(input.key(enter), Ok(ActionOutcome::Stay));
    assert_eq!(received.try_recv(), Ok(Keysym::Return));
    assert_eq!(input.key(right), Ok(ActionOutcome::Stay));
    assert_eq!(input.key(enter), Ok(ActionOutcome::Stay));
    assert_eq!(chosen.try_recv(), Ok(2));

    Ok(())
  }

  #[test]
  fn escape_leaves_search_and_keeps_the_app_open() -> Result<(), Failure> {
    use super::KeyPressKind::{Initial, Repeated};
    use console_input_event_devices::KeyCode;

    let Ok(stay) = Handler::and_stay(|_| {});
    let Ok(first) = Row::new("First", Aside(""), stay.clone());
    let Ok(second) = Row::new("Second", Aside(""), stay);
    let Ok(page) = Page::new("Menu", Rows::Fixed(vec![first, second]));
    let Ok(page_2) = page.searching("Search", |_, _| {});
    let mut state = state_of(vec![page_2])?;
    state.framing = super::Framing::Window;
    state.at = Some(0);
    let Ok(query) = TextField::holding("second");
    state.typed = query;
    let Ok(card) = card();
    let wearing = sample_palette()?;
    let Ok(view) = drawn(&state, &card, &wearing);
    let Ok(mut reported) = focused_report();
    let (record, heard) = mpsc::sync_channel(1);
    let mut input = super::input::PanelInput {
      state: &mut state,
      step_sound: &mut move |row| {
        assert_eq!(record.try_send(row), Ok(()));
        Ok(())
      },
      view: &view,
      card: &card,
      room: card.height,
      finger: &mut None,
      reported: &mut reported,
      dirty: &mut super::Dirty::No,
      stale: &mut super::Stale::No,
    };
    let Ok(escape) = search_key_press(KeyCode::KEY_ESC, Keysym::Escape, Initial);
    let Ok(repeated) = search_key_press(KeyCode::KEY_ESC, Keysym::Escape, Repeated);
    let Ok(down) = search_key_press(KeyCode::KEY_J, Keysym::j, Initial);

    assert!(matches!(
      super::text_input_state(input.state, &card),
      Ok(Some(_))
    ));
    assert_eq!(input.key(escape), Ok(ActionOutcome::Stay));
    assert!(matches!(
      super::text_input_state(input.state, &card),
      Ok(None)
    ));
    assert_eq!(input.key(repeated), Ok(ActionOutcome::Stay));
    assert_eq!(input.key(down), Ok(ActionOutcome::Stay));
    assert_eq!(input.state.at, Some(1));
    assert_eq!(input.state.typed.text(), Ok("second"));

    let search = view
      .touching
      .iter()
      .find(|region| region.lands == Lands::Search)
      .ok_or("missing search field")?;
    let Ok(outcome) = super::tapped(input.state, Some(search.lands), search.panel.at, &card);
    assert_eq!(outcome, ActionOutcome::Stay);
    assert_eq!(driving(input.state), Ok(Driving::Search));
    assert_eq!(input.key(escape), Ok(ActionOutcome::Stay));
    assert_eq!(input.key(escape), Ok(ActionOutcome::Stay));
    assert_eq!(driving(input.state), Ok(Driving::Panel));
    assert_eq!(input.state.typed.text(), Ok("second"));
    let Ok(steps) = collected(&heard);
    assert_eq!(steps, [1]);
    Ok(())
  }

  #[test]
  fn escape_can_dismiss_a_picker_but_cannot_close_a_window_through_back() -> Result<(), Failure> {
    let Ok(page) = page("Settings", &["First"]);
    let Ok(root) = page.on_back(|_| ActionOutcome::Close);
    let mut state = state_of(vec![root])?;
    state.framing = super::Framing::Window;
    assert_eq!(
      pressed(&mut state, &[], Keysym::Escape),
      Ok(ActionOutcome::Stay)
    );
    assert_eq!(
      pressed(&mut state, &[], Keysym::BackSpace),
      Ok(ActionOutcome::Close)
    );

    state.framing = super::Framing::Card;
    assert_eq!(
      pressed(&mut state, &[], Keysym::Escape),
      Ok(ActionOutcome::Close)
    );
    Ok(())
  }

  #[test]
  fn tab_and_shift_tab_return_to_search_after_escape() -> Result<(), Failure> {
    use super::KeyPress;
    use super::KeyPressKind::{Initial, Repeated};

    let Ok(page) = Page::new("Menu", Rows::Fixed(Vec::new()));
    let Ok(searchable) = page.searching("Search", |_, _| {});
    let mut state = state_of(vec![searchable])?;
    let Ok(query) = TextField::holding("second");
    state.typed = query;
    let presses = [
      (Keysym::Escape, 0, Initial, Driving::Panel),
      (Keysym::Tab, KeyPress::CONTROL, Initial, Driving::Panel),
      (Keysym::Tab, 0, Initial, Driving::Search),
      (Keysym::Tab, 0, Repeated, Driving::Search),
      (Keysym::Tab, 0, Initial, Driving::Panel),
      (Keysym::ISO_Left_Tab, 1, Initial, Driving::Search),
      (Keysym::s, 0, Initial, Driving::Search),
    ];

    for (key, modifiers, kind, focused) in presses {
      let press = KeyPress {
        key,
        modifiers,
        kind,
      };
      let Ok(before) = driving(&state);
      let Ok(meaning) = crate::keys::meaning(key, before);

      assert_eq!(
        pressed_here(&mut state.model, &[], press, meaning, before),
        Ok(ActionOutcome::Stay)
      );
      assert_eq!(driving(&state), Ok(focused), "after {press:?}");
    }

    assert_eq!(state.typed.text(), Ok("seconds"));
    Ok(())
  }

  #[test]
  fn the_line_to_type_in_stands_over_the_rows_and_pushes_them_down() -> Result<(), Failure> {
    let Ok(aether) = said_row("Aether");
    let Ok(page) = Page::new("Menu", Rows::Fixed(vec![aether]));
    let Ok(page_2) = page.searching("Type to narrow the list", |_showing, _word| {});
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![page_2])?;

    let Ok(panelled) = drawn(&state, &card, &wearing);

    let Ok(rows) = landing_on_rows(&panelled);
    let first = rows.first().ok_or("a page with one row drew no row")?;
    let Ok(start) = rows_start(&card);

    assert_eq!(
      first.panel.at.y,
      start.within_limits_add(crate::fitting::ROW),
      "the rows begin a line below where they would without one to type in"
    );

    Ok(())
  }

  #[test]
  fn a_row_of_cells_draws_every_cell_and_lights_the_one_that_is_now() -> Result<(), Failure> {
    let Ok(before) = crate::page::Cell::new("8", crate::page::Active::No);
    let Ok(today) = crate::page::Cell::new("9", crate::page::Active::Yes);
    let Ok(row) = Row::celled(vec![before, today]);
    let Ok(page) = Page::new("Calendar", Rows::Fixed(vec![row]));
    let (_, _, wearing, panelled) = rendered_page(page)?;
    let eight = drawn_text(&panelled, "8")?;
    let nine = drawn_text(&panelled, "9")?;

    assert!(
      eight.at.x < nine.at.x,
      "the cells stand in the order they were given"
    );
    assert_eq!(nine.ink, wearing.night, "today is not lit");
    assert_eq!(eight.ink, wearing.text);

    Ok(())
  }

  fn transport(taken: &mpsc::SyncSender<u32>) -> Result<Row, Never> {
    let presses: Vec<crate::page::ButtonPress> = [
      crate::icons::Icon::Previous,
      crate::icons::Icon::Play,
      crate::icons::Icon::Next,
    ]
    .into_iter()
    .zip(0u32..)
    .map(|(icon, at)| {
      let report = taken.clone();
      let Ok(press) = crate::page::ButtonPress::new(icon, crate::page::Active::No, move |_| {
        let _test_reads_the_chosen_button = report.try_send(at);
      });

      press
    })
    .collect();

    Row::pressing(presses, 1)
  }

  #[test]
  fn a_primary_key_keeps_its_accent_and_marks_keyboard_focus() -> Result<(), Failure> {
    let wearing = sample_palette()?;
    let Ok(key) = crate::page::ButtonPress::labelled("=", crate::page::Active::No, |_| {});
    let Ok(primary) = key.styled(crate::page::ButtonStyle::Filled);
    let frame = console_core_shapes::Panel {
      at: super::Point { x: 0, y: 0 },
      size: Size {
        width: 48,
        height: 48,
      },
      round: super::Round(12),
      fill: wearing.night,
      edge: super::Edge::None,
    };
    let Ok((ready, ink)) = super::press_face(frame, &primary, super::Highlight::No, &wearing);
    let Ok((focused, _)) = super::press_face(frame, &primary, super::Highlight::Yes, &wearing);

    assert_eq!((ready.fill, ink), (wearing.pink, wearing.night));
    assert_eq!(focused.fill, ready.fill);
    assert_eq!(ready.edge, super::Edge::None);
    assert_eq!(
      focused.edge,
      super::Edge::Of {
        wide: super::CARD_EDGE,
        color: wearing.night
      }
    );
    Ok(())
  }

  #[test]
  fn a_strip_of_buttons_draws_each_one_where_a_finger_can_press_it() -> Result<(), Failure> {
    let (record, taken) = mpsc::sync_channel(8);
    let Ok(transport) = transport(&record);
    let rows = vec![transport];
    let Ok(page) = Page::new("Viewing", Rows::Fixed(rows.clone()));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let mut state = state_of(vec![page])?;

    let Ok(panelled) = drawn(&state, &card, &wearing);
    let presses: Vec<&HitRegion> = panelled
      .touching
      .iter()
      .reject(|touching| !matches!(touching.lands, Lands::ButtonPress { .. }))
      .collect();

    assert_eq!(
      presses.len(),
      3,
      "a transport with three buttons drew {} of them",
      presses.len()
    );
    assert!(
      presses
        .iter()
        .zip(presses.iter().skip(1))
        .all(|(one, next)| one.panel.at.x < next.panel.at.x),
      "the buttons stand in order"
    );

    let Ok(play) = crate::icons::Icon::Play.glyph();
    let drew_play = panelled.shapes.iter().any(|shape| match shape {
      super::Shape::Text(text) => text.said == play,
      super::Shape::Panel(_)
      | super::Shape::Picture(_)
      | super::Shape::Cropped(_)
      | super::Shape::Line(_)
      | super::Shape::Clip(_) => false,
    });

    assert!(drew_play, "nothing on the glass says where play is");

    let next = presses.get(2).ok_or("no third button")?;
    let Ok(half_width) = fitted::<u32, i32>(::core::primitive::u32::wrapping_div(
      next.panel.size.width,
      2,
    ));
    let Ok(half_height) = fitted::<u32, i32>(::core::primitive::u32::wrapping_div(
      next.panel.size.height,
      2,
    ));
    let at = super::Point {
      x: next.panel.at.x.within_limits_add(half_width),
      y: next.panel.at.y.within_limits_add(half_height),
    };
    let Ok(target) = super::hit_test(&panelled.touching, at);
    assert_eq!(target, Some(next.lands));
    let Ok(gone) = super::tapped(&mut state, target, at, &card);

    assert_eq!(gone, ActionOutcome::Stay);
    assert_eq!(
      taken.try_recv(),
      Ok(2),
      "a tap on next pressed something else"
    );
    let Ok(gone_2) = pressed(&mut state, &rows, Keysym::Return);
    assert_eq!(gone_2, ActionOutcome::Stay);
    assert_eq!(taken.try_recv(), Ok(2));

    Ok(())
  }

  #[test]
  fn a_strip_of_buttons_stands_on_the_card_with_no_row_behind_it() -> Result<(), Failure> {
    let (record, _taken) = mpsc::sync_channel(8);
    let Ok(transport) = transport(&record);
    let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![transport]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let mut state = state_of(vec![page])?;

    state.at = Some(0);

    let Ok(panelled) = drawn(&state, &card, &wearing);
    let Ok(button_wide) = fitted::<i32, u32>(super::PRESS_WIDE);
    let behind: Vec<&console_core_shapes::Panel> = panelled
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        super::Shape::Panel(panel) => Some(panel),
        super::Shape::Text(_)
        | super::Shape::Picture(_)
        | super::Shape::Cropped(_)
        | super::Shape::Line(_)
        | super::Shape::Clip(_) => None,
      })
      .reject(|panel| ![&wearing.ground, &wearing.pink].contains(&&panel.fill))
      .reject(|panel| !(panel.size.width > button_wide))
      .collect();

    assert!(
      behind.is_empty(),
      "the buttons sit on a row: {:?}",
      behind
        .iter()
        .map(|panel| panel.size.width)
        .collect::<Vec<_>>()
    );

    Ok(())
  }

  fn keypad_page() -> Result<Page, Never> {
    let Ok(number) = Row::headline(
      Picture::None,
      crate::page::Headline {
        title: "12 +".to_string(),
        big: "34".to_string(),
        alignment: crate::page::Alignment::Trailing,
        ..crate::page::Headline::default()
      },
    );
    let mut rows = vec![number];

    for _ in 0..5 {
      let presses: Vec<crate::page::ButtonPress> = ["7", "8", "9", "+"]
        .into_iter()
        .map(|says| {
          let Ok(press) =
            crate::page::ButtonPress::labelled(says, crate::page::Active::No, |_| ());

          press
        })
        .collect();
      let Ok(row) = Row::pressing(presses, 0);

      rows.push(row);
    }

    Page::new("Calculator", Rows::Fixed(rows))
  }

  #[test]
  fn a_row_of_written_keys_fills_the_card_from_edge_to_edge() -> Result<(), Failure> {
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let Ok(keypad) = keypad_page();
    let state = state_of(vec![keypad])?;
    let Ok(panelled) = drawn(&state, &card, &wearing);
    let keys: Vec<&console_core_shapes::Panel> = panelled
      .touching
      .iter()
      .reject(|region| !matches!(region.lands, super::Lands::ButtonPress { row: 1, which: _ }))
      .map(|region| &region.panel)
      .collect();
    let Ok(left) = super::inside_left(&card);
    let Ok(right) = super::inside_right(&card);
    let (first, last) = keys
      .first()
      .zip(keys.last())
      .ok_or("the keypad drew no keys")?;
    let Ok(last_wide) = fitted::<u32, i32>(last.size.width);
    let reaches = last.at.x.within_limits_add(last_wide);

    assert_eq!(keys.len(), 4);
    assert!(
      first.at.x.within_limits_subtract(left).abs() <= 4,
      "the first key stands at {}, off the edge at {left}",
      first.at.x
    );
    assert!(
      right.within_limits_subtract(reaches).abs() <= 4,
      "the last key ends at {reaches}, short of the edge at {right}"
    );

    Ok(())
  }

  #[test]
  fn a_trailing_headline_draws_its_number_at_the_right_and_under_the_title_strip()
  -> Result<(), Failure> {
    let Ok(keypad) = keypad_page();
    let (_, card, _, panelled) = rendered_page(keypad)?;
    let number = drawn_text(&panelled, "34")?;
    let key = panelled
      .touching
      .iter()
      .find(|region| matches!(region.lands, super::Lands::ButtonPress { row: 1, which: 0 }))
      .ok_or("the keypad drew no keys")?;
    let Ok(right) = super::inside_right(&card);
    let Ok(number_wide) = fitted::<u32, i32>(number.width);
    let big = number.font.height;
    let Ok(big_tall) = fitted::<u32, i32>(big);

    assert!(
      number.at.x > right.within_limits_divide(2),
      "the number stands at {} rather than at the right",
      number.at.x
    );
    assert!(
      number.at.x.within_limits_add(number_wide) <= right.within_limits_add(4),
      "the number runs past the edge"
    );
    assert!(
      number.at.y.within_limits_add(big_tall) <= key.panel.at.y,
      "the number runs into the keys"
    );
    assert!(
      number.at.y >= card.y.within_limits_add(super::strip::EDGE),
      "the number rises out of the card"
    );
    assert!(
      big > super::BIG,
      "the number is drawn at {big}, no larger than a headline with a title beside it"
    );

    Ok(())
  }

  #[test]
  fn left_and_right_walk_a_strip_of_buttons_and_a_press_takes_the_one_stood_on()
  -> Result<(), Failure> {
    let (record, taken) = mpsc::sync_channel(8);
    let Ok(transport) = transport(&record);
    let rows = vec![transport];
    let Ok(page) = Page::new("Viewing", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    state.at = Some(0);

    let Ok(_gone) = pressed(&mut state, &rows, Keysym::Return);

    assert_eq!(
      taken.try_recv(),
      Ok(1),
      "A before moving is the button the program stood on"
    );

    let Ok(_gone) = pressed(&mut state, &rows, Keysym::Left);
    let Ok(_gone) = pressed(&mut state, &rows, Keysym::Left);
    let Ok(_gone) = pressed(&mut state, &rows, Keysym::Return);

    assert_eq!(
      taken.try_recv(),
      Ok(0),
      "left twice from play is previous, and no further"
    );

    let Ok(_gone) = pressed(&mut state, &rows, Keysym::Right);
    let Ok(_gone) = pressed(&mut state, &rows, Keysym::Right);
    let Ok(_gone) = pressed(&mut state, &rows, Keysym::Return);

    assert_eq!(taken.try_recv(), Ok(2));

    Ok(())
  }

  #[test]
  fn a_finger_on_a_card_that_has_gone_quiet_wakes_it_rather_than_pressing_what_is_under_it()
  -> Result<(), Failure> {
    let Ok(row) = Row::text("a.png", Aside(""));
    let Ok(asleep) = Page::new("Viewing", Rows::Fixed(vec![row.clone()]))
      .and_then(|page| page.stirring(|| crate::page::WakeOutcome::Woke));
    let Ok(awake) = Page::new("Viewing", Rows::Fixed(vec![row]))
      .and_then(|page| page.stirring(|| crate::page::WakeOutcome::AlreadyAwake));
    let nothing = super::Panelled {
      shapes: Vec::new(),
      touching: Vec::new(),
      moving: None,
      scrollbar: None,
    };
    let asleep_2 = state_of(vec![asleep])?;
    let awake_state = state_of(vec![awake])?;

    let Ok(woke) = super::finger_down(&asleep_2, &nothing, (10.0, 10.0));
    let Ok(held) = super::finger_down(&awake_state, &nothing, (10.0, 10.0));

    assert!(
      matches!(woke, super::Down::Woke),
      "a tap on a quiet card pressed what was under it and the controls never came back"
    );
    assert!(
      matches!(held, super::Down::Touched(_)),
      "a tap on an awake card did not press"
    );

    Ok(())
  }

  #[test]
  fn a_press_put_in_the_corner_stands_at_the_far_end_and_the_rest_stay_in_the_middle()
  -> Result<(), Failure> {
    let Ok(a) =
      crate::page::ButtonPress::new(crate::icons::Icon::ZoomOut, crate::page::Active::No, |_| {});
    let Ok(b) =
      crate::page::ButtonPress::new(crate::icons::Icon::ZoomIn, crate::page::Active::No, |_| {});
    let Ok(whole) = crate::page::ButtonPress::new(
      crate::icons::Icon::FullScreen,
      crate::page::Active::No,
      |_| {},
    );
    let Ok(whole_2) = whole.cornered();
    let across = crate::page::Across {
      presses: vec![a, b, whole_2],
      at: 0,
    };
    let measured = super::MeasuredRow {
      says: super::NO_ROOM,
      aside: super::NO_ROOM,
      less: super::NO_ROOM,
      more: super::NO_ROOM,
      cells: Vec::new(),
      presses: Vec::new(),
    };
    let strip = super::ButtonStrip {
      band: super::Band { top: 0, height: 60 },
      span: super::Span { from: 0, to: 1000 },
      standing: super::Standing {
        at: 0,
        highlight: super::Highlight::No,
        beside: Beside::No,
        press: 0,
        opened: Opened::No,
        zoom: crate::zoom::Zoom::default(),
        selected: super::Selected::No,
        stacked: None,
      },
      lit: super::Lit::No,
    };
    let wearing = sample_palette()?;
    let Ok((_, touching)) = super::press_shapes(&across, &measured, strip, &wearing);
    let far = |which: u32| {
      touching
        .iter()
        .find(|region| region.lands == super::Lands::ButtonPress { row: 0, which })
        .map(|region| {
          let Ok(bounds) = region.panel.bounds();
          bounds.x1
        })
    };

    assert_eq!(
      far(2),
      Some(1000),
      "the corner press is not at the end of the row"
    );
    assert!(
      far(1).is_some_and(|end| end < 600),
      "the presses in the middle made room for the one in the corner"
    );
    assert!(
      far(0).is_some_and(|end| end > 400),
      "the presses in the middle were pushed to the start"
    );

    Ok(())
  }

  #[test]
  fn an_app_is_the_whole_screen_and_a_panel_is_a_card_on_it() {
    let Ok(app) = super::card_on(&SCREEN, Opened::No, super::Framing::Window);
    let Ok(panel) = super::card_on(&SCREEN, Opened::No, super::Framing::Card);

    assert_eq!(
      app,
      Card {
        x: 0,
        y: 0,
        width: 1024,
        height: 640
      },
      "an app left a margin round itself, which is a panel"
    );
    assert!(
      matches!((panel.width, panel.height), (..1024, ..640)),
      "a panel took the whole screen, which is an app"
    );
  }

  #[test]
  fn opened_out_is_the_whole_screen_and_the_picture_runs_to_its_edges() -> Result<(), Failure> {
    let Ok(whole) = super::card_on(&SCREEN, Opened::Expanded, super::Framing::Card);
    let Ok(card) = super::card_on(&SCREEN, Opened::No, super::Framing::Card);

    assert_eq!(
      whole,
      Card {
        x: 0,
        y: 0,
        width: 1024,
        height: 640
      },
      "opened out left a margin round the card"
    );
    assert!(
      matches!((card.width, card.height), (..1024, ..640)),
      "a card that is not opened out is still a card"
    );

    let Ok(row) = Row::picture(Picture::Playing(Some(PathBuf::from("/nowhere/a-film.mkv"))));
    let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![row]));
    let wearing = sample_palette()?;
    let mut state = state_of(vec![page])?;

    state.opened = Opened::Expanded;
    state.at = Some(0);

    let Ok(panelled) = drawn(&state, &whole, &wearing);
    let moving = panelled.moving.ok_or("the film has nowhere to be drawn")?;

    assert_eq!(
      moving.at,
      super::Point { x: 0, y: 0 },
      "the picture does not start at the corner of the screen"
    );
    assert_eq!(
      moving.room.width, 1024,
      "the picture is not given the width of the screen"
    );

    let lit = panelled.shapes.iter().any(|shape| match shape {
      super::Shape::Panel(panel) => panel.fill == wearing.pink,
      super::Shape::Text(_)
      | super::Shape::Picture(_)
      | super::Shape::Cropped(_)
      | super::Shape::Line(_)
      | super::Shape::Clip(_) => false,
    });

    assert!(!lit, "something pink stands round a picture opened out");

    Ok(())
  }

  fn a_folder_that_selects(
    acted_on: mpsc::SyncSender<Vec<String>>,
    opened: mpsc::SyncSender<()>,
  ) -> Result<State, Failure> {
    let rows: Vec<Row> = ["beach.jpg", "dune.jpg", "sea.jpg"]
      .iter()
      .map(|name| {
        let count = opened.clone();
        let Ok(opens) = Handler::and_stay(move |_| {
          let _test_counts_successful_opens = count.try_send(());
        });
        let Ok(row) = Row::new(name, crate::page::Aside(""), opens);
        let Ok(row_2) = row.selectable(name);

        row_2
      })
      .collect();
    let Ok(page) = Page::new("Pictures", Rows::Fixed(rows));
    let Ok(page_2) = page.selecting("Delete", move |_, keys| {
      let _test_checks_the_selected_paths = acted_on.try_send(keys.to_vec());
    });

    state_of(vec![page_2])
  }

  #[test]
  fn once_something_is_selected_a_press_marks_rather_than_opens_and_y_acts_on_every_mark()
  -> Result<(), Failure> {
    let (selected, acted) = mpsc::sync_channel(4);
    let (opens, opened) = mpsc::sync_channel(4);
    let mut state = a_folder_that_selects(selected.clone(), opens)?;
    let rows = state.rows.clone();

    let Ok(_opens) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

    assert_eq!(
      opened.try_recv(),
      Ok(()),
      "with nothing selected a press opens"
    );

    let Ok(()) = super::effects::dispatch(
      &mut state.model,
      &state.rows,
      super::effects::Source::Focused,
      |showing, _| showing.select(vec!["beach.jpg".to_string()]),
    );
    let Ok(_marks) = carried_out(&mut state, &rows, Outcome::Activate(2, Selection::Chose));
    let Ok(_marks) = carried_out(&mut state, &rows, Outcome::Activate(1, Selection::Chose));
    let Ok(_unmarks) = carried_out(&mut state, &rows, Outcome::Activate(1, Selection::Chose));

    assert_eq!(
      opened.try_recv(),
      Err(mpsc::TryRecvError::Empty),
      "a press while selecting opened the thing"
    );
    assert_eq!(
      state.selected,
      vec!["beach.jpg".to_string(), "sea.jpg".to_string()]
    );

    let Ok(_asks) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Else));
    let Ok(_outcome) = super::took(&mut state.model, &state.rows, 1);

    assert_eq!(
      acted.try_recv(),
      Ok(vec!["beach.jpg".to_string(), "sea.jpg".to_string()])
    );
    assert!(
      state.selected.is_empty(),
      "the selection outlived what was done with it"
    );

    Ok(())
  }

  fn landing(state: &State, card: &Card, lands: Lands) -> Result<HitRegion, Failure> {
    let wearing = sample_palette()?;
    let Ok(panelled) = drawn(state, card, &wearing);
    let region = panelled
      .touching
      .into_iter()
      .find(|region| region.lands == lands)
      .ok_or(format!("nothing a finger can reach lands on {lands:?}"))?;

    Ok(region)
  }

  fn marks_drawn(state: &State, card: &Card) -> Result<u32, Failure> {
    let wearing = sample_palette()?;
    let Ok(panelled) = drawn(state, card, &wearing);
    let Ok(side) = fitted::<i32, u32>(super::SELECTED_MARK);

    let Ok(marks) = fitted::<_, u32>(
      panelled
        .shapes
        .iter()
        .reject(|shape| !match shape {
          super::Shape::Panel(panel) => {
            panel.size
              == console_core_geometry::Size {
                width: side,
                height: side,
              }
          }
          super::Shape::Text(_)
          | super::Shape::Picture(_)
          | super::Shape::Cropped(_)
          | super::Shape::Line(_)
          | super::Shape::Clip(_) => false,
        })
        .count(),
    );

    Ok(marks)
  }

  #[test]
  fn a_finger_alone_can_select_act_on_and_put_down_a_selection() -> Result<(), Failure> {
    let (selected, acted) = mpsc::sync_channel(4);
    let (opens, opened) = mpsc::sync_channel(4);
    let mut state = a_folder_that_selects(selected.clone(), opens)?;
    let rows: Vec<Row> = state
      .rows
      .iter()
      .cloned()
      .map(|row| {
        let key = match row.key.clone() {
          Some(key) => key,
          None => String::new(),
        };
        let Ok(row_2) = row.offering(move |showing| {
          showing.select(vec![key.clone()]);

          ActionOutcome::Stay
        });

        row_2
      })
      .collect();
    let Ok(page) = Page::new("Pictures", Rows::Fixed(rows.clone()));
    let Ok(page_2) = page.selecting("Delete", move |_, keys| {
      let _test_checks_the_selected_paths = selected.try_send(keys.to_vec());
    });

    state.pages = vec![page_2];
    state.rows = rows;

    let Ok(card) = card();

    let unmarked = marks_drawn(&state, &card)?;

    assert_eq!(unmarked, 0, "a mark is drawn before anything is selected");

    let dots = landing(&state, &card, Lands::Else(0))?;
    let Ok(_selects) = super::tapped(&mut state, Some(dots.lands), dots.panel.at, &card);
    check_marks_drawn(&acted, &opened, &mut state, card)
  }

  #[cfg(test)]
  fn check_marks_drawn(
    acted: &std::sync::mpsc::Receiver<Vec<String>>,
    opened: &std::sync::mpsc::Receiver<()>,
    state: &mut State,
    card: Card,
  ) -> Result<(), Failure> {
    let row = landing(state, &card, Lands::Row(2))?;
    let Ok(_marks) = super::tapped(state, Some(row.lands), row.panel.at, &card);

    let marked = marks_drawn(state, &card)?;

    assert_eq!(
      state.selected,
      vec!["beach.jpg".to_string(), "sea.jpg".to_string()]
    );
    assert_eq!(marked, 2, "what is selected is not marked on the glass");
    assert_eq!(
      opened.try_recv(),
      Err(mpsc::TryRecvError::Empty),
      "a tap while selecting opened the thing"
    );

    let dots_2 = landing(state, &card, Lands::Else(1))?;
    let Ok(_asks) = super::tapped(state, Some(dots_2.lands), dots_2.panel.at, &card);
    let delete = landing(state, &card, Lands::Answer(1))?;
    let Ok(_deletes) = super::tapped(state, Some(delete.lands), delete.panel.at, &card);

    assert_eq!(
      acted.try_recv(),
      Ok(vec!["beach.jpg".to_string(), "sea.jpg".to_string()])
    );
    assert!(state.selected.is_empty());

    state.selected = vec!["dune.jpg".to_string()];

    let shut = landing(state, &card, Lands::Back)?;
    let Ok(gone) = super::tapped(state, Some(shut.lands), shut.panel.at, &card);

    assert_eq!(
      gone,
      ActionOutcome::Stay,
      "the \u{d7} closed the panel instead of putting the selection down"
    );
    assert!(state.selected.is_empty());

    Ok(())
  }

  #[test]
  fn b_puts_a_selection_down_before_it_closes_anything() -> Result<(), Failure> {
    let (selected, _acted) = mpsc::sync_channel(4);
    let (opens, _opened) = mpsc::sync_channel(4);
    let mut state = a_folder_that_selects(selected, opens)?;
    let rows = state.rows.clone();

    state.selected = vec!["dune.jpg".to_string()];

    assert_eq!(
      apply_meaning(&mut state, Meaning::Close, &rows),
      Ok(Outcome::Redrawn)
    );
    assert!(state.selected.is_empty());
    assert_eq!(
      apply_meaning(&mut state, Meaning::Close, &rows),
      Ok(Outcome::Closing)
    );

    Ok(())
  }

  #[test]
  fn select_all_marks_every_row_that_can_be_marked() -> Result<(), Failure> {
    let (selected, _acted) = mpsc::sync_channel(4);
    let (opens, _opened) = mpsc::sync_channel(4);
    let mut state = a_folder_that_selects(selected, opens)?;
    let rows = state.rows.clone();

    state.selected = vec!["dune.jpg".to_string()];

    let Ok(_asks) = carried_out(&mut state, &rows, Outcome::Activate(1, Selection::Else));
    let Ok(_outcome) = super::took(&mut state.model, &state.rows, 2);

    assert_eq!(state.selected.len(), 3, "{:?}", state.selected);

    Ok(())
  }

  #[test]
  fn a_choice_made_over_a_zoomed_picture_is_told_what_was_on_the_screen() -> Result<(), Failure> {
    let still = PathBuf::from("/nowhere/a.png");
    let room = console_core_geometry::Size {
      width: 1280,
      height: 800,
    };
    let mut state = state_of(Vec::new())?;
    let Ok(closer) = crate::zoom::Zoom::default().times(crate::zoom::STEP);

    let Ok(inks) = plain_inks();

    state.shown = Some(super::Moving {
      of: still.clone(),
      at: console_core_geometry::Point { x: 0, y: 0 },
      room,
      inks,
    });
    state.zoom = Some((still.clone(), closer));

    let Ok(framed) = super::effects::dispatch(
      &mut state.model,
      &state.rows,
      super::effects::Source::Focused,
      |showing, _| showing.framed(),
    );

    assert_eq!(
      framed,
      Ok(Some(crate::zoom::Framed {
        of: still.clone(),
        zoom: closer,
        room
      })),
      "the viewer cannot crop to what it cannot see"
    );

    state.zoom = Some((PathBuf::from("/nowhere/b.png"), closer));
    let Ok(framed_3) = super::effects::dispatch(
      &mut state.model,
      &state.rows,
      super::effects::Source::Focused,
      |showing, _| showing.framed(),
    );

    assert_eq!(
      framed_3.map(|framed_4| framed_4.map(|framed_2| framed_2.zoom)),
      Ok(Some(crate::zoom::Zoom::default())),
      "another picture's zoom was handed on as this one's"
    );

    Ok(())
  }

  #[test]
  fn the_zoom_buttons_and_the_full_screen_button_reach_the_picture_on_the_screen()
  -> Result<(), Failure> {
    let Ok(row) = Row::picture(Picture::Showing(Some(PathBuf::from("/nowhere/a.png"))));
    let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![row]));
    let mut state = state_of(vec![page])?;
    let Ok(()) = super::effects::dispatch(
      &mut state.model,
      &state.rows,
      super::effects::Source::Page,
      |showing, _| {
        showing.zoom_by(crate::zoom::STEP);
        showing.toggle_full_screen();
      },
    );
    let rows = state.rows.clone();
    let row_2 = rows.first().ok_or("the page lost its picture")?;
    let Ok(zoom) = super::zoom_on(&state, row_2);

    assert_eq!(
      zoom.by,
      crate::zoom::STEP,
      "the zoom button did not zoom the picture"
    );
    assert_eq!(
      state.opened,
      Opened::Expanded,
      "the full screen button did not open the picture out"
    );

    let Ok(()) = super::effects::dispatch(
      &mut state.model,
      &state.rows,
      super::effects::Source::Page,
      |showing, _| showing.toggle_full_screen(),
    );

    assert_eq!(
      state.opened,
      Opened::No,
      "pressed again, full screen did not give the card back"
    );

    Ok(())
  }

  #[test]
  fn a_finger_drags_a_zoomed_picture_and_scrolls_a_whole_one() -> Result<(), Failure> {
    let still = PathBuf::from("/nowhere/a.png");
    let Ok(inks) = plain_inks();
    let moving = super::Moving {
      of: still.clone(),
      at: super::Point { x: 100, y: 100 },
      room: super::Size {
        width: 800,
        height: 400,
      },
      inks,
    };
    let Ok(row) = Row::picture(Picture::Showing(Some(still.clone())));
    let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![row]));
    let mut state = state_of(vec![page])?;
    let on_it = super::Point { x: 500, y: 300 };
    let Ok(whole) = super::panning(&state, Some(&moving), on_it);

    assert_eq!(
      whole, None,
      "a whole picture was dragged rather than the page scrolled"
    );

    let Ok(closer) = crate::zoom::Zoom::default().times(crate::zoom::STEP);

    state.zoom = Some((still.clone(), closer));

    let Ok(zoomed) = super::panning(&state, Some(&moving), on_it);
    let Ok(beside) = super::panning(&state, Some(&moving), super::Point { x: 50, y: 300 });

    assert_eq!(
      zoomed,
      Some((still, closer, moving.room)),
      "a zoomed picture does not follow the finger"
    );
    assert_eq!(beside, None, "a finger beside the picture dragged it");

    Ok(())
  }

  #[test]
  fn a_bar_draws_how_far_along_it_is_and_a_tap_on_it_goes_there() -> Result<(), Failure> {
    let (seeked, landed) = mpsc::sync_channel(1);
    let Ok(nothing) = Handler::and_stay(|_| {});
    let Ok(row) = Row::new("0:25", Aside("1:40"), nothing);
    let Ok(row_2) = row.picturing(Picture::Bar(crate::page::Bar { at: 25, of: 100 }));
    let Ok(row_3) = row_2.seeking(move |_, fraction| {
      let _test_checks_the_seek_fraction = seeked.try_send(fraction);
    });
    let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![row_3]));
    let (mut state, card, wearing, panelled) = rendered_page(page)?;
    let seek = panelled
      .touching
      .iter()
      .find(|touching| matches!(touching.lands, Lands::Seek { .. }))
      .ok_or("a bar that seeks has nowhere to tap")?;
    let (rail, quarter) = prepare_rail(wearing, &panelled)?;
    let Ok(marker) = knob_of(&panelled, wearing.text);
    let knob = marker.ok_or("the bar has no knob")?;
    let half_a_knob = prepare_half_a_knob(wearing, &panelled, knob)?;

    assert_eq!(
      knob.within_limits_add(half_a_knob),
      rail.at.x.within_limits_add(quarter),
      "the knob is not where the lit part ends"
    );

    let Ok(along) = console_core_number_conversion::fitted::<u32, i32>(
      rail
        .size
        .width
        .within_limits_multiply(3)
        .within_limits_divide(4),
    );
    let hit = super::Point {
      x: rail.at.x.within_limits_add(along),
      y: seek.panel.at.y,
    };
    let Ok(_gone) = super::tapped(&mut state, Some(seek.lands), hit, &card);
    check_landed(&landed)
  }

  #[cfg(test)]
  fn prepare_rail(
    wearing: Wearing,
    panelled: &Panelled,
  ) -> Result<(console_core_shapes::Panel, i32), Failure> {
    let rail = panelled
      .shapes
      .iter()
      .find_map(|shape| match shape {
        super::Shape::Panel(panel) => (panel.fill == wearing.soft).then_some(*panel),
        super::Shape::Text(_)
        | super::Shape::Picture(_)
        | super::Shape::Cropped(_)
        | super::Shape::Line(_)
        | super::Shape::Clip(_) => None,
      })
      .ok_or("the bar has no rail")?;
    let fill = wearing.pink;
    let filled = panelled.shapes.iter().any(|shape| match shape {
      super::Shape::Panel(panel) => {
        (&panel.fill, panel.at.x, panel.size.width)
          == (&fill, rail.at.x, rail.size.width.within_limits_divide(4))
      }
      super::Shape::Text(_)
      | super::Shape::Picture(_)
      | super::Shape::Cropped(_)
      | super::Shape::Line(_)
      | super::Shape::Clip(_) => false,
    });

    assert!(
      filled,
      "a quarter of the way through is not a quarter of the bar lit"
    );

    let Ok(quarter) =
      console_core_number_conversion::fitted::<u32, i32>(rail.size.width.within_limits_divide(4));
    Ok((rail, quarter))
  }

  #[cfg(test)]
  fn prepare_half_a_knob(
    wearing: Wearing,
    panelled: &Panelled,
    knob: i32,
  ) -> Result<i32, Failure> {
    let knob_wide = panelled
      .shapes
      .iter()
      .find_map(|shape| match shape {
        super::Shape::Panel(panel) => match (panel.fill == wearing.text, panel.at.x == knob) {
          (true, true) => Some(panel.size.width),
          (true, false) | (false, _) => None,
        },
        super::Shape::Text(_)
        | super::Shape::Picture(_)
        | super::Shape::Cropped(_)
        | super::Shape::Line(_)
        | super::Shape::Clip(_) => None,
      })
      .ok_or("the knob has no size")?;
    let Ok(half_a_knob) =
      console_core_number_conversion::fitted::<u32, i32>(knob_wide.within_limits_divide(2));
    Ok(half_a_knob)
  }

  #[cfg(test)]
  fn check_landed(landed: &std::sync::mpsc::Receiver<f64>) -> Result<(), Failure> {
    let fraction = landed.try_recv()?;

    assert!((fraction - 0.75).abs() < 0.01, "{fraction:?}");

    Ok(())
  }

  fn switched(
    says: &str,
    now: console_core_controls::Switch,
    turned: &mpsc::SyncSender<()>,
  ) -> Result<Row, Never> {
    let counting = turned.clone();
    let Ok(turning) = Handler::and_stay(move |_| {
      let _test_counts_switching = counting.try_send(());
    });
    let Ok(row) = Row::new(says, Aside(""), turning);

    row.switched(now)
  }

  fn slid(at: u32, heard: &mpsc::SyncSender<i32>) -> Result<Row, Never> {
    let hearing = heard.clone();
    let Ok(nothing) = Handler::and_stay(|_| {});
    let Ok(row) = Row::new("Speakers", Aside("20%"), nothing);
    let Ok(row_2) = row.adjusting(move |step| {
      let _test_collects_level_steps = hearing.try_send(step);
    });
    let Ok(slider) =
      console_core_controls::Slider::new(at, std::num::NonZeroU32::MIN.within_limits_add(9));

    row_2.sliding(slider)
  }

  fn knob_of(panelled: &Panelled, ink: console_core_color::Oklch) -> Result<Option<i32>, Never> {
    Ok(panelled.shapes.iter().rev().find_map(|shape| match shape {
      Shape::Panel(panel) => (panel.fill == ink).then_some(panel.at.x),
      Shape::Text(_)
      | Shape::Picture(_)
      | Shape::Cropped(_)
      | Shape::Line(_)
      | Shape::Clip(_) => None,
    }))
  }

  #[test]
  fn a_switch_is_drawn_where_its_word_was_with_the_knob_on_the_side_it_is_set_to()
  -> Result<(), Failure> {
    let (turns, _turned) = mpsc::sync_channel(8);
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let Ok(on) = switched("Wi-Fi", console_core_controls::Switch::On, &turns);
    let Ok(off) = switched("Wi-Fi", console_core_controls::Switch::Off, &turns);
    let page = Page::new("Settings", Rows::Fixed(vec![on]))?;
    let on_state = state_of(vec![page])?;
    let wifi_off = Page::new("Settings", Rows::Fixed(vec![off]))?;
    let off_state = state_of(vec![wifi_off])?;
    let Ok(drawn_on) = drawn(&on_state, &card, &wearing);
    let Ok(drawn_off) = drawn(&off_state, &card, &wearing);
    let Ok(on_knob) = knob_of(&drawn_on, wearing.text);
    let Ok(off_knob) = knob_of(&drawn_off, wearing.text);
    let Ok(words) = check_switch_labels(&drawn_on);

    assert!(
      on_knob
        .zip(off_knob)
        .is_some_and(|(on_position, off_position)| on_position > off_position),
      "{on_knob:?} is not right of {off_knob:?}"
    );
    assert!(
      !words.iter().any(|said| ["On", "Off"].contains(said)),
      "the switch was written as well as drawn: {words:?}"
    );

    Ok(())
  }

  #[cfg(test)]
  fn check_switch_labels(drawn_on: &Panelled) -> Result<Vec<&str>, Never> {
    let words: Vec<&str> = drawn_on
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        Shape::Text(words) => Some(words.said.as_str()),
        Shape::Panel(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Line(_)
        | Shape::Clip(_) => None,
      })
      .collect();
    Ok(words)
  }

  #[test]
  fn right_turns_a_switch_on_and_right_on_one_already_on_does_nothing() -> Result<(), Failure> {
    let (turns, turned) = mpsc::sync_channel(8);
    let Ok(off) = switched("Wi-Fi", console_core_controls::Switch::Off, &turns);
    let Ok(on) = switched("Bluetooth", console_core_controls::Switch::On, &turns);
    let page = Page::new("Settings", Rows::Fixed(vec![off, on]))?;
    let mut state = state_of(vec![page])?;
    let rows = state.rows.clone();

    state.at = Some(0);

    let Ok(turning_on) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
    let Ok(_gone) = carried_out(&mut state, &rows, turning_on);

    state.at = Some(1);

    let Ok(already) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
    let Ok(_gone) = carried_out(&mut state, &rows, already);
    let Ok(turning_off) = apply_meaning(&mut state, Meaning::Nudge(-1), &rows);

    assert_eq!(turning_on, Outcome::Activate(0, Selection::Chose));
    assert_eq!(already, Outcome::None);
    assert_eq!(turning_off, Outcome::Activate(1, Selection::Chose));
    assert_eq!(
      turned.try_iter().take(8).count(),
      1,
      "right on a switch that was on turned it over"
    );

    Ok(())
  }

  #[test]
  fn a_tap_along_a_slider_moves_the_level_by_the_steps_between_the_knob_and_the_finger()
  -> Result<(), Failure> {
    let (record, heard) = mpsc::sync_channel(8);
    let Ok(row) = slid(2, &record);
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let page = Page::new("Sound", Rows::Fixed(vec![row]))?;
    let mut state = state_of(vec![page])?;
    let Ok(panelled) = drawn(&state, &card, &wearing);
    let slider = panelled
      .touching
      .iter()
      .find(|touching| matches!(touching.lands, Lands::Slider { .. }))
      .ok_or("the slider has nowhere to be pressed")?;
    let span = prepare_span(card, &mut state, slider)?;
    let Ok(stepped) = collected(&heard);

    assert!(span > 0, "the slider was drawn with no track");
    assert_eq!(
      stepped,
      vec![5],
      "seven tenths along from two is five steps on"
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_span(card: Card, state: &mut State, slider: &HitRegion) -> Result<i32, Failure> {
    let frame = match slider.lands {
      Lands::Slider { row: _, frame } => frame,
      Lands::Row(_)
      | Lands::Answer(_)
      | Lands::Nudge { .. }
      | Lands::Else(_)
      | Lands::ButtonPress { .. }
      | Lands::Seek { .. }
      | Lands::Picker { .. }
      | Lands::Tab(_)
      | Lands::More(_)
      | Lands::Back
      | Lands::Search
      | Lands::Reveal => return Err(Failure::from("the slider landed somewhere else")),
    };
    let knob = frame
      .size
      .height
      .within_limits_multiply(2)
      .within_limits_divide(3);
    let span = frame.size.width.within_limits_subtract(knob);
    let along = frame
      .origin
      .x
      .within_limits_add(knob.within_limits_divide(2))
      .within_limits_add(span.within_limits_multiply(7).within_limits_divide(10));
    let hit = super::Point {
      x: along,
      y: slider.panel.at.y,
    };
    let Ok(_gone) = super::tapped(state, Some(slider.lands), hit, &card);
    Ok(span)
  }

  #[test]
  fn a_finger_dragging_a_slider_asks_for_the_steps_from_where_it_last_left_the_knob()
  -> Result<(), Failure> {
    let (record, heard) = mpsc::sync_channel(8);
    let Ok(row) = slid(2, &record);
    let rows = vec![row];
    let frame = console_core_geometry::Rectangle {
      origin: super::Point { x: 0, y: 0 },
      size: console_core_geometry::Size {
        width: 230,
        height: 60,
      },
    };
    let Ok(first) = super::slid(
      &rows,
      0,
      (
        console_core_controls::Press::Drag(super::Point { x: 120, y: 30 }),
        frame,
      ),
      None,
    );
    let Ok(second) = super::slid(
      &rows,
      0,
      (
        console_core_controls::Press::Drag(super::Point { x: 9000, y: 30 }),
        frame,
      ),
      first,
    );
    let Ok(stepped) = collected(&heard);

    assert_eq!((first, second), (Some(5), Some(10)));
    assert_eq!(
      stepped,
      vec![3, 5],
      "the second step was counted from the knob the panel last read rather than the finger"
    );

    Ok(())
  }

  #[test]
  fn cancelling_a_drag_asks_for_the_step_the_gesture_opened_on() -> Result<(), Failure> {
    let (record, heard) = mpsc::sync_channel(8);
    let Ok(row) = slid(2, &record);
    let rows = vec![row];
    let frame = console_core_geometry::Rectangle {
      origin: super::Point { x: 0, y: 0 },
      size: console_core_geometry::Size {
        width: 230,
        height: 60,
      },
    };
    let mut held = None;
    let Ok(first) = super::slide(
      &rows,
      0,
      (
        console_core_controls::Press::Drag(super::Point { x: 120, y: 30 }),
        frame,
      ),
      &mut held,
    );
    let Ok(second) = super::slide(
      &rows,
      0,
      (
        console_core_controls::Press::Drag(super::Point { x: 9000, y: 30 }),
        frame,
      ),
      &mut held,
    );
    let Ok(restored) = super::restore_running(&mut held, &rows);
    let Ok(()) = super::keep_adjustment(&mut held);
    let Ok(left) = super::restore_running(&mut held, &rows);
    let Ok(stepped) = collected(&heard);

    assert_eq!((first, second), (Some(5), Some(10)));
    assert_eq!(restored, super::Restored::Yes);
    assert_eq!(left, super::Restored::No);
    assert_eq!(stepped, vec![3, 5, -8]);

    Ok(())
  }

  fn picking(chosen: u32, heard: &mpsc::SyncSender<u32>) -> Result<Row, Never> {
    let hearing = heard.clone();
    let Ok(report) = crate::page::retained(move |_: &dyn crate::page::Showing, which| {
      let _test_collects_choices = hearing.try_send(which);
    });
    let choices = crate::page::Choices {
      said: vec![
        "Low".to_string(),
        "Balanced".to_string(),
        "High".to_string(),
      ],
      chosen,
      choose: report,
    };

    Row::picking("Power", choices)
  }

  #[test]
  fn choosing_a_picker_option_starts_its_task() -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let (waking, door, command) = task_fixture(("picked-task", "right"))?;
    let Ok(task) = crate::tasks::Task::of(command.clone());
    let Ok(choose) =
      crate::page::retained(
        move |showing: &dyn crate::page::Showing, which| match which {
          1 => {
            showing.run(task.clone());
          }
          _ => {}
        },
      );
    let Ok(row) = Row::picking(
      "Rotation",
      crate::page::Choices {
        said: vec!["Standard".to_owned(), "Rotated Right".to_owned()],
        chosen: 0,
        choose,
      },
    );
    let rows = vec![row];
    let Ok(page) = Page::new("Display", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;
    state.at = Some(0);
    let Ok(outcome) = pressed(&mut state, &rows, Keysym::Right);
    let Ok(running) = crate::tasks::running_now(&state.tasks);

    assert_eq!(outcome, ActionOutcome::Stay);
    assert_eq!(running.started.len(), 1);
    assert_eq!(
      running.started.first().map(|task_2| &task_2.command),
      Some(&command)
    );
    ended_quietly(door, &state.tasks, &waking)?;

    Ok(())
  }

  #[test]
  fn left_and_right_on_a_row_of_choices_choose_the_one_beside_and_stop_at_the_ends()
  -> Result<(), Failure> {
    let (record, heard) = mpsc::sync_channel(8);
    let Ok(middle) = picking(1, &record);
    let Ok(last) = picking(2, &record);
    let page = Page::new("Battery", Rows::Fixed(vec![middle, last]))?;
    let mut state = state_of(vec![page])?;
    let rows = state.rows.clone();

    state.at = Some(0);

    let Ok(on) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
    let Ok(_gone) = carried_out(&mut state, &rows, on);

    state.at = Some(1);

    let Ok(past_the_end) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
    let Ok(chosen) = collected(&heard);

    assert_eq!(on, Outcome::Picked { row: 0, which: 2 });
    assert_eq!(past_the_end, Outcome::None);
    assert_eq!(chosen, vec![2]);

    Ok(())
  }

  #[test]
  fn choices_that_fit_stand_side_by_side_and_answer_taps_and_drags() -> Result<(), Failure> {
    let (record, heard) = mpsc::sync_channel(8);
    let Ok(row) = picking(1, &record);
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let page = Page::new("Battery", Rows::Fixed(vec![row]))?;
    let mut state = state_of(vec![page])?;
    let Ok(panelled) = drawn(&state, &card, &wearing);
    let Ok(words) = visible_words(&panelled.shapes);
    let picker = panelled
      .touching
      .iter()
      .find(|touching| matches!(touching.lands, Lands::Picker { .. }))
      .ok_or("the choices have nowhere to be pressed")?;
    let Ok(sixth) = fitted::<u32, i32>(picker.panel.size.width.within_limits_divide(6));
    let hit = super::Point {
      x: picker.panel.at.x.within_limits_add(sixth),
      y: picker.panel.at.y,
    };
    let Ok(_gone) = super::tapped(&mut state, Some(picker.lands), hit, &card);
    let Ok(chosen) = collected(&heard);

    assert!(
      ["Low", "Balanced", "High"]
        .iter()
        .all(|said| words.contains(said)),
      "{words:?}"
    );
    assert_eq!(
      chosen,
      vec![0],
      "a tap on the first of three did not choose it"
    );

    let Ok(room) = super::scroll_room(&state, &card);
    let Ok(mut reported) = focused_report();
    let mut dirty = super::Dirty::No;
    let mut stale = super::Stale::No;
    let mut finger = None;
    let mut input = super::input::PanelInput {
      state: &mut state,
      step_sound: &mut |_| Ok(()),
      view: &panelled,
      card: &card,
      room,
      finger: &mut finger,
      reported: &mut reported,
      dirty: &mut dirty,
      stale: &mut stale,
    };
    let y = f64::from(hit.y.within_limits_add(10));
    let start = f64::from(picker.panel.at.x);
    let Ok(_) = input.pointer(console_draw_surface::PointerEvent::Down {
      at: (f64::from(hit.x), y),
    });
    let Ok(_) = input.pointer(console_draw_surface::PointerEvent::Moved {
      at: (start + f64::from(sixth.within_limits_multiply(5)), y),
    });
    assert_eq!(heard.try_recv(), Err(mpsc::TryRecvError::Empty));
    let Ok(_) = input.pointer(console_draw_surface::PointerEvent::Up);
    assert_eq!(heard.try_recv(), Ok(2));
    assert_eq!(heard.try_recv(), Err(mpsc::TryRecvError::Empty));

    Ok(())
  }

  fn visible_words(shapes: &[Shape]) -> Result<Vec<&str>, Never> {
    let Ok(runs) = console_core_shapes::text_runs(shapes);
    Ok(runs.map(|text| text.said.as_str()).collect())
  }

  fn focused_report() -> Result<super::Reported, Never> {
    Ok(super::Reported {
      first_frame: super::FirstFrame::Reported,
      preparation: None,
      marks: None,
      backdrop: super::feedback::Backdrop::default(),
      tells: None,
      presses: 0,
      told_presses: 0,
      keyboard: super::KeyboardFocus::Here,
      told_keyboard: super::KeyboardFocus::Here,
    })
  }

  #[test]
  fn settings_accepts_keyboard_navigation_before_the_first_click() {
    use super::Keyboard;
    use console_core_internal_programs::InternalProgram;

    for (owner, requested, expected) in [
      (
        InternalProgram::SettingsPanel,
        Keyboard::OnDemand,
        Keyboard::Takes,
      ),
      (
        InternalProgram::SettingsPanel,
        Keyboard::Declines,
        Keyboard::Declines,
      ),
      (
        InternalProgram::Launcher,
        Keyboard::OnDemand,
        Keyboard::OnDemand,
      ),
      (InternalProgram::Launcher, Keyboard::Takes, Keyboard::Takes),
    ] {
      let Ok(name) = owner.name();
      let Ok(layer) = super::covering(name.to_owned(), requested);
      assert_eq!(layer.keyboard, expected);
    }
  }

  #[test]
  fn only_settings_publishes_the_tab_used_by_the_bar() {
    let Ok(settings) = console_core_internal_programs::InternalProgram::SettingsPanel.name();
    let Ok(launcher) = console_core_internal_programs::InternalProgram::Launcher.name();

    assert_eq!(
      super::settings_tab(settings, Some("Display")),
      Ok(Some("Display"))
    );
    assert_eq!(super::settings_tab(launcher, Some("Display")), Ok(None));
    assert_eq!(super::settings_tab(settings, None), Ok(None));
  }

  #[test]
  fn accessibility_can_choose_a_label_and_set_a_slider_value() -> Result<(), Failure> {
    use super::accessibility::{Snapshot, TreeChange, perform};
    use accesskit::{Action, ActionData, ActionRequest, Role, Toggled, TreeId};
    use std::hash::RandomState;

    let (record, heard) = mpsc::sync_channel(8);
    let (levels, adjusted) = mpsc::sync_channel(8);
    let Ok(picker) = picking(1, &record);
    let Ok(slider) = slid(2, &levels);
    let Ok(page) = Page::new("Settings", Rows::Fixed(vec![picker, slider]));
    let (mut state, card, _, view) = rendered_page(page)?;
    let Ok(snapshot) = Snapshot::from_panel(&RandomState::new(), "Settings", &state, &view);
    let Ok(tree) = snapshot.changes(&Snapshot::default(), TreeChange::InitialTree);
    let Ok(room) = super::scroll_room(&state, &card);
    assert!(tree.nodes.iter().any(|(_, node)| {
      (node.role(), node.label(), node.toggled())
        == (Role::RadioButton, Some("Balanced"), Some(Toggled::True))
    }));
    let (high, _) = tree
      .nodes
      .iter()
      .find(|(_, node)| (node.role(), node.label()) == (Role::RadioButton, Some("High")))
      .ok_or("the High choice is missing from the accessibility tree")?;
    let (slider_2, _) = tree
      .nodes
      .iter()
      .find(|(_, node)| node.role() == Role::Slider)
      .ok_or("the slider is missing from the accessibility tree")?;

    let Ok(choice) = snapshot.action(
      ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: *high,
        data: None,
      },
      &view,
    );
    let Ok(outcome) = perform(&mut state, &card, room, {
      choice.ok_or("High cannot be clicked")?
    });
    assert_eq!(outcome, ActionOutcome::Stay);
    assert_eq!(heard.try_recv(), Ok(2));

    let Ok(value) = snapshot.action(
      ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: *slider_2,
        data: Some(ActionData::NumericValue(7.0)),
      },
      &view,
    );
    let Ok(outcome_2) = perform(&mut state, &card, room, {
      value.ok_or("the slider value cannot be set")?
    });
    assert_eq!(outcome_2, ActionOutcome::Stay);
    assert_eq!(adjusted.try_recv(), Ok(5));
    Ok(())
  }

  #[test]
  fn right_on_a_slider_at_its_most_asks_nothing_of_the_level() -> Result<(), Failure> {
    let (record, heard) = mpsc::sync_channel(8);
    let Ok(full) = slid(10, &record);
    let Ok(half) = slid(5, &record);
    let page = Page::new("Sound", Rows::Fixed(vec![full, half]))?;
    let mut state = state_of(vec![page])?;
    let rows = state.rows.clone();

    state.at = Some(0);

    let Ok(at_the_most) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
    let refused = state.adjustment.as_ref().and_then(|held| held.refused);

    state.at = Some(1);

    let Ok(in_the_middle) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
    let Ok(stepped) = collected(&heard);

    assert_eq!(at_the_most, Outcome::None);
    assert_eq!(refused, Some(console_core_controls::AS_FAR_AS_IT_GOES));
    assert_eq!(in_the_middle, Outcome::Redrawn);
    assert_eq!(stepped, vec![1]);

    Ok(())
  }

  #[test]
  fn a_focused_slider_responds_to_arrows_and_physical_h_and_l() -> Result<(), Failure> {
    use console_core_state_machine::SingleEffectMachine;
    use console_draw_surface::{KeyPress, PhysicalKeyPress};
    use console_input_event_devices::KeyCode;

    let (record, heard) = mpsc::sync_channel(8);
    let Ok(slider) = slid(5, &record);
    let page = Page::new("Sound", Rows::Fixed(vec![slider]))?;
    let mut state = state_of(vec![page])?;
    state.at = Some(0);

    for (code, key) in [
      (KeyCode::KEY_LEFT, Keysym::Left),
      (KeyCode::KEY_H, Keysym::m),
      (KeyCode::KEY_RIGHT, Keysym::Right),
      (KeyCode::KEY_L, Keysym::i),
    ] {
      let Ok(translated) = KeyPress::unmodified(key);
      let press = PhysicalKeyPress {
        code: u32::from(code.0),
        depressed_modifiers: 0,
        translated,
      };
      let Ok(pending) = state.keys.navigation();
      let Ok(turn) = super::NavigationKeys::handle(
        pending,
        super::NavigationInput::Press {
          key: press,
          driving: Driving::Panel,
        },
      );
      let meaning = match turn.effect {
        Some(crate::keys::NavigationEffect::Apply(meaning)) => meaning,
        Some(crate::keys::NavigationEffect::Tab(_)) | None => {
          return Err(Failure::from("a slider key produced no adjustment"));
        }
      };
      let Ok(_outcome) = pressed_here(
        &mut state.model,
        &state.rows,
        press.translated,
        meaning,
        Driving::Panel,
      );
    }

    let Ok(steps) = collected(&heard);
    assert_eq!(steps, vec![-1, -1, 1, 1]);

    Ok(())
  }

  #[test]
  fn a_bar_that_steps_holds_its_buttons_at_its_own_ends_and_its_length_past_them()
  -> Result<(), Failure> {
    let Ok(nothing) = Handler::and_stay(|_| {});
    let Ok(row) = Row::new("0:50", Aside("2:37"), nothing);
    let Ok(row_2) = row.picturing(Picture::Bar(crate::page::Bar { at: 50, of: 157 }));
    let Ok(row_3) = row_2.adjusting(|_step| {});
    let Ok(row_4) = row_3.seeking(|_, _fraction| {});
    let Ok(page) = Page::new("Now Playing", Rows::Fixed(vec![row_4]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![page])?;

    let Ok(panelled) = drawn(&state, &card, &wearing);
    check_landing(&panelled)
  }

  #[cfg(test)]
  fn check_landing(panelled: &Panelled) -> Result<(), Failure> {
    let landing = |wanted: fn(&Lands) -> bool| {
      panelled
        .touching
        .iter()
        .find(|touching| wanted(&touching.lands))
        .map(|touching| touching.panel)
    };
    let seek =
      landing(|lands| matches!(lands, Lands::Seek { .. })).ok_or("the bar is missing")?;
    let less = landing(|lands| matches!(lands, Lands::Nudge { step: -1, .. }))
      .ok_or("the minus is missing")?;
    let more = landing(|lands| matches!(lands, Lands::Nudge { step: 1, .. }))
      .ok_or("the plus is missing")?;
    let length = panelled.shapes.iter().find_map(|shape| match shape {
      super::Shape::Text(text) => (text.said == "2:37").then_some(text.at.x),
      super::Shape::Panel(_)
      | super::Shape::Picture(_)
      | super::Shape::Cropped(_)
      | super::Shape::Line(_)
      | super::Shape::Clip(_) => None,
    });
    let Ok(bar_wide) = console_core_number_conversion::fitted::<u32, i32>(seek.size.width);
    let bar_ends = seek.at.x.within_limits_add(bar_wide);

    assert!(
      less.at.x < seek.at.x,
      "the minus is not before the bar: {less:?} {seek:?}"
    );
    assert!(
      more.at.x >= bar_ends,
      "the plus is not after the bar: {more:?} {seek:?}"
    );
    assert!(
      length.is_some_and(|x| x > more.at.x),
      "the length is not past the plus: {length:?} {more:?}"
    );

    Ok(())
  }

  #[test]
  fn a_bar_on_the_lit_row_fills_in_the_dark_rather_than_pink_on_pink() -> Result<(), Failure> {
    let Ok(nothing) = Handler::and_stay(|_| {});
    let Ok(entry) = Row::new("0:25", Aside("1:40"), nothing);
    let Ok(with_bar) = entry.picturing(Picture::Bar(crate::page::Bar { at: 25, of: 100 }));
    let Ok(row) = with_bar.seeking(|_, _fraction| {});
    let Ok(page) = Page::new("Now Playing", Rows::Fixed(vec![row]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let mut state = state_of(vec![page])?;

    state.at = Some(0);

    let Ok(panelled) = drawn(&state, &card, &wearing);
    let rail = check_rail(wearing, &panelled)?;
    let fill = wearing.night;
    let filled = panelled.shapes.iter().any(|shape| match shape {
      super::Shape::Panel(panel) => {
        (&panel.fill, panel.at.x, panel.size.width)
          == (&fill, rail.at.x, rail.size.width.within_limits_divide(4))
      }
      super::Shape::Text(_)
      | super::Shape::Picture(_)
      | super::Shape::Cropped(_)
      | super::Shape::Line(_)
      | super::Shape::Clip(_) => false,
    });

    assert!(filled, "the lit row's bar is not filled in the dark");

    Ok(())
  }

  #[cfg(test)]
  fn check_rail(
    wearing: Wearing,
    panelled: &Panelled,
  ) -> Result<console_core_shapes::Panel, Failure> {
    let rail = panelled
      .shapes
      .iter()
      .find_map(|shape| match shape {
        super::Shape::Panel(panel) => (panel.fill == wearing.soft).then_some(*panel),
        super::Shape::Text(_)
        | super::Shape::Picture(_)
        | super::Shape::Cropped(_)
        | super::Shape::Line(_)
        | super::Shape::Clip(_) => None,
      })
      .ok_or("the bar has no rail")?;
    Ok(rail)
  }

  #[test]
  fn what_a_card_says_it_drew_names_every_part_a_hand_could_land_on() -> Result<(), Failure> {
    let Ok(entry) = Row::text("Ferry.jpg", Aside("2.1 MB"));
    let Ok(row) = entry.offering(|_showing| ActionOutcome::Stay);
    let rows = vec![row];
    let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let mut state = state_of(vec![page])?;

    state.at = Some(0);

    let Ok(panelled) = drawn(&state, &card, &wearing);
    let Ok(told) = what_it_drew(&state, &panelled, &rows, (1024, 640));

    assert_eq!(told.tab, "Files");

    let Ok(worn) = told.spot("shut");

    assert!(worn.is_some(), "a card with no way out drawn on it");

    let Ok(tabs) = told.spot("tab");

    assert!(
      tabs.is_none(),
      "one tab is the panel's title, not a strip with nothing to turn to"
    );

    let Ok(line) = told.line_saying("Ferry.jpg");
    let line_2 = line.ok_or("the row")?;

    assert_eq!(line_2.standing, crate::description::Standing::On);
    assert_eq!(line_2.offers, crate::description::Offers::Yes);

    let Ok(extra_action) = line_2.spot("else");

    assert!(
      extra_action.is_some(),
      "a row offering something and drawing no mark for it"
    );

    let Ok(every) = told.every_spot();

    for spot in every {
      assert_eq!(
        crate::description::reachable(spot, told.room),
        Ok(crate::description::Reachable::Yes),
        "{} at {:?} of {:?} is off the glass",
        spot.name,
        spot.at,
        spot.big
      );
    }

    Ok(())
  }

  fn landing_on_rows(panelled: &Panelled) -> Result<Vec<&HitRegion>, Never> {
    Ok(
      panelled
        .touching
        .iter()
        .reject(|touching| !matches!(touching.lands, Lands::Row(_)))
        .collect(),
    )
  }

  fn pressed(state: &mut State, rows: &[Row], key: Keysym) -> Result<ActionOutcome, Never> {
    let Ok(driving) = driving(state);
    let Ok(meaning) = crate::keys::meaning(key, driving);
    let Ok(press) = super::KeyPress::unmodified(key);

    pressed_here(state, rows, press, meaning, driving)
  }

  #[test]
  fn a_row_that_asks_whether_somebody_is_sure_is_answered_left_and_right() -> Result<(), Failure>
  {
    let (answering, taken) = mpsc::sync_channel(1);
    let Ok(does) = Handler::and_stay(move |showing| {
      let told_which = answering.clone();

      showing.sure(
        "Throw away",
        crate::page::Subject("Ferry.jpg"),
        &["Throw Away"],
        Box::new(move |_showing, which| {
          let _test_checks_the_answer = told_which.try_send(which);
        }),
      );
    });
    let Ok(row) = Row::new("Throw away", Aside(""), does);
    let rows = vec![row];
    let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(_up) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

    assert_eq!(
      driving(&state),
      Ok(Driving::Sure),
      "a question is what is being driven"
    );

    let Ok(_cancelled) = pressed(&mut state, &rows, Keysym::Return);

    assert_eq!(
      taken.try_recv(),
      Err(mpsc::TryRecvError::Empty),
      "the answer standing first is the one that undoes the asking"
    );
    assert_eq!(driving(&state), Ok(Driving::Panel), "and the list is back");

    let Ok(_again) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
    let Ok(_leant) = pressed(&mut state, &rows, Keysym::Right);
    let Ok(_took) = pressed(&mut state, &rows, Keysym::Return);

    assert_eq!(
      taken.try_recv(),
      Ok(0),
      "the first thing it offers to do is done"
    );
    assert_eq!(driving(&state), Ok(Driving::Panel));

    Ok(())
  }

  fn answered(initial: &'static str, keys: &[Keysym]) -> Result<(String, Driving), Failure> {
    let (report, heard) = mpsc::sync_channel(1);
    let Ok(does) = Handler::and_stay(move |showing| {
      let answer = report.clone();
      let Ok(accept) = crate::page::retained(move |_: &dyn crate::page::Showing, word: &str| {
        let _test_checks_the_typed_word = answer.try_send(word.to_owned());
      });
      showing.ask_aloud(
        "What should it be called",
        crate::page::Initial(initial),
        accept,
      );
    });
    let Ok(row) = Row::new("Rename", Aside(""), does);
    let rows = vec![row];
    let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(_up) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

    assert_eq!(driving(&state), Ok(Driving::Question));

    for key in keys {
      let Ok(_typed) = pressed(&mut state, &rows, *key);
    }

    let Ok(_answered) = pressed(&mut state, &rows, Keysym::Return);
    let said = heard.try_recv()?;
    let Ok(now) = driving(&state);

    Ok((said, now))
  }

  #[test]
  fn close_keeps_a_pending_name_until_discard_is_confirmed() -> Result<(), Failure> {
    use super::effects::{Source, dispatch};
    use super::request_close;

    let Ok(page) = Page::new("Files", Rows::Fixed(Vec::new()));
    let Ok(files) = page.searching("Search", |_, _| {});
    let mut state = state_of(vec![files])?;
    state.framing = super::Framing::Window;
    let Ok(query) = TextField::holding("search only");
    state.typed = query;
    assert_eq!(request_close(&mut state), Ok(ActionOutcome::Close));
    let Ok(answer) = empty_answer();
    let Ok(()) = dispatch(&mut state, &[], Source::Page, |showing, _| {
      showing.ask_aloud("New Folder", crate::page::Initial(""), answer);
    });
    let Ok(_) = pressed(&mut state, &[], Keysym::a);

    for cancel in [Keysym::Escape, Keysym::Return] {
      assert_eq!(request_close(&mut state), Ok(ActionOutcome::Stay));
      assert_eq!(request_close(&mut state), Ok(ActionOutcome::Stay));
      assert_eq!(driving(&state), Ok(Driving::Sure));
      assert_eq!(pressed(&mut state, &[], cancel), Ok(ActionOutcome::Stay));
      let restored = state.asking.as_ref().ok_or("lost pending name")?;
      assert_eq!(restored.typed.text(), Ok("a"));
    }

    let Ok(card) = card();
    let shut = landing(&state, &card, Lands::Back)?;
    let Ok(result) = super::tapped(&mut state, Some(shut.lands), shut.panel.at, &card);
    assert_eq!(result, ActionOutcome::Stay);
    assert_eq!(driving(&state), Ok(Driving::Sure));
    let Ok(_) = pressed(&mut state, &[], Keysym::Right);
    assert_eq!(
      pressed(&mut state, &[], Keysym::Return),
      Ok(ActionOutcome::Close)
    );
    Ok(())
  }

  #[test]
  fn only_changed_plain_prompts_need_confirmation() -> Result<(), Failure> {
    use super::effects::{Source, dispatch};
    use crate::window::Edits;

    let Ok(page) = Page::new("Files", Rows::Fixed(Vec::new()));
    let mut state = state_of(vec![page])?;
    let Ok(answer) = empty_answer();
    let Ok(()) = dispatch(&mut state, &[], Source::Page, |showing, _| {
      showing.ask_aloud("Rename", crate::page::Initial("old"), answer);
    });
    let prompt = state.asking.as_mut().ok_or("missing prompt")?;
    assert_eq!(prompt.edits(), Ok(Edits::Saved));
    let Ok(new) = TextField::holding("new");
    prompt.typed = new;
    assert_eq!(prompt.edits(), Ok(Edits::Unsaved));
    let Ok(original) = TextField::holding("old");
    prompt.typed = original;
    assert_eq!(prompt.edits(), Ok(Edits::Saved));
    let Ok(other) = empty_answer();
    let Ok(()) = dispatch(&mut state, &[], Source::Page, |showing, _| {
      showing.ask("Password", other);
    });
    let password = state.asking.as_mut().ok_or("missing password field")?;
    let Ok(secret) = TextField::holding("secret");
    password.typed = secret;
    assert_eq!(password.edits(), Ok(Edits::Saved));
    password.secret = super::Secret::Shown;
    assert_eq!(password.edits(), Ok(Edits::Saved));
    Ok(())
  }

  #[test]
  fn a_row_that_asks_a_question_is_typed_into_and_answered_by_return() -> Result<(), Failure> {
    let (said, now) = answered("", &[Keysym::h, Keysym::i])?;

    assert_eq!(said, "hi", "what was typed is what the row was told");
    assert_eq!(now, Driving::Panel, "and the question is gone");

    Ok(())
  }

  #[test]
  fn a_rejected_answer_keeps_the_field_open_for_correction() -> Result<(), Failure> {
    let (report, heard) = mpsc::sync_channel(1);
    let Ok(asks) = Handler::and_stay(move |showing| {
      let reporting = report.clone();
      let Ok(answer) = crate::page::validated_answer(move |_, typed| match typed {
        "" | "1" => Err(crate::page::AnswerError("Enter two digits".to_string())),
        _ => {
          let _test_checks_the_answer = reporting.try_send(typed.to_string());

          Ok(())
        }
      });

      showing.ask_with_validation("PIN", answer);
    });
    let Ok(row) = Row::new("Pair", Aside(""), asks);
    let rows = vec![row];
    let Ok(page) = Page::new("Bluetooth", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(_) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
    let Ok(_) = pressed(&mut state, &rows, Keysym::Return);
    let prompt = state
      .asking
      .as_ref()
      .ok_or("the prompt closed on an empty answer")?;
    assert_eq!(prompt.question, "Enter two digits");

    let Ok(_) = pressed(&mut state, &rows, Keysym::_1);
    let Ok(_) = pressed(&mut state, &rows, Keysym::Return);
    let short = state
      .asking
      .as_ref()
      .ok_or("the prompt closed on a short answer")?;
    assert_eq!(short.typed.text(), Ok("1"));
    assert_eq!(heard.try_recv(), Err(mpsc::TryRecvError::Empty));

    let Ok(_) = pressed(&mut state, &rows, Keysym::_2);
    let Ok(_) = pressed(&mut state, &rows, Keysym::Return);
    assert_eq!(heard.try_recv(), Ok("12".to_string()));
    assert_eq!(driving(&state), Ok(Driving::Panel));

    Ok(())
  }

  #[test]
  fn the_arrows_step_back_into_what_was_typed() -> Result<(), Failure> {
    let (said, _now) = answered(
      "",
      &[
        Keysym::parenleft,
        Keysym::parenright,
        Keysym::Left,
        Keysym::x,
      ],
    )?;

    assert_eq!(said, "(x)");

    Ok(())
  }

  #[test]
  fn a_question_can_start_out_holding_what_is_there_already() -> Result<(), Failure> {
    let (said, _now) = answered(
      "milk",
      &[Keysym::Home, Keysym::space, Keysym::End, Keysym::BackSpace],
    )?;

    assert_eq!(said, " mil", "the caret starts after what the line holds");

    Ok(())
  }

  fn asked(
    ask: impl Fn(&dyn crate::page::Showing) + Send + Sync + 'static,
  ) -> Result<(State, Vec<Row>), Failure> {
    let Ok(does) = Handler::and_stay(ask);
    let Ok(row) = Row::new("Home", Aside(""), does);
    let rows = vec![row];
    let Ok(page) = Page::new("Wi-Fi", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(_up) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

    for key in [Keysym::a, Keysym::b] {
      let Ok(_typed) = pressed(&mut state, &rows, key);
    }

    Ok((state, rows))
  }

  fn line(state: &State) -> Result<String, Never> {
    let Ok((said, _before, _filled)) = super::in_the_line(state);

    Ok(said)
  }

  #[test]
  fn a_password_shows_its_letters_when_asked_and_hides_them_again() -> Result<(), Failure> {
    let (mut state, rows) = asked(|showing| {
      let Ok(answer) = empty_answer();
      showing.ask("Password for Home", answer);
    })?;
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let dots = crate::marks::HIDDEN.repeat(2);

    assert_eq!(
      line(&state),
      Ok(dots.clone()),
      "a password is drawn as dots"
    );

    let Ok(_shown) = pressed(&mut state, &rows, Keysym::F18);

    assert_eq!(line(&state), Ok("ab".to_string()), "y shows what was typed");

    let reveal = landing(&state, &card, Lands::Reveal)?;
    let Ok(_hidden) = super::tapped(&mut state, Some(Lands::Reveal), reveal.panel.at, &card);

    assert_eq!(
      line(&state),
      Ok(dots),
      "a thumb on the button hides it again"
    );

    let Ok(panelled) = drawn(&state, &card, &wearing);

    assert_eq!(
      driving(&state),
      Ok(Driving::Question),
      "showing it does not answer the question"
    );
    assert!(
      panelled
        .touching
        .iter()
        .any(|touching| touching.lands == Lands::Reveal),
      "the button is still there to show it again"
    );

    Ok(())
  }

  #[test]
  fn password_masks_and_the_caret_count_graphemes() -> Result<(), Failure> {
    let (mut state, _rows) = asked(|showing| {
      let Ok(answer) = empty_answer();
      showing.ask("Password", answer);
    })?;
    let Ok(mut typed) = TextField::holding("e\u{301}👩‍👩‍👧‍👦");
    let Ok(_moved) = typed.moved_to(1);
    let prompt = state
      .asking
      .as_mut()
      .ok_or_else(|| std::io::Error::other("question missing"))?;
    prompt.typed = typed;

    let Ok((said, before, _filled)) = super::in_the_line(&state);

    assert_eq!(said, crate::marks::HIDDEN.repeat(2));
    assert_eq!(before, crate::marks::HIDDEN);

    Ok(())
  }

  #[test]
  fn a_question_that_is_not_a_password_has_nothing_to_show() -> Result<(), Failure> {
    let (mut state, rows) = asked(|showing| {
      let Ok(answer) = empty_answer();
      showing.ask_aloud("What should it be called", crate::page::Initial(""), answer)
    })?;
    let wearing = sample_palette()?;
    let Ok(card) = card();

    let Ok(_pressed) = pressed(&mut state, &rows, Keysym::F18);
    let Ok(panelled) = drawn(&state, &card, &wearing);

    assert_eq!(line(&state), Ok("ab".to_string()), "y does not hide a name");
    assert!(
      !panelled
        .touching
        .iter()
        .any(|touching| touching.lands == Lands::Reveal),
      "no button offers to"
    );

    Ok(())
  }

  #[test]
  fn a_question_standing_over_the_list_is_what_is_drawn() -> Result<(), Failure> {
    let Ok(ferry) = said_row("Ferry.jpg");
    let Ok(page) = Page::new("Files", Rows::Fixed(vec![ferry]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let mut state = state_of(vec![page])?;

    state.sure = Some(super::Sure {
      question: "Throw away".to_string(),
      about: "Ferry.jpg".to_string(),
      answers: vec![crate::marks::CANCEL.to_string(), "Throw Away".to_string()],
      at: 1,
      then: super::Confirmed::Run(Box::new(|_showing, _which| {})),
    });

    let Ok(panelled) = drawn(&state, &card, &wearing);

    let said: Vec<String> = panelled
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        console_core_shapes::Shape::Text(text) => Some(text.said.clone()),
        console_core_shapes::Shape::Panel(_)
        | console_core_shapes::Shape::Picture(_)
        | console_core_shapes::Shape::Cropped(_)
        | console_core_shapes::Shape::Line(_)
        | console_core_shapes::Shape::Clip(_) => None,
      })
      .collect();

    assert!(
      said.contains(&"Throw away".to_string()),
      "the question: {said:?}"
    );
    assert!(
      said.contains(&"Ferry.jpg".to_string()),
      "what it is about: {said:?}"
    );
    assert!(
      said.contains(&crate::marks::CANCEL.to_string()),
      "the way out: {said:?}"
    );
    assert!(
      !said.contains(&"Ferry.jpg".to_string().repeat(2)),
      "the rows under it are not drawn as well"
    );
    assert_eq!(
      panelled
        .touching
        .iter()
        .reject(|touching| !matches!(touching.lands, Lands::Answer(_)))
        .count(),
      2,
      "both answers can be pressed by a thumb"
    );

    Ok(())
  }

  #[test]
  fn right_on_a_row_that_offers_something_stands_beside_it_and_a_runs_it() -> Result<(), Failure>
  {
    let (report, offered) = mpsc::sync_channel(1);
    let Ok(label) = Row::text("Ferry.jpg", Aside("2.1 MB"));
    let Ok(row) = label.offering(move |_showing| {
      let _test_checks_the_offer = report.try_send(());

      ActionOutcome::Stay
    });
    let rows = vec![row];
    let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    let Ok(_down) = apply_meaning(&mut state, Meaning::Step(1), &rows);
    let Ok(stood) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);

    assert_eq!(stood, Outcome::Redrawn);
    assert_eq!(
      state.beside,
      Beside::Yes,
      "the highlight is on what else the row offers"
    );

    let Ok(chose) = apply_meaning(&mut state, Meaning::Choose, &rows);

    assert_eq!(chose, Outcome::Activate(0, Selection::Else));
    assert_eq!(state.beside, Beside::No, "and it comes back to the row");

    let Ok(_ran) = carried_out(&mut state, &rows, chose);

    assert_eq!(
      offered.try_recv(),
      Ok(()),
      "what else the row offers was never run"
    );

    Ok(())
  }

  #[test]
  fn right_on_a_row_that_holds_a_level_moves_the_level_instead() -> Result<(), Failure> {
    let (report, moved) = mpsc::sync_channel(1);
    let Ok(label) = Row::text("Volume", Aside("40%"));
    let Ok(row) = label.adjusting(move |step| {
      let _test_checks_the_level_delta = report.try_send(step);
    });
    let rows = vec![row];
    let Ok(page) = Page::new("Sound", Rows::Fixed(rows.clone()));
    let mut state = state_of(vec![page])?;

    state.at = Some(0);

    let Ok(nudged) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);

    assert_eq!(nudged, Outcome::Redrawn);
    assert_eq!(
      state.beside,
      Beside::No,
      "a row with a level has nowhere to stand beside"
    );
    assert_eq!(moved.try_recv(), Ok(1), "the level was moved on");

    Ok(())
  }

  #[test]
  fn a_row_that_has_a_square_at_its_front_starts_its_words_after_it() {
    let Ok(room) = beside_the_words(&crate::page::Picture::Space);
    let Ok(none) = beside_the_words(&crate::page::Picture::None);
    let Ok(at) = beside_the_words(&crate::page::Picture::At(PathBuf::from("/x.png")));

    assert!(
      room > crate::strip::PICTURE,
      "the square and the gap after it"
    );
    assert_eq!(
      at, room,
      "a picture takes the room a blank square holds open"
    );
    assert_eq!(
      none, 0,
      "and a row with nothing at its front gives none of it away"
    );
  }

  #[test]
  fn a_row_whose_picture_is_not_made_yet_asks_for_it_rather_than_drawing_it() {
    let at = crate::page::Picture::At(PathBuf::from("/usr/share/x.png"));
    let Ok(wanted) = wanted_of(&at);
    let Ok(sleeve) = wanted_of(&crate::page::Picture::Sleeve(None));
    let Ok(named) = wanted_of(&crate::page::Picture::Named(crate::icons::Icon::Folder));

    assert_eq!(wanted.and_then(Path::to_str), Some("/usr/share/x.png"));
    assert_eq!(
      sleeve, None,
      "a sleeve nobody found is nothing to ask the maker for"
    );
    assert_eq!(
      named, None,
      "and an icon is a name the store is not keyed by"
    );
  }

  #[test]
  fn a_row_with_a_level_draws_its_two_marks_where_a_thumb_can_find_them() -> Result<(), Failure> {
    let Ok(label) = Row::text("Volume", Aside("40%"));
    let Ok(row) = label.adjusting(|_step| {});
    let Ok(page) = Page::new("Sound", Rows::Fixed(vec![row]));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![page])?;

    let Ok(panelled) = drawn(&state, &card, &wearing);

    let marks: Vec<Lands> = panelled
      .touching
      .iter()
      .map(|touching| touching.lands)
      .reject(|lands| !matches!(lands, Lands::Nudge { row: _, step: _ }))
      .collect();

    assert_eq!(
      marks,
      vec![
        Lands::Nudge { row: 0, step: 1 },
        Lands::Nudge { row: 0, step: -1 }
      ],
      "both ends of the level can be pressed"
    );

    let said: Vec<String> = panelled
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        console_core_shapes::Shape::Text(text) => Some(text.said.clone()),
        console_core_shapes::Shape::Panel(_)
        | console_core_shapes::Shape::Picture(_)
        | console_core_shapes::Shape::Cropped(_)
        | console_core_shapes::Shape::Line(_)
        | console_core_shapes::Shape::Clip(_) => None,
      })
      .collect();

    assert!(
      said.contains(&crate::marks::LESS.to_string()),
      "the end that takes away: {said:?}"
    );
    assert!(
      said.contains(&crate::marks::MORE.to_string()),
      "the end that adds: {said:?}"
    );
    assert!(
      said.contains(&"40%".to_string()),
      "and what it is now: {said:?}"
    );

    Ok(())
  }

  #[test]
  fn a_tabs_watch_runs_while_the_tab_is_in_front_and_not_after() -> Result<(), Failure> {
    use console_waiting::{Outcome, Schedule, clock::LiveClock, until};

    let room = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("panel-tab-watch"),
    )?;
    let Ok(owner) = fixture_room(room);
    let pid_file = owner.join("pid");
    let (mut watching, at) = selected_watch(&pid_file)?;
    let Ok(patience) = Schedule::of(Duration::from_secs(5));
    let Ok(()) = watching.select(None);
    let Ok(stopped) = LiveClock::run(until(patience, || watch_gone(&at)));

    let Ok(()) = LocalFiles::run(owner.cleanup());
    assert_eq!(stopped, Outcome::Happened);

    Ok(())
  }

  fn watch_gone(at: &std::path::Path) -> Result<console_waiting::Ready, Never> {
    use console_waiting::Ready;
    Ok(
      match LocalFiles::run(console_core_atomic_writes::filesystem::metadata(at)) {
        Err(fault) => Ready::from(fault.kind() == std::io::ErrorKind::NotFound),
        Ok(_running) => Ready::NotYet,
      },
    )
  }

  fn selected_watch(
    pid_file: &std::path::Path,
  ) -> Result<(crate::watch::Watches, PathBuf), Failure> {
    use console_core_atomic_writes::filesystem;
    use console_waiting::{Schedule, clock::LiveClock, until_some};

    let argument = pid_file.to_str().ok_or("the test directory is not UTF-8")?;
    let Ok(watch) = crate::page::Watch::command(&[
      "sh",
      "-c",
      "printf '%s\n' \"$$\" > \"$1\"; exec sleep 60",
      "sh",
      argument,
    ]);
    let mut watching = crate::watch::Watches::default();
    let Ok(()) = watching.select(Some(&watch));
    let Ok(patience) = Schedule::of(Duration::from_secs(5));
    let Ok(process) = LiveClock::run(until_some(patience, || {
      Ok(match LocalFiles::run(filesystem::read_text(pid_file)) {
        Ok(text) => text
          .trim()
          .parse::<u32>()
          .map_or_else(|_writing_pid| None, Some),
        Err(_starting) => None,
      })
    }));
    let id = process.ok_or("the selected watch did not start")?;
    let at = PathBuf::from(format!("/proc/{id}"));
    let _running = LocalFiles::run(filesystem::metadata(&at))?;

    Ok((watching, at))
  }

  type TestRelay =
    console_program_lifetime::threads::Fiber<std::fs::File, (), console_events_service::Unserved>;

  fn with_watched_pool(
    folder: &str,
    worth: console_events_client::again::Worthwhile,
  ) -> Result<crate::frames::FrameReceived, Failure> {
    use console_program_lifetime::threads::{Cause, Exit};

    let socket = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(&format!("panel-{folder}-socket")),
    )?;
    let at = socket.join("panel.sock");
    let into = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(&format!("panel-{folder}")),
    )?;

    let relay = start_test_relay(at.clone())?;
    let observed = observe_relay(&at, &into, worth);
    let stopped = match relay.interrupt() {
      Exit::Success(()) | Exit::Failure(Cause::Interrupt) => Ok(()),
      Exit::Failure(fault) => Err(Failure::from(fault.to_string())),
    };
    finish_observation(observed, stopped, &into, &socket)
  }

  fn start_test_relay(serving: PathBuf) -> std::io::Result<TestRelay> {
    use console_operating_system::latch;
    use console_program_lifetime::threads::{Exit, Fiber, LocalThreads};
    use std::os::fd::AsFd;

    let stop = latch::LocalWakeups::run(latch::pipe())?;
    LocalThreads::run(Fiber::start(stop.saying, move || {
      let Ok(clock) = console_waiting::clock::LiveClock::started();

      match console_events_service::serving::LocalRelay::run(
        console_events_service::serving::serve_until(
          &serving,
          |group, say| {
            console_events_service::sources::LocalSources::run(
              console_events_service::sources::hold(group, say),
            )
          },
          console_events_client::ipc::Trace::Disabled,
          &clock,
          stop.waiting.as_fd(),
        ),
      ) {
        Ok(()) => Exit::Success(()),
        Err(cause) => Exit::Failure(cause),
      }
    }))
  }

  fn observe_relay(
    at: &std::path::Path,
    into: &std::path::Path,
    worth: console_events_client::again::Worthwhile,
  ) -> Result<crate::frames::FrameReceived, Failure> {
    let Ok(patience) = console_waiting::Schedule::of(Duration::from_secs(5));
    let Ok(ready) =
      console_waiting::clock::LiveClock::run(console_waiting::until(patience, || {
        Ok(
          match LocalFiles::run(console_core_atomic_writes::filesystem::metadata(at)) {
            Ok(_socket_is_named) => console_waiting::Ready::Yes,
            Err(_the_listener_is_starting) => console_waiting::Ready::NotYet,
          },
        )
      }));

    match ready {
      console_waiting::Outcome::Happened => told_after_writing(at, into, worth),
      console_waiting::Outcome::RanOut => Err(Failure::from(
        "the test event relay did not open its socket",
      )),
    }
  }

  fn finish_observation(
    observed: Result<crate::frames::FrameReceived, Failure>,
    stopped: Result<(), Failure>,
    into: &std::path::Path,
    socket: &std::path::Path,
  ) -> Result<crate::frames::FrameReceived, Failure> {
    let files = LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
      into,
    ));
    let listener = LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
      socket,
    ));

    match (observed, stopped, files, listener) {
      (Ok(told), Ok(()), Ok(()), Ok(())) => Ok(told),
      (Err(fault), _, _, _) | (_, Err(fault), _, _) => Err(fault),
      (_, _, Err(fault), _) | (_, _, _, Err(fault)) => Err(Failure::from(fault)),
    }
  }

  fn poll_wakes(
    waking: &crate::frames::WakeReceiver,
    within: console_core_time::Duration,
  ) -> std::io::Result<u32> {
    let Ok(descriptor) = waking.descriptor();
    let mut watch = [console_operating_system_descriptors::WatchSource::from((
      descriptor,
      console_operating_system_descriptors::Conditions::READABLE,
    ))];
    let count = console_operating_system_descriptors::wait_sources(&mut watch, Some(&within))
      .map(u32::try_from)?;
    count.map_err(std::io::Error::other)
  }

  fn woke_within(
    waking: &crate::frames::WakeReceiver,
    within: console_core_time::Duration,
  ) -> Result<crate::frames::WakeState, Failure> {
    let _ready = poll_wakes(waking, within)?;
    let Ok(woken) = waking.state();

    Ok(woken)
  }

  fn woke_at_all(
    waking: &crate::frames::WakeReceiver,
    within: console_core_time::Duration,
  ) -> Result<crate::frames::FrameReceived, Never> {
    let woke = match poll_wakes(waking, within) {
      Ok(0) => crate::frames::FrameReceived::No,
      Err(_interrupted) => crate::frames::FrameReceived::No,
      Ok(_ready) => crate::frames::FrameReceived::Yes,
    };
    let Ok(_drained) = waking.state();

    Ok(woke)
  }

  fn write_and_check(
    front: &super::InFront,
    page: &Page,
    waking: &crate::frames::WakeReceiver,
    into: &std::path::Path,
  ) -> Result<Option<crate::frames::FrameReceived>, Failure> {
    LocalFiles::run(console_core_atomic_writes::whole(
      &into.join("changed"),
      b"",
    ))?;
    let _woke = woke_within(waking, Duration::new(0, 50_000_000))?;
    let Ok(change) = front.changed(Some(page));

    Ok(match change {
      console_events_client::again::Worth::Querying => Some(crate::frames::FrameReceived::Yes),
      console_events_client::again::Worth::Ignoring => None,
    })
  }

  fn told_after_writing(
    at: &std::path::Path,
    into: &std::path::Path,
    worth: console_events_client::again::Worthwhile,
  ) -> Result<crate::frames::FrameReceived, Failure> {
    let Ok(mut front) =
      super::InFront::on(console_events_client::subscription::Endpoint::Path(at));
    let event_group = console_program_contract::EventGroup::Path(into.to_path_buf());
    let Ok(looking) = page("Sound", &["Speakers"]);
    let Ok(looking_2) = looking.with_subscription(event_group, worth);
    let Ok(looking_3) =
      looking_2.with_subscription(console_program_contract::EventGroup::Units, worth);
    let waking = crate::frames::WakeReceiver::open()?;

    let Ok(()) = front.listen(Some(&looking_3));
    let Ok(joined) = woke_at_all(&waking, console_core_time::Duration::new(2, 0));

    assert_eq!(joined, crate::frames::FrameReceived::Yes);
    assert_eq!(
      front.changed(Some(&looking_3)),
      Ok(console_events_client::again::Worth::Querying),
      "getting into the pool did not wake the loop to read the tab again"
    );

    let _replayed = woke_within(&waking, console_core_time::Duration::new(0, 100_000_000))?;
    let Ok(patience) = console_waiting::Schedule::of(Duration::from_secs(2));
    let told =
      console_waiting::clock::LiveClock::run(console_waiting::until_some_handed_result(
        patience,
        &mut (&front, &looking_3, &waking, into),
        |(session, tab, receiver, path)| write_and_check(session, tab, receiver, path),
      ))?;

    Ok(match told {
      Some(received) => received,
      None => crate::frames::FrameReceived::No,
    })
  }

  #[test]
  fn a_subscription_forwards_the_observation_and_invalidates_it_on_reconnect() {
    use console_events_client::again::Worth;
    use console_events_client::subscription::Received;
    use console_program_contract::{Change, EventGroup};

    let (observed, events) = mpsc::sync_channel(2);
    let gap = observed.clone();
    let Ok(tab) = page("Player", &[]);
    let Ok(tab) = tab.with_subscription(EventGroup::Player, move |line| {
      assert_eq!(observed.try_send(line.to_owned()), Ok(()));
      Ok(Worth::Querying)
    });
    let Ok(tab) = tab.on_subscription_gap(move || {
      assert_eq!(gap.try_send("gap".to_owned()), Ok(()));
      Ok(())
    });
    for (group, wanted) in [
      (EventGroup::Sound, Worth::Ignoring),
      (EventGroup::Player, Worth::Querying),
    ] {
      let event = Received::Event(Change {
        event_group: group,
        text: "track".to_owned(),
      });
      assert_eq!(super::worth(&event, &tab), Ok(wanted));
    }
    assert_eq!(
      super::worth(&Received::Connected, &tab),
      Ok(Worth::Querying)
    );
    assert!(events.try_iter().eq(["track", "gap"]));
  }

  #[test]
  fn a_tab_in_front_is_read_again_when_the_pool_says_its_event_group_changed()
  -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let told = with_watched_pool("listening", console_events_client::again::always)?;

    assert_eq!(
      told,
      crate::frames::FrameReceived::Yes,
      "the pool said the event group changed and the loop was never woken to read the tab again"
    );

    Ok(())
  }

  #[test]
  fn a_change_the_tab_does_not_care_about_does_not_read_it_again() -> Result<(), Failure> {
    fn ignore_all(_line: &str) -> Result<console_events_client::again::Worth, Never> {
      Ok(console_events_client::again::Worth::Ignoring)
    }

    let Ok(_turn) = crate::frames::serial_fixture();
    let told = with_watched_pool("ignoring", ignore_all)?;

    assert_eq!(
      told,
      crate::frames::FrameReceived::No,
      "a line the tab said was not worth asking after read it again"
    );

    Ok(())
  }

  #[test]
  fn a_panel_told_to_shut_wakes_a_loop_asleep_with_no_timeout() -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let waking = crate::frames::WakeReceiver::open()?;
    let Ok((close, watch)) = super::CloseWatch::pair();
    let Ok(()) = close.shut();
    let Ok(woke) = woke_at_all(&waking, console_core_time::Duration::new(0, 0));

    assert!(
      matches!(watch.stop(), Ok(super::StopRequest::Requested)),
      "shutting did not say so"
    );
    assert_eq!(
      woke,
      crate::frames::FrameReceived::Yes,
      "a panel was told to shut and the loop asleep in poll was never woken to read it"
    );

    Ok(())
  }

  #[test]
  fn a_reading_that_lands_wakes_the_loop_waiting_for_it() -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let waking = crate::frames::WakeReceiver::open()?;
    let Ok(now) = page("Now", &["one"]);
    let mut reader = super::RowReader::default();
    let Ok(reading) = reader.read(&now);
    let Ok(woke) = woke_at_all(&waking, console_core_time::Duration::new(5, 0));

    assert_eq!(
      woke,
      crate::frames::FrameReceived::Yes,
      "the rows were read and the loop asleep in poll was never woken to draw them"
    );
    assert_eq!(
      reading.arrived.try_recv().map(|loaded| loaded.rows.len()),
      Ok(1),
      "the loop was woken before the rows it was woken for"
    );

    Ok(())
  }

  #[derive(Default)]
  struct TestReader {
    replies: Vec<mpsc::SyncSender<crate::page::LoadedRows>>,
  }

  impl super::refresh::Reader for TestReader {
    fn read(&mut self, _page: &Page) -> Result<super::Reading, Never> {
      let (send, arrived) = mpsc::sync_channel(1);
      self.replies.push(send);
      Ok(super::Reading { arrived })
    }
  }

  #[test]
  fn superseded_rows_cannot_run_their_completion_effects() -> Result<(), Failure> {
    let Ok(computed) = Rows::computed(Vec::new);
    let Ok(empty) = Page::new("Now", computed);
    let mut state = state_of(vec![empty])?;
    let Ok(mut reads) = super::RowRefresh::new();
    let mut reader = TestReader::default();
    let mut dirty = super::Dirty::No;
    let (record, callbacks) = mpsc::sync_channel(2);

    for _ in 0..3 {
      let Ok(()) = reads.update(&mut state, &mut reader, &mut super::Stale::Yes, &mut dirty);
    }

    assert_eq!(reader.replies.len(), 1);

    for (name, invalidation) in [
      ("superseded", super::Stale::Yes),
      ("latest", super::Stale::No),
    ] {
      let Ok(row) = Row::text(name, Aside(""));
      let Ok(loaded) = crate::page::LoadedRows::new(vec![row]);
      let report = record.clone();
      let Ok(with_completion) = loaded.then(move |_| {
        let _sent = report.try_send(name);
      });
      let send = reader.replies.last().ok_or("missing read")?;
      send
        .try_send(with_completion)
        .map_err(|_| "could not deliver rows")?;
      let mut stale = invalidation;
      let Ok(()) = reads.update(&mut state, &mut reader, &mut stale, &mut dirty);
      assert_eq!(stale, super::Stale::No);
      assert_eq!(reader.replies.len(), 2);
    }

    let Ok(pending) = reads.pending();
    assert!(pending.is_none());
    assert_eq!(dirty, super::Dirty::Yes);
    assert_eq!(
      state.rows.first().map(|row| row.says.as_str()),
      Some("latest")
    );
    assert_eq!(callbacks.try_recv(), Ok("latest"));
    assert_eq!(callbacks.try_recv(), Err(mpsc::TryRecvError::Empty));
    Ok(())
  }

  #[test]
  fn leaving_drops_the_old_reply_and_a_disconnected_read_can_be_retried() -> Result<(), Failure> {
    let Ok(computed) = Rows::computed(Vec::new);
    let Ok(empty) = Page::new("Now", computed);
    let mut state = state_of(vec![empty])?;
    let Ok(mut reads) = super::RowRefresh::new();
    let mut reader = TestReader::default();
    let mut dirty = super::Dirty::No;
    let Ok(()) = reads.update(&mut state, &mut reader, &mut super::Stale::Yes, &mut dirty);
    let old = reader.replies.pop().ok_or("missing old read")?;
    let Ok(()) = reads.leave();
    let Ok(()) = reads.update(&mut state, &mut reader, &mut super::Stale::Yes, &mut dirty);
    let Ok(late) = crate::page::LoadedRows::new(Vec::new());
    assert!(matches!(
      old.try_send(late),
      Err(mpsc::TrySendError::Disconnected(_))
    ));
    reader.replies.clear();
    let Ok(()) = reads.update(&mut state, &mut reader, &mut super::Stale::No, &mut dirty);
    let Ok(pending) = reads.pending();
    assert!(pending.is_none());
    assert_eq!(dirty, super::Dirty::Yes);
    let Ok(()) = reads.update(&mut state, &mut reader, &mut super::Stale::Yes, &mut dirty);
    assert_eq!(reader.replies.len(), 1);
    Ok(())
  }

  fn written_on(rows: Vec<Row>) -> Result<Vec<console_core_shapes::Text>, Failure> {
    let Ok(page) = Page::new("Now", Rows::Fixed(rows));
    let wearing = sample_palette()?;
    let Ok(card) = card();
    let state = state_of(vec![page])?;
    let Ok(panelled) = drawn(&state, &card, &wearing);

    Ok(
      panelled
        .shapes
        .into_iter()
        .flat_map(|shape| match shape {
          console_core_shapes::Shape::Text(text) => Some(text),
          console_core_shapes::Shape::Panel(_)
          | console_core_shapes::Shape::Picture(_)
          | console_core_shapes::Shape::Cropped(_)
          | console_core_shapes::Shape::Line(_)
          | console_core_shapes::Shape::Clip(_) => None,
        })
        .collect(),
    )
  }

  #[test]
  fn a_download_title_fits_beside_its_status_and_menu() -> Result<(), Failure> {
    let title = "Audio — Substantial - To This Union A Sun Was Born - Executive Producer: \
      Nujabes (Full Album) 2001";
    let Ok(job) = Row::text(title, Aside("Running (Pause)"));
    let Ok(with_menu) = job.offering(|_| ActionOutcome::Stay);
    let Ok(next) = Row::text("Next download", Aside(""));
    let drawn = written_on(vec![with_menu, next])?;
    let label = drawn
      .iter()
      .find(|text| text.said.starts_with("Audio —"))
      .ok_or("missing download title")?;
    let status = drawn
      .iter()
      .find(|text| text.said == "Running (Pause)")
      .ok_or("missing download status")?;
    let following = drawn
      .iter()
      .find(|text| text.said == "Next download")
      .ok_or("missing next download")?;
    let Ok(lines) = console_draw_painting::wrapped(
      super::Run {
        said: &label.said,
        weight: label.weight,
        width: label.width,
      },
      &label.font,
    );
    let Ok(width) = fitted::<u32, i32>(label.width);

    assert_eq!(lines.len(), 1);
    assert!(label.said.ends_with(console_draw_painting::CUT));
    assert!(label.at.x.within_limits_add(width) < status.at.x);
    assert_eq!(
      following.at.y.within_limits_subtract(label.at.y),
      crate::fitting::ROW
    );
    Ok(())
  }

  #[test]
  fn an_unbroken_name_keeps_a_prefix_when_the_ellipsis_is_wider_than_two_letters()
  -> Result<(), Failure> {
    let Ok(face) = super::font(super::TextStyle::Body);
    let weight = super::Weight::Plain;
    let name = "iiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii.ogg";
    let Ok(natural) = super::label_size(name, weight, &face);
    let Ok(room) = super::label_size("iiiiiiiiiiii", weight, &face);
    let run = super::Run {
      said: name,
      width: room.width,
      weight,
    };
    let Ok(label) = super::row_label(run, natural, &face);
    let (shown, size) = label.ok_or("missing filename")?;

    assert!(shown.starts_with('i'));
    assert!(shown.ends_with(console_draw_painting::CUT));
    assert!(size.width <= room.width);
    assert_eq!(size.height, room.height);

    let Ok(narrow) = super::row_label(super::Run { width: 1, ..run }, natural, &face);
    assert!(narrow.is_none());
    Ok(())
  }

  #[test]
  fn an_explicit_line_break_does_not_move_a_fixed_row_heading() -> Result<(), Failure> {
    let Ok(heading) = Row::naming("First heading\nExtra line", Aside(""));
    let Ok(next) = Row::naming("Next heading", Aside(""));
    let drawn = written_on(vec![heading, next])?;
    let first = drawn
      .iter()
      .find(|text| text.said.starts_with("First"))
      .ok_or("missing first heading")?;
    let following = drawn
      .iter()
      .find(|text| text.said == "Next heading")
      .ok_or("missing next heading")?;

    assert!(first.said.ends_with(console_draw_painting::CUT));
    assert!(!first.said.contains('\n'));
    assert_eq!(
      following.at.y.within_limits_subtract(first.at.y),
      crate::fitting::ROW
    );
    Ok(())
  }

  #[test]
  fn long_artist_credits_stay_on_one_line_beside_the_song() -> Result<(), Failure> {
    let artists = "Jules Hiero, Antônio Neves, Ed Santana, Antônio Neves, Julian Wackers, \
      Eduardo Sanatana, Luiz Octávio, Jules Hiero, Antônio Neves, Ed Santana";
    let Ok(song) = Row::text("Aegean Breeze", Aside(artists));
    let Ok(with_menu) = song.offering(|_| ActionOutcome::Stay);
    let Ok(next) = Row::text("Affirmative Action", Aside("Nas, AZ, Cormega, Foxy Brown"));
    let drawn = written_on(vec![with_menu, next])?;
    let credit = drawn
      .iter()
      .find(|text| text.said.starts_with("Jules Hiero"))
      .ok_or("missing artist credit")?;
    let short = drawn
      .iter()
      .find(|text| text.said == "Nas, AZ, Cormega, Foxy Brown")
      .ok_or("the short artist credit was changed")?;
    let Ok(lines) = console_draw_painting::wrapped(
      super::Run {
        said: &credit.said,
        weight: credit.weight,
        width: credit.width,
      },
      &credit.font,
    );

    assert_eq!(lines.len(), 1);
    assert!(credit.said.ends_with(console_draw_painting::CUT));
    assert_eq!(
      short.at.y.checked_sub(credit.at.y),
      Some(crate::fitting::ROW)
    );

    Ok(())
  }

  fn glyph_of(icon: crate::icons::Icon) -> Result<String, Never> {
    let Ok(glyph) = icon.glyph();

    Ok(glyph.to_string())
  }

  #[test]
  fn an_icon_beside_a_row_is_drawn_rather_than_left_as_a_gap() -> Result<(), Failure> {
    let Ok(entry) = said_row("Tomorrow  Rain");
    let Ok(row) = entry.picturing(Picture::Named(crate::icons::Icon::Rain));
    let written = written_on(vec![row])?;
    let said: Vec<String> = written.into_iter().map(|text| text.said).collect();
    let Ok(rain) = glyph_of(crate::icons::Icon::Rain);

    assert!(said.contains(&rain), "the rain is not on the row: {said:?}");

    Ok(())
  }

  #[test]
  fn a_cell_with_an_icon_draws_the_icon_before_its_words() -> Result<(), Failure> {
    let Ok(cell) = crate::page::Cell::new("Wind  10 km/h", crate::page::Active::No);
    let Ok(cell_2) = cell.with_icon(crate::icons::Icon::Wind);
    let Ok(row) = Row::celled(vec![cell_2]);
    let written = written_on(vec![row])?;
    let Ok(wind) = glyph_of(crate::icons::Icon::Wind);
    let glyph = written.iter().find(|text| text.said == wind);
    let words = written.iter().find(|text| text.said == "Wind  10 km/h");
    let (icon, title) = glyph
      .zip(words)
      .ok_or(format!("the icon or its words are missing: {written:?}"))?;

    assert!(icon.at.x < title.at.x, "the icon comes after its words");

    Ok(())
  }

  #[test]
  fn a_headline_draws_the_temperature_large_with_its_sky_beside_an_icon() -> Result<(), Failure> {
    let headline = crate::page::Headline {
      title: "Brussels".to_string(),
      subtitle: "Thursday, updated 02:30".to_string(),
      icon: Some(crate::icons::Icon::CloudSun),
      says: "Partly Cloudy".to_string(),
      big: "17\u{b0}".to_string(),
      aside: "H:21\u{b0}  L:15\u{b0}".to_string(),
      alignment: crate::page::Alignment::Leading,
    };
    let Ok(row) = Row::headline(Picture::Showing(None), headline);
    let Ok(under) = said_row("under it");
    let written = written_on(vec![row, under])?;
    let said: Vec<&str> = written.iter().map(|text| text.said.as_str()).collect();
    let big = written.iter().find(|text| text.said == "17\u{b0}");
    let body = written.iter().find(|text| text.said == "under it");
    let Ok(sky) = glyph_of(crate::icons::Icon::CloudSun);

    for wanted in [
      "Brussels",
      "Thursday, updated 02:30",
      "Partly Cloudy",
      "H:21\u{b0}  L:15\u{b0}",
    ] {
      assert!(said.contains(&wanted), "{wanted} is missing: {said:?}");
    }

    assert!(
      said.contains(&sky.as_str()),
      "the sky has no icon: {said:?}"
    );

    let (temperature, below) = big.zip(body).ok_or(format!(
      "the temperature or the row under it is missing: {said:?}"
    ))?;

    assert!(
      temperature.font.height > below.font.height.within_limits_multiply(3),
      "the temperature is not large"
    );

    Ok(())
  }
}
