//! What a panel is asked to draw.
//!
//! A page is what the tab says and the rows under it. A row is what it says,
//! what is written beside it, what it does, and, where there is one, what left
//! and right do to it. A row that does nothing is read rather than chosen,
//! which is what a guide is made of.
//!
//! A row whose whole meaning is a setting carries the control for it rather
//! than a word beside it: a switch where "On" or "Off" was written, a slider
//! where a level was a run of block characters. The control is
//! `console-core-controls`' and so is what left, right and a tap on it mean;
//! the row keeps what happens, as `does` for a switch and `level` for a
//! slider, so a control here is a picture of the setting and an answer about
//! a press, and never a second place the setting is held.
//!
//! A setting that is one of a few named things -- how big everything is,
//! which way up the screen is -- is one row carrying its choices, rather than
//! a heading and a row per choice with "now" written beside one of them. The
//! choices are the words, which one is chosen, and what choosing one does;
//! whether they stand side by side or one at a time between two arrows is the
//! picker's to decide from the room it is given.
//!
//! A row carrying a picture can stack its two lines against it rather than
//! writing them under it, which is the head of a card about one thing: the
//! sleeve on the left, what it is and whose it is beside it, and the whole of
//! it one row tall instead of three.
//!
//! ## The letter a row stands under
//!
//! `lettered` puts a heading over every run of rows beginning with the same
//! letter, the way a shelf of anything long enough to scroll is arranged. It
//! is here rather than in either panel that wants it because what letter a row
//! stands under is a question about a list on a screen and not about media or
//! about music, and two crates answering it separately is where the two lists
//! would start disagreeing about where a file called `_draft` belongs. A
//! heading the caller wrote already is left alone and starts the letters
//! again, so a list that is sections of its own can still have letters inside
//! them. `standing` is the same answer as a number, for a caller sorting
//! before it draws: digits first, then letters, then everything that begins
//! with neither.

pub use crate::frame::{Active, Alignment, ButtonStyle, Placed};
use console_core_arithmetic::{
  SignedValue, WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract,
};

use crate::icons::Icon;
use crate::tasks::Task;
use console_core_color::Oklch;
use console_core_controls::{Slider, Switch};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_state_machine::{EffectDependencies, Service};
pub use console_draw_surface::Keysym;
use console_events_client::again::Worth;
use console_program_contract::{Command, EventGroup};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;

const THE_FIRST_PAGE: u32 = 0;

pub trait Showing {
  fn refresh(&self);

  fn replace(&self, standing_on: u32);

  fn forget_typing(&self);

  fn ask(&self, question: &str, then: Answer);

  #[doc = "Ask for hidden text. An answer error shows its message and leaves the field open."]
  fn ask_with_validation(&self, question: &str, then: ValidatedAnswer);

  fn sure(&self, question: &str, about: Subject<'_>, does: &[&str], then: Confirmation);

  fn ask_aloud(&self, question: &str, initial: Initial<'_>, then: Answer);

  fn open_out(&self);

  fn toggle_full_screen(&self);

  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "the callback takes a dimensionless multiplicative zoom factor"
    )
  )]
  fn zoom_by(&self, factor: f64);

  fn framed(&self) -> Result<Option<crate::zoom::Framed>, Never> {
    Ok(None)
  }

  fn select(&self, keys: Vec<String>);

  fn turn_to(&self, tab: u32);

  fn run(&self, task: Task);

  fn notify(
    &self,
    _application: console_notifications_client::Application,
    _summary: &str,
    _body: Option<&str>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn submit_background_job(
    &self,
    _submission: crate::background_job::Submission,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn interrupt(&self, command: &Command);

  fn leave_running(&self, arguments: Vec<String>);
}

pub struct Nowhere;

impl Showing for Nowhere {
  fn refresh(&self) {}

  fn replace(&self, _standing_on: u32) {}

  fn forget_typing(&self) {}

  fn ask(&self, _question: &str, _then: Answer) {}

  fn ask_with_validation(&self, _question: &str, _then: ValidatedAnswer) {}

  fn sure(&self, _question: &str, _about: Subject<'_>, _does: &[&str], _then: Confirmation) {}

  fn ask_aloud(&self, _question: &str, _initial: Initial<'_>, _then: Answer) {}

  fn run(&self, _task: Task) {}

  fn interrupt(&self, _command: &Command) {}

  fn leave_running(&self, _arguments: Vec<String>) {}

  fn open_out(&self) {}

  fn toggle_full_screen(&self) {}

  fn zoom_by(&self, _factor: f64) {}

  fn select(&self, _keys: Vec<String>) {}

  fn turn_to(&self, _tab: u32) {}
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the panel's public declarative callback fields are thread-safe Arc traits, allowing a page and its retained row snapshots to call the same immutable closure even when its captures cannot be cloned"
  )
)]
pub(crate) type Retained<F> = Arc<F>;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "this constructs the existing public callback handle without requiring Clone on the captures supplied by panel callers"
  )
)]
pub(crate) fn retained<F: Send + Sync + 'static>(callback: F) -> Result<Retained<F>, Never> {
  Ok(Arc::new(callback))
}

pub type Answer = Retained<dyn Fn(&dyn Showing, &str) + Send + Sync>;

#[derive(Debug, PartialEq, Eq)]
pub struct AnswerError(pub String);

pub type ValidatedAnswer =
  Retained<dyn Fn(&dyn Showing, &str) -> Result<(), AnswerError> + Send + Sync>;

pub fn validated_answer(
  respond: impl Fn(&dyn Showing, &str) -> Result<(), AnswerError> + Send + Sync + 'static,
) -> Result<ValidatedAnswer, Never> {
  let Ok(answer) = retained(respond);

  Ok(answer)
}

pub type OnChosen = Retained<dyn Fn(&dyn Showing, u32) + Send + Sync>;

pub type Confirmation = Box<dyn FnOnce(&dyn Showing, u32) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionOutcome {
  Close,
  Stay,
}

impl EffectDependencies for ActionOutcome {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Close | Self::Stay => &[Service::Panels],
    })
  }
}

pub type Act = Retained<dyn Fn(&dyn Showing) -> ActionOutcome + Send + Sync>;

pub type Handoff = Retained<dyn Fn() -> Result<(), Never> + Send + Sync>;

pub type Level = Retained<dyn Fn(i32) + Send + Sync>;

#[derive(Clone)]
pub enum Handler {
  Call(Act),
  Run(Vec<String>),
  AfterClose(Handoff),
}

impl Handler {
  pub fn run(arguments: &[&str]) -> Result<Self, Never> {
    Ok(Handler::Run(
      arguments.iter().map(|word| (*word).to_string()).collect(),
    ))
  }

  pub fn call(
    act: impl Fn(&dyn Showing) -> ActionOutcome + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(body) = retained(act);

    Ok(Handler::Call(body))
  }

  pub fn and_stay(act: impl Fn(&dyn Showing) + Send + Sync + 'static) -> Result<Self, Never> {
    Handler::call(move |showing| {
      act(showing);

      ActionOutcome::Stay
    })
  }

  #[doc = "Close the panel before performing work such as launching an application."]
  pub fn after_close(
    work: impl Fn() -> Result<(), Never> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(handoff) = retained(work);
    Ok(Self::AfterClose(handoff))
  }
}

pub const NOW: &str = "now";

pub const YET: &str = "\u{2026}";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Picture {
  #[default]
  None,
  Space,
  Named(Icon),
  At(PathBuf),
  Sleeve(Option<PathBuf>),
  Showing(Option<PathBuf>),
  Playing(Option<PathBuf>),
  Written(String),
  Bar(Bar),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Bar {
  pub at: u64,
  pub of: u64,
}

const THOUSANDTHS: NonZeroU32 = match NonZeroU32::new(1000) {
  Some(thousandths) => thousandths,
  None => NonZeroU32::MIN,
};

impl Bar {
  pub fn slider(self) -> Result<Slider, Never> {
    let whole =
      u128::from(self.at.min(self.of)).within_limits_multiply(u128::from(THOUSANDTHS.get()));
    let share = match whole.checked_div(u128::from(self.of)) {
      Some(share) => share,
      None => 0,
    };
    let Ok(at) = fitted::<u128, u32>(share);

    Slider::new(at, THOUSANDTHS)
  }
}

pub fn fraction(slider: Slider) -> Result<f64, Never> {
  let Ok(at) = slider.at();
  let Ok(most) = slider.most();

  Ok(f64::from(at) / f64::from(most.get()))
}

pub type Seek = Retained<dyn Fn(&dyn Showing, f64) + Send + Sync>;

#[derive(Clone, Default)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "these are the ways one row draws rather than the kinds of row there are: `naming` with `middle` and `stacked` is one row, and so is `nothing` on its own, so no enum here would have fewer states than the combinations do"
  )
)]
pub struct Row {
  pub says: String,
  pub aside: String,
  pub does: Option<Handler>,
  pub level: Option<Level>,
  pub ends: Option<(String, String)>,
  pub more: Option<Act>,
  pub picture: Picture,
  pub tail: Option<Picture>,
  pub opens: bool,
  pub typing: bool,
  pub naming: bool,
  pub nothing: bool,
  pub seek: Option<Seek>,
  pub middle: bool,
  pub stacked: bool,
  pub space_above: bool,
  pub buttons: Option<Across>,
  pub cells: Vec<Cell>,
  pub chief: bool,
  pub headline: Option<Headline>,
  pub key: Option<String>,
  pub while_running: Option<WhileRunning>,
  pub control: Option<Control>,
  pub choices: Option<Choices>,
}

#[derive(Clone)]
pub struct Choices {
  pub said: Vec<String>,
  pub chosen: u32,
  pub choose: OnChosen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
  Switch(Switch),
  Slider(Slider),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhileRunning {
  pub command: Command,
  pub says: String,
  pub progress: Progress,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Progress {
  #[default]
  Idle,
  Running,
}

impl From<bool> for Progress {
  fn from(running: bool) -> Self {
    match running {
      true => Self::Running,
      false => Self::Idle,
    }
  }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Headline {
  pub title: String,
  pub subtitle: String,
  pub icon: Option<Icon>,
  pub says: String,
  pub big: String,
  pub aside: String,
  pub alignment: Alignment,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Face {
  Glyph(Icon),
  Swatch(Oklch),
  Written(&'static str),
}

#[derive(Clone)]
pub struct ButtonPress {
  pub face: Face,
  pub now: Active,
  pub chief: bool,
  pub placed: Placed,
  pub style: ButtonStyle,
  pub does: Act,
}

impl ButtonPress {
  pub fn new(
    icon: Icon,
    now: Active,
    does: impl Fn(&dyn Showing) + Send + Sync + 'static,
  ) -> Result<ButtonPress, Never> {
    Self::for_face(Face::Glyph(icon), now, does)
  }

  pub fn swatch(
    color: Oklch,
    now: Active,
    does: impl Fn(&dyn Showing) + Send + Sync + 'static,
  ) -> Result<ButtonPress, Never> {
    Self::for_face(Face::Swatch(color), now, does)
  }

  pub fn labelled(
    says: &'static str,
    now: Active,
    does: impl Fn(&dyn Showing) + Send + Sync + 'static,
  ) -> Result<ButtonPress, Never> {
    Self::for_face(Face::Written(says), now, does)
  }

  pub(crate) fn for_face(
    face: Face,
    now: Active,
    does: impl Fn(&dyn Showing) + Send + Sync + 'static,
  ) -> Result<ButtonPress, Never> {
    let Ok(action) = retained(move |showing: &dyn Showing| {
      does(showing);
      ActionOutcome::Stay
    });

    Ok(ButtonPress {
      face,
      now,
      chief: false,
      placed: Placed::Among,
      style: ButtonStyle::Gray,
      does: action,
    })
  }

  pub fn chief(mut self) -> Result<ButtonPress, Never> {
    self.chief = true;

    Ok(self)
  }

  pub fn cornered(mut self) -> Result<ButtonPress, Never> {
    self.placed = Placed::Frame;

    Ok(self)
  }

  pub fn styled(mut self, style: ButtonStyle) -> Result<ButtonPress, Never> {
    self.style = style;

    Ok(self)
  }
}

#[derive(Clone)]
pub struct Across {
  pub presses: Vec<ButtonPress>,
  pub at: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
  pub says: String,
  pub now: Active,
  pub icon: Option<Icon>,
}

impl Default for Cell {
  fn default() -> Self {
    Self {
      says: String::new(),
      now: Active::No,
      icon: None,
    }
  }
}

impl Cell {
  pub fn new(says: &str, now: Active) -> Result<Self, Never> {
    Ok(Cell {
      says: says.to_string(),
      now,
      icon: None,
    })
  }

  pub fn with_icon(mut self, icon: Icon) -> Result<Self, Never> {
    self.icon = Some(icon);

    Ok(self)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aside<'a>(pub &'a str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subject<'a>(pub &'a str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Initial<'a>(pub &'a str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ends<'a> {
  pub less: &'a str,
  pub more: &'a str,
}

impl Row {
  pub fn text(says: &str, aside: Aside<'_>) -> Result<Self, Never> {
    Ok(Row {
      says: says.to_string(),
      aside: aside.0.to_string(),
      ..Row::default()
    })
  }

  pub fn placeholder(says: &str) -> Result<Self, Never> {
    let Ok(said) = Row::text(says, Aside(""));

    Ok(Row {
      nothing: true,
      ..said
    })
  }

  pub fn naming(says: &str, aside: Aside<'_>) -> Result<Self, Never> {
    let Ok(said) = Row::text(says, aside);

    Ok(Row {
      naming: true,
      ..said
    })
  }

  pub fn new(says: &str, aside: Aside<'_>, does: Handler) -> Result<Self, Never> {
    let Ok(said) = Row::text(says, aside);

    Ok(Row {
      does: Some(does),
      ..said
    })
  }

  pub fn back(
    says: &str,
    then: impl Fn(&dyn Showing) + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(does) = Handler::and_stay(then);

    Row::new(&format!("{} {says}", crate::marks::BEFORE), Aside(""), does)
  }

  pub fn ended(mut self, ends: Ends<'_>) -> Result<Self, Never> {
    self.ends = Some((ends.less.to_string(), ends.more.to_string()));

    Ok(self)
  }

  pub fn with_level(mut self, level: Level) -> Result<Self, Never> {
    self.level = Some(level);

    Ok(self)
  }

  pub fn adjusting(self, level: impl Fn(i32) + Send + Sync + 'static) -> Result<Self, Never> {
    let Ok(shared) = retained(level);

    self.with_level(shared)
  }

  pub fn switched(mut self, switch: Switch) -> Result<Self, Never> {
    self.control = Some(Control::Switch(switch));

    Ok(self)
  }

  pub fn sliding(mut self, slider: Slider) -> Result<Self, Never> {
    self.control = Some(Control::Slider(slider));

    Ok(self)
  }

  pub fn picking(says: &str, choices: Choices) -> Result<Self, Never> {
    Ok(Row {
      says: says.to_string(),
      choices: Some(choices),
      ..Row::default()
    })
  }

  pub fn picturing(mut self, picture: Picture) -> Result<Self, Never> {
    self.picture = picture;

    Ok(self)
  }

  pub fn tailing(mut self, tail: Picture) -> Result<Self, Never> {
    self.tail = Some(tail);

    Ok(self)
  }

  pub fn opening(mut self) -> Result<Self, Never> {
    self.opens = true;

    Ok(self)
  }

  pub fn with_space_above(mut self) -> Result<Self, Never> {
    self.space_above = true;

    Ok(self)
  }

  pub fn offering(
    mut self,
    more: impl Fn(&dyn Showing) -> ActionOutcome + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(action) = retained(more);
    self.more = Some(action);

    Ok(self)
  }

  pub fn seeking(
    mut self,
    seek: impl Fn(&dyn Showing, f64) + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(action) = retained(seek);
    self.seek = Some(action);

    Ok(self)
  }

  pub fn picture(picture: Picture) -> Result<Self, Never> {
    Ok(Row {
      picture,
      naming: true,
      middle: true,
      ..Row::default()
    })
  }

  pub fn headline(picture: Picture, headline: Headline) -> Result<Self, Never> {
    Ok(Row {
      picture,
      headline: Some(headline),
      naming: true,
      middle: true,
      ..Row::default()
    })
  }

  pub fn stacked(picture: Picture, says: &str, aside: Aside<'_>) -> Result<Self, Never> {
    let Ok(said) = Row::text(says, aside);

    Ok(Row {
      picture,
      naming: true,
      stacked: true,
      ..said
    })
  }

  pub fn stacked_action(
    picture: Picture,
    says: &str,
    aside: Aside<'_>,
    does: Handler,
  ) -> Result<Self, Never> {
    let Ok(row) = Self::stacked(picture, says, aside);

    row.choosing(does)
  }

  pub fn chief(mut self) -> Result<Self, Never> {
    self.chief = true;

    Ok(self)
  }

  pub fn choosing(mut self, does: Handler) -> Result<Self, Never> {
    self.does = Some(does);
    self.naming = false;

    Ok(self)
  }

  pub fn in_the_middle(mut self) -> Result<Self, Never> {
    self.middle = true;

    Ok(self)
  }

  pub fn while_running(mut self, command: &Command, says: &str) -> Result<Self, Never> {
    self.while_running = Some(WhileRunning {
      command: command.clone(),
      says: says.to_string(),
      progress: Progress::Idle,
    });

    Ok(self)
  }

  pub fn progress(&self) -> Result<Progress, Never> {
    Ok(match &self.while_running {
      Some(running) => running.progress,
      None => Progress::Idle,
    })
  }

  pub fn pressing(presses: Vec<ButtonPress>, at: u32) -> Result<Self, Never> {
    let Ok(last) = fitted::<_, u32>(presses.len().within_limits_subtract(1));
    let at_2 = at.min(last);
    let taken = presses.clone();
    let Ok(standing) = index(at_2);
    let Ok(does) = Handler::call(move |showing| match taken.get(standing) {
      Some(press) => (press.does)(showing),
      None => ActionOutcome::Stay,
    });

    Ok(Row {
      does: Some(does),
      buttons: Some(Across { presses, at: at_2 }),
      ..Row::default()
    })
  }

  pub fn celled(cells: Vec<Cell>) -> Result<Self, Never> {
    Ok(Row {
      cells,
      ..Row::default()
    })
  }

  pub fn naming_cells(cells: Vec<Cell>) -> Result<Self, Never> {
    let Ok(row) = Row::celled(cells);

    Ok(Row {
      naming: true,
      ..row
    })
  }

  pub fn selectable(mut self, key: &str) -> Result<Self, Never> {
    self.key = Some(key.to_string());

    Ok(self)
  }

  pub fn now(&self) -> Result<Active, Never> {
    Ok(match self.aside.as_str() {
      NOW => Active::Yes,
      _ => Active::No,
    })
  }

  pub fn acts(&self) -> Result<Action, Never> {
    Ok(Action::from(!matches!(
      (&self.does, &self.level, &self.seek, &self.choices),
      (None, None, None, None)
    )))
  }

  pub(crate) fn interaction(&self) -> Result<Action, Never> {
    let Ok(acts) = self.acts();
    let passive = matches!(
      (acts, &self.more, &self.key, self.typing),
      (Action::None, None, None, false)
    );

    Ok(Action::from(matches!(
      (self.naming, self.nothing, passive),
      (false, false, false)
    )))
  }

  pub fn heading(&self) -> Result<Heading, Never> {
    let Ok(acts) = self.acts();

    Ok(
      match (
        self.naming,
        self.nothing,
        acts,
        self.aside.as_str(),
        self.typing,
      ) {
        (true, _, _, _, _) | (_, true, _, _, _) | (_, _, Action::None, "", false) => Heading::Yes,
        (false, false, _, _, _) => Heading::No,
      },
    )
  }

  pub fn looks_like(&self, other: &Row) -> Result<Same, Never> {
    let Ok(mine) = self.appearance();
    let Ok(theirs) = other.appearance();

    Ok(Same::from(mine == theirs))
  }

  fn appearance(&self) -> Result<impl PartialEq + '_, Never> {
    let Row {
      says,
      aside,
      does,
      level,
      ends,
      more,
      picture,
      tail,
      opens,
      typing,
      naming,
      nothing,
      seek,
      middle,
      stacked,
      space_above,
      buttons: across,
      cells,
      chief,
      headline,
      key,
      while_running,
      control,
      choices,
    } = self;
    let Ok(buttons) = across.as_ref().map(Across::looks).transpose();
    let selection = choices
      .as_ref()
      .map(|options| (&options.said, options.chosen));
    let content = (says, aside, ends, picture, tail, cells, headline);
    let actions = (
      does.is_some(),
      level.is_some(),
      more.is_some(),
      seek.is_some(),
      opens,
      key,
    );
    let layout = (typing, naming, nothing, middle, stacked, space_above, chief);

    Ok((
      content,
      actions,
      layout,
      buttons,
      while_running,
      control,
      selection,
    ))
  }
}

type Looks = (Vec<(Face, Active, bool, ButtonStyle)>, u32);

impl Across {
  fn looks(&self) -> Result<Looks, Never> {
    Ok((
      self
        .presses
        .iter()
        .map(|press| (press.face, press.now, press.chief, press.style))
        .collect(),
      self.at,
    ))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
  Yes,
  None,
}

impl From<bool> for Action {
  fn from(interactive: bool) -> Self {
    match interactive {
      true => Self::Yes,
      false => Self::None,
    }
  }
}

pub const NUMBERS: &str = "0-9";

pub const REST: &str = "Other";

pub fn under(says: &str) -> Result<String, Never> {
  let letter = match says.chars().next() {
    Some(letter) => letter,
    None => return Ok(REST.to_string()),
  };

  Ok(match (letter.is_alphabetic(), letter.is_numeric()) {
    (true, _) => letter.to_uppercase().to_string(),
    (false, true) => NUMBERS.to_string(),
    (false, false) => REST.to_string(),
  })
}

pub fn sort_rank(says: &str) -> Result<u8, Never> {
  let Ok(under) = under(says);

  Ok(match under.as_str() {
    NUMBERS => 0,
    REST => 2,
    _letter => 1,
  })
}

pub fn lettered(rows: Vec<Row>) -> Result<Vec<Row>, Never> {
  let mut lettered: Vec<Row> = Vec::new();
  let mut standing: Option<String> = None;

  for row in rows {
    let Ok(heading) = row.heading();

    match heading {
      Heading::Yes => {
        standing = None;
        lettered.push(row);
        continue;
      }
      Heading::No => {}
    }

    let Ok(under) = under(&row.says);

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(standing.as_deref()),
      &::core::convert::identity(Some(under.as_str())),
    ) {
      ::core::cmp::Ordering::Equal => {}
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        let Ok(naming) = Row::naming(&under, Aside(""));

        lettered.push(naming);
        standing = Some(under);
      }
    }

    lettered.push(row);
  }

  Ok(lettered)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heading {
  Yes,
  No,
}

impl From<bool> for Heading {
  fn from(is_heading: bool) -> Self {
    match is_heading {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step(pub i32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Bare {
  Yes,
  No,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Wears {
  WhatElse,
  None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Holds {
  Level,
  Control(Control),
  Choices,
  None,
}

pub fn holds(row: &Row) -> Result<Holds, Never> {
  Ok(
    match (row.control, row.choices.is_some(), row.level.is_some()) {
      (Some(control), _, _) => Holds::Control(control),
      (None, true, _) => Holds::Choices,
      (None, false, true) => Holds::Level,
      (None, false, false) => Holds::None,
    },
  )
}

pub fn wears(row: &Row) -> Result<Wears, Never> {
  let Ok(bare) = bare(row);

  Ok(match (row.more.is_some(), bare) {
    (true, Bare::No) => Wears::WhatElse,
    (true, Bare::Yes) | (false, _) => Wears::None,
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Beside {
  Yes,
  No,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Nudged {
  Stand,
  Back,
  Level,
  None,
}

pub fn nudged(beside: Beside, wears: Wears, holds: Holds, step: i32) -> Result<Nudged, Never> {
  Ok(match (beside, wears, holds, step > 0) {
    (Beside::No, Wears::WhatElse, Holds::None, true) => Nudged::Stand,
    (Beside::Yes, _, _, false) => Nudged::Back,
    (Beside::Yes, _, _, true) => Nudged::None,
    (Beside::No, Wears::WhatElse, Holds::None, false)
    | (Beside::No, Wears::WhatElse, Holds::Level | Holds::Control(_) | Holds::Choices, _)
    | (Beside::No, Wears::None, _, _) => Nudged::Level,
  })
}

pub fn bare(row: &Row) -> Result<Bare, Never> {
  let ends = row
    .ends
    .as_ref()
    .map(|(less, more)| (less.as_str(), more.as_str()));
  Ok(match ends {
    Some(("", "")) => Bare::Yes,
    Some(_) | None => Bare::No,
  })
}

pub fn ends_of(row: &Row) -> Result<(&str, &str), Never> {
  ends_text(row.ends.as_ref())
}

pub(crate) fn ends_text(ends: Option<&(String, String)>) -> Result<(&str, &str), Never> {
  Ok(match ends {
    Some((less, more)) => (less.as_str(), more.as_str()),
    None => (crate::marks::LESS, crate::marks::MORE),
  })
}

pub fn walked(rows: &[Row], at: i32, step: Step) -> Result<i32, Never> {
  let remaining = step.0.unsigned_abs();
  let offset = match step.0.cmp(&0) {
    std::cmp::Ordering::Greater => {
      let next_row = at.within_limits_add(1);

      match next_row {
        i32::MIN..=-1 => return Ok(at),
        _ => {}
      }

      let Ok(next) = index(next_row);
      let Ok(distance) = selectable_distance(rows.get(next..).into_iter().flatten(), remaining);

      distance
    }
    std::cmp::Ordering::Less => {
      let Ok(before) = index(at);
      let Ok(distance) =
        selectable_distance(rows.get(..before).into_iter().flatten().rev(), remaining);

      distance.within_limits_reverse_sign()
    }
    std::cmp::Ordering::Equal => 0,
  };

  Ok(at.within_limits_add(offset))
}

fn selectable_distance<'a>(
  rows: impl Iterator<Item = &'a Row>,
  mut remaining: u32,
) -> Result<i32, Never> {
  let mut distance = 0;

  for (index, row) in rows.enumerate() {
    let Ok(interaction) = row.interaction();

    match interaction {
      Action::Yes => {
        let Ok(offset) = fitted::<_, i32>(index.within_limits_add(1));
        distance = offset;
        remaining = remaining.within_limits_subtract(1);

        match remaining {
          0 => break,
          _ => {}
        }
      }
      Action::None => {}
    }
  }

  Ok(distance)
}

#[cfg(test)]
mod counted_motion {
  use super::*;

  #[test]
  fn a_count_skips_passive_rows_and_stops_on_the_last_selectable_row() {
    let Ok(choose) = Handler::and_stay(|_| {});
    let Ok(first) = Row::new("First", Aside("1"), choose.clone());
    let Ok(heading) = Row::naming("Heading", Aside(""));
    let Ok(detail) = Row::text("Read-only value", Aside("4"));
    let Ok(second) = Row::new("Second", Aside("2"), choose.clone());
    let Ok(third) = Row::new("Third", Aside("3"), choose);
    let rows = [first, heading, detail, second, third];

    assert_eq!(walked(&rows, -1, Step(3)), Ok(4));
    assert_eq!(walked(&rows, 4, Step(-2)), Ok(0));
    assert_eq!(walked(&rows, 0, Step(i32::MAX)), Ok(4));
    assert_eq!(walked(&rows, 0, Step(-3)), Ok(0));
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Same {
  Yes,
  No,
}

impl From<bool> for Same {
  fn from(equal: bool) -> Self {
    match equal {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Clone)]
pub enum Rows {
  Computed(Retained<dyn Fn() -> LoadedRows + Send + Sync>),
  Immediate(Retained<dyn Fn() -> Vec<Row> + Send + Sync>),
  Fixed(Vec<Row>),
}

type AfterRead = Box<dyn FnOnce(&dyn Showing) + Send>;

pub struct LoadedRows {
  pub(crate) rows: Vec<Row>,
  pub(crate) after: Option<AfterRead>,
}

impl LoadedRows {
  pub fn new(rows: Vec<Row>) -> Result<Self, Never> {
    Ok(Self { rows, after: None })
  }

  #[doc = "Run the effect on the drawing thread when the active page accepts these rows."]
  pub fn then(
    mut self,
    after: impl FnOnce(&dyn Showing) + Send + 'static,
  ) -> Result<Self, Never> {
    self.after = Some(Box::new(after));

    Ok(self)
  }
}

impl Rows {
  #[doc = "Build rows on the drawing thread from state already in memory."]
  pub fn immediate(draw: impl Fn() -> Vec<Row> + Send + Sync + 'static) -> Result<Self, Never> {
    let Ok(builder) = retained(draw);

    Ok(Self::Immediate(builder))
  }

  pub fn computed(of: impl Fn() -> Vec<Row> + Send + Sync + 'static) -> Result<Self, Never> {
    Self::with_completion(move || {
      let Ok(loaded) = LoadedRows::new(of());

      loaded
    })
  }

  pub fn with_completion(
    of: impl Fn() -> LoadedRows + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(read) = retained(of);

    Ok(Rows::Computed(read))
  }

  pub fn read(&self) -> Result<Vec<Row>, Never> {
    let Ok(loaded) = self.fetch();

    Ok(loaded.rows)
  }

  pub(crate) fn fetch(&self) -> Result<LoadedRows, Never> {
    match self {
      Rows::Computed(of) => Ok(of()),
      Rows::Immediate(draw) => LoadedRows::new(draw()),
      Rows::Fixed(rows) => LoadedRows::new(rows.clone()),
    }
  }
}

#[derive(Clone)]
pub struct Watch {
  pub arguments: Vec<String>,
}

impl Watch {
  pub fn command(arguments: &[&str]) -> Result<Self, Never> {
    Ok(Watch {
      arguments: arguments.iter().map(|word| (*word).to_string()).collect(),
    })
  }
}

#[derive(Clone)]
pub struct Sought {
  pub about: String,
  pub then: Answer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeOutcome {
  Woke,
  AlreadyAwake,
}

pub type OnWake = Retained<dyn Fn() -> WakeOutcome + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOutcome {
  Handled,
  Ignored,
}

pub type OnKey = Retained<dyn Fn(Keysym) -> Result<KeyOutcome, Never> + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Set {
  #[default]
  FromTheTop,
  InTheMiddle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagePosition {
  pub key: Option<String>,
  pub scroll: i32,
}

#[derive(Clone)]
pub struct PagePositions {
  pub(crate) read: Retained<dyn Fn() -> Option<PagePosition> + Send + Sync>,
  pub(crate) changed: Retained<dyn Fn(PagePosition) + Send + Sync>,
}

#[derive(Clone, Copy)]
pub(crate) enum Extent {
  Standard,
  Compact,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpeningRead {
  Immediate,
  AfterFirstFrame,
}

#[derive(Clone, Copy)]
pub enum Neighbor {
  Before,
  After,
}

type Adjacent = Retained<dyn Fn(Neighbor) -> Result<Option<Page>, Never> + Send + Sync>;

pub struct TabUpdate {
  #[doc = "Each new page and the old index whose viewport it inherits, if any."]
  pub pages: Vec<(Page, Option<u32>)>,
}

type TabUpdates = Retained<dyn Fn() -> Result<Option<TabUpdate>, Never> + Send + Sync>;
type Interest = Retained<dyn Fn(&str) -> Result<Worth, Never> + Send + Sync>;

#[derive(Clone)]
pub struct Page {
  pub title: String,
  pub rows: Rows,
  pub sought: Option<Sought>,
  pub back: Option<Act>,
  pub entered: Option<Act>,
  pub meanwhile: Option<Retained<dyn Fn() -> Vec<Row> + Send + Sync>>,
  pub watch: Option<Watch>,
  pub listens: BTreeMap<EventGroup, Interest>,
  pub stirs: Option<OnWake>,
  pub on_key: Option<OnKey>,
  pub set: Set,
  pub selecting: Vec<Selecting>,
  pub(crate) positions: Option<PagePositions>,
  pub(crate) adjacent: Option<Adjacent>,
  pub(crate) tab_updates: Option<TabUpdates>,
  pub(crate) subscription_refresh: Option<Retained<dyn Fn() + Send + Sync>>,
  subscription_gap: Option<Retained<dyn Fn() -> Result<(), Never> + Send + Sync>>,
  pub(crate) extent: Extent,
  pub(crate) opening: Option<&'static str>,
  pub(crate) opening_read: OpeningRead,
}

pub const SELECT: &str = "Select";

pub const DELETE: &str = "Delete";

pub const DELETE_SELECTED: &str = "Delete these?";

pub const SHOW_IN_FILES: &str = "Show in Files";

pub type Shows = Retained<dyn Fn(&dyn Showing) + Send + Sync>;

pub fn shown_or_selected(
  name: &str,
  at: &std::path::Path,
  shows: impl Fn(&dyn Showing) + Send + Sync + 'static,
) -> Result<impl Fn(&dyn Showing) -> ActionOutcome + Send + Sync + 'static, Never> {
  let Ok(body) = retained(shows);
  let show: Shows = body;
  let label = name.to_string();
  let key = at.to_str().map(str::to_owned);

  Ok(move |showing: &dyn Showing| {
    #[cfg_attr(
      dylint_lib = "explicit081_no_shared_ownership",
      expect(
        explicit081_no_shared_ownership,
        reason = "the same repeatable Show in Files action must remain callable after handing one invocation to the separately owned confirmation dialog"
      )
    )]
    let show_in_files = show.clone();
    let selection = key.clone();
    let choices: &[&str] = selection
      .as_ref()
      .map_or(&[SHOW_IN_FILES], |_| &[SHOW_IN_FILES, SELECT]);

    showing.sure(
      &label,
      Subject(""),
      choices,
      Box::new(move |confirmed, which| match which {
        0 => show_in_files(confirmed),
        _ => match selection {
          Some(path) => confirmed.select(vec![path]),
          None => {}
        },
      }),
    );

    ActionOutcome::Stay
  })
}

pub type OnSelected = Retained<dyn Fn(&dyn Showing, &[String]) + Send + Sync>;

#[derive(Clone)]
pub struct Selecting {
  pub says: String,
  pub act: OnSelected,
}

impl Page {
  pub fn new(title: &str, rows: Rows) -> Result<Self, Never> {
    Ok(Page {
      title: title.to_string(),
      rows,
      sought: None,
      back: None,
      entered: None,
      meanwhile: None,
      watch: None,
      listens: BTreeMap::new(),
      stirs: None,
      on_key: None,
      set: Set::FromTheTop,
      selecting: Vec::new(),
      positions: None,
      adjacent: None,
      tab_updates: None,
      subscription_refresh: None,
      subscription_gap: None,
      extent: Extent::Standard,
      opening: None,
      opening_read: OpeningRead::Immediate,
    })
  }

  #[doc = "Identify a single-page opening whose initial shapes and selection are identical until the theme or geometry changes."]
  pub fn fixed_opening(mut self, identity: &'static str) -> Result<Self, Never> {
    self.opening = Some(identity);

    Ok(self)
  }

  #[doc = "Commit the opening view before scheduling this page's computed rows."]
  pub fn reading_after_first_frame(mut self) -> Result<Self, Never> {
    self.opening_read = OpeningRead::AfterFirstFrame;

    Ok(self)
  }

  #[doc = "Fit a short, single-page action menu in a compact card."]
  pub fn compact(mut self) -> Result<Self, Never> {
    self.extent = Extent::Compact;

    Ok(self)
  }

  pub fn trashing_selected(self) -> Result<Self, Never> {
    self.selecting(DELETE, |showing, keys| {
      let keys_2 = keys.to_vec();
      let about = match keys_2.as_slice() {
        [one] => std::path::Path::new(one)
          .file_name()
          .and_then(std::ffi::OsStr::to_str)
          .map_or_else(|| one.clone(), str::to_owned),
        [] | [_, _, ..] => format!("{} Items", keys_2.len()),
      };

      let then: Confirmation = Box::new(move |showing_2, _| {
        let Ok(trashing) = console_operating_system::gio::trash_command(&keys_2);
        let Ok(task) = Task::of(trashing);

        showing_2.run(task);
      });

      showing.sure(DELETE_SELECTED, Subject(&about), &[DELETE], then);
    })
  }

  pub fn selecting(
    mut self,
    says: &str,
    act: impl Fn(&dyn Showing, &[String]) + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(action) = retained(act);
    self.selecting.push(Selecting {
      says: says.to_string(),
      act: action,
    });

    Ok(self)
  }

  pub fn in_the_middle(mut self) -> Result<Self, Never> {
    self.set = Set::InTheMiddle;

    Ok(self)
  }

  pub fn searching(
    mut self,
    about: &str,
    act: impl Fn(&dyn Showing, &str) + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(action) = retained(act);
    self.sought = Some(Sought {
      about: about.to_string(),
      then: action,
    });

    Ok(self)
  }

  #[doc = "Handle a translated key before panel navigation. Handled keys refresh the rows."]
  #[doc = "The controller's A button sends Return, so the page receives Return only after direct input and until navigation resumes."]
  pub fn on_key(
    mut self,
    handle: impl Fn(Keysym) -> Result<KeyOutcome, Never> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(action) = retained(handle);
    self.on_key = Some(action);

    Ok(self)
  }

  pub fn on_back(
    mut self,
    act: impl Fn(&dyn Showing) -> ActionOutcome + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(action) = retained(act);
    self.back = Some(action);

    Ok(self)
  }

  #[doc = "Supply another page when the selected tab reaches an end of the strip."]
  pub fn with_neighbors(
    mut self,
    adjacent: impl Fn(Neighbor) -> Result<Option<Page>, Never> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(neighbor) = retained(adjacent);
    self.adjacent = Some(neighbor);

    Ok(self)
  }

  #[doc = "On the first page, take a pending update to the tab strip without waiting."]
  pub fn updating_tabs(
    mut self,
    receive: impl Fn() -> Result<Option<TabUpdate>, Never> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(receive_2) = retained(receive);
    self.tab_updates = Some(receive_2);

    Ok(self)
  }

  pub fn on_arriving(
    mut self,
    act: impl Fn(&dyn Showing) + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(action) = retained(move |showing: &dyn Showing| {
      act(showing);
      ActionOutcome::Stay
    });
    self.entered = Some(action);

    Ok(self)
  }

  pub fn remembering_position(
    mut self,
    read: impl Fn() -> Option<PagePosition> + Send + Sync + 'static,
    changed: impl Fn(PagePosition) + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(read_2) = retained(read);
    let Ok(changed_2) = retained(changed);
    self.positions = Some(PagePositions {
      read: read_2,
      changed: changed_2,
    });

    Ok(self)
  }

  pub fn meanwhile(
    mut self,
    rows: impl Fn() -> Vec<Row> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(read) = retained(rows);
    self.meanwhile = Some(read);

    Ok(self)
  }

  pub fn with_watch(mut self, watch: Watch) -> Result<Self, Never> {
    self.watch = Some(watch);

    Ok(self)
  }

  pub fn with_subscription(
    mut self,
    event_group: EventGroup,
    worth: impl Fn(&str) -> Result<Worth, Never> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(receive) = retained(worth);
    let _ = self.listens.insert(event_group, receive);

    Ok(self)
  }

  /// Discard retained observations when a tab becomes visible, the event
  /// provider reconnects or its bounded inbox may have dropped a change.
  pub fn on_subscription_gap(
    mut self,
    invalidate: impl Fn() -> Result<(), Never> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(reset) = retained(invalidate);
    self.subscription_gap = Some(reset);
    Ok(self)
  }

  pub(crate) fn subscription_gap(&self) -> Result<(), Never> {
    match &self.subscription_gap {
      Some(reset) => reset(),
      None => Ok(()),
    }
  }

  #[doc = "Invalidate cached inputs before rows are read after a subscription wakeup."]
  pub fn on_subscription_refresh(
    mut self,
    refresh: impl Fn() + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(invalidate) = retained(refresh);
    self.subscription_refresh = Some(invalidate);

    Ok(self)
  }

  pub fn stirring(
    mut self,
    act: impl Fn() -> WakeOutcome + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    let Ok(action) = retained(act);
    self.stirs = Some(action);

    Ok(self)
  }
}

pub fn find(pages: &[Page], name: Option<&str>) -> Result<u32, Never> {
  let wanted = match name.map(|name_2| name_2.trim().to_lowercase()) {
    Some(wanted) => wanted,
    None => return Ok(0),
  };

  Ok(
    match pages
      .iter()
      .position(|page| page.title.to_lowercase() == wanted)
    {
      Some(at) => {
        let Ok(at_2) = fitted(at);

        at_2
      }
      None => THE_FIRST_PAGE,
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn a_heading_stands_over_every_run_of_one_letter_and_only_over_the_first_of_it() {
    let Ok(apple) = stays("Apple.png");
    let Ok(apricot) = stays("apricot.png");
    let Ok(boat) = stays("boat.png");

    let Ok(lettered) = lettered(vec![apple, apricot, boat]);
    let says: Vec<&str> = lettered.iter().map(|row| row.says.as_str()).collect();

    assert_eq!(says, ["A", "Apple.png", "apricot.png", "B", "boat.png"]);
  }

  #[test]
  fn a_heading_someone_else_wrote_is_left_where_it_is_and_starts_the_letters_again() {
    let Ok(album) = Row::naming("Albums", Aside(""));
    let Ok(apple) = stays("Apple.png");

    let Ok(lettered) = lettered(vec![album, apple]);
    let says: Vec<&str> = lettered.iter().map(|row| row.says.as_str()).collect();

    assert_eq!(says, ["Albums", "A", "Apple.png"]);
  }

  #[test]
  fn what_does_not_begin_with_a_letter_still_stands_under_something() {
    assert_eq!(under("beach.jpg"), Ok("B".to_string()));
    assert_eq!(under("Beach.jpg"), Ok("B".to_string()));
    assert_eq!(under("2019-07-04.jpg"), Ok(NUMBERS.to_string()));
    assert_eq!(under("_draft.png"), Ok(REST.to_string()));
    assert_eq!(under(""), Ok(REST.to_string()));
    assert_eq!(under("ไทย.jpg"), Ok("ไ".to_string()));
  }

  #[test]
  fn the_numbers_stand_before_the_letters_and_the_rest_after_them() {
    assert_eq!(sort_rank("2019.png"), Ok(0));
    assert_eq!(sort_rank("boat.png"), Ok(1));
    assert_eq!(sort_rank("_draft.png"), Ok(2));
  }

  fn stays(says: &str) -> Result<Row, Never> {
    let Ok(does) = Handler::and_stay(|_| {});

    Row::new(says, Aside(""), does)
  }

  #[test]
  fn two_rows_that_do_different_things_and_read_the_same_look_the_same() {
    let Ok(runs) = Handler::run(&["firefox"]);
    let Ok(calls) = Handler::call(|_| ActionOutcome::Close);
    let Ok(one) = Row::new("Firefox", Aside(""), runs);
    let Ok(two) = Row::new("Firefox", Aside(""), calls);

    assert_eq!(one.looks_like(&two), Ok(Same::Yes));
  }

  fn runs(says: &str, aside: Aside<'_>) -> Result<Row, Never> {
    let Ok(does) = Handler::run(&["firefox"]);

    Row::new(says, aside, does)
  }

  #[test]
  fn anything_that_is_drawn_differently_is_a_row_that_must_be_drawn_again() {
    let Ok(row) = runs("Firefox", Aside(""));
    let Ok(chromium) = runs("Chromium", Aside(""));
    let Ok(now) = runs("Firefox", Aside("now"));
    let Ok(said) = Row::text("Firefox", Aside(""));
    let Ok(opened) = row.clone().opening();
    let Ok(pictured) = row.clone().picturing(Picture::Space);
    let Ok(naming) = Row::naming("Firefox", Aside(""));
    let Ok(chief) = row.clone().chief();
    let Ok(nothing) = Row::placeholder("Firefox");

    assert_eq!(row.looks_like(&chromium), Ok(Same::No));
    assert_eq!(row.looks_like(&now), Ok(Same::No));
    assert_eq!(row.looks_like(&said), Ok(Same::No));
    assert_eq!(row.looks_like(&opened), Ok(Same::No));
    assert_eq!(row.looks_like(&pictured), Ok(Same::No));
    assert_eq!(row.looks_like(&naming), Ok(Same::No));
    assert_eq!(row.looks_like(&chief), Ok(Same::No));
    assert_eq!(row.looks_like(&nothing), Ok(Same::No));
  }

  fn leveled(aside: Aside<'_>) -> Result<Row, Never> {
    let Ok(said) = Row::text("Volume", aside);

    said.adjusting(|_| ())
  }

  #[test]
  fn a_level_that_says_a_new_reading_is_drawn_again() {
    let Ok(quiet) = leveled(Aside("40%"));
    let Ok(loud) = leveled(Aside("60%"));

    assert_eq!(quiet.looks_like(&loud), Ok(Same::No));
    assert_eq!(quiet.looks_like(&quiet), Ok(Same::Yes));
  }

  fn strip() -> Result<Vec<ButtonPress>, Never> {
    let Ok(shuffle) = ButtonPress::new(Icon::Shuffle, Active::No, |_| ());
    let Ok(pause) = ButtonPress::new(Icon::Pause, Active::No, |_| ());
    let Ok(repeat) = ButtonPress::new(Icon::Repeat, Active::Yes, |_| ());

    Ok(vec![shuffle, pause, repeat])
  }

  fn standing_on(at: u32) -> Result<Row, Never> {
    let Ok(presses) = strip();

    Row::pressing(presses, at)
  }

  #[test]
  fn a_strip_of_presses_takes_the_one_being_stood_on() -> Result<(), Failure> {
    let (press_report, taken) = std::sync::mpsc::sync_channel(1);
    let presses: Vec<ButtonPress> = (0..3)
      .map(|at| {
        let report = press_report.clone();
        let Ok(press) = ButtonPress::new(Icon::Play, Active::No, move |_| {
          let _test_receives_one_press = report.try_send(at);
        });

        press
      })
      .collect();
    let Ok(row) = Row::pressing(presses, 2);

    let act = match row.does {
      Some(Handler::Call(act)) => act,
      Some(Handler::Run(_) | Handler::AfterClose(_)) | None => {
        return Err(Failure::from("a strip with nothing to press"));
      }
    };

    act(&Nowhere);

    assert_eq!(taken.try_recv(), Ok(2));

    Ok(())
  }

  #[test]
  fn standing_past_the_end_of_a_strip_stands_on_the_last_press() -> Result<(), Failure> {
    let Ok(row) = standing_on(40);
    let across = row.buttons.ok_or("a strip")?;

    assert_eq!(across.at, 2);

    Ok(())
  }

  #[test]
  fn a_strip_walked_along_is_drawn_again() {
    let Ok(here) = standing_on(0);
    let Ok(there) = standing_on(1);
    let Ok(here_again) = standing_on(0);

    assert_eq!(here.looks_like(&there), Ok(Same::No));
    assert_eq!(here.looks_like(&here_again), Ok(Same::Yes));
  }

  #[test]
  fn a_press_that_has_come_on_is_drawn_again() -> Result<(), Failure> {
    let Ok(off) = standing_on(1);
    let Ok(mut lit) = strip();
    let first = lit.first_mut().ok_or("a strip with nothing in it")?;

    first.now = Active::Yes;

    let Ok(lit_2) = Row::pressing(lit, 1);

    assert_eq!(off.looks_like(&lit_2), Ok(Same::No));

    Ok(())
  }

  fn pages() -> Result<Vec<Page>, Never> {
    Ok(
      ["Battery", "Sound", "Wi-Fi"]
        .map(|title| {
          let Ok(page) = Page::new(title, Rows::Fixed(Vec::new()));

          page
        })
        .to_vec(),
    )
  }

  #[test]
  fn a_tab_is_found_by_the_word_on_it_however_it_is_written() {
    let Ok(pages) = pages();

    assert_eq!(find(&pages, Some("sound")), Ok(1));
    assert_eq!(find(&pages, Some("  Wi-Fi ")), Ok(2));
  }

  #[test]
  fn a_name_nothing_answers_to_opens_the_first_tab() {
    let Ok(pages) = pages();

    assert_eq!(find(&pages, Some("Telepathy")), Ok(0));
    assert_eq!(find(&pages, None), Ok(0));
  }

  #[test]
  fn a_row_that_says_now_is_the_one_in_effect() {
    let Ok(marked) = Row::text("Balanced", Aside(NOW));
    let Ok(plain) = Row::text("Balanced", Aside(""));

    assert_eq!(marked.now(), Ok(Active::Yes));
    assert_eq!(plain.now(), Ok(Active::No));
  }

  #[test]
  fn rows_are_asked_for_at_the_moment_they_are_drawn() {
    let Ok(rows) = Rows::computed(|| {
      let Ok(row) = Row::text("Speakers", Aside("half"));

      vec![row]
    });

    let Ok(read) = rows.read();

    assert_eq!(
      read.first().map(|row| row.aside.clone()),
      Some("half".to_string())
    );
  }
}
