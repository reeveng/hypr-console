//! The bar over the ring, at the edge: what it reads off the machine, and what
//! a press on it runs.
//!
//! **Sleep and Shut Down are the greeter's own to ask for.** logind lets the
//! session that is in front put the machine to sleep or stop it, and the
//! greeter's session is the one in front before anybody logs in. That is how
//! GDM's and LightDM's login screens do it, and it keeps the login window --
//! the one that runs as root -- to the one question of who may come in. Over a
//! lock the same calls are the person's, for the same reason.
//!
//! **The sound is whoever's sound server answers.** Over a lock it is the
//! person's. Before a login it is the greeter account's, which a machine may
//! never have started, and a sound nobody answered for is left off the bar
//! rather than drawn silent.
//!
//! What is read again waits for the minute to turn, because the clock is the
//! one thing on the bar that moves on its own and the battery is read with it.
//! A step of the volume reads the sound again as soon as it is taken, because a
//! person is looking at the figure to see whether it moved.

use console_core_computer_concepts::Equality;
use std::io;
use std::process::{Command, ExitStatus, Stdio};

use console_core_never::Never;
use console_operating_system_battery::charge;
use console_operating_system::battery::LocalBattery;
use console_program_lifetime::{Effect, wait_for_exit};
use console_status_bar::clock::{self, Standing};
use console_status_bar::lock_screen::{LockScreenBarEffect, LockScreenBarEvent, READ};
use console_status_bar::reading::{Reading, StatusItem, read_level};

use crate::greeting::GreeterEvent;

pub trait GreeterBar {
  fn time(&mut self) -> Result<String, Never>;

  fn minute(&mut self) -> Result<Standing, Never>;

  fn read(&mut self, item: StatusItem) -> Result<Option<Reading>, Never>;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;
}

pub struct LocalBar;

impl LocalBar {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl GreeterBar for LocalBar {
  fn time(&mut self) -> Result<String, Never> {
    clock::LocalClock::run(clock::now())
  }

  fn minute(&mut self) -> Result<Standing, Never> {
    clock::LocalClock::run(clock::current())
  }

  fn read(&mut self, item: StatusItem) -> Result<Option<Reading>, Never> {
    read(item)
  }

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }
}

fn read(item: StatusItem) -> Result<Option<Reading>, Never> {
  match item {
    StatusItem::Sound => read_level(),
    StatusItem::Battery | StatusItem::Bluetooth | StatusItem::Network => {
      item.reading(|| LocalBattery::run(charge())).map(Some)
    }
  }
}

fn told(asked: LockScreenBarEvent) -> Result<GreeterEvent, Never> {
  Ok(GreeterEvent::Bar(asked))
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_all<Dependency: GreeterBar>() -> impl Effect<Vec<GreeterEvent>, Never, Dependency> {
  |bar: &mut Dependency| readings(bar)
}

fn readings(bar: &mut impl GreeterBar) -> Result<Vec<GreeterEvent>, Never> {
  let Ok(now) = bar.time();
  let Ok(ticked) = told(LockScreenBarEvent::Ticked(now));
  let mut read_out = vec![ticked];

  for item in READ {
    let Ok(reading) = bar.read(item);
    let Ok(said) = told(LockScreenBarEvent::Read(item, reading));

    read_out.push(said);
  }

  Ok(read_out)
}

#[must_use = "this effect does nothing until it is run"]
pub fn again<Dependency: GreeterBar>(
  was: Standing,
) -> impl Effect<(Standing, Vec<GreeterEvent>), Never, Dependency> {
  move |bar: &mut Dependency| {
    let Ok(now) = bar.minute();

    match Equality::from(now == was) {
      Equality::Equal => Ok((now, Vec::new())),
      Equality::Unequal => {
        let Ok(read_out) = read_all().run(bar);

        Ok((now, read_out))
      }
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit093_no_inherited_environment",
  allow(
    explicit093_no_inherited_environment,
    reason = "the volume command reaches the person's sound server through the environment the greeter was started with, so a cleared environment would leave it unable to find one"
  )
)]
fn ran(mut command: Command, bar: &mut impl GreeterBar) -> Result<(), Never> {
  command.stdin(Stdio::null()).stdout(Stdio::null());

  match bar.wait(&mut command) {
    Ok(status) => match status.code() {
      Some(0) => {}
      Some(_) | None => console_core_logging::warn!("{command:?} ended {status}"),
    },
    Err(why) => console_core_logging::warn!("{command:?} would not start: {why}"),
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub fn carried<Dependency: GreeterBar>(
  effect: LockScreenBarEffect,
) -> impl Effect<Vec<GreeterEvent>, Never, Dependency> {
  move |bar: &mut Dependency| match effect {
    LockScreenBarEffect::Volume(volume) => {
      let Ok(command) = volume.command();
      let Ok(()) = ran(command, bar);

      Ok(Vec::new())
    }
    LockScreenBarEffect::Power(power) => {
      let Ok(command) = power.command();
      let Ok(()) = ran(command, bar);

      Ok(Vec::new())
    }
    LockScreenBarEffect::Read(item) => {
      let Ok(reading) = bar.read(item);
      let Ok(said) = told(LockScreenBarEvent::Read(item, reading));

      Ok(vec![said])
    }
  }
}
