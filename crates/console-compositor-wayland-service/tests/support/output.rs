//! Observe the same output through application, screenshot, and input clients.

use super::{
  Client, ControlStatus, Failure, Result, Server, Window, WorkspacePresentation, applied,
  desktop_shell, host, write_configuration,
};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use console_operating_system::wayland::client::protocol::{wl_output, wl_surface};
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use console_operating_system::wayland::client::{QueueHandle, WEnum, delegate_noop};
use console_operating_system::wayland::protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1;
use console_operating_system::wayland::protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1;
use console_operating_system::wayland::protocols::wp::fractional_scale::v1::client::{
  wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use console_operating_system::wayland::protocols::wp::viewporter::client::wp_viewporter;
use console_operating_system::wayland::protocols::xdg::xdg_output::zv1::client::{
  zxdg_output_manager_v1, zxdg_output_v1,
};
use console_operating_system::wayland::protocols_wlr::screencopy::v1::client::{
  zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, zwlr_screencopy_manager_v1,
};
use console_operating_system_waiting::clock::SystemMonotonicClock;
use serde_json::json;
use std::collections::HashSet;
use std::os::unix::fs::FileExt;
use std::path::Path;

const WALLPAPER: [u8; 4] = [0x12, 0x0b, 0x11, 0xff];
const SECONDARY_COLOR: [u8; 4] = [0xcc, 0x22, 0x11, 0xff];

#[derive(Default)]
pub(super) struct Events {
  pub(super) scale: Option<i32>,
  preferred: Option<u32>,
  mode: Option<(i32, i32)>,
  transform: Option<WEnum<wl_output::Transform>>,
  logical: Option<(i32, i32)>,
  position: Option<(i32, i32)>,
  names: Vec<(String, wl_output::WlOutput)>,
  membership: HashSet<(wl_surface::WlSurface, wl_output::WlOutput)>,
}

impl Events {
  fn observe(
    &mut self,
    output: &wl_output::WlOutput,
    event: wl_output::Event,
  ) -> std::result::Result<(), Never> {
    match (event.opcode(), event) {
      (
        wl_output::EVT_MODE_OPCODE,
        wl_output::Event::Mode {
          flags: WEnum::Value(flags),
          width,
          height,
          ..
        },
      ) => match Equality::from(flags.contains(wl_output::Mode::Current)) {
        Equality::Equal => self.mode = Some((width, height)),
        Equality::Unequal => {}
      },
      (wl_output::EVT_GEOMETRY_OPCODE, wl_output::Event::Geometry { transform, .. }) => {
        self.transform = Some(transform)
      }
      (wl_output::EVT_SCALE_OPCODE, wl_output::Event::Scale { factor }) => {
        self.scale = Some(factor)
      }
      (wl_output::EVT_NAME_OPCODE, wl_output::Event::Name { name }) => {
        self.names.push((name, output.clone()))
      }
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_noop!(super::Events: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(super::Events: ignore zxdg_output_manager_v1::ZxdgOutputManagerV1);

delegate_dispatch!(super::Events: [wl_output::WlOutput: ()] => QueueEvents);

impl HandleEvent<wl_output::WlOutput, ()> for super::Events {
  fn event(
    events: &mut Self,
    output: &wl_output::WlOutput,
    event: wl_output::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(()) = events.output.observe(output, event);

    Ok(())
  }
}

delegate_dispatch!(super::Events: [zxdg_output_v1::ZxdgOutputV1: ()] => QueueEvents);

impl HandleEvent<zxdg_output_v1::ZxdgOutputV1, ()> for super::Events {
  fn event(
    events: &mut Self,
    _: &zxdg_output_v1::ZxdgOutputV1,
    event: zxdg_output_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        zxdg_output_v1::EVT_LOGICAL_SIZE_OPCODE,
        zxdg_output_v1::Event::LogicalSize { width, height },
      ) => events.output.logical = Some((width, height)),
      (
        zxdg_output_v1::EVT_LOGICAL_POSITION_OPCODE,
        zxdg_output_v1::Event::LogicalPosition { x, y },
      ) => events.output.position = Some((x, y)),
      (_, _) => {}
    }

    Ok(())
  }
}

#[test]
fn display_settings_client_applies_geometry_and_rejects_unavailable_changes() -> Result<()> {
  use console_compositor::Question;
  use console_compositor::native::{self, Error};
  use console_compositor::setup::{OutputFocus, OutputScale, Outputs};

  let mut server = display_settings_server()?;
  let Ok(control) = native::control_path(&server.display);
  let (outputs, _) = Outputs::console(&control)?;
  let second = outputs
    .iter()
    .find(|display| display.connector == "CONSOLE-2")
    .ok_or("missing virtual display")?;
  let Ok(current_mode) = second.current_mode();
  assert_eq!(second.available_modes, [current_mode]);
  assert_eq!(second.focused, OutputFocus::Unfocused);
  let Ok(previous) = second.rule(&outputs);
  let changed = console_compositor::setup::OutputRule {
    position: (-160, 20),
    scale: OutputScale(1.247),
    transform: 1,
    ..previous
  };
  let actual_scale = console_compositor::native::LocalDatagrams::run(native::configure_output(
    &control, second.id, changed,
  ))?;
  assert_eq!(actual_scale, OutputScale(1.25));
  let (applied_outputs, _) = Outputs::console(&control)?;
  let observed = applied_outputs
    .iter()
    .find(|display| display.id == second.id)
    .ok_or("missing updated display")?;
  assert_eq!(observed.position, (-160, 20));
  assert_eq!(observed.scale, OutputScale(1.25));
  assert_eq!(observed.transform, 1);
  assert_eq!(observed.mode, previous.mode);

  let overlap = console_compositor::setup::OutputRule {
    position: (0, 0),
    ..changed
  };
  assert!(matches!(
    console_compositor::native::LocalDatagrams::run(native::configure_output(
      &control, second.id, overlap
    )),
    Err(Error::OutputConfigurationRejected(_)),
  ));
  let unavailable = console_compositor::setup::OutputRule {
    mode: (1920, 1080),
    ..changed
  };
  assert!(matches!(
    console_compositor::native::LocalDatagrams::run(native::configure_output(
      &control,
      second.id,
      unavailable
    )),
    Err(Error::OutputConfigurationRejected(_)),
  ));
  assert!(matches!(
    console_compositor::native::LocalDatagrams::run(native::configure_output(
      &control, 1, changed
    )),
    Err(Error::Rejected("unknown display")),
  ));
  let (kept, _) = Outputs::console(&control)?;
  assert_eq!(kept, applied_outputs);

  expect_locked_configuration(&server, &control, second.id, previous)?;
  let (unlocked, _) = Outputs::console(&control)?;
  assert_eq!(unlocked, applied_outputs);

  server.stop()
}

#[test]
fn native_layout_swaps_explicit_positions_and_rejects_the_whole_invalid_batch() -> Result<()> {
  use console_compositor::Question;
  use console_compositor::native::{self, Error, LocalDatagrams};
  use console_compositor::setup::{OutputRule, OutputScale, Outputs};

  let mut server = display_settings_server()?;
  let Ok(control) = native::control_path(&server.display);
  let (outputs, _) = Outputs::console(&control)?;
  let [first, second] = outputs.as_slice() else {
    return Err(Failure::from("expected two displays"));
  };
  let Ok(left) = first.rule(&outputs);
  let Ok(right) = second.rule(&outputs);
  let right = OutputRule {
    position: (4000, 0),
    ..right
  };
  LocalDatagrams::run(native::configure_output(&control, second.id, right))?;
  let (before, _) = Outputs::console(&control)?;

  let moved = OutputRule {
    position: (2000, 0),
    scale: OutputScale(1.247),
    ..left
  };
  for rejected in [
    (
      second.id,
      OutputRule {
        mode: (1, 1),
        ..right
      },
    ),
    (
      second.id,
      OutputRule {
        position: moved.position,
        ..right
      },
    ),
    (first.id, left),
  ] {
    let changes = [(first.id, moved), rejected];
    assert!(matches!(
      LocalDatagrams::run(native::configure_outputs(&control, &changes)),
      Err(Error::OutputConfigurationRejected(_))
    ));
    let (unchanged, _) = Outputs::console(&control)?;
    assert_eq!(unchanged, before);
  }

  let changes = [
    (
      first.id,
      OutputRule {
        position: right.position,
        ..moved
      },
    ),
    (
      second.id,
      OutputRule {
        position: left.position,
        ..right
      },
    ),
  ];
  let scales = LocalDatagrams::run(native::configure_outputs(&control, &changes))?;
  assert_eq!(
    scales.get(&(first.id, left.connector)),
    Some(&OutputScale(1.25))
  );
  let (after, _) = Outputs::console(&control)?;
  let [primary, secondary] = after.as_slice() else {
    return Err(Failure::from("expected both displays after the swap"));
  };
  assert_eq!((primary.id, primary.position), (first.id, right.position));
  assert_eq!(
    (secondary.id, secondary.position),
    (second.id, left.position)
  );
  server.stop()
}

fn display_settings_server() -> Result<Server> {
  let directory = LocalTemporaryDirectories::run(private("display-settings"))?;
  write_configuration(
    &directory.join("console/compositor.json"),
    &json!({
      "version": 1,
      "outputs": {"CONSOLE-1": {"position": {"x": 0, "y": 0}}},
      "virtual_outputs": [{"width": 320, "height": 200}]
    }),
  )?;
  Server::launch_at(directory, None, None)
}

fn expect_locked_configuration(
  server: &Server,
  control: &Path,
  output: i64,
  original: console_compositor::setup::OutputRule<'_>,
) -> Result<()> {
  use console_compositor::native::{self, Error};
  use console_operating_system::wayland::protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1;

  let mut lock_client = Client::connect(server)?;
  let queue = lock_client.queue.handle();
  let manager: ext_session_lock_manager_v1::ExtSessionLockManagerV1 =
    lock_client.globals.bind(&queue, 1..=1, ())?;
  let lock = manager.lock(&queue, ());
  lock_client.roundtrip()?;
  super::until(
    || {
      let protection =
        console_compositor::native::LocalDatagrams::run(native::session_protection(control))?;
      Ok(protection == native::Protection::Locked)
    },
    "the display did not lock",
  )?;
  let rejected = console_compositor::native::LocalDatagrams::run(native::configure_output(
    control, output, original,
  ));
  lock.unlock_and_destroy();
  lock_client.roundtrip()?;

  match rejected {
    Err(Error::OutputConfigurationRejected(message)) => {
      match Equality::from(message.contains("locked")) {
        Equality::Equal => Ok(()),
        Equality::Unequal => Err(Failure::from(format!(
          "expected lock rejection, got {message}"
        ))),
      }
    }
    Err(other) => Err(Failure::from(other)),
    Ok(_changed) => Err(Failure::from(
      "display settings changed while the session was locked",
    )),
  }
}

#[test]
fn a_hidden_window_retains_its_display_scale_until_it_moves() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("hidden-scale"))?;
  let config = directory.join("console/compositor.json");
  let settings = |primary_scale| {
    json!({
      "version": 1,
      "output_scale_percent": primary_scale,
      "outputs": {"CONSOLE-2": {"scale_percent": 200}},
      "virtual_outputs": [{"width": 320, "height": 200}]
    })
  };
  write_configuration(&config, &settings(125))?;
  let mut server = Server::launch_at(directory, None, None)?;
  let (mut client, window) = Client::with_window(&server, "scaled")?;
  let queue = client.queue.handle();
  let manager: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 =
    client.globals.bind(&queue, 1..=1, ())?;
  let _preference = manager.get_fractional_scale(&window.surface, &queue, ());
  check_roundtrip(&server, &mut client)?;
  assert_eq!(client.events.output.preferred, Some(150));

  write_configuration(&config, &settings(150))?;
  check_client(&mut server, &mut client)
}

#[cfg(test)]
fn check_roundtrip(server: &Server, client: &mut Client) -> Result<()> {
  client.roundtrip()?;
  assert_eq!(client.events.output.preferred, Some(150));

  applied(
    server,
    json!({"action": "switch_workspace", "workspace": 3}),
  )?;
  applied(server, json!({"action": "focus_output", "output": 2}))?;
  client.roundtrip()?;
  Ok(())
}

#[cfg(test)]
fn check_client(server: &mut Server, client: &mut Client) -> Result<()> {
  applied(server, json!({"action": "reload_configuration"}))?;
  client.roundtrip()?;
  assert_eq!(client.events.output.preferred, Some(180));

  applied(
    server,
    json!({"action": "switch_workspace", "workspace": 1}),
  )?;
  client.roundtrip()?;
  assert_eq!(client.events.output.preferred, Some(240));

  server.stop()
}

#[test]
fn panel_and_lock_surfaces_receive_the_target_scale_before_the_first_buffer() -> Result<()> {
  use console_operating_system::wayland::protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1;
  use console_operating_system::wayland::protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1;

  let mut server = prepare_server()?;
  let mut client = Client::connect(&server)?;
  let (_, secondary) = bind_both_outputs(&mut client)?;
  let queue = client.queue.handle();
  let scales: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 =
    client.globals.bind(&queue, 1..=1, ())?;
  let panels: zwlr_layer_shell_v1::ZwlrLayerShellV1 = client.globals.bind(&queue, 1..=5, ())?;

  let Ok(surface) = client.surface();
  let early = scales.get_fractional_scale(&surface, &queue, ());
  let panel = panels.get_layer_surface(
    &surface,
    Some(&secondary),
    zwlr_layer_shell_v1::Layer::Top,
    "scaled-panel".to_owned(),
    &queue,
    (),
  );
  panel.set_size(100, 20);
  surface.commit();
  client.roundtrip()?;
  assert_eq!(client.events.output.preferred, Some(210));

  early.destroy();
  let _late = scales.get_fractional_scale(&surface, &queue, ());
  client.events.output.preferred = None;
  client.roundtrip()?;
  assert_eq!(client.events.output.preferred, Some(210));

  let locks: ext_session_lock_manager_v1::ExtSessionLockManagerV1 =
    client.globals.bind(&queue, 1..=1, ())?;
  let lock = locks.lock(&queue, ());
  let Ok(lock_surface) = client.surface();
  let early_lock = scales.get_fractional_scale(&lock_surface, &queue, ());
  let _role = lock.get_lock_surface(&lock_surface, &secondary, &queue, ());
  client.roundtrip()?;
  assert_eq!(client.events.output.preferred, Some(210));

  early_lock.destroy();
  let _late_lock = scales.get_fractional_scale(&lock_surface, &queue, ());
  client.events.output.preferred = None;
  client.roundtrip()?;
  assert_eq!(client.events.output.preferred, Some(210));

  server.stop()
}

#[cfg(test)]
fn prepare_server() -> Result<Server> {
  let directory = LocalTemporaryDirectories::run(private("assigned-scale"))?;
  write_configuration(
    &directory.join("console/compositor.json"),
    &json!({
      "version": 1,
      "outputs": {"CONSOLE-2": {"scale_percent": 175}},
      "virtual_outputs": [{"width": 320, "height": 200}]
    }),
  )?;
  let server = Server::launch_at(directory, None, None)?;
  Ok(server)
}

#[test]
fn placed_outputs_keep_window_offsets_and_clients_across_position_and_mode_changes() -> Result<()>
{
  let directory = LocalTemporaryDirectories::run(private("placed-output"))?;
  let config = directory.join("console/compositor.json");
  let layout = |x, y, width, height| {
    json!({
      "version": 1,
      "tiling": super::BORDERLESS_TILES,
      "outputs": {"CONSOLE-2": {"position": {"x": x, "y": y}}},
      "virtual_outputs": [{"width": width, "height": height}]
    })
  };
  write_configuration(&config, &layout(-320, 20, 320, 200))?;
  let mut server = Server::launch_at(directory, None, None)?;
  let (mut client, window) = prepare_client(&server)?;
  let (_, secondary) = bind_both_outputs(&mut client)?;
  let queue = client.queue.handle();
  let names: zxdg_output_manager_v1::ZxdgOutputManagerV1 =
    client.globals.bind(&queue, 3..=3, ())?;
  let _name = names.get_xdg_output(&secondary, &queue, ());
  let color = prepare_color(&server, &mut client, &window)?;
  write_configuration(&config, &layout(0, -240, 400, 240))?;
  check_color(&mut server, &mut client, &secondary, color)
}

#[cfg(test)]
fn prepare_client(server: &Server) -> Result<(Client, Window)> {
  applied(server, json!({ "action": "focus_output", "output": 2 }))?;
  let (client, window) = Client::with_window(server, "placed")?;
  server.tiles(&[("placed", -320, 20, 320, 200)])?;
  Ok((client, window))
}

#[cfg(test)]
fn prepare_color(server: &Server, client: &mut Client, window: &Window) -> Result<[u8; 4]> {
  client.roundtrip()?;
  assert_eq!(client.events.output.position, Some((-320, 20)));

  applied(
    server,
    json!({
      "action": "set_floating_geometry", "x": -280, "y": 60, "width": 120, "height": 90
    }),
  )?;
  server.tiles(&[("placed", -280, 60, 120, 90)])?;
  let color = [0x33, 0x66, 0xaa, 0xff];
  client.draw_color(&window.surface, 12, color)?;
  client.roundtrip()?;
  Ok(color)
}

#[cfg(test)]
fn check_color(
  server: &mut Server,
  client: &mut Client,
  secondary: &console_operating_system::wayland::client::protocol::wl_output::WlOutput,
  color: [u8; 4],
) -> Result<()> {
  applied(server, json!({"action": "reload_configuration"}))?;
  server.tiles(&[("placed", 40, -200, 120, 90)])?;
  client.roundtrip()?;
  assert_eq!(client.events.output.position, Some((0, -240)));
  assert_eq!(client.events.output.logical, Some((400, 240)));
  assert_eq!(client.events.output.mode, Some((400, 240)));
  let (file, extent) = desktop_shell::capture_output_region(client, secondary, [40, 40, 1, 1])?;
  let mut pixel = [0; 4];
  file.read_exact_at(&mut pixel, 0)?;
  assert_eq!(extent, (1, 1, 4));
  assert_eq!(pixel, color);

  server.stop()
}

#[test]
fn a_rotated_output_reports_panel_mode_and_captures_the_upright_picture() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("rotated-output"))?;
  let path = directory.join("console/compositor.json");
  let layout = |transform, scale_percent| {
    json!({
      "version": 1,
      "tiling": super::BORDERLESS_TILES,
      "virtual_outputs": [{"width": 320, "height": 200}],
      "outputs": {"CONSOLE-2": {"transform": transform, "scale_percent": scale_percent}}
    })
  };
  write_configuration(&path, &layout(1, 125))?;
  let mut server = Server::launch_at(directory, None, None)?;
  applied(&server, json!({"action": "focus_output", "output": 2}))?;
  let (mut client, window) = prepare_window(&server)?;
  let (primary, secondary) = bind_both_outputs(&mut client)?;
  let queue = client.queue.handle();
  let output: zxdg_output_manager_v1::ZxdgOutputManagerV1 =
    client.globals.bind(&queue, 3..=3, ())?;
  let _name = output.get_xdg_output(&secondary, &queue, ());
  let scale: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 =
    client.globals.bind(&queue, 1..=1, ())?;
  let _preferred = scale.get_fractional_scale(&window.surface, &queue, ());
  let stale = prepare_stale(&mut client, &secondary)?;

  write_configuration(&path, &layout(0, 150))?;
  check_applied(&server, &mut client)?;
  assert_eq!(client.events.output.mode, Some((320, 200)));
  assert_eq!(
    client.events.output.transform,
    Some(WEnum::Value(wl_output::Transform::Normal))
  );
  assert_eq!(client.events.output.logical, Some((213, 133)));
  assert_eq!(client.events.output.preferred, Some(180));
  expect_stale_capture(
    &mut client,
    stale,
    Size {
      width: 200,
      height: 320,
    },
  )?;
  expect_capture(&mut client, &secondary, (320, 200, 1280), SECONDARY_COLOR)?;
  expect_capture(&mut client, &primary, (800, 480, 3200), WALLPAPER)?;

  write_configuration(&path, &layout(4, 150))?;
  let rejected: ControlStatus = server.request(json!({"action": "reload_configuration"}))?;
  assert!(
    matches!(rejected, ControlStatus::ConfigurationFailed { .. }),
    "{rejected:?}"
  );
  server.tiles(&[("rotated", 800, 0, 213, 133)])?;
  server.stop()
}

#[cfg(test)]
fn prepare_window(server: &Server) -> Result<(Client, Window)> {
  let (mut client, window) = Client::with_window(server, "rotated")?;
  client.draw_color(&window.surface, 12, SECONDARY_COLOR)?;
  client.roundtrip()?;
  server.tiles(&[("rotated", 800, 0, 160, 256)])?;
  Ok((client, window))
}

#[cfg(test)]
fn prepare_stale(
  client: &mut Client,
  secondary: &console_operating_system::wayland::client::protocol::wl_output::WlOutput,
) -> Result<ZwlrScreencopyFrameV1> {
  client.roundtrip()?;
  assert_eq!(client.events.output.mode, Some((320, 200)));
  assert_eq!(
    client.events.output.transform,
    Some(WEnum::Value(wl_output::Transform::_90))
  );
  assert_eq!(client.events.output.logical, Some((160, 256)));
  assert_eq!(client.events.output.position, Some((800, 0)));
  assert_eq!(client.events.output.preferred, Some(150));
  assert_eq!(client.events.output.scale, Some(2));
  expect_capture(client, secondary, (200, 320, 800), SECONDARY_COLOR)?;
  let stale = offer_capture(client, secondary, (200, 320, 800))?;
  Ok(stale)
}

#[cfg(test)]
fn check_applied(server: &Server, client: &mut Client) -> Result<()> {
  applied(server, json!({"action": "reload_configuration"}))?;
  server.tiles(&[("rotated", 800, 0, 213, 133)])?;
  client.roundtrip()?;
  Ok(())
}

#[test]
fn virtual_outputs_show_independent_workspaces_and_capture_the_named_output() -> Result<()> {
  let (config, mut server) = prepare_config()?;
  let (mut left, first) = Client::with_window(&server, "left")?;
  let red = paint_primary_and_focus_secondary(&server, &mut left, &first)?;
  let (mut right, second) = open_secondary_window(&server)?;
  let (primary, secondary) = bind_both_outputs(&mut right)?;
  let handle = right.queue.handle();
  let names: zxdg_output_manager_v1::ZxdgOutputManagerV1 =
    right.globals.bind(&handle, 3..=3, ())?;
  let _name = names.get_xdg_output(&secondary, &handle, ());
  right.roundtrip()?;
  assert_eq!(right.events.output.position, Some((800, 0)));
  assert_eq!(right.events.output.logical, Some((320, 200)));
  assert!(
    right
      .events
      .output
      .membership
      .contains(&(second.surface.clone(), secondary.clone()))
  );
  assert!(
    !right
      .events
      .output
      .membership
      .contains(&(second.surface.clone(), primary.clone()))
  );
  expect_capture(&mut right, &primary, (800, 480, 3200), red)?;
  expect_capture(&mut right, &secondary, (320, 200, 1280), SECONDARY_COLOR)?;

  let id = move_between_workspaces(&server, &mut right, [&primary, &secondary], &second)?;
  expect_output_reconnection(&server, &mut right, &secondary, (&second, id), &config)?;

  server.stop()
}

#[cfg(test)]
fn prepare_config() -> Result<(std::path::PathBuf, Server)> {
  let directory = LocalTemporaryDirectories::run(private("virtual-outputs"))?;
  let config = directory.join("console/compositor.json");
  write_configuration(
    &config,
    &json!({
      "version": 1,
      "tiling": super::BORDERLESS_TILES,
      "virtual_outputs": [{"width": 320, "height": 200}]
    }),
  )?;
  let server = Server::launch_at(directory, None, None)?;
  Ok((config, server))
}

#[cfg(test)]
fn paint_primary_and_focus_secondary(
  server: &Server,
  left: &mut Client,
  first: &Window,
) -> Result<[u8; 4]> {
  let red = [0x11, 0x22, 0xbb, 0xff];
  left.draw_color(&first.surface, 12, red)?;
  left.roundtrip()?;

  applied(server, json!({"action": "focus_output", "output": 2}))?;
  Ok(red)
}

#[cfg(test)]
fn open_secondary_window(server: &Server) -> Result<(Client, Window)> {
  let attached = server.outputs()?;
  assert!(
    attached
      .iter()
      .map(|output| output.focused)
      .eq([false, true]),
    "{attached:?}"
  );
  let (right, second) = Client::with_window(server, "right")?;
  right.draw_color(&second.surface, 13, SECONDARY_COLOR)?;
  server.tiles(&[("left", 0, 0, 800, 480), ("right", 800, 0, 320, 200)])?;
  Ok((right, second))
}

fn move_between_workspaces(
  server: &Server,
  client: &mut Client,
  [primary, secondary]: [&wl_output::WlOutput; 2],
  window: &Window,
) -> Result<u64> {
  let workspaces = server.workspaces()?;

  match workspaces.as_slice() {
    [base, extension, ..] => match (&base.presentation, &extension.presentation) {
      (WorkspacePresentation::Visible(1), WorkspacePresentation::Selected(2)) => {}
      states => {
        return Err(Failure::from(format!(
          "expected workspaces on outputs 1 and 2, got {states:?}"
        )));
      }
    },
    [] | [_] => return Err(Failure::from("expected both output workspaces")),
  }

  finish_prepare_applied(server, client, primary, secondary, window)
}

fn finish_prepare_applied(
  server: &Server,
  client: &mut Client,
  primary: &console_operating_system::wayland::client::protocol::wl_output::WlOutput,
  secondary: &console_operating_system::wayland::client::protocol::wl_output::WlOutput,
  window: &Window,
) -> Result<u64> {
  prepare_applied(server, client, primary)?;
  let id = prepare_expect_capture(server, client, secondary)?;
  client.wait_for(
    |observed| {
      let membership = &observed.events.output.membership;
      let on_primary = membership.contains(&(window.surface.clone(), primary.clone()));
      let on_secondary = membership.contains(&(window.surface.clone(), secondary.clone()));
      Ok((on_primary, on_secondary) == (true, false))
    },
    "window output membership did not follow its workspace move",
  )?;
  finish_secondary(server, client, primary, secondary, id)
}

fn prepare_applied(
  server: &Server,
  client: &mut Client,
  primary: &console_operating_system::wayland::client::protocol::wl_output::WlOutput,
) -> Result<()> {
  applied(
    server,
    json!({"action": "switch_workspace", "workspace": 1}),
  )?;
  applied(
    server,
    json!({"action": "switch_workspace", "workspace": 3}),
  )?;
  expect_capture(client, primary, (800, 480, 3200), WALLPAPER)?;
  Ok(())
}

fn prepare_expect_capture(
  server: &Server,
  client: &mut Client,
  secondary: &console_operating_system::wayland::client::protocol::wl_output::WlOutput,
) -> Result<u64> {
  expect_capture(client, secondary, (320, 200, 1280), SECONDARY_COLOR)?;

  let windows = server.windows()?;
  let id = windows
    .iter()
    .find(|snapshot| snapshot.app_id.as_ref() == "right")
    .map(|snapshot| snapshot.id)
    .ok_or("missing right window")?;
  applied(
    server,
    json!({"action": "move_window_to_workspace", "id": id, "workspace": 3}),
  )?;
  server.tiles(&[("left", 0, 0, 800, 480), ("right", 0, 0, 800, 480)])?;
  Ok(id)
}

fn finish_secondary(
  server: &Server,
  client: &mut Client,
  primary: &console_operating_system::wayland::client::protocol::wl_output::WlOutput,
  secondary: &console_operating_system::wayland::client::protocol::wl_output::WlOutput,
  id: u64,
) -> Result<u64> {
  expect_capture(client, primary, (800, 480, 3200), SECONDARY_COLOR)?;
  expect_capture(client, secondary, (320, 200, 1280), WALLPAPER)?;

  applied(
    server,
    json!({"action": "move_window_to_workspace", "id": id, "workspace": 2}),
  )?;
  applied(server, json!({"action": "focus_output", "output": 2}))?;
  expect_capture(client, secondary, (320, 200, 1280), SECONDARY_COLOR)?;

  Ok(id)
}

fn expect_output_reconnection(
  server: &Server,
  client: &mut Client,
  secondary: &wl_output::WlOutput,
  (window, id): (&Window, u64),
  config: &Path,
) -> Result<()> {
  let offered = offer_capture(client, secondary, (320, 200, 1280))?;
  let handle = client.queue.handle();
  let sources: ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 =
    client.globals.bind(&handle, 1..=1, ())?;
  let image: ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1 =
    client.globals.bind(&handle, 1..=1, ())?;
  let source = sources.create_source(secondary, &handle, ());
  let session = image.create_session(
    &source,
    ext_image_copy_capture_manager_v1::Options::empty(),
    &handle,
    (),
  );
  client.roundtrip()?;

  expect_image_session(client, desktop_shell::ImageSessionState::Active)?;
  write_configuration(
    config,
    &json!({"version": 1, "tiling": super::BORDERLESS_TILES, "virtual_outputs": []}),
  )?;
  applied(server, json!({"action": "reload_configuration"}))?;
  let remaining = server.outputs()?;

  match remaining.as_slice() {
    [super::ControlOutput { focused: true, .. }] => {}
    others => {
      return Err(Failure::from(format!(
        "expected one focused output, got {others:?}"
      )));
    }
  }

  let after_removal = server.windows()?;

  match after_removal.iter().find(|snapshot| snapshot.id == id) {
    Some(_preserved) => {}
    None => return Err(Failure::from("output removal lost the right window")),
  }

  applied(
    server,
    json!({"action": "switch_workspace", "workspace": 1}),
  )?;
  client.roundtrip()?;
  expect_image_session(client, desktop_shell::ImageSessionState::Stopped)?;
  session.destroy();
  source.destroy();
  expect_output_removed(client, window, secondary)?;

  write_configuration(
    config,
    &json!({
      "version": 1,
      "tiling": super::BORDERLESS_TILES,
      "virtual_outputs": [{"width": 320, "height": 200}]
    }),
  )?;
  applied(server, json!({"action": "reload_configuration"}))?;
  client.roundtrip()?;
  client.events.output.names.clear();
  let (_, returned) = bind_both_outputs(client)?;

  match Equality::from(&returned == secondary) {
    Equality::Equal => {
      return Err(Failure::from(
        "reattached output kept the removed Wayland object",
      ));
    }
    Equality::Unequal => {}
  }

  expect_stale_capture(
    client,
    offered,
    Size {
      width: 320,
      height: 200,
    },
  )?;
  server.tiles(&[("left", 0, 0, 800, 480), ("right", 800, 0, 320, 200)])?;

  expect_capture(client, &returned, (320, 200, 1280), SECONDARY_COLOR)
}

fn expect_image_session(
  client: &Client,
  expected: desktop_shell::ImageSessionState,
) -> Result<()> {
  let observed = client.events.desktop_shell.image_session;

  match Equality::from(observed == expected) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(format!(
      "expected image session {expected:?}, got {observed:?}"
    ))),
  }
}

fn expect_output_removed(
  client: &Client,
  window: &Window,
  output: &wl_output::WlOutput,
) -> Result<()> {
  let globals = client.globals.contents().clone_list();
  let mut outputs = globals
    .iter()
    .reject(|global| global.interface != "wl_output");
  let membership = &client.events.output.membership;

  match (outputs.next(), outputs.next()) {
    (Some(_remaining), None) => {}
    (None, _) | (Some(_), Some(_)) => {
      return Err(Failure::from("expected one output in the registry"));
    }
  }

  match Equality::from(membership.contains(&(window.surface.clone(), output.clone()))) {
    Equality::Equal => Err(Failure::from(
      "window kept membership in the removed output",
    )),
    Equality::Unequal => Ok(()),
  }
}

pub(super) fn bind_both_outputs(
  client: &mut Client,
) -> Result<(wl_output::WlOutput, wl_output::WlOutput)> {
  let queue = client.queue.handle();
  let registry = client.globals.registry();

  for advertised in client
    .globals
    .contents()
    .clone_list()
    .into_iter()
    .reject(|global| global.interface != "wl_output")
  {
    let _bound: wl_output::WlOutput = registry.bind(advertised.name, 4, &queue, ());
  }

  client.roundtrip()?;
  let named = |name| {
    client
      .events
      .output
      .names
      .iter()
      .find(|(label, _)| label == name)
      .map(|(_, output)| output.clone())
  };
  let first = named("CONSOLE-1").ok_or("missing first output")?;
  let second = named("CONSOLE-2").ok_or("missing second output")?;

  Ok((first, second))
}

fn offer_capture(
  client: &mut Client,
  output: &wl_output::WlOutput,
  expected: (u32, u32, u32),
) -> Result<ZwlrScreencopyFrameV1> {
  let queue = client.queue.handle();
  let copy: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 =
    client.globals.bind(&queue, 3..=3, ())?;
  let frame = copy.capture_output(0, output, &queue, ());
  client.roundtrip()?;
  let observed = &client.events.desktop_shell.capture;

  match Equality::from(*observed == desktop_shell::Capture::Offered(expected)) {
    Equality::Equal => Ok(frame),
    Equality::Unequal => Err(Failure::from(format!(
      "expected capture offer {expected:?}, got {observed:?}"
    ))),
  }
}

fn expect_stale_capture(
  client: &mut Client,
  frame: ZwlrScreencopyFrameV1,
  original: Size<i32>,
) -> Result<()> {
  let (_, buffer) = desktop_shell::pixels(client, original)?;
  frame.copy(&buffer);
  client.roundtrip()?;
  frame.destroy();
  let observed = &client.events.desktop_shell.capture;

  match Equality::from(*observed == desktop_shell::Capture::Failed) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(format!(
      "expected obsolete capture to fail, got {observed:?}"
    ))),
  }
}

fn expect_capture(
  client: &mut Client,
  output: &wl_output::WlOutput,
  expected: (u32, u32, u32),
  color: [u8; 4],
) -> Result<()> {
  let (pixels, size) = desktop_shell::capture_output_region(client, output, [0, 0, 800, 480])?;
  let mut pixel = [0; 4];
  pixels.read_exact_at(&mut pixel, 0)?;

  match Equality::from((size, pixel) == (expected, color)) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(format!(
      "expected capture {expected:?} with pixel {color:?}, got {size:?} with pixel {pixel:?}"
    ))),
  }
}

delegate_dispatch!(super::Events: [wp_fractional_scale_v1::WpFractionalScaleV1: ()] => QueueEvents);

impl HandleEvent<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for super::Events {
  fn event(
    events: &mut Self,
    _: &wp_fractional_scale_v1::WpFractionalScaleV1,
    event: wp_fractional_scale_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        wp_fractional_scale_v1::EVT_PREFERRED_SCALE_OPCODE,
        wp_fractional_scale_v1::Event::PreferredScale { scale },
      ) => events.output.preferred = Some(scale),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [wl_surface::WlSurface: ()] => QueueEvents);

impl HandleEvent<wl_surface::WlSurface, ()> for super::Events {
  fn event(
    events: &mut Self,
    surface: &wl_surface::WlSurface,
    event: wl_surface::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (wl_surface::EVT_ENTER_OPCODE, wl_surface::Event::Enter { output }) => {
        let _ = events.output.membership.insert((surface.clone(), output));
      }
      (wl_surface::EVT_LEAVE_OPCODE, wl_surface::Event::Leave { output }) => {
        let _ = events.output.membership.remove(&(surface.clone(), output));
      }
      (_, _) => {}
    }

    Ok(())
  }
}

#[test]
fn configured_fractional_scale_reflows_tiles_and_maps_capture_pixels_and_host_input() -> Result<()>
{
  let outer = LocalTemporaryDirectories::run(private("scale-host"))?;
  let path = outer.join("host");
  let host = host::Host::start(&path)?;
  let session = LocalTemporaryDirectories::run(private("scale-session"))?;
  let config = session.join("console/compositor.json");
  write_configuration(
    &config,
    &json!({
      "version": 1,
      "tiling": super::BORDERLESS_TILES,
      "output_scale_percent": 125,
      "outputs": {"CONSOLE-1": {"position": {"x": 100, "y": -20}}}
    }),
  )?;
  let mut server = Server::launch_at(session, Some(&path), None)?;

  let (mut left, light) = Client::with_window(&server, "left")?;
  let color = [0x11, 0x22, 0x33, 0xff];
  left.draw_color(&light.surface, 12, color)?;
  left.roundtrip()?;
  let (mut right, dark) = Client::with_window(&server, "right")?;
  let handle = right.queue.handle();
  let pointer = right.seat.get_pointer(&handle, ());
  let output: wl_output::WlOutput = right.globals.bind(&handle, 4..=4, ())?;
  let names: zxdg_output_manager_v1::ZxdgOutputManagerV1 =
    right.globals.bind(&handle, 3..=3, ())?;
  let _name = names.get_xdg_output(&output, &handle, ());
  let scales: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 =
    right.globals.bind(&handle, 1..=1, ())?;
  let _scale = scales.get_fractional_scale(&dark.surface, &handle, ());
  let first_pixel = [0x55, 0x66, 0x77, 0xff];
  map_scaled_buffer(&mut right, &dark, first_pixel)?;

  assert_eq!(right.events.output.mode, Some((800, 480)));
  assert_eq!(right.events.output.logical, Some((640, 384)));
  assert_eq!(right.events.output.scale, Some(2));
  assert_eq!(right.events.output.preferred, Some(150));
  let membership = &right.events.output.membership;
  assert!(membership.contains(&(dark.surface.clone(), output.clone())));
  server.tiles(&[("left", 100, -20, 320, 384), ("right", 420, -20, 320, 384)])?;

  host.send(host::Event::Enter { x: 250.0, y: 50.0 })?;
  right.wait_for(
    |client| Ok(client.events.pointer_at == Some((80.0, 80.0))),
    "host pointer did not land on the scaled tile",
  )?;

  let (capture, size) = desktop_shell::capture_region(&mut right, [319, 20, 2, 1])?;
  assert_eq!(size, (3, 1, 12));
  let mut row = [[0; 4]; 3];
  capture.read_exact_at(row.as_flattened_mut(), 0)?;
  assert_eq!(row, [color, color, first_pixel]);

  expect_scale_reload(&server, &mut right, &config)?;
  applied(
    &server,
    json!({"action": "switch_workspace", "workspace": 2}),
  )?;
  expect_surface_departure(&mut right, &dark, &output)?;

  pointer.release();
  server.stop()?;
  host.stop()?;
  LocalFiles::run(filesystem::remove_folder_tree(outer))?;

  Ok(())
}

fn expect_surface_departure(
  client: &mut Client,
  window: &Window,
  output: &wl_output::WlOutput,
) -> Result<()> {
  client.wait_for(
    |observed| {
      Ok(
        !observed
          .events
          .output
          .membership
          .contains(&(window.surface.clone(), output.clone())),
      )
    },
    "hidden surface did not leave the output",
  )
}

fn map_scaled_buffer(client: &mut Client, window: &Window, marker: [u8; 4]) -> Result<()> {
  const MARKER_OFFSET: u64 = 25 * 400 * 4;

  let queue = client.queue.handle();
  let viewporter: wp_viewporter::WpViewporter = client.globals.bind(&queue, 1..=1, ())?;
  let viewport = viewporter.get_viewport(&window.surface, &queue, ());
  viewport.set_destination(320, 384);
  let (pixels, buffer) = desktop_shell::pixels(
    client,
    Size {
      width: 400,
      height: 480,
    },
  )?;
  pixels.write_all_at(&marker, MARKER_OFFSET)?;
  window.surface.attach(Some(&buffer), 0, 0);
  window.surface.commit();

  client.roundtrip()
}

fn expect_scale_reload(server: &Server, client: &mut Client, config: &Path) -> Result<()> {
  write_configuration(config, &json!({"version": 1, "output_scale_percent": 0}))?;
  let rejected: ControlStatus = server.request(json!({"action": "reload_configuration"}))?;
  let before_reload = client.events.output.preferred;
  client.roundtrip()?;

  match Equality::from(client.events.output.preferred == before_reload) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Failure::from("invalid scale changed the preferred scale")),
  }

  expect_scale_reload_with_rejected(server, client, config, rejected)
}

fn expect_scale_reload_with_rejected(
  server: &Server,
  client: &mut Client,
  config: &Path,
  rejected: ControlStatus,
) -> Result<()> {
  match rejected {
    ControlStatus::ConfigurationFailed { .. } => {}
    unexpected @ (ControlStatus::Applied
    | ControlStatus::InvalidRequest
    | ControlStatus::UnsupportedVersion
    | ControlStatus::UnknownScript) => {
      return Err(Failure::from(format!(
        "invalid scale received {unexpected:?}"
      )));
    }
  }

  write_configuration(
    config,
    &json!({"version": 1, "tiling": super::BORDERLESS_TILES, "output_scale_percent": 200}),
  )?;
  applied(server, json!({"action": "reload_configuration"}))?;
  client.wait_for(
    |observed| {
      Ok(matches!(
        (
          &observed.events.output.preferred,
          &observed.events.output.logical,
          &observed.events.output.mode
        ),
        (Some(240), Some((400, 240)), Some((800, 480)))
      ))
    },
    "scale and logical geometry did not update with the original panel mode",
  )?;

  server.tiles(&[("left", 0, 0, 200, 240), ("right", 200, 0, 200, 240)])
}

#[test]
#[ignore = "opt-in virtual output recovery benchmark"]
fn benchmark_output_recovery() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("output-recovery"))?;
  let config = directory.join("console/compositor.json");
  let attached = json!({"version": 1, "virtual_outputs": [{"width": 320, "height": 200}]});
  let detached = json!({"version": 1, "virtual_outputs": []});
  write_configuration(&config, &attached)?;
  let mut server = Server::launch_at(directory, None, Some(&config))?;
  let (mut client, _window, blue) = open_recovery_window(&server)?;

  let mut samples = Vec::new();

  for _ in 0..32 {
    write_configuration(&config, &detached)?;
    applied(&server, json!({"action": "reload_configuration"}))?;
    client.roundtrip()?;

    let Ok(began) = SystemMonotonicClock::observe();
    write_configuration(&config, &attached)?;
    applied(&server, json!({"action": "reload_configuration"}))?;
    client.roundtrip()?;
    client.events.output.names.clear();
    let (primary, returned) = bind_both_outputs(&mut client)?;
    expect_capture(&mut client, &returned, (320, 200, 1280), blue)?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(began);
    samples.push(elapsed);
    primary.release();
    returned.release();
  }

  super::benchmark::report(
    "virtual output reconnect to correct captured frame",
    &mut samples,
  )?;
  server.stop()
}

#[cfg(test)]
fn open_recovery_window(server: &Server) -> Result<(Client, Window, [u8; 4])> {
  applied(server, json!({"action": "focus_output", "output": 2}))?;
  let (mut client, window) = Client::with_window(server, "recovery")?;
  let blue = [0xcc, 0x22, 0x11, 0xff];
  client.draw_color(&window.surface, 12, blue)?;
  client.roundtrip()?;
  Ok((client, window, blue))
}
