//! Exercise the public Wayland and scripting sockets on a private display.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::{ByteOrder, Equality};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_time::Duration;
use console_device_external_programs::{LocalPrograms, Program, command_for, provide};
use console_device_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_device_locations::{LocalPlaces, Locations};
use console_input_event_devices::keys::KeyCode;
use console_operating_system::run_shared;
use console_operating_system::unix_datagram::{self, LocalDatagrams, Timeouts};
use console_operating_system::unix_stream::{self, LocalSocket};
use console_operating_system::wayland::client::globals::{
  GlobalList, GlobalListContents, registry_queue_init,
};
use console_operating_system::wayland::client::protocol::{
  wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_region, wl_registry,
  wl_seat, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
};
use console_operating_system::wayland::client::{
  Connection, EventQueue, QueueHandle, WEnum, delegate_noop,
};
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, RegistryEvents, delegate_dispatch,
};
use console_operating_system::wayland::protocols::xdg::shell::client::{
  xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use console_operating_system_waiting::clock::LiveClock;
use console_operating_system_waiting::{Effect, Schedule, until_some_handed_result};
use console_program_lifetime::{Detached, LocalChildren, let_go};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::fs::File;
use std::io;
use std::io::Write;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::Stdio;

type Failure = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Failure>;

#[path = "support/benchmark.rs"]
mod benchmark;
#[path = "support/desktop_shell.rs"]
mod desktop_shell;
#[path = "support/drag.rs"]
mod drag;
#[path = "support/host.rs"]
mod host;
#[path = "support/integration.rs"]
mod integration;
#[path = "support/output.rs"]
mod output;
#[path = "support/pointer_constraints.rs"]
mod pointer_constraints;
#[path = "support/presentation_feedback.rs"]
mod presentation_feedback;
#[path = "support/primary_selection.rs"]
mod primary_selection;
#[path = "support/relative_pointer.rs"]
mod relative_pointer;
#[path = "support/toplevels.rs"]
mod toplevels;
#[path = "support/touch.rs"]
mod touch;

const BINARY: &str = env!("CARGO_BIN_EXE_console-compositor-service");
const CONTROL_VERSION: u16 = 1;
const CONTROL_PATIENCE: Duration = Duration::from_secs(3);

#[cfg(target_endian = "big")]
const WAYLAND_BYTE_ORDER: ByteOrder = ByteOrder::Big;
#[cfg(target_endian = "little")]
const WAYLAND_BYTE_ORDER: ByteOrder = ByteOrder::Little;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlEnvelope<Reply> {
  version: u16,
  reply: Reply,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum ControlStatus {
  Applied,
  ConfigurationFailed { message: Box<str> },
  InvalidRequest,
  UnsupportedVersion,
  UnknownScript,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum WindowsReply {
  Windows { windows: Vec<ControlWindow> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlWindow {
  id: u64,
  app_id: Box<str>,
  identifier: Option<Box<str>>,
  title: Box<str>,
  #[serde(rename = "workspace")]
  _workspace: ControlWorkspaceId,
  #[serde(rename = "floating")]
  _floating: WindowPlacement,
  x: i32,
  y: i32,
  width: i32,
  height: i32,
}

#[derive(Deserialize)]
#[serde(from = "bool")]
enum WindowPlacement {
  Tiled,
  Floating,
}

impl From<bool> for WindowPlacement {
  fn from(floating: bool) -> Self {
    match floating {
      true => Self::Floating,
      false => Self::Tiled,
    }
  }
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum OutputsReply {
  Outputs { outputs: Vec<ControlOutput> },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlOutput {
  focused: bool,
  width: u32,
  height: u32,
  #[serde(rename = "id")]
  _id: u32,
  #[serde(rename = "name")]
  _name: Box<str>,
  #[serde(rename = "x")]
  _x: i32,
  #[serde(rename = "y")]
  _y: i32,
  #[serde(rename = "pixel_width")]
  _pixel_width: u32,
  #[serde(rename = "pixel_height")]
  _pixel_height: u32,
  #[serde(rename = "mode_width")]
  _mode_width: u32,
  #[serde(rename = "mode_height")]
  _mode_height: u32,
  #[serde(rename = "refresh_millihertz")]
  _refresh_millihertz: u32,
  #[serde(rename = "scale_percent")]
  _scale_percent: u16,
  #[serde(rename = "transform")]
  _transform: i64,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum WorkspacesReply {
  Workspaces { workspaces: Vec<WorkspaceFields> },
}

struct ControlWorkspace {
  id: ControlWorkspaceId,
  presentation: WorkspacePresentation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceFields {
  id: ControlWorkspaceId,
  active: WorkspaceActivity,
  visible: WorkspaceVisibility,
  output: Option<u32>,
  #[serde(rename = "focused")]
  _focused: Option<u64>,
  #[serde(rename = "fullscreen")]
  _fullscreen: Option<u64>,
  #[serde(rename = "windows")]
  _windows: u64,
}

#[derive(Deserialize)]
#[serde(from = "bool")]
enum WorkspaceActivity {
  Active,
  Inactive,
}

impl From<bool> for WorkspaceActivity {
  fn from(active: bool) -> Self {
    match active {
      true => Self::Active,
      false => Self::Inactive,
    }
  }
}

#[derive(Deserialize)]
#[serde(from = "bool")]
enum WorkspaceVisibility {
  Visible,
  Hidden,
}

impl From<bool> for WorkspaceVisibility {
  fn from(visible: bool) -> Self {
    match visible {
      true => Self::Visible,
      false => Self::Hidden,
    }
  }
}

#[derive(Debug)]
enum WorkspacePresentation {
  Selected(u32),
  Visible(u32),
  Parked,
  Hidden,
}

impl TryFrom<WorkspaceFields> for ControlWorkspace {
  type Error = &'static str;

  fn try_from(fields: WorkspaceFields) -> std::result::Result<Self, Self::Error> {
    use WorkspaceActivity::{Active, Inactive};
    use WorkspaceVisibility::{Hidden, Visible};

    let presentation = match (fields.active, fields.visible, fields.output) {
      (Active, Visible, Some(output)) => WorkspacePresentation::Selected(output),
      (Inactive, Visible, Some(output)) => WorkspacePresentation::Visible(output),
      (Active, Hidden, None) => WorkspacePresentation::Parked,
      (Inactive, Hidden, None) => WorkspacePresentation::Hidden,
      (Active | Inactive, Visible, None) => return Err("visible workspace has no output"),
      (Active | Inactive, Hidden, Some(_)) => return Err("hidden workspace has an output"),
    };

    Ok(Self {
      id: fields.id,
      presentation,
    })
  }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ControlWorkspaceId {
  Number(NonZeroU32),
  Name(Box<str>),
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum LayersReply {
  Layers { layers: Vec<ControlLayer> },
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ControlLayer {
  namespace: Box<str>,
  x: i32,
  y: i32,
  width: i32,
  height: i32,
}

struct Server {
  process: Detached,
  directory: TemporaryPath,
  display: PathBuf,
  control: UnixDatagram,
}

enum Compatibility {
  Wayland,
  Xwayland,
}

impl Server {
  fn borderless(host: Option<&Path>) -> Result<Self> {
    let directory = LocalTemporaryDirectories::run(private("compositor-protocol"))?;

    Self::borderless_at(directory, host)
  }

  fn borderless_at(directory: PathBuf, host: Option<&Path>) -> Result<Self> {
    let config = directory.join("console/compositor.json");
    write_configuration(&config, &json!({"version": 1, "tiling": BORDERLESS_TILES}))?;

    Self::launch_at(directory, host, None)
  }

  fn start() -> Result<Self> {
    Self::launch(None)
  }

  fn launch(host: Option<&Path>) -> Result<Self> {
    let directory = LocalTemporaryDirectories::run(private("compositor-protocol"))?;

    Self::launch_at(directory, host, None)
  }

  fn launch_at(directory: PathBuf, host: Option<&Path>, config: Option<&Path>) -> Result<Self> {
    Self::launch_with_recovery(directory, host, config, None)
  }

  fn launch_with_recovery(
    directory: PathBuf,
    host: Option<&Path>,
    config: Option<&Path>,
    recovery: Option<&Path>,
  ) -> Result<Self> {
    Self::launch_protocols(
      BINARY,
      directory,
      host,
      config,
      recovery,
      Compatibility::Wayland,
    )
  }

  fn launch_protocols(
    executable: &str,
    directory: PathBuf,
    host: Option<&Path>,
    config: Option<&Path>,
    recovery: Option<&Path>,
    compatibility: Compatibility,
  ) -> Result<Self> {
    let Ok(runtime) = TemporaryPath::directory(directory, |_, fault| {
      eprintln!("removing compositor test directory: {fault}")
    });
    let display = runtime.join("wayland");
    let control = LocalDatagrams::run(unix_datagram::bind(&runtime.join("query")))?;
    run_shared(
      unix_datagram::timeouts(Timeouts {
        receive: CONTROL_PATIENCE,
        send: CONTROL_PATIENCE,
      }),
      &control,
    )?;
    let Ok(mut command) = command_for(executable);
    command.env("XDG_CONFIG_HOME", &runtime);

    match compatibility {
      Compatibility::Wayland => {}
      Compatibility::Xwayland => {
        command.arg("--xwayland").env("XDG_RUNTIME_DIR", &runtime);
      }
    }

    match recovery {
      Some(program) => {
        command.arg("--lock-recovery").arg(program);
      }
      ::core::option::Option::None => {}
    }

    match host {
      Some(socket) => {
        command
          .env("WAYLAND_DISPLAY", socket)
          .env_remove("WAYLAND_SOCKET");
      }
      None => {
        command.arg("--headless");
      }
    }

    match config {
      Some(path) => {
        command.arg("--config").arg(path);
      }
      None => {}
    }

    let process = Effect::run(let_go(), command.arg(&display))?;
    let mut server = Self {
      process,
      directory: runtime,
      display,
      control,
    };
    let address = server.directory.join("wayland.control");
    until_handed(
      &mut server.process,
      |process_2| {
        let exited = LocalChildren::run(process_2.try_wait())?;

        match exited {
          Some(status) => {
            return Err(Failure::from(format!(
              "compositor exited before binding its socket: {status}"
            )));
          }
          ::core::option::Option::None => {}
        }

        let connected = unix_datagram::connect(&address).run(&mut &server.control);

        match connected {
          Ok(()) => Ok(true),
          Err(fault) => match Equality::from(matches!(
            fault.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
          )) {
            Equality::Equal => Ok(false),
            Equality::Unequal => Err(Failure::from(fault)),
          },
        }
      },
      "compositor never opened its control socket",
    )?;
    Ok(server)
  }

  fn packet<Reply: DeserializeOwned>(&self, bytes: &[u8]) -> Result<Reply> {
    run_shared(unix_datagram::send(bytes), &self.control)?;
    let mut buffer = vec![0_u8; const { 256 * 1024 }];
    let Ok(capacity) = fixed_index(buffer.len());
    let length = run_shared(unix_datagram::receive(&mut buffer), &self.control)?;

    match length.cmp(&capacity) {
      std::cmp::Ordering::Less => {}
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
        return Err(Failure::from("control reply exceeds the receive buffer"));
      }
    }

    let Ok(used) = index(length);
    buffer.truncate(used);
    let envelope: ControlEnvelope<Reply> = serde_json::from_slice(&buffer)?;

    match envelope.version {
      CONTROL_VERSION => Ok(envelope.reply),
      version => Err(Failure::from(format!(
        "unexpected control reply version {version}"
      ))),
    }
  }

  fn request<Reply: DeserializeOwned>(&self, action: Value) -> Result<Reply> {
    let packet = serde_json::to_vec(&json!({ "version": CONTROL_VERSION, "request": action }))?;

    self.packet(&packet)
  }

  fn windows(&self) -> Result<Vec<ControlWindow>> {
    let WindowsReply::Windows { windows } = self.request(json!({ "action": "windows" }))?;

    Ok(windows)
  }

  fn outputs(&self) -> Result<Vec<ControlOutput>> {
    let OutputsReply::Outputs { outputs } = self.request(json!({ "action": "outputs" }))?;

    Ok(outputs)
  }

  fn workspaces(&self) -> Result<Vec<ControlWorkspace>> {
    let WorkspacesReply::Workspaces { workspaces } =
      self.request(json!({ "action": "workspaces" }))?;

    workspaces
      .into_iter()
      .map(|workspace| ControlWorkspace::try_from(workspace).map_err(Failure::from))
      .collect()
  }

  fn layers(&self) -> Result<Vec<ControlLayer>> {
    let LayersReply::Layers { layers } = self.request(json!({ "action": "layers" }))?;

    Ok(layers)
  }

  fn drawing(
    &self,
  ) -> Result<(
    console_operating_system::wayland::surface::Surface,
    Connection,
  )> {
    struct PrivateDisplay(Connection);

    impl console_operating_system::wayland::Connections for PrivateDisplay {
      fn connect(
        &mut self,
      ) -> std::result::Result<Connection, console_operating_system::wayland::client::ConnectError>
      {
        Ok(self.0.clone())
      }
    }

    let stream = LocalSocket::run(unix_stream::connect(&self.display))?;
    let connection = Connection::from_socket(stream)?;
    let surface = console_operating_system::wayland::Effect::run(
      console_operating_system::wayland::surface::Surface::connect(),
      &mut PrivateDisplay(connection.clone()),
    )?;

    Ok((surface, connection))
  }

  fn tiles(&self, expected: &[(&str, i32, i32, i32, i32)]) -> Result<()> {
    until(
      || {
        let windows = self.windows()?;

        Ok(
          windows
            .iter()
            .map(|window| {
              (
                window.app_id.as_ref(),
                window.x,
                window.y,
                window.width,
                window.height,
              )
            })
            .eq(expected.iter().copied()),
        )
      },
      &format!("expected tiles {expected:?}"),
    )
  }

  fn stop(&mut self) -> Result<()> {
    applied(self, json!({ "action": "stop" }))?;
    until_handed(
      &mut self.process,
      |process| {
        let exited = LocalChildren::run(process.try_wait())?;

        match exited {
          Some(status) => match status.code() {
            Some(0) => Ok(true),
            Some(_) | None => Err(Failure::from(format!(
              "compositor shutdown failed: {status}"
            ))),
          },
          None => Ok(false),
        }
      },
      "compositor never stopped",
    )?;

    for path in [
      &self.display,
      &self.directory.join("wayland.control"),
      &self.directory.join("wayland.events"),
    ] {
      match LocalFiles::run(filesystem::link_metadata(path)) {
        Ok(_remaining) => {
          return Err(Failure::from(format!("compositor left {}", path.display())));
        }
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
          std::cmp::Ordering::Equal => {}
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
            return Err(Failure::from(fault));
          }
        },
      }
    }

    Ok(())
  }
}

impl Drop for Server {
  fn drop(&mut self) {
    let Ok(()) = stop_child(&mut self.process);
  }
}

fn stop_child(process: &mut Detached) -> std::result::Result<(), Never> {
  match LocalChildren::run(process.try_wait()) {
    Ok(None) => match LocalChildren::run(process.kill()) {
      Ok(()) => match LocalChildren::run(process.wait()) {
        Ok(_exited) => {}
        Err(fault) => {
          console_core_logging::debug!("could not reap compositor test child: {fault}")
        }
      },
      Err(fault) => console_core_logging::debug!("could not stop compositor test child: {fault}"),
    },
    Ok(Some(_exited)) => {}
    Err(fault) => {
      console_core_logging::debug!("could not observe compositor test child: {fault}")
    }
  }

  Ok(())
}

fn until(mut ready: impl FnMut() -> Result<bool>, description: &str) -> Result<()> {
  until_handed(&mut ready, |ask| ask(), description)
}

fn until_handed<Subject>(
  subject: &mut Subject,
  ask: impl Fn(&mut Subject) -> Result<bool>,
  description: &str,
) -> Result<()> {
  until_handed_within(subject, Duration::from_secs(5), ask, description)
}

fn until_handed_within<Subject>(
  subject: &mut Subject,
  within: Duration,
  ask: impl Fn(&mut Subject) -> Result<bool>,
  description: &str,
) -> Result<()> {
  await_match(
    subject,
    within,
    |observed| {
      let ready = ask(observed)?;
      Ok(ready.then_some(()))
    },
    description,
  )
}

fn await_match<Subject>(
  subject: &mut Subject,
  within: Duration,
  ask: impl Fn(&mut Subject) -> Result<Option<()>>,
  description: &str,
) -> Result<()> {
  let Ok(patience) = Schedule::asking_every(within, Duration::from_millis(10));
  let check = until_some_handed_result(patience, subject, ask);
  let Ok(mut clock) = LiveClock::started();
  let found: Option<()> = Effect::run(check, &mut clock)?;

  found.ok_or_else(|| Failure::from(description.to_owned()))
}

#[derive(Default)]
struct Events {
  presentation: presentation_feedback::Events,
  primary: primary_selection::Selection,
  desktop_shell: desktop_shell::Events,
  drag: drag::Events,
  output: output::Events,
  toplevels: toplevels::Events,
  touch: touch::Events,
  configurations: Vec<Configuration>,
  callbacks: Vec<u32>,
  released: Option<wl_buffer::WlBuffer>,
  pending: Configuration,
  menus: Vec<(u32, (i32, i32, i32, i32))>,
  popup_notices: Vec<PopupNotice>,
  held_configure: Option<HeldConfigure>,
  dismissed: Vec<u32>,
  keyboard_focus: Option<wl_surface::WlSurface>,
  pointer_focus: Option<wl_surface::WlSurface>,
  pointer_enter: Option<u32>,
  pointer_at: Option<(f64, f64)>,
  pointer_constraint: Vec<pointer_constraints::Notice>,
  relative_motion: Vec<console_compositor_core::input::RelativeMotion>,
  keymap: Vec<u8>,
  repeat: Option<(i32, i32)>,
  keys: Vec<(u32, WEnum<wl_keyboard::KeyState>)>,
  clicks: Vec<u32>,
  selection: Option<console_operating_system::wayland::protocols::ext::data_control::v1::client::ext_data_control_offer_v1::ExtDataControlOfferV1>,
}

#[derive(Debug, PartialEq, Eq)]
enum PopupNotice {
  Configured(u32),
  Repositioned { popup: u32, token: u32 },
}

struct HeldConfigure {
  shell: xdg_surface::XdgSurface,
  serial: Option<u32>,
}

#[derive(Clone, Copy)]
enum MenuPosition {
  Fixed,
  Reactive,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Configuration {
  size: (i32, i32),
  fullscreen: bool,
}

delegate_dispatch!(Events: [wl_registry::WlRegistry: GlobalListContents] => RegistryEvents);

delegate_dispatch!(Events: [xdg_toplevel::XdgToplevel: ()] => QueueEvents);

impl HandleEvent<xdg_toplevel::XdgToplevel, ()> for Events {
  fn event(
    state: &mut Self,
    _: &xdg_toplevel::XdgToplevel,
    event: xdg_toplevel::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        xdg_toplevel::EVT_CONFIGURE_OPCODE,
        xdg_toplevel::Event::Configure {
          width,
          height,
          states,
        },
      ) => {
        let (flags, _) = states.as_chunks::<4>();
        let fullscreen = u32::from(xdg_toplevel::State::Fullscreen);
        let encoded = match WAYLAND_BYTE_ORDER {
          ByteOrder::Big => fullscreen.to_be_bytes(),
          ByteOrder::Little => fullscreen.to_le_bytes(),
        };
        state.pending = Configuration {
          size: (width, height),
          fullscreen: flags.contains(&encoded),
        };
      }
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [xdg_surface::XdgSurface: ()] => QueueEvents);

impl HandleEvent<xdg_surface::XdgSurface, ()> for Events {
  fn event(
    state: &mut Self,
    surface: &xdg_surface::XdgSurface,
    event: xdg_surface::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (xdg_surface::EVT_CONFIGURE_OPCODE, xdg_surface::Event::Configure { serial }) => {
        match state
          .held_configure
          .as_mut()
          .reject(|held| held.shell != *surface)
        {
          Some(held) => held.serial = Some(serial),
          None => surface.ack_configure(serial),
        }

        state.configurations.push(state.pending);
      }
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [wl_callback::WlCallback: u32] => QueueEvents);

impl HandleEvent<wl_callback::WlCallback, u32> for Events {
  fn event(
    state: &mut Self,
    _: &wl_callback::WlCallback,
    _: wl_callback::Event,
    tag: &u32,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    state.callbacks.push(*tag);

    Ok(())
  }
}

delegate_dispatch!(Events: [xdg_popup::XdgPopup: u32] => QueueEvents);

impl HandleEvent<xdg_popup::XdgPopup, u32> for Events {
  fn event(
    state: &mut Self,
    _: &xdg_popup::XdgPopup,
    event: xdg_popup::Event,
    tag: &u32,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        xdg_popup::EVT_CONFIGURE_OPCODE,
        xdg_popup::Event::Configure {
          x,
          y,
          width,
          height,
        },
      ) => {
        state.menus.push((*tag, (x, y, width, height)));
        state.popup_notices.push(PopupNotice::Configured(*tag));
      }
      (xdg_popup::EVT_REPOSITIONED_OPCODE, xdg_popup::Event::Repositioned { token }) => {
        state
          .popup_notices
          .push(PopupNotice::Repositioned { popup: *tag, token });
      }
      (xdg_popup::EVT_POPUP_DONE_OPCODE, xdg_popup::Event::PopupDone) => {
        state.dismissed.push(*tag)
      }
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [wl_pointer::WlPointer: ()] => QueueEvents);

impl HandleEvent<wl_pointer::WlPointer, ()> for Events {
  fn event(
    state: &mut Self,
    _: &wl_pointer::WlPointer,
    event: wl_pointer::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        wl_pointer::EVT_ENTER_OPCODE,
        wl_pointer::Event::Enter {
          serial,
          surface,
          surface_x,
          surface_y,
          ..
        },
      ) => {
        state.pointer_focus = Some(surface);
        state.pointer_enter = Some(serial);
        state.pointer_at = Some((surface_x, surface_y));
      }
      (
        wl_pointer::EVT_MOTION_OPCODE,
        wl_pointer::Event::Motion {
          surface_x,
          surface_y,
          ..
        },
      ) => {
        state.pointer_at = Some((surface_x, surface_y));
      }
      (wl_pointer::EVT_LEAVE_OPCODE, wl_pointer::Event::Leave { .. }) => {
        state.pointer_focus = None;
        state.pointer_enter = None;
        state.pointer_at = None;
      }
      (
        wl_pointer::EVT_BUTTON_OPCODE,
        wl_pointer::Event::Button {
          serial,
          state: WEnum::Value(wl_pointer::ButtonState::Pressed),
          ..
        },
      ) => {
        state.clicks.push(serial);
      }
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [wl_keyboard::WlKeyboard: ()] => QueueEvents);

impl HandleEvent<wl_keyboard::WlKeyboard, ()> for Events {
  fn event(
    state: &mut Self,
    _: &wl_keyboard::WlKeyboard,
    event: wl_keyboard::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use wl_keyboard::{
      EVT_ENTER_OPCODE, EVT_KEY_OPCODE, EVT_KEYMAP_OPCODE, EVT_LEAVE_OPCODE,
      EVT_REPEAT_INFO_OPCODE, Event,
    };

    match (event.opcode(), event) {
      (
        EVT_KEYMAP_OPCODE,
        Event::Keymap {
          format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
          fd,
          size,
        },
      ) => {
        state.keymap = match read_keymap(fd, size) {
          Ok(bytes) => bytes,
          Err(fault) => {
            console_core_logging::debug!("could not read test keymap: {fault}");

            Vec::new()
          }
        };
      }
      (EVT_KEYMAP_OPCODE, Event::Keymap { .. }) => state.keymap.clear(),
      (EVT_REPEAT_INFO_OPCODE, Event::RepeatInfo { rate, delay }) => {
        state.repeat = Some((rate, delay))
      }
      (EVT_ENTER_OPCODE, Event::Enter { surface, .. }) => state.keyboard_focus = Some(surface),
      (EVT_LEAVE_OPCODE, Event::Leave { .. }) => state.keyboard_focus = None,
      (
        EVT_KEY_OPCODE,
        Event::Key {
          key, state: press, ..
        },
      ) => state.keys.push((key, press)),
      (_, _) => {}
    }

    Ok(())
  }
}

fn read_keymap(descriptor: OwnedFd, size: u32) -> io::Result<Vec<u8>> {
  const MAX_KEYMAP_BYTES: u32 = 4 * 1024 * 1024;
  let file = File::from(descriptor);
  let metadata = run_shared(filesystem::file_metadata(), &file)?;

  let limit = metadata.len().min(u64::from(MAX_KEYMAP_BYTES));

  match (metadata.is_file(), u64::from(size) <= limit) {
    (true, true) => {}
    _ => {
      return Err(io::Error::other(
        "keymap extent is outside the file or byte limit",
      ));
    }
  }

  let mut bytes = Vec::new();
  let mut block = [0_u8; 4096];
  let Ok(block_size) = fixed_index(block.len());
  let total = u64::from(size);
  let blocks = total.div_ceil(block_size.max(1));

  for block_number in 0..blocks {
    let offset = block_size.within_limits_multiply(block_number);
    let remaining = total.within_limits_subtract(offset);
    let Ok(wanted) = index(remaining.min(block_size));
    let part = block
      .get_mut(..wanted)
      .ok_or_else(|| io::Error::other("invalid keymap block length"))?;
    file.read_exact_at(part, offset)?;
    bytes.extend_from_slice(part);
  }

  Ok(bytes)
}

delegate_noop!(Events: ignore wl_compositor::WlCompositor);
delegate_noop!(Events: ignore wl_region::WlRegion);
delegate_noop!(Events: ignore wl_shm::WlShm);
delegate_noop!(Events: ignore wl_shm_pool::WlShmPool);

delegate_dispatch!(Events: [wl_buffer::WlBuffer: ()] => QueueEvents);

impl HandleEvent<wl_buffer::WlBuffer, ()> for Events {
  fn event(
    state: &mut Self,
    buffer: &wl_buffer::WlBuffer,
    event: wl_buffer::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (wl_buffer::EVT_RELEASE_OPCODE, wl_buffer::Event::Release) => {
        state.released = Some(buffer.clone())
      }
      _ => {}
    }

    Ok(())
  }
}

delegate_noop!(Events: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(Events: ignore wl_subsurface::WlSubsurface);

delegate_dispatch!(Events: [xdg_wm_base::XdgWmBase: ()] => QueueEvents);

impl HandleEvent<xdg_wm_base::XdgWmBase, ()> for Events {
  fn event(
    _: &mut Self,
    shell: &xdg_wm_base::XdgWmBase,
    event: xdg_wm_base::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (xdg_wm_base::EVT_PING_OPCODE, xdg_wm_base::Event::Ping { serial }) => shell.pong(serial),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_noop!(Events: ignore xdg_positioner::XdgPositioner);

struct Window {
  surface: wl_surface::WlSurface,
  shell_surface: xdg_surface::XdgSurface,
  toplevel: xdg_toplevel::XdgToplevel,
}

struct Menu {
  surface: wl_surface::WlSurface,
  shell_surface: xdg_surface::XdgSurface,
  popup: xdg_popup::XdgPopup,
}

struct Client {
  _connection: Connection,
  globals: GlobalList,
  queue: EventQueue<Events>,
  events: Events,
  compositor: wl_compositor::WlCompositor,
  shared: wl_shm::WlShm,
  shell: xdg_wm_base::XdgWmBase,
  subsurfaces: wl_subcompositor::WlSubcompositor,
  seat: wl_seat::WlSeat,
}

impl Client {
  fn connect(server: &Server) -> Result<Self> {
    Self::connect_with_shell_version(server, 3)
  }

  fn connect_with_shell_version(server: &Server, max_version: u32) -> Result<Self> {
    Self::connect_to(&server.display, max_version)
  }

  fn connect_to(display: &Path, max_version: u32) -> Result<Self> {
    let stream = LocalSocket::run(unix_stream::connect(display))?;
    let connection = Connection::from_socket(stream)?;
    Self::from_connection(connection, max_version)
  }

  fn from_connection(connection: Connection, max_version: u32) -> Result<Self> {
    let (globals, queue) = registry_queue_init(&connection)?;
    let handle = queue.handle();
    let compositor = globals.bind(&handle, 1..=4, ())?;
    let shared = globals.bind(&handle, 1..=1, ())?;
    let shell = globals.bind(&handle, 1..=max_version, ())?;
    let subsurfaces = globals.bind(&handle, 1..=1, ())?;
    let seat = globals.bind(&handle, 1..=5, ())?;

    Ok(Self {
      _connection: connection,
      globals,
      queue,
      events: Events::default(),
      compositor,
      shared,
      shell,
      subsurfaces,
      seat,
    })
  }

  fn with_window(server: &Server, name: &str) -> Result<(Self, Window)> {
    let mut client = Self::connect(server)?;
    let window = client.window(name)?;

    Ok((client, window))
  }

  fn wait_for(&mut self, ready: impl Fn(&Self) -> Result<bool>, description: &str) -> Result<()> {
    until_handed(
      self,
      |client| {
        client.roundtrip()?;

        ready(client)
      },
      description,
    )
  }

  fn roundtrip(&mut self) -> Result<()> {
    let _events = self.queue.roundtrip(&mut self.events)?;
    Ok(())
  }

  #[must_use]
  fn surface(&self) -> std::result::Result<wl_surface::WlSurface, Never> {
    Ok(self.compositor.create_surface(&self.queue.handle(), ()))
  }

  fn window(&mut self, name: &str) -> Result<Window> {
    let window = self.configure_window(name)?;
    self.draw(&window.surface, 0)?;
    self.wait_for(
      |observed| Ok(observed.events.callbacks.contains(&0)),
      "client never received a presentation callback",
    )?;

    Ok(window)
  }

  fn configure_window(&mut self, name: &str) -> Result<Window> {
    let handle = self.queue.handle();
    let Ok(surface) = self.surface();
    let shell_surface = self.shell.get_xdg_surface(&surface, &handle, ());
    let toplevel = shell_surface.get_toplevel(&handle, ());
    toplevel.set_app_id(name.to_owned());
    surface.commit();
    self.wait_for(
      |observed| Ok(!observed.events.configurations.is_empty()),
      "client never received a configure",
    )?;
    Ok(Window {
      surface,
      shell_surface,
      toplevel,
    })
  }

  fn draw(&self, surface: &wl_surface::WlSurface, tag: u32) -> Result<()> {
    self.draw_color(surface, tag, [0x33, 0x66, 0xaa, 0xff])
  }

  fn draw_color(&self, surface: &wl_surface::WlSurface, tag: u32, color: [u8; 4]) -> Result<()> {
    let buffer = self.color_buffer(color)?;
    surface.attach(Some(&buffer), 0, 0);
    let _callback = surface.frame(&self.queue.handle(), tag);
    surface.commit();

    Ok(())
  }

  fn color_buffer(&self, color: [u8; 4]) -> Result<wl_buffer::WlBuffer> {
    self.pixel_buffer(&color.repeat(4096))
  }

  fn pixel_buffer(&self, bytes: &[u8]) -> Result<wl_buffer::WlBuffer> {
    let handle = self.queue.handle();
    let descriptor =
      console_operating_system_descriptors::memory::anonymous("console-compositor-test")?;
    let mut pixels = File::from(descriptor);
    pixels.write_all(bytes)?;
    let pool = self.shared.create_pool(pixels.as_fd(), 16_384, &handle, ());
    let buffer = pool.create_buffer(0, 64, 64, 256, wl_shm::Format::Xrgb8888, &handle, ());
    pool.destroy();

    Ok(buffer)
  }

  #[must_use]
  fn menu(
    &self,
    parent: &xdg_surface::XdgSurface,
    at: (i32, i32),
    tag: u32,
  ) -> std::result::Result<Menu, Never> {
    self.positioned_menu(parent, at, tag, MenuPosition::Fixed)
  }

  fn positioned_menu(
    &self,
    parent: &xdg_surface::XdgSurface,
    at: (i32, i32),
    tag: u32,
    mode: MenuPosition,
  ) -> std::result::Result<Menu, Never> {
    let handle = self.queue.handle();
    let Ok(surface) = self.surface();
    let shell_surface = self.shell.get_xdg_surface(&surface, &handle, ());
    let Ok(positioner) = self.menu_positioner(at, mode);
    let popup = shell_surface.get_popup(Some(parent), &positioner, &handle, tag);
    positioner.destroy();

    Ok(Menu {
      surface,
      shell_surface,
      popup,
    })
  }

  fn menu_positioner(
    &self,
    at: (i32, i32),
    mode: MenuPosition,
  ) -> std::result::Result<xdg_positioner::XdgPositioner, Never> {
    let positioner = self.shell.create_positioner(&self.queue.handle(), ());
    positioner.set_size(100, 80);
    positioner.set_anchor_rect(at.0, at.1, 10, 10);
    positioner.set_anchor(xdg_positioner::Anchor::BottomRight);
    positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
    positioner.set_constraint_adjustment(
      xdg_positioner::ConstraintAdjustment::FlipX | xdg_positioner::ConstraintAdjustment::FlipY,
    );

    match mode {
      MenuPosition::Fixed => {}
      MenuPosition::Reactive => positioner.set_reactive(),
    }

    Ok(positioner)
  }

  fn acknowledge_held_popup(&mut self) -> Result<()> {
    let held = self.events.held_configure.as_mut().ok_or("no held popup")?;
    let serial = held.serial.take().ok_or("no configure to acknowledge")?;
    held.shell.ack_configure(serial);

    self.roundtrip()
  }
}

#[test]
fn nested_full_upload_returns_to_partial_repair_and_cursor_composition() -> Result<()> {
  use console_core_geometry::{Point, Size};

  let directory = LocalTemporaryDirectories::run(private("nested-packed"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::borderless_at(directory, Some(&socket))?;
  let mut client = Client::connect(&nested)?;
  let window = client.configure_window("packed")?;
  host.watch_pixels(vec![Point::default(), Point { x: 90, y: 80 }])?;
  let size = Size {
    width: 400,
    height: 240,
  };
  let background = [0x51, 0x33, 0x12, 0xff];
  let patch = [0x84, 0x10, 0xa2, 0xff];

  for (tag, color) in [
    (1, [1, 2, 3, 0]),
    (2, [0x33, 0x55, 0x11, 0xff]),
    (3, background),
    (4, patch),
  ] {
    let (file, buffer) = desktop_shell::pixels(&client, size)?;
    file.write_all_at(&color.repeat(96_000), 0)?;
    window.surface.attach(Some(&buffer), 0, 0);

    match tag {
      4 => window.surface.damage_buffer(0, 0, 1, 1),
      _ => window.surface.damage_buffer(0, 0, 400, 240),
    }

    let _callback = window.surface.frame(&client.queue.handle(), tag);
    window.surface.commit();
    await_frame(&mut client, tag)?;
    let [blue, green, red, _] = color;
    host.await_pixel(0, [blue, green, red, 255])?;
    assert_eq!(client.events.released.as_ref(), Some(&buffer));
    file.write_all_at(&[0_u8; 4].repeat(96_000), 0)?;

    match tag {
      2 => {
        let captured = desktop_shell::capture_pixel(&mut client, [90, 80])?;
        assert_eq!(captured, color);
      }
      _ => {}
    }
  }

  host.await_pixel(1, background)?;
  host.send(host::Event::Enter { x: 90.0, y: 80.0 })?;
  host.await_pixel(1, [0x10, 0x10, 0x10, 0xff])?;
  host.send(host::Event::Leave)?;
  host.await_pixel(1, background)?;
  host.await_pixel(0, patch)?;
  nested.stop()?;
  host.stop()
}

#[test]
fn nested_redraws_wait_for_the_host_and_keep_the_latest_commit() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("nested-pacing"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::launch_at(directory, Some(&socket), None)?;
  let (mut client, window) = Client::with_window(&nested, "paced")?;
  host.watch_pixels(vec![console_core_geometry::Point { x: 90, y: 80 }])?;
  host.hold_frames()?;

  let latest = [0xa1, 0x53, 0x29, 0xff];
  client.draw_color(&window.surface, 1, [1, 2, 3, 255])?;
  client.roundtrip()?;
  client.draw_color(&window.surface, 2, [4, 5, 6, 255])?;
  client.roundtrip()?;
  client.draw_color(&window.surface, 3, latest)?;
  client.roundtrip()?;
  assert!(!client.events.callbacks.contains(&2));
  assert!(!client.events.callbacks.contains(&3));
  let captured_latest = desktop_shell::capture_pixel(&mut client, [90, 80])?;
  assert_eq!(captured_latest, latest);
  assert!(!client.events.callbacks.contains(&3));

  host.send(host::Event::ReleaseFrames)?;
  await_frame(&mut client, 3)?;
  assert!(client.events.callbacks.contains(&1));
  assert!(client.events.callbacks.contains(&2));
  host.await_pixel(0, latest)?;
  nested.stop()?;
  host.stop()
}

#[test]
fn partial_damage_uses_the_latest_deferred_repaint_as_its_background() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("nested-deferred-damage"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::borderless_at(directory, Some(&socket))?;
  let (mut client, window) = Client::with_window(&nested, "paced-partial")?;
  host.hold_frames()?;
  client.draw_color(&window.surface, 1, [1, 2, 3, 255])?;
  client.roundtrip()?;

  let background = [0x51, 0x33, 0x12, 0xff];
  let patch = [0x84, 0x10, 0xa2, 0xff];
  client.draw_color(&window.surface, 2, background)?;
  let buffer = client.color_buffer(patch)?;
  window.surface.attach(Some(&buffer), 0, 0);
  window.surface.damage_buffer(0, 0, 1, 1);
  let _callback = window.surface.frame(&client.queue.handle(), 3);
  window.surface.commit();
  client.roundtrip()?;
  let captured_patch = desktop_shell::capture_pixel(&mut client, [0, 0])?;
  assert_eq!(captured_patch, patch);
  let captured_background = desktop_shell::capture_pixel(&mut client, [90, 80])?;
  assert_eq!(captured_background, background);
  assert!(!client.events.callbacks.contains(&3));

  host.send(host::Event::ReleaseFrames)?;
  await_frame(&mut client, 3)?;
  nested.stop()?;
  host.stop()
}

#[test]
fn nested_cursor_damage_stays_local_and_waits_for_a_released_buffer() -> Result<()> {
  use console_core_geometry::{Point, Rectangle, Size};

  let directory = LocalTemporaryDirectories::run(private("nested-cursor-damage"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::borderless_at(directory, Some(&socket))?;
  let mut client = Client::connect(&nested)?;
  let _pointer = client.seat.get_pointer(&client.queue.handle(), ());
  let root = client.window("cursor-damage")?;
  let rectangle = |x, y, width, height| Rectangle {
    origin: Point { x, y },
    size: Size { width, height },
  };

  expect_host_damage(
    &host,
    &[rectangle(0, 0, 400, 240)],
    "missing full host damage",
  )?;
  host.send(host::Event::Enter { x: 10.0, y: 10.0 })?;
  expect_host_damage(
    &host,
    &[rectangle(10, 10, 9, 13)],
    "missing cursor entry damage",
  )?;
  host.send(host::Event::Motion { x: 18.0, y: 16.0 })?;
  expect_host_damage(
    &host,
    &[rectangle(10, 10, 9, 13), rectangle(18, 16, 9, 13)],
    "missing combined cursor damage",
  )?;

  hold_cursor_frames(&host)?;

  host.send(host::Event::Motion { x: 60.0, y: 16.0 })?;
  client.wait_for(
    |observed| Ok(observed.events.pointer_at == Some((120.0, 32.0))),
    "guest did not receive cursor motion while host buffers were busy",
  )?;
  let busy_damage = host.damage()?;
  assert_eq!(
    busy_damage,
    [rectangle(40, 16, 9, 13), rectangle(50, 16, 9, 13)]
  );
  let _frame = root.surface.frame(&client.queue.handle(), 42);
  root.surface.commit();
  client.roundtrip()?;
  assert!(!client.events.callbacks.contains(&42));

  host.send(host::Event::ReleaseBuffers)?;
  expect_host_damage(
    &host,
    &[rectangle(50, 16, 9, 13), rectangle(60, 16, 9, 13)],
    "pending cursor damage was not submitted on release",
  )?;
  client.wait_for(
    |observed| Ok(observed.events.callbacks.contains(&42)),
    "guest frame callback was not delivered after the host released its buffers",
  )?;

  nested.stop()?;
  host.stop()
}

fn hold_cursor_frames(host: &host::Host) -> Result<()> {
  use console_core_geometry::{Point, Rectangle, Size};

  host.hold_buffers()?;

  for (x, previous) in [(30_i32, 18), (40, 30), (50, 40)] {
    host.send(host::Event::Motion {
      x: f64::from(x),
      y: 16.0,
    })?;
    let damage = [previous, x].map(|left| Rectangle {
      origin: Point { x: left, y: 16 },
      size: Size {
        width: 9,
        height: 13,
      },
    });
    expect_host_damage(host, &damage, "missing held host buffer")?;
  }

  Ok(())
}

fn expect_host_damage(
  host: &host::Host,
  expected: &[console_core_geometry::Rectangle<i32>],
  description: &str,
) -> Result<()> {
  await_host(host, description, |display| {
    let damage = display.damage()?;
    Ok((damage == expected).then_some(()))
  })
}

fn await_host(
  mut host: &host::Host,
  description: &str,
  compare: impl Fn(&host::Host) -> Result<Option<()>>,
) -> Result<()> {
  await_match(
    &mut host,
    Duration::from_secs(5),
    |display| compare(display),
    description,
  )
}

#[test]
fn nested_partial_buffer_damage_repaints_every_scaled_sample() -> Result<()> {
  use console_core_geometry::{Point, Rectangle, Size};

  let directory = LocalTemporaryDirectories::run(private("nested-buffer-damage"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::borderless_at(directory, Some(&socket))?;
  let (mut client, window) = Client::with_window(&nested, "partial-buffer-damage")?;
  host.watch_pixels(vec![
    Point { x: 0, y: 0 },
    Point { x: 6, y: 3 },
    Point { x: 7, y: 3 },
    Point { x: 6, y: 4 },
  ])?;

  let original = [0x33, 0x66, 0xaa, 0xff];
  let updated = [0x22, 0x44, 0xee, 0xff];
  let mut pixels = original.repeat(4096);
  let first = pixels
    .first_chunk_mut()
    .ok_or("missing first buffer pixel")?;
  *first = updated;
  let buffer = client.pixel_buffer(&pixels)?;
  window.surface.attach(Some(&buffer), 0, 0);
  window.surface.damage_buffer(0, 0, 1, 1);
  let _callback = window.surface.frame(&client.queue.handle(), 42);
  window.surface.commit();
  await_frame(&mut client, 42)?;

  expect_host_scene(
    &host,
    Some(Rectangle {
      origin: Point { x: 0, y: 0 },
      size: Size {
        width: 7,
        height: 4,
      },
    }),
    [updated, updated, original, original],
    "partial damage missed an output pixel sampled from the updated buffer pixel",
  )?;

  nested.stop()?;
  host.stop()
}

#[test]
fn nested_separate_rows_reach_the_host_without_repainting_the_gap() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("nested-separate-rows"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::borderless_at(directory, Some(&socket))?;
  commit_separate_rows(&host, &nested)?;
  nested.stop()?;
  host.stop()
}

fn commit_separate_rows(host: &host::Host, nested: &Server) -> Result<()> {
  use console_core_geometry::Point;

  let (mut client, window) = Client::with_window(nested, "separate-rows")?;
  let surface = &window.surface;
  host.watch_pixels(vec![
    Point { x: 0, y: 0 },
    Point { x: 399, y: 4 },
    Point { x: 0, y: 236 },
    Point { x: 399, y: 239 },
  ])?;

  let original = [0x33, 0x66, 0xaa, 0xff];
  let updated = [0x22, 0x44, 0xee, 0xff];
  let buffer = client.pixel_buffer(&updated.repeat(4096))?;
  surface.attach(Some(&buffer), 0, 0);
  surface.damage_buffer(0, 0, 64, 1);
  surface.damage(0, 63, 64, 1);
  let _callback = surface.frame(&client.queue.handle(), 42);
  surface.commit();
  await_frame(&mut client, 42)?;

  check_separate_rows(host, [updated, original, original, updated])
}

fn check_separate_rows(host: &host::Host, expected: [[u8; 4]; 4]) -> Result<()> {
  use console_core_geometry::{Point, Rectangle, Size};

  let band = |y, height| Rectangle {
    origin: Point { x: 0, y },
    size: Size { width: 400, height },
  };
  expect_host_damage(
    host,
    &[band(0, 4), band(237, 3)],
    "missing separate scaled rows",
  )?;
  expect_host_scene(host, None, expected, "clean rows were overwritten")
}

#[test]
fn nested_floating_window_repaints_visible_damage_and_keeps_cursor_background_current()
-> Result<()> {
  use console_core_geometry::{Point, Rectangle, Size};

  let directory = LocalTemporaryDirectories::run(private("nested-window-damage"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::launch_at(directory, Some(&socket), None)?;
  let (_base_client, _base) = Client::with_window(&nested, "stationary")?;
  let (mut client, floating) = Client::with_window(&nested, "moving")?;
  let windows = nested.windows()?;
  let window = windows
    .iter()
    .find(|window| window.app_id.as_ref() == "moving")
    .ok_or("missing floating window")?;
  let place = |x| {
    applied(
      &nested,
      json!({
        "action": "set_floating_geometry", "id": window.id, "x": x, "y": 80,
        "width": 160, "height": 160
      }),
    )
  };
  place(80)?;
  let _settled = floating.surface.frame(&client.queue.handle(), 42);
  floating.surface.commit();
  await_frame(&mut client, 42)?;
  host.watch_pixels(vec![
    Point { x: 55, y: 60 },
    Point { x: 90, y: 60 },
    Point { x: 145, y: 60 },
    Point { x: 200, y: 160 },
  ])?;

  let stationary = [0x33, 0x66, 0xaa, 0xff];
  let moving = [0x22, 0x44, 0xee, 0xff];
  let cursor = [0x10, 0x10, 0x10, 0xff];
  let rectangle = |x, y, width, height| Rectangle {
    origin: Point { x, y },
    size: Size { width, height },
  };

  client.draw_color(&floating.surface, 43, moving)?;
  await_frame(&mut client, 43)?;
  expect_host_scene(
    &host,
    Some(rectangle(40, 40, 80, 80)),
    [moving, moving, stationary, stationary],
    "window paint did not stay within its bounds",
  )?;

  host.send(host::Event::Enter { x: 90.0, y: 60.0 })?;
  expect_host_scene(
    &host,
    None,
    [moving, cursor, stationary, stationary],
    "cursor did not appear over the window",
  )?;
  place(160)?;
  expect_host_scene(
    &host,
    Some(rectangle(40, 40, 120, 80)),
    [stationary, cursor, moving, stationary],
    "moving the window did not repair its old and new bounds",
  )?;

  expect_repaint_under_cursor(&host, &mut client, &floating.surface, [stationary, cursor])?;

  nested.stop()?;
  host.stop()
}

fn expect_repaint_under_cursor(
  host: &host::Host,
  client: &mut Client,
  surface: &wl_surface::WlSurface,
  [stationary, cursor]: [[u8; 4]; 2],
) -> Result<()> {
  use console_core_geometry::{Point, Rectangle, Size};

  let repainted = [0x55, 0xbb, 0x22, 0xff];
  client.draw_color(surface, 44, repainted)?;
  await_frame(client, 44)?;
  let damage = Rectangle {
    origin: Point { x: 80, y: 40 },
    size: Size {
      width: 80,
      height: 80,
    },
  };
  expect_host_scene(
    host,
    Some(damage),
    [stationary, cursor, repainted, stationary],
    "new window pixels did not update beneath the cursor",
  )?;
  host.send(host::Event::Motion { x: 180.0, y: 60.0 })?;
  expect_host_scene(
    host,
    None,
    [stationary, repainted, repainted, stationary],
    "cursor motion restored stale window pixels",
  )
}

fn expect_host_scene(
  host: &host::Host,
  expected_damage: Option<console_core_geometry::Rectangle<i32>>,
  expected_pixels: [[u8; 4]; 4],
  description: &str,
) -> Result<()> {
  let observed = await_host(host, description, |display| {
    let frame = display.frame()?;
    match (expected_damage, frame.damage.as_slice()) {
      (Some(bounds), [actual]) if bounds == *actual => {}
      (Some(_), _) => return Ok(None),
      (None, _) => {}
    }

    match frame.samples {
      host::PixelSamples::Captured(pixels) => {
        Ok((pixels.as_slice() == expected_pixels.as_slice()).then_some(()))
      }
      host::PixelSamples::Waiting => Ok(None),
      host::PixelSamples::Failed(fault) => Err(Failure::from(fault)),
    }
  });

  match observed {
    Ok(()) => Ok(()),
    Err(fault) => {
      let frame = host.frame()?;

      Err(Failure::from(format!("{fault}. Observed {frame:?}")))
    }
  }
}

fn expect_nested_click_and_key(
  host: &host::Host,
  client: &mut Client,
  root: &wl_surface::WlSurface,
) -> Result<u32> {
  host.send(host::Event::Enter { x: 60.0, y: 41.0 })?;
  host.send(host::Event::Key)?;
  host.send(host::Event::Click)?;
  client.wait_for(
    |observed| {
      Ok(matches!(
        (observed.events.clicks.len(), observed.events.keys.len()),
        (1, 2)
      ))
    },
    "nested client did not receive host click and keystroke",
  )?;
  let events = &client.events;
  let expected_keys = [
    (30, WEnum::Value(wl_keyboard::KeyState::Pressed)),
    (30, WEnum::Value(wl_keyboard::KeyState::Released)),
  ];

  match (
    events.keymap.as_slice(),
    events.repeat,
    events.keyboard_focus.as_ref(),
  ) {
    (host::KEYMAP, Some((19, 470)), Some(focus)) => match Equality::from(focus == root) {
      Equality::Equal => {}
      Equality::Unequal => {
        return Err(Failure::from(
          "nested keyboard focus moved to another surface",
        ));
      }
    },
    _ => {
      return Err(Failure::from(
        "nested input lost the keymap, repeat settings, or keyboard focus",
      ));
    }
  }

  match Equality::from(
    (events.pointer_at, events.keys.as_slice())
      == (Some((120.0, 82.0)), expected_keys.as_slice()),
  ) {
    Equality::Equal => {}
    Equality::Unequal => {
      return Err(Failure::from(
        "nested input lost pointer motion or key edges",
      ));
    }
  }

  let serial = client
    .events
    .clicks
    .first()
    .copied()
    .ok_or("missing popup grab serial")?;

  Ok(serial)
}

fn map_grabbed_menu(
  client: &mut Client,
  parent: &xdg_surface::XdgSurface,
  serial: u32,
) -> Result<Menu> {
  let Ok(menu) = client.menu(parent, (100, 70), 1);
  menu.popup.grab(&client.seat, serial);
  menu.surface.commit();
  client.wait_for(
    |observed| Ok(!observed.events.menus.is_empty()),
    "grabbed menu never configured",
  )?;
  client.draw(&menu.surface, 1)?;
  client.wait_for(
    |observed| Ok(observed.events.keyboard_focus.as_ref() == Some(&menu.surface)),
    "menu failed to take keyboard focus",
  )?;

  Ok(menu)
}

#[test]
fn nested_mode_forwards_host_input_and_dismisses_a_grabbed_menu() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("nested-host-input"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::borderless(Some(&socket))?;
  let (mut client, root) = Client::with_window(&nested, "interactive")?;
  let handle = client.queue.handle();
  let _pointer = client.seat.get_pointer(&handle, ());
  let _keyboard = client.seat.get_keyboard(&handle, ());
  let serial = expect_nested_click_and_key(&host, &mut client, &root.surface)?;
  let menu = map_grabbed_menu(&mut client, &root.shell_surface, serial)?;

  host.send(host::Event::Motion { x: 75.0, y: 60.0 })?;
  host.send(host::Event::Click)?;
  client.wait_for(
    |observed| Ok(observed.events.clicks.len() == 2),
    "click inside the popup did not reach the client",
  )?;
  assert_eq!(client.events.pointer_focus.as_ref(), Some(&menu.surface));
  assert_eq!(client.events.pointer_at, Some((40.0, 40.0)));

  host.send(host::Event::Motion { x: 25.0, y: 25.0 })?;
  host.send(host::Event::Click)?;
  client.wait_for(
    |observed| Ok(observed.events.dismissed == [1]),
    "click outside the menu failed to dismiss the grab",
  )?;
  assert_eq!(client.events.clicks.len(), 2);
  assert_eq!(client.events.keyboard_focus.as_ref(), Some(&root.surface));
  host.send(host::Event::Leave)?;
  client.wait_for(
    |observed| {
      Ok(matches!(
        (
          &observed.events.keyboard_focus,
          &observed.events.pointer_focus
        ),
        (None, None)
      ))
    },
    "client kept focus after the outer window lost it",
  )?;

  nested.stop()?;
  host.stop()?;
  LocalFiles::run(filesystem::remove_folder_tree(directory)).map_err(Failure::from)
}

#[test]
fn a_headless_display_reports_that_physical_power_is_unavailable() -> Result<()> {
  use console_compositor::native::{self, Error};
  use console_compositor_core::output::Power;

  let mut server = Server::start()?;
  let Ok(control) = native::control_path(&server.display);
  assert!(matches!(
    console_compositor::native::LocalDatagrams::run(native::set_display_power(
      &control,
      Power::Off
    )),
    Err(Error::Unsupported)
  ));
  let (_client, _window) = Client::with_window(&server, "virtual-display")?;
  server.tiles(&[("virtual-display", 3, 3, 794, 474)])?;

  server.stop()
}

fn shake_client_cursor(
  client: &mut Client,
  host: &host::Host,
  color: [u8; 4],
) -> Result<[u8; 4]> {
  host.watch_pixels(vec![console_core_geometry::Point { x: 46, y: 30 }])?;
  let initial = desktop_shell::capture_cursor_pixel(client, [96, 55])?;
  check_cursor_shake(host, color)?;
  client.roundtrip()?;

  Ok(initial)
}

#[doc = "The watched pixel stays left of the normal cursor throughout the sweep."]
fn check_cursor_shake(host: &host::Host, color: [u8; 4]) -> Result<()> {
  let background = [0x33, 0x66, 0xaa, 0xff];

  for x in [90.0, 50.0, 90.0, 50.0] {
    host.send(host::Event::Motion { x, y: 30.0 })?;
  }

  host.await_pixel(0, color)?;
  host.await_pixel(0, background)
}

fn cursor_owner() -> Result<(host::Host, Server, Client, Window)> {
  let directory = LocalTemporaryDirectories::run(private("client-cursor"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let nested = Server::launch(Some(&socket))?;
  let (client, window) = Client::with_window(&nested, "cursor-owner")?;

  Ok((host, nested, client, window))
}

fn enter_cursor_owner(host: &host::Host, client: &mut Client) -> Result<u32> {
  host.send(host::Event::Enter { x: 50.0, y: 30.0 })?;
  await_match(
    client,
    Duration::from_secs(5),
    |observed| {
      observed.roundtrip()?;
      Ok(observed.events.pointer_enter.map(|_| ()))
    },
    "cursor owner did not get pointer focus",
  )?;

  client
    .events
    .pointer_enter
    .ok_or_else(|| Failure::from("missing cursor serial"))
}

fn show_client_cursor(
  client: &mut Client,
  pointer: &wl_pointer::WlPointer,
  serial: u32,
  color: [u8; 4],
) -> Result<wl_surface::WlSurface> {
  let Ok(cursor) = client.surface();
  client.draw_color(&cursor, 1, color)?;
  pointer.set_cursor(serial, Some(&cursor), 4, 5);
  await_frame(client, 1)?;

  Ok(cursor)
}

fn clear_client_cursor(
  client: &mut Client,
  pointer: &wl_pointer::WlPointer,
  serial: u32,
) -> Result<([u8; 4], [u8; 4])> {
  pointer.set_cursor(serial.wrapping_add(1), None, 0, 0);
  let retained = desktop_shell::capture_cursor_pixel(client, [96, 55])?;
  pointer.set_cursor(serial, None, 0, 0);
  let cleared = desktop_shell::capture_cursor_pixel(client, [96, 55])?;

  Ok((retained, cleared))
}

#[test]
fn client_cursor_renders_and_completes_frame_callbacks() -> Result<()> {
  let (host, mut nested, mut client, window) = cursor_owner()?;
  let pointer = client.seat.get_pointer(&client.queue.handle(), ());
  let serial = enter_cursor_owner(&host, &mut client)?;
  assert_eq!(client.events.pointer_focus.as_ref(), Some(&window.surface));
  let color = [0x12, 0x34, 0x56, 0xff];
  let _cursor = show_client_cursor(&mut client, &pointer, serial, color)?;
  let before = client.events.pointer_at;
  let initial = shake_client_cursor(&mut client, &host, color)?;
  assert_eq!(initial, color);
  assert_eq!(client.events.pointer_at, before);

  let (retained, cleared) = clear_client_cursor(&mut client, &pointer, serial)?;
  assert_eq!(retained, color);
  assert_eq!(cleared, [0x33, 0x66, 0xaa, 0xff]);

  nested.stop().and_then(|()| host.stop())
}

#[test]
fn desktop_colors_follow_theme_edits_and_keep_explicit_borders() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("desktop-colors"))?;
  let theme = directory.join("console/color-theme");
  let config = directory.join("compositor.json");
  let mut server = themed_server(directory, &config, &theme)?;
  let (mut client, _window) = Client::with_window(&server, "theme")?;
  check_theme_change(&server, &mut client, &theme)?;
  check_border_override(&server, &mut client, &config)?;

  server.stop()
}

fn themed_server(directory: PathBuf, config: &Path, theme: &Path) -> Result<Server> {
  let settings = json!({"version": 1, "tiling": {"inset": 6, "border_width": 2}});
  write_configuration(config, &settings)?;
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    theme,
    b"Blossom\npink=112233\nnight=102030\n",
  ))?;
  let server = Server::launch_at(directory, None, Some(config))?;

  Ok(server)
}

fn check_theme_change(server: &Server, client: &mut Client, theme: &Path) -> Result<()> {
  server.tiles(&[("theme", 6, 6, 788, 468)])?;
  check_theme_pixels(client, [51, 34, 17, 255], [48, 32, 16, 255])?;
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    theme,
    b"Blossom\npink=445566\nnight=010203\n",
  ))?;

  applied(server, json!({"action": "reload_configuration"}))?;
  check_theme_pixels(client, [102, 85, 68, 255], [3, 2, 1, 255])
}

fn check_theme_pixels(client: &mut Client, border: [u8; 4], ground: [u8; 4]) -> Result<()> {
  let active = desktop_shell::capture_pixel(client, [5, 20])?;
  let background = desktop_shell::capture_pixel(client, [0, 20])?;

  match Equality::from((active, background) == (border, ground)) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(format!(
      "expected border {border:?} on {ground:?}, got {active:?} on {background:?}"
    ))),
  }
}

fn check_border_override(server: &Server, client: &mut Client, config: &Path) -> Result<()> {
  let settings = json!({
    "version": 1,
    "tiling": {"inset": 6, "border_width": 2, "active_border": [42, 43, 44]}
  });
  write_configuration(config, &settings)?;
  applied(server, json!({"action": "reload_configuration"}))?;

  check_theme_pixels(client, [44, 43, 42, 255], [3, 2, 1, 255])
}

#[test]
fn default_tiles_have_three_pixel_borders_and_fullscreen_has_none() -> Result<()> {
  let mut server = Server::start()?;
  let (mut client, window) = Client::with_window(&server, "border")?;
  server.tiles(&[("border", 3, 3, 794, 474)])?;

  for x in 0..3 {
    let border = desktop_shell::capture_pixel(&mut client, [x, 20])?;
    assert_eq!(border, [0xe7, 0xc2, 0xff, 0xff]);
  }

  let content = desktop_shell::capture_pixel(&mut client, [3, 20])?;
  assert_eq!(content, [0x33, 0x66, 0xaa, 0xff]);

  window.toplevel.set_fullscreen(None);
  client.roundtrip()?;
  server.tiles(&[("border", 0, 0, 800, 480)])?;
  let edge = desktop_shell::capture_pixel(&mut client, [0, 20])?;
  assert_eq!(edge, content);

  server.stop()
}

#[test]
fn nested_hover_updates_keyboard_focus_and_border_and_respects_grabs() -> Result<()> {
  use console_compositor_core::input::Press;

  let directory = LocalTemporaryDirectories::run(private("hover-focus"))?;
  let host_path = directory.join("host");
  let config = directory.join("compositor.json");
  let mut settings = json!({"version": 1, "tiling": {"inset": 8, "border_width": 2}});
  write_configuration(&config, &settings)?;
  let host = host::Host::start(&host_path)?;
  let mut server = Server::launch_at(directory, Some(&host_path), Some(&config))?;
  let mut client = Client::connect(&server)?;
  let handle = client.queue.handle();
  let _pointer = client.seat.get_pointer(&handle, ());
  let _keyboard = client.seat.get_keyboard(&handle, ());
  let left = client.window("left")?;
  let right = client.window("right")?;

  host.send(host::Event::Enter { x: 50.0, y: 30.0 })?;
  expect_keyboard_focus(&mut client, &left)?;
  let initial_border = desktop_shell::capture_pixel(&mut client, [7, 40])?;
  assert_eq!(initial_border, [0xe7, 0xc2, 0xff, 0xff]);

  host.send(host::Event::Button {
    code: KeyCode::BTN_LEFT,
    press: Press::Down,
  })?;
  host.send(host::Event::Motion { x: 250.0, y: 30.0 })?;
  client.wait_for(
    |observed| Ok(observed.events.pointer_at == Some((492.0, 52.0))),
    "held pointer button did not keep motion on the left window",
  )?;
  assert_eq!(client.events.keyboard_focus.as_ref(), Some(&left.surface));
  host.send(host::Event::Button {
    code: KeyCode::BTN_LEFT,
    press: Press::Up,
  })?;
  host.send(host::Event::Motion { x: 251.0, y: 30.0 })?;
  expect_keyboard_focus(&mut client, &right)?;
  let active_border = desktop_shell::capture_pixel(&mut client, [407, 40])?;
  assert_eq!(active_border, [0xe7, 0xc2, 0xff, 0xff]);
  let inactive_border = desktop_shell::capture_pixel(&mut client, [7, 40])?;
  assert_eq!(inactive_border, [0x8e, 0x7d, 0x8a, 0xff]);

  let fields = settings
    .as_object_mut()
    .ok_or("test settings must be an object")?;
  let _previous = fields.insert(String::from("focus_policy"), json!("click_to_focus"));
  write_configuration(&config, &settings)?;
  applied(&server, json!({"action": "reload_configuration"}))?;
  host.send(host::Event::Motion { x: 50.0, y: 31.0 })?;
  client.wait_for(
    |observed| Ok(observed.events.pointer_focus.as_ref() == Some(&left.surface)),
    "click-to-focus did not update pointer focus on hover",
  )?;
  assert_eq!(client.events.keyboard_focus.as_ref(), Some(&right.surface));
  host.send(host::Event::Click)?;
  expect_keyboard_focus(&mut client, &left)?;

  server.stop()?;
  host.stop()
}

#[test]
fn configuration_loads_from_xdg_and_reloads_bindings_and_named_scripts_together() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("config-host"))?;
  let host_path = directory.join("host");
  let host = host::Host::start(&host_path)?;
  let session = LocalTemporaryDirectories::run(private("config-session"))?;
  let config = session.join("console/compositor.json");
  let startup_marker = directory.join("started");
  let reload_marker = directory.join("reloaded");
  let binding_marker = directory.join("bound");
  let Ok(startup) = script_marker("startup", &startup_marker, MarkerText("startup"));
  let Ok(reload) = script_marker("reload", &reload_marker, MarkerText("reload"));
  let Ok(binding) = script_marker(
    "binding",
    &binding_marker,
    MarkerText("binding $HOME ; literal"),
  );
  let settings = |command: Value, start_script: &Value| {
    json!({
      "version": 1,
      "bindings": [{"key": "KEY_A", "modifiers": [], "command": command}],
      "scripts": [start_script, reload, binding],
      "on_start": ["startup"],
      "on_reload": ["reload"]
    })
  };
  write_configuration(
    &config,
    &settings(
      json!({"action": "switch_workspace", "workspace": 4}),
      &startup,
    ),
  )?;
  let mut server = Server::launch_at(session, Some(&host_path), None)?;
  let (_client, _window) = Client::with_window(&server, "configured")?;
  host.send(host::Event::Enter { x: 20.0, y: 20.0 })?;
  check_script_marker(&startup_marker, &server.display, "startup")?;
  host.send(host::Event::Key)?;
  expect_active_workspace(&server, 4)?;

  write_configuration(
    &config,
    &settings(json!({"action": "run_script", "name": "missing"}), &startup),
  )?;
  expect_configuration_rejected(&server, &host, &reload_marker)?;

  let Ok(replaced) = script_marker("startup", &startup_marker, MarkerText("after reload"));
  write_configuration(
    &config,
    &settings(
      json!({"action": "run_script", "name": "binding"}),
      &replaced,
    ),
  )?;
  applied(&server, json!({"action": "reload_configuration"}))?;
  check_script_marker(&reload_marker, &server.display, "reload")?;
  check_script_marker(&startup_marker, &server.display, "startup")?;
  host.send(host::Event::Key)?;
  check_script_marker(&binding_marker, &server.display, "binding $HOME ; literal")?;

  let unknown: ControlStatus =
    server.request(json!({"action": "run_script", "name": "missing"}))?;
  assert!(
    matches!(unknown, ControlStatus::UnknownScript),
    "{unknown:?}"
  );
  applied(&server, json!({"action": "run_script", "name": "startup"}))?;
  check_script_marker(&startup_marker, &server.display, "after reload")?;

  server.stop()?;
  host.stop()?;
  LocalFiles::run(filesystem::remove_folder_tree(directory))?;

  Ok(())
}

fn expect_configuration_rejected(
  server: &Server,
  host: &host::Host,
  reload_marker: &Path,
) -> Result<()> {
  let rejected: ControlStatus = server.request(json!({"action": "reload_configuration"}))?;
  let message = match rejected {
    ControlStatus::ConfigurationFailed { message } => message,
    unexpected @ (ControlStatus::Applied
    | ControlStatus::InvalidRequest
    | ControlStatus::UnsupportedVersion
    | ControlStatus::UnknownScript) => {
      return Err(Failure::from(format!(
        "expected configuration failure, got {unexpected:?}"
      )));
    }
  };

  match Equality::from(message.contains("missing")) {
    Equality::Equal => {}
    Equality::Unequal => {
      return Err(Failure::from(format!(
        "expected a missing script failure, got {message:?}"
      )));
    }
  }

  applied(
    server,
    json!({"action": "switch_workspace", "workspace": 1}),
  )?;
  host.send(host::Event::Key)?;
  expect_active_workspace(server, 4)?;
  let hook = LocalFiles::run(filesystem::link_metadata(reload_marker));

  match hook {
    Ok(_) => Err(Failure::from(
      "the reload hook ran for an invalid configuration",
    )),
    Err(fault) => match Equality::from(fault.kind() == io::ErrorKind::NotFound) {
      Equality::Equal => Ok(()),
      Equality::Unequal => Err(Failure::from(fault)),
    },
  }
}

#[test]
fn an_explicit_configuration_stays_active_when_its_file_disappears() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("explicit-config"))?;
  let config = directory.join("selected.json");
  let marker = directory.join("marker");
  let Ok(selected) = script_marker("selected", &marker, MarkerText("explicit"));
  let settings = json!({
    "version": 1,
    "scripts": [selected],
    "on_start": ["selected"]
  });
  write_configuration(
    &directory.join("console/compositor.json"),
    &json!({"version": 0}),
  )?;
  write_configuration(&config, &settings)?;
  let mut server = Server::launch_at(directory, None, Some(&config))?;
  check_script_marker(&marker, &server.display, "explicit")?;
  LocalFiles::run(filesystem::remove_file(&config))?;
  let reply: ControlStatus = server.request(json!({"action": "reload_configuration"}))?;
  assert!(
    matches!(reply, ControlStatus::ConfigurationFailed { .. }),
    "{reply:?}"
  );
  LocalFiles::run(filesystem::remove_file(&marker))?;
  applied(&server, json!({"action": "run_script", "name": "selected"}))?;
  check_script_marker(&marker, &server.display, "explicit")?;
  server.stop()
}

#[test]
fn saving_a_config_in_a_new_xdg_directory_wakes_an_idle_compositor() -> Result<()> {
  let mut server = Server::start()?;
  let config = server.directory.join("console/compositor.json");
  let marker = server.directory.join("watched-config");
  let settings = |script: Value| {
    json!({
      "version": 1,
      "scripts": [script],
      "on_reload": ["saved"]
    })
  };
  let Ok(first) = script_marker("saved", &marker, MarkerText("first save"));
  write_configuration(&config, &settings(first))?;
  check_script_marker(&marker, &server.display, "first save")?;

  let Ok(replacement) = script_marker("saved", &marker, MarkerText("atomic replacement"));
  write_configuration(&config, &settings(replacement))?;
  check_script_marker(&marker, &server.display, "atomic replacement")?;

  server.stop()
}

struct MarkerText<'a>(&'a str);

fn script_marker(
  name: &str,
  marker: &Path,
  text: MarkerText<'_>,
) -> std::result::Result<Value, console_core_never::Never> {
  Ok(json!({
    "name": name,
    "program": "sh",
    "args": ["-c", "printf '%s\\n' \"$WAYLAND_DISPLAY\" \"$CONSOLE_COMPOSITOR_CONTROL\" \"$1\" > \"$2\"", "script", text.0, marker]
  }))
}

#[derive(serde::Serialize)]
struct TileSpacing {
  inset: u8,
  border_width: u8,
}

const BORDERLESS_TILES: TileSpacing = TileSpacing {
  inset: 0,
  border_width: 0,
};

fn write_configuration(path: &Path, settings: &Value) -> Result<()> {
  let contents = settings.to_string();
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    path,
    contents.as_bytes(),
  ))?;

  Ok(())
}

fn check_script_marker(marker: &Path, display: &Path, value: &str) -> Result<()> {
  let expected = format!("{0}\n{0}.control\n{value}\n", display.display());

  until(
    || {
      let actual = LocalFiles::run(console_operating_system_atomic_writes::read_bounded_text(
        marker, 1024,
      ));

      match actual {
        Ok(text) => Ok(text == expected),
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
          std::cmp::Ordering::Equal => Ok(false),
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(Failure::from(fault)),
        },
      }
    },
    "configured script did not receive the compositor display and literal arguments",
  )
}

fn expect_active_workspace(server: &Server, workspace: u32) -> Result<()> {
  until(
    || {
      let workspaces = server.workspaces()?;

      Ok(
        workspaces
          .iter()
          .any(|entry| match (&entry.presentation, &entry.id) {
            (
              WorkspacePresentation::Selected(_) | WorkspacePresentation::Parked,
              ControlWorkspaceId::Number(number),
            ) => number.get() == workspace,
            _ => false,
          }),
      )
    },
    "key binding did not switch to the configured workspace",
  )
}

struct ConsoleClient {
  at: PathBuf,
  places: LocalPlaces,
}

impl console_compositor::socket::Connection for ConsoleClient {
  type Places = LocalPlaces;

  fn locations(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn exchange(
    &mut self,
    _at: &Path,
    _line: &str,
  ) -> std::result::Result<Vec<u8>, console_compositor::socket::SocketError> {
    use console_compositor::socket::{SocketError, Unplaced};

    Err(SocketError::Unplaced(Unplaced::UsesConsoleControl))
  }

  fn native_control(&mut self) -> std::result::Result<Option<PathBuf>, Never> {
    Ok(Some(self.at.clone()))
  }

  fn stop_when_unlocked(
    &mut self,
    at: &Path,
  ) -> std::result::Result<
    console_compositor::native::GuardedStop,
    console_compositor::native::Error,
  > {
    use console_compositor::native;
    native::LocalDatagrams::run(native::stop_when_unlocked(at))
  }
}

#[test]
fn desktop_clients_dispatch_relative_moves_and_observe_workspace_changes() -> Result<()> {
  use console_compositor::{
    Action, ActiveWorkspace, Carrying, DispatchResult, WorkspaceTarget, Workspaces, ask,
    native::{self, WorkspaceUpdate},
  };

  let mut server = Server::start()?;
  let at = server.display.with_extension("control");
  let mut bar = ConsoleClient {
    at: at.clone(),
    places: LocalPlaces,
  };
  let mut controller = ConsoleClient {
    at: at.clone(),
    places: LocalPlaces,
  };
  let feed = console_compositor::native::Effect::run(native::subscribe(&at), &mut LocalSocket)?;
  let next_update = || {
    let update = console_compositor::native::run_shared(native::read_update(), &feed)?;

    match update {
      WorkspaceUpdate::Modified => Ok(true),
      WorkspaceUpdate::Pending => Ok(false),
      WorkspaceUpdate::Disconnected => Err(Failure::from("the compositor event stream closed")),
    }
  };
  until(next_update, "the bar did not receive an initial refresh")?;
  expect_initial_desktop_state(&mut bar)?;

  let (_application, _window) = Client::with_window(&server, "controller-workspace")?;
  until_handed(
    &mut bar,
    |observer| {
      let workspace = ask(ActiveWorkspace).run(observer)?;
      Ok(workspace.and_then(|current| current.windows) == Some(1))
    },
    "the first workspace never mapped a window",
  )?;
  until(
    next_update,
    "the bar did not receive a window mapping refresh",
  )?;

  expect_bar_window_snapshot(&mut bar)?;

  for (carrying, expected) in [(Carrying::Window, 2), (Carrying::None, 3)] {
    let result = Action::MoveWorkspace {
      target: WorkspaceTarget::Relative(1),
      carrying,
    }
    .dispatch()
    .run(&mut controller)?;
    assert_eq!(result, DispatchResult::Success);
    until(next_update, "the bar did not receive a workspace refresh")?;
    let active = ask(ActiveWorkspace).run(&mut bar)?;
    assert_eq!(active.map(|current| current.id), Some(expected));
  }

  let state = console_compositor::native::LocalDatagrams::run(native::workspace_state(&at))?;
  let workspaces = ask(Workspaces).run(&mut bar)?;
  assert_eq!(state.numbered, workspaces);
  assert_eq!(state.active.map(|workspace| workspace.id), Some(3));
  let second = workspaces.iter().find(|workspace| workspace.id == 2);
  assert_eq!(second.and_then(|workspace| workspace.windows), Some(1));
  let refused = Action::MoveWorkspace {
    target: WorkspaceTarget::Relative(-3),
    carrying: Carrying::None,
  }
  .dispatch()
  .run(&mut controller)?;
  assert!(matches!(refused, DispatchResult::Failure(_)));
  let after_refusal = ask(ActiveWorkspace).run(&mut bar)?;
  assert_eq!(after_refusal.map(|current| current.id), Some(3));
  server.stop()
}

fn expect_bar_window_snapshot(bar: &mut ConsoleClient) -> Result<()> {
  use console_compositor::workspace_snapshot::{QueryPlan, capture_with};
  use console_compositor::{ActiveWindow, ActiveWorkspace, Clients, ask, ask_together};

  let (windows, workspace) = ask_together(Clients, ActiveWorkspace).run(bar)?;
  let focused = ask(ActiveWindow).run(bar)?;
  let front = focused.ok_or("missing focused window")?;

  match (
    front.pid == i64::from(std::process::id()),
    front.address.starts_with("console-"),
    windows.as_slice(),
  ) {
    (true, true, [only]) => match Equality::from(only == &front) {
      Equality::Equal => {}
      Equality::Unequal => return Err(Failure::from("bar focus disagrees with its window list")),
    },
    _ => return Err(Failure::from("bar did not report the focused test window")),
  }

  let snapshot = capture_with(QueryPlan::Batch).run(bar)?;

  match Equality::from(
    (&snapshot.clients, &snapshot.front, &snapshot.monitors.len()) == (&windows, &workspace, &1),
  ) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from("bar snapshot disagrees with desktop state")),
  }
}

fn expect_initial_desktop_state(bar: &mut ConsoleClient) -> Result<()> {
  use console_compositor::{ActiveWorkspace, Layers, Monitors, ask};

  let active = ask(ActiveWorkspace).run(bar)?;
  let monitors = ask(Monitors).run(bar)?;
  let layers = ask(Layers).run(bar)?;

  let monitor = monitors
    .iter()
    .any(|monitor| monitor.size == Some((800, 480)));

  match (
    active.map(|workspace| workspace.id),
    monitor,
    layers.is_empty(),
  ) {
    (Some(1), true, true) => Ok(()),
    _ => Err(Failure::from(
      "expected workspace 1, an 800×480 monitor, and no layers on startup",
    )),
  }
}

#[test]
fn a_named_special_workspace_overlays_the_regular_workspace_and_takes_keyboard_focus()
-> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("overlay-host"))?;
  let host_path = directory.join("host");
  let host = host::Host::start(&host_path)?;
  let config = directory.join("compositor.json");
  write_overlay_configuration(&config)?;
  let session = LocalTemporaryDirectories::run(private("overlay-session"))?;
  let mut server = Server::launch_at(session, Some(&host_path), Some(&config))?;
  applied(
    &server,
    json!({"action": "switch_workspace", "workspace": "name:Quick Notes"}),
  )?;
  let (mut base, regular_window) = Client::with_window(&server, "regular")?;
  let (mut scratch, special_window) = Client::with_window(&server, "scratch")?;
  move_to_overlay(&server)?;
  let _base_keys = base.seat.get_keyboard(&base.queue.handle(), ());
  let _scratch_keys = scratch.seat.get_keyboard(&scratch.queue.handle(), ());
  host.send(host::Event::Enter { x: 50.0, y: 50.0 })?;
  expect_keyboard_focus(&mut base, &regular_window)?;
  let scratch_color = [0xaa, 0x66, 0x33, 0xff];
  scratch.draw_color(&special_window.surface, 2, scratch_color)?;
  scratch.roundtrip()?;
  assert!(!scratch.events.callbacks.contains(&2));

  host.send(host::Event::Key)?;
  expect_keyboard_focus(&mut scratch, &special_window)?;
  await_frame(&mut scratch, 2)?;
  server.tiles(&[("regular", 0, 0, 800, 480), ("scratch", 24, 24, 752, 432)])?;
  base.draw(&regular_window.surface, 3)?;
  await_frame(&mut base, 3)?;
  let mut capture = Client::connect(&server)?;
  let overlap = desktop_shell::capture_pixel(&mut capture, [40, 40])?;
  let margin = desktop_shell::capture_pixel(&mut capture, [10, 10])?;
  assert_eq!(overlap, scratch_color);
  assert_eq!(margin, [0x33, 0x66, 0xaa, 0xff]);

  let workspaces = server.workspaces()?;
  expect_named_overlay(&workspaces)?;

  host.send(host::Event::Key)?;
  expect_keyboard_focus(&mut base, &regular_window)?;
  let restored = desktop_shell::capture_pixel(&mut capture, [40, 40])?;
  assert_eq!(restored, [0x33, 0x66, 0xaa, 0xff]);
  applied(
    &server,
    json!({"action": "toggle_special_workspace", "name": "Quick Notes"}),
  )?;
  expect_keyboard_focus(&mut scratch, &special_window)?;
  applied(
    &server,
    json!({"action": "move_window_to_workspace", "workspace": "name:Quick Notes"}),
  )?;
  expect_keyboard_focus(&mut base, &regular_window)?;
  server.tiles(&[("regular", 0, 0, 400, 480), ("scratch", 400, 0, 400, 480)])?;

  server.stop()?;
  host.stop()?;
  LocalFiles::run(filesystem::remove_folder_tree(directory))?;

  Ok(())
}

fn expect_named_overlay(workspaces: &[ControlWorkspace]) -> Result<()> {
  let selected = workspaces
    .iter()
    .any(|entry| match (&entry.presentation, &entry.id) {
      (WorkspacePresentation::Selected(_), ControlWorkspaceId::Name(name)) => {
        name.as_ref() == "name:Quick Notes"
      }
      _ => false,
    });
  selected
    .then_some(())
    .ok_or("the named workspace lost its selection")?;

  let shown = workspaces
    .iter()
    .any(|entry| match (&entry.presentation, &entry.id) {
      (
        WorkspacePresentation::Selected(_) | WorkspacePresentation::Visible(_),
        ControlWorkspaceId::Name(name),
      ) => name.as_ref() == "special:Quick Notes",
      _ => false,
    });
  shown
    .then_some(())
    .ok_or_else(|| Failure::from("the special workspace is not visible"))
}

fn write_overlay_configuration(config: &Path) -> Result<()> {
  write_configuration(
    config,
    &json!({
      "version": 1,
      "tiling": BORDERLESS_TILES,
      "bindings": [{
        "key": "KEY_A",
        "modifiers": [],
        "command": {"action": "toggle_special_workspace", "name": "Quick Notes"}
      }]
    }),
  )
}

fn move_to_overlay(server: &Server) -> Result<()> {
  let windows = server.windows()?;
  let scratch_id = windows
    .iter()
    .find(|window| window.app_id.as_ref() == "scratch")
    .map(|window| window.id)
    .ok_or("missing scratch window id")?;

  applied(
    server,
    json!({
      "action": "move_window_to_workspace",
      "id": scratch_id,
      "workspace": "special:Quick Notes"
    }),
  )
}

fn applied(server: &Server, action: Value) -> Result<()> {
  let reply: ControlStatus = server.request(action)?;

  match reply {
    ControlStatus::Applied => Ok(()),
    rejected @ (ControlStatus::ConfigurationFailed { .. }
    | ControlStatus::InvalidRequest
    | ControlStatus::UnsupportedVersion
    | ControlStatus::UnknownScript) => Err(Failure::from(format!(
      "control action returned {rejected:?}"
    ))),
  }
}

fn expect_keyboard_focus(client: &mut Client, window: &Window) -> Result<()> {
  client.wait_for(
    |observed| Ok(observed.events.keyboard_focus.as_ref() == Some(&window.surface)),
    "the expected workspace did not take keyboard focus",
  )
}

fn await_frame(client: &mut Client, tag: u32) -> Result<()> {
  client.wait_for(
    |observed| Ok(observed.events.callbacks.contains(&tag)),
    "a visible workspace did not receive a frame callback",
  )
}

#[test]
fn nested_popups_flip_at_the_output_edge_and_dismiss_with_their_parent() -> Result<()> {
  let mut server = Server::borderless(None)?;
  let mut client = Client::connect_with_shell_version(&server, 1)?;
  let root = client.window("menus")?;
  let Ok(menu) = client.menu(&root.shell_surface, (780, 460), 1);
  client.roundtrip()?;
  assert!(client.events.menus.is_empty());
  menu.surface.commit();
  client.wait_for(
    |observed| Ok(observed.events.menus.contains(&(1, (680, 380, 100, 80)))),
    "menu did not flip away from both output edges",
  )?;
  client.draw(&menu.surface, 1)?;
  let Ok(submenu) = client.menu(&menu.shell_surface, (0, 0), 2);
  submenu.surface.commit();
  client.wait_for(
    |observed| Ok(observed.events.menus.contains(&(2, (10, 10, 100, 80)))),
    "submenu did not configure relative to its parent",
  )?;
  client.draw(&submenu.surface, 2)?;
  client.wait_for(
    |observed| {
      Ok(
        [1, 2]
          .iter()
          .all(|id| observed.events.callbacks.contains(id)),
      )
    },
    "popup buffers were never shown",
  )?;
  server.tiles(&[("menus", 0, 0, 800, 480)])?;

  root.surface.attach(None, 0, 0);
  root.surface.commit();
  client.wait_for(
    |observed| Ok(observed.events.dismissed.len() == 2),
    "unmapping a window did not dismiss its menus",
  )?;
  assert_eq!(client.events.dismissed, vec![2, 1]);
  submenu.popup.destroy();
  submenu.shell_surface.destroy();
  submenu.surface.destroy();
  menu.popup.destroy();
  menu.shell_surface.destroy();
  menu.surface.destroy();
  client.roundtrip()?;
  server.tiles(&[])?;

  server.stop()
}

#[test]
fn reactive_popup_geometry_follows_its_parent_after_ack_and_commit() -> Result<()> {
  let mut server = Server::borderless(None)?;
  let (_left, _left_window) = Client::with_window(&server, "left")?;
  let (mut client, parent) = Client::with_window(&server, "popup-parent")?;
  server.tiles(&[("left", 0, 0, 400, 480), ("popup-parent", 400, 0, 400, 480)])?;
  let Ok(popup) =
    client.positioned_menu(&parent.shell_surface, (350, 40), 1, MenuPosition::Reactive);
  let Ok(fixed) = client.menu(&parent.shell_surface, (350, 150), 2);
  popup.surface.commit();
  fixed.surface.commit();
  await_popup_area(&mut client, 1, (250, 50, 100, 80))?;
  await_popup_area(&mut client, 2, (250, 160, 100, 80))?;
  let color = [0xaa, 0x66, 0x33, 0xff];
  client.draw_color(&popup.surface, 1, color)?;
  client.draw(&fixed.surface, 2)?;
  await_frame(&mut client, 1)?;
  client.events.held_configure = Some(HeldConfigure {
    shell: popup.shell_surface.clone(),
    serial: None,
  });

  let windows = server.windows()?;
  let id = windows
    .iter()
    .find(|window| window.app_id.as_ref() == "popup-parent")
    .map(|window| window.id)
    .ok_or("missing popup parent")?;
  applied(
    &server,
    json!({
      "action": "set_floating_geometry",
      "id": id, "x": 0, "y": 0, "width": 800, "height": 480
    }),
  )?;
  await_popup_area(&mut client, 1, (360, 50, 100, 80))?;
  let mut capture = Client::connect(&server)?;
  let unacknowledged = desktop_shell::capture_pixel(&mut capture, [260, 60])?;
  assert_eq!(unacknowledged, color);

  client.acknowledge_held_popup()?;
  let uncommitted = desktop_shell::capture_pixel(&mut capture, [260, 60])?;
  assert_eq!(uncommitted, color);

  popup.surface.commit();
  client.roundtrip()?;
  let old = desktop_shell::capture_pixel(&mut capture, [260, 60])?;
  let moved = desktop_shell::capture_pixel(&mut capture, [370, 60])?;
  assert_eq!(old, [0x33, 0x66, 0xaa, 0xff]);
  assert_eq!(moved, color);
  assert_eq!(
    client
      .events
      .menus
      .iter()
      .reject(|(tag, _)| *tag != 2)
      .count(),
    1
  );

  server.stop()
}

#[test]
fn popup_reposition_coalesces_unissued_requests_and_preserves_wire_event_order() -> Result<()> {
  let mut server = Server::start()?;
  let (mut client, parent) = Client::with_window(&server, "popup-parent")?;
  let Ok(popup) = client.menu(&parent.shell_surface, (20, 20), 1);
  popup.surface.commit();
  await_popup_area(&mut client, 1, (30, 30, 100, 80))?;
  client.draw(&popup.surface, 1)?;
  await_frame(&mut client, 1)?;
  client.events.held_configure = Some(HeldConfigure {
    shell: popup.shell_surface.clone(),
    serial: None,
  });
  let Ok(first) = client.menu_positioner((200, 30), MenuPosition::Fixed);
  popup.popup.reposition(&first, 21);
  first.destroy();
  await_popup_area(&mut client, 1, (210, 40, 100, 80))?;

  let Ok(skipped) = client.menu_positioner((300, 50), MenuPosition::Fixed);
  let Ok(latest) = client.menu_positioner((400, 60), MenuPosition::Fixed);
  popup.popup.reposition(&skipped, 22);
  popup.popup.reposition(&latest, 23);
  latest.set_offset(50, 0);
  skipped.destroy();
  latest.destroy();
  client.roundtrip()?;
  assert_eq!(client.events.popup_notices.len(), 3);

  client.acknowledge_held_popup()?;
  await_popup_area(&mut client, 1, (410, 70, 100, 80))?;
  assert_eq!(
    client.events.popup_notices,
    vec![
      PopupNotice::Configured(1),
      PopupNotice::Repositioned {
        popup: 1,
        token: 21
      },
      PopupNotice::Configured(1),
      PopupNotice::Repositioned {
        popup: 1,
        token: 23
      },
      PopupNotice::Configured(1),
    ],
  );
  client.acknowledge_held_popup()?;
  popup.surface.commit();
  client.roundtrip()?;

  server.stop()
}

fn await_popup_area(client: &mut Client, tag: u32, area: (i32, i32, i32, i32)) -> Result<()> {
  client.wait_for(
    |observed| Ok(observed.events.menus.contains(&(tag, area))),
    "the popup never received its expected geometry",
  )
}

#[test]
fn clients_and_scripts_can_enter_fullscreen_and_restore_the_split() -> Result<()> {
  let mut server = Server::borderless(None)?;
  let (mut left, left_window) = Client::with_window(&server, "left")?;
  let (mut right, right_window) = Client::with_window(&server, "right")?;
  server.tiles(&[("left", 0, 0, 400, 480), ("right", 400, 0, 400, 480)])?;

  right_window.toplevel.set_fullscreen(None);
  right.wait_for(
    |observed| {
      Ok(
        observed.events.configurations.last()
          == Some(&Configuration {
            size: (800, 480),
            fullscreen: true,
          }),
      )
    },
    "right window never received a fullscreen configure",
  )?;
  server.tiles(&[("left", 0, 0, 400, 480), ("right", 0, 0, 800, 480)])?;
  left.draw(&left_window.surface, 1)?;
  left.roundtrip()?;
  assert!(!left.events.callbacks.contains(&1));

  right_window.toplevel.unset_fullscreen();
  right.wait_for(
    |observed| {
      Ok(
        observed.events.configurations.last()
          == Some(&Configuration {
            size: (400, 480),
            fullscreen: false,
          }),
      )
    },
    "right window never received its tiled configure",
  )?;
  server.tiles(&[("left", 0, 0, 400, 480), ("right", 400, 0, 400, 480)])?;
  left.wait_for(
    |observed| Ok(observed.events.callbacks.contains(&1)),
    "the newly visible window did not receive its frame callback",
  )?;

  let list = server.windows()?;
  let id = list
    .iter()
    .find(|window| window.app_id.as_ref() == "left")
    .map(|window| window.id)
    .ok_or("missing left window id")?;
  applied(
    &server,
    json!({ "action": "set_window_mode", "id": id, "mode": "fullscreen" }),
  )?;
  server.tiles(&[("left", 0, 0, 800, 480), ("right", 400, 0, 400, 480)])?;
  applied(
    &server,
    json!({ "action": "set_window_mode", "id": id, "mode": "tiled" }),
  )?;
  server.tiles(&[("left", 0, 0, 400, 480), ("right", 400, 0, 400, 480)])?;

  server.stop()
}

#[test]
fn nested_dwindle_splits_reflow_when_a_window_leaves() -> Result<()> {
  let mut server = Server::borderless(None)?;
  let invalid: ControlStatus = server.packet(b"{")?;
  assert!(
    matches!(invalid, ControlStatus::InvalidRequest),
    "{invalid:?}"
  );
  let unsupported: ControlStatus =
    server.packet(br#"{"version":2,"request":{"action":"windows"}}"#)?;
  assert!(
    matches!(unsupported, ControlStatus::UnsupportedVersion),
    "{unsupported:?}"
  );
  let (mut left, left_window) = Client::with_window(&server, "left")?;
  let (_right, _right_window) = Client::with_window(&server, "right")?;
  server.tiles(&[("left", 0, 0, 400, 480), ("right", 400, 0, 400, 480)])?;
  let (third, _third_window) = Client::with_window(&server, "third")?;
  server.tiles(&[
    ("left", 0, 0, 400, 480),
    ("right", 400, 0, 400, 240),
    ("third", 400, 240, 400, 240),
  ])?;
  applied(
    &server,
    json!({ "action": "set_split_ratio", "ratio": 1.5 }),
  )?;
  server.tiles(&[
    ("left", 0, 0, 400, 480),
    ("right", 400, 0, 400, 360),
    ("third", 400, 360, 400, 120),
  ])?;
  applied(&server, json!({ "action": "toggle_split" }))?;
  server.tiles(&[
    ("left", 0, 0, 400, 480),
    ("right", 400, 0, 300, 480),
    ("third", 700, 0, 100, 480),
  ])?;
  drop(third);
  server.tiles(&[("left", 0, 0, 400, 480), ("right", 400, 0, 400, 480)])?;
  left_window.toplevel.destroy();
  left_window.shell_surface.destroy();
  left_window.surface.destroy();
  left.roundtrip()?;
  server.tiles(&[("right", 0, 0, 800, 480)])?;

  server.stop()
}

#[test]
fn a_window_and_its_child_keep_pixels_outside_partial_repaints() -> Result<()> {
  use console_core_geometry::{Point, Size};
  use console_operating_system::wayland::surface::retained::Area;
  use console_operating_system::wayland::surface::{Part, Surface, Visible};
  let mut server = Server::start()?;
  let mut observer = Client::connect(&server)?;
  let (mut surface, connection) = server.drawing()?;
  let app_id = "replace-frame";
  let window = console_operating_system::wayland::surface::Window {
    app_id: app_id.to_string(),
    title: app_id.to_string(),
  };
  surface.perform(Surface::show_window(&window))?;

  let part = Part {
    at: Point { x: 16, y: 20 },
    size: Size {
      width: 120,
      height: 80,
    },
  };
  let ground = [0x22, 0x22, 0x22, 0xff];
  let accent = [0xcc, 0xcc, 0xcc, 0xff];
  surface.perform(Surface::replace(None, |pixels, _, _| {
    fill_pixels(pixels, ground)
  }))?;
  expect_pixel(&server, &mut observer, app_id, [32, 32], ground)?;
  paint_child_and_check(&mut surface, &server, &mut observer, app_id, accent, ground)?;

  let updated = surface.perform(Surface::replace_layer_on_backdrop(
    part,
    &mut None,
    |pixels, _, _| fill_pixels(pixels, ground),
  ))?;
  assert_eq!(updated, Visible::Yes);
  expect_pixel(&server, &mut observer, app_id, [32, 32], ground)?;
  let area = Area {
    left: 12,
    top: 8,
    right: 24,
    bottom: 20,
  };
  let Ok(scale) = surface.scale();
  let Ok(device) = scale.device(part.size);

  for color in [accent, ground] {
    let shown_2 = surface.perform(Surface::draw_layer_over(part, area, |pixels| {
      fill_pixel_area(pixels, device, area, color)
    }))?;
    assert_eq!(shown_2, Visible::Yes);
    expect_pixel(&server, &mut observer, app_id, [32, 32], color)?;
    expect_pixel(&server, &mut observer, app_id, [80, 80], ground)?;
  }

  let Ok(()) = surface.perform(Surface::hide());
  let _handled = connection.roundtrip()?;
  let windows_after_hide = server.windows()?;
  assert!(windows_after_hide.is_empty());

  surface.perform(Surface::show_window(&window))?;
  surface.perform(Surface::replace(None, |pixels, _, _| {
    fill_pixels(pixels, accent)
  }))?;
  expect_pixel(&server, &mut observer, app_id, [32, 32], accent)?;

  server.stop()
}

fn paint_child_and_check(
  surface: &mut console_operating_system::wayland::surface::Surface,
  server: &Server,
  observer: &mut Client,
  app_id: &str,
  accent: [u8; 4],
  ground: [u8; 4],
) -> Result<()> {
  use console_core_geometry::{Point, Size};
  use console_operating_system::wayland::surface::retained::Geometry;
  use console_operating_system::wayland::surface::{Part, Surface, Visible};

  let Ok(logical) = surface.logical();
  let configured_logical = logical.ok_or("the window has no configured size")?;
  let mark = Part {
    at: Point { x: 28, y: 28 },
    size: Size {
      width: 12,
      height: 12,
    },
  };
  let shown = surface.perform(Surface::draw_over(mark, |pixels, device, _| {
    let Ok(area) = Geometry {
      logical: configured_logical,
      device,
    }
    .area(mark);

    match area {
      Some(paint_area) => fill_pixel_area(pixels, device, paint_area, accent),
      None => Ok(()),
    }
  }))?;

  match Equality::from(shown == Visible::Yes) {
    Equality::Equal => {}
    Equality::Unequal => {
      return Err(Failure::from(io::Error::other(
        "the child draw did not commit",
      )));
    }
  }

  expect_pixel(server, observer, app_id, [32, 32], accent)?;
  expect_pixel(server, observer, app_id, [80, 80], ground)
}

fn fill_pixels(pixels: &mut [u8], color: [u8; 4]) -> std::result::Result<(), Never> {
  for pixel in pixels.chunks_exact_mut(4) {
    for (channel, value) in pixel.iter_mut().zip(color) {
      *channel = value;
    }
  }

  Ok(())
}

fn fill_pixel_area(
  pixels: &mut [u8],
  device: console_core_geometry::Size<u32>,
  area: console_operating_system::wayland::surface::retained::Area,
  color: [u8; 4],
) -> std::result::Result<(), Never> {
  let Ok(stride) = index(u64::from(device.width).within_limits_multiply(4));
  let Ok(left) = index(u64::from(area.left).within_limits_multiply(4));
  let Ok(right) = index(u64::from(area.right).within_limits_multiply(4));
  let Ok(top) = index(area.top);
  let Ok(height) = index(area.bottom.within_limits_subtract(area.top));

  for row in pixels
    .chunks_exact_mut(stride.max(1))
    .skip(top)
    .take(height)
  {
    match row.get_mut(left..right) {
      Some(span) => {
        let Ok(()) = fill_pixels(span, color);
      }
      None => {}
    }
  }

  Ok(())
}

fn expect_pixel(
  server: &Server,
  observer: &mut Client,
  app_id: &str,
  [x, y]: [i32; 2],
  color: [u8; 4],
) -> Result<()> {
  until_handed(
    observer,
    |client| {
      let windows = server.windows()?;
      let window = match windows
        .iter()
        .find(|candidate| candidate.app_id.as_ref() == app_id)
      {
        Some(found) => found,
        None => return Ok(false),
      };
      let point = [window.x.within_limits_add(x), window.y.within_limits_add(y)];
      let pixel = desktop_shell::capture_pixel(client, point)?;

      Ok(pixel == color)
    },
    "the compositor did not publish the expected pixels",
  )
}

#[test]
fn synchronized_descendants_present_with_their_toplevel_commit() -> Result<()> {
  let mut server = Server::start()?;
  let (mut client, root) = Client::with_window(&server, "subsurfaces")?;
  let handle = client.queue.handle();
  let Ok(child) = client.surface();
  let child_role = client
    .subsurfaces
    .get_subsurface(&child, &root.surface, &handle, ());
  child_role.set_position(20, 15);
  client.draw(&child, 1)?;
  client.roundtrip()?;
  assert!(!client.events.callbacks.contains(&1));

  let Ok(grandchild) = client.surface();
  let grandchild_role = client
    .subsurfaces
    .get_subsurface(&grandchild, &child, &handle, ());
  grandchild_role.set_desync();
  grandchild_role.place_below(&child);
  client.draw(&grandchild, 2)?;
  child.commit();
  client.roundtrip()?;
  assert!(!client.events.callbacks.contains(&2));

  root.surface.commit();
  client.wait_for(
    |observed| {
      Ok(
        [1, 2]
          .iter()
          .all(|id| observed.events.callbacks.contains(id)),
      )
    },
    "synchronized frame callbacks missed the parent commit",
  )?;

  child_role.set_desync();
  client.draw(&grandchild, 3)?;
  client.wait_for(
    |observed| Ok(observed.events.callbacks.contains(&3)),
    "effectively independent subsurface waited for a parent commit",
  )?;

  server.stop()
}

#[test]
#[ignore = "requires Foot installed"]
fn foot_maps_and_unmaps() -> Result<()> {
  let Ok(release) = LocalPlaces.variable("CONSOLE_FOOT_SMOKE_DONE");

  match release {
    Some(configured) => {
      println!("Console compositor");
      let release_path = PathBuf::from(configured);

      return until(
        || match LocalFiles::run(filesystem::metadata(&release_path)) {
          Ok(info) => Ok(info.is_file()),
          Err(fault) => match Equality::from(fault.kind() == io::ErrorKind::NotFound) {
            Equality::Equal => Ok(false),
            Equality::Unequal => Err(Failure::from(fault)),
          },
        },
        "terminal payload never received its release",
      );
    }
    ::core::option::Option::None => {}
  }

  let mut server = Server::start()?;
  let done = server.directory.join("done");
  let log_path = server.directory.join("foot.log");
  let log = LocalFiles::run(filesystem::open_append(
    &log_path,
    filesystem::AppendFile::CreateIfMissing,
  ))?;
  let Ok(name) = Program::Foot.name();
  let foot = LocalPrograms::run(provide(name))?;
  let Ok(mut command) = command_for(foot);
  let executable = LocalInternalPrograms.current_executable()?;
  command
    .args(["--config=/dev/null", "--"])
    .arg(executable)
    .args([
      "--ignored",
      "--exact",
      "foot_maps_and_unmaps",
      "--nocapture",
    ])
    .env("CONSOLE_FOOT_SMOKE_DONE", &done)
    .env("XDG_RUNTIME_DIR", &server.directory)
    .env("WAYLAND_DISPLAY", &server.display)
    .stderr(Stdio::from(log));
  let mut terminal = Effect::run(let_go(), &mut command)?;
  let result = observe_foot(&mut server, &mut terminal, &done, &log_path);
  let Ok(()) = stop_child(&mut terminal);

  result
}

fn observe_foot(
  server: &mut Server,
  terminal: &mut Detached,
  done: &Path,
  log_path: &Path,
) -> Result<()> {
  until_handed(
    terminal,
    |process| {
      let exited = LocalChildren::run(process.try_wait())?;

      match exited {
        Some(status) => {
          let failure = foot_exit_failure(status, log_path)?;
          return Err(failure);
        }
        None => {}
      }

      let windows = server.windows()?;
      Ok(
        windows
          .iter()
          .any(|window| window.app_id.as_ref() == "foot"),
      )
    },
    "Foot never mapped its toplevel",
  )?;
  LocalFiles::run(console_operating_system_atomic_writes::publish(done, b""))?;
  until_handed(
    terminal,
    |process| {
      let exited = LocalChildren::run(process.try_wait())?;

      match exited {
        Some(status) => match status.code() {
          Some(0) => Ok(true),
          Some(_) | None => {
            let failure = foot_exit_failure(status, log_path)?;
            Err(failure)
          }
        },
        None => Ok(false),
      }
    },
    "Foot never exited after its shell completed",
  )?;
  server.tiles(&[])?;
  server.stop()
}

fn foot_exit_failure(status: std::process::ExitStatus, log_path: &Path) -> Result<Failure> {
  let log = LocalFiles::run(filesystem::read_text(log_path))?;
  Ok(Failure::from(format!("Foot exited {status}: {log}")))
}

#[test]
fn rejecting_an_invalid_shared_memory_pool_preserves_other_clients() -> Result<()> {
  let mut server = Server::start()?;
  let mut broken = Client::connect(&server)?;
  let bytes = console_operating_system_descriptors::memory::anonymous("console-invalid-pool")?;
  let handle = broken.queue.handle();
  let _invalid = broken.shared.create_pool(bytes.as_fd(), 4096, &handle, ());
  assert!(
    matches!(broken.roundtrip(), Err(_invalid_pool)),
    "empty shared-memory file was accepted"
  );

  let (_healthy, _window) = Client::with_window(&server, "separate-client")?;
  server.tiles(&[("separate-client", 3, 3, 794, 474)])?;

  server.stop()
}
