use std::io;
use std::os::fd::AsFd;
use std::os::unix::net::UnixDatagram;

use console_bus::connection::{Deferred, LocalBus};
use console_compositor::{LocalCompositor, socket::Connection};
use console_concurrency::HostWorkers;
use console_core_never::Never;
use console_core_parallel_execution::{Worker, Workers};
use console_events_client::subscription::{self, Subscriptions};
use console_lock_screen::idle::policy::{Input, Request, Session, Timer};
use console_lock_screen::idle::service::{self, Host, Work};
use console_lock_screen::idle::{self, Action, Profile};
use console_lock_screen::{LocalPreferences, LockScreen, Preferences};
use console_operating_system_battery::{Battery, power_source};
use console_operating_system::battery::LocalBattery;
use console_operating_system::{Effect, run_shared, unix_datagram};
use console_program_contract::EventGroup;
use console_readiness::LocalServiceManager;
use console_operating_system::wayland::LocalWayland;

mod actions;
mod bus;
mod seat;

use actions::{Actions, LocalCommands, SleepDelay};
use bus::{Login, ScreenSaver};
use seat::Seat;

type Failure = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Failure>;

pub(super) trait Services {
  type Preferences: Preferences;
  type Battery: Battery;
  type Delay;

  fn seat(&mut self) -> Result<Seat>;

  fn login(&mut self) -> Result<(Login, console_lock_screen::idle::policy::Inhibition)>;

  fn screen_saver(&mut self) -> Result<Option<ScreenSaver>>;

  fn power_watch(&mut self) -> io::Result<PowerWatch>;

  fn battery(&mut self) -> &mut Self::Battery;

  fn preferences(&mut self) -> &mut Self::Preferences;

  fn actions(&mut self) -> io::Result<Actions>;

  fn delay_sleep(&mut self) -> io::Result<Self::Delay>;

  fn ready(&mut self) -> io::Result<()>;
}

pub(super) struct LocalServices {
  wayland: LocalWayland,
  bus: LocalBus,
  power: (
    unix_datagram::LocalDatagrams,
    subscription::LocalSubscriptions,
    HostWorkers,
  ),
  battery: LocalBattery,
  preferences: LocalPreferences,
  actions: (HostWorkers, LocalCommands),
  manager: LocalServiceManager,
}

impl Default for LocalServices {
  fn default() -> Self {
    Self {
      wayland: LocalWayland,
      bus: LocalBus,
      power: (
        unix_datagram::LocalDatagrams,
        subscription::LocalSubscriptions,
        HostWorkers,
      ),
      battery: LocalBattery,
      preferences: LocalPreferences::default(),
      actions: (HostWorkers, LocalCommands),
      manager: LocalServiceManager,
    }
  }
}

impl Services for LocalServices {
  type Preferences = LocalPreferences;
  type Battery = LocalBattery;
  type Delay = SleepDelay;

  fn seat(&mut self) -> Result<Seat> {
    let Ok(control) = LocalCompositor::default().native_control();

    Seat::connect(control).run(&mut self.wayland)
  }

  fn login(&mut self) -> Result<(Login, console_lock_screen::idle::policy::Inhibition)> {
    Login::connect().run(&mut self.bus)
  }

  fn screen_saver(&mut self) -> Result<Option<ScreenSaver>> {
    ScreenSaver::connect().run(&mut self.bus)
  }

  fn power_watch(&mut self) -> io::Result<PowerWatch> {
    PowerWatch::start().run(&mut self.power)
  }

  fn battery(&mut self) -> &mut Self::Battery {
    &mut self.battery
  }

  fn preferences(&mut self) -> &mut Self::Preferences {
    &mut self.preferences
  }

  fn actions(&mut self) -> io::Result<Actions> {
    Actions::start().run(&mut self.actions)
  }

  fn delay_sleep(&mut self) -> io::Result<Self::Delay> {
    SleepDelay::hold()
  }

  fn ready(&mut self) -> io::Result<()> {
    console_readiness::ready().run(&mut self.manager)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn run<Dependency: Services>() -> impl Effect<(), Failure, Dependency> {
  |services: &mut Dependency| run_with(services)
}

fn run_with(services: &mut impl Services) -> Result<()> {
  let mut seat = services.seat()?;
  let (login, logind_idle) = services.login()?;
  let screen_saver = services.screen_saver()?;
  let power = services.power_watch()?;
  let Ok(source) = power_source().run(services.battery());
  let Ok(config) = Configuration::read().run(services.preferences());
  seat.reset(&config.timers)?;
  let input = Input {
    power: Profile::from(source),
    lock_before_sleep: config.suspend_lock,
    logind_idle,
  };
  let actions = services.actions()?;
  let host = Serving {
    seat,
    login,
    screen_saver,
    delay: None,
    actions,
    config,
    services,
    power,
  };
  service::serve(input)
    .provide_scoped(
      move |_: &mut ()| Ok(host),
      |_, running, outcome| {
        let Ok(()) = running.actions.close();
        outcome
      },
    )
    .run(&mut ())
    .map_err(Failure::from)
}

struct Configuration {
  timers: Vec<(Timer, u32)>,
  suspend_lock: LockScreen,
}

impl Configuration {
  #[must_use = "this effect does nothing until it is run"]
  fn read<Dependency: Preferences>() -> impl Effect<Self, Never, Dependency> {
    |preferences: &mut Dependency| Self::read_with(preferences)
  }

  fn read_with(preferences: &mut impl Preferences) -> core::result::Result<Self, Never> {
    let mut timers = Vec::new();

    let Ok(available) = console_lock_screen::current().run(preferences);

    for profile in Profile::ALL {
      'action: for action in Action::ALL {
        match (action, available) {
          (Action::Lock, LockScreen::Off) => continue 'action,
          (Action::Dim | Action::Blank | Action::Suspend, _) | (Action::Lock, LockScreen::On) => {
          }
        }

        let Ok(delay) = action.delay(profile).run(preferences);
        let Ok(millis) = delay.milliseconds();
        timers.extend(millis.map(|ms| (Timer { action, profile }, ms)));
      }
    }

    let suspend_lock = match available {
      LockScreen::On => {
        let Ok(choice) = idle::on_suspend().run(preferences);
        choice
      }
      LockScreen::Off => LockScreen::Off,
    };

    Ok(Self {
      timers,
      suspend_lock,
    })
  }
}

struct Serving<'a, Dependency: Services> {
  seat: Seat,
  login: Login,
  screen_saver: Option<ScreenSaver>,
  actions: Actions,
  delay: Option<Dependency::Delay>,
  config: Configuration,
  services: &'a mut Dependency,
  power: PowerWatch,
}

impl<Dependency: Services> Host for Serving<'_, Dependency> {
  type Error = Failure;

  fn ready(&mut self) -> Result<()> {
    self.services.ready().map_err(Failure::from)
  }

  fn wait(&mut self) -> Result<()> {
    let Ok(login) = self.login.incoming.deferred();
    let screen_saver = self.screen_saver.as_ref().map(|bus| {
      let Ok(deferred) = bus.incoming.deferred();

      deferred
    });

    match (login, screen_saver) {
      (Deferred::Ready, _) | (Deferred::Empty, Some(Deferred::Ready)) => Ok(()),
      (Deferred::Empty, Some(Deferred::Empty) | None) => {
        let mut descriptors = vec![self.login.incoming.as_fd(), self.power.reader.as_fd()];
        descriptors.extend(self.screen_saver.as_ref().map(|bus| bus.incoming.as_fd()));

        self.seat.wait(&descriptors)
      }
    }
  }

  fn next_login(&mut self) -> Result<Option<Request>> {
    self.login.next()
  }

  fn next_screen_saver(&mut self, session: Session) -> Result<Option<Request>> {
    match self.screen_saver.as_mut() {
      Some(bus) => bus.next(session),
      None => Ok(None),
    }
  }

  fn next_power(&mut self) -> Result<Option<Request>> {
    self
      .power
      .next()
      .run(self.services.battery())
      .map_err(Failure::from)
  }

  fn seat_requests(&mut self) -> core::result::Result<Vec<Request>, Never> {
    self.seat.take()
  }

  fn schedule(&mut self, work: Work) -> Result<()> {
    let scheduled = match work {
      Work::Display(next) => self.actions.display(next),
      Work::StartLock => self.actions.lock(),
      Work::Suspend => self.actions.suspend(),
    };

    scheduled.map_err(Failure::from)
  }

  fn hold_sleep_delay(&mut self) -> Result<()> {
    match self.delay.as_ref() {
      Some(_held) => Ok(()),
      None => {
        let delay = self.services.delay_sleep()?;
        self.delay = Some(delay);

        Ok(())
      }
    }
  }

  fn release_sleep_delay(&mut self) -> core::result::Result<(), Never> {
    self.delay = None;

    Ok(())
  }

  fn reset_timers(&mut self) -> Result<()> {
    self.seat.reset(&self.config.timers)
  }

  fn report_login(&mut self, session: Session) -> Result<()> {
    self.login.report(session)
  }

  fn report_screen_saver(&mut self, session: Session) -> Result<()> {
    match self.screen_saver.as_ref() {
      Some(bus) => bus.report(session),
      None => Ok(()),
    }
  }
}

pub(super) struct PowerWatch {
  reader: UnixDatagram,
  worker: Option<(Subscriptions, Worker)>,
}

impl PowerWatch {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<
    Sockets: unix_datagram::Datagrams,
    Events: subscription::Service,
    Threads: Workers<StartError = io::Error>,
  >() -> impl Effect<Self, io::Error, (Sockets, Events, Threads)> {
    |(sockets, subscriptions, workers): &mut (Sockets, Events, Threads)| {
      Self::start_with(sockets, subscriptions, workers)
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit055_no_unbounded_loop",
    expect(
      explicit055_no_unbounded_loop,
      reason = "dropping the subscriptions owner closes the battery receiver and ends this worker"
    )
  )]
  fn start_with(
    sockets: &mut impl unix_datagram::Datagrams,
    broker: &mut impl subscription::Service,
    workers: &mut impl Workers<StartError = io::Error>,
  ) -> io::Result<Self> {
    use unix_datagram::{DatagramPair, PairMode, pair};

    let DatagramPair {
      receiver: reader,
      sender: writer,
    } = pair(PairMode::Nonblocking).run(sockets)?;
    let Ok(subscription) = subscription::connect(&[EventGroup::Battery]).run(broker);
    let Ok((subscriptions, events)) = subscription.split();
    let worker = workers.start("idle-power".to_owned(), move || {
      for _event in events {
        match run_shared(unix_datagram::send(b"p"), &writer) {
          Ok(()) => {}
          Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
            ::core::cmp::Ordering::Equal => continue,
            ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
              console_core_logging::warn!("Could not forward a power-source change: {fault}");
              break;
            }
          },
        }
      }
    })?;

    Ok(Self {
      reader,
      worker: Some((subscriptions, worker)),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn next<Dependency: Battery>(&self) -> impl Effect<Option<Request>, io::Error, Dependency> {
    move |battery: &mut Dependency| match run_shared(
      unix_datagram::receive(&mut [0]),
      &self.reader,
    ) {
      Ok(_size) => {
        let Ok(source) = power_source().run(battery);

        Ok(Some(Request::Power(Profile::from(source))))
      }
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
        ::core::cmp::Ordering::Equal => Ok(None),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
      },
    }
  }
}

impl Drop for PowerWatch {
  fn drop(&mut self) {
    match self.worker.take() {
      Some((subscriptions, worker)) => {
        drop(subscriptions);

        match worker.join() {
          Ok(()) => {}
          Err(_panicked) => {
            console_core_logging::warn!("The idle power watcher stopped unexpectedly")
          }
        }
      }
      None => {}
    }
  }
}
