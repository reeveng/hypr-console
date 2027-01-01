//! A lowest-layer, input-transparent surface for each active Wayland output.

use console_core_time::Duration;
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use std::collections::BTreeMap;
use std::io;
use std::os::fd::BorrowedFd;

use console_core_geometry::{CropMinimum, Rectangle, Size};
use console_core_never::Never;
use console_operating_system::wayland::buffer::ShmBuffer;
use console_operating_system::wayland::client::globals::{GlobalList, GlobalListContents};
use console_operating_system::wayland::client::protocol::{
  wl_buffer, wl_callback, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool,
  wl_surface,
};
use console_operating_system::wayland::client::{
  Connection, EventQueue, Proxy, QueueHandle, delegate_noop,
};
use console_operating_system::wayland::memory::SharedMemory;
use console_operating_system::wayland::protocols::wp::viewporter::client::{
  wp_viewport, wp_viewporter,
};
use console_operating_system::wayland::protocols_wlr::layer_shell::v1::client::{
  zwlr_layer_shell_v1, zwlr_layer_surface_v1,
};
use console_operating_system::wayland::{Connections, Effect, waiting};
use console_wallpaper_client::NAMESPACE;

use crate::picture::Drawing;
use crate::play::Display;

const MOST_OUTPUTS: u32 = 8;
const BUFFERS_PER_OUTPUT: u32 = 2;

pub struct Wall {
  connection: Connection,
  queue: EventQueue<Outputs>,
  outputs: Outputs,
}

struct Outputs {
  compositor: wl_compositor::WlCompositor,
  shm: wl_shm::WlShm,
  shell: zwlr_layer_shell_v1::ZwlrLayerShellV1,
  viewporter: wp_viewporter::WpViewporter,
  active: BTreeMap<u32, Output>,
}

struct Output {
  source: wl_output::WlOutput,
  registry_name: u32,
  surface: wl_surface::WlSurface,
  layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
  viewport: wp_viewport::WpViewport,
  name: String,
  logical: Option<Size<i32>>,
  drawn: Option<Presented>,
  callback: Callback,
  buffers: Vec<Buffer>,
}

struct Presented {
  revision: u64,
  content: u64,
  logical: Size<i32>,
  description: String,
}

enum Callback {
  Ready,
  Pending,
}

struct Buffer {
  memory: ShmBuffer,
  size: Size<u32>,
  use_by: Use,
}

#[derive(Clone, Copy)]
enum Use {
  Client,
  Compositor,
}

enum ReleasedSlot {
  This,
  Other,
}

impl From<bool> for ReleasedSlot {
  fn from(this_slot: bool) -> Self {
    match this_slot {
      true => Self::This,
      false => Self::Other,
    }
  }
}

impl Wall {
  #[must_use = "this effect does nothing until it is run"]
  pub fn open<Wayland: Connections>() -> impl Effect<Self, io::Error, Wayland> {
    |wayland: &mut Wayland| {
      let connection = console_operating_system::wayland::connect()
        .run(wayland)
        .map_err(io::Error::other)?;

      Self::connected(connection)
    }
  }

  fn connected(connection: Connection) -> io::Result<Self> {
    let (globals, queue) = console_operating_system::wayland::registry::queue(&connection)
      .map_err(io::Error::other)?;
    let hand = queue.handle();
    let mut outputs = Outputs::new(&globals, &hand)?;
    let registry = globals.registry();

    for global in globals.contents().clone_list() {
      match global.interface.as_str() {
        "wl_output" => {
          let Ok(()) = outputs.add(
            registry,
            &hand,
            OutputGlobal {
              name: global.name,
              version: global.version,
            },
          );
        }
        _ => {}
      }
    }

    Ok(Self {
      connection,
      queue,
      outputs,
    })
  }

  pub fn observe(&self, drawing: &Drawing) -> Result<Display, Never> {
    let mut availability = Display::Waiting;

    for output in self.outputs.active.values() {
      let Ok(ready) = output.availability(drawing);

      match ready {
        Display::Dirty => return Ok(Display::Dirty),
        Display::Ready => availability = Display::Ready,
        Display::Waiting => {}
      }
    }

    Ok(availability)
  }

  pub fn present(&mut self, drawing: &Drawing, memory: &mut impl SharedMemory) -> io::Result<()> {
    let hand = self.queue.handle();

    for output in self.outputs.active.values_mut() {
      output.paint(&self.outputs.shm, &hand, drawing, memory)?;
    }

    Ok(())
  }

  pub fn status(&self) -> Result<String, Never> {
    Ok(
      self
        .outputs
        .active
        .values()
        .flat_map(|output| output.drawn.as_ref().map(|drawn| (output, drawn)))
        .map(|(output, drawn)| {
          format!(
            "{}: currently displaying: {}\n",
            output.name, drawn.description
          )
        })
        .collect(),
    )
  }

  pub fn wait(&mut self, commands: &[BorrowedFd<'_>], until: Option<Duration>) -> io::Result<()> {
    console_operating_system::wayland::Effect::run(
      waiting::wait(commands, until),
      &mut waiting::EventDispatch {
        connection: &self.connection,
        queue: &mut self.queue,
        state: &mut self.outputs,
      },
    )
    .map_err(io::Error::from)
  }
}

struct OutputGlobal {
  name: u32,
  version: u32,
}

impl Outputs {
  fn new(globals: &GlobalList, hand: &QueueHandle<Self>) -> io::Result<Self> {
    let compositor = console_operating_system::wayland::registry::compositor(globals, hand)
      .map_err(io::Error::other)?;
    let shm = console_operating_system::wayland::registry::shared_memory(globals, hand)
      .map_err(io::Error::other)?;
    let shell = globals.bind(hand, 1..=4, ()).map_err(io::Error::other)?;
    let viewporter = globals.bind(hand, 1..=1, ()).map_err(io::Error::other)?;
    Ok(Self {
      compositor,
      shm,
      shell,
      viewporter,
      active: BTreeMap::new(),
    })
  }

  fn add(
    &mut self,
    registry: &wl_registry::WlRegistry,
    hand: &QueueHandle<Self>,
    offered: OutputGlobal,
  ) -> Result<(), Never> {
    let OutputGlobal { name, version } = offered;
    let Ok(limit) = console_core_number_conversion::index(MOST_OUTPUTS);

    match (self.active.contains_key(&name), self.active.len() >= limit) {
      (false, false) => {}
      _ => return Ok(()),
    }

    let source: wl_output::WlOutput = registry.bind(name, version.min(4), hand, name);
    let surface = self.compositor.create_surface(hand, ());
    let viewport = self.viewporter.get_viewport(&surface, hand, ());
    let layer = self.shell.get_layer_surface(
      &surface,
      Some(&source),
      zwlr_layer_shell_v1::Layer::Background,
      NAMESPACE.to_owned(),
      hand,
      name,
    );
    layer.set_size(0, 0);
    layer.set_anchor(
      zwlr_layer_surface_v1::Anchor::Top
        | zwlr_layer_surface_v1::Anchor::Bottom
        | zwlr_layer_surface_v1::Anchor::Left
        | zwlr_layer_surface_v1::Anchor::Right,
    );
    layer.set_exclusive_zone(-1);
    let input = self.compositor.create_region(hand, ());
    surface.set_input_region(Some(&input));
    input.destroy();
    surface.commit();
    self.active.insert(
      name,
      Output {
        source,
        registry_name: name,
        surface,
        layer,
        viewport,
        name: format!("output-{name}"),
        logical: None,
        drawn: None,
        callback: Callback::Ready,
        buffers: Vec::new(),
      },
    );

    Ok(())
  }
}

impl Output {
  fn availability(&self, drawing: &Drawing) -> Result<Display, Never> {
    let logical = match self.logical {
      Some(configured) => configured,
      None => return Ok(Display::Waiting),
    };

    let Ok(spare) = spare_buffer(self);

    shown(self, drawing, logical, spare)
  }

  fn paint(
    &mut self,
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<Outputs>,
    drawing: &Drawing,
    memory: &mut impl SharedMemory,
  ) -> io::Result<()> {
    let logical = match self.logical {
      Some(matched_logical) => matched_logical,
      ::core::option::Option::None => return Ok(()),
    };
    let Ok(ready) = self.availability(drawing);

    match ready {
      Display::Dirty => self.paint_dirty(
        FramePaint {
          shm,
          hand,
          drawing,
          memory,
        },
        logical,
      ),
      Display::Ready | Display::Waiting => Ok(()),
    }
  }

  fn paint_dirty<Memory: SharedMemory>(
    &mut self,
    frame: FramePaint<'_, Memory>,
    logical: Size<i32>,
  ) -> io::Result<()> {
    let buffer = self.buffer(frame.shm, frame.hand, frame.drawing.size, frame.memory)?;

    buffer
      .memory
      .write_pixels(&frame.drawing.bytes)
      .run(frame.memory)?;
    buffer.use_by = Use::Compositor;

    let Ok(memory_buffer) = buffer.memory.buffer();
    let proxy = memory_buffer.clone();

    self.surface.attach(Some(&proxy), 0, 0);

    let Ok(destination) = logical.map(f64::from);
    let Ok(crop) =
      Rectangle::centered_cover(frame.drawing.size, destination, CropMinimum::OnePixel);

    self.viewport.set_source(
      crop.origin.x,
      crop.origin.y,
      crop.size.width,
      crop.size.height,
    );
    self.viewport.set_destination(logical.width, logical.height);
    self.surface.damage(0, 0, logical.width, logical.height);
    let Ok(()) = self.frame(frame.hand);
    self.surface.commit();
    self.remember(frame.drawing, logical)
  }

  fn frame(&mut self, hand: &QueueHandle<Outputs>) -> Result<(), Never> {
    match self.callback {
      Callback::Pending => {}
      Callback::Ready => {
        self.surface.frame(hand, self.registry_name);
        self.callback = Callback::Pending;
      }
    }

    Ok(())
  }

  fn remember(&mut self, drawing: &Drawing, logical: Size<i32>) -> io::Result<()> {
    match kept_frame(self, drawing, logical) {
      Ok(Kept::Updated) => Ok(()),
      Ok(Kept::Replace) => self.store_drawn(drawing, logical),
    }
  }

  fn store_drawn(&mut self, drawing: &Drawing, logical: Size<i32>) -> io::Result<()> {
    let Ok(description) = drawing.describing();

    self.drawn = Some(Presented {
      revision: drawing.revision,
      content: drawing.content,
      logical,
      description,
    });
    Ok(())
  }

  fn buffer(
    &mut self,
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<Outputs>,
    size: Size<u32>,
    memory: &mut impl SharedMemory,
  ) -> io::Result<&mut Buffer> {
    self.buffers.retain(|slot| match slot.use_by {
      Use::Client => slot.size == size,
      Use::Compositor => true,
    });

    match self
      .buffers
      .iter()
      .position(|slot| matches!(slot.use_by, Use::Client))
    {
      Some(index) => self.buffers.get_mut(index),
      None => {
        let frame = ShmBuffer::allocate(shm, hand, size, wl_shm::Format::Xrgb8888).run(memory)?;
        self.buffers.push(Buffer {
          memory: frame,
          size,
          use_by: Use::Client,
        });
        self.buffers.last_mut()
      }
    }
    .ok_or_else(|| io::Error::other("wallpaper buffer is unavailable"))
  }
}

enum Spare {
  Yes,
  No,
}

fn spare_buffer(output: &Output) -> Result<Spare, Never> {
  let Ok(limit) = console_core_number_conversion::index(BUFFERS_PER_OUTPUT);

  match Holds::from(output.buffers.len() < limit) {
    Holds::Yes => Ok(Spare::Yes),
    Holds::No => held_by_client(output),
  }
}

fn held_by_client(output: &Output) -> Result<Spare, Never> {
  Ok(
    match Holds::from(
      output
        .buffers
        .iter()
        .any(|slot| matches!(slot.use_by, Use::Client)),
    ) {
      Holds::Yes => Spare::Yes,
      Holds::No => Spare::No,
    },
  )
}

fn shown(
  output: &Output,
  drawing: &Drawing,
  logical: Size<i32>,
  spare: Spare,
) -> Result<Display, Never> {
  match (spare, output.drawn.as_ref()) {
    (Spare::No, _) => Ok(Display::Waiting),
    (Spare::Yes, None) => Ok(Display::Dirty),
    (Spare::Yes, Some(drawn)) => dirty_or_ready(output, drawing, logical, drawn),
  }
}

enum Changed {
  Yes,
  No,
}

fn dirty_or_ready(
  output: &Output,
  drawing: &Drawing,
  logical: Size<i32>,
  drawn: &Presented,
) -> Result<Display, Never> {
  Ok(
    match (
      {
        let Ok(answer) = changed(drawn, logical, drawing);

        answer
      },
      &output.callback,
      Holds::from(drawn.revision == drawing.revision),
    ) {
      (Changed::Yes, _, _) | (Changed::No, Callback::Ready, Holds::No) => Display::Dirty,
      (Changed::No, Callback::Ready, Holds::Yes) => Display::Ready,
      (Changed::No, Callback::Pending, _) => Display::Waiting,
    },
  )
}

fn changed(drawn: &Presented, logical: Size<i32>, drawing: &Drawing) -> Result<Changed, Never> {
  Ok(
    match (
      Holds::from(drawn.logical != logical),
      Holds::from(drawn.content != drawing.content),
    ) {
      (Holds::Yes, _) | (_, Holds::Yes) => Changed::Yes,
      (Holds::No, Holds::No) => Changed::No,
    },
  )
}

enum Holds {
  Yes,
  No,
}

impl From<bool> for Holds {
  fn from(holds: bool) -> Self {
    match holds {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

struct FramePaint<'a, Memory> {
  shm: &'a wl_shm::WlShm,
  hand: &'a QueueHandle<Outputs>,
  drawing: &'a Drawing,
  memory: &'a mut Memory,
}

enum Kept {
  Updated,
  Replace,
}

fn kept_frame(output: &mut Output, drawing: &Drawing, logical: Size<i32>) -> Result<Kept, Never> {
  Ok(match output.drawn.as_mut() {
    Some(shown) => match shown.content.cmp(&drawing.content) {
      std::cmp::Ordering::Equal => {
        shown.revision = drawing.revision;
        shown.logical = logical;
        Kept::Updated
      }
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Kept::Replace,
    },
    None => Kept::Replace,
  })
}

impl Drop for Output {
  fn drop(&mut self) {
    self.viewport.destroy();
    self.layer.destroy();
    self.surface.destroy();

    match self.source.version() {
      3.. => self.source.release(),
      _ => {}
    }
  }
}

delegate_dispatch!(Outputs: [wl_registry::WlRegistry: GlobalListContents] => QueueEvents);

impl HandleEvent<wl_registry::WlRegistry, GlobalListContents> for Outputs {
  fn event(
    state: &mut Self,
    registry: &wl_registry::WlRegistry,
    event: wl_registry::Event,
    _: &GlobalListContents,
    hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = console_operating_system::wayland::heard::registry(event);

    match heard {
      console_operating_system::wayland::heard::Registry::Global {
        name,
        version,
        interface,
      } => match interface.as_str() {
        "wl_output" => {
          let Ok(()) = state.add(registry, hand, OutputGlobal { name, version });
        }
        _ => {}
      },
      console_operating_system::wayland::heard::Registry::GlobalRemove { name } => {
        state.active.remove(&name);
      }
      console_operating_system::wayland::heard::Registry::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Outputs: [wl_output::WlOutput: u32] => QueueEvents);

impl HandleEvent<wl_output::WlOutput, u32> for Outputs {
  fn event(
    state: &mut Self,
    _: &wl_output::WlOutput,
    event: wl_output::Event,
    key: &u32,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (state.active.get_mut(key), event) {
      (Some(output), wl_output::Event::Name { name }) => output.name = name,
      _ => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Outputs: [zwlr_layer_surface_v1::ZwlrLayerSurfaceV1: u32] => QueueEvents);

impl HandleEvent<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, u32> for Outputs {
  fn event(
    state: &mut Self,
    layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    key: &u32,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = console_operating_system::wayland::heard::layer_surface(event);

    match heard {
      console_operating_system::wayland::heard::LayerSurface::Configure {
        serial,
        width,
        height,
      } => {
        layer.ack_configure(serial);

        match (
          state.active.get_mut(key),
          i32::try_from(width),
          i32::try_from(height),
        ) {
          (Some(output), Ok(width_2 @ 1..), Ok(height_2 @ 1..)) => {
            output.logical = Some(Size {
              width: width_2,
              height: height_2,
            });
          }
          _ => {}
        }
      }
      console_operating_system::wayland::heard::LayerSurface::Closed => {
        state.active.remove(key);
      }
      console_operating_system::wayland::heard::LayerSurface::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Outputs: [wl_callback::WlCallback: u32] => QueueEvents);

impl HandleEvent<wl_callback::WlCallback, u32> for Outputs {
  fn event(
    state: &mut Self,
    _: &wl_callback::WlCallback,
    _: wl_callback::Event,
    key: &u32,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match state.active.get_mut(key) {
      Some(output) => output.callback = Callback::Ready,
      None => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Outputs: [wl_buffer::WlBuffer: ()] => QueueEvents);

impl HandleEvent<wl_buffer::WlBuffer, ()> for Outputs {
  fn event(
    state: &mut Self,
    released: &wl_buffer::WlBuffer,
    _: wl_buffer::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    for slot in state
      .active
      .values_mut()
      .flat_map(|output| &mut output.buffers)
    {
      let Ok(buffer) = slot.memory.buffer();

      match ReleasedSlot::from(buffer == released) {
        ReleasedSlot::This => slot.use_by = Use::Client,
        ReleasedSlot::Other => {}
      }
    }

    Ok(())
  }
}

delegate_noop!(Outputs: ignore wl_compositor::WlCompositor);
delegate_noop!(Outputs: ignore wl_surface::WlSurface);
delegate_noop!(Outputs: ignore wl_region::WlRegion);
delegate_noop!(Outputs: ignore wl_shm::WlShm);
delegate_noop!(Outputs: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Outputs: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(Outputs: ignore wp_viewporter::WpViewporter);
delegate_noop!(Outputs: ignore wp_viewport::WpViewport);
