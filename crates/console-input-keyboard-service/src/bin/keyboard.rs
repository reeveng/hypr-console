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
use console_operating_system::{run_shared, unix_datagram};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixDatagram;
use std::process::ExitCode;

use console_core_time::{Effect, MonotonicClock};
use console_input_alphabets::Orientation;
use console_input_focus::{Received, Spans};
use console_input_keyboard_client::remote::{self, Command};
use console_input_keyboard_service::configuration::{self, Configuration};
use console_input_keyboard_service::drawing::Surface;
use console_input_keyboard_service::gamepad::{self, Change, Element, KeyboardCommand};
use console_input_keyboard_service::key_repeat::{KeyRepeat, Press, RepeatMode, TYPING};
use console_input_keyboard_service::layout::{
  Drops, Kind, LayoutKind, find_layout, key, layout_keys, modifiers, of, toward, under,
};
use console_input_keyboard_service::paint;
use console_operating_system::wayland::scale::Scale;
use console_response_times::{Wait, Waiting};
use console_screen::Shape;
use std::time::Instant;
use surface::{Closed, PointerEvent, Retention, Screen, Showing, SurfaceError, Visibility};
use typing::{After, Typist};

use host::{Controller, LocalHost, Services};

#[path = "keyboard/surface.rs"]
mod surface;

#[path = "keyboard/typing.rs"]
mod typing;

#[path = "keyboard/shared_memory.rs"]
mod shared_memory;

#[path = "keyboard/host.rs"]
mod host;

#[path = "keyboard/preparing.rs"]
mod preparing;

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
  let startup = Waiting::on(Wait {
    who: "keyboard",
    what: "starting",
  })
  .requiring(|host: &mut LocalHost| host.timing())
  .and_then(|waiting| {
    move |host: &mut LocalHost| {
      let words: Vec<String> = std::env::args().skip(1).collect();
      launch(&words, waiting).run(host)
    }
  });
  let Ok(code) = startup.provide_default().run(&mut ());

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
  waiting: Waiting,
  services: &mut impl Services,
) -> Result<ExitCode, Never> {
  let Ok(opened) = read_launch(words);

  match opened {
    Launch::Stop(code) => Ok(code),
    Launch::Continue(line) => start_asked(line, waiting, services),
  }
}

enum Launch {
  Continue(console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>),
  Stop(ExitCode),
}

fn read_launch(words: &[String]) -> Result<Launch, Never> {
  match console_core_arguments::read(&ON_THE_SCREEN, words) {
    Ok(line) => continue_unless_listed(line),
    Err(refusal) => {
      let Ok(code) = refusal.print();

      Ok(Launch::Stop(ExitCode::from(code)))
    }
  }
}

fn continue_unless_listed(
  line: console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
) -> Result<Launch, Never> {
  let Ok(listing) = line.presence(LIST_LAYERS);

  match listing {
    Presence::Present => {
      let Ok(code) = list_layers();

      Ok(Launch::Stop(code))
    }
    Presence::Absent => Ok(Launch::Continue(line)),
  }
}

fn list_layers() -> Result<ExitCode, Never> {
  for which in LayoutKind::ALL {
    let Ok(of) = of(which);

    println!("{}", of.name);
  }

  Ok(ExitCode::SUCCESS)
}

enum Asked {
  Ready(Configuration),
  Stopped(ExitCode),
}

fn start_asked(
  line: console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
  mut waiting: Waiting,
  services: &mut impl Services,
) -> Result<ExitCode, Never> {
  let Ok(asked) = configuration_from(line, services, &mut waiting);

  match asked {
    Asked::Stopped(code) => Ok(code),
    Asked::Ready(configuration) => {
      let Ok(()) = waiting.mark("asked").run(services.timing());

      finish_launch(&configuration, waiting, services)
    }
  }
}

fn configuration_from(
  line: console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
  services: &mut impl Services,
  waiting: &mut Waiting,
) -> Result<Asked, Never> {
  let Ok(landscape) = line.value(LANDSCAPE_LAYERS);
  let passed: Vec<String> = landscape
    .into_iter()
    .flat_map(|layers| [LANDSCAPE_LAYERS.spelling.to_string(), layers.to_string()])
    .collect();
  let Ok(flags) = dressed(&passed, services);

  let Ok(()) = waiting.mark("palette").run(services.timing());

  match configuration::from_environment(&flags).run(services.places()) {
    Ok(configuration) => Ok(Asked::Ready(configuration)),
    Err(why) => {
      eprintln!("console-keyboard: {why:?}");

      Ok(Asked::Stopped(ExitCode::FAILURE))
    }
  }
}

fn finish_launch(
  configuration: &Configuration,
  waiting: Waiting,
  services: &mut impl Services,
) -> Result<ExitCode, Never> {
  Ok(match run(configuration, waiting).run(services) {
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
  let Ok(missing) = console_input_keyboard_service::palette::missing_colors(&palette);

  match missing.len() {
    0 => {}
    1.. => {
      eprintln!(
        "console-keyboard: the palette has no {}, so the keyboard uses the bundled palette \
                 for those",
        missing.join(", ")
      );
    }
  }

  console_input_keyboard_service::palette::arguments(&palette, passed)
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

struct TouchAt {
  wide: u32,
  tall: u32,
  now: Instant,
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
    let ended = console_core_iteration::iterate((self, services), Self::step_while_open);

    match ended {
      Ok(ended_2) => ended_2,
      Err(_endless) => Ok(()),
    }
  }

  fn step_while_open<'turn>(
    (state, host): (&'turn mut Self, &'turn mut Dependency),
  ) -> Result<Step<(&'turn mut Self, &'turn mut Dependency), Result<(), Unopened>>, Never> {
    match Equality::from(state.screen.closed() == Ok(Closed::No)) {
      Equality::Equal => match state.once_around(host) {
        Ok(()) => Ok(Step::Again((state, host))),
        Err(fault) => Ok(Step::Halt(Err(fault))),
      },
      Equality::Unequal => Ok(Step::Halt(Ok(()))),
    }
  }

  fn once_around(&mut self, services: &mut Dependency) -> Result<(), Unopened> {
    let Ok(showing_now) = self.screen.visibility();

    self.drawing(showing_now, services)?;
    let Ok(()) = self.sync_when_ready(showing_now, services);
    self.deliver(services)?;
    let Ok(()) = self.remember_worn(services);

    Ok(())
  }

  fn sync_when_ready(
    &mut self,
    showing_now: Showing,
    services: &mut Dependency,
  ) -> Result<(), Never> {
    let Ok(configured) = self.screen.size();

    match (showing_now, configured) {
      (Showing::Yes, Some(_)) | (Showing::No, _) => {
        let Ok(()) = sync_reading(
          showing_now,
          &mut self.reading,
          &mut self.complained,
          services,
        );

        Ok(())
      }
      (Showing::Yes, None) => Ok(()),
    }
  }

  fn deliver(&mut self, services: &mut Dependency) -> Result<(), Unopened> {
    let events = self.waiting_on(services.timing())?;
    let Ok(now) = services.timing().now();

    self.handle_commands(events, services)?;
    let Ok(()) = self.wants(now, services);
    let Ok(()) = self.pointer_events(now, services);
    let Ok(()) = self.repeats(now, services);
    self.screen.perform(Screen::send_keys())?;

    Ok(())
  }

  fn remember_worn(&mut self, services: &mut Dependency) -> Result<(), Never> {
    match Equality::from(self.typist.last_alphabet == self.worn) {
      Equality::Equal => Ok(()),
      Equality::Unequal => {
        self.worn = self.typist.last_alphabet;
        let Ok(()) = keeps_its_own(self.worn, services);

        Ok(())
      }
    }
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
    let Ok(frame) = self.frame_at(size);
    let Ok(plan) = frame.plan(self.shown, self.kept);
    let drawn = self.draw_plan(frame, plan)?;

    self.note_drawn(drawn, frame, services)
  }

  fn frame_at(&mut self, size: (u32, u32)) -> Result<KeyboardState, Never> {
    let Ok(scale) = self.screen.scale();
    let Ok(language) = self.typist.next_language();

    Ok(KeyboardState {
      showing: self.typist.showing,
      held: self.typist.held,
      pressed: self.pressed,
      selected: self.selected,
      size,
      scale,
      language,
    })
  }

  fn draw_plan(
    &mut self,
    frame: KeyboardState,
    plan: DrawPlan,
  ) -> Result<Option<(Visibility, Reused)>, SurfaceError> {
    match plan {
      DrawPlan::Current => Ok(None),
      DrawPlan::Recall => {
        let pair = self.recall(frame)?;

        Ok(Some(pair))
      }
      DrawPlan::Paint(keep) => {
        let pair = self.paint_or_prepare(frame, keep)?;

        Ok(Some(pair))
      }
    }
  }

  fn note_drawn(
    &mut self,
    drawn: Option<(Visibility, Reused)>,
    frame: KeyboardState,
    services: &mut Dependency,
  ) -> Result<(), SurfaceError> {
    let (drawn_2, reused) = match drawn {
      Some(pair) => pair,
      None => return Ok(()),
    };

    match drawn_2 {
      Visibility::Yes => self.shown = Some(frame),
      Visibility::NotYet => return Ok(()),
    }

    self.close_draw_wait(reused, services)
  }

  fn count_reused(waiting: &mut Waiting, reused: Reused) -> Result<(), Never> {
    match reused {
      Reused::Yes => {
        let Ok(()) = waiting.counted("prepared_frame", 1);

        Ok(())
      }
      Reused::No => Ok(()),
    }
  }

  fn close_draw_wait(
    &mut self,
    reused: Reused,
    services: &mut Dependency,
  ) -> Result<(), SurfaceError> {
    match self.showing.take() {
      Some(mut waiting) => {
        let Ok(()) = Self::count_reused(&mut waiting, reused);
        let Ok(()) = waiting.mark("drawn").run(services.timing());
        let Ok(()) = waiting.finish().run(services.timing());

        Ok(())
      }
      None => Ok(()),
    }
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
    let reused = self.draw_warmed(warmed, frame)?;

    match reused {
      Some(pair) => Ok(pair),
      None => {
        let drawn = self.paint_frame(frame, keep)?;

        Ok((drawn, Reused::No))
      }
    }
  }

  fn draw_warmed(
    &mut self,
    warmed: Option<preparing::Ready>,
    frame: KeyboardState,
  ) -> Result<Option<(Visibility, Reused)>, SurfaceError> {
    let prepared = match warmed {
      Some(prepared) => prepared,
      None => return Ok(None),
    };
    let drawn = self
      .screen
      .perform(Screen::draw_prepared(prepared.pixels))?;
    let Ok(()) = prepared.fonts.use_on_draw_thread();

    match drawn {
      Visibility::Yes => {
        self.kept = Some(frame);

        Ok(Some((Visibility::Yes, Reused::Yes)))
      }
      Visibility::NotYet => Ok(None),
    }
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
      0 => Ok(()),
      _ => self.read_commands(services),
    }
  }

  fn read_commands(&mut self, services: &mut Dependency) -> Result<(), Unopened> {
    let heard = receive_commands(&self.told)
      .map_err(|why| Unopened::Control(ControlError::Commands(why)))?;

    for asked in heard {
      let Ok(showing_now) = self.screen.visibility();
      self.one_command(asked, showing_now, services)?;
    }

    Ok(())
  }

  fn one_command(
    &mut self,
    asked: Command,
    showing_now: Showing,
    services: &mut Dependency,
  ) -> Result<(), Unopened> {
    match (asked, showing_now) {
      (Command::Show, Showing::No) | (Command::Toggle, Showing::No) => {
        self.onto_the_screen(services)?;

        Ok(())
      }
      (Command::Show, Showing::Yes) | (Command::Hide, Showing::No) => Ok(()),
      (Command::Hide, Showing::Yes) | (Command::Toggle, Showing::Yes) => {
        let Ok(()) = self.away();

        Ok(())
      }
      (Command::ReloadLayouts, _) => {
        let Ok(()) = self.reload_layouts(services);

        Ok(())
      }
    }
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
    let Ok(ready) = self.ready_keys();
    let keys = match ready {
      Some(keys) => keys,
      None => return Ok(RepeatMode::Once),
    };

    self.act(want, &keys, services)
  }

  fn ready_keys(
    &mut self,
  ) -> Result<Option<Vec<console_input_keyboard_service::layout::Placed>>, Never> {
    let Ok(showing_now) = self.screen.visibility();

    match showing_now {
      Showing::No => return Ok(None),
      Showing::Yes => {}
    }

    let (wide, tall) = match self.screen.size() {
      Ok(Some((wide, tall))) => (wide, tall),
      Ok(None) | Err(_) => return Ok(None),
    };
    let Ok(layout) = self.typist.layout();
    let Ok(keys) = layout_keys(
      layout,
      Size {
        width: f64::from(wide),
        height: f64::from(tall),
      },
    );

    Ok(Some(keys))
  }

  fn act(
    &mut self,
    want: KeyboardCommand,
    keys: &[console_input_keyboard_service::layout::Placed],
    services: &mut Dependency,
  ) -> Result<RepeatMode, Never> {
    match want {
      KeyboardCommand::Toggle => self.hide_keyboard(),
      KeyboardCommand::Select => self.select_key(keys, services),
      KeyboardCommand::PreviousLanguage | KeyboardCommand::NextLanguage => {
        self.switch_language(services)
      }
      KeyboardCommand::Up
      | KeyboardCommand::Down
      | KeyboardCommand::Left
      | KeyboardCommand::Right
      | KeyboardCommand::Enter
      | KeyboardCommand::Shift
      | KeyboardCommand::Backspace => self.press_or_move(want, keys),
    }
  }

  fn press_or_move(
    &mut self,
    want: KeyboardCommand,
    keys: &[console_input_keyboard_service::layout::Placed],
  ) -> Result<RepeatMode, Never> {
    match want {
      KeyboardCommand::Backspace => self.tap_backspace(),
      KeyboardCommand::Enter => {
        let Ok(()) = self.typist.tap(key::ENTER);

        Ok(RepeatMode::Repeating)
      }
      KeyboardCommand::Shift => {
        let Ok(_) =
          self
            .typist
            .pressed(Kind::Mod(modifiers::SHIFT), modifiers::NONE, Drops::None);

        Ok(RepeatMode::Once)
      }
      KeyboardCommand::Up
      | KeyboardCommand::Down
      | KeyboardCommand::Left
      | KeyboardCommand::Right
      | KeyboardCommand::Toggle
      | KeyboardCommand::Select
      | KeyboardCommand::PreviousLanguage
      | KeyboardCommand::NextLanguage => self.move_selection(want, keys),
    }
  }

  fn hide_keyboard(&mut self) -> Result<RepeatMode, Never> {
    let Ok(()) = self.away();

    self.selected = None;

    Ok(RepeatMode::Once)
  }

  fn move_selection(
    &mut self,
    want: KeyboardCommand,
    keys: &[console_input_keyboard_service::layout::Placed],
  ) -> Result<RepeatMode, Never> {
    let Ok(direction) = want.direction();
    let (across, down) = match direction {
      Some(both) => both,
      None => return Ok(RepeatMode::Once),
    };
    let Ok(onto) = toward(keys, self.selected, Point { x: across, y: down });

    self.selected = onto;

    Ok(RepeatMode::Repeating)
  }

  fn select_key(
    &mut self,
    keys: &[console_input_keyboard_service::layout::Placed],
    services: &mut Dependency,
  ) -> Result<RepeatMode, Never> {
    let selection = self
      .selected
      .map_or(FocusSelection::Absent, |_| FocusSelection::Selected);

    match selection {
      FocusSelection::Absent => {
        let Ok(onto) = toward(keys, None, Point { x: 0, y: 0 });

        self.selected = onto;

        Ok(RepeatMode::Once)
      }
      FocusSelection::Selected => self.activate_key(Activation::Focused, services),
    }
  }

  fn tap_backspace(&mut self) -> Result<RepeatMode, Never> {
    let Ok(()) = self.typist.tap(key::BACKSPACE);

    Ok(RepeatMode::Deleting)
  }

  fn switch_language(&mut self, services: &mut Dependency) -> Result<RepeatMode, Never> {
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

    Ok(RepeatMode::Once)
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
      let Ok(()) = self.one_pointer(event, TouchAt { wide, tall, now }, services);
    }

    Ok(())
  }

  fn one_pointer(
    &mut self,
    event: PointerEvent,
    touch: TouchAt,
    services: &mut Dependency,
  ) -> Result<(), Never> {
    match event {
      PointerEvent::Down { x, y } => self.pointer_down(Point { x, y }, touch, services),
      PointerEvent::Moved { .. } => Ok(()),
      PointerEvent::Up => {
        self.pressed = None;
        let Ok(()) = self.repeat.released(Input::Touch);

        Ok(())
      }
    }
  }

  fn pointer_down(
    &mut self,
    point: Point<f64>,
    touch: TouchAt,
    services: &mut Dependency,
  ) -> Result<(), Never> {
    let Ok(layout) = self.typist.layout();
    let Ok(keys) = layout_keys(
      layout,
      Size {
        width: f64::from(touch.wide),
        height: f64::from(touch.tall),
      },
    );
    let hit = match under(&keys, point) {
      Ok(Some(hit)) => hit,
      Ok(None) | Err(_) => return Ok(()),
    };
    let Ok(mode) = self.activate_key(Activation::At(hit.at), services);

    self.hold_repeat(mode, hit.at, touch.now)
  }

  fn hold_repeat(&mut self, mode: RepeatMode, at: u32, now: Instant) -> Result<(), Never> {
    match mode {
      RepeatMode::Repeating | RepeatMode::Deleting => {
        let Ok(_) = self
          .repeat
          .pressed(Input::Touch, Repeat::Key(at), TYPING, now);
        let Ok(()) = self.repeating(mode);

        Ok(())
      }
      RepeatMode::Once => self.repeat.stop(),
    }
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
    let Ok(found) = self.key_at(at);
    let key = match found {
      Some(key) => key,
      None => return Ok(RepeatMode::Once),
    };

    self.press_placed(activation, at, key, services)
  }

  fn key_at(
    &self,
    at: u32,
  ) -> Result<Option<console_input_keyboard_service::layout::Key>, Never> {
    let Ok(layout) = self.typist.layout();
    let Ok(place) = index(at);

    Ok(layout.keys.get(place).copied())
  }

  fn press_placed(
    &mut self,
    activation: Activation<u32>,
    at: u32,
    key: console_input_keyboard_service::layout::Key,
    services: &mut Dependency,
  ) -> Result<RepeatMode, Never> {
    match activation {
      Activation::At(_) => self.pressed = Some(at),
      Activation::Focused => {}
    }

    let kind = key.kind;
    let force = key.force;
    let reset = key.reset;
    let before = self.typist.showing;
    let Ok(changing) = self.language_wait(activation, kind, services);
    let Ok(after) = self.typist.pressed(kind, force, reset);
    let Ok(()) = Self::finish_language(changing, services);

    let Ok(()) = self.apply_after(after, kind, activation);

    typing::repeat_mode(kind, before, self.typist.showing)
  }

  fn language_wait(
    &mut self,
    activation: Activation<u32>,
    kind: Kind,
    services: &mut Dependency,
  ) -> Result<Option<Waiting>, Never> {
    match (activation, kind) {
      (Activation::At(_), Kind::Language) => {
        let Ok(waiting) = Waiting::here(Wait {
          who: "keyboard",
          what: "language",
        })
        .run(services.timing());

        Ok(Some(waiting))
      }
      (Activation::At(_), _) | (Activation::Focused, _) => Ok(None),
    }
  }

  fn finish_language(changing: Option<Waiting>, services: &mut Dependency) -> Result<(), Never> {
    match changing {
      Some(mut waiting) => {
        let Ok(()) = waiting.mark("keymap").run(services.timing());
        let Ok(()) = waiting.finish().run(services.timing());

        Ok(())
      }
      None => Ok(()),
    }
  }

  fn apply_after(
    &mut self,
    after: After,
    kind: Kind,
    activation: Activation<u32>,
  ) -> Result<(), Never> {
    match (after, kind, activation) {
      (After::Still, _, _) | (After::Draw, Kind::Code { .. }, _) => {}
      (After::Draw, _, Activation::At(_)) => self.pressed = None,
      (After::Draw, _, Activation::Focused) => self.selected = None,
    }

    Ok(())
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
  NoKeymaps(console_input_keyboard_service::keymap::Error),
  NoLayer(Vec<String>),
  Control(ControlError),
  NoTyping,
  Screen(SurfaceError),
}

#[derive(Debug)]
enum ControlError {
  Sessionless,
  Deaf(std::path::PathBuf, std::io::Error),
  Commands(io::Error),
}

impl std::fmt::Display for ControlError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      ControlError::Sessionless => write!(
        to,
        "XDG_RUNTIME_DIR: nothing says where to listen for being shown or hidden"
      ),
      ControlError::Deaf(at, why) => write!(
        to,
        "{}: nothing can ask it to show or hide: {why}",
        at.display()
      ),
      ControlError::Commands(why) => write!(to, "could not read a keyboard command: {why}"),
    }
  }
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
      Unopened::Control(why) => write!(to, "{why}"),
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

struct Placed {
  output: Option<console_screen::Screen>,
  shape: Shape,
  height: u32,
  opening: Option<LayoutKind>,
  walk: Vec<LayoutKind>,
}

struct TypistParts {
  alphabets: Vec<console_input_keyboard_service::keymap::Keymap>,
  walk: Vec<LayoutKind>,
  opening: Option<LayoutKind>,
  predicted: Option<((u32, u32), Scale)>,
}

fn run_with(
  configuration: &Configuration,
  mut waiting: Waiting,
  services: &mut impl Services,
) -> Result<(), Unopened> {
  let alphabets = load_keymaps(services, &mut waiting)?;
  let placed = place_keyboard(configuration, services)?;
  let (told, mut screen, predicted) = connect_screen(
    configuration,
    &mut waiting,
    services,
    placed.output,
    placed.height,
  )?;
  let built = open_typist(
    &mut screen,
    services,
    configuration,
    TypistParts {
      alphabets,
      walk: placed.walk,
      opening: placed.opening,
      predicted,
    },
  )?;

  let Ok(()) = waiting.mark("typist").run(services.timing());
  let Ok(()) = waiting.mark("pad").run(services.timing());
  let Ok(()) = waiting.finish().run(services.timing());

  let mut state = State {
    screen,
    told,
    configuration,
    height: placed.height,
    typist: built.typist,
    repeat: KeyRepeat::default(),
    pressed: None,
    shown: None,
    kept: None,
    preparing: built.preparing,
    showing: None,
    reading: None,
    complained: Logged::No,
    worn: built.worn,
    selected: None,
    standing: placed.shape,
  };

  state.while_open(services)
}

fn load_keymaps(
  services: &mut impl Services,
  waiting: &mut Waiting,
) -> Result<Vec<console_input_keyboard_service::keymap::Keymap>, Unopened> {
  let Ok(root) = console_input_keyboard_service::keymap::default_symbols_root();
  let alphabets = console_input_keyboard_service::keymap::available("evdev", &root)
    .run(services.files())
    .map_err(Unopened::NoKeymaps)?;

  let Ok(()) = waiting.mark("keymaps").run(services.timing());

  Ok(alphabets)
}

fn place_keyboard(
  configuration: &Configuration,
  services: &mut impl Services,
) -> Result<Placed, Unopened> {
  let Ok(output) = services.display();
  let Ok(shape) = shape_of(output);
  let Ok((asked, height)) = orientation(configuration, shape, services);
  let Ok(opening) = left_on(shape, services);
  let walk = require_walk(&asked)?;

  Ok(Placed {
    output,
    shape,
    height,
    opening,
    walk,
  })
}

fn require_walk(asked: &[String]) -> Result<Vec<LayoutKind>, Unopened> {
  let Ok(walk) = layout_walk(asked);

  match walk.len() {
    0 => Err(Unopened::NoLayer(asked.to_vec())),
    1.. => Ok(walk),
  }
}

fn expect_prepared(
  screen: &mut Screen,
  predicted: Option<((u32, u32), Scale)>,
) -> Result<(), Never> {
  match predicted {
    Some((_, scale)) => {
      let Ok(()) = screen.expect_scale(scale);

      Ok(())
    }
    None => Ok(()),
  }
}

fn show_opening(
  screen: &mut Screen,
  configuration: &Configuration,
  height: u32,
) -> Result<(), Unopened> {
  match OpeningVisibility::from(configuration.hidden) {
    OpeningVisibility::Hidden => Ok(()),
    OpeningVisibility::Visible => {
      screen.perform(Screen::show(height))?;

      Ok(())
    }
  }
}

fn connect_screen(
  configuration: &Configuration,
  waiting: &mut Waiting,
  services: &mut impl Services,
  output: Option<console_screen::Screen>,
  height: u32,
) -> Result<(UnixDatagram, Screen, Option<((u32, u32), Scale)>), Unopened> {
  let told = bind_socket().run(services)?;
  let mut screen = Screen::connect().run(services.wayland())?;
  let Ok(predicted) = preparing::geometry(output, height);
  let Ok(()) = expect_prepared(&mut screen, predicted);

  show_opening(&mut screen, configuration, height)?;

  let Ok(()) = waiting.mark("compositor").run(services.timing());

  Ok((told, screen, predicted))
}

struct Built<Clock, Memory> {
  typist: Typist<Clock, Memory>,
  preparing: preparing::Opening,
  worn: LayoutKind,
}

fn open_typist<Dependency: Services>(
  screen: &mut Screen,
  services: &mut Dependency,
  configuration: &Configuration,
  parts: TypistParts,
) -> Result<Built<Dependency::Clock, Dependency::Memory>, Unopened> {
  let Ok(typing) = screen.typing();
  let typing_2 = typing.ok_or(Unopened::NoTyping)?;
  let manager = typing_2.clone();
  let Ok(hand) = screen.hand();
  let Ok(seat) = screen.seat();
  let Ok(typing_services) = services.typing();
  let Ok(typist) = Typist::new(
    typing::TypingSeat {
      manager: &manager,
      seat,
      hand: &hand,
    },
    parts.alphabets,
    parts.walk,
    parts.opening,
    typing_services,
  );
  let worn = typist.last_alphabet;
  let Ok(language) = typist.next_language();
  let Ok(preparing) = prepared_view(
    screen,
    services,
    configuration,
    ViewAsk {
      predicted: parts.predicted,
      typist: &typist,
      language,
    },
  );

  Ok(Built {
    typist,
    preparing,
    worn,
  })
}

struct ViewAsk<'a, Clock, Memory> {
  predicted: Option<((u32, u32), Scale)>,
  typist: &'a Typist<Clock, Memory>,
  language: Option<LayoutKind>,
}

fn prepared_view<Dependency: Services>(
  screen: &mut Screen,
  services: &mut Dependency,
  configuration: &Configuration,
  asked: ViewAsk<'_, Dependency::Clock, Dependency::Memory>,
) -> Result<preparing::Opening, Never> {
  match asked.predicted {
    Some((size, _)) => {
      let Ok(scale) = screen.scale();
      let view = KeyboardState {
        showing: asked.typist.showing,
        held: asked.typist.held,
        pressed: None,
        selected: None,
        size,
        scale,
        language: asked.language,
      };
      let Ok(preparing) = services.prepare(configuration, view);

      Ok(preparing)
    }
    None => Ok(preparing::Opening::None),
  }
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
  match services.claim() {
    Ok(claim) => claimed(claim, complained),
    Err(refused) => {
      let Ok(()) = note_refusal(complained, &refused);

      Ok(None)
    }
  }
}

fn claimed<Pad: Controller>(
  claim: Pad,
  complained: &mut Logged,
) -> Result<Option<Reading<Pad>>, Never> {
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

  Ok(Some(Reading { claim, spans }))
}

fn note_refusal(
  complained: &mut Logged,
  refused: &console_input_focus::ClaimError,
) -> Result<(), Never> {
  match *complained {
    Logged::Yes => Ok(()),
    Logged::No => {
      let Ok(said) = refused.message();

      eprintln!("console-keyboard: {said}, so it is touch only");

      *complained = Logged::Yes;

      Ok(())
    }
  }
}

fn from_controller(heard: &Received, spans: &Spans) -> Result<Vec<Change>, Never> {
  Ok(
    heard
      .events
      .iter()
      .flat_map(|(which, event)| {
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
    .find(|alphabet| [&alphabet.width, &alphabet.upright].contains(&&of.name));

  let alphabet = match named {
    Some(alphabet) => alphabet,
    None => return Ok(()),
  };

  remember_alphabet(&home_3, alphabet, services)
}

fn remember_alphabet(
  home: &std::path::Path,
  alphabet: &console_input_alphabets::Alphabet,
  services: &mut impl Services,
) -> Result<(), Never> {
  let saved = console_input_alphabets::wearing::remember(
    home,
    console_input_alphabets::wearing::SCREEN,
    alphabet,
  )
  .run(services.files());

  match saved {
    Ok(()) => Ok(()),
    Err(fault) => {
      console_core_logging::warn!("could not remember the on-screen keyboard layout: {fault}");

      Ok(())
    }
  }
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
      .flat_map(|name| {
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
  let at = path.ok_or(Unopened::Control(ControlError::Sessionless))?;
  prepare_socket(services, &at)?;

  open_socket(services, at)
}

fn prepare_socket(services: &mut impl Services, at: &std::path::Path) -> Result<(), Unopened> {
  match at.parent() {
    Some(above) => {
      filesystem::create_folders(above)
        .run(services.files())
        .map_err(|why| Unopened::Control(ControlError::Deaf(above.to_path_buf(), why)))?;

      Ok(())
    }
    None => Ok(()),
  }
}

fn absent_is_fine(fault: io::Error) -> io::Result<()> {
  match fault.kind().cmp(&io::ErrorKind::NotFound) {
    ::core::cmp::Ordering::Equal => Ok(()),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
  }
}

fn clear_socket(services: &mut impl Services, at: &std::path::Path) -> Result<(), Unopened> {
  filesystem::remove_file(at)
    .run(services.files())
    .or_else(absent_is_fine)
    .map_err(|why| Unopened::Control(ControlError::Deaf(at.to_path_buf(), why)))?;

  Ok(())
}

fn open_socket(
  services: &mut impl Services,
  at: std::path::PathBuf,
) -> Result<UnixDatagram, Unopened> {
  clear_socket(services, &at)?;
  let told = unix_datagram::bind(&at)
    .run(services.sockets())
    .map_err(|why| Unopened::Control(ControlError::Deaf(at.clone(), why)))?;

  run_shared(unix_datagram::nonblocking(), &told)
    .map_err(|why| Unopened::Control(ControlError::Deaf(at, why)))?;

  Ok(told)
}

enum Heard {
  Word(Option<Command>),
  Wait,
  Again,
}

fn receive_commands(told: &UnixDatagram) -> io::Result<Vec<Command>> {
  let mut commands = Vec::new();

  for _ in 0..REMOTE_COMMANDS_PER_TURN {
    let heard = take_command(told)?;

    match heard {
      Heard::Word(asked) => commands.extend(asked),
      Heard::Again => continue,
      Heard::Wait => break,
    }
  }

  Ok(commands)
}

fn take_command(told: &UnixDatagram) -> io::Result<Heard> {
  let mut said = [0_u8; 16];
  let got = match run_shared(unix_datagram::receive(&mut said), told) {
    Ok(bytes) => {
      let Ok(length) = fitted::<_, u16>(bytes);

      length
    }
    Err(fault) => return idle_or_stop(fault),
  };
  let Ok(end) = index(got);
  let bytes = said
    .get(..end)
    .ok_or_else(|| io::Error::other("the keyboard command exceeded its receive buffer"))?;

  read_word(bytes)
}

fn idle_or_stop(fault: io::Error) -> io::Result<Heard> {
  match (
    fault.kind() == io::ErrorKind::WouldBlock,
    fault.kind() == io::ErrorKind::Interrupted,
  ) {
    (true, _) => Ok(Heard::Wait),
    (false, true) => Ok(Heard::Again),
    (false, false) => Err(fault),
  }
}

fn read_word(bytes: &[u8]) -> io::Result<Heard> {
  let word = match std::str::from_utf8(bytes) {
    Ok(word) => word,
    Err(fault) => {
      eprintln!("console-keyboard: something was said that is not a word: {fault}");

      return Ok(Heard::Again);
    }
  };
  let Ok(asked) = Command::read(word);

  Ok(Heard::Word(asked))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn filled_socket() -> io::Result<UnixDatagram> {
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

    Ok(receiving)
  }

  #[test]
  fn a_backlog_of_remote_commands_keeps_its_order_across_turns() -> io::Result<()> {
    let receiving = filled_socket()?;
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
