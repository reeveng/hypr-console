//! Drive graphics buffer creation and surface commits through a private Wayland connection.

use crate::desktop::{Desktop, OUTPUT};
use console_compositor_configuration::TilingAppearance;
use console_compositor_core::output::OutputId;
use console_compositor_wayland_buffers::graphics::{Format, Importer, Layout, Pixels};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_core_number_conversion::index;
use console_operating_system::wayland::client::protocol::{
  wl_buffer, wl_callback, wl_compositor, wl_registry, wl_surface,
};
use console_operating_system::wayland::client::{
  Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use console_operating_system::wayland::protocols::wp::linux_dmabuf::zv1::client::{
  zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
  zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
  zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use console_operating_system::wayland::protocols::xdg::shell::client::{
  xdg_surface, xdg_toplevel, xdg_wm_base,
};
use console_operating_system::wayland::server::Display;
use console_operating_system_atomic_writes::{filesystem, run_shared};
use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

type TestResult<Value> = Result<Value, Box<dyn std::error::Error>>;

const EXCHANGE_READS: u32 = 64;

struct Import;

struct FilePixels {
  file: File,
  layout: Layout,
}

impl Importer for Import {
  fn render_node(&self) -> Result<Option<u64>, console_core_never::Never> {
    Ok(Some(0xe080))
  }

  fn formats(&self) -> &[Format] {
    &[Format::RedGreenBlueAlpha]
  }

  fn import(&mut self, descriptor: OwnedFd, layout: Layout) -> io::Result<Box<dyn Pixels>> {
    let file = File::from(descriptor);
    let width = u64::from(layout.size.width).within_limits_multiply(4);
    let rows = u64::from(layout.size.height.within_limits_subtract(1))
      .within_limits_multiply(u64::from(layout.stride));
    let required = u64::from(layout.offset)
      .within_limits_add(rows)
      .within_limits_add(width);
    let metadata = run_shared(filesystem::file_metadata(), &file)?;
    (metadata.len() >= required)
      .then_some(())
      .ok_or_else(|| io::Error::other("short graphics test fixture"))?;

    Ok(Box::new(FilePixels { file, layout }))
  }
}

impl Pixels for FilePixels {
  #[cfg(feature = "kms")]
  fn scanout_descriptor(
    &self,
  ) -> Result<Option<std::os::fd::BorrowedFd<'_>>, console_core_never::Never> {
    Ok(Some(self.file.as_fd()))
  }

  fn snapshot(&self) -> io::Result<Vec<u8>> {
    let layout = self.layout;
    let row_bytes = layout.size.width.within_limits_multiply(4);
    let Ok(stride) = index(row_bytes);
    let mut snapshot = console_compositor_wayland_buffers::frame_pixels(layout.size)?;

    for (row, writing) in (0..layout.size.height).zip(snapshot.chunks_exact_mut(stride.max(1))) {
      let offset = u64::from(layout.offset)
        .within_limits_add(u64::from(row).within_limits_multiply(u64::from(layout.stride)));
      self.file.read_exact_at(writing, offset)?;
    }

    Ok(snapshot)
  }
}

#[derive(Default)]
struct Events {
  globals: BTreeMap<String, u32>,
  modifiers: Vec<(u32, u32, u32)>,
  feedback: Vec<zwp_linux_dmabuf_feedback_v1::Event>,
  imported: Option<wl_buffer::WlBuffer>,
  failed: u32,
  released: Vec<wl_buffer::WlBuffer>,
  configure: Option<u32>,
  barrier: Option<wl_callback::WlCallback>,
}

delegate_dispatch!(Events: [wl_registry::WlRegistry: ()] => QueueEvents);

impl HandleEvent<wl_registry::WlRegistry, ()> for Events {
  fn event(
    state: &mut Self,
    _: &wl_registry::WlRegistry,
    event: wl_registry::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use wl_registry::{EVT_GLOBAL_OPCODE, EVT_GLOBAL_REMOVE_OPCODE, Event};

    match (event.opcode(), event) {
      (
        EVT_GLOBAL_OPCODE,
        Event::Global {
          name, interface, ..
        },
      ) => {
        let _previous = state.globals.insert(interface, name);
      }
      (EVT_GLOBAL_REMOVE_OPCODE, Event::GlobalRemove { name }) => {
        state.globals.retain(|_, live| *live != name);
      }
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [ZwpLinuxDmabufV1: ()] => QueueEvents);

impl HandleEvent<ZwpLinuxDmabufV1, ()> for Events {
  fn event(
    state: &mut Self,
    _: &ZwpLinuxDmabufV1,
    event: zwp_linux_dmabuf_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use zwp_linux_dmabuf_v1::{EVT_MODIFIER_OPCODE, Event};

    match (event.opcode(), event) {
      (
        EVT_MODIFIER_OPCODE,
        Event::Modifier {
          format,
          modifier_hi,
          modifier_lo,
        },
      ) => state.modifiers.push((format, modifier_hi, modifier_lo)),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [ZwpLinuxBufferParamsV1: ()] => QueueEvents);

impl HandleEvent<ZwpLinuxBufferParamsV1, ()> for Events {
  console_operating_system::wayland::client::event_created_child!(Events, ZwpLinuxBufferParamsV1, [
    zwp_linux_buffer_params_v1::EVT_CREATED_OPCODE => (wl_buffer::WlBuffer, ()),
  ]);

  fn event(
    state: &mut Self,
    _: &ZwpLinuxBufferParamsV1,
    event: zwp_linux_buffer_params_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use zwp_linux_buffer_params_v1::{EVT_CREATED_OPCODE, EVT_FAILED_OPCODE, Event};

    match (event.opcode(), event) {
      (EVT_CREATED_OPCODE, Event::Created { buffer }) => state.imported = Some(buffer),
      (EVT_FAILED_OPCODE, Event::Failed) => state.failed = state.failed.within_limits_add(1),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [wl_buffer::WlBuffer: ()] => QueueEvents);

impl HandleEvent<wl_buffer::WlBuffer, ()> for Events {
  fn event(
    state: &mut Self,
    buffer: &wl_buffer::WlBuffer,
    event: wl_buffer::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use wl_buffer::{EVT_RELEASE_OPCODE, Event};

    match (event.opcode(), event) {
      (EVT_RELEASE_OPCODE, Event::Release) => state.released.push(buffer.clone()),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [xdg_surface::XdgSurface: ()] => QueueEvents);

impl HandleEvent<xdg_surface::XdgSurface, ()> for Events {
  fn event(
    state: &mut Self,
    _: &xdg_surface::XdgSurface,
    event: xdg_surface::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use xdg_surface::{EVT_CONFIGURE_OPCODE, Event};

    match (event.opcode(), event) {
      (EVT_CONFIGURE_OPCODE, Event::Configure { serial }) => state.configure = Some(serial),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [wl_callback::WlCallback: ()] => QueueEvents);

impl HandleEvent<wl_callback::WlCallback, ()> for Events {
  fn event(
    state: &mut Self,
    callback: &wl_callback::WlCallback,
    event: wl_callback::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (wl_callback::EVT_DONE_OPCODE, wl_callback::Event::Done { .. }) => {
        state.barrier = Some(callback.clone());
      }
      (_, _) => {}
    }

    Ok(())
  }
}

console_operating_system::wayland::client::delegate_noop!(Events: ignore wl_compositor::WlCompositor);
console_operating_system::wayland::client::delegate_noop!(Events: ignore wl_surface::WlSurface);
console_operating_system::wayland::client::delegate_noop!(Events: ignore xdg_wm_base::XdgWmBase);
console_operating_system::wayland::client::delegate_noop!(Events: ignore xdg_toplevel::XdgToplevel);

struct TestConnection {
  desktop: Desktop,
  server: Display<Desktop>,
  connection: Connection,
  registry: wl_registry::WlRegistry,
  queue: EventQueue<Events>,
  events: Events,
}

impl TestConnection {
  fn open(importer: Option<Box<dyn Importer>>) -> TestResult<Self> {
    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let server = Display::new()?;
    let mut handle = server.handle();
    let Ok(()) = crate::protocol::globals(&handle);
    let Ok(()) = super::register(&mut desktop, &handle, importer);
    let (stream, peer) = UnixStream::pair()?;
    let _client = handle.insert_client(stream, Arc::new(()))?;
    let connection = Connection::from_socket(peer)?;
    let queue = connection.new_event_queue();
    let registry = connection.display().get_registry(&queue.handle(), ());
    let mut wire = Self {
      desktop,
      server,
      connection,
      registry,
      queue,
      events: Events::default(),
    };
    wire.exchange()?;

    Ok(wire)
  }

  fn exchange(&mut self) -> TestResult<()> {
    let barrier = self.exchange_barrier()?;

    let _pending = self.queue.dispatch_pending(&mut self.events)?;

    for _ in 0..EXCHANGE_READS {
      let read = self
        .queue
        .prepare_read()
        .ok_or("client was not ready for exchange")?;
      let _received = read.read()?;
      let _events = self.queue.dispatch_pending(&mut self.events)?;

      match Equality::from(self.events.barrier.as_ref() == Some(&barrier)) {
        Equality::Equal => return Ok(()),
        Equality::Unequal => {}
      }
    }

    Err(Box::<dyn std::error::Error>::from(
      "Wayland exchange did not reach its barrier",
    ))
  }

  fn exchange_barrier(
    &mut self,
  ) -> TestResult<console_operating_system::wayland::client::protocol::wl_callback::WlCallback>
  {
    self.connection.flush()?;
    let _requests = self.server.dispatch_clients(&mut self.desktop)?;
    let Ok(()) = self.desktop.arranged();
    let barrier = self.connection.display().sync(&self.queue.handle(), ());
    self.connection.flush()?;
    let _barrier_requests = self.server.dispatch_clients(&mut self.desktop)?;
    self.server.flush_clients()?;
    Ok(barrier)
  }

  fn bind<Interface: Proxy + 'static>(&self, version: u32) -> TestResult<Interface>
  where
    Events: Dispatch<Interface, ()>,
  {
    let name = self
      .events
      .globals
      .get(Interface::interface().name)
      .ok_or("missing global")?;
    Ok(self.registry.bind(*name, version, &self.queue.handle(), ()))
  }
}

#[test]
fn graphics_formats_are_only_advertised_with_an_importer() -> TestResult<()> {
  let wire = TestConnection::open(None)?;
  assert!(
    !wire
      .events
      .globals
      .contains_key(ZwpLinuxDmabufV1::interface().name)
  );

  Ok(())
}

#[test]
fn a_client_can_fall_back_after_import_failure_then_commit_an_inverted_graphics_buffer()
-> TestResult<()> {
  let (mut wire, manager) = prepare_wire()?;
  let code = u32::from_le_bytes(*b"AB24");
  assert_eq!(wire.events.modifiers, vec![(code, 0, 0)]);
  let handle = wire.queue.handle();
  let descriptor =
    console_operating_system_descriptors::memory::anonymous("test-graphics-pixels")?;
  let source = File::from(descriptor);
  let rejected = manager.create_params(&handle, ());
  rejected.add(source.as_fd(), 0, 4, 12, 0, 0);
  rejected.create(2, 2, code, zwp_linux_buffer_params_v1::Flags::empty());
  check_write_all_at(&mut wire, &source, &rejected)?;
  let parameters = manager.create_params(&handle, ());
  parameters.add(source.as_fd(), 0, 4, 12, 0, 0);
  parameters.create(2, 2, code, zwp_linux_buffer_params_v1::Flags::YInvert);
  wire.exchange()?;
  let buffer = wire
    .events
    .imported
    .take()
    .ok_or("missing imported buffer")?;
  parameters.destroy();
  manager.destroy();
  drop(source);

  check_map_buffer(&mut wire, buffer)
}

#[cfg(test)]
fn prepare_wire() -> TestResult<(TestConnection, ZwpLinuxDmabufV1)> {
  let mut wire = TestConnection::open(Some(Box::new(Import)))?;
  let Ok(appearance) = TilingAppearance::borderless();
  let Ok(()) = wire.desktop.configure_tiling(appearance);
  let manager = wire.bind::<ZwpLinuxDmabufV1>(3)?;
  wire.exchange()?;
  Ok((wire, manager))
}

#[cfg(test)]
fn check_write_all_at(
  wire: &mut TestConnection,
  source: &File,
  rejected: &ZwpLinuxBufferParamsV1,
) -> TestResult<()> {
  wire.exchange()?;
  assert_eq!(wire.events.failed, 1);
  assert!(wire.events.imported.is_none());
  rejected.destroy();

  source.write_all_at(&[1, 2, 3, 255, 4, 5, 6, 255], 4)?;
  source.write_all_at(&[7, 8, 9, 255, 10, 11, 12, 255], 16)?;
  Ok(())
}

#[cfg(test)]
fn check_map_buffer(
  wire: &mut TestConnection,
  buffer: console_operating_system::wayland::client::protocol::wl_buffer::WlBuffer,
) -> TestResult<()> {
  let surface = map_buffer(wire, &buffer)?;
  assert_eq!(wire.desktop.imports.pending_count(), Ok(0));
  let Ok(()) = wire.desktop.arranged();
  let Ok(scene) = wire.desktop.pictures_on(OutputId::PRIMARY);
  let picture = match &*scene {
    [picture] => picture,
    [] | [_, _, ..] => {
      return Err(Box::<dyn std::error::Error>::from(
        "expected one mapped graphics window",
      ));
    }
  };

  assert_eq!(
    picture.frame.size,
    Size {
      width: 2,
      height: 2
    }
  );
  assert_eq!(
    picture.frame.pixels,
    [9, 8, 7, 255, 12, 11, 10, 255, 3, 2, 1, 255, 6, 5, 4, 255]
  );
  assert_eq!(wire.events.released, vec![buffer]);

  assert_committed_buffer_transform(wire, &surface)
}

fn map_buffer(
  wire: &mut TestConnection,
  buffer: &wl_buffer::WlBuffer,
) -> TestResult<wl_surface::WlSurface> {
  let compositor = wire.bind::<wl_compositor::WlCompositor>(4)?;
  let shell = wire.bind::<xdg_wm_base::XdgWmBase>(3)?;
  let queue = wire.queue.handle();
  let surface = compositor.create_surface(&queue, ());
  let role = shell.get_xdg_surface(&surface, &queue, ());
  let _window = role.get_toplevel(&queue, ());
  surface.commit();
  wire.exchange()?;
  let serial = wire.events.configure.ok_or("missing window configure")?;
  role.ack_configure(serial);
  surface.attach(Some(buffer), 0, 0);
  surface.commit();
  wire.exchange()?;

  Ok(surface)
}

fn assert_committed_buffer_transform(
  wire: &mut TestConnection,
  surface: &wl_surface::WlSurface,
) -> TestResult<()> {
  use crate::presentation::{Cursor, FrameLayout, paint_scene};
  use console_operating_system::wayland::client::protocol::wl_output;

  let Ok(display) = wire.desktop.primary_display();
  let extent = Size {
    width: 2,
    height: 2,
  };
  let layout = FrameLayout { extent, pitch: 8 };
  let mut painted = [0; 16];
  surface.set_buffer_transform(wl_output::Transform::_90);
  wire.exchange()?;
  let Ok(()) = paint_scene(&wire.desktop, display, &mut painted, layout, Cursor::Hidden);

  match Equality::from(painted == [9, 8, 7, 255, 12, 11, 10, 255, 3, 2, 1, 255, 6, 5, 4, 255]) {
    Equality::Equal => {}
    Equality::Unequal => {
      return Err(Box::<dyn std::error::Error>::from(format!(
        "an uncommitted transform changed the visible pixels to {painted:?}"
      )));
    }
  }

  surface.commit();
  wire.exchange()?;
  let Ok(()) = paint_scene(&wire.desktop, display, &mut painted, layout, Cursor::Hidden);

  finish_painted(wire, painted)
}

fn finish_painted(wire: &mut TestConnection, painted: [u8; 16]) -> TestResult<()> {
  let painted_equality = match Equality::from(
    painted == [3, 2, 1, 255, 9, 8, 7, 255, 6, 5, 4, 255, 12, 11, 10, 255],
  ) {
    Equality::Equal => Equality::from(wire.events.released.len() == 1),
    Equality::Unequal => Equality::Unequal,
  };

  match painted_equality {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Box::<dyn std::error::Error>::from(format!(
      "the committed transform yielded {painted:?} and {:?} releases",
      wire.events.released
    ))),
  }
}

#[test]
fn nested_windows_keep_only_the_latest_graphics_buffer_until_draw() -> TestResult<()> {
  let mut wire = TestConnection::open(Some(Box::new(Import)))?;
  let Ok(()) = wire.desktop.pace_buffers_with_host();
  let manager = wire.bind::<ZwpLinuxDmabufV1>(3)?;
  let create = |fixture: &mut TestConnection, value| -> TestResult<wl_buffer::WlBuffer> {
    let descriptor = console_operating_system_descriptors::memory::anonymous("paced-graphics")?;
    let source = File::from(descriptor);
    source.write_all_at(&[value; 16], 0)?;
    let parameters = manager.create_params(&fixture.queue.handle(), ());
    parameters.add(source.as_fd(), 0, 0, 8, 0, 0);
    parameters.create(
      2,
      2,
      u32::from_le_bytes(*b"AB24"),
      zwp_linux_buffer_params_v1::Flags::empty(),
    );
    fixture.exchange()?;
    parameters.destroy();

    let buffer = fixture
      .events
      .imported
      .take()
      .ok_or("missing graphics buffer")?;

    Ok(buffer)
  };
  let first = create(&mut wire, 1)?;
  let discarded = create(&mut wire, 2)?;
  let latest = create(&mut wire, 3)?;
  let surface = map_buffer(&mut wire, &first)?;

  for buffer in [&discarded, &latest, &latest] {
    surface.attach(Some(buffer), 0, 0);
    surface.commit();
  }

  surface.commit();
  wire.exchange()?;
  assert_eq!(wire.events.released, vec![first.clone(), discarded.clone()]);
  let Ok(before) = wire.desktop.pictures_on(OutputId::PRIMARY);
  let before_picture = before.first().ok_or("missing window")?;
  assert_eq!(before_picture.frame.pixels, [1; 16]);

  let Ok(()) = wire.desktop.resolve_buffers();
  let Ok(()) = wire.desktop.resolve_buffers();
  wire.exchange()?;
  let Ok(after) = wire.desktop.pictures_on(OutputId::PRIMARY);
  let after_picture = after.first().ok_or("missing window")?;
  assert_eq!(after_picture.frame.pixels, [3; 16]);
  assert_eq!(wire.events.released, vec![first, discarded.clone(), latest]);

  let destroyed = create(&mut wire, 4)?;
  surface.attach(Some(&destroyed), 0, 0);
  surface.commit();
  destroyed.destroy();
  wire.exchange()?;
  let Ok(()) = wire.desktop.resolve_buffers();
  wire.exchange()?;
  let Ok(retained) = wire.desktop.pictures_on(OutputId::PRIMARY);
  let retained_picture = retained.first().ok_or("missing retained window")?;
  assert_eq!(retained_picture.frame.pixels, [4; 16]);
  assert_eq!(wire.events.released.len(), 3);

  surface.attach(Some(&discarded), 0, 0);
  surface.commit();
  surface.attach(None, 0, 0);
  surface.commit();
  wire.exchange()?;
  let Ok(()) = wire.desktop.resolve_buffers();
  let Ok(none) = wire.desktop.pictures_on(OutputId::PRIMARY);
  assert!(none.is_empty());
  assert_eq!(wire.events.released.len(), 4);
  assert_eq!(wire.events.released.last(), Some(&discarded));

  Ok(())
}

delegate_dispatch!(Events: [ZwpLinuxDmabufFeedbackV1: ()] => QueueEvents);

impl HandleEvent<ZwpLinuxDmabufFeedbackV1, ()> for Events {
  fn event(
    state: &mut Self,
    _: &ZwpLinuxDmabufFeedbackV1,
    event: zwp_linux_dmabuf_feedback_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    state.feedback.push(event);
    Ok(())
  }
}

#[test]
fn the_device_and_linear_formats_reach_both_kinds_of_feedback() -> TestResult<()> {
  use zwp_linux_dmabuf_feedback_v1::Event;
  let mut wire = TestConnection::open(Some(Box::new(Import)))?;
  let manager = wire.bind::<ZwpLinuxDmabufV1>(4)?;
  let compositor = wire.bind::<wl_compositor::WlCompositor>(4)?;
  let queue = wire.queue.handle();
  let surface = compositor.create_surface(&queue, ());
  let default = manager.get_default_feedback(&queue, ());
  let local = manager.get_surface_feedback(&surface, &queue, ());
  wire.exchange()?;
  assert!(wire.events.modifiers.is_empty());
  assert_eq!(wire.events.feedback.len(), 14);
  for events in wire.events.feedback.chunks_exact(7) {
    let [
      Event::FormatTable { fd, size: 16 },
      Event::MainDevice { device },
      Event::TrancheTargetDevice { device: target },
      Event::TrancheFlags { .. },
      Event::TrancheFormats { indices },
      Event::TrancheDone,
      Event::Done,
    ] = events
    else {
      return Err("incomplete DMA buffer feedback".into());
    };
    assert_eq!(device, &0xe080_u64.to_ne_bytes());
    assert_eq!(target, device);
    assert_eq!(indices, &0_u16.to_ne_bytes());
    let file = File::from(fd.try_clone()?);
    let mut entry = [0; 16];
    file.read_exact_at(&mut entry, 0)?;
    let mut expected = [0; 16];
    expected[..4].copy_from_slice(&u32::from_le_bytes(*b"AB24").to_ne_bytes());
    assert_eq!(entry, expected);
    assert!(file.write_at(&[1], 0).is_err());
  }
  default.destroy();
  local.destroy();
  surface.destroy();
  manager.destroy();
  wire.exchange()
}

#[cfg(feature = "kms")]
#[test]
fn native_buffers_survive_reattachment_replacement_and_capture_until_the_last_reader()
-> TestResult<()> {
  use crate::presentation::Audience;
  use console_compositor_core::rendering::Draw;
  struct Linear;
  impl Importer for Linear {
    fn formats(&self) -> &[Format] {
      &[Format::BlueGreenRedAlpha]
    }
    fn import(&mut self, descriptor: OwnedFd, layout: Layout) -> io::Result<Box<dyn Pixels>> {
      Import.import(descriptor, layout)
    }
  }
  let mut wire = TestConnection::open(Some(Box::new(Linear)))?;
  let Ok(()) = wire.desktop.retain_graphics_buffers();
  let manager = wire.bind::<ZwpLinuxDmabufV1>(3)?;
  let create = |wire: &mut TestConnection, byte| -> TestResult<(wl_buffer::WlBuffer, File)> {
    let descriptor = console_operating_system_descriptors::memory::anonymous("native-graphics")?;
    let file = File::from(descriptor);
    file.write_all_at(&[byte; 16], 0)?;
    let params = manager.create_params(&wire.queue.handle(), ());
    params.add(file.as_fd(), 0, 0, 8, 0, 0);
    params.create(
      2,
      2,
      u32::from_le_bytes(*b"AR24"),
      zwp_linux_buffer_params_v1::Flags::empty(),
    );
    wire.exchange()?;
    params.destroy();
    Ok((
      wire.events.imported.take().ok_or("missing client buffer")?,
      file,
    ))
  };
  let (first, file) = create(&mut wire, 42)?;
  let (second, _) = create(&mut wire, 73)?;
  let surface = map_buffer(&mut wire, &first)?;
  let reader = {
    let Ok(display) = wire.desktop.primary_display();
    let Ok(list) = wire.desktop.display_list(display, Audience::Display);
    let Ok(mut commands) = list.graphics_commands();
    commands
      .find_map(|draw| match draw {
        Draw::Image(image) => {
          let (frame, lease) = image.resource;
          assert!(frame.pixels.is_empty());
          lease.cloned()
        }
        Draw::Border(_) | Draw::Clear(_) => None,
      })
      .ok_or("no resident buffer")?
  };
  for buffer in [&first, &second] {
    surface.attach(Some(buffer), 0, 0);
    surface.damage_buffer(0, 0, 1, 1);
    surface.commit();
    wire.exchange()?;
    assert!(wire.events.released.is_empty());
  }
  let Ok(()) = wire.desktop.retire_unused_buffers(std::iter::empty());
  let Ok(()) = wire.desktop.resolve_buffers();
  wire.exchange()?;
  assert_eq!(wire.events.released, vec![second.clone()]);
  let Ok(after) = wire.desktop.pictures_on(OutputId::PRIMARY);
  assert_eq!(
    after.first().ok_or("missing picture")?.frame.pixels,
    [73; 16]
  );
  drop(after);
  drop(reader);
  wire.exchange()?;
  assert_eq!(wire.events.released.last(), Some(&first));
  assert_eq!(wire.events.released.len(), 2);

  // Simulate a failed fallback read and then a partial replacement.
  file.set_len(0)?;
  for buffer in [&first, &second] {
    surface.attach(Some(buffer), 0, 0);
    surface.damage_buffer(0, 0, 1, 1);
    surface.commit();
    wire.exchange()?;
    let Ok(()) = wire.desktop.resolve_buffers();
    wire.exchange()?;
    assert_eq!(wire.events.released.last(), Some(buffer));
    let Ok(pictures) = wire.desktop.pictures_on(OutputId::PRIMARY);
    if buffer == &first {
      assert!(pictures.first().is_none());
    } else {
      let picture = pictures.first().ok_or("replacement did not recover")?;
      assert_eq!(picture.frame.pixels, [73; 16]);
    }
  }
  Ok(())
}
