//! Time real touch events through both resident clients and the nested compositor.
//! The private host samples the committed output, including the compositor's work.
use super::super::{
  BINARY, Client, ControlWorkspaceId, Result, Server, command_for, host, stop_child, until_handed,
};
use super::{
  Clock, Equality, Failure, LiveClock, LocalFiles, SystemMonotonicClock, filesystem, report,
};
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use console_core_time::Duration;
use console_program_lifetime::{Detached, let_go};
use console_operating_system_waiting::Effect;
use host::Event;
use std::path::Path;

const APP: [u8; 4] = [0x33, 0x66, 0xaa, 0xff];

struct Panel {
  edge: &'static str,
  shown: &'static str,
  from_pixels: u32,
}

const OVERVIEW: Panel = Panel {
  edge: "console-overview-edge",
  shown: "console-overview",
  from_pixels: 237,
};
const CONTROLS: Panel = Panel {
  edge: "console-control-center",
  shown: "control-center-panel",
  from_pixels: 2,
};

fn launch(server: &Server, panel: &Panel) -> Result<Detached> {
  let bin = server.directory.join("usr/local/bin");
  LocalFiles::run(filesystem::create_folders(&bin))?;
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    &server.directory.join("usr/local/lib/console/palette.sh"),
    include_bytes!("../../../../files/usr/local/lib/console/palette.sh"),
  ))?;
  let (built, executable) = launch_built(panel, &bin)?;
  let _bytes = LocalFiles::run(filesystem::copy(built, &executable))?;
  let Ok(mut command) = command_for(executable);
  command
    .env_remove("WAYLAND_SOCKET")
    .env("XDG_RUNTIME_DIR", &server.directory)
    .env("XDG_CONFIG_HOME", &server.directory)
    .env("WAYLAND_DISPLAY", &server.display)
    .env(
      "CONSOLE_COMPOSITOR_CONTROL",
      server.display.with_extension("control"),
    );
  let process = Effect::run(let_go(), &mut command)?;
  Ok(process)
}

fn launch_built(
  panel: &Panel,
  bin: &std::path::PathBuf,
) -> Result<(std::path::PathBuf, std::path::PathBuf)> {
  let Ok(saved) = LocalPlaces.variable("BENCH_PANEL_DIRECTORY");
  let directory = match saved {
    Some(directory) => std::path::PathBuf::from(directory),
    None => {
      let parent = Path::new(BINARY).parent().ok_or("missing binary folder")?;
      parent.to_owned()
    }
  };
  Ok(match panel.shown {
    "console-overview" => (
      directory.join("console-overview"),
      bin.join("console-overview"),
    ),
    _ => (
      directory.join("console-control-center"),
      bin.join("console-control-center"),
    ),
  })
}

fn mapped(server: &mut Server, namespace: &str) -> Result<()> {
  until_handed(
    server,
    |session| {
      let layers = session.layers()?;
      Ok(
        layers
          .iter()
          .any(|layer| layer.namespace.as_ref() == namespace),
      )
    },
    namespace,
  )
}

fn swipe(host: &host::Host, panel: &Panel) -> Result<()> {
  host.send(Event::TouchDown {
    id: 1,
    x: 200.0,
    y: f64::from(panel.from_pixels),
  })?;
  host.send(Event::TouchMotion {
    id: 1,
    x: 200.0,
    y: 120.0,
  })?;
  host.send(Event::TouchUp(1))?;
  host.send(Event::TouchFrame)
}

fn dismiss(host: &host::Host, server: &mut Server, panel: &Panel) -> Result<()> {
  host.send(Event::TouchDown {
    id: 2,
    x: 7.0,
    y: 150.0,
  })?;
  host.send(Event::TouchUp(2))?;
  host.send(Event::TouchFrame)?;
  mapped(server, panel.edge)
}

fn openings(host: &host::Host, server: &mut Server, panel: &Panel) -> Result<()> {
  let (mut client, color) = openings_for_client(host, server, panel)?;
  let background = openings_background(&mut client, color)?;

  let mut times = Vec::new();
  let mut previews = Vec::new();

  let Ok(settled) = LocalPlaces.variable("BENCH_PANEL_SETTLED");
  let pause = settled.map(|_| Duration::from_millis(50));
  let Ok(mut clock) = LiveClock::started();

  for pass in 1..=32 {
    match pause {
      Some(duration) => {
        let Ok(()) = clock.pause(duration);
      }
      None => {}
    }

    host.watch_pixels(vec![Point { x: 90, y: 25 }, Point { x: 105, y: 134 }])?;
    let Ok(started) = SystemMonotonicClock::observe();
    swipe(host, panel)?;
    host.await_pixel(0, color)?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
    times.push(elapsed);

    match panel.shown {
      "console-overview" => {
        host.await_pixel(1, APP)?;
        let Ok(pictured) = SystemMonotonicClock::elapsed_since(started);
        previews.push(pictured);
      }
      _ => {}
    }

    match (pass, panel.shown) {
      (32, "console-overview") => {}
      _ => {
        dismiss(host, server, panel)?;
        host.await_pixel(0, background)?;
      }
    }
  }

  report(panel.shown, &mut times)?;

  match previews.as_mut_slice() {
    [] => Ok(()),
    samples => report("swipe to app preview", samples),
  }
}

fn openings_for_client(
  host: &host::Host,
  server: &mut Server,
  panel: &Panel,
) -> Result<(Client, [u8; 4])> {
  let mut client = openings_client(host, server, panel)?;
  let color = super::desktop_shell::capture_pixel(&mut client, [180, 50])?;
  dismiss(host, server, panel)?;
  Ok((client, color))
}

fn openings_client(host: &host::Host, server: &mut Server, panel: &Panel) -> Result<Client> {
  mapped(server, panel.edge)?;
  swipe(host, panel)?;
  mapped(server, panel.shown)?;
  let client = Client::connect(server)?;
  Ok(client)
}

fn openings_background(client: &mut Client, color: [u8; 4]) -> Result<[u8; 4]> {
  let background = super::desktop_shell::capture_pixel(client, [180, 50])?;

  match Equality::from(color == background) {
    Equality::Equal => {
      return Err(Failure::from(
        "panel sample did not differ from the desktop",
      ));
    }
    Equality::Unequal => {}
  }

  Ok(background)
}

fn watch_drag(host: &host::Host) -> Result<()> {
  host.watch_pixels(vec![
    Point { x: 105, y: 134 },
    Point { x: 340, y: 134 },
    Point { x: 201, y: 134 },
  ])
}

enum Destination {
  Original,
  Near,
  Far,
}

fn motion(host: &host::Host, destination: Destination) -> Result<Duration> {
  let (slot, x_pixels) = match destination {
    Destination::Original => (0, 105.0),
    Destination::Near => (2, 230.0),
    Destination::Far => (1, 300.0),
  };
  watch_drag(host)?;
  let Ok(started) = SystemMonotonicClock::observe();
  host.send(Event::TouchMotion {
    id: 3,
    x: x_pixels,
    y: 134.0,
  })?;
  host.send(Event::TouchFrame)?;

  match host.await_pixel(slot, APP) {
    Ok(()) => {}
    Err(fault) => {
      let observed = host.frame()?;
      return Err(Failure::from(format!(
        "drag to slot {slot} failed with {fault}, got {observed:?}"
      )));
    }
  }

  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
  let frame = host.frame()?;

  let samples = match &frame.samples {
    host::PixelSamples::Captured(pixels) => pixels,
    host::PixelSamples::Waiting | host::PixelSamples::Failed(_) => {
      return Err(Failure::from(format!(
        "missing frame at slot {slot}, got {frame:?}"
      )));
    }
  };
  let mut hits = samples.iter().reject(|pixel| **pixel != APP);

  match (hits.next(), hits.next()) {
    (Some(_), None) => Ok(elapsed),
    (None, _) | (_, Some(_)) => Err(Failure::from(format!(
      "expected one moving preview at slot {slot}, got {frame:?}"
    ))),
  }
}

fn workspace(server: &mut Server) -> Result<u32> {
  let windows = server.windows()?;

  match windows.as_slice() {
    [only] => match &only._workspace {
      ControlWorkspaceId::Number(number) => Ok(number.get()),
      ControlWorkspaceId::Name(_) => Err(Failure::from("expected a numbered workspace")),
    },
    _ => Err(Failure::from("expected one test window")),
  }
}

fn lift(host: &host::Host) -> Result<Duration> {
  host.send(Event::TouchDown {
    id: 3,
    x: 105.0,
    y: 134.0,
  })?;
  host.send(Event::TouchFrame)?;
  motion(host, Destination::Far)
}

fn dragging(host: &host::Host, server: &mut Server) -> Result<()> {
  let first = lift(host)?;
  let mut lifts = vec![first];
  let mut times = Vec::new();

  for _ in 0..32 {
    let back = motion(host, Destination::Original)?;
    let away = motion(host, Destination::Far)?;
    times.extend([back, away]);
  }

  report("drag across cards", &mut times)?;
  times.clear();

  for _ in 0..32 {
    let left = motion(host, Destination::Near)?;
    let right = motion(host, Destination::Far)?;
    times.extend([left, right]);
  }

  report("drag within card", &mut times)?;
  let mut previous = workspace(server)?;
  let mut releases = Vec::new();

  for attempt in 0..16 {
    match attempt {
      0 => {}
      _ => {
        let lifted = lift(host)?;
        lifts.push(lifted);
      }
    }

    watch_drag(host)?;
    let Ok(started) = SystemMonotonicClock::observe();
    host.send(Event::TouchUp(3))?;
    host.send(Event::TouchFrame)?;
    host.await_pixel(0, APP)?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
    dragging_for_attempt(server, &mut previous)?;

    releases.push(elapsed);
  }

  report("lift to moving window", &mut lifts)?;
  report("release to moved window", &mut releases)
}

fn dragging_for_attempt(server: &mut Server, previous: &mut u32) -> Result<()> {
  let current = workspace(server)?;

  match Equality::from(current == *previous) {
    Equality::Equal => return Err(Failure::from("drop did not move the window")),
    Equality::Unequal => *previous = current,
  }

  Ok(())
}

#[test]
#[ignore = "build both resident panel binaries beside the compositor before timing"]
fn benchmark_overlay_swipes() -> Result<()> {
  for panel in [CONTROLS, OVERVIEW] {
    let (host, mut server) = launch_overlay_server()?;
    let (_client, _window) = Client::with_window(&server, "test-app")?;
    let mut process = launch(&server, &panel)?;
    let Ok(measured) = check_panel(&panel, &host, &mut server);

    let Ok(()) = stop_child(&mut process);
    let stopped = server.stop();
    let finished = host.stop();
    measured?;
    stopped?;
    finished?;
  }

  Ok(())
}

#[cfg(test)]
fn launch_overlay_server() -> Result<(host::Host, Server)> {
  let directory = LocalTemporaryDirectories::run(private("overlay"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let server = super::benchmark_server(directory, Some(&socket))?;
  Ok((host, server))
}

#[cfg(test)]
fn check_panel(
  panel: &Panel,
  host: &host::Host,
  server: &mut Server,
) -> core::result::Result<
  core::result::Result<(), std::boxed::Box<dyn std::error::Error>>,
  console_core_never::Never,
> {
  Ok(match openings(host, server, panel) {
    Ok(()) => match panel.shown {
      "console-overview" => dragging(host, server),
      _ => Ok(()),
    },
    Err(fault) => Err(fault),
  })
}

#[test]
fn standby_overlay_is_unmapped_until_drawn_and_only_reused_for_matching_requests() -> Result<()> {
  use console_core_geometry::Size;
  use console_operating_system::wayland::surface::{
    Anchor, Keyboard, KeyboardFocus, Margin, Room, Surface, Under, Wanted,
  };

  let mut server = Server::borderless(None)?;
  let (mut surface, _connection) = server.drawing()?;
  let Ok(edge) = Wanted::edge("swipe-edge", Anchor::Top, 10, Under::None);
  let panel = Wanted {
    namespace: "swipe-panel".to_owned(),
    anchor: Anchor::TopRight,
    size: Size {
      width: 310,
      height: 190,
    },
    margin: Margin::default(),
    keyboard: Keyboard::Takes,
    room: Room::Over,
    under: Under::None,
  };

  surface.perform(Surface::show_edge(&edge, panel.clone()))?;
  surface.perform(Surface::replace(None, |pixels, _, _| {
    pixels.fill(0);
    Ok(())
  }))?;
  surface.perform(Surface::prepare_input())?;
  let layers = server.layers()?;
  assert_eq!(layers.len(), 1);
  assert_eq!(
    layers.first().map(|one| one.namespace.as_ref()),
    Some("swipe-edge")
  );
  assert_eq!(surface.keyboard_focus(), Ok(KeyboardFocus::Elsewhere));
  let Ok(edge_size) = surface.logical();
  assert_eq!(edge_size.map(|size| size.height), Some(10));

  surface.perform(Surface::request_replacement(&panel))?;
  assert_eq!(surface.logical(), Ok(Some(panel.size)));
  surface.perform(Surface::configured())?;
  surface.perform(Surface::replace(None, |pixels, _, _| {
    pixels.fill(255);
    Ok(())
  }))?;
  surface.perform(Surface::prepare_input())?;
  let opened = server.layers()?;
  assert_eq!(opened.len(), 1);
  assert_eq!(
    opened.first().map(|one| one.namespace.as_ref()),
    Some("swipe-panel")
  );

  check_layer_repaint(&server, &mut surface)?;
  surface.perform(Surface::show_edge(&edge, panel.clone()))?;
  surface.perform(Surface::prepare_input())?;
  let other = Wanted {
    keyboard: Keyboard::Declines,
    ..panel
  };
  surface.perform(Surface::request_replacement(&other))?;
  assert_eq!(surface.logical(), Ok(None));
  surface.perform(Surface::configured())?;
  assert_eq!(surface.logical(), Ok(Some(other.size)));
  let Ok(()) = surface.perform(Surface::hide());
  server.stop()
}

fn check_layer_repaint(
  server: &Server,
  surface: &mut console_operating_system::wayland::surface::Surface,
) -> Result<()> {
  use console_compositor::native::{self, WorkspaceUpdate};
  use console_operating_system::unix_stream::LocalSocket;
  use console_operating_system::wayland::surface::Surface;

  let at = server.display.with_extension("control");
  let feed = native::Effect::run(native::subscribe(&at), &mut LocalSocket)?;
  super::super::until(
    || {
      let update = native::run_shared(native::read_update(), &feed)?;
      Ok(matches!(update, WorkspaceUpdate::Modified))
    },
    "waiting for initial desktop state",
  )?;

  surface.perform(Surface::replace(None, |pixels, _, _| {
    pixels.fill(127);
    Ok(())
  }))?;
  surface.perform(Surface::prepare_input())?;
  let update = native::run_shared(native::read_update(), &feed)?;

  match update {
    WorkspaceUpdate::Pending => Ok(()),
    WorkspaceUpdate::Modified => Err(Failure::from(
      "a panel repaint invalidated the desktop layout",
    )),
    WorkspaceUpdate::Disconnected => Err(Failure::from("the compositor event stream closed")),
  }
}
