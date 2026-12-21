//! Apply a complete color-transform batch after a clock or output change.
//!
//! A commit resets omitted outputs to identity, so hotplug also resends the
//! current transform to the outputs that were already present.

use std::cmp::Ordering;
use std::collections::{BTreeMap, btree_map::Entry};
use std::io;
use std::os::fd::AsFd;

use console_compositor::color_transform::hyprland_ctm_control_manager_v1::{
  self, HyprlandCtmControlManagerV1,
};
use console_core_atomic_writes::Reader;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_color::temperature::white_balance;
use console_core_iteration::iterate;
use console_core_never::Never;
use console_core_time::Effect;
use console_defaults::Store;
use console_night_light::{Step, Temperature, curve, schedule};
use console_operating_system_linux::timer::Timers;
use console_operating_system_wall_clock::WallClock;
use console_readiness::ServiceManager;
use console_wayland::Connections;
use console_wayland::client::globals::{Global, GlobalListContents};
use console_wayland::client::protocol::{wl_output, wl_registry};
use console_wayland::client::{
  Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
};
use console_wayland::{registry, waiting};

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

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Outputs {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "Wayland registry events are non-exhaustive and other events do not alter the output list"
    )
  )]
  fn event(
    state: &mut Self,
    registry: &wl_registry::WlRegistry,
    event: wl_registry::Event,
    _globals: &GlobalListContents,
    _connection: &Connection,
    hand: &QueueHandle<Self>,
  ) {
    match event {
      wl_registry::Event::Global {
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
      wl_registry::Event::GlobalRemove { name } => match state.active.remove(&name) {
        Some(output) => {
          let Ok(()) = state.changed();

          match output.version().cmp(&3) {
            Ordering::Equal | Ordering::Greater => output.release(),
            Ordering::Less => {}
          }
        }
        None => {}
      },
      _ => {}
    }
  }
}

impl Dispatch<HyprlandCtmControlManagerV1, ()> for Outputs {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive Wayland event only changes control when the compositor reports Blocked"
    )
  )]
  fn event(
    state: &mut Self,
    _manager: &HyprlandCtmControlManagerV1,
    event: hyprland_ctm_control_manager_v1::Event,
    _data: &(),
    _connection: &Connection,
    _hand: &QueueHandle<Self>,
  ) {
    match event {
      hyprland_ctm_control_manager_v1::Event::Blocked => {
        let Ok(_) = state.update(Request::Blocked);
      }
      _ => {}
    }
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
  let connection = console_wayland::connect().run(wayland)?;
  let (globals, mut queue) = registry::queue::<Outputs>(&connection)?;
  let hand = queue.handle();
  let Ok(native) = native_control();
  let manager = match native {
    Some(at) => Manager::Console(at),
    None => {
      let bound = globals
        .bind::<HyprlandCtmControlManagerV1, _, _>(&hand, 1..=2, ())
        .map_err(|fault| {
          io::Error::other(format!(
            "Hyprland color transforms are unavailable: {fault}"
          ))
        })?;

      Manager::Hyprland(bound)
    }
  };
  let Ok(fallback) = curve();
  let (temperature, clock) = match look {
    Look::Fixed(temperature) => (temperature, None),
    Look::Scheduled => {
      let clock = MinuteTimer::new().run(timers)?;
      let now = clock.arm().run(timers)?;
      let Ok(temperature) = schedule::temperature(&fallback, now).run(location);

      (temperature, Some(clock))
    }
  };

  let Ok(initial) = Transforms::initialize(&temperature, None);
  let mut outputs = Outputs {
    active: BTreeMap::new(),
    state: initial.state,
  };

  for global in globals.contents().clone_list() {
    let Ok(()) = outputs.add(globals.registry(), &hand, &global);
  }

  let _events = queue.roundtrip(&mut outputs)?;

  let mut display = Display {
    connection,
    queue,
    outputs,
    manager,
    fallback,
    gamma,
    clock,
  };
  display.refresh(timers, location)?;
  let _applied = display.queue.roundtrip(&mut display.outputs)?;
  console_readiness::ready().run(readiness)?;
  let finished: io::Result<()> = iterate(
    (display, timers, location),
    |(mut current, active_timers, active_location)| {
      Ok(match current.next(active_timers, active_location) {
        Ok(()) => console_core_iteration::Step::Again((current, active_timers, active_location)),
        Err(fault) => console_core_iteration::Step::Halt(Err(fault)),
      })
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
  fallback: Vec<Step>,
  gamma: GammaPercent,
  clock: Option<MinuteTimer>,
}

impl Display {
  fn refresh(
    &mut self,
    timers: &mut (impl Timers + WallClock),
    location: &mut (impl Store, impl FileSystem + Reader),
  ) -> io::Result<()> {
    let tick = match self.clock.as_ref() {
      Some(timer) => timer.tick().run(timers)?,
      None => None,
    };

    let request = match tick {
      Some(now) => Request::Tick(now),
      None => Request::Refresh,
    };
    let Ok(work) = self.outputs.update(request);
    let next = match work {
      Some(Work::Resolve(now)) => {
        let Ok(temperature) = schedule::temperature(&self.fallback, now).run(location);
        let Ok(commit) = self.outputs.update(Request::Resolved(temperature));
        commit
      }
      other @ (None | Some(Work::Commit(_) | Work::Stop)) => other,
    };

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

  fn next(
    &mut self,
    timers: &mut (impl Timers + WallClock),
    location: &mut (impl Store, impl FileSystem + Reader),
  ) -> io::Result<()> {
    self.refresh(timers, location)?;
    let timer = self.clock.as_ref().map(AsFd::as_fd);

    console_wayland::Effect::run(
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
