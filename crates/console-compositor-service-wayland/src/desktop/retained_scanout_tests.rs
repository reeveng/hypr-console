//! Compare retained scanout buffers with an independently redrawn frame.

use super::{Desktop, OUTPUT, OutputMode, output, session_lock};
use crate::buffers::{Frame, PixelFormat};
use crate::popup::Shell;
use crate::presentation::{
  Cursor, FrameLayout, paint_region, paint_scanout, paint_scene, retained::RetainedScanout,
};
use console_compositor_core::WindowMode;
use console_compositor_core::input::Input;
use console_compositor_core::output::{DisplayScale, InvalidScale};
use console_compositor_layout::workspaces::{Request, WindowPlacement};
use console_core_effect::{Clock, LiveClock};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_screen_orientation::Transform;
use console_operating_system_linux::kms::Slot;
use console_wayland::protocols::xdg::shell::server::{xdg_surface, xdg_toplevel, xdg_wm_base};
use console_wayland::server::protocol::wl_surface;
use console_wayland::server::{Client, Display, DisplayHandle};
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

#[cfg_attr(
  dylint_lib = "explicit088_no_arriving_length",
  expect(
    explicit088_no_arriving_length,
    reason = "each caller constructs pixels for one of the fixed test frame layouts in this module"
  )
)]
fn test_pixels(layout: FrameLayout, fill: u8) -> Result<Vec<u8>, Never> {
  let Ok(length) = index(layout.pitch.saturating_mul(layout.extent.height));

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
    .create_resource::<wl_surface::WlSurface, _, Desktop>(handle, 4, ())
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
  let window = picture.id;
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

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the Wayland server requires shared client data and the test supplies an empty value"
  )
)]
fn client_connection(handle: &mut DisplayHandle) -> io::Result<(Client, UnixStream)> {
  let (connection, peer) = UnixStream::pair()?;
  let client = handle.insert_client(connection, Arc::new(()))?;

  Ok((client, peer))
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
    pitch: extent.width.saturating_mul(4),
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
      x: 100_i32.saturating_add(step),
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
