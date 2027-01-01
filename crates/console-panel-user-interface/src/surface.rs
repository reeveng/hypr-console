//! Drive an immediate-mode panel on a Console drawing surface.
//!
//! Opening configures the surface before the first layout. Each turn applies
//! accepted row updates, measures geometry and lets presentation choose between
//! idle, marker feedback and a new scene. Scene construction places shapes and
//! hit targets together. Painting submits pixels before the next input wait.
//!
//! The host watches the closing descriptor. Input, close requests, page
//! subscriptions and background replies wake the same loop. A pending listing
//! can show a preview while the loop continues to serve input.

use crate::description;
use crate::field::{Editor, clipboard, gesture, menu};
use crate::fitting;
use crate::frame_target;
use crate::keys::{Driving, Navigation, NavigationInput, NavigationKeys};
use crate::page::{ActionOutcome, Beside, Page, Row};
use crate::scrolling;
use crate::shape;
use crate::strip;
use crate::tasks::{self, Tasks};
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::Oklch;
use console_core_concurrency_actors::Actor;
use console_core_fonts::{EM, TextStyle};
use console_core_geometry::{Bounds, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_device_locations::LocalPlaces;
use console_core_shapes::{Clip, Font, Shape, Text, Weight};
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use console_draw_painting::Run;
pub use console_draw_painting::text::LocalFontEnvironment;
pub use console_draw_surface::Drawing;
use console_draw_surface::standing::DmaBufSupport;
pub use console_draw_surface::standing::{DrawingSender, drawing_notifications};
use console_draw_surface::{
  Anchor, Composition, Hover, KeyPress, Keyboard, KeyboardFocus, Margin, Part, RepaintHover,
  Room, Surface, Under, Visible, Wanted, Window,
};
use console_input_text::{TextField, Typed};
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_workers::{Worker, Workers};
use console_panel_user_interface_theme::theme::{self, LocalPalette};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::mpsc;

mod accessibility;
mod activation;
mod adjustments;
mod animation;
mod buttons;
mod controls;
mod editing;
mod effects;
mod feedback;
mod header;
mod headlines;
mod input;
mod labels;
mod listing;
mod measurement;
mod media;
mod navigation;
mod opening;
mod painting;
mod pictures;
mod pointer;
mod prepared;
mod presentation;
mod prompts;
mod redraw;
mod refresh;
mod report;
mod row;
mod rows;
mod scene;
mod tabs;
mod viewport;

use activation::{carried_out, narrowed};
use adjustments::{
  HeldLevel, Restored, carry_out, keep_adjustment, nudge_level, press_picker, remember,
  restore_running, resumed, slide, sliding_under,
};
use animation::{paint_animation, stirred, wait_for_turn};
use editing::{
  Filled, apply_text_input, in_the_line, line_area, measured_line, search_line, text_input_state,
};
use input::{handle_input, pointer_position};
use listing::{InFront, Reading, RowReader, meanwhile};
use measurement::{
  MeasuredMarks, MeasuredTab, RowMeasurements, measure_marks, measure_tabs, measured_now,
};
use navigation::{
  driving, first_selectable_row, pressed_here, selectable_row, stepped_onto, stood_on,
};
use opening::{fixed_appearance, serving};
use painting::{card_region, paint_region, redraw_card};
use pictures::{asked_for, beside_the_words, zoomed_to};
use pointer::{decorate_hover, finger_down, hit_test, outside, pointer_feedback, tapped};
pub use prepared::{PreparedCard, Preparing};
use prompts::{
  Confirmed, Prompt, PromptAnswer, Secret, Sure, asked_about, asked_at, asked_wide, request_close,
};
use redraw::Redraw;
use refresh::RowRefresh;
use report::what_it_drew;
use row::RowText;
use rows::{LayoutCache, RowLayout, StackedText};
use scene::shapes;
use tabs::{TabGrowth, extend_tabs, update_tabs};
use viewport::{Viewport, clamped_scroll, scroll_limit, scrolled, scrolled_to};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lands {
  Row(u32),
  Nudge { row: u32, step: i32 },
  Else(u32),
  ButtonPress { row: u32, which: u32 },
  Seek { row: u32, frame: Rectangle<i32> },
  Slider { row: u32, frame: Rectangle<i32> },
  Picker { row: u32, frame: Rectangle<i32> },
  Tab(u32),
  More(i32),
  Search,
  Answer(u32),
  Back,
  Reveal,
}

enum HitTarget {
  RowHit(RowHit),
  TrackHit(TrackHit),
  PageHit(PageHit),
  PanelHit(PanelHit),
}

enum RowHit {
  Row(u32),
  Nudge { row: u32, step: i32 },
  Else(u32),
  ButtonPress { row: u32, which: u32 },
}

enum TrackHit {
  Seek { row: u32, frame: Rectangle<i32> },
  Slider { row: u32, frame: Rectangle<i32> },
  Picker { row: u32, frame: Rectangle<i32> },
}

enum PageHit {
  Tab(u32),
  More(i32),
  Search,
}

enum PanelHit {
  Answer(u32),
  Back,
  Reveal,
}

impl From<Lands> for HitTarget {
  fn from(message: Lands) -> Self {
    match message {
      Lands::Row(at) => Self::RowHit(RowHit::Row(at)),
      Lands::Nudge { row, step } => Self::RowHit(RowHit::Nudge { row, step }),
      Lands::Else(row) => Self::RowHit(RowHit::Else(row)),
      Lands::ButtonPress { row, which } => Self::RowHit(RowHit::ButtonPress { row, which }),
      Lands::Seek { row, frame } => Self::TrackHit(TrackHit::Seek { row, frame }),
      Lands::Slider { row, frame } => Self::TrackHit(TrackHit::Slider { row, frame }),
      Lands::Picker { row, frame } => Self::TrackHit(TrackHit::Picker { row, frame }),
      Lands::Tab(which) => Self::PageHit(PageHit::Tab(which)),
      Lands::More(step) => Self::PageHit(PageHit::More(step)),
      Lands::Search => Self::PageHit(PageHit::Search),
      Lands::Answer(which) => Self::PanelHit(PanelHit::Answer(which)),
      Lands::Back => Self::PanelHit(PanelHit::Back),
      Lands::Reveal => Self::PanelHit(PanelHit::Reveal),
    }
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
struct Span {
  from: i32,
  to: i32,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
  None,
  Redrawn,
  Activate(u32, Selection),
  Picked { row: u32, which: u32 },
  Back,
  Closing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Selection {
  Chose,
  Else,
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
) -> impl console_operating_system_workers::Effect<(Close, Worker), Dependency::StartError, Dependency> {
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

  let Ok(settings) = console_device_internal_programs::InternalProgram::SettingsPanel.name();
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

fn with_tasks_of_its_own(
  drawing: impl FnOnce(Actor<Tasks>) -> Result<(), Never>,
) -> Result<(), Never> {
  let booted = match crate::background_work::PROCESS_JOBS.run(console_core_concurrency_actors::boot::<Tasks, _>(()))
  {
    Ok(booted) => booted,
    Err(fault) => {
      console_core_logging::warn!(
        "console-panel: nothing to keep what a press starts in, so nothing is drawn: {fault}"
      );

      return Ok(());
    }
  };
  let console_core_concurrency_actors::Booted {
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
    console_device_visibility::write_tab(title),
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
  let Ok(settings) = console_device_internal_programs::InternalProgram::SettingsPanel.name();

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
mod tests;
