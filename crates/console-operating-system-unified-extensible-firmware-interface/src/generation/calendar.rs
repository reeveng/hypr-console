//! A per-login test clock. The HPET advances independently of adjustments
//! to civil time. Due reminders are claimed on the next Calendar visit.
use super::{Never, Root, line, shortcuts::CalendarAction};
use crate::high_precision_timer::{Clock, Counter, Unavailable};
use console_core_state_machine::portable::Effect;
use console_core_time::Duration;
use console_operating_system_consoleos::{
  calendar::{Calendar, Utc},
  wall_clock::{UnixTime, WallClock},
};
mod reminders;

use reminders::{DAY, Due, Reminders};

const FEBRUARY_28: Duration = Duration::from_secs(1_709_078_400);

pub(super) struct Agenda {
  root: Option<Root>,
  test: Option<Running>,
}

struct Running {
  clock: Clock,
  started: u64,
  epoch: Duration,
  reminders: Reminders,
}

struct Sample(Duration);

impl WallClock for Sample {
  fn now(&self) -> Result<UnixTime, Never> {
    Ok(UnixTime::SinceEpoch(self.0))
  }
}

impl Agenda {
  pub(super) fn new(root: Option<Root>) -> Result<Self, Never> {
    Ok(Self { root, test: None })
  }

  pub(super) fn forget(&mut self) -> Result<(), Never> {
    self.test = None;
    Ok(())
  }

  pub(super) fn handle(&mut self, command: CalendarAction) -> Result<(), Never> {
    match self.act(command) {
      Ok(()) => Ok(()),
      Err(Unavailable) => line(format_args!("Test clock unavailable")),
    }
  }

  fn act(&mut self, command: CalendarAction) -> Result<(), Unavailable> {
    let running = match &mut self.test {
      Some(active) => active,
      None => {
        let clock = Running::start(self.root)?;
        self.test.insert(clock)
      }
    };
    let relative = running.elapsed()?;
    running.apply(command, relative)
  }
}

impl Running {
  fn start(root: Option<Root>) -> Result<Self, Unavailable> {
    let mut table = root.ok_or(Unavailable)?;
    let mut clock = Clock::start().run(&mut table)?;
    let Ok(started) = Counter::sample().run(&mut clock.counter);
    Ok(Self {
      clock,
      started,
      epoch: FEBRUARY_28,
      reminders: Reminders::default(),
    })
  }

  fn elapsed(&mut self) -> Result<Duration, Unavailable> {
    let Ok(now) = Counter::sample().run(&mut self.clock.counter);
    let elapsed = now.checked_sub(self.started).ok_or(Unavailable)?;
    let nanoseconds = self.clock.counter.elapsed_ns(elapsed)?;
    Ok(Duration::from_nanos(nanoseconds))
  }

  fn apply(&mut self, command: CalendarAction, relative: Duration) -> Result<(), Unavailable> {
    let civil = self.civil_time(command, relative)?;
    show_date(civil)?;
    let due = self
      .reminders
      .claim(relative, civil)
      .map_err(|_stale| Unavailable)?;
    let Ok(()) = announce(due);
    self.finish(command, civil)
  }

  fn civil_time(
    &mut self,
    command: CalendarAction,
    relative: Duration,
  ) -> Result<Duration, Unavailable> {
    match command {
      CalendarAction::Advance => {
        let next = self.epoch.checked_add(DAY).ok_or(Unavailable)?;
        self.epoch = next;
      }
      CalendarAction::Arm | CalendarAction::Visit => {}
    }

    self.epoch.checked_add(relative).ok_or(Unavailable)
  }

  fn finish(&mut self, command: CalendarAction, civil: Duration) -> Result<(), Unavailable> {
    let Ok(()) = match command {
      CalendarAction::Arm => {
        self.reminders.arm(civil).map_err(|_range| Unavailable)?;
        line(format_args!("Timer in six seconds. Alarm one day later"))
      }
      CalendarAction::Visit | CalendarAction::Advance => line(format_args!(
        "K: Refresh | T: Set timer and alarm | D: Advance one day"
      )),
    };
    Ok(())
  }
}

fn show_date(civil: Duration) -> Result<(), Unavailable> {
  let date = Utc(Sample(civil)).today().map_err(|_range| Unavailable)?;
  let Ok(()) = line(format_args!(
    "Test calendar UTC {:04}-{:02}-{:02}",
    date.year, date.month, date.day
  ));
  Ok(())
}

fn announce(due: Due) -> Result<(), Never> {
  match due {
    Due::Neither => Ok(()),
    Due::Timer => line(format_args!("Relative timer expired")),
    Due::Alarm => line(format_args!("Calendar reminder due")),
    Due::Both => {
      let Ok(()) = line(format_args!("Relative timer expired"));
      line(format_args!("Calendar reminder due"))
    }
  }
}
