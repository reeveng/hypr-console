//! Compare retained scanout buffers with an independently redrawn frame.

use super::xwayland::Placement;
use super::{Desktop, OUTPUT, OutputMode, Presence, color::SurfaceColor, output, session_lock};
use crate::popup::Shell;
use crate::presentation::{
  Cursor, FrameLayout, paint_region, paint_scanout, paint_scene, retained::RetainedScanout,
};
use console_compositor_configuration::TilingAppearance;
use console_compositor_core::WindowMode;
use console_compositor_core::input::Input;
use console_compositor_core::output::{DisplayScale, InvalidScale};
use console_compositor_layout::workspaces::{Request, Visibility, WindowPlacement, WorkspaceId};
use console_compositor_wayland_buffers::{Frame, PixelFormat};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_effect_hosted::{Clock, LiveClock};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_screen_orientation::Transform;
use console_core_time::Duration;
use console_operating_system::kms::Slot;
use console_operating_system::wayland::protocols::xdg::shell::server::{
  xdg_surface, xdg_toplevel, xdg_wm_base,
};
use console_operating_system::wayland::server::protocol::{wl_buffer, wl_surface};
use console_operating_system::wayland::server::{Client, Display, DisplayHandle};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::io;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

const PACKED: FrameLayout = FrameLayout {
  extent: Size {
    width: 41,
    height: 68,
  },
  pitch: 164,
};
const PADDED: FrameLayout = FrameLayout {
  pitch: 167,
  ..PACKED
};
const HANDHELD: FrameLayout = FrameLayout {
  extent: Size {
    width: 1600,
    height: 2560,
  },
  pitch: 6400,
};

fn test_pixels(layout: FrameLayout, fill: u8) -> Result<Vec<u8>, Never> {
  let Ok(length) = index(layout.pitch.within_limits_multiply(layout.extent.height));

  Ok(vec![fill; length])
}

fn desktop(panel: Size<u32>, transform: Transform) -> io::Result<Desktop> {
  let Ok(mut desktop) = Desktop::new(OutputMode {
    size: panel,
    ..OUTPUT
  });
  let scale = match DisplayScale::from_percent(125) {
    Ok(scale) => scale,
    Err(InvalidScale::Zero) => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "scanout scale is zero",
      ));
    }
  };
  let Ok(()) = desktop.use_host_seat();
  let Ok(()) = desktop.request_output_settings(output::OutputSettings {
    per_output: BTreeMap::from([(
      "CONSOLE-1".to_owned(),
      output::OutputPreference {
        transform,
        scale: Some(scale),
        ..output::OutputPreference::default()
      },
    )]),
    ..output::OutputSettings::default()
  });

  Ok(desktop)
}

fn floating_window(
  desktop: &mut Desktop,
  client: &Client,
  handle: &DisplayHandle,
) -> io::Result<u64> {
  let surface = client
    .create_resource::<wl_surface::WlSurface, _, Desktop>(handle, 4, SurfaceColor::default())
    .map_err(io::Error::other)?;
  let base = client
    .create_resource::<xdg_wm_base::XdgWmBase, _, Desktop>(handle, 3, ())
    .map_err(io::Error::other)?;
  let shell = client
    .create_resource::<xdg_surface::XdgSurface, _, Desktop>(
      handle,
      3,
      Shell {
        surface: surface.clone(),
        base,
      },
    )
    .map_err(io::Error::other)?;
  let toplevel = client
    .create_resource::<xdg_toplevel::XdgToplevel, _, Desktop>(handle, 3, ())
    .map_err(io::Error::other)?;
  let Ok(()) = desktop.add_surface(&surface);
  desktop
    .add_window(surface, shell, toplevel)
    .map_err(|_| io::Error::other("could not register the test window"))?;
  floating_window_last_mut(desktop)
}

fn floating_window_last_mut(desktop: &mut Desktop) -> io::Result<u64> {
  let picture = desktop
    .windows
    .last_mut()
    .ok_or_else(|| io::Error::other("missing test window"))?;
  picture.frame = Some(Frame {
    size: Size {
      width: 2,
      height: 2,
    },
    pixels: [
      [12, 0, 0, 0xff],
      [0, 23, 0, 0xff],
      [0, 0, 34, 0xff],
      [45, 0, 67, 0xff],
    ]
    .as_flattened()
    .to_vec(),
    format: PixelFormat::Opaque,
  });
  let window = picture.managed.id;
  desktop
    .workspace_request(Request::Add {
      window,
      mode: WindowMode::Tiled,
    })
    .map_err(|_| io::Error::other("could not add the test window to a workspace"))?;

  Ok(window)
}

fn place(desktop: &mut Desktop, window: u64, area: Rectangle<i32>) -> io::Result<()> {
  desktop
    .workspace_request(Request::SetPlacement {
      window,
      placement: WindowPlacement::Floating(area),
    })
    .map_err(|_| io::Error::other("could not move the test window"))?;
  let Ok(()) = desktop.arranged();

  Ok(())
}

fn client_connection(handle: &mut DisplayHandle) -> io::Result<(Client, UnixStream)> {
  let (connection, peer) = UnixStream::pair()?;
  let client = handle.insert_client(connection, Arc::new(()))?;

  Ok((client, peer))
}

#[test]
fn pixel_updates_preserve_pending_visibility_and_still_request_drawing() -> io::Result<()> {
  use super::{Paint, SceneChange};
  use console_core_state_machine::batch::Batch;
  use console_operating_system::wayland::server::Resource;

  let mut scene = desktop(OUTPUT.size, Transform::Normal)?;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let _window = floating_window(&mut scene, &client, &handle)?;
  let Ok(()) = scene.arranged();
  let window = scene
    .windows
    .first()
    .ok_or_else(|| io::Error::other("no window"))?;
  let id = window.surface.id();
  let Ok(_children) = scene.apply_surface_state(&id);
  assert!(scene.change == Batch::Pending(SceneChange::Visibility));
  let Ok(()) = scene.refresh_output_surfaces();
  assert!(scene.change == Batch::Pending(SceneChange::Pixels));
  let Ok(()) = scene.begin_paint();
  assert!(scene.paint() == Ok(Paint::Current));
  let Ok(_children) = scene.apply_surface_state(&id);
  assert!(scene.change == Batch::Pending(SceneChange::Pixels));
  assert!(scene.paint() == Ok(Paint::Pending));
  let Ok(()) = scene.begin_paint();
  let Ok(()) = scene.cursor_moved();
  assert!(scene.change == Batch::Pending(SceneChange::Pixels));
  let Ok(target) = scene.surface_mut(&id);
  let input = target.ok_or_else(|| io::Error::other("no input surface"))?;
  input.cached_input = super::RegionUpdate::Set(None);
  let Ok(_children) = scene.apply_surface_state(&id);
  assert!(scene.change == Batch::Pending(SceneChange::Visibility));
  let Ok(()) = scene.refresh_output_surfaces();
  assert!(scene.change == Batch::Pending(SceneChange::Pixels));
  let Ok(slot) = scene.surface_mut(&id);
  let surface = slot.ok_or_else(|| io::Error::other("no surface"))?;
  surface.window_origin = Some(Point { x: 8, y: 4 });
  let Ok(_children) = scene.apply_surface_state(&id);
  assert!(scene.change == Batch::Pending(SceneChange::Visibility));

  Ok(())
}

#[test]
fn bar_pixels_preserve_output_membership_and_stationary_focus() -> io::Result<()> {
  use super::{Content, RegionUpdate, SceneChange};
  use crate::layer_shell::{LayerSurface, zwlr_layer_shell_v1::Layer};
  use console_core_geometry::{Bounds, PixelRegions};
  use console_core_state_machine::batch::Batch;
  use console_operating_system::wayland::protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1;
  use console_operating_system::wayland::server::Resource;

  let mut test = keyboard_scene()?;
  let scene = &mut test.scene;
  let bar = test
    .client
    .create_resource::<wl_surface::WlSurface, _, Desktop>(
      &test.handle,
      4,
      SurfaceColor::default(),
    )
    .map_err(io::Error::other)?;
  let wire = test
    .client
    .create_resource::<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, _, Desktop>(&test.handle, 4, ())
    .map_err(io::Error::other)?;
  let Ok(()) = scene.add_surface(&bar);
  let Ok(display) = scene.primary_display();
  let Ok(mut layer) = LayerSurface::new(
    wire,
    bar.clone(),
    Layer::Top,
    display.id,
    String::from("console-bar"),
  );
  layer
    .configure_bar()
    .map_err(|_| io::Error::other("bar settings"))?;
  scene
    .add_layer(layer)
    .map_err(|_| io::Error::other("add bar"))?;
  let Ok(()) = scene.arranged();
  let layer = scene
    .layers
    .last_mut()
    .ok_or_else(|| io::Error::other("missing bar"))?;
  layer
    .acknowledge(scene.serial)
    .map_err(|_| io::Error::other("bar configure"))?;
  attach_test_frame(scene, &bar)?;
  scene.arrangement = super::Arrangement::Pending;
  let Ok(()) = scene.arranged();
  let Ok(()) = scene.refresh_output_surfaces();
  let Ok(()) = scene.refresh_after_dispatch(2);
  let Ok(()) = scene.begin_paint();
  let serial = scene.serial;
  let Ok(pixel) = Bounds::new(0, 0, 1, 1);
  let id = bar.id();
  let Ok(found) = scene.surface_mut(&id);
  let slot = found.ok_or_else(|| io::Error::other("missing bar surface"))?;
  slot.cached = Content::Updated(Some(PixelRegions::One(pixel)));
  slot.cached_view = Some(slot.view);
  let Ok(_) = scene.apply_surface_state(&id);
  assert!(scene.change == Batch::Pending(SceneChange::Pixels));
  let Ok(()) = scene.refresh_output_surfaces();
  let Ok(()) = scene.refresh_after_dispatch(3);
  assert_eq!(scene.serial, serial);

  let Ok(found) = scene.surface_mut(&id);
  let slot = found.ok_or_else(|| io::Error::other("missing bar surface"))?;
  slot.cached = Content::Updated(Some(PixelRegions::One(pixel)));
  slot.cached_input = RegionUpdate::Set(None);
  let Ok(_) = scene.apply_surface_state(&id);
  assert!(scene.change == Batch::Pending(SceneChange::Visibility));
  let Ok(()) = scene.forget_surface(id);
  let Ok(()) = scene.arranged();
  assert!(scene.layers.is_empty());
  Ok(())
}

struct KeyboardScene {
  _server: Display<Desktop>,
  _peer: UnixStream,
  handle: DisplayHandle,
  client: Client,
  scene: Desktop,
  window: u64,
}

fn keyboard_scene() -> io::Result<KeyboardScene> {
  let mut scene = desktop(OUTPUT.size, Transform::Normal)?;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, peer) = client_connection(&mut handle)?;
  let window = floating_window(&mut scene, &client, &handle)?;
  scene
    .act(super::DesktopAction::Focus(window))
    .map_err(|_| io::Error::other("focus parent window"))?;
  let Ok(()) = scene.arranged();
  let Ok(()) = scene.input(Input::KeyboardEntered, 1);
  Ok(KeyboardScene {
    _server: server,
    _peer: peer,
    handle,
    client,
    scene,
    window,
  })
}

fn keyboard_target(scene: &Desktop) -> Result<Option<super::ObjectId>, Never> {
  use console_operating_system::wayland::server::Resource;

  Ok(scene.seat.as_ref().and_then(|seat| {
    let Ok(target) = seat.keyboard_focus();
    target.map(Resource::id)
  }))
}

fn attach_test_frame(scene: &mut Desktop, surface: &wl_surface::WlSurface) -> io::Result<()> {
  use console_operating_system::wayland::server::Resource;

  let Ok(slot) = scene.surface_mut(&surface.id());
  let target = slot.ok_or_else(|| io::Error::other("missing surface"))?;
  target.frame = Some(Frame {
    size: Size {
      width: 1,
      height: 1,
    },
    pixels: vec![0, 0, 0, 255],
    format: PixelFormat::Opaque,
  });
  Ok(())
}

fn associate_test_window(
  test: &mut KeyboardScene,
  placement: Placement,
  frame: Presence,
) -> io::Result<(u64, wl_surface::WlSurface)> {
  use super::xwayland::Association;
  use console_compositor_core::window::Identity;
  use console_operating_system::wayland::server::Resource;

  let scene = &mut test.scene;
  let surface = test
    .client
    .create_resource::<wl_surface::WlSurface, _, Desktop>(
      &test.handle,
      4,
      SurfaceColor::default(),
    )
    .map_err(io::Error::other)?;
  let Ok(()) = scene.add_surface(&surface);

  match frame {
    Presence::Present => attach_test_frame(scene, &surface)?,
    Presence::Absent => {}
  }

  let _old = scene
    .x11_surfaces
    .insert(surface.id(), Association::Pending(7));
  let Ok(()) = scene.commit_x11_serial(&surface.id(), &surface);
  let Ok(attached) = scene.associate_x11(
    &test.handle,
    7,
    42,
    &Identity::default(),
    WindowMode::Tiled,
    placement,
  );
  let id = attached.ok_or_else(|| io::Error::other("missing X11 window"))?;
  Ok((id, surface))
}

fn x11_frame_buffer(test: &KeyboardScene) -> io::Result<wl_buffer::WlBuffer> {
  use console_compositor_wayland_buffers::{Buffer, BufferSpec, Pool, PoolResource};
  use console_operating_system::wayland::server::protocol::wl_shm_pool;
  use console_operating_system_descriptors::memory;

  let descriptor = memory::fixed_size("x11-frame", 4)?;
  let pool = Pool::new(descriptor, 4).map_err(|_| io::Error::other("invalid test pool"))?;
  let resource = test
    .client
    .create_resource::<wl_shm_pool::WlShmPool, _, Desktop>(&test.handle, 1, pool)
    .map_err(io::Error::other)?;
  let spec = BufferSpec {
    offset: 0,
    width: 1,
    height: 1,
    stride: 4,
    format: PixelFormat::Opaque,
  };
  let buffer = Buffer::new(PoolResource(resource), spec)
    .map_err(|_| io::Error::other("invalid test buffer"))?;
  test
    .client
    .create_resource::<wl_buffer::WlBuffer, _, Desktop>(&test.handle, 1, buffer)
    .map_err(io::Error::other)
}

fn commit_x11_frame(test: &mut KeyboardScene, surface: &wl_surface::WlSurface) -> io::Result<()> {
  let wire = x11_frame_buffer(test)?;
  test
    .scene
    .attach(surface, Some(wire), Point { x: 0, y: 0 })
    .map_err(|_| io::Error::other("attach X11 frame"))?;
  test
    .scene
    .commit(surface, &test.handle)
    .map_err(|_| io::Error::other("commit X11 frame"))
}

#[test]
fn an_x11_window_with_pixels_before_association_takes_focus_on_mapping() -> io::Result<()> {
  let floating = check_x11_focus(None)?;
  assert_eq!(floating, None);
  Ok(())
}

fn dialog_area() -> Result<Rectangle<i32>, Never> {
  Ok(Rectangle {
    origin: Point { x: 2, y: 3 },
    size: Size {
      width: 20,
      height: 24,
    },
  })
}

#[test]
fn a_drawn_x11_dialog_takes_focus_and_returns_it_to_the_parent() -> io::Result<()> {
  let Ok(area) = dialog_area();
  let floating = check_x11_focus(Some(area))?;
  assert_eq!(floating, Some(area));
  Ok(())
}

#[test]
fn an_override_redirect_popup_keeps_focus_on_the_parent() -> io::Result<()> {
  let mut test = keyboard_scene()?;
  let Ok(area) = dialog_area();
  let Ok(previous) = keyboard_target(&test.scene);
  let (id, _) = associate_test_window(
    &mut test,
    Placement::OverrideRedirect(area),
    Presence::Present,
  )?;
  let Ok(()) = test.scene.arranged();
  let Ok(()) = test.scene.refresh_after_dispatch(2);
  assert_eq!(test.scene.workspaces.floating(id), Ok(Some(area)));
  assert_eq!(keyboard_target(&test.scene), Ok(previous));
  Ok(())
}

fn associate_before_frame(
  placement: Placement,
) -> io::Result<(KeyboardScene, u64, wl_surface::WlSurface)> {
  let mut test = keyboard_scene()?;
  let (id, surface) = associate_test_window(&mut test, placement, Presence::Absent)?;
  test
    .scene
    .commit(&surface, &test.handle)
    .map_err(|_| io::Error::other("empty X11 commit"))?;
  Ok((test, id, surface))
}

fn parent_area(test: &KeyboardScene) -> io::Result<Rectangle<i32>> {
  let Ok(parent) = test.scene.window_by_id(test.window);
  let window = parent.ok_or_else(|| io::Error::other("missing parent window"))?;
  Ok(window.managed.desired.area)
}

#[test]
fn undrawn_x11_dialogs_and_popups_leave_the_tiled_parent_in_place() -> io::Result<()> {
  let Ok(area) = dialog_area();

  for placement in [
    Placement::Managed(Some(area)),
    Placement::OverrideRedirect(area),
  ] {
    let mut test = keyboard_scene()?;
    let before = parent_area(&test)?;
    let (id, _) = associate_test_window(&mut test, placement, Presence::Absent)?;
    let Ok(()) = test.scene.arranged();
    let after = parent_area(&test)?;
    assert_eq!(after, before);
    assert_eq!(test.scene.workspaces.workspace_of(id), Ok(None));
    let Ok(state) = test.scene.x11_state(id, 42);
    assert_eq!(state.map(|(desired, _)| desired.area), None);
  }

  Ok(())
}

#[test]
fn ordinary_x11_windows_still_join_the_layout_before_their_first_frame() -> io::Result<()> {
  let (mut test, id, _) = associate_before_frame(Placement::Managed(None))?;
  let Ok(()) = test.scene.arranged();
  let Ok(workspace) = test.scene.workspaces.foreground();
  assert_eq!(test.scene.workspaces.workspace_of(id), Ok(Some(workspace)));
  assert_eq!(test.scene.workspaces.floating(id), Ok(None));
  Ok(())
}

#[test]
fn x11_dialogs_and_popups_float_on_the_first_frame_after_association() -> io::Result<()> {
  let Ok(area) = dialog_area();

  for placement in [
    Placement::Managed(Some(area)),
    Placement::OverrideRedirect(area),
  ] {
    let (mut test, id, surface) = associate_before_frame(placement)?;
    let Ok(()) = test.scene.arranged();
    assert_eq!(test.scene.workspaces.workspace_of(id), Ok(None));
    assert_eq!(test.scene.workspaces.floating(id), Ok(None));
    commit_x11_frame(&mut test, &surface)?;
    let Ok(()) = test.scene.arranged();
    let Ok(()) = test.scene.refresh_after_dispatch(2);
    assert_eq!(test.scene.workspaces.floating(id), Ok(Some(area)));
    let Ok(state) = test.scene.x11_state(id, 42);
    assert_eq!(state.map(|(desired, _)| desired.area), Some(area));
    let focused = match placement {
      Placement::Managed(_) => id,
      Placement::OverrideRedirect(_) => test.window,
    };
    assert_eq!(test.scene.focused_window(), Ok(Some(focused)));
  }

  Ok(())
}

#[test]
fn x11_floating_windows_keep_their_workspace_across_a_switch() -> io::Result<()> {
  let Ok(area) = dialog_area();
  let other = WorkspaceId::Number(core::num::NonZeroU32::MAX);

  for placement in [
    Placement::Managed(Some(area)),
    Placement::OverrideRedirect(area),
  ] {
    let (mut test, id, surface) = associate_before_frame(placement)?;
    test
      .scene
      .workspace_request(Request::Switch {
        workspace: other.clone(),
      })
      .map_err(|_| io::Error::other("switch before first frame"))?;
    let Ok(()) = test.scene.arranged();
    commit_x11_frame(&mut test, &surface)?;
    let scene = &mut test.scene;
    let Ok(()) = scene.arranged();
    let Ok(()) = scene.refresh_after_dispatch(2);
    assert_eq!(
      scene.workspaces.workspace_of(id),
      scene.workspaces.workspace_of(test.window)
    );
    assert_eq!(scene.workspaces.floating(id), Ok(Some(area)));
    assert_eq!(scene.window_visibility(id), Ok(Visibility::Hidden));
    assert_eq!(scene.active_workspace(), Ok(&other));
    assert_eq!(scene.focused_window(), Ok(None));
  }

  Ok(())
}

#[test]
fn a_late_x11_dialog_does_not_reopen_a_hidden_special_workspace() -> io::Result<()> {
  use console_compositor_layout::workspaces::SpecialWorkspace;

  let mut test = keyboard_scene()?;
  let Ok(area) = dialog_area();
  test
    .scene
    .workspace_request(Request::ToggleSpecial(SpecialWorkspace::Default))
    .map_err(|_| io::Error::other("open special workspace"))?;
  let (id, surface) =
    associate_test_window(&mut test, Placement::Managed(Some(area)), Presence::Absent)?;
  test
    .scene
    .workspace_request(Request::ToggleSpecial(SpecialWorkspace::Default))
    .map_err(|_| io::Error::other("hide special workspace"))?;
  commit_x11_frame(&mut test, &surface)?;
  let Ok(()) = test.scene.arranged();
  let special = WorkspaceId::Special(SpecialWorkspace::Default);
  assert_eq!(test.scene.workspaces.workspace_of(id), Ok(Some(&special)));
  assert_eq!(test.scene.workspaces.visible_special(), Ok(None));
  assert_eq!(test.scene.focused_window(), Ok(Some(test.window)));
  Ok(())
}

#[test]
fn later_x11_frames_preserve_a_moved_dialog() -> io::Result<()> {
  let Ok(area) = dialog_area();
  let (mut test, id, surface) = associate_before_frame(Placement::Managed(Some(area)))?;
  commit_x11_frame(&mut test, &surface)?;
  let moved = Rectangle {
    origin: Point { x: 7, y: 8 },
    ..area
  };
  place(&mut test.scene, id, moved)?;
  commit_x11_frame(&mut test, &surface)?;
  assert_eq!(test.scene.workspaces.floating(id), Ok(Some(moved)));
  Ok(())
}

#[test]
fn unmapping_x11_before_the_first_frame_discards_placement() -> io::Result<()> {
  let Ok(area) = dialog_area();
  let (mut test, id, surface) = associate_before_frame(Placement::Managed(Some(area)))?;
  let Ok(()) = test.scene.unmap_x11(id);
  commit_x11_frame(&mut test, &surface)?;
  assert_eq!(test.scene.workspaces.workspace_of(id), Ok(None));
  assert_eq!(test.scene.focused_window(), Ok(Some(test.window)));
  Ok(())
}

fn check_x11_focus(floating: Option<Rectangle<i32>>) -> io::Result<Option<Rectangle<i32>>> {
  use console_operating_system::wayland::server::Resource;

  let mut test = keyboard_scene()?;
  let Ok(focused) = keyboard_target(&test.scene);
  let previous = focused.ok_or_else(|| io::Error::other("missing initial focus"))?;
  let (id, wire) =
    associate_test_window(&mut test, Placement::Managed(floating), Presence::Present)?;
  let surface = wire.id();
  let scene = &mut test.scene;
  let Ok(()) = scene.arranged();
  let Ok(()) = scene.refresh_after_dispatch(2);
  let Ok(placed) = scene.workspaces.floating(id);
  assert_eq!(keyboard_target(scene), Ok(Some(surface)));
  assert_eq!(scene.focused_window(), Ok(Some(id)));
  let Ok(current) = scene.x11_state(id, 42);
  let activation = current.map(|(state, _)| state.activation);
  assert_eq!(activation, Some(super::Activation::Active));
  let Ok(()) = scene.unmap_x11(id);
  let Ok(()) = scene.refresh_after_dispatch(3);
  assert_eq!(keyboard_target(scene), Ok(Some(previous)));
  Ok(placed)
}

#[test]
fn a_picker_keeps_typing_and_routes_hardware_controls() -> io::Result<()> {
  use super::{KeyUse, Press};
  use crate::controller::Controller;
  use console_compositor_commands::{LockBehavior, RepeatMode, Shortcut};
  use console_input_event_devices::keys::KeyCode;
  use console_operating_system::wayland::server::Resource;
  use std::os::unix::net::SocketAddr;

  let mut test = keyboard_scene()?;
  let scene = &mut test.scene;
  let picker = picker_layer(scene, &test.client, &test.handle)?;
  attach_test_frame(scene, &picker)?;
  let Ok(()) = scene.refresh_after_dispatch(2);
  let keys = [
    KeyCode::KEY_VOLUMEUP,
    KeyCode::KEY_BRIGHTNESSDOWN,
    KeyCode::KEY_PLAYPAUSE,
    KeyCode::KEY_J,
  ];
  let shortcuts = keys.map(|key| Shortcut {
    code: key.0,
    held: 0,
    about: Box::from(""),
    repeating: RepeatMode::Once,
    locked: LockBehavior::Unlocked,
  });
  let address = SocketAddr::from_pathname("test-controller")?;
  let controller = Controller::register(Vec::from(shortcuts), address)
    .map_err(|_| io::Error::other("register test shortcuts"))?;
  let Ok(()) = scene.replace_controller(controller);

  for key in keys.into_iter().chain([KeyCode::KEY_VOLUMEUP]) {
    for press in [Press::Down, Press::Up] {
      let event = Input::Key {
        code: key.0,
        press,
        action: KeyUse::Client,
      };
      let Ok(()) = scene.input(event, 3);
    }
  }

  assert_eq!(keyboard_target(scene), Ok(Some(picker.id())));
  let Ok(delivery) = scene.shortcut_delivery();
  let (_, received) = delivery.ok_or_else(|| io::Error::other("missing controller"))?;
  assert_eq!(received.collect::<Vec<_>>(), [0, 1, 2, 0]);
  Ok(())
}

#[test]
fn a_picker_takes_focus_and_releases_the_opening_shortcut() -> io::Result<()> {
  use super::{Binding, Bindings, Chord, DesktopAction, KeyUse, Modifiers, Press, Target};
  use console_input_event_devices::keys::KeyCode;
  use console_operating_system::wayland::server::Resource;

  let mut test = keyboard_scene()?;
  let scene = &mut test.scene;
  let Ok(active) = scene.active_workspace();
  let workspace = active.clone();
  let chord = Chord {
    key: KeyCode::KEY_SPACE.0,
    modifiers: Modifiers::default(),
  };
  let action = Binding::Desktop(DesktopAction::ToggleFullscreen(Target::Focused));
  let Ok(()) = scene.replace_bindings(Bindings::from([(chord, action)]));
  let key = |press| Input::Key {
    code: chord.key,
    press,
    action: KeyUse::Client,
  };
  let Ok(()) = scene.input(key(Press::Down), 2);
  assert_eq!(
    scene.workspaces.fullscreen(&workspace),
    Ok(Some(test.window))
  );

  let Ok(focused) = keyboard_target(scene);
  let previous = focused.ok_or_else(|| io::Error::other("missing initial focus"))?;
  let picker = picker_layer(scene, &test.client, &test.handle)?;
  let Ok(()) = scene.refresh_after_dispatch(3);
  assert_eq!(keyboard_target(scene), Ok(Some(previous.clone())));
  attach_test_frame(scene, &picker)?;
  let Ok(()) = scene.refresh_after_dispatch(4);
  assert_eq!(keyboard_target(scene), Ok(Some(picker.id())));
  let Ok(()) = scene.input(key(Press::Up), 5);
  let Ok(()) = scene.forget_surface(picker.id());
  let Ok(()) = scene.refresh_after_dispatch(6);
  assert_eq!(keyboard_target(scene), Ok(Some(previous)));
  let Ok(()) = scene.input(key(Press::Down), 7);
  assert_eq!(scene.workspaces.fullscreen(&workspace), Ok(None));
  Ok(())
}

fn picker_layer(
  scene: &mut Desktop,
  client: &Client,
  handle: &DisplayHandle,
) -> io::Result<wl_surface::WlSurface> {
  use crate::layer_shell::{LayerSurface, zwlr_layer_shell_v1::Layer};
  use console_operating_system::wayland::protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1;

  let picker = client
    .create_resource::<wl_surface::WlSurface, _, Desktop>(handle, 4, SurfaceColor::default())
    .map_err(io::Error::other)?;
  let wire = client
    .create_resource::<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, _, Desktop>(handle, 4, ())
    .map_err(io::Error::other)?;
  let Ok(()) = scene.add_surface(&picker);
  let Ok(selected) = scene.selected_output();
  let output = selected.ok_or_else(|| io::Error::other("missing output"))?;
  let Ok(mut layer) = LayerSurface::new(
    wire,
    picker.clone(),
    Layer::Overlay,
    output,
    String::from("launcher"),
  );
  layer
    .configure_picker()
    .map_err(|_| io::Error::other("configure picker"))?;
  scene
    .add_layer(layer)
    .map_err(|_| io::Error::other("add picker"))?;
  Ok(picker)
}

#[test]
fn stationary_pointer_rechecks_changed_input_regions_and_released_grabs() -> io::Result<()> {
  use super::{Press, Region, RegionUpdate};
  use console_operating_system::wayland::server::Resource;

  let mut scene = desktop(OUTPUT.size, Transform::Normal)?;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let window = floating_window(&mut scene, &client, &handle)?;
  let area = Rectangle {
    origin: Point { x: 10, y: 10 },
    size: Size {
      width: 120,
      height: 100,
    },
  };
  place(&mut scene, window, area)?;
  let mapped = scene
    .windows
    .first()
    .ok_or_else(|| io::Error::other("no window"))?;
  let surface = mapped.surface.id();
  let focused = |desktop: &Desktop| {
    desktop.seat.as_ref().and_then(|seat| {
      let Ok(pointer) = seat.pointer_surface();

      pointer.map(Resource::id)
    })
  };
  let Ok(()) = scene.input(Input::PointerAt(Point { x: 30, y: 30 }), 1);
  let Ok(()) = scene.refresh_output_surfaces();
  let Ok(()) = scene.refresh_after_dispatch(2);
  assert_eq!(focused(&scene).as_ref(), Some(&surface));

  let serial = scene.serial;
  let Ok(_children) = scene.apply_surface_state(&surface);
  let Ok(()) = scene.refresh_after_dispatch(3);
  assert_eq!(scene.serial, serial);

  let Ok(exclude) = scene.surface_mut(&surface);
  let exclude_target = exclude.ok_or_else(|| io::Error::other("no surface"))?;
  exclude_target.cached_input = RegionUpdate::Set(Some(Region::default()));
  let Ok(_children) = scene.apply_surface_state(&surface);
  let Ok(()) = scene.refresh_after_dispatch(4);
  assert_eq!(focused(&scene), None);

  let Ok(restore) = scene.surface_mut(&surface);
  let restore_target = restore.ok_or_else(|| io::Error::other("no surface"))?;
  restore_target.cached_input = RegionUpdate::Set(None);
  let Ok(_children) = scene.apply_surface_state(&surface);
  let Ok(()) = scene.refresh_output_surfaces();
  let Ok(()) = scene.refresh_after_dispatch(5);
  assert_eq!(focused(&scene).as_ref(), Some(&surface));

  let button = |press| Input::Button { code: 0x110, press };
  let Ok(()) = scene.input(button(Press::Down), 6);
  let Ok(()) = scene.input(Input::PointerAt(Point { x: 300, y: 300 }), 7);
  let Ok(()) = scene.refresh_output_surfaces();
  let Ok(()) = scene.refresh_after_dispatch(8);
  assert_eq!(focused(&scene).as_ref(), Some(&surface));
  let Ok(()) = scene.input(button(Press::Up), 9);
  let Ok(()) = scene.refresh_after_dispatch(10);
  assert_eq!(focused(&scene), None);

  Ok(())
}

#[test]
#[ignore = "opt-in focus refresh benchmark with a stationary pointer"]
fn benchmark_stationary_focus() -> io::Result<()> {
  const TURNS: u32 = 50_000;
  let mut scene = desktop(OUTPUT.size, Transform::Normal)?;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;

  for _ in 0..16 {
    let _window = floating_window(&mut scene, &client, &handle)?;
  }

  let Ok(()) = scene.arranged();
  let Ok(()) = scene.input(Input::PointerAt(Point { x: 30, y: 30 }), 0);
  let Ok(()) = scene.refresh_output_surfaces();
  let Ok(()) = scene.refresh_after_dispatch(0);
  let Ok(full_clock) = LiveClock::started();

  for time in 0..TURNS {
    let Ok(()) = black_box(&mut scene).refresh_focus(time);
  }

  let Ok(full_elapsed) = full_clock.elapsed();
  let Ok(()) = scene.refresh_after_dispatch(0);
  let serial = scene.serial;
  let Ok(dispatch_clock) = LiveClock::started();

  for time in 0..TURNS {
    let Ok(()) = black_box(&mut scene).refresh_after_dispatch(time);
  }

  let Ok(dispatch_elapsed) = dispatch_clock.elapsed();
  assert_eq!(scene.serial, serial);
  let full = full_elapsed.as_secs_f64() * 1.0e9 / f64::from(TURNS);
  let dispatch = dispatch_elapsed.as_secs_f64() * 1.0e9 / f64::from(TURNS);
  println!(
    "16 windows, {TURNS} turns, unconditional {full:.2} ns, after dispatch {dispatch:.2} ns"
  );

  Ok(())
}

#[test]
fn direct_capture_requires_a_single_opaque_image_without_cursor() -> io::Result<()> {
  use crate::presentation::capture_source;

  let Ok(mut scene) = Desktop::new(OUTPUT);
  let Ok(()) = scene.use_host_seat();
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let _window = floating_window(&mut scene, &client, &handle)?;
  let Ok(()) = scene.arranged();
  let Ok(display) = scene.primary_display();
  let source = |desktop: &Desktop, cursor| {
    let Ok(result) = capture_source(desktop, display, cursor);

    result.is_some()
  };
  assert!(!source(&scene, Cursor::Hidden));
  let Ok(appearance) = TilingAppearance::borderless();
  let Ok(()) = scene.configure_tiling(appearance);
  let Ok(()) = scene.arranged();
  assert!(source(&scene, Cursor::Hidden));
  let window = scene
    .windows
    .first_mut()
    .ok_or_else(|| io::Error::other("no window"))?;
  let frame = window
    .frame
    .as_mut()
    .ok_or_else(|| io::Error::other("no pixels"))?;
  frame.size = display.geometry.pixels;
  let pixels = console_compositor_wayland_buffers::frame_pixels(frame.size)?;
  frame.pixels = pixels;
  assert!(source(&scene, Cursor::Hidden));
  let Ok(()) = scene.input(Input::PointerAt(Point { x: 50, y: 50 }), 1);
  assert!(!source(&scene, Cursor::Visible));
  assert!(source(&scene, Cursor::Hidden));

  scene.session = session_lock::Session::Abandoned(session_lock::Abandoned::AfterPresentation);
  assert!(!source(&scene, Cursor::Hidden));
  scene.session = session_lock::Session::Unlocked;
  assert!(source(&scene, Cursor::Hidden));

  let overlay = floating_window(&mut scene, &client, &handle)?;
  place(
    &mut scene,
    overlay,
    Rectangle {
      origin: Point { x: 12, y: 10 },
      size: Size {
        width: 120,
        height: 80,
      },
    },
  )?;
  assert!(!source(&scene, Cursor::Hidden));

  Ok(())
}

#[test]
fn removing_a_surface_cannot_redirect_a_cached_lookup() -> io::Result<()> {
  use console_operating_system::wayland::server::Resource;

  let mut scene = desktop(OUTPUT.size, Transform::Normal)?;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let create = || {
    client
      .create_resource::<wl_surface::WlSurface, _, Desktop>(&handle, 4, SurfaceColor::default())
      .map_err(io::Error::other)
  };
  let first = create()?;
  let second = create()?;
  let third = create()?;

  for wire in [&first, &second, &third] {
    let Ok(()) = scene.add_surface(wire);
  }

  let Ok(cached) = scene.surface_mut(&second.id());
  assert!(cached.is_some_and(|target| target.wire == second));
  let Ok(()) = scene.forget_surface(first.id());
  let Ok(shifted) = scene.surface_ref(&second.id());
  assert!(shifted.is_some_and(|target| target.wire == second));
  let Ok(writable) = scene.surface_mut(&second.id());
  assert!(writable.is_some_and(|target| target.wire == second));
  let Ok(()) = scene.forget_surface(second.id());
  let Ok(removed) = scene.surface_mut(&second.id());
  assert!(removed.is_none());
  let Ok(survivor) = scene.surface_ref(&third.id());
  assert!(survivor.is_some_and(|target| target.wire == third));

  Ok(())
}

#[test]
#[ignore = "opt-in Criterion software capture benchmark"]
fn benchmark_capture_rasterization() -> io::Result<()> {
  use criterion::{BatchSize, Criterion};

  let mut scene = desktop(OUTPUT.size, Transform::Normal)?;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let window = floating_window(&mut scene, &client, &handle)?;
  place(
    &mut scene,
    window,
    Rectangle {
      origin: Point { x: 16, y: 12 },
      size: Size {
        width: 440,
        height: 300,
      },
    },
  )?;
  let Ok(display) = scene.primary_display();
  let region = Rectangle {
    origin: Point { x: 148, y: 93 },
    size: Size {
      width: 160,
      height: 90,
    },
  };
  let layout = |extent: Size<u32>| FrameLayout {
    extent,
    pitch: extent.width.within_limits_multiply(4),
  };
  let whole = layout(display.geometry.pixels);
  let Ok(full_pixels) = test_pixels(whole, 0);
  let Ok(region_pixels) = test_pixels(layout(region.size), 0);
  let mut criterion = Criterion::default().without_plots().sample_size(50);
  let mut group = criterion.benchmark_group("compositor_capture_rasterization");
  let _full = group.bench_function("full_output", |bench| {
    bench.iter_batched_ref(
      || full_pixels.clone(),
      |pixels| paint_scene(&scene, display, black_box(pixels), whole, Cursor::Hidden),
      BatchSize::PerIteration,
    );
  });
  let _region = group.bench_function("160x90_region", |bench| {
    bench.iter_batched_ref(
      || region_pixels.clone(),
      |pixels| paint_region(&scene, display, black_box(pixels), region, Cursor::Hidden),
      BatchSize::PerIteration,
    );
  });
  group.finish();

  Ok(())
}

#[test]
fn alternating_buffers_repair_all_missed_window_damage_without_copying_the_whole_output()
-> io::Result<()> {
  let layout = PACKED;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let area = |origin| Rectangle {
    origin,
    size: Size {
      width: 6,
      height: 5,
    },
  };

  for transform in console_core_screen_orientation::EVERY {
    let mut desktop = desktop(layout.extent, transform)?;
    let window = floating_window(&mut desktop, &client, &handle)?;
    place(&mut desktop, window, area(Point { x: 2, y: 3 }))?;
    let Ok(display) = desktop.primary_display();
    let mut retained = RetainedScanout::default();
    let Ok(mut first) = test_pixels(layout, 0);
    let mut second = first.clone();
    let mut expected = first.clone();
    let mut scratch = Vec::new();

    for (buffer, slot) in [(&mut first, Slot::First), (&mut second, Slot::Second)] {
      retained.paint(&desktop, display, buffer, layout, slot)?;
      let tag = buffer
        .get_mut(..4)
        .ok_or_else(|| io::Error::other("missing first pixel"))?;
      tag.fill(0x5a);
    }

    for (origin, slot) in [
      (Point { x: 14, y: 11 }, Slot::First),
      (Point { x: 23, y: 19 }, Slot::Second),
      (Point { x: 10, y: 6 }, Slot::First),
    ] {
      place(&mut desktop, window, area(origin))?;
      let Ok(pictures) = desktop.pictures_on(display.id);
      assert!(pictures.iter().any(|picture| picture.area.origin == origin));
      let buffer = match slot {
        Slot::First => &mut first,
        Slot::Second => &mut second,
      };

      retained.paint(&desktop, display, buffer, layout, slot)?;
      paint_scanout(&desktop, display, &mut expected, layout, &mut scratch)?;
      let tag = expected
        .get_mut(..4)
        .ok_or_else(|| io::Error::other("missing first pixel"))?;
      tag.fill(0x5a);
      assert_eq!(*buffer, expected, "{transform:?}, {slot:?}");
    }
  }

  Ok(())
}

#[test]
fn retaining_a_stationary_cursor_leaves_it_alone_until_picture_damage_reaches_it()
-> io::Result<()> {
  let layout = PACKED;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let mut desktop = desktop(layout.extent, Transform::Normal)?;
  let window = floating_window(&mut desktop, &client, &handle)?;
  let area = |origin| Rectangle {
    origin,
    size: Size {
      width: 7,
      height: 7,
    },
  };
  place(&mut desktop, window, area(Point { x: 16, y: 26 }))?;
  let Ok(()) = desktop.input(Input::PointerAt(Point::default()), 0);
  let Ok(display) = desktop.primary_display();
  let mut retained = RetainedScanout::default();
  let Ok(mut output) = test_pixels(layout, 0);
  retained.paint(&desktop, display, &mut output, layout, Slot::First)?;
  let tag = output
    .get_mut(..4)
    .ok_or_else(|| io::Error::other("missing first pixel"))?;
  tag.fill(0x5a);

  place(&mut desktop, window, area(Point { x: 18, y: 30 }))?;
  retained.paint(&desktop, display, &mut output, layout, Slot::First)?;
  assert_eq!(output.get(..4), Some([0x5a; 4].as_slice()));

  place(&mut desktop, window, area(Point::default()))?;
  retained.paint(&desktop, display, &mut output, layout, Slot::First)?;
  let Ok(mut expected) = test_pixels(layout, 0);
  paint_scanout(&desktop, display, &mut expected, layout, &mut Vec::new())?;
  assert_eq!(output, expected);

  Ok(())
}

#[test]
fn shaking_the_builtin_arrow_leaves_the_fixed_plane_and_repairs_each_size() -> io::Result<()> {
  let layout = PACKED;
  let mut desktop = desktop(layout.extent, Transform::Normal)?;
  let Ok(display) = desktop.primary_display();
  let at = Point { x: 4, y: 6 };
  let Ok(()) = desktop.input(Input::PointerAt(at), 0);
  let Ok(plane) = desktop.plane_origin(display.id);
  assert!(matches!(plane, Some(Point { .. })));
  let mut retained = RetainedScanout::default();
  let Ok(mut actual) = test_pixels(layout, 0);
  retained.paint(&desktop, display, &mut actual, layout, Slot::First)?;
  let normal = actual.clone();

  for y in [36, -36] {
    let Ok(()) = desktop.input(Input::PointerBy(Point { x: 0, y }), 1);
  }

  let Ok(()) = desktop.advance_cursor(Duration::ZERO);
  assert_eq!(
    desktop.cursor_delay(Duration::ZERO),
    Ok(Some(Duration::from_millis(8)))
  );
  let Ok(()) = desktop.advance_cursor(Duration::from_millis(110));
  assert_eq!(desktop.cursor(), Ok(Some(at)));
  assert_eq!(desktop.plane_origin(display.id), Ok(None));
  let Ok(image) = desktop.cursor_image_on(display);
  assert!(matches!(
    image,
    super::CursorImage::Default(super::BuiltinCursor {
      pixels: Size {
        width: 19..,
        height: 27..
      },
      ..
    })
  ));
  retained.paint(&desktop, display, &mut actual, layout, Slot::First)?;
  assert_ne!(actual, normal);

  let settled = Duration::from_millis(600);
  let Ok(()) = desktop.advance_cursor(settled);
  assert_eq!(desktop.cursor_delay(settled), Ok(None));
  assert_eq!(desktop.plane_origin(display.id), Ok(plane));
  retained.paint(&desktop, display, &mut actual, layout, Slot::First)?;
  assert_eq!(actual, normal);
  Ok(())
}

#[test]
fn shaking_a_themed_arrow_scales_its_hotspot_and_pointer_leave_cancels_the_effect()
-> io::Result<()> {
  let mut desktop = desktop(PACKED.extent, Transform::Normal)?;
  desktop.arrow = Some(crate::cursor_theme::Arrow {
    frame: Frame {
      size: Size {
        width: 10,
        height: 10,
      },
      pixels: vec![0xff; 400],
      format: PixelFormat::Premultiplied,
    },
    hotspot: Point { x: 5, y: 5 },
  });
  let Ok(display) = desktop.primary_display();

  for y in [12, 48, 12] {
    let Ok(()) = desktop.input(Input::PointerAt(Point { x: 12, y }), 1);
  }

  let Ok(()) = desktop.advance_cursor(Duration::ZERO);
  let now = Duration::from_millis(110);
  let Ok(()) = desktop.advance_cursor(now);
  let Ok(image) = desktop.cursor_image_on(display);
  assert!(matches!(
    image,
    super::CursorImage::Themed(
      Rectangle {
        origin: Point { x: 0, y: 0 },
        size: Size {
          width: 24,
          height: 24
        }
      },
      _
    )
  ));

  let Ok(()) = desktop.input(Input::PointerLeft, 2);
  assert_eq!(desktop.cursor_delay(now), Ok(None));
  let Ok(()) = desktop.input(Input::PointerAt(Point { x: 12, y: 12 }), 3);
  let Ok(restored) = desktop.cursor_image_on(display);
  assert!(matches!(
    restored,
    super::CursorImage::Themed(
      Rectangle {
        size: Size {
          width: 10,
          height: 10
        },
        ..
      },
      _
    )
  ));
  Ok(())
}

#[test]
fn switching_cursor_planes_repairs_the_primary_and_lock_revokes_the_plane() -> io::Result<()> {
  let layout = PACKED;
  let mut desktop = desktop(layout.extent, Transform::Normal)?;
  let Ok(display) = desktop.primary_display();
  let Ok(()) = desktop.input(Input::PointerAt(Point::default()), 0);
  assert_eq!(desktop.plane_origin(display.id), Ok(Some(Point::default())));
  let mut retained = RetainedScanout::default();
  let Ok(mut actual) = test_pixels(layout, 0);
  let mut expected = actual.clone();

  for cursor in [Cursor::Visible, Cursor::Hidden, Cursor::Visible] {
    retained.primary_cursor = cursor;
    retained.paint(&desktop, display, &mut actual, layout, Slot::First)?;
    let Ok(()) = paint_scene(&desktop, display, &mut expected, layout, cursor);
    assert_eq!(actual, expected);
  }

  desktop.session = session_lock::Session::Abandoned(session_lock::Abandoned::AfterPresentation);
  assert_eq!(desktop.plane_origin(display.id), Ok(None));
  Ok(())
}

#[test]
fn each_buffer_repairs_its_own_cursor_and_repaints_on_lock() -> io::Result<()> {
  let layout = PADDED;

  for transform in [
    Transform::Degrees90,
    Transform::Degrees180,
    Transform::Degrees270,
  ] {
    let mut desktop = desktop(layout.extent, transform)?;
    let Ok(display) = desktop.primary_display();
    let Ok(mut first) = test_pixels(layout, 0x5a);
    let mut second = first.clone();
    let mut expected = first.clone();
    let mut scratch = Vec::new();
    let mut retained = RetainedScanout::default();

    for (slot, input) in [
      (Slot::First, Input::PointerAt(Point { x: 0, y: 1 })),
      (Slot::Second, Input::PointerAt(Point { x: 4, y: 3 })),
      (Slot::First, Input::PointerAt(Point { x: 20, y: 21 })),
      (Slot::Second, Input::PointerAt(Point { x: 90, y: 90 })),
      (Slot::First, Input::PointerLeft),
    ] {
      let expects_cursor = matches!(input, Input::PointerAt(_));
      let Ok(()) = desktop.input(input, 0);
      let Ok(cursor) = desktop.cursor_image_on(display);
      assert_eq!(desktop.plane_origin(display.id), Ok(None));
      assert_eq!(
        matches!(cursor, super::CursorImage::Default(_)),
        expects_cursor
      );
      let output = match slot {
        Slot::First => &mut first,
        Slot::Second => &mut second,
      };

      retained.paint(&desktop, display, output, layout, slot)?;
      paint_scanout(&desktop, display, &mut expected, layout, &mut scratch)?;
      assert_eq!(*output, expected, "{transform:?}, {slot:?}");
    }

    desktop.session =
      session_lock::Session::Abandoned(session_lock::Abandoned::AfterPresentation);
    paint_scanout(&desktop, display, &mut expected, layout, &mut scratch)?;
    retained.paint(&desktop, display, &mut second, layout, Slot::Second)?;
    retained.paint(&desktop, display, &mut first, layout, Slot::First)?;
    assert_eq!(first, expected);
    assert_eq!(second, expected);
  }

  Ok(())
}

#[test]
#[ignore = "opt-in cursor painting benchmark"]
fn benchmark_retained_cursor_on_rotated_handheld() -> io::Result<()> {
  const FRAMES: i32 = 96;
  let layout = HANDHELD;

  for transform in [Transform::Degrees90, Transform::Degrees270] {
    let mut desktop = desktop(layout.extent, transform)?;
    let Ok(display) = desktop.primary_display();
    let Ok(mut output) = test_pixels(layout, 0);
    let mut scratch = Vec::new();
    paint_scanout(&desktop, display, &mut output, layout, &mut scratch)?;

    let Ok(full_clock) = LiveClock::started();

    for x in 0..FRAMES {
      let Ok(()) = desktop.input(Input::PointerAt(Point { x, y: 10 }), 0);
      paint_scanout(
        &desktop,
        display,
        black_box(&mut output),
        layout,
        &mut scratch,
      )?;
    }

    let Ok(full_elapsed) = full_clock.elapsed();
    let full = full_elapsed.as_secs_f64() * 1000.0 / f64::from(FRAMES);
    let mut retained = RetainedScanout::default();
    retained.paint(&desktop, display, &mut output, layout, Slot::First)?;

    let Ok(partial_clock) = LiveClock::started();

    for x in 0..FRAMES {
      let Ok(()) = desktop.input(Input::PointerAt(Point { x, y: 10 }), 0);
      retained.paint(
        &desktop,
        display,
        black_box(&mut output),
        layout,
        Slot::First,
      )?;
    }

    let Ok(partial_elapsed) = partial_clock.elapsed();
    let partial = partial_elapsed.as_secs_f64() * 1000.0 / f64::from(FRAMES);

    println!(
      "{transform:?} full redraw {full:.4} milliseconds, retained {partial:.4} milliseconds"
    );
  }

  Ok(())
}

#[test]
#[ignore = "opt-in window painting benchmark"]
fn benchmark_retained_window_on_handheld() -> io::Result<()> {
  const FRAMES: i32 = 48;
  let layout = HANDHELD;
  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let region = |step: i32| Rectangle {
    origin: Point {
      x: 100_i32.within_limits_add(step),
      y: 120,
    },
    size: Size {
      width: 320,
      height: 180,
    },
  };

  for transform in [
    Transform::Normal,
    Transform::Degrees90,
    Transform::Degrees270,
  ] {
    let mut desktop = desktop(layout.extent, transform)?;
    let window = floating_window(&mut desktop, &client, &handle)?;
    let Ok(display) = desktop.primary_display();
    let Ok(mut output) = test_pixels(layout, 0);
    let mut scratch = Vec::new();
    place(&mut desktop, window, region(0))?;
    paint_scanout(&desktop, display, &mut output, layout, &mut scratch)?;

    let Ok(full_clock) = LiveClock::started();

    for step in 1..=FRAMES {
      place(&mut desktop, window, region(step))?;
      paint_scanout(
        &desktop,
        display,
        black_box(&mut output),
        layout,
        &mut scratch,
      )?;
    }

    let Ok(full_elapsed) = full_clock.elapsed();
    let full = full_elapsed.as_secs_f64() * 1000.0 / f64::from(FRAMES);
    place(&mut desktop, window, region(0))?;
    let mut retained = RetainedScanout::default();
    let Ok(mut other) = test_pixels(layout, 0);
    retained.paint(&desktop, display, &mut output, layout, Slot::First)?;
    retained.paint(&desktop, display, &mut other, layout, Slot::Second)?;
    let Ok(partial_clock) = LiveClock::started();

    for step in 1..=FRAMES {
      place(&mut desktop, window, region(step))?;
      let (buffer, slot) = match step.rem_euclid(2) {
        0 => (&mut output, Slot::First),
        _ => (&mut other, Slot::Second),
      };
      retained.paint(&desktop, display, black_box(buffer), layout, slot)?;
    }

    let Ok(partial_elapsed) = partial_clock.elapsed();
    let partial = partial_elapsed.as_secs_f64() * 1000.0 / f64::from(FRAMES);
    println!(
      "{transform:?} full window redraw {full:.4} milliseconds, retained {partial:.4} milliseconds"
    );
  }

  Ok(())
}

#[test]
fn refused_display_updates_preserve_the_repairs_due_on_each_slot() -> io::Result<()> {
  use crate::desktop::CursorImage;
  use crate::presentation::Audience;
  use console_core_geometry::{Bounds, PixelRegions};

  let server = Display::<Desktop>::new().map_err(io::Error::other)?;
  let mut handle = server.handle();
  let (client, _peer) = client_connection(&mut handle)?;
  let mut desktop = desktop(PACKED.extent, Transform::Normal)?;
  let window = floating_window(&mut desktop, &client, &handle)?;
  let area = Rectangle {
    origin: Point { x: 2, y: 3 },
    size: Size {
      width: 10,
      height: 10,
    },
  };
  place(&mut desktop, window, area)?;
  let Ok(display) = desktop.primary_display();
  let Ok(list) = desktop.display_list(display, Audience::Display);
  let preview = |retained: &RetainedScanout, slot, revision, damage| -> io::Result<_> {
    let Ok(mut next) = desktop.scene_revision(&list, CursorImage::Hidden);
    let super::Pictures::One(picture) = &mut next.pictures else {
      return Err(io::Error::other("expected one test window"));
    };
    picture.revision = revision;
    picture.damage = damage;
    let Ok(update) = retained.display_damage(next, display, CursorImage::Hidden, slot);
    Ok(update)
  };
  let mut retained = RetainedScanout::default();
  let Ok(full) = Bounds::new(0, 0, PACKED.extent.width, PACKED.extent.height);

  for slot in [Slot::First, Slot::Second] {
    let update = preview(&retained, slot, 1, None)?;
    assert_eq!(update.clip, Some(PixelRegions::One(full)));
    let Ok(()) = retained.submitted(update);
  }

  let Ok(pixel) = Bounds::new(0, 0, 1, 1);
  let Ok(opposite) = Bounds::new(1, 1, 2, 2);
  let damage = Some(PixelRegions::Pair([pixel, opposite]));
  let refused = preview(&retained, Slot::First, 2, damage)?;
  assert!(matches!(refused.clip, Some(PixelRegions::Pair(_))));
  assert_ne!(refused.clip, Some(PixelRegions::One(full)));
  let accepted = preview(&retained, Slot::First, 2, damage)?;
  assert_eq!(accepted.clip, refused.clip);
  let Ok(()) = retained.submitted(accepted);
  let other = preview(&retained, Slot::Second, 2, damage)?;
  assert_eq!(other.clip, refused.clip);
  let Ok(()) = retained.submitted(other);
  assert_eq!(preview(&retained, Slot::First, 2, damage)?.clip, None);
  assert_eq!(preview(&retained, Slot::Second, 2, damage)?.clip, None);
  Ok(())
}
