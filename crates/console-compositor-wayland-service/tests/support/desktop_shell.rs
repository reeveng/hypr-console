use super::*;
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_geometry::Size;
use console_core_number_conversion::fixed_index;
use console_core_places::{LocalPlaces, Locations};
use console_operating_system::wall_clock::measurements;
use console_operating_system::wayland::client::protocol::wl_output;
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use console_operating_system::wayland::protocols::ext::idle_notify::v1::client::{
  ext_idle_notification_v1, ext_idle_notifier_v1,
};
use console_operating_system::wayland::protocols::ext::image_capture_source::v1::client::{
  ext_image_capture_source_v1, ext_output_image_capture_source_manager_v1,
};
use console_operating_system::wayland::protocols::ext::image_copy_capture::v1::client::{
  ext_image_copy_capture_frame_v1, ext_image_copy_capture_manager_v1,
  ext_image_copy_capture_session_v1,
};
use console_operating_system::wayland::protocols::ext::session_lock::v1::client::{
  ext_session_lock_manager_v1, ext_session_lock_surface_v1, ext_session_lock_v1,
};
use console_operating_system::wayland::protocols::wp::idle_inhibit::zv1::client::{
  zwp_idle_inhibit_manager_v1, zwp_idle_inhibitor_v1,
};
use console_operating_system::wayland::protocols::wp::viewporter::client::{
  wp_viewport, wp_viewporter,
};
use console_operating_system::wayland::protocols_wlr::layer_shell::v1::client::{
  zwlr_layer_shell_v1, zwlr_layer_surface_v1,
};
use console_operating_system::wayland::protocols_wlr::screencopy::v1::client::{
  zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1,
};
use std::os::unix::fs::FileExt;

#[derive(Default)]
pub(super) struct Events {
  layer_size: Option<(u32, u32)>,
  lock_size: Option<(u32, u32)>,
  lock: LockObservation,
  idle: Vec<(bool, bool)>,
  pub(super) capture: Capture,
  images: Vec<ImageFrameOutcome>,
  pub(super) image_session: ImageSessionState,
  image_times: Vec<Duration>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LockObservation {
  #[default]
  Pending,
  Locked,
  Denied,
  Finished,
}

const RECOVERY_FIXTURE_DIRECTORY: &str = "CONSOLE_TEST_LOCK_RECOVERY";

#[test]
fn a_private_recovery_connection_can_replace_a_failed_lock_screen() -> Result<()> {
  use console_compositor::native::{self, Protection};

  let Ok(fixture) = LocalPlaces.variable(RECOVERY_FIXTURE_DIRECTORY);

  match fixture {
    Some(directory) => return recovery_fixture(Path::new(&directory)),
    None => {}
  }

  let directory = LocalTemporaryDirectories::run(private("recover-lock"))?;
  let host_path = directory.join("host");
  let program = write_recovery_launcher(&directory)?;
  let host = host::Host::hold_presentation(&host_path)?;
  let mut server =
    Server::launch_with_recovery(directory.clone(), Some(&host_path), None, Some(&program))?;
  let Ok(control) = native::control_path(&server.display);
  let mut original = Client::connect(&server)?;
  let handle = original.queue.handle();
  let manager: ext_session_lock_manager_v1::ExtSessionLockManagerV1 =
    original.globals.bind(&handle, 1..=1, ())?;
  let _lock = manager.lock(&handle, ());
  original.roundtrip()?;
  host.send(host::Event::Present)?;
  expect_lock(&mut original, LockObservation::Locked)?;
  host.pause_presentation()?;
  drop(original);

  wait_for_marker(&directory.join("unclaimed"))?;
  let after_timeout =
    console_compositor::native::LocalDatagrams::run(native::session_protection(&control))?;
  assert_eq!(after_timeout, Protection::Locked);
  wait_for_marker_within(&directory.join("first-pending"), Duration::from_secs(12))?;
  let while_waiting =
    console_compositor::native::LocalDatagrams::run(native::session_protection(&control))?;
  assert_eq!(while_waiting, Protection::Locked);
  let mut observer = Client::connect(&server)?;
  let observer_queue = observer.queue.handle();
  let observer_locks: ext_session_lock_manager_v1::ExtSessionLockManagerV1 =
    observer.globals.bind(&observer_queue, 1..=1, ())?;
  let denied = observer_locks.lock(&observer_queue, ());
  expect_lock(&mut observer, LockObservation::Denied)?;
  denied.destroy();
  LocalFiles::run(console_core_atomic_writes::publish(
    &directory.join("abandon"),
    b"",
  ))?;
  wait_for_marker(&directory.join("first-destroyed"))?;

  wait_for_marker(&directory.join("second-pending"))?;
  let before_presentation =
    console_compositor::native::LocalDatagrams::run(native::session_protection(&control))?;
  assert_eq!(before_presentation, Protection::Locked);
  host.send(host::Event::Present)?;
  wait_for_marker(&directory.join("recovered"))?;
  let after_recovery =
    console_compositor::native::LocalDatagrams::run(native::session_protection(&control))?;
  assert_eq!(after_recovery, Protection::Locked);
  LocalFiles::run(console_core_atomic_writes::publish(
    &directory.join("unlock"),
    b"",
  ))?;
  until(
    || {
      let protection =
        console_compositor::native::LocalDatagrams::run(native::session_protection(&control))?;

      Ok(protection == Protection::Unlocked)
    },
    "the recovered owner could not unlock",
  )?;

  server.stop()?;
  host.stop()
}

fn write_recovery_launcher(directory: &Path) -> Result<PathBuf> {
  use console_core_atomic_writes::whole_with_permissions;
  use console_core_external_programs::shell::quote;
  use console_core_internal_programs::{InternalPrograms, LocalInternalPrograms};
  use std::os::unix::fs::PermissionsExt;

  let program = directory.join("recovery");
  let executable = LocalInternalPrograms.current_executable()?;
  let executable_text = executable
    .to_str()
    .ok_or("test executable path is not UTF-8")?;
  let Ok(quoted_executable) = quote(executable_text);
  let directory_text = directory
    .to_str()
    .ok_or("test directory path is not UTF-8")?;
  let Ok(root) = quote(directory_text);
  let script = format!(
    "#!/bin/sh\nexport {RECOVERY_FIXTURE_DIRECTORY}={root}\nexec {quoted_executable} --exact desktop_shell::a_private_recovery_connection_can_replace_a_failed_lock_screen --nocapture\n",
  );
  LocalFiles::run(whole_with_permissions(
    &program,
    script.as_bytes(),
    std::fs::Permissions::from_mode(0o700),
  ))?;

  Ok(program)
}

fn recovery_fixture(directory: &Path) -> Result<()> {
  let unclaimed = directory.join("unclaimed");
  let started = marker(&unclaimed)?;

  match started {
    Marker::Absent => {
      LocalFiles::run(console_core_atomic_writes::publish(&unclaimed, b""))?;

      return wait_for_marker_within(
        &directory.join("unexpected-release"),
        Duration::from_secs(20),
      );
    }
    Marker::Present => {}
  }

  let connection = Connection::connect_to_env()?;
  let mut client = Client::from_connection(connection, 3)?;
  let handle = client.queue.handle();
  let manager: ext_session_lock_manager_v1::ExtSessionLockManagerV1 =
    client.globals.bind(&handle, 1..=1, ())?;
  let lock = manager.lock(&handle, ());
  client.roundtrip()?;
  let phase = client.events.desktop_shell.lock;

  match phase {
    LockObservation::Pending => {}
    LockObservation::Locked | LockObservation::Denied | LockObservation::Finished => {
      return Err(Failure::from(format!(
        "expected recovery to await presentation, got {phase:?}"
      )));
    }
  }

  let first = directory.join("first-pending");
  let previous = marker(&first)?;

  match previous {
    Marker::Absent => {
      LocalFiles::run(console_core_atomic_writes::publish(&first, b""))?;
      wait_for_marker(&directory.join("abandon"))?;
      lock.destroy();
      client.roundtrip()?;
      let reused = manager.lock(&handle, ());
      expect_lock(&mut client, LockObservation::Denied)?;
      reused.destroy();
      LocalFiles::run(console_core_atomic_writes::publish(
        &directory.join("first-destroyed"),
        b"",
      ))?;

      return Ok(());
    }
    Marker::Present => {}
  }

  LocalFiles::run(console_core_atomic_writes::publish(
    &directory.join("second-pending"),
    b"",
  ))?;
  expect_lock(&mut client, LockObservation::Locked)?;
  LocalFiles::run(console_core_atomic_writes::publish(
    &directory.join("recovered"),
    b"",
  ))?;
  wait_for_marker(&directory.join("unlock"))?;
  lock.unlock_and_destroy();
  client.roundtrip()
}

fn expect_lock(client: &mut Client, expected: LockObservation) -> Result<()> {
  client.wait_for(
    |waiting| Ok(waiting.events.desktop_shell.lock == expected),
    "the lock request did not reach the expected state",
  )
}

fn wait_for_marker(path: &Path) -> Result<()> {
  until(
    || {
      let observed = marker(path)?;

      Ok(observed == Marker::Present)
    },
    &format!("missing {}", path.display()),
  )
}

fn wait_for_marker_within(path: &Path, within: Duration) -> Result<()> {
  until_handed_within(
    &mut (),
    within,
    |()| {
      let observed = marker(path)?;

      Ok(observed == Marker::Present)
    },
    &format!("missing {}", path.display()),
  )
}

#[derive(PartialEq, Eq)]
enum Marker {
  Present,
  Absent,
}

fn marker(path: &Path) -> std::io::Result<Marker> {
  let observed = LocalFiles::run(console_core_atomic_writes::filesystem::metadata(path));

  match observed {
    Ok(_metadata) => Ok(Marker::Present),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(Marker::Absent),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ImageSessionState {
  #[default]
  AwaitingConstraints,
  Active,
  Stopped,
}

enum ImageFrameOutcome {
  Ready,
  InvalidNanoseconds(u32),
  Failed(WEnum<ext_image_copy_capture_frame_v1::FailureReason>),
}

impl Events {
  fn images_ready(&self) -> Result<u64> {
    for frame in &self.images {
      match frame {
        ImageFrameOutcome::Ready => {}
        ImageFrameOutcome::InvalidNanoseconds(value) => {
          return Err(Failure::from(format!(
            "invalid presentation nanoseconds {value}"
          )));
        }
        ImageFrameOutcome::Failed(reason) => {
          return Err(Failure::from(format!(
            "image capture failed with {reason:?}"
          )));
        }
      }
    }

    let Ok(count) = fixed_index(self.images.len());
    Ok(count)
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Capture {
  #[default]
  Waiting,
  Offered((u32, u32, u32)),
  Ready,
  Failed,
}

delegate_noop!(super::Events: ignore wp_viewport::WpViewport);
delegate_noop!(super::Events: ignore wp_viewporter::WpViewporter);
delegate_noop!(super::Events: ignore ext_idle_notifier_v1::ExtIdleNotifierV1);
delegate_noop!(super::Events: ignore ext_session_lock_manager_v1::ExtSessionLockManagerV1);
delegate_noop!(super::Events: ignore zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1);
delegate_noop!(super::Events: ignore zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1);
delegate_noop!(super::Events: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(super::Events: ignore zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1);

delegate_noop!(super::Events: ignore ext_image_capture_source_v1::ExtImageCaptureSourceV1);
delegate_noop!(super::Events: ignore ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(super::Events: ignore ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1);

delegate_dispatch!(super::Events: [ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1: ()] => QueueEvents);

impl HandleEvent<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1, ()>
  for super::Events
{
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive session protocol also reports buffer constraints, and this fixture only records when they are ready"
    )
  )]
  fn event(
    state: &mut Self,
    _: &ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
    event: ext_image_copy_capture_session_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      ext_image_copy_capture_session_v1::Event::Done => match state.desktop_shell.image_session {
        ImageSessionState::AwaitingConstraints => {
          state.desktop_shell.image_session = ImageSessionState::Active;
        }
        ImageSessionState::Active | ImageSessionState::Stopped => {}
      },
      ext_image_copy_capture_session_v1::Event::Stopped => {
        state.desktop_shell.image_session = ImageSessionState::Stopped;
      }
      _ => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1: ()] => QueueEvents);

impl HandleEvent<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1, ()>
  for super::Events
{
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive frame protocol can send other events that this test ignores"
    )
  )]
  fn event(
    state: &mut Self,
    _: &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
    event: ext_image_copy_capture_frame_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      ext_image_copy_capture_frame_v1::Event::PresentationTime {
        tv_sec_hi,
        tv_sec_lo,
        tv_nsec: tv_nsec @ 0..1_000_000_000,
      } => {
        let seconds = u64::from(tv_sec_hi).unbounded_shl(u32::BITS) | u64::from(tv_sec_lo);
        state
          .desktop_shell
          .image_times
          .push(Duration::new(seconds, tv_nsec));
      }
      ext_image_copy_capture_frame_v1::Event::PresentationTime { tv_nsec, .. } => {
        state
          .desktop_shell
          .images
          .push(ImageFrameOutcome::InvalidNanoseconds(tv_nsec));
      }
      ext_image_copy_capture_frame_v1::Event::Ready => {
        state.desktop_shell.images.push(ImageFrameOutcome::Ready);
      }
      ext_image_copy_capture_frame_v1::Event::Failed { reason } => {
        state
          .desktop_shell
          .images
          .push(ImageFrameOutcome::Failed(reason));
      }
      _ => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [zwlr_layer_surface_v1::ZwlrLayerSurfaceV1: ()] => QueueEvents);

impl HandleEvent<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for super::Events {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive layer protocol supplies a configure event for the size checked by this fixture"
    )
  )]
  fn event(
    state: &mut Self,
    surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      zwlr_layer_surface_v1::Event::Configure {
        serial,
        width,
        height,
      } => {
        surface.ack_configure(serial);
        state.desktop_shell.layer_size = Some((width, height));
      }
      _ => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [ext_session_lock_v1::ExtSessionLockV1: ()] => QueueEvents);

impl HandleEvent<ext_session_lock_v1::ExtSessionLockV1, ()> for super::Events {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive lock protocol can only update this fixture through locked and finished events"
    )
  )]
  fn event(
    state: &mut Self,
    _: &ext_session_lock_v1::ExtSessionLockV1,
    event: ext_session_lock_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      ext_session_lock_v1::Event::Locked => state.desktop_shell.lock = LockObservation::Locked,
      ext_session_lock_v1::Event::Finished => {
        state.desktop_shell.lock = match state.desktop_shell.lock {
          LockObservation::Pending | LockObservation::Denied => LockObservation::Denied,
          LockObservation::Locked | LockObservation::Finished => LockObservation::Finished,
        };
      }
      _ => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [ext_session_lock_surface_v1::ExtSessionLockSurfaceV1: ()] => QueueEvents);

impl HandleEvent<ext_session_lock_surface_v1::ExtSessionLockSurfaceV1, ()> for super::Events {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive lock surface protocol supplies a configure event for the size checked by this fixture"
    )
  )]
  fn event(
    state: &mut Self,
    surface: &ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
    event: ext_session_lock_surface_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      ext_session_lock_surface_v1::Event::Configure {
        serial,
        width,
        height,
      } => {
        surface.ack_configure(serial);
        state.desktop_shell.lock_size = Some((width, height));
      }
      _ => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [ext_idle_notification_v1::ExtIdleNotificationV1: bool] => QueueEvents);

impl HandleEvent<ext_idle_notification_v1::ExtIdleNotificationV1, bool> for super::Events {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "this fixture records idled and resumed from the non-exhaustive idle protocol"
    )
  )]
  fn event(
    state: &mut Self,
    _: &ext_idle_notification_v1::ExtIdleNotificationV1,
    event: ext_idle_notification_v1::Event,
    input_only: &bool,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      ext_idle_notification_v1::Event::Idled => {
        state.desktop_shell.idle.push((*input_only, true))
      }
      ext_idle_notification_v1::Event::Resumed => {
        state.desktop_shell.idle.push((*input_only, false))
      }
      _ => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1: ()] => QueueEvents);

impl HandleEvent<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, ()> for super::Events {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "this fixture only needs shared-memory buffer, ready and failed events from the non-exhaustive screencopy protocol"
    )
  )]
  fn event(
    state: &mut Self,
    _: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
    event: zwlr_screencopy_frame_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      zwlr_screencopy_frame_v1::Event::Buffer {
        width,
        height,
        stride,
        ..
      } => {
        state.desktop_shell.capture = Capture::Offered((width, height, stride));
      }
      zwlr_screencopy_frame_v1::Event::Ready { .. } => {
        state.desktop_shell.capture = Capture::Ready
      }
      zwlr_screencopy_frame_v1::Event::Failed => state.desktop_shell.capture = Capture::Failed,
      _ => {}
    }

    Ok(())
  }
}

pub(super) fn pixels(
  client: &Client,
  Size { width, height }: Size<i32>,
) -> Result<(File, wl_buffer::WlBuffer)> {
  let handle = client.queue.handle();
  let fd = console_operating_system_descriptors::memory::anonymous("console-shell-test")?;
  let file = File::from(fd);
  let stride = width.within_limits_multiply(4);
  let length = stride.within_limits_multiply(height);
  let bytes = u64::try_from(length)?;
  console_core_atomic_writes::run_shared(filesystem::set_file_length(bytes), &file)?;
  let pool = client.shared.create_pool(file.as_fd(), length, &handle, ());
  let buffer = pool.create_buffer(
    0,
    width,
    height,
    stride,
    wl_shm::Format::Xrgb8888,
    &handle,
    (),
  );
  pool.destroy();
  Ok((file, buffer))
}

pub(super) fn capture_pixel(client: &mut Client, [x, y]: [i32; 2]) -> Result<[u8; 4]> {
  let (result, _) = capture_region(client, [x, y, 1, 1])?;
  let mut color = [0; 4];
  result.read_exact_at(&mut color, 0)?;

  Ok(color)
}

pub(super) fn capture_region(
  client: &mut Client,
  area: [i32; 4],
) -> Result<(File, (u32, u32, u32))> {
  let handle = client.queue.handle();
  let output: wl_output::WlOutput = client.globals.bind(&handle, 1..=4, ())?;
  let captured = capture_output_region(client, &output, area);
  output.release();

  captured
}

pub(super) fn capture_cursor_pixel(client: &mut Client, [x, y]: [i32; 2]) -> Result<[u8; 4]> {
  let handle = client.queue.handle();
  let output: wl_output::WlOutput = client.globals.bind(&handle, 1..=4, ())?;
  let (result, _) = capture_with_cursor(client, &output, [x, y, 1, 1], 1)?;
  output.release();
  let mut color = [0; 4];
  result.read_exact_at(&mut color, 0)?;

  Ok(color)
}

pub(super) fn capture_output_region(
  client: &mut Client,
  output: &wl_output::WlOutput,
  area: [i32; 4],
) -> Result<(File, (u32, u32, u32))> {
  capture_with_cursor(client, output, area, 0)
}

fn capture_with_cursor(
  client: &mut Client,
  output: &wl_output::WlOutput,
  [x, y, width, height]: [i32; 4],
  overlay_cursor: i32,
) -> Result<(File, (u32, u32, u32))> {
  let handle = client.queue.handle();
  let copy: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 =
    client.globals.bind(&handle, 1..=3, ())?;
  client.events.desktop_shell.capture = Capture::Waiting;
  let frame =
    copy.capture_output_region(overlay_cursor, output, x, y, width, height, &handle, ());
  let (offered, pixel_width) = capture_with_cursor_offered(client)?;
  let pixel_height = i32::try_from(offered.1)?;
  let (result, destination) = pixels(
    client,
    Size {
      width: pixel_width,
      height: pixel_height,
    },
  )?;
  frame.copy(&destination);
  await_capture(client)?;
  destination.destroy();
  frame.destroy();
  copy.destroy();

  Ok((result, offered))
}

fn capture_with_cursor_offered(client: &mut Client) -> Result<((u32, u32, u32), i32)> {
  client.roundtrip()?;
  let offered = match client.events.desktop_shell.capture {
    Capture::Offered(dimensions) => dimensions,
    Capture::Waiting | Capture::Ready | Capture::Failed => {
      return Err(Failure::from("capture did not advertise a buffer"));
    }
  };
  let pixel_width = i32::try_from(offered.0)?;
  Ok((offered, pixel_width))
}

fn await_capture(client: &mut Client) -> Result<()> {
  benchmark::wait_for_event(
    client,
    Duration::from_secs(5),
    "the capture result",
    |events| match events.desktop_shell.capture {
      Capture::Waiting | Capture::Offered(_) => benchmark::Receipt::Pending,
      Capture::Ready | Capture::Failed => benchmark::Receipt::Received,
    },
  )?;

  await_capture_client(client)
}

fn await_capture_client(client: &mut Client) -> Result<()> {
  match client.events.desktop_shell.capture {
    Capture::Ready => Ok(()),
    Capture::Failed => Err(Failure::from("compositor rejected the capture buffer")),
    Capture::Waiting | Capture::Offered(_) => Err(Failure::from("missing capture result")),
  }
}

#[test]
fn a_mapped_panel_reflows_tiles_and_appears_in_regional_captures() -> Result<()> {
  let mut server = Server::borderless(None)?;
  let mut shell = Client::connect(&server)?;
  let (mut application, window) = Client::with_window(&server, "application")?;
  let handle = shell.queue.handle();
  let manager: zwlr_layer_shell_v1::ZwlrLayerShellV1 = shell.globals.bind(&handle, 1..=5, ())?;
  let Ok(surface) = shell.surface();
  let panel = manager.get_layer_surface(
    &surface,
    None,
    zwlr_layer_shell_v1::Layer::Top,
    "test-panel".to_owned(),
    &handle,
    (),
  );
  panel.set_anchor(
    zwlr_layer_surface_v1::Anchor::Top
      | zwlr_layer_surface_v1::Anchor::Left
      | zwlr_layer_surface_v1::Anchor::Right,
  );
  panel.set_size(0, 40);
  panel.set_margin(5, 0, 0, 0);
  panel.set_exclusive_zone(40);
  surface.commit();
  shell.wait_for(
    |observed| Ok(observed.events.desktop_shell.layer_size == Some((800, 40))),
    "panel never received its initial configure",
  )?;
  server.tiles(&[("application", 0, 0, 800, 480)])?;
  map_panel(&mut shell, &surface)?;
  server.tiles(&[("application", 0, 45, 800, 435)])?;
  verify_panel_capture(&server, &mut shell)?;

  window.toplevel.set_fullscreen(None);
  application.roundtrip()?;
  server.tiles(&[("application", 0, 0, 800, 480)])?;
  window.toplevel.unset_fullscreen();
  application.wait_for(
    |observed| {
      Ok(
        observed
          .events
          .configurations
          .last()
          .is_some_and(|configuration| {
            (configuration.fullscreen, configuration.size) == (false, (800, 435))
          }),
      )
    },
    "application did not return to the panel work area",
  )?;
  server.tiles(&[("application", 0, 45, 800, 435)])?;
  surface.attach(None, 0, 0);
  surface.commit();
  shell.roundtrip()?;
  server.tiles(&[("application", 0, 0, 800, 480)])?;
  server.stop()
}

fn map_panel(shell: &mut Client, surface: &wl_surface::WlSurface) -> Result<()> {
  let handle = shell.queue.handle();
  let viewporter: wp_viewporter::WpViewporter = shell.globals.bind(&handle, 1..=1, ())?;
  let viewport = viewporter.get_viewport(surface, &handle, ());
  viewport.set_destination(800, 40);
  viewport.set_source(0.0, 1.0, 800.0, 40.0);
  let (file, buffer) = pixels(
    shell,
    Size {
      width: 800,
      height: 41,
    },
  )?;
  file.write_all_at(
    &[40, 90, 130, 255].repeat(800_usize.within_limits_multiply(40)),
    3200,
  )?;
  surface.attach(Some(&buffer), 0, 0);
  surface.commit();
  shell.roundtrip()
}

fn verify_panel_capture(server: &Server, shell: &mut Client) -> Result<()> {
  let layers = server.layers()?;
  verify_panel_capture_with_layers(shell, layers)
}

fn verify_panel_capture_with_layers(shell: &mut Client, layers: Vec<ControlLayer>) -> Result<()> {
  let expected = [ControlLayer {
    namespace: Box::<str>::from("test-panel"),
    x: 0,
    y: 5,
    width: 800,
    height: 40,
  }];
  let bytes = capture_panel_edge(shell)?;
  let Ok(equality) = prepare_equality(&layers, &expected, bytes);

  match equality {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(format!(
      "unexpected panel layout {layers:?} or capture {bytes:?}"
    ))),
  }
}

fn prepare_equality(
  layers: &[ControlLayer],
  expected: &[ControlLayer; 1],
  bytes: [[u8; 8]; 3],
) -> core::result::Result<Equality, console_core_never::Never> {
  let [background, panel, _] = bytes;

  Ok(match Equality::from(layers == expected) {
    Equality::Equal => {
      match Equality::from(background == [0x12, 0x0b, 0x11, 0xff, 0x12, 0x0b, 0x11, 0xff]) {
        Equality::Equal => Equality::from(panel == [40, 90, 130, 255, 40, 90, 130, 255]),
        Equality::Unequal => Equality::Unequal,
      }
    }
    Equality::Unequal => Equality::Unequal,
  })
}

fn capture_panel_edge(shell: &mut Client) -> Result<[[u8; 8]; 3]> {
  let handle = shell.queue.handle();
  let output: wl_output::WlOutput = shell.globals.bind(&handle, 1..=4, ())?;
  let copy: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 =
    shell.globals.bind(&handle, 1..=3, ())?;
  let frame = copy.capture_output_region(0, &output, -2, 4, 4, 3, &handle, ());
  shell.roundtrip()?;

  match shell.events.desktop_shell.capture {
    Capture::Offered((2, 3, 8)) => {}
    other @ (Capture::Offered(_) | Capture::Waiting | Capture::Ready | Capture::Failed) => {
      return Err(Failure::from(format!(
        "expected a clipped 2 by 3 capture, got {other:?}"
      )));
    }
  }

  let (result, destination) = pixels(
    shell,
    Size {
      width: 2,
      height: 3,
    },
  )?;
  frame.copy(&destination);
  shell.wait_for(
    |observed| Ok(observed.events.desktop_shell.capture == Capture::Ready),
    "regional capture never completed",
  )?;
  let mut bytes = [[0_u8; 8]; 3];

  for (row, offset) in bytes.iter_mut().zip([0, 8, 16]) {
    result.read_exact_at(row, offset)?;
  }

  destination.destroy();
  frame.destroy();
  copy.destroy();
  output.release();
  Ok(bytes)
}

#[test]
fn lock_ownership_gates_capture_and_survives_disconnect() -> Result<()> {
  use console_compositor::native::{self, Protection};

  let directory = LocalTemporaryDirectories::run(private("nested-session-lock"))?;
  let socket = directory.join("host");
  let host = host::Host::hold_presentation(&socket)?;
  let mut server = Server::launch(Some(&socket))?;
  let mut locker = Client::connect(&server)?;
  let (mut observer, ordinary_window) = Client::with_window(&server, "ordinary-window")?;
  let other_handle = observer.queue.handle();
  let _ordinary_keyboard = observer.seat.get_keyboard(&other_handle, ());
  let Ok(control) = native::control_path(&server.display);
  let updates =
    console_compositor::native::Effect::run(native::subscribe(&control), &mut LocalSocket)?;
  let expect_protection = |expected| expect_protection_update(&updates, &control, expected);
  expect_protection(Protection::Unlocked)?;
  let LockResources {
    manager,
    lock,
    surface,
    lock_surface,
  } = acquire_nested_lock(&mut locker, &host, |expected| {
    expect_protection(expected)?;
    let observed =
      console_compositor::native::LocalDatagrams::run(native::stop_when_unlocked(&control))?;
    let Ok(decision) = expected.guarded_stop();
    assert_eq!(observed, decision);

    Ok(())
  })?;
  exercise_lock_surface(&mut locker, &host, &surface)?;
  super::integration::check_virtual_lock(&mut locker, &mut observer)?;
  observer.roundtrip()?;
  assert!(observer.events.keys.is_empty());
  assert_eq!(observer.events.keyboard_focus, None);

  let observer_output: wl_output::WlOutput = observer.globals.bind(&other_handle, 1..=4, ())?;
  let copy: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 =
    observer.globals.bind(&other_handle, 1..=3, ())?;
  let failed = copy.capture_output(1, &observer_output, &other_handle, ());
  observer.roundtrip()?;
  assert_eq!(observer.events.desktop_shell.capture, Capture::Failed);
  failed.destroy();

  reload_scale_while_locked(&server)?;
  locker.roundtrip()?;
  assert_eq!(locker.events.output.scale, Some(1));
  assert_eq!(locker.events.desktop_shell.lock_size, Some((800, 480)));

  lock.unlock_and_destroy();
  lock_surface.destroy();
  locker.roundtrip()?;
  expect_protection(Protection::Unlocked)?;
  expect_focus_after_unlock(&mut observer, &ordinary_window.surface)?;
  let available = copy.capture_output(0, &observer_output, &other_handle, ());
  observer.roundtrip()?;
  assert_eq!(
    observer.events.desktop_shell.capture,
    Capture::Offered((800, 480, 3200))
  );
  available.destroy();

  abandon_active_lock(locker, &manager)?;
  let other_manager: ext_session_lock_manager_v1::ExtSessionLockManagerV1 =
    observer.globals.bind(&other_handle, 1..=1, ())?;
  let _denied = other_manager.lock(&other_handle, ());
  observer.events.desktop_shell.capture = Capture::Waiting;
  let _still_failed = copy.capture_output(0, &observer_output, &other_handle, ());
  observer.roundtrip()?;
  assert_eq!(observer.events.desktop_shell.lock, LockObservation::Denied);
  assert_eq!(observer.events.desktop_shell.capture, Capture::Failed);
  let protection =
    console_compositor::native::LocalDatagrams::run(native::session_protection(&control))?;
  assert_eq!(protection, Protection::Locked);
  server.stop()
}

fn reload_scale_while_locked(server: &Server) -> Result<()> {
  let config = server.directory.join("console/compositor.json");
  write_configuration(
    &config,
    &json!({"version": 1, "tiling": super::BORDERLESS_TILES, "output_scale_percent": 125}),
  )?;

  applied(server, json!({"action": "reload_configuration"}))
}

fn expect_focus_after_unlock(
  observer: &mut Client,
  window: &wl_surface::WlSurface,
) -> Result<()> {
  observer.wait_for(
    |client| {
      Ok(
        (
          client.events.keyboard_focus.as_ref(),
          client.events.output.scale,
        ) == (Some(window), Some(2)),
      )
    },
    "unlock did not restore normal focus and apply the pending scale",
  )
}

fn expect_protection_update(
  updates: &std::os::unix::net::UnixStream,
  control: &Path,
  expected: console_compositor::native::Protection,
) -> Result<()> {
  use console_compositor::native::{self, WorkspaceUpdate};

  until(
    || {
      let update = console_compositor::native::run_shared(native::read_update(), updates)?;

      match update {
        WorkspaceUpdate::Modified => {
          let current =
            console_compositor::native::LocalDatagrams::run(native::session_protection(control))?;
          Ok(current == expected)
        }
        WorkspaceUpdate::Pending => Ok(false),
        WorkspaceUpdate::Disconnected => {
          Err(Failure::from("the compositor closed its event stream"))
        }
      }
    },
    &format!("did not receive the {expected:?} session protection update"),
  )
}

fn abandon_active_lock(
  mut locker: Client,
  manager: &ext_session_lock_manager_v1::ExtSessionLockManagerV1,
) -> Result<()> {
  locker.events.desktop_shell.lock = LockObservation::Pending;
  let _abandoned = manager.lock(&locker.queue.handle(), ());

  expect_lock(&mut locker, LockObservation::Locked)
}

struct LockResources {
  manager: ext_session_lock_manager_v1::ExtSessionLockManagerV1,
  lock: ext_session_lock_v1::ExtSessionLockV1,
  surface: wl_surface::WlSurface,
  lock_surface: ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
}

fn acquire_nested_lock(
  locker: &mut Client,
  host: &host::Host,
  expect_protection: impl Fn(console_compositor::native::Protection) -> Result<()>,
) -> Result<LockResources> {
  use console_compositor::native::Protection;

  let handle = locker.queue.handle();
  let _lock_keyboard = locker.seat.get_keyboard(&handle, ());
  let manager: ext_session_lock_manager_v1::ExtSessionLockManagerV1 =
    locker.globals.bind(&handle, 1..=1, ())?;
  let output: wl_output::WlOutput = locker.globals.bind(&handle, 1..=4, ())?;
  let lock = manager.lock(&handle, ());
  let Ok(surface) = locker.surface();
  let lock_surface = lock.get_lock_surface(&surface, &output, &handle, ());
  acquire_nested_lock_roundtrip(locker)?;

  expect_protection(Protection::Securing)?;
  host.send(host::Event::Present)?;
  locker.wait_for(
    |observed| {
      Ok(matches!(
        (
          observed.events.desktop_shell.lock,
          &observed.events.desktop_shell.lock_size
        ),
        (LockObservation::Locked, Some((800, 480)))
      ))
    },
    "compositor did not confirm the lock and configure its surface",
  )?;
  expect_protection(Protection::Locked)?;
  Ok(LockResources {
    manager,
    lock,
    surface,
    lock_surface,
  })
}

fn acquire_nested_lock_roundtrip(locker: &mut Client) -> Result<()> {
  locker.roundtrip()?;

  match locker.events.desktop_shell.lock {
    LockObservation::Pending => {}
    observed
    @ (LockObservation::Locked | LockObservation::Denied | LockObservation::Finished) => {
      return Err(Failure::from(format!(
        "expected a pending lock before presentation, got {observed:?}"
      )));
    }
  }

  Ok(())
}

fn exercise_lock_surface(
  locker: &mut Client,
  host: &host::Host,
  surface: &wl_surface::WlSurface,
) -> Result<()> {
  let handle = locker.queue.handle();
  let viewporter: wp_viewporter::WpViewporter = locker.globals.bind(&handle, 1..=1, ())?;
  let viewport = viewporter.get_viewport(surface, &handle, ());
  viewport.set_destination(800, 480);
  let (_file, buffer) = pixels(
    locker,
    Size {
      width: 400,
      height: 240,
    },
  )?;
  surface.attach(Some(&buffer), 0, 0);
  let _callback = surface.frame(&handle, 42);
  surface.commit();
  locker.wait_for(
    |observed| Ok(observed.events.callbacks.contains(&42)),
    "lock surface was not presented",
  )?;

  host.send(host::Event::Enter { x: 60.0, y: 41.0 })?;
  exercise_lock_surface_send(locker, host, surface)
}

fn exercise_lock_surface_send(
  locker: &mut Client,
  host: &host::Host,
  surface: &wl_surface::WlSurface,
) -> Result<()> {
  host.send(host::Event::Key)?;
  locker.wait_for(
    |observed| {
      Ok(
        (
          observed.events.keyboard_focus.as_ref(),
          observed.events.keys.len(),
        ) == (Some(surface), 2),
      )
    },
    "host sent no input to the lock surface",
  )?;
  Ok(())
}

#[test]
fn idle_timers_track_activity_and_only_visible_inhibitors() -> Result<()> {
  let (host, mut server) = check_directory()?;
  let (mut client, window) = Client::with_window(&server, "inhibitor")?;
  let handle = client.queue.handle();
  let inhibitor: zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1 =
    client.globals.bind(&handle, 1..=1, ())?;
  let _guard = inhibitor.create_inhibitor(&window.surface, &handle, ());
  let idle: ext_idle_notifier_v1::ExtIdleNotifierV1 = client.globals.bind(&handle, 1..=2, ())?;
  let _inhibited = idle.get_idle_notification(30, &client.seat, &handle, false);
  let _input = idle.get_input_idle_notification(30, &client.seat, &handle, true);
  client.wait_for(
    |observed| Ok(observed.events.desktop_shell.idle.contains(&(true, true))),
    "input-only idle notification did not fire",
  )?;
  assert!(!client.events.desktop_shell.idle.contains(&(false, true)));

  check_client(&host, &mut server, &mut client)
}

#[cfg(test)]
fn check_directory() -> Result<(crate::host::Host, Server)> {
  let directory = LocalTemporaryDirectories::run(private("nested-idle"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let server = Server::launch(Some(&socket))?;
  Ok((host, server))
}

#[cfg(test)]
fn check_client(
  host: &crate::host::Host,
  server: &mut Server,
  client: &mut Client,
) -> Result<()> {
  host.send(host::Event::Enter { x: 60.0, y: 41.0 })?;
  host.send(host::Event::Key)?;
  client.wait_for(
    |observed| Ok(observed.events.desktop_shell.idle.contains(&(true, false))),
    "host input did not resume the notification",
  )?;

  applied(
    server,
    json!({ "action": "switch_workspace", "workspace": 2 }),
  )?;
  client.wait_for(
    |observed| Ok(observed.events.desktop_shell.idle.contains(&(false, true))),
    "the hidden surface continued to inhibit idle",
  )?;
  server.stop()
}

#[test]
fn a_cursor_free_capture_waits_for_scene_damage_after_the_pointer_moves() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("capture-cursor-damage"))?;
  let path = directory.join("host");
  let host = host::Host::start(&path)?;
  let mut server = Server::borderless(Some(&path))?;
  let mut hidden = Client::connect(&server)?;
  let (mut visible, background) = Client::with_window(&server, "capture-background")?;
  let _pointer = visible.seat.get_pointer(&visible.queue.handle(), ());
  visible.roundtrip()?;
  let handle = hidden.queue.handle();
  let output: wl_output::WlOutput = hidden.globals.bind(&handle, 1..=4, ())?;
  let copy: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 =
    hidden.globals.bind(&handle, 2..=3, ())?;
  let (_, buffer) = pixels(
    &hidden,
    Size {
      width: 800,
      height: 480,
    },
  )?;
  let first = copy.capture_output(0, &output, &handle, ());
  first.copy_with_damage(&buffer);
  await_capture(&mut hidden)?;
  first.destroy();

  let next = copy.capture_output(0, &output, &handle, ());
  next.copy_with_damage(&buffer);
  hidden.roundtrip()?;
  assert!(matches!(
    hidden.events.desktop_shell.capture,
    Capture::Offered(_)
  ));

  host.send(host::Event::Enter { x: 50.0, y: 50.0 })?;
  visible.wait_for(
    |client| Ok(client.events.pointer_focus.as_ref() == Some(&background.surface)),
    "the pointer did not enter the background window",
  )?;
  let _presented = capture_pixel(&mut visible, [0, 0])?;
  hidden.roundtrip()?;
  assert!(matches!(
    hidden.events.desktop_shell.capture,
    Capture::Offered(_)
  ));

  let _window = visible.window("capture-scene-damage")?;
  await_capture(&mut hidden)?;
  next.destroy();
  copy.destroy();
  buffer.destroy();

  server.stop()?;
  host.stop()?;
  LocalFiles::run(filesystem::remove_folder_tree(directory))?;

  Ok(())
}

#[test]
fn an_image_capture_session_waits_for_updated_output_pixels() -> Result<()> {
  let mut server = check_write_configuration()?;
  let mut client = Client::connect(&server)?;
  let handle = client.queue.handle();
  let output: wl_output::WlOutput = client.globals.bind(&handle, 1..=4, ())?;
  let sources: ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 =
    client.globals.bind(&handle, 1..=1, ())?;
  let manager: ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1 =
    client.globals.bind(&handle, 1..=1, ())?;
  let source = sources.create_source(&output, &handle, ());
  let session = manager.create_session(
    &source,
    ext_image_copy_capture_manager_v1::Options::empty(),
    &handle,
    (),
  );
  let (file, buffer) = pixels(
    &client,
    Size {
      width: 800,
      height: 480,
    },
  )?;
  let first = session.create_frame(&handle, ());
  first.attach_buffer(&buffer);
  first.damage_buffer(0, 0, 800, 480);
  let started = measurements::monotonic()?;
  first.capture();
  expect_copied_images(&mut client, 1, "initial image capture did not complete")?;
  let first_copied = measurements::monotonic()?;
  let mut pixel = [0; 4];
  file.read_exact_at(&mut pixel, 0)?;
  assert_eq!(pixel, [0x12, 0x0b, 0x11, 0xff]);
  first.destroy();

  let next = session.create_frame(&handle, ());
  next.attach_buffer(&buffer);
  next.capture();
  client.roundtrip()?;
  let ready = client.events.desktop_shell.images_ready()?;
  assert_eq!(ready, 1);

  let _window = client.window("image-update")?;
  expect_copied_images(
    &mut client,
    2,
    "image capture did not resume after the output updated",
  )?;
  let second_copied = measurements::monotonic()?;

  match client.events.desktop_shell.image_times.as_slice() {
    [initial, updated] => {
      assert!((started..=first_copied).contains(initial));
      assert!((first_copied..=second_copied).contains(updated));
    }
    times => {
      return Err(Failure::from(format!(
        "expected two image timestamps, got {times:?}"
      )));
    }
  }

  file.read_exact_at(&mut pixel, 0)?;
  assert_eq!(pixel, [0x33, 0x66, 0xaa, 0xff]);
  next.destroy();
  server.stop()
}

#[cfg(test)]
fn check_write_configuration() -> Result<Server> {
  let directory = LocalTemporaryDirectories::run(private("scaled-image-capture"))?;
  let config = directory.join("console/compositor.json");
  write_configuration(
    &config,
    &json!({"version": 1, "tiling": super::BORDERLESS_TILES, "output_scale_percent": 125}),
  )?;
  let server = Server::launch_at(directory, None, None)?;
  Ok(server)
}

fn expect_copied_images(client: &mut Client, count: u64, description: &str) -> Result<()> {
  client.wait_for(
    |observed| {
      let ready = observed.events.desktop_shell.images_ready()?;
      Ok(ready == count)
    },
    description,
  )
}

#[test]
fn panels_image_capture_and_session_lock_use_the_requested_output() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("virtual-desktop-shell"))?;
  let config = directory.join("console/compositor.json");
  write_configuration(
    &config,
    &json!({
      "version": 1,
      "tiling": super::BORDERLESS_TILES,
      "virtual_outputs": [{"width": 320, "height": 200}]
    }),
  )?;
  let mut server = Server::launch_at(directory, None, None)?;
  let (_left, _left_window) = Client::with_window(&server, "left")?;
  applied(&server, json!({"action": "focus_output", "output": 2}))?;
  let (mut right, window) = Client::with_window(&server, "right")?;
  let (primary, secondary) = output::bind_both_outputs(&mut right)?;
  let handle = right.queue.handle();
  let manager: zwlr_layer_shell_v1::ZwlrLayerShellV1 = right.globals.bind(&handle, 1..=5, ())?;
  let Ok(surface) = right.surface();
  let panel = manager.get_layer_surface(
    &surface,
    Some(&secondary),
    zwlr_layer_shell_v1::Layer::Top,
    "secondary-panel".to_owned(),
    &handle,
    (),
  );
  panel.set_anchor(
    zwlr_layer_surface_v1::Anchor::Top
      | zwlr_layer_surface_v1::Anchor::Left
      | zwlr_layer_surface_v1::Anchor::Right,
  );
  panel.set_exclusive_zone(20);
  panel.set_size(0, 20);
  surface.commit();
  right.wait_for(
    |client| Ok(client.events.desktop_shell.layer_size == Some((320, 20))),
    "secondary panel did not receive its output dimensions",
  )?;
  let color = [0x33, 0x55, 0xdd, 0xff];
  right.draw_color(&surface, 7, color)?;
  right.roundtrip()?;
  server.tiles(&[("left", 0, 0, 800, 480), ("right", 800, 20, 320, 180)])?;
  window.toplevel.set_fullscreen(Some(&secondary));
  right.roundtrip()?;
  server.tiles(&[("left", 0, 0, 800, 480), ("right", 800, 0, 320, 200)])?;
  window.toplevel.unset_fullscreen();
  right.roundtrip()?;
  server.tiles(&[("left", 0, 0, 800, 480), ("right", 800, 20, 320, 180)])?;

  expect_secondary_output_image(&mut right, &secondary, color)?;
  expect_output_specific_lock(&mut right, (&primary, &secondary))?;

  server.stop()
}

fn expect_secondary_output_image(
  right: &mut Client,
  secondary: &wl_output::WlOutput,
  color: [u8; 4],
) -> Result<()> {
  let handle = right.queue.handle();
  let sources: ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 =
    right.globals.bind(&handle, 1..=1, ())?;
  let capture: ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1 =
    right.globals.bind(&handle, 1..=1, ())?;
  let source = sources.create_source(secondary, &handle, ());
  let capture_session = capture.create_session(
    &source,
    ext_image_copy_capture_manager_v1::Options::empty(),
    &handle,
    (),
  );
  let (file, buffer) = pixels(
    right,
    Size {
      width: 320,
      height: 200,
    },
  )?;
  let image = capture_session.create_frame(&handle, ());
  image.attach_buffer(&buffer);
  image.capture();
  expect_copied_images(
    right,
    1,
    "could not copy the second output into its own buffer",
  )?;
  let mut pixel = [0; 4];
  file.read_exact_at(&mut pixel, 0)?;

  finish_pixel(color, pixel)
}

fn finish_pixel(color: [u8; 4], pixel: [u8; 4]) -> Result<()> {
  match Equality::from(pixel == color) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(format!(
      "expected the secondary panel color {color:?}, got {pixel:?}"
    ))),
  }
}

fn expect_output_specific_lock(
  right: &mut Client,
  (primary, secondary): (&wl_output::WlOutput, &wl_output::WlOutput),
) -> Result<()> {
  let handle = right.queue.handle();
  let locks: ext_session_lock_manager_v1::ExtSessionLockManagerV1 =
    right.globals.bind(&handle, 1..=1, ())?;
  let lock = locks.lock(&handle, ());
  let Ok(first) = right.surface();
  let _first_lock = lock.get_lock_surface(&first, primary, &handle, ());
  right.roundtrip()?;
  let primary_size = right.events.desktop_shell.lock_size;
  let Ok(second) = right.surface();
  let _second_lock = lock.get_lock_surface(&second, secondary, &handle, ());
  right.roundtrip()?;
  let secondary_size = right.events.desktop_shell.lock_size;
  let copy: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 =
    right.globals.bind(&handle, 1..=3, ())?;
  let _blocked = copy.capture_output(0, secondary, &handle, ());
  right.roundtrip()?;
  let outcome = right.events.desktop_shell.capture;
  lock.unlock_and_destroy();
  finish_secondary_size(right, primary_size, secondary_size, outcome)
}

fn finish_secondary_size(
  right: &mut Client,
  primary_size: Option<(u32, u32)>,
  secondary_size: Option<(u32, u32)>,
  outcome: Capture,
) -> Result<()> {
  right.roundtrip()?;

  match (primary_size, secondary_size, outcome) {
    (Some((800, 480)), Some((320, 200)), Capture::Failed) => Ok(()),
    unexpected => Err(Failure::from(format!(
      "expected both output sizes and denied capture, got {unexpected:?}"
    ))),
  }
}

#[test]
fn private_panels_are_hidden_from_regional_captures() -> Result<()> {
  let mut server = Server::start()?;
  let mut shell = Client::connect(&server)?;
  let before = capture_pixel(&mut shell, [20, 10])?;

  for namespace in ["console-clipboard", "console-task-manager"] {
    let handle = shell.queue.handle();
    let manager: zwlr_layer_shell_v1::ZwlrLayerShellV1 =
      shell.globals.bind(&handle, 1..=5, ())?;
    let Ok(surface) = shell.surface();
    let panel = manager.get_layer_surface(
      &surface,
      None,
      zwlr_layer_shell_v1::Layer::Top,
      namespace.to_owned(),
      &handle,
      (),
    );
    panel.set_anchor(
      zwlr_layer_surface_v1::Anchor::Top
        | zwlr_layer_surface_v1::Anchor::Left
        | zwlr_layer_surface_v1::Anchor::Right,
    );
    panel.set_size(0, 40);
    panel.set_margin(5, 0, 0, 0);

    surface.commit();
    shell.wait_for(
      |observed| Ok(observed.events.desktop_shell.layer_size == Some((800, 40))),
      "panel never received its initial configure",
    )?;

    map_panel(&mut shell, &surface)?;
    let restored = capture_pixel(&mut shell, [20, 10])?;
    assert_eq!(restored, before);
    panel.destroy();
    surface.destroy();
    shell.events.desktop_shell.layer_size = None;
    shell.roundtrip()?;
  }

  server.stop()
}
