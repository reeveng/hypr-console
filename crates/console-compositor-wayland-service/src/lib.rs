//! Run the compositor with a private Wayland display and control socket.

#![forbid(unsafe_code)]

use console_core_iteration::reject::*;

mod configuration;
mod control;
mod control_events;
mod host;
mod lock_recovery;

use crate::configuration::{Configuration, Loaded, Source, VirtualDisplays};
use crate::control::Control;
use crate::host::{BoundPath, LocalHost, Services};
use crate::lock_recovery::Recovery;
use console_compositor_core::output::Power;
use console_compositor_wayland_desktop::desktop::frame_feedback;
use console_compositor_wayland_desktop::desktop::{Desktop, OUTPUT, OutputMode, Paint};
use console_compositor_wayland_desktop::presentation::{LockPresentation, Nested};
use console_compositor_wayland_desktop::{
  cursor_theme, graphics_buffers, presentation, protocol, seat, time,
};
#[cfg(feature = "kms")]
use console_compositor_wayland_native::NativeKms;
use console_compositor_wayland_native::{Command, Native, Wakeup};
use console_compositor_xwayland::Server;
use console_core_effect_hosted::{
  Clock, Step, iterate_effect,
  portable::{Effect, run_shared},
};
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index};
use console_core_time::{Duration, MonotonicClock};
use console_operating_system::descriptor_wait;
use console_operating_system::timer::{self, Deadline};
use console_operating_system::unix_stream;
use console_operating_system::wayland::server::Display;
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::server::protocol::wl_seat;
use console_operating_system::wayland::surface::{Closed, PresentationFeedback};
use console_operating_system_descriptors::{Conditions, WatchSource};
use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::io;
use std::iter::Peekable;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

type Failure = Box<dyn std::error::Error>;

enum Mode {
  Nested,
  Headless,
  Native(PathBuf),
  #[cfg(feature = "kms")]
  NativeKms(PathBuf),
}

enum Compatibility {
  Native,
  Xwayland,
}

struct Options {
  xwayland: Compatibility,
  config: Option<PathBuf>,
  lock_recovery: Option<PathBuf>,
  mode: Mode,
  socket: PathBuf,
}

enum Output {
  Nested(Box<Nested>),
  Headless,
  Native(Box<Native>),
  #[cfg(feature = "kms")]
  NativeKms(Box<NativeKms>),
}

impl Output {
  fn graphics_buffer_importer(
    &self,
  ) -> Result<Option<Box<dyn console_compositor_wayland_buffers::graphics::Importer>>, Never> {
    match self {
      #[cfg(feature = "kms")]
      Self::NativeKms(native) => native.graphics_buffer_importer(),
      #[cfg(feature = "kms")]
      Self::Nested(_) => presentation::accelerated::Accelerated::nested_importer(),
      #[cfg(not(feature = "kms"))]
      Self::Nested(_) => Ok(None),
      Self::Headless | Self::Native(_) => Ok(None),
    }
  }

  fn set_power(&mut self, desktop: &mut Desktop, power: Power) -> io::Result<()> {
    match (self, desktop, power) {
      #[cfg(feature = "kms")]
      (Self::NativeKms(native), target, requested) => native.set_power(target, requested),
      (Self::Nested(_) | Self::Headless | Self::Native(_), _, _) => Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this output backend cannot change physical display power",
      )),
    }
  }
}

#[derive(Clone, Copy)]
enum TimerState {
  Disarmed,
  Armed,
}

struct ClientDispatch {
  before: Paint,
  requests: u64,
}

enum NextTurn {
  Stop,
  Immediate,
  Wait,
}

impl NextTurn {
  fn after_presentation(
    control: Command,
    presented: Command,
    pending_lock: Option<ObjectId>,
    remaining_lock: Option<ObjectId>,
  ) -> Result<Self, Never> {
    Ok(match (control, presented) {
      (Command::Stop, Command::Stop | Command::Continue) | (Command::Continue, Command::Stop) => {
        Self::Stop
      }
      (Command::Continue, Command::Continue) => match (pending_lock, remaining_lock) {
        (Some(_), None) => Self::Immediate,
        (None, None | Some(_)) | (Some(_), Some(_)) => Self::Wait,
      },
    })
  }
}

struct Runtime<'service, Dependency: Services> {
  wakeup: Wakeup,
  listener: UnixListener,
  control: Control<Dependency::Files>,
  control_events: control_events::Events<Dependency::Files>,
  configuration: Configuration,
  configuration_files: Dependency::Files,
  display_path: PathBuf,
  display: Display<Desktop>,
  xwayland: Option<Server>,
  desktop: Desktop,
  output: Output,
  clock: Dependency::Clock,
  idle_timer: OwnedFd,
  idle_timer_state: TimerState,
  lock_recovery: Option<Recovery>,
  host: &'service mut Dependency,
}

/// Start one compositor session with the arguments following the executable name.
pub fn start(arguments: impl Iterator<Item = OsString>) -> Result<(), Failure> {
  let options = options(arguments)?;

  LocalHost::run(serve(options))
}

fn options(arguments: impl Iterator<Item = OsString>) -> io::Result<Options> {
  #[cfg(feature = "kms")]
  let modes = "[--headless | --native /dev/fbN | --native-kms /dev/dri/cardN]";
  #[cfg(not(feature = "kms"))]
  let modes = "[--headless | --native /dev/fbN]";
  let usage = || {
    io::Error::new(
      io::ErrorKind::InvalidInput,
      format!(
        "usage: console-compositor-service [--xwayland] [--lock-recovery PROGRAM] [--config FILE] {modes} /absolute/path/to/wayland-socket"
      ),
    )
  };
  let mut args = arguments.peekable();
  let Ok(xwayland) = options_xwayland(&mut args);
  let recovery = path_argument(&mut args, "--lock-recovery").map_err(|()| usage())?;
  let lock_recovery = recovery
    .map(|path| {
      Some(path)
        .reject(|candidate| !candidate.is_absolute())
        .ok_or_else(usage)
    })
    .transpose()?;
  let first = path_argument(&mut args, "--config").map_err(|()| usage())?;
  let mode = match args.peek().and_then(|argument| argument.to_str()) {
    Some("--headless") => {
      let _flag = args.next();

      Mode::Headless
    }
    Some("--native") => {
      let _flag = args.next();
      let card = args
        .next()
        .map(PathBuf::from)
        .reject(|path| !path.is_absolute())
        .ok_or_else(usage)?;
      Mode::Native(card)
    }
    #[cfg(feature = "kms")]
    Some("--native-kms") => {
      let _flag = args.next();
      let card = args
        .next()
        .map(PathBuf::from)
        .reject(|path| !path.is_absolute())
        .ok_or_else(usage)?;
      Mode::NativeKms(card)
    }
    Some(_) | None => Mode::Nested,
  };
  let second = path_argument(&mut args, "--config").map_err(|()| usage())?;
  let config = match (first, second) {
    (Some(_), Some(_)) => return Err(usage()),
    (selected, None) | (None, selected) => selected,
  };
  let path = args
    .next()
    .map(PathBuf::from)
    .reject(|path| !path.is_absolute());

  match (path, args.next()) {
    (Some(socket), None) => Ok(Options {
      xwayland,
      config,
      lock_recovery,
      mode,
      socket,
    }),
    (None, _) | (Some(_), Some(_)) => Err(usage()),
  }
}

fn options_xwayland(
  args: &mut Peekable<impl Iterator<Item = OsString>>,
) -> core::result::Result<Compatibility, Never> {
  Ok(match args.next_if(|argument| argument == "--xwayland") {
    Some(_flag) => Compatibility::Xwayland,
    None => Compatibility::Native,
  })
}

fn path_argument(
  args: &mut Peekable<impl Iterator<Item = OsString>>,
  flag: &str,
) -> Result<Option<PathBuf>, ()> {
  let next = args
    .peek()
    .map(|word| word.as_os_str().cmp(OsStr::new(flag)));

  match next {
    Some(Ordering::Equal) => {
      let _flag = args.next();
      args.next().map(PathBuf::from).map(Some).ok_or(())
    }
    Some(Ordering::Less | Ordering::Greater) | None => Ok(None),
  }
}

#[must_use = "this effect does nothing until it is run"]
fn serve<Dependency: Services>(options: Options) -> impl Effect<(), Failure, Dependency> {
  move |host: &mut Dependency| run(options, host)
}

fn run(options: Options, host: &mut impl Services) -> Result<(), Failure> {
  let source = Source::select(options.config)?;
  let Ok(mut configuration_files) = host.files();
  let virtual_displays = match &options.mode {
    Mode::Headless => VirtualDisplays::Allowed,
    Mode::Nested | Mode::Native(_) => VirtualDisplays::Unavailable,
    #[cfg(feature = "kms")]
    Mode::NativeKms(_) => VirtualDisplays::Unavailable,
  };
  let loaded = Configuration::load(
    source,
    virtual_displays,
    host.watches(),
    &mut configuration_files,
  )?;
  let listener = unix_stream::bind(&options.socket).run(host.listeners())?;
  let Ok(files) = host.files();
  let Ok(_socket_path) = BoundPath::new(options.socket.clone(), files);
  unix_stream::listener_mode(&listener, unix_stream::Mode::Nonblocking).run(host.listeners())?;
  let mut display = Display::new()?;
  let Ok(()) = protocol::globals(&display.handle());
  let (output, mode, capabilities) = open_output(options.mode, &loaded, host)?;
  let Ok(()) = register_pointer_extensions(&output, &display.handle());
  let Ok(()) = register_presentation_extension(&output, &display.handle());
  let mut desktop = make_desktop(&output, mode, capabilities, host)?;
  let Ok(provided) = host.graphics_buffer_importer();
  let Ok(native) = output.graphics_buffer_importer();

  #[cfg(feature = "kms")]
  match (&output, &native) {
    (Output::NativeKms(kms), Some(_)) => {
      let Ok(()) = kms.register_sync(&mut desktop, &display.handle());
    }
    _ => {}
  }

  let Ok(()) = graphics_buffers::register(&mut desktop, &display.handle(), provided.or(native));
  let Ok(configuration) = loaded.start(&mut desktop);
  let Ok(virtual_outputs) = configuration.virtual_outputs();

  match &output {
    Output::Headless => {
      let Ok(specs) = desktop.virtual_specs(virtual_outputs);
      desktop.set_outputs(&specs)?;
    }
    Output::Nested(_) | Output::Native(_) => {}
    #[cfg(feature = "kms")]
    Output::NativeKms(_) => {}
  }

  desktop.register_outputs(&display.handle())?;
  let xwayland = match options.xwayland {
    Compatibility::Xwayland => {
      let Ok(mut startup_clock) = host.clock();

      match Server::start(&options.socket, &mut display, &mut desktop).run(&mut startup_clock) {
        Ok(server) => Some(server),
        Err(fault) => {
          console_core_logging::warn!(
            "Xwayland unavailable, continuing with Wayland clients: {fault}"
          );
          None
        }
      }
    }
    Compatibility::Native => None,
  };
  let Ok(clock) = host.clock();
  let idle_timer = timer::open(timer::Clock::Monotonic).run(host.timers())?;
  let Ok(control_path) = control::path(&options.socket);
  let Ok(event_path) = control_events::path(&control_path);
  let Ok(event_files) = host.files();
  let control_events = control_events::Events::bind(event_path, event_files, host.listeners())?;
  let Ok(control_files) = host.files();
  let Ok(bind) = Control::bind(control_path, control_files);
  let control = bind.run(host.datagrams())?;
  let Ok(lock_recovery) = options.lock_recovery.map(Recovery::new).transpose();
  let mut runtime = Runtime {
    wakeup: Wakeup::General,
    listener,
    control,
    control_events,
    configuration,
    configuration_files,
    display_path: options.socket,
    xwayland,
    display,
    desktop,
    output,
    clock,
    idle_timer,
    idle_timer_state: TimerState::Disarmed,
    lock_recovery,
    host,
  };

  let outcome = iterate_effect((), |()| Runtime::turn).run(&mut runtime);
  let Ok(()) = runtime.host.finish_scripts();

  outcome
}

fn register_pointer_extensions(
  output: &Output,
  display: &console_operating_system::wayland::server::DisplayHandle,
) -> Result<(), Never> {
  use console_operating_system::wayland::surface::RelativePointerSupport;

  let Ok(support) = match output {
    Output::Nested(host) => host.relative_pointer(),
    Output::Native(_) => Ok(RelativePointerSupport::Available),
    #[cfg(feature = "kms")]
    Output::NativeKms(_) => Ok(RelativePointerSupport::Available),
    Output::Headless => Ok(RelativePointerSupport::Unavailable),
  };

  match support {
    RelativePointerSupport::Available => {
      let Ok(()) = seat::relative::register(display);
      console_compositor_wayland_desktop::desktop::pointer_constraints::register(display)
    }
    RelativePointerSupport::Unavailable => Ok(()),
  }
}

fn register_presentation_extension(
  output: &Output,
  display: &console_operating_system::wayland::server::DisplayHandle,
) -> Result<(), Never> {
  match output {
    Output::Headless => frame_feedback::register(display),
    #[cfg(feature = "kms")]
    Output::NativeKms(native) => match native.presentation_clock() {
      Ok(console_operating_system::kms::PresentationClock::Monotonic) => {
        frame_feedback::register(display)
      }
      Ok(console_operating_system::kms::PresentationClock::Unverified) => Ok(()),
    },
    Output::Nested(_) | Output::Native(_) => Ok(()),
  }
}

fn open_output(
  requested: Mode,
  _loaded: &Loaded,
  host: &mut impl Services,
) -> Result<(Output, OutputMode, Option<wl_seat::Capability>), Failure> {
  Ok(match requested {
    Mode::Headless => (
      Output::Headless,
      OUTPUT,
      Some(wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer),
    ),
    Mode::Nested => {
      let nested = host.open_nested()?;

      (Output::Nested(Box::new(nested)), OUTPUT, None)
    }
    Mode::Native(path) => {
      let native = host.open_native(&path)?;
      let Ok(mode) = native.mode();
      let Ok(capabilities) = native.capabilities();

      (Output::Native(Box::new(native)), mode, Some(capabilities))
    }
    #[cfg(feature = "kms")]
    Mode::NativeKms(path) => {
      let Ok(settings) = _loaded.output_settings();
      let native = host.open_kms(path, settings)?;
      let mode = native.mode()?;
      let Ok(capabilities) = native.capabilities();

      (
        Output::NativeKms(Box::new(native)),
        mode,
        Some(capabilities),
      )
    }
  })
}

fn make_desktop(
  output: &Output,
  mode: OutputMode,
  capabilities: Option<wl_seat::Capability>,
  services: &mut impl Services,
) -> io::Result<Desktop> {
  let Ok(mut desktop) = Desktop::new(mode);
  match output {
    Output::Headless | Output::Nested(_) => {}
    _ => {
      let Ok(mut files) = services.files();
      let Ok(arrow) = cursor_theme::Arrow::load(&mut files);
      let Ok(()) = desktop.set_arrow(arrow);
    }
  }

  match output {
    Output::Nested(host) => {
      let Ok(()) = desktop.use_host_seat();
      let Ok(()) = desktop.pace_buffers_with_host();
      let Ok(feedback) = host.presentation_feedback();

      let Ok(()) = make_nested(&mut desktop, feedback);
    }
    Output::Headless | Output::Native(_) => {}
    #[cfg(feature = "kms")]
    Output::NativeKms(host) => host.configure_outputs(&mut desktop)?,
  }

  match capabilities {
    Some(seat_capabilities) => {
      let Ok(x) = fitted::<u32, i32>(::core::primitive::u32::wrapping_div(mode.size.width, 2));
      let Ok(y) = fitted::<u32, i32>(::core::primitive::u32::wrapping_div(mode.size.height, 2));
      let seat = services.physical_seat(Point { x, y }, seat_capabilities)?;
      let Ok(()) = desktop.use_physical_seat(seat);
    }
    ::core::option::Option::None => {}
  }

  Ok(desktop)
}

fn make_nested(
  desktop: &mut Desktop,
  feedback: PresentationFeedback,
) -> core::result::Result<(), Never> {
  match feedback {
    PresentationFeedback::Available => {}
    PresentationFeedback::Unavailable => {
      let Ok(()) = desktop.disable_locking();
    }
  }

  Ok(())
}

impl<Dependency: Services> Runtime<'_, Dependency> {
  fn accept_client(&mut self) -> Result<(), Failure> {
    match unix_stream::accept(&self.listener).run(self.host.listeners()) {
      Ok((stream, _peer)) => {
        protocol::connect(&mut self.display.handle(), stream)?;
      }
      Err(fault) => {
        let failure = (fault.kind() != io::ErrorKind::WouldBlock).then_some(fault);

        match failure {
          Some(error) => return Err(Failure::from(error)),
          None => {}
        }
      }
    }

    Ok(())
  }

  fn turn(&mut self) -> Result<Step<(), ()>, Failure> {
    let wakeup = core::mem::take(&mut self.wakeup);
    #[cfg(feature = "kms")]
    if let Wakeup::RenderOnly = wakeup {
      // The flip is queued. A pure render wake cannot change the scene.
      // Flush releases and any deferred captures, then wait for real events.
      let Ok(now) = self.clock.elapsed();
      let Ok(()) = self.capture_when_ready(now);
      self.display.flush_clients()?;
      return self.next_turn(NextTurn::Wait);
    }
    let dispatch = self.dispatch_clients(wakeup)?;
    let command = self.process_control(wakeup)?;
    self.prepare_frame(dispatch)?;
    let next = self.present_frame(wakeup, command)?;
    self.finish_turn()?;

    self.next_turn(next)
  }

  fn dispatch_clients(&mut self, wakeup: Wakeup) -> Result<ClientDispatch, Failure> {
    match wakeup {
      Wakeup::General => self.accept_client()?,
      #[cfg(feature = "kms")]
      Wakeup::RenderOnly => {}
      Wakeup::Interactive => {}
    }

    let Ok(before_dispatch) = self.desktop.paint();
    let Ok(requests) = match self.display.dispatch_clients(&mut self.desktop) {
      Ok(dispatched) => fixed_index(dispatched),
      Err(fault) => return Err(Failure::from(fault)),
    };

    let Ok(()) = self.receive_xwayland();
    let Ok(()) = self.desktop.apply_output_settings();
    let Ok(()) = self.desktop.arranged();
    let Ok(()) = self.control.deliver_shortcuts(&mut self.desktop);
    let Ok(()) = self.queue_pending_scripts();

    Ok(ClientDispatch {
      before: before_dispatch,
      requests,
    })
  }

  fn receive_xwayland(&mut self) -> Result<(), Never> {
    let incoming = match &mut self.xwayland {
      Some(server) => server.receive(&mut self.desktop, &self.display.handle()),
      None => Ok(()),
    };

    self.check_xwayland(incoming)
  }

  fn process_control(&mut self, wakeup: Wakeup) -> io::Result<Command> {
    let command = match wakeup {
      Wakeup::General => self.control_turn()?,
      #[cfg(feature = "kms")]
      Wakeup::RenderOnly => Command::Continue,
      Wakeup::Interactive => Command::Continue,
    };

    #[cfg(feature = "kms")]
    match command {
      Command::Continue => return self.refresh_modes().map(|()| command),
      Command::Stop => {}
    }

    Ok(command)
  }

  fn prepare_frame(&mut self, dispatch: ClientDispatch) -> io::Result<()> {
    let Ok(delivered) = self.refresh_input();

    match delivered {
      presentation::InputDelivery::Delivered => self.display.flush_clients()?,
      presentation::InputDelivery::None => {}
    }

    let Ok(()) = self.update_scene();

    match (&self.output, dispatch.requests, dispatch.before, delivered) {
      (Output::Nested(_), 1.., Paint::Current, presentation::InputDelivery::None) => {
        self.display.flush_clients()
      }
      _ => Ok(()),
    }
  }

  fn update_scene(&mut self) -> Result<(), Never> {
    let Ok(()) = self.queue_pending_scripts();
    let Ok(()) = self.control.deliver_shortcuts(&mut self.desktop);
    let Ok(()) = self.desktop.arranged();
    let outgoing = match &mut self.xwayland {
      Some(server) => server.publish(&mut self.desktop),
      None => Ok(()),
    };
    let Ok(()) = self.check_xwayland(outgoing);
    let Ok(sample) = self.clock.elapsed();
    let Ok(()) = self.desktop.advance_cursor(sample);
    let Ok(()) = self.desktop.refresh_output_surfaces();
    let Ok(()) = self.desktop.refresh_colors();
    self.desktop.refresh_clipboard(&self.display.handle())
  }

  fn present_frame(&mut self, wakeup: Wakeup, command: Command) -> Result<NextTurn, Failure> {
    let Ok(pending_lock) = self.desktop.lock_frame();
    let presented = self.present()?;
    self.publish_control_events(wakeup)?;
    let Ok(lock_after_presentation) = self.desktop.lock_frame();

    let Ok(next) =
      NextTurn::after_presentation(command, presented, pending_lock, lock_after_presentation);
    Ok(next)
  }

  fn publish_control_events(&mut self, wakeup: Wakeup) -> io::Result<()> {
    let Ok(()) = self.control_events.publish(&self.desktop);

    match wakeup {
      Wakeup::General => self
        .control_events
        .accept(&self.desktop, self.host.listeners()),
      #[cfg(feature = "kms")]
      Wakeup::RenderOnly => Ok(()),
      Wakeup::Interactive => Ok(()),
    }
  }

  fn finish_turn(&mut self) -> io::Result<()> {
    let Ok(now) = self.clock.elapsed();
    let Ok(deadline) = self.next_deadline(now);
    self.arm_timer(deadline)?;

    self.display.flush_clients()
  }

  #[doc = "Defer snapshots while a client plane is being acquired or sampled. The worker wakes the event loop after the display fence."]
  fn capture_when_ready(&mut self, now: Duration) -> Result<(), Never> {
    #[cfg(feature = "kms")]
    if let Output::NativeKms(native) = &self.output {
      let Ok(pending) = native.pending_render();

      match pending {
        Some(_) => return Ok(()),
        None => {}
      }
    }

    let Ok(fulfill_captures) = self.desktop.fulfill_captures(now);
    run_shared(fulfill_captures, self.host.capture_clock())
  }

  fn next_deadline(&mut self, now: Duration) -> Result<Deadline, Never> {
    let mut display = self.display.handle();
    let retry_lock = match self.lock_recovery.as_mut() {
      Some(recovery) => {
        let Ok(retry) =
          recovery.advance(now, &mut self.desktop, &mut display, &self.display_path);
        retry
      }
      None => None,
    };
    let Ok(()) = self.capture_when_ready(now);
    let Ok(advance_idle) = self.desktop.advance_idle(now);
    let Ok(repeat) = self.desktop.advance_shortcuts(now);
    let Ok(()) = self.control.deliver_shortcuts(&mut self.desktop);
    let Ok(retired) = self.desktop.reap_output_globals(&display, now);
    let Ok(cursor) = self.desktop.cursor_delay(now);
    let deadline = advance_idle
      .into_iter()
      .chain(retired)
      .chain(retry_lock)
      .chain(repeat)
      .chain(cursor)
      .min()
      .map_or(Deadline::Disarmed, Deadline::After);

    Ok(deadline)
  }

  fn arm_timer(&mut self, deadline: Deadline) -> io::Result<()> {
    let state = match (self.idle_timer_state, &deadline) {
      (TimerState::Disarmed, Deadline::Disarmed) => return Ok(()),
      (TimerState::Armed, Deadline::Disarmed) => TimerState::Disarmed,
      (
        TimerState::Disarmed | TimerState::Armed,
        Deadline::After(_) | Deadline::AtUnixSecond(_),
      ) => TimerState::Armed,
    };
    timer::arm(self.idle_timer.as_fd(), deadline).run(self.host.timers())?;
    self.idle_timer_state = state;
    Ok(())
  }

  fn next_turn(&mut self, next: NextTurn) -> Result<Step<(), ()>, Failure> {
    match next {
      NextTurn::Stop => Ok(Step::Halt(())),
      NextTurn::Immediate => Ok(Step::Again(())),
      NextTurn::Wait => self.wait().map(|command| match command {
        Command::Continue => Step::Again(()),
        Command::Stop => Step::Halt(()),
      }),
    }
  }

  #[cfg(feature = "kms")]
  #[doc = "A Wayland unlock can apply deferred output settings even on an interactive turn."]
  fn refresh_modes(&mut self) -> io::Result<()> {
    match &mut self.output {
      Output::NativeKms(native) => {
        let Ok(now) = self.clock.elapsed();
        native.refresh_modes(now, &mut self.desktop, &self.display.handle())
      }
      Output::Headless | Output::Nested(_) | Output::Native(_) => Ok(()),
    }
  }

  fn refresh_input(&mut self) -> Result<presentation::InputDelivery, Never> {
    let Ok(seat) = self.desktop.seat();
    match seat {
      None => return Ok(presentation::InputDelivery::None),
      Some(_seat) => {}
    }

    let Ok(elapsed) = self.clock.elapsed();
    let Ok(now) = time(elapsed);
    let Ok(()) = self.desktop.refresh_after_dispatch(now);

    match &mut self.output {
      Output::Nested(host) => host.publish_input(&mut self.desktop, now),
      Output::Headless | Output::Native(_) => Ok(presentation::InputDelivery::None),
      #[cfg(feature = "kms")]
      Output::NativeKms(_) => Ok(presentation::InputDelivery::None),
    }
  }

  fn check_xwayland(&mut self, result: io::Result<()>) -> Result<(), Never> {
    match result {
      Err(fault) => {
        console_core_logging::warn!("Xwayland stopped: {fault}");
        self.xwayland = None;
      }
      Ok(()) => {}
    }

    Ok(())
  }

  fn control_turn(&mut self) -> io::Result<Command> {
    let Ok(dispatch) = Control::dispatch(
      &mut self.desktop,
      &mut self.configuration,
      &mut self.configuration_files,
      Output::set_power,
    );
    let command = dispatch.run(&mut (&mut self.control, &mut self.output))?;
    let Ok(()) = self.queue_pending_scripts();

    let Ok(()) = self.control_turn_command(command);

    match (command, &mut self.output) {
      (Command::Continue, Output::Headless) => {
        let Ok(sizes) = self.configuration.virtual_outputs();
        let Ok(specs) = self.desktop.virtual_specs(sizes);
        self
          .desktop
          .reconcile_outputs(&self.display.handle(), &specs)?;
      }
      #[cfg(feature = "kms")]
      (Command::Continue, Output::NativeKms(_)) => {}
      (Command::Continue, Output::Nested(_) | Output::Native(_)) | (Command::Stop, _) => {}
    }

    Ok(command)
  }

  fn control_turn_command(&mut self, command: Command) -> core::result::Result<(), Never> {
    match command {
      Command::Continue => match self
        .configuration
        .reload_if_changed(&mut self.desktop, &mut self.configuration_files)
      {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("compositor: configuration reload failed: {fault}")
        }
      },
      Command::Stop => {}
    }

    Ok(())
  }

  fn queue_pending_scripts(&mut self) -> Result<(), Never> {
    let Ok(scripts) = self.configuration.scripts();
    let Ok(pending) = self.desktop.take_scripts();

    for id in pending {
      let Ok(found) = scripts.command(id);

      match found {
        Some(script) => {
          match self
            .host
            .queue_script(script, &self.display_path, self.xwayland.as_ref())
          {
            Ok(()) => {}
            Err(fault) => {
              console_core_logging::warn!(
                "compositor: could not queue {:?}: {fault}",
                script.program
              );
            }
          }
        }
        None => console_core_logging::warn!("compositor: script binding is no longer configured"),
      }
    }

    Ok(())
  }

  fn present(&mut self) -> Result<Command, Failure> {
    let Ok(initial_paint) = self.desktop.paint();

    match &mut self.output {
      Output::Headless => {}
      Output::Nested(host) => {
        let Ok(lock_feedback) = host.lock_feedback();

        match lock_feedback {
          LockPresentation::Pending | LockPresentation::Retry => {}
          LockPresentation::Presented(lock) => {
            let Ok(()) = self.desktop.lock_presented(Some(lock));
          }
        }

        let Ok(current) = self.desktop.paint();
        let visible = host.draw(&mut self.desktop, current)?;

        match visible {
          console_operating_system::wayland::surface::Visible::Yes => {}
          console_operating_system::wayland::surface::Visible::NotYet => {
            return Ok(Command::Continue);
          }
        }
      }
      Output::Native(host) => {
        return host
          .draw(&mut self.desktop, initial_paint, &self.clock)
          .map_err(Failure::from);
      }
      #[cfg(feature = "kms")]
      Output::NativeKms(host) => {
        return host
          .draw(
            &mut self.desktop,
            initial_paint,
            &self.display.handle(),
            &self.clock,
          )
          .map_err(Failure::from);
      }
    }

    let Ok(paint) = self.desktop.paint();

    match paint {
      Paint::Current => {}
      Paint::Pending => {
        let Ok(frame) = self.desktop.lock_frame();
        let Ok(callbacks) = self.desktop.presented();

        match &self.output {
          Output::Headless => {
            let Ok(()) = self.desktop.lock_presented(frame);
            let Ok(timestamp) = self.host.capture_clock().now();
            let Ok(feedback) = self.desktop.submit_presentation_feedback();
            let Ok(()) = feedback.presented(&self.desktop, |_| {
              Some(frame_feedback::Presented {
                timestamp,
                refresh_millihertz: None,
                retrace: frame_feedback::Retrace::Virtual,
              })
            });
          }
          Output::Nested(_) | Output::Native(_) => {}
          #[cfg(feature = "kms")]
          Output::NativeKms(_) => {}
        }

        let Ok(now) = self.clock.elapsed();
        let Ok(time) = time(now);

        for callback in callbacks {
          callback.done(time);
        }
      }
    }

    Ok(Command::Continue)
  }

  fn wait(&mut self) -> Result<Command, Failure> {
    use console_operating_system::wayland::waiting::Activity;

    const DISPLAY: u64 = 0;
    let base = [
      self.display.as_fd(),
      self.listener.as_fd(),
      self.control.as_fd(),
      self.control_events.as_fd(),
      self.idle_timer.as_fd(),
    ];
    let Ok(watch) = self.configuration.watch_fd();
    let recovery = self.lock_recovery.as_ref().and_then(|recovery| {
      let Ok(exit) = recovery.exit_descriptor();
      exit
    });
    let extended;
    let sources = match (&self.xwayland, watch, recovery) {
      (None, None, None) => base.as_slice(),
      _ => {
        extended = base
          .into_iter()
          .chain(self.xwayland.iter().map(|server| {
            let Ok(fd) = server.source();
            fd
          }))
          .chain(watch)
          .chain(recovery)
          .collect::<Vec<_>>();

        extended.as_slice()
      }
    };

    match &mut self.output {
      Output::Headless => {
        let poll_input = |fd| WatchSource::from((fd, Conditions::READABLE));
        let mut local;
        let mut extra;
        let watched = match sources {
          [display, listener, control, events, idle] => {
            local = [*display, *listener, *control, *events, *idle].map(poll_input);
            local.as_mut_slice()
          }
          _ => {
            extra = sources.iter().copied().map(poll_input).collect::<Vec<_>>();
            extra.as_mut_slice()
          }
        };
        let wake = descriptor_wait::wait(watched, None).run(self.host.polling())?;
        let display_only = watched
          .split_first()
          .reject(|(display, _)| display.observed != Conditions::READABLE)
          .reject(|(_, others)| others.iter().any(|fd| fd.observed != Conditions::EMPTY));
        self.wakeup = match (wake, display_only) {
          (descriptor_wait::Wake::Ready, Some(_)) => Wakeup::Interactive,
          _ => Wakeup::General,
        };

        Ok(Command::Continue)
      }
      Output::Nested(host) => {
        let (closed, source) = host.wait(sources)?;
        self.wakeup = match source {
          Activity::Descriptor(DISPLAY) | Activity::Host => Wakeup::Interactive,
          Activity::Descriptor(_) | Activity::General => Wakeup::General,
        };

        match closed {
          Closed::Yes => Ok(Command::Stop),
          Closed::No => Ok(Command::Continue),
        }
      }
      Output::Native(host) => {
        let (input, polling) = self.host.input_polling();

        host
          .wait(
            sources,
            (&mut self.desktop, &mut self.display.handle()),
            &self.clock,
            polling,
            input,
          )
          .map_err(Failure::from)
      }
      #[cfg(feature = "kms")]
      Output::NativeKms(host) => {
        let (command, wakeup) = host.wait(
          sources,
          &mut self.desktop,
          &mut self.display.handle(),
          &self.clock,
          self.host.polling(),
        )?;
        self.wakeup = wakeup;
        Ok(command)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system::unix_datagram::{self, LocalDatagrams};
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn an_occupied_control_path_leaves_the_existing_socket_and_cleans_up_our_listener()
  -> Result<(), Failure> {
    let directory = LocalTemporaryDirectories::run(private("compositor-control-in-use"))?;
    let display = directory.join("wayland");
    let control = directory.join("wayland.control");
    let existing = LocalDatagrams::run(unix_datagram::bind(&control))?;
    let result = LocalHost::run(serve(Options {
      xwayland: Compatibility::Native,
      config: None,
      lock_recovery: None,
      mode: Mode::Headless,
      socket: display.clone(),
    }));
    let wayland_entry = LocalFiles::run(filesystem::link_metadata(&display));
    let control_entry = LocalFiles::run(filesystem::link_metadata(&control));
    drop(existing);
    LocalFiles::run(filesystem::remove_folder_tree(&directory))?;

    let failure = match result {
      Ok(()) => {
        return Err(Failure::from(io::Error::other(
          "opened an occupied control path",
        )));
      }
      Err(fault) => fault.downcast::<io::Error>()?,
    };
    assert_eq!(failure.kind(), io::ErrorKind::AddrInUse);
    assert!(matches!(wayland_entry, Err(fault) if fault.kind() == io::ErrorKind::NotFound));
    let _remaining_socket = control_entry?;

    Ok(())
  }
}
