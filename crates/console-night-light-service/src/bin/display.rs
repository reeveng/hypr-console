//! Apply a complete color-transform batch after a clock or output change.
//!
//! A commit resets omitted outputs to identity, so hotplug also resends the
//! current transform to the outputs that were already present.

use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use std::cmp::Ordering;
use std::collections::{BTreeMap, btree_map::Entry};
use std::io;
use std::os::fd::AsFd;

use crate::temperature::{Curve, Temperature, curve, schedule};
use console_core_color::temperature::white_balance;
use console_core_iteration::iterate;
use console_core_never::Never;
use console_core_time::Effect;
use console_device_preferences::Store;
use console_operating_system::systemd::readiness::ServiceManager;
use console_operating_system::timer::Timers;
use console_operating_system::wayland::Connections;
use console_operating_system::wayland::client::globals::{
  Global, GlobalList, GlobalListContents,
};
use console_operating_system::wayland::client::protocol::{wl_output, wl_registry};
use console_operating_system::wayland::client::{
  Connection, EventQueue, Proxy, QueueHandle, delegate_noop,
};
use console_operating_system::wayland::color_transform::hyprland_ctm_control_manager_v1::{
  self, HyprlandCtmControlManagerV1,
};
use console_operating_system::wayland::{registry, waiting};
use console_operating_system_atomic_writes::Reader;
use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_wall_clock::WallClock;

use super::clock::MinuteTimer;

enum Manager {
  Hyprland(HyprlandCtmControlManagerV1),
  Console(std::path::PathBuf),
}

pub fn native_control() -> Result<Option<std::path::PathBuf>, Never> {
  use console_compositor::socket::Connection;
  console_compositor::LocalCompositor::default().native_control()
}

pub enum Look {
  Warm,
  Scheduled,
  Fixed(Temperature),
}

pub struct GammaPercent(pub u32);

#[path = "display/transforms.rs"]
mod transforms;
use console_core_state_machine::SingleEffectMachine;
use transforms::{Request, State, Transforms, Work};

struct Outputs {
  active: BTreeMap<u32, wl_output::WlOutput>,
  state: State,
}

impl Outputs {
  fn remove(&mut self, name: u32) -> Result<(), Never> {
    match self.active.remove(&name) {
      Some(output) => {
        let Ok(()) = self.changed();

        match output.version().cmp(&3) {
          Ordering::Equal | Ordering::Greater => output.release(),
          Ordering::Less => {}
        }
      }
      None => {}
    }

    Ok(())
  }

  fn update(&mut self, request: Request) -> Result<Option<Work>, Never> {
    let Ok(turn) = Transforms::handle(self.state, request);
    self.state = turn.state;
    Ok(turn.effect)
  }

  fn changed(&mut self) -> Result<(), Never> {
    let Ok(_) = self.update(Request::OutputsChanged);
    Ok(())
  }

  fn add(
    &mut self,
    registry: &wl_registry::WlRegistry,
    hand: &QueueHandle<Self>,
    global: &Global,
  ) -> Result<(), Never> {
    let output_interface = wl_output::WlOutput::interface().name;

    match global.interface.as_str().cmp(output_interface) {
      Ordering::Equal => match self.active.entry(global.name) {
        Entry::Vacant(slot) => {
          let output = registry.bind(global.name, global.version.min(3), hand, ());
          let _bound = slot.insert(output);
          let Ok(()) = self.changed();
        }
        Entry::Occupied(_) => {}
      },
      Ordering::Less | Ordering::Greater => {}
    }

    Ok(())
  }

  fn apply(&mut self, manager: &Manager, matrix: [f64; 3]) -> io::Result<()> {
    match manager {
      Manager::Console(at) => {
        console_compositor::native::LocalDatagrams::run(
          console_compositor::native::set_color_gains(at, matrix),
        )
        .map_err(io::Error::other)?;
      }
      Manager::Hyprland(control) => {
        let [red, green, blue] = matrix;

        for output in self.active.values() {
          control.set_ctm_for_output(output, red, 0.0, 0.0, 0.0, green, 0.0, 0.0, 0.0, blue);
        }

        control.commit();
      }
    }

    let Ok(_) = self.update(Request::Committed);

    Ok(())
  }
}

delegate_dispatch!(Outputs: [wl_registry::WlRegistry: GlobalListContents] => QueueEvents);

impl HandleEvent<wl_registry::WlRegistry, GlobalListContents> for Outputs {
  fn event(
    state: &mut Self,
    registry: &wl_registry::WlRegistry,
    event: wl_registry::Event,
    _globals: &GlobalListContents,
    hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = console_operating_system::wayland::heard::registry(event);

    match heard {
      console_operating_system::wayland::heard::Registry::Global {
        name,
        interface,
        version,
      } => {
        let Ok(()) = state.add(
          registry,
          hand,
          &Global {
            name,
            interface,
            version,
          },
        );
      }
      console_operating_system::wayland::heard::Registry::GlobalRemove { name } => {
        let Ok(()) = state.remove(name);
      }
      console_operating_system::wayland::heard::Registry::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Outputs: [HyprlandCtmControlManagerV1: ()] => QueueEvents);

impl HandleEvent<HyprlandCtmControlManagerV1, ()> for Outputs {
  fn event(
    state: &mut Self,
    _manager: &HyprlandCtmControlManagerV1,
    event: hyprland_ctm_control_manager_v1::Event,
    _data: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      hyprland_ctm_control_manager_v1::Event::Blocked => {
        let Ok(_) = state.update(Request::Blocked);
      }
      _ => {}
    }

    Ok(())
  }
}

delegate_noop!(Outputs: ignore wl_output::WlOutput);

fn matrix(temperature: Temperature, gamma: &GammaPercent) -> Result<[f64; 3], Never> {
  let gains = match temperature {
    Temperature::Neutral => [1.0; 3],
    Temperature::Kelvin(kelvin) => {
      let Ok(white) = white_balance(kelvin);

      white
    }
  };

  let factor = f64::from(gamma.0) / 100.0;

  Ok(gains.map(|gain| gain * factor))
}

pub struct Services<Wayland, Readiness, TimerService, Settings, Files> {
  pub wayland: Wayland,
  pub readiness: Readiness,
  pub timers: TimerService,
  pub location: (Settings, Files),
}

#[must_use = "run this effect to apply Night Light and handle display events"]
pub fn run<
  Wayland: Connections,
  Readiness: ServiceManager,
  TimerService: Timers + WallClock,
  Settings: Store,
  Files: FileSystem + Reader,
>(
  look: Look,
  gamma: GammaPercent,
) -> impl Effect<
  (),
  Box<dyn std::error::Error>,
  Services<Wayland, Readiness, TimerService, Settings, Files>,
> {
  move |services: &mut Services<Wayland, Readiness, TimerService, Settings, Files>| {
    run_with(look, gamma, services)
  }
}

fn hyprland_manager(
  globals: &GlobalList,
  hand: &QueueHandle<Outputs>,
) -> Result<Manager, Box<dyn std::error::Error>> {
  let bound = globals
    .bind::<HyprlandCtmControlManagerV1, _, _>(hand, 1..=2, ())
    .map_err(|fault| {
      io::Error::other(format!(
        "Hyprland color transforms are unavailable: {fault}"
      ))
    })?;

  Ok(Manager::Hyprland(bound))
}

fn manager_of(
  globals: &GlobalList,
  hand: &QueueHandle<Outputs>,
) -> Result<Manager, Box<dyn std::error::Error>> {
  let Ok(native) = native_control();

  match native {
    Some(at) => Ok(Manager::Console(at)),
    None => hyprland_manager(globals, hand),
  }
}

fn scheduled(
  fallback: &Curve,
  timers: &mut (impl Timers + WallClock),
  location: &mut (impl Store, impl FileSystem + Reader),
) -> Result<(Temperature, Option<MinuteTimer>), Box<dyn std::error::Error>> {
  let clock = MinuteTimer::new().run(timers)?;
  let now = clock.arm().run(timers)?;
  let Ok(temperature) = schedule::temperature(fallback, now).run(location);

  Ok((temperature, Some(clock)))
}

fn temperature_of(
  look: Look,
  fallback: &Curve,
  timers: &mut (impl Timers + WallClock),
  location: &mut (impl Store, impl FileSystem + Reader),
) -> Result<(Temperature, Option<MinuteTimer>), Box<dyn std::error::Error>> {
  match look {
    Look::Warm => Ok((Temperature::Kelvin(fallback.settings.night), None)),
    Look::Fixed(temperature) => Ok((temperature, None)),
    Look::Scheduled => scheduled(fallback, timers, location),
  }
}

fn bind_outputs(
  outputs: &mut Outputs,
  globals: &GlobalList,
  hand: &QueueHandle<Outputs>,
) -> Result<(), Never> {
  for global in globals.contents().clone_list() {
    let Ok(()) = outputs.add(globals.registry(), hand, &global);
  }

  Ok(())
}

fn open_display(
  wayland: &mut impl Connections,
  look: Look,
  gamma: GammaPercent,
  timers: &mut (impl Timers + WallClock),
  location: &mut (impl Store, impl FileSystem + Reader),
) -> Result<Display, Box<dyn std::error::Error>> {
  let connection = console_operating_system::wayland::connect().run(wayland)?;
  let (globals, mut queue) = registry::queue::<Outputs>(&connection)?;
  let hand = queue.handle();
  let manager = manager_of(&globals, &hand)?;
  let Ok(settings) = console_night_light_client::SCHEDULE
    .current()
    .run(&mut location.0);
  let Ok(fallback) = curve(settings);
  let (temperature, clock) = temperature_of(look, &fallback, timers, location)?;
  let Ok(initial) = Transforms::initialize(&temperature, None);
  let mut outputs = Outputs {
    active: BTreeMap::new(),
    state: initial.state,
  };

  let Ok(()) = bind_outputs(&mut outputs, &globals, &hand);

  let _events = queue.roundtrip(&mut outputs)?;

  Ok(Display {
    connection,
    queue,
    outputs,
    manager,
    fallback,
    gamma,
    clock,
  })
}

fn prepare(
  display: &mut Display,
  timers: &mut (impl Timers + WallClock),
  location: &mut (impl Store, impl FileSystem + Reader),
  readiness: &mut impl ServiceManager,
) -> Result<(), Box<dyn std::error::Error>> {
  display.refresh(timers, location)?;
  let _applied = display.queue.roundtrip(&mut display.outputs)?;
  console_operating_system::systemd::readiness::ready().run(readiness)?;

  Ok(())
}

fn stepped<State>(
  state: State,
  turned: io::Result<()>,
) -> Result<console_core_iteration::Step<State, io::Result<()>>, Never> {
  Ok(match turned {
    Ok(()) => console_core_iteration::Step::Again(state),
    Err(fault) => console_core_iteration::Step::Halt(Err(fault)),
  })
}

fn run_with(
  look: Look,
  gamma: GammaPercent,
  services: &mut Services<
    impl Connections,
    impl ServiceManager,
    impl Timers + WallClock,
    impl Store,
    impl FileSystem + Reader,
  >,
) -> Result<(), Box<dyn std::error::Error>> {
  let Services {
    wayland,
    readiness,
    timers,
    location,
  } = services;
  let mut display = open_display(wayland, look, gamma, timers, location)?;

  prepare(&mut display, timers, location, readiness)?;

  let finished: io::Result<()> = iterate(
    (display, timers, location),
    |(mut current, active_timers, active_location)| {
      let turned = current.next(active_timers, active_location);

      stepped((current, active_timers, active_location), turned)
    },
  )?;
  finished?;

  Ok(())
}

struct Display {
  connection: Connection,
  queue: EventQueue<Outputs>,
  outputs: Outputs,
  manager: Manager,
  fallback: Curve,
  gamma: GammaPercent,
  clock: Option<MinuteTimer>,
}

impl Display {
  fn clock_tick(&self, timers: &mut (impl Timers + WallClock)) -> io::Result<Option<i64>> {
    match self.clock.as_ref() {
      Some(timer) => timer.tick().run(timers),
      None => Ok(None),
    }
  }

  fn follow_work(
    &mut self,
    work: Option<Work>,
    location: &mut (impl Store, impl FileSystem + Reader),
  ) -> Result<Option<Work>, Never> {
    Ok(match work {
      Some(Work::Resolve(now)) => {
        let Ok(temperature) = schedule::temperature(&self.fallback, now).run(location);
        let Ok(commit) = self
          .outputs
          .update(Request::ScheduledTemperature(temperature));

        commit
      }
      other @ (None | Some(Work::Commit(_) | Work::Stop)) => other,
    })
  }

  fn carry_out(&mut self, next: Option<Work>) -> io::Result<()> {
    match next {
      Some(Work::Commit(temperature)) => {
        let Ok(gains) = matrix(temperature, &self.gamma);

        self.outputs.apply(&self.manager, gains)
      }
      Some(Work::Stop) => Err(io::Error::other(
        "another client controls Hyprland's color transforms",
      )),
      None | Some(Work::Resolve(_)) => Ok(()),
    }
  }

  fn refresh(
    &mut self,
    timers: &mut (impl Timers + WallClock),
    location: &mut (impl Store, impl FileSystem + Reader),
  ) -> io::Result<()> {
    let tick = self.clock_tick(timers)?;
    let Ok(work) = self.outputs.update(Request::Refresh(tick));
    let Ok(next) = self.follow_work(work, location);

    self.carry_out(next)
  }

  fn next(
    &mut self,
    timers: &mut (impl Timers + WallClock),
    location: &mut (impl Store, impl FileSystem + Reader),
  ) -> io::Result<()> {
    self.refresh(timers, location)?;
    let timer = self.clock.as_ref().map(AsFd::as_fd);

    console_operating_system::wayland::Effect::run(
      waiting::wait(timer.as_slice(), None),
      &mut waiting::EventDispatch {
        connection: &self.connection,
        queue: &mut self.queue,
        state: &mut self.outputs,
      },
    )
    .map_err(io::Error::from)
  }
}
