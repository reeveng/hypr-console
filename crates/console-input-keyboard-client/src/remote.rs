//! What another program asks of this keyboard from outside it.  Two programs,
//! one line each, and the whole of the difference between them is which word.
//! They are here rather than in the keyboard's own binary because the keyboard
//! may not be running when someone asks -- and if it is not, saying so is the
//! answer.  **Why the keyboard is asked at all, rather than told.** The
//! keyboard owns the answer to "is it up", because it is the thing that is up.
//! An earlier version of `keyboard-toggle` kept that in a file and guessed
//! wrong every other press, which is the ownerless variable the `programs.md`
//! note in Orbit is about, arriving by a small road.  **Why a toggle and a
//! show, and not one with a flag.** A toggle is the wrong shape for a program
//! asking on someone's behalf: the browser's search card opening while the
//! keyboard happened to be up would have put it away, which is a card asking
//! for a keyboard and taking one instead. So the half that only ever shows is
//! its own program, and the `browser.md` note in Orbit is where that was
//! settled.  **Why a socket and not a signal.** It was `pkill -RTMIN` and
//! `pkill -USR2`, wvkbd's way, and every part of that was a way to reach
//! nothing. `pkill -x` compares against the kernel's `comm`, which is fifteen
//! characters, and `console-keyboard` is sixteen, so it matched nothing,
//! silently; `-f` over the path fixed that and then matched nothing in the
//! nested desktop, whose keyboard runs from a staged tree; and a signal carries
//! no word, so which of three things was asked was which of three signals,
//! blocked and read off a `signalfd` the keyboard had to hold. A socket is
//! found by where it is rather than by walking every process for a name, says
//! the word itself, and a send with nobody bound at the far end fails out loud.
//! It is named for the screen as well as the session, the way
//! `console_panel_user_interface::picker` names its locks, because the nested desktop shares
//! this session's runtime directory and has a keyboard of its own.

use std::io::ErrorKind;
use std::path::PathBuf;

use console_core_never::Never;
use console_core_state_machine::portable;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_device_default_applications::keyboard::{Automatic, LocalDefaults, Store};
use console_operating_system::program_runtime::{Clock, Interpreter};
use console_program_contract::{Effect, Event, Exit};

use console_input_alphabets::keyboard_socket::{
  self, Connection, Delivery, LocalKeyboardSocket, RELOAD_LAYOUTS, TOGGLE,
};

pub use console_device_default_applications::keyboard::AutomaticAction;
pub use keyboard_socket::socket;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
  Toggle,
  Show,
  Hide,
  ReloadLayouts,
}

impl EffectDependencies for Command {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Toggle | Self::Show | Self::Hide | Self::ReloadLayouts => &[Service::Input],
    })
  }
}

pub const EVERY: [Command; 4] = [
  Command::Toggle,
  Command::Show,
  Command::Hide,
  Command::ReloadLayouts,
];

impl Command {
  pub fn word(self) -> Result<&'static str, Never> {
    Ok(match self {
      Command::Toggle => TOGGLE,
      Command::Show => "show",
      Command::Hide => "hide",
      Command::ReloadLayouts => RELOAD_LAYOUTS,
    })
  }

  pub fn read(word: &str) -> Result<Option<Command>, Never> {
    keyboard_socket::decode(word, &EVERY, Self::word)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
  Received,
  Sessionless,
  Failed { at: PathBuf, why: ErrorKind },
}

pub trait Keyboard {
  type Socket: Connection;
  type Settings: Store;

  fn socket(&mut self) -> &mut Self::Socket;

  fn settings(&mut self) -> &mut Self::Settings;
}

pub struct LocalKeyboard {
  socket: LocalKeyboardSocket,
  settings: LocalDefaults,
}

impl Default for LocalKeyboard {
  fn default() -> Self {
    Self {
      socket: LocalKeyboardSocket::default(),
      settings: LocalDefaults,
    }
  }
}

impl LocalKeyboard {
  pub fn run<Value, Failure>(
    effect: impl portable::Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    portable::Effect::run(effect.provide_with(Self::acquire()), &mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl portable::Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Keyboard for LocalKeyboard {
  type Socket = LocalKeyboardSocket;
  type Settings = LocalDefaults;

  fn socket(&mut self) -> &mut Self::Socket {
    &mut self.socket
  }

  fn settings(&mut self) -> &mut Self::Settings {
    &mut self.settings
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn automatic<KeyboardService: Keyboard>(
  action: AutomaticAction,
) -> impl portable::Effect<Option<Answer>, Never, KeyboardService> {
  move |keyboard: &mut KeyboardService| {
    let Ok(setting) = portable::Effect::run(action.setting(), keyboard.settings());
    let Ok(command) = automatic_command(action, setting);

    match command {
      Some(asked) => portable::Effect::run(send(asked), keyboard.socket()).map(Some),
      None => Ok(None),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn apply_automatic<KeyboardService: Keyboard>(
  action: AutomaticAction,
) -> impl portable::Effect<(), Never, KeyboardService> {
  move |keyboard: &mut KeyboardService| {
    let Ok(answer) = portable::Effect::run(automatic(action), keyboard);

    match answer {
      Some(Answer::Received | Answer::Sessionless) | None => {}
      Some(Answer::Failed { at, why }) => {
        let word = match action {
          AutomaticAction::Open => "open",
          AutomaticAction::Close => "close",
        };
        console_core_logging::warn!(
          "could not {word} the on-screen keyboard at {}: {why}",
          at.display()
        );
      }
    }

    Ok(())
  }
}

fn automatic_command(
  action: AutomaticAction,
  setting: Automatic,
) -> Result<Option<Command>, Never> {
  Ok(match (action, setting) {
    (AutomaticAction::Open, Automatic::On) => Some(Command::Show),
    (AutomaticAction::Close, Automatic::On) => Some(Command::Hide),
    (AutomaticAction::Open | AutomaticAction::Close, Automatic::Off) => None,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn send<SocketService: Connection>(
  asked: Command,
) -> impl portable::Effect<Answer, Never, SocketService> {
  move |connection: &mut SocketService| {
    let Ok(configured) = portable::Effect::run(socket(), connection.locations());

    let at = match configured {
      Some(path) => path,
      None => return Ok(Answer::Sessionless),
    };
    let Ok(word) = asked.word();

    Ok(match connection.send(&at, word, Delivery::Blocking) {
      Ok(()) => Answer::Received,
      Err(fault) => Answer::Failed {
        at,
        why: fault.kind(),
      },
    })
  }
}

pub struct Sending;

impl Interpreter for Sending {
  type Event = Answer;
  type Effect = Command;
  type Error = Never;

  fn interpret(&mut self, asked: &Command, _clock: &Clock) -> Result<Vec<Event<Answer>>, Never> {
    let Ok(answer) = LocalKeyboardSocket::run(send(*asked));

    Ok(vec![Event::Custom(answer)])
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
  Pending(Command),
  Sent(Command),
}

pub struct Toggle;

pub struct Show;

#[doc = "Owner = the keyboard client owns one pending command"]
#[doc = "Lifetime = 1 turn per request or answer"]
#[doc = "Cost = 1 command per invocation"]
#[doc = "Failure = stop with the socket failure"]
#[doc = "Recovery = start a new invocation to retry"]
#[doc = "Late events = ignore answers before sending and repeated opens"]
#[doc = "Authorize Initialize by runtime -> none"]
#[doc = "Authorize Chosen by runtime -> none"]
#[doc = "Authorize Custom by keyboard transport -> Stop"]
#[doc = "Authorize Modified by runtime -> none"]
#[doc = "Authorize Opened by runtime -> Custom"]
#[doc = "Authorize Replied by runtime -> none"]
#[doc = "Authorize Stopping by runtime -> none"]
#[doc = "Authorize Tick by runtime -> none"]
#[doc = "Authorize Written by runtime -> none"]
#[doc = "Forbid Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stream, Subscribe, Unsubscribe, Write"]
impl SingleEffectMachine for Toggle {
  type Input = ();
  type State = Request;
  type Request = Event<Answer>;
  type Effect = Effect<Command>;

  fn initialize(
    _: &(),
    _: Option<Request>,
  ) -> Result<SingleTransition<Request, Effect<Command>>, Never> {
    Ok(SingleTransition {
      state: Request::Pending(Command::Toggle),
      effect: None,
    })
  }

  fn handle(
    state: Request,
    event: Event<Answer>,
  ) -> Result<SingleTransition<Request, Effect<Command>>, Never> {
    state.step(event)
  }
}

#[doc = "Owner = the keyboard client owns one pending command"]
#[doc = "Lifetime = 1 turn per request or answer"]
#[doc = "Cost = 1 command per invocation"]
#[doc = "Failure = stop with the socket failure"]
#[doc = "Recovery = start a new invocation to retry"]
#[doc = "Late events = ignore answers before sending and repeated opens"]
#[doc = "Authorize Initialize by runtime -> none"]
#[doc = "Authorize Chosen by runtime -> none"]
#[doc = "Authorize Custom by keyboard transport -> Stop"]
#[doc = "Authorize Modified by runtime -> none"]
#[doc = "Authorize Opened by runtime -> Custom"]
#[doc = "Authorize Replied by runtime -> none"]
#[doc = "Authorize Stopping by runtime -> none"]
#[doc = "Authorize Tick by runtime -> none"]
#[doc = "Authorize Written by runtime -> none"]
#[doc = "Forbid Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stream, Subscribe, Unsubscribe, Write"]
impl SingleEffectMachine for Show {
  type Input = ();
  type State = Request;
  type Request = Event<Answer>;
  type Effect = Effect<Command>;

  fn initialize(
    _: &(),
    _: Option<Request>,
  ) -> Result<SingleTransition<Request, Effect<Command>>, Never> {
    Ok(SingleTransition {
      state: Request::Pending(Command::Show),
      effect: None,
    })
  }

  fn handle(
    state: Request,
    event: Event<Answer>,
  ) -> Result<SingleTransition<Request, Effect<Command>>, Never> {
    state.step(event)
  }
}

impl Request {
  fn step(self, event: Event<Answer>) -> Result<SingleTransition<Self, Effect<Command>>, Never> {
    let (state, effect) = match (self, event) {
      (Self::Pending(asked), Event::Opened) => (Self::Sent(asked), Some(Effect::Custom(asked))),
      (Self::Sent(_), Event::Custom(answer)) => {
        let Ok(exit) = answered(answer);
        (self, Some(Effect::Stop(exit)))
      }
      (Self::Pending(_) | Self::Sent(_), _) => (self, None),
    };

    Ok(SingleTransition { state, effect })
  }
}

fn answered(answer: Answer) -> Result<Exit, Never> {
  Ok(match answer {
    Answer::Received => Exit::Success,
    Answer::Sessionless => Exit::Failure(
      "XDG_RUNTIME_DIR: nothing says where a keyboard would be listening".to_string(),
    ),
    Answer::Failed { at, why } => Exit::Failure(format!(
      "nothing is listening at {} ({why}), so there is no keyboard to ask",
      at.display()
    )),
  })
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use console_core_state_machine::{Queued, run};
  use console_input_alphabets::keyboard_socket::{NAME, filename};

  use super::*;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn an_automatic_command_requires_its_preference_to_be_on() {
    for (action, command) in [
      (AutomaticAction::Open, Command::Show),
      (AutomaticAction::Close, Command::Hide),
    ] {
      assert_eq!(automatic_command(action, Automatic::Off), Ok(None));
      assert_eq!(automatic_command(action, Automatic::On), Ok(Some(command)));
    }
  }

  #[test]
  fn an_early_answer_and_repeated_open_do_not_send_a_second_command() {
    let Ok(initial) = Toggle::initialize(&(), None);
    assert_eq!(initial.effect, None);
    let Ok(early) = Toggle::handle(initial.state, Event::Custom(Answer::Received));
    assert_eq!(early.effect, None);
    let Ok(opened) = Toggle::handle(early.state, Event::Opened);
    assert_eq!(opened.effect, Some(Effect::Custom(Command::Toggle)));
    let Ok(repeated) = Toggle::handle(opened.state, Event::Opened);
    assert_eq!(repeated.state, Request::Sent(Command::Toggle));
    assert_eq!(repeated.effect, None);
  }

  #[test]
  fn the_button_asks_the_keyboard_to_change_its_mind_and_says_no_more() {
    let Ok(trace) = run::<Queued<Toggle>>(&(), &[Event::Opened, Event::Custom(Answer::Received)]);

    assert_eq!(
      trace.on(0),
      Ok(Some([Effect::Custom(Command::Toggle)].as_slice()))
    );
    assert_eq!(
      trace.on(1),
      Ok(Some([Effect::Stop(Exit::Success)].as_slice()))
    );
  }

  #[test]
  fn asking_on_someones_behalf_only_ever_shows() {
    let Ok(trace) = run::<Queued<Show>>(&(), &[Event::Opened]);

    assert_eq!(
      trace.on(0),
      Ok(Some([Effect::Custom(Command::Show)].as_slice()))
    );
  }

  #[test]
  fn a_keyboard_that_is_not_running_is_said_out_loud_rather_than_shrugged_at() {
    let at = Path::new("/run/user/1000/console/console-keyboard-wayland-1.sock").to_path_buf();
    let unheard = Answer::Failed {
      at: at.clone(),
      why: ErrorKind::ConnectionRefused,
    };
    let Ok(trace) = run::<Queued<Toggle>>(&(), &[Event::Opened, Event::Custom(unheard)]);

    assert_eq!(
      trace.on(1),
      Ok(Some(
        [Effect::Stop(Exit::Failure(format!(
          "nothing is listening at {} ({}), so there is no keyboard to ask",
          at.display(),
          ErrorKind::ConnectionRefused
        )))]
        .as_slice()
      ))
    );
  }

  #[test]
  fn every_word_asked_is_a_word_the_keyboard_reads_back() {
    for asked in EVERY {
      let Ok(word) = asked.word();

      assert_eq!(Command::read(word), Ok(Some(asked)));
    }
  }

  #[test]
  fn a_command_occupies_exactly_one_trimmed_socket_line() {
    assert_eq!(Command::read(" show\r\n"), Ok(Some(Command::Show)));
    assert_eq!(Command::read("show\nhide"), Ok(None));
    let ambiguous = [Command::Show, Command::Show];
    assert_eq!(
      keyboard_socket::decode("show", &ambiguous, Command::word),
      Ok(None)
    );
  }

  #[test]
  fn a_keyboard_on_another_screen_is_asked_at_another_socket() {
    assert_ne!(filename("wayland-1"), filename("wayland-2"));
    assert_eq!(filename(""), Ok(format!("{NAME}.sock")));
    assert_eq!(filename("wayland-1"), Ok(format!("{NAME}-wayland-1.sock")));
  }

  #[test]
  fn a_display_path_stays_in_one_socket_component() -> Result<(), Failure> {
    let Ok(named) = filename("/run/nested/wayland-1");

    assert_eq!(Path::new(&named).components().count(), 1);
    assert_ne!(
      Ok(named),
      filename("%2Frun%2Fnested%2Fwayland-1"),
      "escaped separators must stay distinct from a literal display name"
    );

    Ok(())
  }

  #[test]
  fn a_word_sent_is_a_word_heard_at_the_socket() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("keyboard-remote"),
    )?;
    let here = folder.join("keyboard.sock");
    let hearing = console_operating_system::unix_datagram::LocalDatagrams::run(
      console_operating_system::unix_datagram::bind(here.as_ref()),
    )?;
    let Ok(word) = Command::Show.word();

    LocalKeyboardSocket::default().send(&here, word, Delivery::Blocking)?;

    let word_2 = heard_word(&hearing)?;

    assert_eq!(Command::read(&word_2), Ok(Some(Command::Show)));

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&here),
    )?;

    Ok(())
  }

  fn heard_word(hearing: &std::os::unix::net::UnixDatagram) -> Result<String, Failure> {
    let mut heard = [0_u8; 16];
    let said = hearing.recv(&mut heard).map(|got| heard.get(..got))?;
    let said_2 = said.ok_or("the socket said it heard more than it was handed")?;
    let word_2 = std::str::from_utf8(said_2)?;

    Ok(word_2.to_string())
  }
}
