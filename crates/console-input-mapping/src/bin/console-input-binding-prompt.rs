//! The prompt that captures a keyboard or controller shortcut.
//!
//!     console-input-binding-prompt screenshot pad
//!     console-input-binding-prompt screenshot keyboard
//!
//! Raised by the setup screen over the row being moved. While it is up the
//! front of the machine does nothing at all, which is the only state in which
//! "press the button you want" is a question someone can answer: otherwise
//! pressing Legion left to bind it would leave for Game Mode, X would raise the
//! keyboard over the question, and the shoulders would carry the window away.
//!
//! That is `console_input_focus`, and it used to be a profile. The card
//! loaded one that sent every button to a key nothing was listening for and
//! then read the keys rather than the pad, because the profile had taken the
//! pad away from it. It worked, and it was a profile load, which destroys the
//! pad and builds another every time the card is raised. The claim asks the
//! kernel for the same thing and gets it without touching the device: while it
//! is held nothing else receives a press, and it is let go when this program
//! goes, however it goes.
//!
//! Two things follow from reading the pad under the profile the desktop already
//! wears. A press arrives already named, so nothing here has to keep a table of
//! borrowed keys. And a button this desktop cannot route does not arrive at all
//! -- which is the honest answer rather than a lost one, because a button
//! nothing can route is a button nothing could ever be bound to, and the notification
//! after an apply is where that is already said.
//!
//! The controller daemon detects the `console-input-binding-prompt` layer
//! as `Mode::Prompt` and suspends normal controller routing while it is visible.
//!
//! Keyboard recording uses the compositor's focused seat and inhibits its
//! shortcuts while the prompt is open. The keycode identifies the physical key,
//! and the seat's modifier state includes layout options such as Caps as Super.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use console_panel_user_interface::ui::theme::{LocalPalette, worn};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::process::ExitCode;
use std::time::Instant;

use console_input_event_devices::{AbsoluteAxisCode, KeyCode};

use console_core_arguments::{
  Command, CommandLine, NoSubcommand, Operands, Reason, ValidationError, read,
};
use console_core_color::palette::{Wearing, WearingError};
use console_core_geometry::{Point, Size};
use console_core_number_conversion::fitted;
use console_core_shapes::{Edge, Font, Panel, Round, Shape, Text, Weight};
use console_core_time::{Effect, MonotonicClock, monotonic_time};
use console_draw_painting::{Rendered, Run, painter};
use console_draw_surface::{
  Anchor, Keyboard, Keysym, Margin, Room, ShortcutPress, Surface, SurfaceError, Wanted,
};

use console_core_iteration::{Endless, Step};
use console_core_never::Never;
use console_input_bindings::bound::{Binding, Input};
use console_input_bindings::keys;
use console_input_bindings::moved::Moved;
use console_input_controller::actions::Table;
use console_input_controller::mode::INPUT_BINDING_PROMPT;
use console_input_controller::reading::{Trigger, pulled};
use console_input_focus::{CONTROLLER, Claim, ClaimError, DeviceKind, Direction, InputEvent};
use console_input_gamepad::vocabulary::{button_name, spoken_for, trigger_spoken};
use console_input_mapping::rows::{Part, Plays, aloud, every, parts, question};
use console_input_mapping::table;
use console_input_mapping::update::REGISTER_SPECIAL_WORKSPACE;
use console_waiting::clock::SystemMonotonicClock;

const PATIENCE: Duration = Duration::from_secs(12);

const READ_IT: Duration = Duration::from_millis(1400);

const READ_BOTH: Duration = Duration::from_millis(2800);

const UNSAID: (i32, i32) = (0, 1);

const NO_WORD: &str = "Unknown button";

enum Action {
  Settling,
  Prompting(Box<Reading>),
  Keyboard,
  Replied(Instant, Duration),
}

struct Reading {
  claim: Claim,
  span: (i32, i32),
  held: Vec<String>,
}

impl Reading {
  fn open(complained: &mut Silent) -> Result<Option<Self>, Never> {
    match Claim::of(&CONTROLLER) {
      Ok(claim) => reading_from(claim),
      Err(refused) => claim_refused(complained, &refused),
    }
  }

  fn pressed(&mut self) -> Result<Option<Binding>, Never> {
    let Ok(heard) = self.claim.receive();
    let mut down: Option<String> = None;

    for (which, event) in heard.events {
      let Ok(said) = console_input_focus::translate(which, event.kind, event.code, event.value);
      let Ok(next) = note_press(self, &said, down);

      down = next;
    }

    chord_of(self, down)
  }

  fn handle_pull(&mut self, named: &str, value: i32) -> Result<(), Never> {
    let Ok(pulled) = pulled(value, self.span);
    let Ok(trigger) = trigger_spoken(named);

    match (trigger, pulled) {
      (Some(word), Trigger::Pressed) => {
        let fresh = self.held.iter().all(|down| down != word);

        self.held.extend(fresh.then(|| word.to_string()));
      }
      (Some(word), Trigger::Loose) => self.held.retain(|down| down != word),
      (None, _) => {}
    }

    Ok(())
  }
}

fn claim_refused(
  complained: &mut Silent,
  refused: &ClaimError,
) -> Result<Option<Reading>, Never> {
  match *complained {
    Silent::Yes => {}
    Silent::No => {
      let Ok(said) = refused.message();

      eprintln!("console-input-binding-prompt: {said}");
      *complained = Silent::Yes;
    }
  }

  Ok(None)
}

fn reading_from(claim: Claim) -> Result<Option<Reading>, Never> {
  let told = match claim.spans(DeviceKind::Pad) {
    Ok(told) => told,
    Err(refused) => {
      let Ok(said) = refused.message();

      eprintln!("console-input-binding-prompt: {said}; a chord cannot be seen");

      Vec::new()
    }
  };
  let span = told
    .into_iter()
    .find(|(axis, _)| *axis == AbsoluteAxisCode::ABS_Z)
    .map_or(UNSAID, |(_, span)| span);

  Ok(Some(Reading {
    claim,
    span,
    held: Vec::new(),
  }))
}

fn note_press(
  reading: &mut Reading,
  said: &InputEvent,
  down: Option<String>,
) -> Result<Option<String>, Never> {
  match said {
    InputEvent::Pressed { button, direction } => pressed_down(reading, button, *direction, down),
    InputEvent::Pulled { trigger, value } => {
      let Ok(()) = reading.handle_pull(trigger, *value);

      Ok(down)
    }
    InputEvent::Trigger { .. }
    | InputEvent::Typed { .. }
    | InputEvent::Unnamed { .. }
    | InputEvent::None => Ok(down),
  }
}

fn pressed_down(
  reading: &mut Reading,
  button: &str,
  direction: Direction,
  down: Option<String>,
) -> Result<Option<String>, Never> {
  let Ok(spoken) = spoken_for(button);

  match direction {
    Direction::Down => Ok(down.or_else(|| Some(spoken.to_string()))),
    Direction::Up => {
      reading.held.retain(|held| held != spoken);

      Ok(down)
    }
  }
}

fn chord_of(reading: &mut Reading, down: Option<String>) -> Result<Option<Binding>, Never> {
  match down {
    Some(pressed) => {
      let held: Vec<&str> = reading.held.iter().map(String::as_str).collect();
      let Ok(binding) = Binding::chord(Input::Pad, &held, &pressed);

      reading.held.push(pressed);

      Ok(Some(binding))
    }
    None => Ok(None),
  }
}

enum ModifierKey {
  Yes,
  No,
}

fn modifier_key(key: Keysym) -> Result<ModifierKey, Never> {
  Ok(match key {
    Keysym::Super_L
    | Keysym::Super_R
    | Keysym::Control_L
    | Keysym::Control_R
    | Keysym::Shift_L
    | Keysym::Shift_R
    | Keysym::Alt_L
    | Keysym::Alt_R
    | Keysym::Meta_L
    | Keysym::Meta_R
    | Keysym::ISO_Level3_Shift => ModifierKey::Yes,
    _ => ModifierKey::No,
  })
}

fn shortcut(press: ShortcutPress) -> Result<Option<Binding>, Never> {
  match modifier_key(press.key) {
    Ok(ModifierKey::Yes) => Ok(None),
    Ok(ModifierKey::No) => shortcut_code(press),
  }
}

fn shortcut_code(press: ShortcutPress) -> Result<Option<Binding>, Never> {
  match u16::try_from(press.code) {
    Ok(code) => named_code(KeyCode(code), press),
    Err(_outside_evdev) => Ok(None),
  }
}

fn named_code(code: KeyCode, press: ShortcutPress) -> Result<Option<Binding>, Never> {
  let Ok(known_key) = keys::key_name(code);

  match known_key {
    Some(name) => chord_named(&name, press),
    None => Ok(None),
  }
}

fn chord_named(name: &str, press: ShortcutPress) -> Result<Option<Binding>, Never> {
  let modifiers = u64::from(press.depressed_modifiers);
  let held: Vec<&str> = keys::MODIFIERS
    .iter()
    .flat_map(|(word, _, mask, _, _)| (modifiers & mask != 0).then_some(*word))
    .collect();
  let Ok(binding) = Binding::chord(Input::Keyboard, &held, name);

  Ok(Some(binding))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Silent {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Under<'a>(&'a str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turned {
  Again,
  Over,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Patience {
  Over,
  Still,
}

fn patience(waited: Duration, effect: &Action) -> Result<Patience, Never> {
  Ok(match (waited.cmp(&PATIENCE), effect) {
    (Ordering::Greater, Action::Settling | Action::Prompting(_) | Action::Keyboard) => {
      Patience::Over
    }
    (Ordering::Greater, Action::Replied(_, _)) | (Ordering::Less | Ordering::Equal, _) => {
      Patience::Still
    }
  })
}

fn replied_long_enough(now: Instant, when: Instant, over: Duration) -> Result<Turned, Never> {
  let elapsed = now.time_since_or_zero(when);

  Ok(match elapsed.cmp(&over) {
    Ordering::Greater => Turned::Over,
    Ordering::Less | Ordering::Equal => Turned::Again,
  })
}

fn keyboard_binding(surface: &mut Surface) -> Result<Option<Binding>, Never> {
  let Ok(presses) = surface.shortcut_presses();

  Ok(presses.into_iter().find_map(|press| {
    let Ok(binding) = shortcut(press);

    binding
  }))
}

fn kept(moved: Moved) -> Result<table::Change<Moved>, Never> {
  Ok(match moved {
    Moved::Already => table::Change::Retain(moved),
    Moved::Onto | Moved::TookFrom(_) => table::Change::Save(moved),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shares {
  Yes,
  No,
}

impl From<bool> for Shares {
  fn from(shares: bool) -> Self {
    match shares {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn bare_press<'a>(bare: &mut BTreeSet<&'a str>, one: &'a Plays) -> Result<(), Never> {
  match one.binding.held.as_slice() {
    [] => {
      bare.insert(one.binding.pressed.as_str());
    }
    [_, ..] => {}
  }

  Ok(())
}

struct Card {
  effect: Action,
  since: Instant,
  part: Part,
  parts: Vec<Part>,
  complained: Silent,
  saying: String,
  hint: String,
}

impl Card {
  fn turn(
    &mut self,
    surface: &mut Surface,
    mut clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<Turned, Never> {
    let Ok(now) = monotonic_time().run(&mut clock);
    let waited = now.time_since_or_zero(self.since);

    match patience(waited, &self.effect) {
      Ok(Patience::Over) => Ok(Turned::Over),
      Ok(Patience::Still) => self.act(surface, clock, now),
    }
  }

  fn act(
    &mut self,
    surface: &mut Surface,
    clock: &impl MonotonicClock<Instant = Instant>,
    now: Instant,
  ) -> Result<Turned, Never> {
    let held = std::mem::replace(&mut self.effect, Action::Settling);

    match held {
      Action::Replied(when, over) => {
        self.effect = Action::Replied(when, over);

        replied_long_enough(now, when, over)
      }
      Action::Settling => self.settle(),
      Action::Prompting(reading) => self.prompted(reading, clock),
      Action::Keyboard => self.keyed(surface, clock),
    }
  }

  fn settle(&mut self) -> Result<Turned, Never> {
    let Ok(opened) = Reading::open(&mut self.complained);

    match opened {
      Some(reading) => {
        let Ok(waiting) = self.part.waiting();

        self.hint = waiting.to_string();
        self.effect = Action::Prompting(Box::new(reading));
      }
      None => {}
    }

    Ok(Turned::Again)
  }

  fn prompted(
    &mut self,
    mut reading: Box<Reading>,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<Turned, Never> {
    let Ok(heard) = reading.pressed();

    self.effect = Action::Prompting(reading);
    self.bound(heard, clock)
  }

  fn keyed(
    &mut self,
    surface: &mut Surface,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<Turned, Never> {
    self.effect = Action::Keyboard;
    let Ok(heard) = keyboard_binding(surface);

    self.bound(heard, clock)
  }

  fn bound(
    &mut self,
    heard: Option<Binding>,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<Turned, Never> {
    match heard {
      Some(binding) => self.apply_known(&binding, clock),
      None => Ok(Turned::Again),
    }
  }

  fn apply_known(
    &mut self,
    binding: &Binding,
    mut clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<Turned, Never> {
    let Ok(known) = known(binding);

    match known {
      Known::Yes => {
        let Ok((saying, under)) = self.moving(binding);
        let Ok(replied) = monotonic_time().run(&mut clock);
        let Ok(()) = self.set_prompt(&saying, Under(&under), replied);
      }
      Known::No => {
        let Ok(replied) = monotonic_time().run(&mut clock);
        let Ok(()) = self.set_prompt(NO_WORD, Under(""), replied);
      }
    }

    Ok(Turned::Again)
  }

  fn moving(&self, onto: &Binding) -> Result<(String, String), Never> {
    let updated = table::LocalMappings::run(table::change(|jobs| {
      let Ok(current) = Table::of(jobs);
      let Ok(every) = every(&current);
      let Ok(moved) = jobs.add(&every, &self.part.slug, onto);

      kept(moved)
    }));

    match updated {
      Ok(moved) => self.said_moved(onto, moved),
      Err(fault) => Ok((fault.to_string(), String::new())),
    }
  }

  fn said_moved(&self, onto: &Binding, moved: Moved) -> Result<(String, String), Never> {
    let Ok(said) = aloud(onto);
    let on = format!("{} is {}", self.part.does, said);

    match &moved {
      Moved::Already => Ok((format!("{on} already"), String::new())),
      Moved::Onto | Moved::TookFrom(_) => {
        let Ok(under) = self.taken_under(onto, &moved);

        Ok((on, under))
      }
    }
  }

  fn taken_under(&self, onto: &Binding, moved: &Moved) -> Result<String, Never> {
    match moved {
      Moved::TookFrom(taken) => {
        let Ok(does) = self.does_of(taken);
        let Ok(word) = self.part.on.word();

        Ok(format!("\u{201c}{does}\u{201d} now has no {word}"))
      }
      Moved::Onto => self.over(onto),
      Moved::Already => Ok(String::new()),
    }
  }

  fn over(&self, onto: &Binding) -> Result<String, Never> {
    let held: BTreeSet<&str> = onto.held.iter().map(String::as_str).collect();
    let mut still: Vec<String> = Vec::new();

    for part in &self.parts {
      let Ok(()) = self.note_shared(part, &held, &mut still);
    }

    Ok(match still.first() {
      Some(first) => format!("\u{201c}{first}\u{201d} also runs"),
      None => String::new(),
    })
  }

  fn note_shared(
    &self,
    part: &Part,
    held: &BTreeSet<&str>,
    still: &mut Vec<String>,
  ) -> Result<(), Never> {
    match part.slug.cmp(&self.part.slug) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => self.note_other(part, held, still),
    }
  }

  fn note_other(
    &self,
    part: &Part,
    held: &BTreeSet<&str>,
    still: &mut Vec<String>,
  ) -> Result<(), Never> {
    let mut bare = BTreeSet::new();

    for one in &part.plays {
      let Ok(()) = bare_press(&mut bare, one);
    }

    match Shares::from(bare.intersection(held).next().is_some()) {
      Shares::Yes => still.push(part.does.clone()),
      Shares::No => {}
    }

    Ok(())
  }

  fn does_of(&self, slug: &str) -> Result<String, Never> {
    Ok(
      self
        .parts
        .iter()
        .find(|part| part.slug == slug)
        .map_or_else(|| slug.to_string(), |part| part.does.clone()),
    )
  }

  fn set_prompt(
    &mut self,
    saying: &str,
    under: Under<'_>,
    replied: Instant,
  ) -> Result<(), Never> {
    let under_2 = under.0;

    self.saying = saying.to_string();
    self.hint = under_2.to_string();

    let over = match under_2.len() {
      0 => READ_IT,
      1.. => READ_BOTH,
    };

    self.effect = Action::Replied(replied, over);

    Ok(())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Known {
  Yes,
  No,
}

fn known(binding: &Binding) -> Result<Known, Never> {
  let said = match binding.on {
    Input::Pad => match button_name(&binding.pressed) {
      Ok(_named) => Known::Yes,
      Err(_unnamed) => Known::No,
    },
    Input::Keyboard => {
      let Ok(code) = keys::code(&binding.pressed);

      code.map_or(Known::No, |_| Known::Yes)
    }
  };

  Ok(said)
}

const JOB: &str = "JOB";

const INPUT: &str = "INPUT";

const NAMED: [&str; 2] = [JOB, INPUT];

const COMMAND: Command = Command {
  name: "console-input-binding-prompt",
  about: "capture a keyboard or controller shortcut for JOB (INPUT is pad or keyboard)",
  flags: &[REGISTER_SPECIAL_WORKSPACE],
  operands: Operands::Named(&NAMED),
};

enum Request {
  Capture(String, Input),
  RegisterSpecialWorkspace(String),
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  let read = read(&COMMAND, words);
  let line = read?;
  let Ok(workspace) = line.value(REGISTER_SPECIAL_WORKSPACE);

  match workspace {
    Some(name) => register_request(&line, name),
    None => capture_request(&line),
  }
}

fn register_request(
  line: &CommandLine<NoSubcommand>,
  name: &str,
) -> Result<Request, ValidationError> {
  let operands = line.exactly([]);
  let [] = operands?;

  Ok(Request::RegisterSpecialWorkspace(name.to_owned()))
}

fn capture_request(line: &CommandLine<NoSubcommand>) -> Result<Request, ValidationError> {
  let operands = line.exactly(NAMED);
  let [slug, input] = operands?;
  let Ok(on) = Input::from_word(input);

  match on {
    Some(on_2) => Ok(Request::Capture(slug.clone(), on_2)),
    None => refused_input(line, input),
  }
}

fn refused_input(
  line: &CommandLine<NoSubcommand>,
  input: &String,
) -> Result<Request, ValidationError> {
  let Ok(refusal) = line.refusal(Reason::InvalidValue {
    of: INPUT,
    value: input.clone(),
  });

  Err(refusal)
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  match request(&words) {
    Ok(Request::Capture(slug, on)) => {
      let Ok(returned) = open_prompt(slug, on);

      returned
    }
    Ok(Request::RegisterSpecialWorkspace(name)) => {
      let Ok(status) = register_special_workspace(&name);

      status
    }
    Err(refusal) => {
      let Ok(code) = refusal.print();

      ExitCode::from(code)
    }
  }
}

fn open_prompt(slug: String, on: Input) -> Result<ExitCode, Never> {
  let Ok(table) = table::LocalMappings::run(table::table());
  let Ok(front) = table::LocalMappings::run(table::front());
  let Ok(all) = parts(&table, &front, on);

  match all.iter().find(|part| part.slug == slug).cloned() {
    Some(part) => show_prompt(part, all),
    None => Ok({
      eprintln!("console-input-binding-prompt: this desktop does nothing called {slug}");

      ExitCode::FAILURE
    }),
  }
}

fn show_prompt(part: Part, all: Vec<Part>) -> Result<ExitCode, Never> {
  Ok(match raised(part, all) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-input-binding-prompt: {fault}");

      ExitCode::FAILURE
    }
  })
}

fn register_special_workspace(name: &str) -> Result<ExitCode, Never> {
  Ok(
    match table::LocalMappings::run(table::register_special_workspace(name)) {
      Ok(()) => ExitCode::SUCCESS,
      Err(fault) => {
        eprintln!("console-input-binding-prompt: {fault}");
        ExitCode::FAILURE
      }
    },
  )
}

const FONT: &str = "Noto Sans";
const SAYING_TALL: u32 = 22;
const HINT_TALL: u32 = 16;
const CARD_ROUND: u32 = 16;
const CARD_EDGE: u32 = 2;
const PAD: i32 = 24;
const BETWEEN: i32 = 8;
const WIDEST: u32 = 600;
const A_FRAME: Duration = Duration::from_millis(60);

fn font(tall: u32) -> Result<Font, Never> {
  Ok(Font {
    family: FONT.to_string(),
    height: tall,
  })
}

fn card_background(
  room: Size<u32>,
  [saying, hint]: [Size<u32>; 2],
  wearing: &Wearing,
) -> Result<Panel, Never> {
  let Ok(pad) = fitted::<i32, u32>(PAD);
  let Ok(between) = fitted::<i32, u32>(BETWEEN);
  let width = saying
    .width
    .max(hint.width)
    .within_limits_add(pad.within_limits_multiply(2));
  let height = saying
    .height
    .within_limits_add(between)
    .within_limits_add(hint.height)
    .within_limits_add(pad.within_limits_multiply(2));
  let Ok(card_wide) = fitted::<u32, i32>(width);
  let Ok(card_tall) = fitted::<u32, i32>(height);
  let Ok(room_wide) = fitted::<u32, i32>(room.width);
  let Ok(room_tall) = fitted::<u32, i32>(room.height);

  Ok(Panel {
    at: Point {
      x: room_wide
        .within_limits_subtract(card_wide)
        .within_limits_divide(2),
      y: room_tall
        .within_limits_subtract(card_tall)
        .within_limits_divide(2),
    },
    size: Size { width, height },
    round: Round(CARD_ROUND),
    fill: wearing.panel,
    edge: Edge::Of {
      wide: CARD_EDGE,
      color: wearing.pink,
    },
  })
}

fn render(card: &Card, room: Size<u32>, wearing: &Wearing) -> Result<Vec<Shape>, Never> {
  let Ok(saying_font) = font(SAYING_TALL);
  let Ok(hint_font) = font(HINT_TALL);
  let wide = WIDEST.min(room.width);

  let saying = console_draw_painting::measure_text(
    Run {
      said: &card.saying,
      weight: Weight::Bold,
      width: wide,
    },
    &saying_font,
  )?;
  let hint = console_draw_painting::measure_text(
    Run {
      said: &card.hint,
      weight: Weight::Plain,
      width: wide,
    },
    &hint_font,
  )?;

  let Ok(background) = card_background(room, [saying, hint], wearing);
  let Ok(card_wide) = fitted::<u32, i32>(background.size.width);
  let Point { x: at_x, y: at_y } = background.at;
  let Ok(saying_wide) = fitted::<u32, i32>(saying.width);
  let Ok(hint_wide) = fitted::<u32, i32>(hint.width);
  let Ok(saying_tall) = fitted::<u32, i32>(saying.height);
  let middle = at_x.within_limits_add(card_wide.within_limits_divide(2));

  Ok(vec![
    Shape::Panel(background),
    Shape::Text(Text {
      at: Point {
        x: middle.within_limits_subtract(saying_wide.within_limits_divide(2)),
        y: at_y.within_limits_add(PAD),
      },
      width: saying.width,
      said: card.saying.clone(),
      weight: Weight::Bold,
      font: saying_font,
      ink: wearing.text,
    }),
    Shape::Text(Text {
      at: Point {
        x: middle.within_limits_subtract(hint_wide.within_limits_divide(2)),
        y: at_y
          .within_limits_add(PAD)
          .within_limits_add(saying_tall)
          .within_limits_add(BETWEEN),
      },
      width: hint.width,
      said: card.hint.clone(),
      weight: Weight::Plain,
      font: hint_font,
      ink: wearing.soft,
    }),
  ])
}

enum Unraised {
  Palette(WearingError),
  Surface(SurfaceError),
  Endless(Endless),
}

impl std::fmt::Display for Unraised {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Palette(why) => write!(to, "could not load the palette: {why}"),
      Self::Surface(why) => write!(to, "could not display the prompt: {why}"),
      Self::Endless(why) => write!(to, "the prompt failed to finish: {why}"),
    }
  }
}

fn keyboard_for(on: Input) -> Result<Keyboard, Never> {
  Ok(match on {
    Input::Keyboard => Keyboard::Takes,
    Input::Pad => Keyboard::Declines,
  })
}

fn show_layer(surface: &mut Surface, keyboard: Keyboard) -> Result<(), Unraised> {
  surface
    .perform(Surface::show(&Wanted {
      namespace: INPUT_BINDING_PROMPT.to_string(),
      anchor: Anchor::Whole,
      size: Size {
        width: 0,
        height: 0,
      },
      margin: Margin {
        top: 0,
        right: 0,
        bottom: 0,
        left: 0,
      },
      keyboard,
      room: Room::Over,
      under: console_draw_surface::Under::None,
    }))
    .map_err(Unraised::Surface)?;

  Ok(())
}

fn prompt_surface(on: Input) -> Result<(Wearing, Surface), Unraised> {
  let wearing = LocalPalette::run(worn()).map_err(Unraised::Palette)?;
  let mut surface = Surface::run(Surface::connect()).map_err(Unraised::Surface)?;
  let Ok(keyboard) = keyboard_for(on);
  let shown = show_layer(&mut surface, keyboard);

  let () = shown?;

  Ok((wearing, surface))
}

fn raised(part: Part, parts: Vec<Part>) -> Result<(), Unraised> {
  let Ok(asked) = question(&part);
  let on = part.on;
  let prepared = prompt_surface(on);
  let (wearing, mut surface) = prepared?;
  let mut clock = &SystemMonotonicClock;
  let Ok(since) = monotonic_time().run(&mut clock);
  let mut card = Card {
    effect: Action::Settling,
    since,
    part,
    parts,
    complained: Silent::No,
    saying: asked,
    hint: "\u{2026}".to_string(),
  };

  let Ok(()) = arm_keyboard(&mut card, &mut surface, &mut clock);

  finish_prompt(card, surface, &wearing, clock)
}

fn arm_keyboard(
  card: &mut Card,
  surface: &mut Surface,
  clock: &mut &SystemMonotonicClock,
) -> Result<(), Never> {
  match card.part.on {
    Input::Pad => Ok(()),
    Input::Keyboard => capture_keys(card, surface, clock),
  }
}

fn capture_keys(
  card: &mut Card,
  surface: &mut Surface,
  clock: &mut &SystemMonotonicClock,
) -> Result<(), Never> {
  match surface.perform(Surface::capture_shortcuts()) {
    Ok(()) => {
      let Ok(waiting) = card.part.waiting();

      card.effect = Action::Keyboard;
      card.hint = waiting.to_string();
    }
    Err(fault) => {
      eprintln!("console-input-binding-prompt: {fault}");
      let Ok(replied) = monotonic_time().run(clock);
      let Ok(()) = card.set_prompt(
        "Keyboard shortcut capture is unavailable",
        Under(""),
        replied,
      );
    }
  }

  Ok(())
}

fn finish_prompt(
  card: Card,
  surface: Surface,
  wearing: &Wearing,
  clock: &SystemMonotonicClock,
) -> Result<(), Unraised> {
  let shown = console_core_iteration::iterate(
    (card, Rendered::default(), surface),
    |(card_2, drew, displayed)| framed(card_2, drew, displayed, wearing, clock),
  )
  .map_err(Unraised::Endless)?;

  shown.map_err(Unraised::Surface)
}

type Frame = Step<(Card, Rendered, Surface), Result<(), SurfaceError>>;

fn framed(
  mut card: Card,
  drew: Rendered,
  mut surface: Surface,
  wearing: &Wearing,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<Frame, Never> {
  let Ok(turned) = card.turn(&mut surface, clock);

  match turned {
    Turned::Over => Ok(Step::Halt(Ok(()))),
    Turned::Again => frame_again(card, drew, surface, wearing),
  }
}

fn frame_again(
  card: Card,
  mut drew: Rendered,
  mut surface: Surface,
  wearing: &Wearing,
) -> Result<Frame, Never> {
  match draw_current(&card, &mut drew, &mut surface, wearing) {
    Ok(()) => waited(card, drew, surface),
    Err(fault) => Ok(Step::Halt(Err(fault))),
  }
}

fn waited(card: Card, drew: Rendered, mut surface: Surface) -> Result<Frame, Never> {
  Ok(match surface.perform(Surface::wait(&[], Some(A_FRAME))) {
    Ok(()) => Step::Again((card, drew, surface)),
    Err(fault) => Step::Halt(Err(fault)),
  })
}

fn draw_current(
  card: &Card,
  drew: &mut Rendered,
  surface: &mut Surface,
  wearing: &Wearing,
) -> Result<(), SurfaceError> {
  let Ok(size) = surface.logical();
  let logical = match size {
    Some(logical) => logical,
    None => return Ok(()),
  };
  let Ok(shapes) = render(card, logical, wearing);
  let Ok(wanted) = drew.wanted(shapes);

  match wanted {
    Some(frame) => {
      let Ok(()) = surface.resize(logical);
      let Ok(paint) = painter(logical, frame, "console-input-binding-prompt");

      surface.perform(Surface::redraw(paint))
    }
    None => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_shortcut_uses_the_physical_key_and_the_seats_held_modifiers() -> Result<(), Never> {
    let recorded = shortcut(ShortcutPress {
      code: u32::from(KeyCode::KEY_I.0),
      key: Keysym::Greek_iota,
      depressed_modifiers: 64 | 4,
    })?;
    let expected = Binding::chord(Input::Keyboard, &["super", "ctrl"], "i")?;

    assert_eq!(recorded, Some(expected));
    Ok(())
  }

  #[test]
  fn caps_lock_remapped_to_super_waits_for_the_rest_of_the_shortcut() -> Result<(), Never> {
    let modifier = shortcut(ShortcutPress {
      code: u32::from(KeyCode::KEY_CAPSLOCK.0),
      key: Keysym::Super_L,
      depressed_modifiers: 0,
    })?;
    let key = shortcut(ShortcutPress {
      code: u32::from(KeyCode::KEY_CAPSLOCK.0),
      key: Keysym::Caps_Lock,
      depressed_modifiers: 0,
    })?;
    let expected = Binding::chord(Input::Keyboard, &[], "capslock")?;

    assert_eq!(modifier, None);
    assert_eq!(key, Some(expected));
    Ok(())
  }
}
