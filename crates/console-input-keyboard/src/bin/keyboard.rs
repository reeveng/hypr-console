//! The on-screen keyboard.
//!
//! Started once with the session and kept for it. Most of that time there is
//! nothing of it on the screen: `--hidden` starts it away, and the controller
//! shows and hides it with a word down a socket, because a keyboard that was started and
//! stopped would pay for a compositor connection, ten composed keymaps and a
//! font every time someone wanted to type a word.
//!
//!     console-keyboard --landscape-layers landscape,thai,landscapespecial
//!
//! The unit runs this, and `keyboard-toggle` sends the word. It reads the
//! palette on the way in rather than being handed it: there was a second
//! program that did the reading and exec'd this one, from when this one was C
//! and could not be given a Rust crate to ask. Both ends are Rust in one crate
//! now, and the indirection cost more than it carried -- a unit that names a
//! program that starts the program that matters is a unit `named_by` cannot see
//! through, so a new keyboard could be installed and the old one go on running.
//!
//! The palette it reads is the one its own tree spends, not the one at `/`.
//! There is a second tree: the nested desktop stages the whole of this desktop
//! under a directory of its own and runs it there, and a keyboard that joined
//! the palette onto `/` found the machine's own `/usr/local`, read nothing,
//! kept the colors in `configuration::Scheme::default` and drew a keyboard in green
//! and red that no check could believe. `the palette host adapter` is
//! where that is decided, and on the device the two answers are one file.
//!
//! The loop is a `State` and its methods rather than one `while` body: what a
//! turn touches is a dozen things that change together, and written as locals
//! they nested five deep. `once_around` is the turn -- draw what changed, wait,
//! act on what woke it -- and the wait is the only place this program blocks.
//! An error out of that wait ends the run rather than being printed and gone
//! round again: what arrives there is the connection dying, and the next turn
//! would not block, so the keyboard would spin and say so forever.
//!
//! Settings and `language-switch` wake this loop when the layout changes.
//! The chosen alphabet and the list of available layers are read together on
//! that wake, before handling any other input.
//!
//! A key held down -- under a thumb, or selected with A, B or the menu button
//! held -- types again for as long as it is held, and `key_repeat` says when.
//! The wait carries the next repeat as its timeout, so a hold wakes the loop
//! and nothing else has to. A turn reads the presses before it asks for the
//! repeat, so a thumb that came up in the same wake a repeat fell due in stops
//! it rather than typing one more.

use console_core_arguments::{Flag, Operands, Presence, Takes};
use console_core_atomic_writes::filesystem;
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_highlight::Activation;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_operating_system_linux::{run_shared, unix_datagram};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixDatagram;
use std::process::ExitCode;

use console_core_time::{Effect, MonotonicClock};
use console_input_alphabets::Orientation;
use console_input_focus::{Received, Spans};
use console_input_keyboard::configuration::{self, Configuration};
use console_input_keyboard::drawing::Surface;
use console_input_keyboard::gamepad::{self, Change, Element, KeyboardCommand};
use console_input_keyboard::key_repeat::{KeyRepeat, Press, RepeatMode, TYPING};
use console_input_keyboard::layout::{
  Drops, Kind, LayoutKind, find_layout, key, layout_keys, modifiers, of, toward, under,
};
use console_input_keyboard::paint;
use console_input_keyboard::remote::{self, Command};
use console_input_keyboard::surface::{
  Closed, PointerEvent, Retention, Screen, Showing, SurfaceError, Visibility,
};
use console_input_keyboard::typing::{self, After, Typist};
use console_response_times::{Wait, Waiting};
use console_screen::Shape;
use console_wayland::scale::Scale;
use std::time::Instant;

use host::{Controller, LocalHost, Services};

#[path = "keyboard/host.rs"]
mod host;

#[path = "keyboard/preparing.rs"]
mod preparing;

const NOWHERE: (i32, i32) = (0, 0);

const REMOTE_COMMANDS_PER_TURN: u16 = 64;

const LIST_LAYERS: Flag = Flag {
  spelling: "--list-layers",
  takes: Takes::None,
  about: "the layers this keyboard can show, one to a line",
};

const LANDSCAPE_LAYERS: Flag = Flag {
  spelling: "--landscape-layers",
  takes: Takes::Value("LAYERS"),
  about: "the layers to walk while the screen is wider than it is tall, separated by commas",
};

const ON_THE_SCREEN: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-keyboard",
  about: "the keyboard on the screen, started away and shown by keyboard-toggle",
  flags: &[LIST_LAYERS, LANDSCAPE_LAYERS],
  operands: Operands::None,
};

fn shape_of(screen: Option<console_screen::Screen>) -> Result<Shape, Never> {
  match screen {
    Some(screen_2) => screen_2.shape(),
    None => Ok(Shape::Wider),
  }
}

fn main() -> ExitCode {
  let mut services = LocalHost::default();
  let Ok(waiting) = Waiting::on(Wait {
    who: "keyboard",
    what: "starting",
  })
  .run(services.timing());
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = launch(&words, waiting).run(&mut services);

  code
}

#[must_use = "this effect does nothing until it is run"]
fn launch<Dependency: Services>(
  words: &[String],
  waiting: Waiting,
) -> impl Effect<ExitCode, Never, Dependency> {
  move |services: &mut Dependency| launch_with(words, waiting, services)
}

fn launch_with(
  words: &[String],
  mut waiting: Waiting,
  services: &mut impl Services,
) -> Result<ExitCode, Never> {
  let line = match console_core_arguments::read(&ON_THE_SCREEN, words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return Ok(ExitCode::from(code));
    }
  };
  let Ok(listing) = line.presence(LIST_LAYERS);

  match listing {
    Presence::Present => {
      for which in LayoutKind::ALL {
        let Ok(of) = of(which);

        println!("{}", of.name);
      }

      return Ok(ExitCode::SUCCESS);
    }
    Presence::Absent => {}
  }

  let Ok(landscape) = line.value(LANDSCAPE_LAYERS);
  let passed: Vec<String> = landscape
    .into_iter()
    .flat_map(|layers| [LANDSCAPE_LAYERS.spelling.to_string(), layers.to_string()])
    .collect();
  let Ok(flags) = dressed(&passed, services);

  let Ok(()) = waiting.mark("palette").run(services.timing());

  let configuration = match configuration::from_environment(&flags).run(services.places()) {
    Ok(configuration) => configuration,
    Err(why) => {
      eprintln!("console-keyboard: {why:?}");
      return Ok(ExitCode::FAILURE);
    }
  };

  let Ok(()) = waiting.mark("asked").run(services.timing());

  Ok(match run(&configuration, waiting).run(services) {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      eprintln!("console-keyboard: {why}");
      ExitCode::FAILURE
    }
  })
}

fn dressed(passed: &[String], services: &mut impl Services) -> Result<Vec<String>, Never> {
  let palette = match services.palette() {
    Ok(palette) => palette,
    Err(why) => {
      eprintln!("console-keyboard: {why}");
      std::collections::BTreeMap::new()
    }
  };
  let Ok(missing) = console_input_keyboard::palette::missing_colors(&palette);

  match missing.len() {
    0 => {}
    1.. => {
      eprintln!(
        "console-keyboard: the palette has no {}, so the keyboard keeps its own color \
                 for those",
        missing.join(", ")
      );
    }
  }

  console_input_keyboard::palette::arguments(&palette, passed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
  Controller(Element),
  Touch,
}

enum FocusSelection {
  Absent,
  Selected,
}

enum OpeningVisibility {
  Hidden,
  Visible,
}

impl From<bool> for OpeningVisibility {
  fn from(hidden: bool) -> Self {
    match hidden {
      true => Self::Hidden,
      false => Self::Visible,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repeat {
  Command(KeyboardCommand),
  Key(u32),
}

struct State<'a, Dependency: Services> {
  screen: Screen,
  told: UnixDatagram,
  configuration: &'a Configuration,
  height: u32,
  typist: Typist<Dependency::Clock, Dependency::Memory>,
  repeat: KeyRepeat<Input, Repeat>,
  pressed: Option<u32>,
  shown: Option<KeyboardState>,
  kept: Option<KeyboardState>,
  preparing: preparing::Opening,
  showing: Option<Waiting>,
  reading: Option<Reading<Dependency::Pad>>,
  complained: Logged,
  worn: LayoutKind,
  selected: Option<u32>,
  standing: Shape,
}

impl<Dependency: Services> State<'_, Dependency> {
  fn while_open(&mut self, services: &mut Dependency) -> Result<(), Unopened> {
    let ended = console_core_iteration::iterate((self, services), |(state, host)| {
      Ok(
        match Equality::from(state.screen.closed() == Ok(Closed::No)) {
          Equality::Equal => match state.once_around(host) {
            Ok(()) => Step::Again((state, host)),
            Err(fault) => Step::Halt(Err(fault)),
          },
          Equality::Unequal => Step::Halt(Ok(())),
        },
      )
    });

    match ended {
      Ok(ended_2) => ended_2,
      Err(_endless) => Ok(()),
    }
  }

  fn once_around(&mut self, services: &mut Dependency) -> Result<(), Unopened> {
    let Ok(showing_now) = self.screen.visibility();

    self.drawing(showing_now, services)?;
    let Ok(configured) = self.screen.size();

    match (showing_now, configured) {
      (Showing::Yes, Some(_)) | (Showing::No, _) => {
        let Ok(()) = sync_reading(
          showing_now,
          &mut self.reading,
          &mut self.complained,
          services,
        );
      }
      (Showing::Yes, None) => {}
    }

    let events = self.waiting_on(services.timing())?;
    let Ok(now) = services.timing().now();

    self.handle_commands(events, services)?;

    let Ok(()) = self.wants(now, services);
    let Ok(()) = self.pointer_events(now, services);
    let Ok(()) = self.repeats(now, services);

    self.screen.perform(Screen::send_keys())?;

    match Equality::from(self.typist.last_alphabet == self.worn) {
      Equality::Equal => {}
      Equality::Unequal => {
        self.worn = self.typist.last_alphabet;
        let Ok(()) = keeps_its_own(self.worn, services);
      }
    }

    Ok(())
  }

  fn reload_layouts(&mut self, services: &mut Dependency) -> Result<(), Never> {
    let Ok((asked, _height)) = orientation(self.configuration, self.standing, services);
    let Ok(walk) = layout_walk(&asked);
    let Ok(wanted) = left_on(self.standing, services);
    let Ok(()) = self.typist.reload_layouts(walk, wanted);

    self.worn = self.typist.last_alphabet;
    let Ok(()) = self.repeat.stop();
    self.selected = None;
    self.pressed = None;
    self.shown = None;
    self.kept = None;
    self.preparing = preparing::Opening::None;
    let Ok(()) = self.screen.forget_kept();

    Ok(())
  }

  fn drawing(
    &mut self,
    showing_now: Showing,
    services: &mut Dependency,
  ) -> Result<(), SurfaceError> {
    let Ok(configured) = self.screen.size();
    let size = match (showing_now, configured) {
      (Showing::Yes, Some(available)) => available,
      (Showing::No, _) | (Showing::Yes, None) => return Ok(()),
    };
    let Ok(scale) = self.screen.scale();
    let Ok(language) = self.typist.next_language();
    let frame = KeyboardState {
      showing: self.typist.showing,
      held: self.typist.held,
      pressed: self.pressed,
      selected: self.selected,
      size,
      scale,
      language,
    };

    let Ok(plan) = frame.plan(self.shown, self.kept);
    let (drawn, reused) = match plan {
      DrawPlan::Current => return Ok(()),
      DrawPlan::Recall => self.recall(frame)?,
      DrawPlan::Paint(keep) => self.paint_or_prepare(frame, keep)?,
    };

    match drawn {
      Visibility::Yes => self.shown = Some(frame),
      Visibility::NotYet => return Ok(()),
    }

    match self.showing.take() {
      Some(mut waiting) => {
        match reused {
          Reused::Yes => {
            let Ok(()) = waiting.counted("prepared_frame", 1);
          }
          Reused::No => {}
        }

        let Ok(()) = waiting.mark("drawn").run(services.timing());
        let Ok(()) = waiting.finish().run(services.timing());
      }
      None => {}
    }

    Ok(())
  }

  fn recall(&mut self, frame: KeyboardState) -> Result<(Visibility, Reused), SurfaceError> {
    let reused = self.screen.perform(Screen::draw_kept())?;

    match reused {
      Visibility::Yes => Ok((Visibility::Yes, Reused::Yes)),
      Visibility::NotYet => {
        let drawn = self.paint_frame(frame, Retention::Resting)?;

        Ok((drawn, Reused::No))
      }
    }
  }

  fn paint_or_prepare(
    &mut self,
    frame: KeyboardState,
    keep: Retention,
  ) -> Result<(Visibility, Reused), SurfaceError> {
    let Ok(warmed) = self.preparing.take(frame);

    match warmed {
      Some(prepared) => {
        let drawn = self
          .screen
          .perform(Screen::draw_prepared(prepared.pixels))?;
        let Ok(()) = prepared.fonts.use_on_draw_thread();

        match drawn {
          Visibility::Yes => {
            self.kept = Some(frame);

            return Ok((Visibility::Yes, Reused::Yes));
          }
          Visibility::NotYet => {}
        }
      }
      None => {}
    }

    let drawn = self.paint_frame(frame, keep)?;

    Ok((drawn, Reused::No))
  }

  fn paint_frame(
    &mut self,
    frame: KeyboardState,
    keep: Retention,
  ) -> Result<Visibility, SurfaceError> {
    let configuration = self.configuration;
    let drawn = self
      .screen
      .perform(Screen::draw(keep, |pixels, wide, tall| {
        let Ok(()) = frame.paint(
          configuration,
          pixels,
          Size {
            width: wide,
            height: tall,
          },
        );
      }))?;

    match (&drawn, keep) {
      (Visibility::Yes, Retention::Resting) => self.kept = Some(frame),
      (Visibility::NotYet, _) | (Visibility::Yes, Retention::Transient) => {}
    }

    Ok(drawn)
  }

  fn waiting_on(
    &mut self,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<u32, SurfaceError> {
    let Ok(now) = clock.now();
    let mut watching: Vec<BorrowedFd<'_>> = vec![self.told.as_fd()];

    match self.reading.as_ref() {
      Some(reading) => {
        let Ok(fds) = reading.claim.descriptors();

        watching.extend(fds);
      }
      None => {}
    }

    let Ok(until) = self.repeat.until(now);

    self.screen.perform(Screen::wait_with(&watching, until))
  }

  fn handle_commands(&mut self, events: u32, services: &mut Dependency) -> Result<(), Unopened> {
    match events & 1 {
      0 => {}
      _ => {
        let heard = receive_commands(&self.told).map_err(Unopened::Commands)?;

        for asked in heard {
          let Ok(showing_now) = self.screen.visibility();

          match (asked, showing_now) {
            (Command::Show, Showing::No) | (Command::Toggle, Showing::No) => {
              self.onto_the_screen(services)?
            }
            (Command::Show, Showing::Yes) | (Command::Hide, Showing::No) => {}
            (Command::Hide, Showing::Yes) | (Command::Toggle, Showing::Yes) => {
              let Ok(()) = self.away();
            }
            (Command::ReloadLayouts, _) => {
              let Ok(()) = self.reload_layouts(services);
            }
          }
        }
      }
    }

    Ok(())
  }

  fn wants(&mut self, now: Instant, services: &mut Dependency) -> Result<(), Never> {
    let mut changes: Vec<Change> = Vec::new();
    let mut unplugged: Vec<console_input_focus::DeviceKind> = Vec::new();

    match self.reading.as_mut() {
      Some(at_hand) => {
        let Ok(heard) = at_hand.claim.receive();
        let Ok(changed) = from_controller(&heard, &at_hand.spans);

        changes.extend(changed);
        unplugged.extend(heard.unplugged);
      }
      None => {}
    }

    for change in changes {
      let Ok(()) = self.changed(change, now, services);
    }

    match unplugged.len() {
      0 => {}
      1.. => {
        eprintln!("console-keyboard: the controller is missing; taking it again");
        self.reading = None;

        let Ok(()) = self.repeat.stop();
      }
    }

    Ok(())
  }

  fn changed(
    &mut self,
    change: Change,
    now: Instant,
    services: &mut Dependency,
  ) -> Result<(), Never> {
    match change {
      Change::Released { element } => self.repeat.released(Input::Controller(element)),
      Change::Pressed { element, command } => {
        let Ok(cadence) = command.cadence();
        let Ok(press) = self.repeat.pressed(
          Input::Controller(element),
          Repeat::Command(command),
          cadence,
          now,
        );

        match press {
          Press::AlreadyDown => Ok(()),
          Press::New => {
            let Ok(mode) = self.command(command, services);

            self.repeating(mode)
          }
        }
      }
    }
  }

  fn repeats(&mut self, now: Instant, services: &mut Dependency) -> Result<(), Never> {
    let Ok(due) = self.repeat.due(now);

    let again = match due {
      Some(again) => again,
      None => return Ok(()),
    };

    let Ok(mode) = match again {
      Repeat::Command(command) => self.command(command, services),
      Repeat::Key(at) => self.activate_key(Activation::At(at), services),
    };

    self.repeating(mode)
  }

  fn repeating(&mut self, mode: RepeatMode) -> Result<(), Never> {
    match mode {
      RepeatMode::Deleting => self.repeat.deleting(),
      RepeatMode::Repeating => Ok(()),
      RepeatMode::Once => self.repeat.stop(),
    }
  }

  fn command(
    &mut self,
    want: KeyboardCommand,
    services: &mut Dependency,
  ) -> Result<RepeatMode, Never> {
    let Ok(showing_now) = self.screen.visibility();

    match showing_now {
      Showing::No => return Ok(RepeatMode::Once),
      Showing::Yes => {}
    }

    let (wide, tall) = match self.screen.size() {
      Ok(Some((wide, tall))) => (wide, tall),
      Ok(None) | Err(_) => return Ok(RepeatMode::Once),
    };

    let Ok(layout) = self.typist.layout();
    let Ok(keys) = layout_keys(
      layout,
      Size {
        width: f64::from(wide),
        height: f64::from(tall),
      },
    );

    Ok(match want {
      KeyboardCommand::Toggle => {
        let Ok(()) = self.away();

        self.selected = None;

        RepeatMode::Once
      }
      KeyboardCommand::Up
      | KeyboardCommand::Down
      | KeyboardCommand::Left
      | KeyboardCommand::Right => {
        let Ok(direction) = want.direction();

        let (across, down) = match direction {
          Some(both) => both,
          None => NOWHERE,
        };

        let Ok(onto) = toward(&keys, self.selected, Point { x: across, y: down });

        self.selected = onto;

        RepeatMode::Repeating
      }
      KeyboardCommand::Select => {
        let selection = self
          .selected
          .map_or(FocusSelection::Absent, |_| FocusSelection::Selected);

        match selection {
          FocusSelection::Absent => {
            let Ok(onto) = toward(&keys, None, Point { x: 0, y: 0 });

            self.selected = onto;

            return Ok(RepeatMode::Once);
          }
          FocusSelection::Selected => {}
        }

        let Ok(mode) = self.activate_key(Activation::Focused, services);

        mode
      }
      KeyboardCommand::Backspace => {
        let Ok(()) = self.typist.tap(key::BACKSPACE);

        RepeatMode::Deleting
      }
      KeyboardCommand::Enter => {
        let Ok(()) = self.typist.tap(key::ENTER);

        RepeatMode::Repeating
      }
      KeyboardCommand::Shift => {
        let Ok(_) =
          self
            .typist
            .pressed(Kind::Mod(modifiers::SHIFT), modifiers::NONE, Drops::None);

        RepeatMode::Once
      }
      KeyboardCommand::PreviousLanguage | KeyboardCommand::NextLanguage => {
        let Ok(mut waiting) = Waiting::here(Wait {
          who: "keyboard",
          what: "language",
        })
        .run(services.timing());
        let Ok(_) = self
          .typist
          .pressed(Kind::Language, modifiers::NONE, Drops::None);
        let Ok(()) = waiting.mark("keymap").run(services.timing());
        let Ok(()) = waiting.finish().run(services.timing());

        self.selected = None;

        RepeatMode::Once
      }
    })
  }

  fn pointer_events(&mut self, now: Instant, services: &mut Dependency) -> Result<(), Never> {
    let (wide, tall) = match self.screen.size() {
      Ok(Some((wide, tall))) => (wide, tall),
      Ok(None) | Err(_) => {
        let Ok(_) = self.screen.pointer_events();

        return Ok(());
      }
    };

    let Ok(pointer_events) = self.screen.pointer_events();

    for event in pointer_events {
      match event {
        PointerEvent::Down { x, y } => {
          let Ok(layout) = self.typist.layout();
          let Ok(keys) = layout_keys(
            layout,
            Size {
              width: f64::from(wide),
              height: f64::from(tall),
            },
          );
          let hit = match under(&keys, Point { x, y }) {
            Ok(Some(hit)) => hit,
            Ok(None) | Err(_) => continue,
          };

          let Ok(mode) = self.activate_key(Activation::At(hit.at), services);

          match mode {
            RepeatMode::Repeating | RepeatMode::Deleting => {
              let Ok(_) = self
                .repeat
                .pressed(Input::Touch, Repeat::Key(hit.at), TYPING, now);
              let Ok(()) = self.repeating(mode);
            }
            RepeatMode::Once => {
              let Ok(()) = self.repeat.stop();
            }
          }
        }
        PointerEvent::Moved { .. } => {}
        PointerEvent::Up => {
          self.pressed = None;

          let Ok(()) = self.repeat.released(Input::Touch);
        }
      }
    }

    Ok(())
  }

  fn activate_key(
    &mut self,
    activation: Activation<u32>,
    services: &mut Dependency,
  ) -> Result<RepeatMode, Never> {
    let at = {
      let Ok(optional_at) = activation.resolve(|| self.selected, Some);

      match optional_at {
        Some(matched_at) => matched_at,
        ::core::option::Option::None => return Ok(RepeatMode::Once),
      }
    };

    let Ok(layout) = self.typist.layout();
    let Ok(place) = index(at);

    let key = match layout.keys.get(place) {
      Some(key) => key,
      None => return Ok(RepeatMode::Once),
    };

    match activation {
      Activation::At(_) => self.pressed = Some(at),
      Activation::Focused => {}
    }

    let kind = key.kind;
    let force = key.force;
    let reset = key.reset;
    let before = self.typist.showing;
    let changing = match (activation, kind) {
      (Activation::At(_), Kind::Language) => {
        let Ok(waiting) = Waiting::here(Wait {
          who: "keyboard",
          what: "language",
        })
        .run(services.timing());

        Some(waiting)
      }
      _ => None,
    };
    let Ok(after) = self.typist.pressed(kind, force, reset);

    match changing {
      Some(mut waiting) => {
        let Ok(()) = waiting.mark("keymap").run(services.timing());
        let Ok(()) = waiting.finish().run(services.timing());
      }
      None => {}
    }

    match (after, kind, activation) {
      (After::Still, _, _) | (After::Draw, Kind::Code { .. }, _) => {}
      (After::Draw, _, Activation::At(_)) => self.pressed = None,
      (After::Draw, _, Activation::Focused) => self.selected = None,
    }

    typing::repeat_mode(kind, before, self.typist.showing)
  }

  fn onto_the_screen(&mut self, services: &mut Dependency) -> Result<(), SurfaceError> {
    let Ok(mut waiting) = Waiting::here(Wait {
      who: "keyboard",
      what: "showing",
    })
    .run(services.timing());

    self.screen.perform(Screen::show(self.height))?;

    let Ok(()) = waiting.mark("surface").run(services.timing());

    self.showing = Some(waiting);

    Ok(())
  }

  fn away(&mut self) -> Result<(), Never> {
    let Ok(()) = self.screen.perform(Screen::hide());

    self.shown = None;
    self.showing = None;
    self.pressed = None;

    let Ok(()) = self.repeat.stop();

    Ok(())
  }
}

#[derive(Debug)]
enum Unopened {
  NoKeymaps(console_input_keyboard::keymap::Error),
  NoLayer(Vec<String>),
  Sessionless,
  Deaf(std::path::PathBuf, std::io::Error),
  Commands(io::Error),
  NoTyping,
  Screen(SurfaceError),
}

impl std::fmt::Display for Unopened {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unopened::NoKeymaps(why) => {
        write!(to, "no keymaps: {why:?}. Is xkeyboard-config installed?")
      }
      Unopened::NoLayer(asked) => write!(
        to,
        "no layer called any of {asked:?}. --list-layers says what there is"
      ),
      Unopened::Sessionless => write!(
        to,
        "XDG_RUNTIME_DIR: nothing says where to listen for being shown or hidden"
      ),
      Unopened::Deaf(at, why) => write!(
        to,
        "{}: nothing can ask it to show or hide: {why}",
        at.display()
      ),
      Unopened::Commands(why) => write!(to, "could not read a keyboard command: {why}"),
      Unopened::NoTyping => write!(
        to,
        "this compositor has no zwp_virtual_keyboard_v1, so nothing here could type"
      ),
      Unopened::Screen(why) => write!(to, "{why}"),
    }
  }
}

impl std::error::Error for Unopened {}

impl std::convert::From<SurfaceError> for Unopened {
  fn from(why: SurfaceError) -> Self {
    Unopened::Screen(why)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn run<Dependency: Services>(
  configuration: &Configuration,
  waiting: Waiting,
) -> impl Effect<(), Unopened, Dependency> {
  move |services: &mut Dependency| run_with(configuration, waiting, services)
}

fn run_with(
  configuration: &Configuration,
  mut waiting: Waiting,
  services: &mut impl Services,
) -> Result<(), Unopened> {
  let Ok(root) = console_input_keyboard::keymap::default_symbols_root();
  let alphabets = console_input_keyboard::keymap::available("evdev", &root)
    .run(services.files())
    .map_err(Unopened::NoKeymaps)?;

  let Ok(()) = waiting.mark("keymaps").run(services.timing());

  let Ok(output) = services.display();
  let Ok(shape) = shape_of(output);
  let Ok((asked, height)) = orientation(configuration, shape, services);
  let Ok(opening) = left_on(shape, services);
  let Ok(walk) = layout_walk(&asked);

  match walk.len() {
    0 => return Err(Unopened::NoLayer(asked)),
    1.. => {}
  }

  let told = bind_socket().run(services)?;
  let mut screen = Screen::connect().run(services.wayland())?;
  let Ok(predicted) = preparing::geometry(output, height);

  match predicted {
    Some((_, scale)) => {
      let Ok(()) = screen.expect_scale(scale);
    }
    None => {}
  }

  let Ok(()) = waiting.mark("compositor").run(services.timing());

  match OpeningVisibility::from(configuration.hidden) {
    OpeningVisibility::Hidden => {}
    OpeningVisibility::Visible => screen.perform(Screen::show(height))?,
  }

  let Ok(typing) = screen.typing();
  let typing_2 = typing.ok_or(Unopened::NoTyping)?;
  let manager = typing_2.clone();
  let Ok(hand) = screen.hand();
  let Ok(seat) = screen.seat();
  let Ok(typing_services) = services.typing();
  let Ok(typist) = Typist::new(
    &manager,
    seat,
    &hand,
    alphabets,
    walk,
    opening,
    typing_services,
  );
  let worn = typist.last_alphabet;
  let Ok(language) = typist.next_language();
  let preparing = match predicted {
    Some((size, _)) => {
      let Ok(scale) = screen.scale();
      let view = KeyboardState {
        showing: typist.showing,
        held: typist.held,
        pressed: None,
        selected: None,
        size,
        scale,
        language,
      };
      let Ok(preparing) = services.prepare(configuration, view);

      preparing
    }
    None => preparing::Opening::None,
  };

  let Ok(()) = waiting.mark("typist").run(services.timing());
  let Ok(()) = waiting.mark("pad").run(services.timing());
  let Ok(()) = waiting.finish().run(services.timing());

  let mut state = State {
    screen,
    told,
    configuration,
    height,
    typist,
    repeat: KeyRepeat::default(),
    pressed: None,
    shown: None,
    kept: None,
    preparing,
    showing: None,
    reading: None,
    complained: Logged::No,
    worn,
    selected: None,
    standing: shape,
  };

  state.while_open(services)
}

struct Reading<Pad> {
  claim: Pad,
  spans: Spans,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Logged {
  Yes,
  No,
}

fn sync_reading<Dependency: Services>(
  showing: Showing,
  reading: &mut Option<Reading<Dependency::Pad>>,
  complained: &mut Logged,
  services: &mut Dependency,
) -> Result<(), Never> {
  match (showing, reading) {
    (Showing::No, current) => *current = None,
    (Showing::Yes, Some(_)) => {}
    (Showing::Yes, current @ None) => {
      let Ok(taking) = taking(complained, services);

      *current = taking;
    }
  }

  Ok(())
}

fn taking<Dependency: Services>(
  complained: &mut Logged,
  services: &mut Dependency,
) -> Result<Option<Reading<Dependency::Pad>>, Never> {
  Ok(match services.claim() {
    Ok(claim) => {
      let Ok(holding) = claim.devices();

      for (which, path) in holding {
        let Ok(said) = which.said();

        eprintln!("console-keyboard: reading the {said} at {path}");
      }

      let spans = match claim.spans(console_input_focus::DeviceKind::Pad) {
        Ok(spans) => spans,

        Err(refused) => {
          let Ok(said) = refused.message();

          eprintln!("console-keyboard: {said}; the sticks will not walk");

          Spans::new()
        }
      };
      *complained = Logged::No;

      Some(Reading { claim, spans })
    }

    Err(refused) => {
      match *complained {
        Logged::Yes => {}
        Logged::No => {
          let Ok(said) = refused.message();

          eprintln!("console-keyboard: {said}, so it is touch only");

          *complained = Logged::Yes;
        }
      }

      None
    }
  })
}

fn from_controller(heard: &Received, spans: &Spans) -> Result<Vec<Change>, Never> {
  Ok(
    heard
      .events
      .iter()
      .filter_map(|(which, event)| {
        let Ok(change) = gamepad::change(*which, *event, spans);

        change
      })
      .collect(),
  )
}

#[derive(Clone, Copy, PartialEq)]
struct KeyboardState {
  showing: LayoutKind,
  held: u8,
  pressed: Option<u32>,
  selected: Option<u32>,
  size: (u32, u32),
  scale: Scale,
  language: Option<LayoutKind>,
}

enum Reused {
  Yes,
  No,
}

enum DrawPlan {
  Current,
  Recall,
  Paint(Retention),
}

impl KeyboardState {
  fn plan(self, shown: Option<Self>, kept: Option<Self>) -> Result<DrawPlan, Never> {
    Ok(
      match (shown == Some(self), kept == Some(self), self.pressed) {
        (true, _, _) => DrawPlan::Current,
        (false, true, _) => DrawPlan::Recall,
        (false, false, None) => DrawPlan::Paint(Retention::Resting),
        (false, false, Some(_)) => DrawPlan::Paint(Retention::Transient),
      },
    )
  }

  fn paint(
    self,
    configuration: &Configuration,
    pixels: &mut [u8],
    device: Size<u32>,
  ) -> Result<(), Never> {
    let Ok(layout) = of(self.showing);
    let language = self.language.map(|which| {
      let Ok(of) = of(which);
      let Ok(written) = of.alphabet.written();

      written
    });
    let points = Size {
      width: self.size.0,
      height: self.size.1,
    };
    let frame = console_draw_painting::Frame { device, points };
    let mut onto = match Surface::for_frame(pixels, frame) {
      Ok(Some(onto)) => onto,
      Ok(None) | Err(_) => return Ok(()),
    };
    let room = Size {
      width: f64::from(points.width),
      height: f64::from(points.height),
    };
    let Ok(keys) = layout_keys(layout, room);
    paint::keyboard(
      &mut onto,
      &paint::Look {
        configuration,
        layout,
        keys: &keys,
        pressed: self.pressed,
        held: self.held,
        selected: self.selected,
        language,
        room,
      },
    )
  }
}

fn left_on(shape: Shape, services: &mut impl Services) -> Result<Option<LayoutKind>, Never> {
  let Ok(home) = console_core_places::home().run(services.places());

  let home_3 = match home {
    Some(home_2) => home_2,
    None => return Ok(None),
  };

  let (files, defaults) = services.layout_storage();
  let Ok(alphabet) = console_input_alphabets::wearing::read(
    &home_3,
    console_input_alphabets::wearing::SCREEN,
    defaults,
  )
  .run(files);

  let arrangement = match shape {
    Shape::Wider => alphabet.width,
    Shape::Taller => alphabet.upright,
  };

  find_layout(arrangement)
}

fn keeps_its_own(showing: LayoutKind, services: &mut impl Services) -> Result<(), Never> {
  let Ok(home) = console_core_places::home().run(services.places());

  let home_3 = match home {
    Some(home_2) => home_2,
    None => return Ok(()),
  };

  let Ok(of) = of(showing);
  let named = console_input_alphabets::EVERY
    .iter()
    .find(|alphabet| alphabet.width == of.name || alphabet.upright == of.name);

  let alphabet = match named {
    Some(alphabet) => alphabet,
    None => return Ok(()),
  };

  let saved = console_input_alphabets::wearing::remember(
    &home_3,
    console_input_alphabets::wearing::SCREEN,
    alphabet,
  )
  .run(services.files());

  match saved {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("could not remember the on-screen keyboard layout: {fault}")
    }
  }

  Ok(())
}

fn orientation(
  configuration: &Configuration,
  shape: Shape,
  services: &mut impl Services,
) -> Result<(Vec<String>, u32), Never> {
  let (given, holding, height) = match shape {
    Shape::Wider => (
      &configuration.landscape_layers,
      Orientation::Across,
      configuration.landscape_height,
    ),
    Shape::Taller => (
      &configuration.layers,
      Orientation::Upright,
      configuration.height,
    ),
  };

  let asked = match given.len() {
    0 => {
      let (_, defaults) = services.layout_storage();
      let Ok(chosen) = console_input_alphabets::current().run(defaults);
      let Ok(walk) = console_input_alphabets::walk(&chosen, holding);

      walk
    }
    1.. => given.clone(),
  };

  Ok((asked, height))
}

fn layout_walk(names: &[String]) -> Result<Vec<LayoutKind>, Never> {
  Ok(
    names
      .iter()
      .filter_map(|name| {
        let Ok(named) = find_layout(name);

        named
      })
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
fn bind_socket<Dependency: Services>() -> impl Effect<UnixDatagram, Unopened, Dependency> {
  |services: &mut Dependency| bind_socket_with(services)
}

fn bind_socket_with(services: &mut impl Services) -> Result<UnixDatagram, Unopened> {
  let Ok(path) = remote::socket().run(services.places());
  let at = path.ok_or(Unopened::Sessionless)?;

  match at.parent() {
    Some(above) => filesystem::create_folders(above)
      .run(services.files())
      .map_err(|why| Unopened::Deaf(above.to_path_buf(), why))?,
    None => {}
  }

  filesystem::remove_file(&at)
    .run(services.files())
    .or_else(|fault| match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
    })
    .map_err(|why| Unopened::Deaf(at.clone(), why))?;

  let told = unix_datagram::bind(&at)
    .run(services.sockets())
    .map_err(|why| Unopened::Deaf(at.clone(), why))?;

  run_shared(unix_datagram::nonblocking(), &told).map_err(|why| Unopened::Deaf(at, why))?;

  Ok(told)
}

fn receive_commands(told: &UnixDatagram) -> io::Result<Vec<Command>> {
  let mut commands = Vec::new();

  for _ in 0..REMOTE_COMMANDS_PER_TURN {
    let mut said = [0_u8; 16];
    let got = match run_shared(unix_datagram::receive(&mut said), told) {
      Ok(bytes) => {
        let Ok(length) = fitted::<_, u16>(bytes);

        length
      }
      Err(fault) => match (
        fault.kind() == io::ErrorKind::WouldBlock,
        fault.kind() == io::ErrorKind::Interrupted,
      ) {
        (true, _) => break,
        (false, true) => continue,
        (false, false) => return Err(fault),
      },
    };
    let Ok(end) = index(got);
    let bytes = said
      .get(..end)
      .ok_or_else(|| io::Error::other("the keyboard command exceeded its receive buffer"))?;
    let word = match std::str::from_utf8(bytes) {
      Ok(word) => word,
      Err(fault) => {
        eprintln!("console-keyboard: something was said that is not a word: {fault}");

        continue;
      }
    };
    let Ok(asked) = Command::read(word);

    commands.extend(asked);
  }

  Ok(commands)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_backlog_of_remote_commands_keeps_its_order_across_turns() -> io::Result<()> {
    let unix_datagram::DatagramPair {
      sender: sending,
      receiver: receiving,
    } = unix_datagram::LocalDatagrams::run(unix_datagram::pair(
      unix_datagram::PairMode::NonblockingReceiver,
    ))?;

    for _ in 0..REMOTE_COMMANDS_PER_TURN {
      sending.send(b"show")?;
    }

    sending.send(b"hide")?;

    let first = receive_commands(&receiving)?;
    let Ok(count) = fitted::<_, u16>(first.len());
    let second = receive_commands(&receiving)?;
    let third = receive_commands(&receiving)?;

    assert_eq!(count, REMOTE_COMMANDS_PER_TURN);
    assert!(first.iter().all(|command| *command == Command::Show));
    assert_eq!(second, [Command::Hide]);
    assert!(third.is_empty());

    Ok(())
  }

  const HANDHELD: console_screen::Screen = console_screen::Screen {
    mode: Size {
      width: 1600,
      height: 2560,
    },
    refresh: 144,
    scale: 2.5,
    transform: console_screen::Transform::Degrees90,
  };

  #[test]
  fn keyboard_scale_negotiation_replaces_a_frame_prepared_at_another_scale()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(geometry) = preparing::geometry(Some(HANDHELD), 201);
    let (size, scale) = geometry.ok_or("the display supplies the keyboard geometry")?;
    let Ok(device) = scale.device(Size {
      width: size.0,
      height: size.1,
    });
    let Ok(numerator) = scale.hundred_twentieths();
    assert_eq!(numerator, 300);
    assert_eq!(device.height, 503);

    let first = KeyboardState {
      showing: LayoutKind::Full,
      held: 0,
      pressed: None,
      selected: None,
      size,
      scale,
      language: None,
    };
    let changed = KeyboardState {
      scale: Scale::ONE,
      ..first
    };
    assert!(matches!(
      first.plan(None, Some(first)),
      Ok(DrawPlan::Recall)
    ));
    assert!(matches!(
      changed.plan(Some(first), Some(first)),
      Ok(DrawPlan::Paint(Retention::Resting))
    ));

    Ok(())
  }

  #[test]
  fn the_board_stands_the_way_the_screen_does_and_not_always_across() {
    let upright = console_screen::Screen {
      transform: console_screen::Transform::Normal,
      ..HANDHELD
    };

    assert_eq!(shape_of(Some(HANDHELD)), Ok(Shape::Wider));
    assert_eq!(
      shape_of(Some(upright)),
      Ok(Shape::Taller),
      "a screen turned upright got the board laid across it"
    );
    assert_eq!(
      shape_of(None),
      Ok(Shape::Wider),
      "a compositor that will not say keeps the board the device is held for"
    );
  }
}
