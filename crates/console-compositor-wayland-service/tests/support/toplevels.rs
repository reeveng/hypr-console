//! Discover and capture individual mapped windows through the Wayland adapter.

use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system::wayland::client::{EventResult, HandleEvent, QueueEvents, delegate_dispatch};
use super::{Client, Failure, Result, Server, Window, applied, desktop_shell};
use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_operating_system::wayland::client::protocol::wl_buffer::WlBuffer;
use console_operating_system::wayland::client::{QueueHandle, WEnum, delegate_noop};
use console_operating_system::wayland::protocols::ext::foreign_toplevel_list::v1::client::{
  ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
  ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use console_operating_system::wayland::protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1;
use console_operating_system::wayland::protocols::ext::image_copy_capture::v1::client::{
  ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1, FailureReason},
  ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
  ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use console_operating_system::wayland::protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1;
use serde_json::json;
use std::os::unix::fs::FileExt;

#[derive(Default)]
pub(super) struct Events {
  windows: Vec<Observed>,
  finished: Vec<ExtForeignToplevelListV1>,
  closed: Vec<ExtForeignToplevelHandleV1>,
  sizes: Vec<(ExtImageCopyCaptureSessionV1, u32, u32)>,
  stopped: Vec<ExtImageCopyCaptureSessionV1>,
  frames: Vec<(ExtImageCopyCaptureFrameV1, FrameResult)>,
}

struct Observed {
  list: ExtForeignToplevelListV1,
  wire: ExtForeignToplevelHandleV1,
  identifier: String,
  title: String,
  app_id: String,
  updates: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameResult {
  Ready,
  Failed(WEnum<FailureReason>),
}

struct ObserveCapture;

delegate_noop!(super::Events: ignore ExtForeignToplevelImageCaptureSourceManagerV1);

delegate_dispatch!(super::Events: [ExtForeignToplevelListV1: ()] => QueueEvents);

impl HandleEvent<ExtForeignToplevelListV1, ()> for super::Events {
  fn event(
    state: &mut Self,
    list: &ExtForeignToplevelListV1,
    event: ext_foreign_toplevel_list_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use ext_foreign_toplevel_list_v1::{EVT_FINISHED_OPCODE, EVT_TOPLEVEL_OPCODE, Event};

    match (event.opcode(), event) {
      (EVT_TOPLEVEL_OPCODE, Event::Toplevel { toplevel }) => {
        state.toplevels.windows.push(Observed {
          list: list.clone(),
          wire: toplevel,
          identifier: String::new(),
          title: String::new(),
          app_id: String::new(),
          updates: 0,
        })
      }
      (EVT_FINISHED_OPCODE, Event::Finished) => state.toplevels.finished.push(list.clone()),
      (_, _) => {}
    }

    Ok(())
  }

  console_operating_system::wayland::client::event_created_child!(super::Events, ExtForeignToplevelListV1, [
    ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
  ]);
}

delegate_dispatch!(super::Events: [ExtForeignToplevelHandleV1: ()] => QueueEvents);

impl HandleEvent<ExtForeignToplevelHandleV1, ()> for super::Events {
  fn event(
    state: &mut Self,
    wire: &ExtForeignToplevelHandleV1,
    event: ext_foreign_toplevel_handle_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use ext_foreign_toplevel_handle_v1::{
      EVT_APP_ID_OPCODE, EVT_CLOSED_OPCODE, EVT_DONE_OPCODE, EVT_IDENTIFIER_OPCODE,
      EVT_TITLE_OPCODE, Event,
    };

    let window = match state
      .toplevels
      .windows
      .iter_mut()
      .find(|window| window.wire == *wire)
    {
      Some(window) => window,
      None => return Ok(()),
    };

    match (event.opcode(), event) {
      (EVT_IDENTIFIER_OPCODE, Event::Identifier { identifier }) => window.identifier = identifier,
      (EVT_APP_ID_OPCODE, Event::AppId { app_id }) => window.app_id = app_id,
      (EVT_TITLE_OPCODE, Event::Title { title }) => window.title = title,
      (EVT_DONE_OPCODE, Event::Done) => window.updates = window.updates.within_limits_add(1),
      (EVT_CLOSED_OPCODE, Event::Closed) => state.toplevels.closed.push(wire.clone()),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [ExtImageCopyCaptureSessionV1: ObserveCapture] => QueueEvents);

impl HandleEvent<ExtImageCopyCaptureSessionV1, ObserveCapture> for super::Events {
  fn event(
    state: &mut Self,
    wire: &ExtImageCopyCaptureSessionV1,
    event: ext_image_copy_capture_session_v1::Event,
    _: &ObserveCapture,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use ext_image_copy_capture_session_v1::{EVT_BUFFER_SIZE_OPCODE, EVT_STOPPED_OPCODE, Event};

    match (event.opcode(), event) {
      (EVT_BUFFER_SIZE_OPCODE, Event::BufferSize { width, height }) => {
        state.toplevels.sizes.push((wire.clone(), width, height));
      }
      (EVT_STOPPED_OPCODE, Event::Stopped) => state.toplevels.stopped.push(wire.clone()),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [ExtImageCopyCaptureFrameV1: ObserveCapture] => QueueEvents);

impl HandleEvent<ExtImageCopyCaptureFrameV1, ObserveCapture> for super::Events {
  fn event(
    state: &mut Self,
    wire: &ExtImageCopyCaptureFrameV1,
    event: ext_image_copy_capture_frame_v1::Event,
    _: &ObserveCapture,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use ext_image_copy_capture_frame_v1::{EVT_FAILED_OPCODE, EVT_READY_OPCODE, Event};

    let result = match (event.opcode(), event) {
      (EVT_READY_OPCODE, Event::Ready) => FrameResult::Ready,
      (EVT_FAILED_OPCODE, Event::Failed { reason }) => FrameResult::Failed(reason),
      (_, _) => return Ok(()),
    };
    state.toplevels.frames.push((wire.clone(), result));

    Ok(())
  }
}

const WINDOW_COLOR: [u8; 4] = [0x22, 0x55, 0xdd, 0xff];
const CHILD_COLOR: [u8; 4] = [0xde, 0x32, 0x11, 0xff];
const INITIAL: Size<i32> = Size {
  width: 800,
  height: 480,
};
const RESIZED: Size<i32> = Size {
  width: 320,
  height: 200,
};

struct MappedWindow {
  stopped_list: ExtForeignToplevelListV1,
  live_list: ExtForeignToplevelListV1,
  handle: ExtForeignToplevelHandleV1,
  identifier: String,
  id: u64,
}

#[test]
fn mapped_windows_are_listed_and_captured_individually_until_unmapped() -> Result<()> {
  let mut server = Server::borderless(None)?;
  let (mut app, window) = Client::with_window(&server, "thumbnail")?;
  app.draw_color(&window.surface, 12, WINDOW_COLOR)?;
  let Ok(child) = app.surface();
  let app_queue = app.queue.handle();
  let subsurface = app
    .subsurfaces
    .get_subsurface(&child, &window.surface, &app_queue, ());
  subsurface.set_position(5, 5);
  app.draw_color(&child, 13, CHILD_COLOR)?;
  window.surface.commit();
  let (mut observer, mapped) = prepare_observer(&server, &mut app, &window)?;
  let _foreground = app.window("foreground")?;
  observer.roundtrip()?;
  assert!(!observer.events.toplevels.windows.iter().any(|entry| {
    (&entry.list, entry.app_id.as_str()) == (&mapped.stopped_list, "foreground")
  }));

  let queue = observer.queue.handle();
  let sources: ExtForeignToplevelImageCaptureSourceManagerV1 =
    observer.globals.bind(&queue, 1..=1, ())?;
  let capture: ExtImageCopyCaptureManagerV1 = observer.globals.bind(&queue, 1..=1, ())?;
  let source = sources.create_source(&mapped.handle, &queue, ());
  let session = capture.create_session(&source, Options::empty(), &queue, ObserveCapture);
  verify_hidden_and_resized_capture(&server, &mut observer, &session, mapped.id)?;
  let remapped = remap_window(&mut app, &window, &mut observer, &mapped, &session)?;
  let remapped_source = sources.create_source(&remapped, &queue, ());
  let stale = capture.create_session(&source, Options::empty(), &queue, ObserveCapture);
  let current =
    capture.create_session(&remapped_source, Options::empty(), &queue, ObserveCapture);
  observer.roundtrip()?;
  assert!(observer.events.toplevels.stopped.contains(&stale));
  assert!(!observer.events.toplevels.stopped.contains(&current));

  let locks: ExtSessionLockManagerV1 = observer.globals.bind(&queue, 1..=1, ())?;
  let lock = locks.lock(&queue, ());
  observer.wait_for(
    |client| Ok(client.events.toplevels.stopped.contains(&current)),
    "locking the session did not stop the window capture",
  )?;
  let blocked =
    capture.create_session(&remapped_source, Options::empty(), &queue, ObserveCapture);
  observer.roundtrip()?;
  assert!(observer.events.toplevels.stopped.contains(&blocked));
  lock.unlock_and_destroy();
  observer.roundtrip()?;

  server.stop()
}

#[cfg(test)]
fn prepare_observer(
  server: &Server,
  app: &mut Client,
  window: &Window,
) -> Result<(Client, MappedWindow)> {
  app.roundtrip()?;

  let mut observer = Client::connect(server)?;
  let mapped = observe_window(server, app, window, &mut observer)?;
  applied(
    server,
    json!({"action": "switch_workspace", "workspace": 2}),
  )?;
  Ok((observer, mapped))
}

fn observe_window(
  server: &Server,
  app: &mut Client,
  window: &Window,
  observer: &mut Client,
) -> Result<MappedWindow> {
  let queue = observer.queue.handle();
  let stopped_list: ExtForeignToplevelListV1 = observer.globals.bind(&queue, 1..=1, ())?;
  let live_list: ExtForeignToplevelListV1 = observer.globals.bind(&queue, 1..=1, ())?;
  observer.roundtrip()?;
  let first = observer
    .events
    .toplevels
    .windows
    .first()
    .ok_or("missing mapped window")?;
  let second = observer
    .events
    .toplevels
    .windows
    .get(1)
    .ok_or("missing second handle")?;
  verify(
    match Equality::from(
      (
        &first.list,
        &second.list,
        &first.identifier,
        first.app_id.as_str(),
      ) == (&stopped_list, &live_list, &second.identifier, "thumbnail"),
    ) {
      Equality::Equal => Equality::from(first.wire != second.wire),
      Equality::Unequal => Equality::Unequal,
    },
    "both lists must announce the same thumbnail with distinct handles",
  )?;
  let identifier = first.identifier.clone();
  let handle = first.wire.clone();
  stopped_list.stop();
  observer.roundtrip()?;
  verify(
    Equality::from(observer.events.toplevels.finished.contains(&stopped_list)),
    "the first list did not finish",
  )?;

  window.toplevel.set_title("Thumbnail title".to_owned());
  app.roundtrip()?;
  observer.roundtrip()?;
  let title_updated = observer.events.toplevels.windows.iter().any(|entry| {
    (&entry.wire, entry.title.as_str(), entry.updates) == (&handle, "Thumbnail title", 2)
  });
  verify(
    Equality::from(title_updated),
    "the existing handle did not receive a title update",
  )?;
  let windows = server.windows()?;
  let snapshot = windows.first().ok_or("missing control window")?;
  verify(
    match Equality::from(snapshot.identifier.as_deref() == Some(identifier.as_str())) {
      Equality::Equal => Equality::from(snapshot.title.as_ref() == "Thumbnail title"),
      Equality::Unequal => Equality::Unequal,
    },
    "the control snapshot did not identify the updated window",
  )?;

  Ok(MappedWindow {
    stopped_list,
    live_list,
    handle,
    identifier,
    id: snapshot.id,
  })
}

fn verify_hidden_and_resized_capture(
  server: &Server,
  observer: &mut Client,
  session: &ExtImageCopyCaptureSessionV1,
  id: u64,
) -> Result<()> {
  let (file, buffer) = desktop_shell::pixels(observer, INITIAL)?;
  let Ok(hidden) = capture_frame(observer, session, &buffer);
  expect_ready(observer, &hidden, "hidden window was not captured")?;
  expect_capture_size(observer, session, INITIAL)?;
  let mut pixel = [0; 4];
  file.read_exact_at(&mut pixel, 0)?;
  verify(
    Equality::from(pixel == WINDOW_COLOR),
    "the hidden capture did not contain the window",
  )?;
  const CHILD_PIXEL_OFFSET: u64 = 5 * 3200 + 5 * 4;
  file.read_exact_at(&mut pixel, CHILD_PIXEL_OFFSET)?;
  verify(
    Equality::from(pixel == CHILD_COLOR),
    "the hidden capture did not include the child",
  )?;
  hidden.destroy();

  let Ok(pending) = capture_frame(observer, session, &buffer);
  observer.roundtrip()?;
  verify(
    Equality::from(
      !observer
        .events
        .toplevels
        .frames
        .iter()
        .any(|(frame, _)| *frame == pending),
    ),
    "the second capture completed before the window changed",
  )?;
  applied(
    server,
    json!({"action": "switch_workspace", "workspace": 1}),
  )?;
  applied(
    server,
    json!({
      "action": "set_floating_geometry", "id": id, "x": 17, "y": 21, "width": RESIZED.width, "height": RESIZED.height
    }),
  )?;
  observer.roundtrip()?;
  expect_capture_size(observer, session, RESIZED)?;
  verify(
    Equality::from(observer.events.toplevels.frames.contains(&(
      pending.clone(),
      FrameResult::Failed(WEnum::Value(FailureReason::BufferConstraints)),
    ))),
    "resizing did not fail the pending capture with new buffer constraints",
  )?;
  pending.destroy();
  let (resized_file, resized_buffer) = desktop_shell::pixels(observer, RESIZED)?;
  let Ok(resized) = capture_frame(observer, session, &resized_buffer);
  expect_ready(observer, &resized, "resized capture did not complete")?;
  resized_file.read_exact_at(&mut pixel, 0)?;
  verify(
    Equality::from(pixel == WINDOW_COLOR),
    "the resized capture did not contain the window",
  )?;
  resized.destroy();

  Ok(())
}

fn expect_capture_size(
  observer: &Client,
  session: &ExtImageCopyCaptureSessionV1,
  extent: Size<i32>,
) -> Result<()> {
  let expected = (
    session.clone(),
    extent.width.cast_unsigned(),
    extent.height.cast_unsigned(),
  );

  match Equality::from(observer.events.toplevels.sizes.contains(&expected)) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(format!(
      "the capture session did not offer {extent:?}"
    ))),
  }
}

fn verify(outcome: Equality, description: &'static str) -> Result<()> {
  match outcome {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(description)),
  }
}

fn capture_frame(
  observer: &Client,
  session: &ExtImageCopyCaptureSessionV1,
  buffer: &WlBuffer,
) -> std::result::Result<ExtImageCopyCaptureFrameV1, console_core_never::Never> {
  let frame = session.create_frame(&observer.queue.handle(), ObserveCapture);
  frame.attach_buffer(buffer);
  frame.capture();

  Ok(frame)
}

fn expect_ready(
  observer: &mut Client,
  frame: &ExtImageCopyCaptureFrameV1,
  description: &str,
) -> Result<()> {
  let expected = (frame.clone(), FrameResult::Ready);
  observer.wait_for(
    |client| Ok(client.events.toplevels.frames.contains(&expected)),
    description,
  )
}

fn remap_window(
  app: &mut Client,
  window: &Window,
  observer: &mut Client,
  mapped: &MappedWindow,
  session: &ExtImageCopyCaptureSessionV1,
) -> Result<ExtForeignToplevelHandleV1> {
  app.wait_for(
    |client| {
      Ok(
        client
          .events
          .configurations
          .iter()
          .any(|configuration| configuration.size == (320, 200)),
      )
    },
    "window did not acknowledge the resize before unmapping",
  )?;
  window.surface.attach(None, 0, 0);
  window.surface.commit();
  remap_window_roundtrip(app, observer)?;
  verify(
    match Equality::from(observer.events.toplevels.closed.contains(&mapped.handle)) {
      Equality::Equal => Equality::from(observer.events.toplevels.stopped.contains(session)),
      Equality::Unequal => Equality::Unequal,
    },
    "unmapping did not close the handle and stop its capture session",
  )?;
  window.toplevel.set_app_id("remapped".to_owned());
  window.surface.commit();
  remap_window_for_roundtrip(app, window, observer, mapped)
}

fn remap_window_for_roundtrip(
  app: &mut Client,
  window: &Window,
  observer: &mut Client,
  mapped: &MappedWindow,
) -> Result<ExtForeignToplevelHandleV1> {
  app.roundtrip()?;
  remap_window_draw_color(app, window, observer, mapped)
}

fn remap_window_roundtrip(app: &mut Client, observer: &mut Client) -> Result<()> {
  app.roundtrip()?;
  observer.roundtrip()?;
  Ok(())
}

fn remap_window_draw_color(
  app: &mut Client,
  window: &Window,
  observer: &mut Client,
  mapped: &MappedWindow,
) -> Result<ExtForeignToplevelHandleV1> {
  app.draw_color(&window.surface, 14, WINDOW_COLOR)?;
  app.roundtrip()?;
  observer.roundtrip()?;
  let remapped = observer
    .events
    .toplevels
    .windows
    .iter()
    .find(|entry| (&entry.list, entry.app_id.as_str()) == (&mapped.live_list, "remapped"))
    .ok_or("missing remapped window")?;
  verify(
    Equality::from(remapped.identifier != mapped.identifier),
    "remapping reused the former identifier",
  )?;

  Ok(remapped.wire.clone())
}
