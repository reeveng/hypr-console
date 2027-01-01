//! The emulator, and the daemon running against it in this process.
//!
//! No machine takes part. What can be seen is what the daemon decided to run,
//! and what it wrote to the pointer it publishes.
//!
//! Time here is turns of the daemon's own loop rather than seconds. A daemon
//! that turns how long a stick was held into how far a page scrolled is
//! arithmetic, and arithmetic has one right answer; reading the machine's clock
//! would make it a race instead.

use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_input_controller::actions::Table;
use console_input_controller::effect::{CompositorAction, Effect, Output};
use console_input_controller::mode::{Focused, Mode, WakeState};
use console_input_event_devices::EventType;

use console_core_never::Never;
use console_input_controller::clock::{Instant, Seconds};
pub use console_input_controller::mode::InputHandling;
use console_input_controller::reading::{POLL, Wake};
use console_input_controller::turning::Turning;
use console_input_gamepad::capture::load_capture;
use console_input_gamepad::devices::{Devices, TriggerTravel};
use console_input_gamepad::go::{DragSeconds, LegionGo};
use console_input_gamepad::router::every_profile;
use console_input_gamepad::world::World;
use console_operating_system_waiting::clock::TestClock;

use crate::Error;
use crate::checking::{CheckResult, same};
use crate::device::Ready;
use crate::plug::Plug;

pub const TURNS: u32 = 3;

const STARTED: f64 = 1000.0;

pub struct Here {
  go: LegionGo<World, TestClock>,
  turning: Turning,
  now: Instant,
  commands: Vec<Vec<String>>,
  dispatches: Vec<CompositorAction>,
  written: Vec<Output>,
  told: Vec<console_input_home_screen::PadInput>,
  using: Option<console_input_bindings::bound::Input>,
  layers: Option<Vec<console_compositor::Layer>>,
  awake: WakeState,
}

impl Here {
  pub fn new() -> Result<Self, Error> {
    let seen = load_capture()?;
    let world = load_capture()?;
    let Ok(world_2) = World::of(world);
    let Ok(devices) = Devices::new(seen, world_2);
    let Ok(root) = crate::root();
    let profiles = console_input_gamepad::profile::LocalFiles::run(every_profile(&root))?;
    let go = LegionGo::new(
      profiles,
      devices,
      TestClock::default(),
      console_input_gamepad::router::NAME,
    )?;
    Ok(Here {
      go,
      turning: Turning::default(),
      now: Instant {
        since_boot: Seconds(STARTED),
        suspended: Seconds(0.0),
      },
      commands: Vec::new(),
      dispatches: Vec::new(),
      written: Vec::new(),
      told: Vec::new(),
      using: None,
      layers: None,
      awake: WakeState::No,
    })
  }

  pub fn press(&mut self, button: &str) -> Result<(), Error> {
    self.go.press(button).map_err(Error::Pressing)
  }

  pub fn hold(&mut self, button: &str) -> Result<(), Error> {
    self.go.hold(button).map_err(Error::Pressing)
  }

  pub fn release(&mut self, button: Option<&str>) -> Result<(), Error> {
    match button {
      Some(button_2) => self.go.release(button_2).map_err(Error::Pressing),
      None => self.go.release_all().map_err(Error::Pressing),
    }
  }

  pub fn thumbstick(&mut self, which: &str, to: Point<f64>) -> Result<(), Error> {
    self.go.thumbstick(which, to).map_err(Error::Pressing)
  }

  pub fn trigger(&mut self, which: &str, amount: TriggerTravel) -> Result<(), Error> {
    self.go.trigger(which, amount).map_err(Error::Pressing)
  }

  pub fn tap(&mut self, at: Point<i32>) -> Result<(), Never> {
    self.go.tap(at)
  }

  pub fn drag(&mut self, from: Point<i32>, to: Point<i32>) -> Result<(), Never> {
    self.go.drag(from, to, 8, DragSeconds(0.0))
  }

  pub fn load_profile(&mut self, name: &str) -> Result<(), Error> {
    self.go.load_profile(name).map_err(Error::Pressing)
  }

  pub fn bound_by(&mut self, table: Table) -> Result<(), Never> {
    let Ok(()) = self.turning.bound_by(table);

    Ok(())
  }

  pub fn set_layers(&mut self, layers: &str) -> Result<(), Error> {
    let read = console_compositor::read(console_compositor::Layers, layers);

    self.layers = match read {
      Ok(layers_2) => Some(layers_2),
      Err(console_compositor::HyprctlError::Json(fault)) => return Err(Error::Layers(fault)),
      Err(_unreadable) => None,
    };

    let Ok(()) = self.reckons();

    Ok(())
  }

  fn reckons(&mut self) -> Result<(), Never> {
    let layers = match self.layers.clone() {
      Some(layers) => layers,
      None => return Ok(()),
    };

    let Ok(seen) = Mode::detect(&layers, self.awake, Focused::SomethingElse);

    self.in_front(seen)
  }

  pub fn awake(&self) -> Result<WakeState, Never> {
    Ok(self.awake)
  }

  pub fn in_front(&mut self, mode: Mode) -> Result<(), Never> {
    let Ok(now_in) = self.turning.held.now_in(mode);

    for what in now_in {
      let Ok(()) = self.keep_effect(what);
    }

    Ok(())
  }

  fn keep_effect(&mut self, what: Effect) -> Result<(), Never> {
    match what {
      Effect::Run(arguments) => self.commands.push(arguments),
      Effect::Dispatch(action) => self.dispatches.push(action),
      Effect::Frame(frame) => self.written.extend(frame),
      Effect::Tell(said) => self.told.push(said),
      Effect::Input(input) => return self.record_input(input),
    }

    Ok(())
  }

  fn record_input(
    &mut self,
    input: console_input_controller::effect::InputNotice,
  ) -> Result<(), Never> {
    match input {
      console_input_controller::effect::InputNotice::Using(on) => self.using = Some(on),
      console_input_controller::effect::InputNotice::Reconnected(_) => {}
    }

    Ok(())
  }

  pub fn mode(&self) -> Result<Mode, Never> {
    Ok(self.turning.held.mode)
  }

  pub fn input_handling(&self) -> Result<InputHandling, Never> {
    let Ok(mode) = self.mode();

    mode.input_handling()
  }

  pub fn settle(&mut self, turns: u32) -> Result<(), Never> {
    for _ in 0..turns {
      let Ok(()) = self.one_turn();
    }

    Ok(())
  }

  fn one_turn(&mut self) -> Result<(), Never> {
    let Ok(devices) = self.go.devices_mut();
    let mut plug = Plug { devices };
    let Ok(turned) = self.turning.turn(&mut plug, self.now);

    for what in turned {
      let Ok(()) = self.apply_turn(what);
    }

    let Ok(wake) = self.turning.wake();
    let Ok(step) = Self::waited(wake);
    self.now.since_boot.0 += step;

    Ok(())
  }

  fn apply_turn(&mut self, what: Effect) -> Result<(), Never> {
    match what {
      Effect::Tell(said) => self.hear(said),
      other @ (Effect::Run(_) | Effect::Dispatch(_) | Effect::Frame(_) | Effect::Input(_)) => {
        self.keep_effect(other)
      }
    }
  }

  fn hear(&mut self, said: console_input_home_screen::PadInput) -> Result<(), Never> {
    self.told.push(said);
    self.awake = match said {
      console_input_home_screen::PadInput::Back => WakeState::No,
      console_input_home_screen::PadInput::Up
      | console_input_home_screen::PadInput::Down
      | console_input_home_screen::PadInput::Left
      | console_input_home_screen::PadInput::Right
      | console_input_home_screen::PadInput::Pressed
      | console_input_home_screen::PadInput::More
      | console_input_home_screen::PadInput::Again
      | console_input_home_screen::PadInput::Payload
      | console_input_home_screen::PadInput::Off => WakeState::Yes,
    };

    self.reckons()
  }

  fn waited(wake: Wake) -> Result<f64, Never> {
    Ok(match wake {
      Wake::Within(seconds) => seconds.min(POLL),
      Wake::OnInput => POLL,
    })
  }

  pub fn commands(&self) -> Result<&[Vec<String>], Never> {
    Ok(&self.commands)
  }

  pub fn ran(&mut self, wanted: &[&[&str]]) -> CheckResult {
    let Ok(()) = self.settle(TURNS);
    let ran = &self.commands;

    same(ran, wanted, || format!("it ran {ran:?}"))
  }

  pub fn dispatches(&self) -> Result<&[CompositorAction], Never> {
    Ok(&self.dispatches)
  }

  pub fn written(&self) -> Result<&[Output], Never> {
    Ok(&self.written)
  }

  pub fn names(&self) -> Result<Vec<String>, Never> {
    Ok(
      self
        .commands
        .iter()
        .flat_map(|arguments| arguments.first())
        .map(|program| match program.rsplit('/').next() {
          Some(named) => named.to_string(),
          None => program.clone(),
        })
        .collect(),
    )
  }

  pub fn profile(&self) -> Result<&str, Never> {
    self.go.profile_name()
  }

  pub fn wrote(&self, kind: EventType, code: u16) -> Result<i32, Never> {
    Ok(
      self
        .written
        .iter()
        .reject(|out| (&out.kind, &out.code) != (&kind, &code))
        .map(|out| out.value)
        .sum(),
    )
  }

  pub fn check_sent(&self, kind: EventType, code: u16, value: i32) -> Result<Ready, Never> {
    let found = self
      .written
      .iter()
      .any(|out| (&out.kind, &out.code, &out.value) == (&kind, &code, &value));

    Ok(Ready::from(found))
  }

  pub fn fresh(&mut self) -> Result<(), Never> {
    self.commands.clear();
    self.dispatches.clear();
    self.written.clear();
    self.told.clear();

    Ok(())
  }

  pub fn pad_inputs(&self) -> Result<&[console_input_home_screen::PadInput], Never> {
    Ok(&self.told)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_input_event_devices::RelativeAxisCode;
  use std::error::Error;

  fn names(here: &Here) -> Result<Vec<String>, Never> {
    let Ok(names) = here.names();

    Ok(names)
  }

  fn wrote(here: &Here, kind: EventType, code: u16) -> Result<i32, Never> {
    let Ok(wrote) = here.wrote(kind, code);

    Ok(wrote)
  }

  fn commands(here: &Here) -> Result<Vec<Vec<String>>, Never> {
    let Ok(commands) = here.commands();

    Ok(commands.to_vec())
  }

  #[test]
  fn a_press_reaches_the_daemon_and_comes_out_as_what_it_runs() -> Result<(), Box<dyn Error>> {
    let mut here = Here::new()?;
    here.press("left-paddle-top")?;
    let Ok(()) = here.settle(TURNS);
    let Ok(names) = names(&here);

    assert_eq!(names, ["launcher"]);

    Ok(())
  }

  #[test]
  fn a_stick_held_over_turns_of_the_loop_turns_the_wheel() -> Result<(), Box<dyn Error>> {
    let mut here = Here::new()?;
    here.thumbstick("right-stick", Point { x: 0.0, y: -1.0 })?;
    let Ok(()) = here.settle(12);
    let Ok(turned) = wrote(&here, EventType::RELATIVE, RelativeAxisCode::REL_WHEEL.0);

    assert!(turned > 0);

    Ok(())
  }

  #[test]
  fn a_fresh_stage_remembers_nothing() -> Result<(), Box<dyn Error>> {
    let mut here = Here::new()?;
    here.press("left-paddle-top")?;
    let Ok(()) = here.settle(TURNS);
    let Ok(()) = here.fresh();
    let Ok(commands) = commands(&here);

    assert!(commands.is_empty());
    assert_eq!(
      wrote(&here, EventType::RELATIVE, RelativeAxisCode::REL_WHEEL.0),
      Ok(0)
    );

    Ok(())
  }
}
