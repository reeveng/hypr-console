//! The panel the firmware lent, and the lines said on it.
//!
//! `console_kernel::screen` says where a character's dots go; this is the
//! edge that turns the address the firmware named into the pixels it draws
//! in, and keeps them where every line can reach them. They are kept in one
//! place behind the kernel's lock rather than handed along, because the last
//! thing to speak is a fault or a panic, and the processor hands those a
//! stack frame and nothing else.
//!
//! A fault does not wait for the lock. It may have interrupted the line that
//! holds it, and a kernel that hangs waiting to say why it stopped has said
//! nothing; the serial port, which has no lock, has the line either way.
//!
//! The pixels are written through volatile stores. The firmware's identity map is
//! still what the processor walks, and it covers the panel because the
//! firmware drew on it through the same map; when the kernel has page tables
//! of its own the panel is one of the things they will have to name.

use core::fmt::{self, Write};
use core::ops::Range;

use console_core_geometry::Size;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::locking::SpinLock;
use console_operating_system_consoleos::display::{
  FramebufferRegion, Panel, Pixels, Presentation, Screen, ScreenError,
};

use crate::firmware::Graphics;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
  Rendered(Panel),
  NothingLent,
  Rejected(ScreenError),
}

pub trait Display {
  fn open(&mut self, graphics: Option<Graphics>) -> Result<Opened, Never>;

  fn print(&mut self, line: fmt::Arguments<'_>) -> Result<(), Never>;

  fn reset(&mut self) -> Result<(), Never>;

  fn draw_frame<const WIDTH: usize>(
    &mut self,
    rows: &[[u32; WIDTH]],
  ) -> Result<Presentation, Never>;

  fn draw_monochrome_frame(
    &mut self,
    size: Size<u32>,
    pixels: &[[u8; 4]],
  ) -> Result<Presentation, Never>;

  fn draw_bitmap_rows<const WIDTH: usize>(
    &mut self,
    bitmap: &[[u32; WIDTH]],
    rows: Range<u64>,
  ) -> Result<Presentation, Never>;

  fn write_without_waiting(&mut self, text: fmt::Arguments<'_>) -> Result<(), Never>;
}

pub struct FirmwareDisplay;

impl FirmwareDisplay {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

#[must_use = "run on the display that owns the framebuffer"]
pub fn open<DisplayService: Display>(
  graphics: Option<Graphics>,
) -> impl Effect<Opened, Never, DisplayService> {
  move |display: &mut DisplayService| display.open(graphics)
}

#[must_use = "run on the display that owns the framebuffer"]
pub fn print<DisplayService: Display>(
  line: fmt::Arguments<'_>,
) -> impl Effect<(), Never, DisplayService> {
  move |display: &mut DisplayService| display.print(line)
}

#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn reset<DisplayService: Display>() -> impl Effect<(), Never, DisplayService> {
  DisplayService::reset
}

#[must_use = "run on the display that owns the framebuffer"]
pub fn draw_frame<DisplayService: Display, const WIDTH: usize>(
  rows: &[[u32; WIDTH]],
) -> impl Effect<Presentation, Never, DisplayService> {
  move |display: &mut DisplayService| display.draw_frame(rows)
}

#[must_use = "run on the display that owns the framebuffer"]
pub fn draw_monochrome_frame<DisplayService: Display>(
  size: Size<u32>,
  pixels: &[[u8; 4]],
) -> impl Effect<Presentation, Never, DisplayService> {
  move |display: &mut DisplayService| display.draw_monochrome_frame(size, pixels)
}

#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn draw_bitmap_rows<DisplayService: Display, const WIDTH: usize>(
  bitmap: &[[u32; WIDTH]],
  rows: Range<u64>,
) -> impl Effect<Presentation, Never, DisplayService> {
  move |display: &mut DisplayService| display.draw_bitmap_rows(bitmap, rows)
}

#[must_use = "run on the display that owns the framebuffer"]
pub fn write_without_waiting<DisplayService: Display>(
  text: fmt::Arguments<'_>,
) -> impl Effect<(), Never, DisplayService> {
  move |display: &mut DisplayService| display.write_without_waiting(text)
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "a fault and a panic are entered with a stack frame and nothing else, so the panel their line is drawn on can only be where the whole kernel can reach it; the lock serializes it"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "fault entry receives no driver context; the display lock serializes access to the installed boot framebuffer"
  )
)]
static SCREEN: Result<SpinLock<Option<Screen<'static>>>, Never> = SpinLock::new(None);

fn lock_screen() -> Result<console_kernel::locking::Guard<'static, Option<Screen<'static>>>, Never>
{
  let Ok(display) = SCREEN.as_ref().map_err(|never| *never);
  display.lock()
}

impl Display for FirmwareDisplay {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the validated GOP framebuffer is transferred to its exclusive display owner here"
    )
  )]
  fn open(&mut self, graphics: Option<Graphics>) -> Result<Opened, Never> {
    Ok(match graphics {
      Some(Graphics {
        base,
        pixels,
        panel,
      }) => {
        let region = FramebufferRegion {
          base,
          pixels: Pixels(pixels),
        };

        // SAFETY: GOP supplied the mapped framebuffer and its 32-bit pixel count.
        // This runs once and gives the display lock sole access to that range.
        match unsafe { Screen::from_framebuffer(region, panel) } {
          Ok(screen) => {
            let Ok(mut held) = lock_screen();
            *held = Some(screen);

            Opened::Rendered(panel)
          }
          Err(error) => Opened::Rejected(error),
        }
      }
      None => Opened::NothingLent,
    })
  }

  fn print(&mut self, line: fmt::Arguments<'_>) -> Result<(), Never> {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => match writeln!(screen, "{line}") {
        Ok(()) | Err(fmt::Error) => Ok(()),
      },
      None => Ok(()),
    }
  }

  fn reset(&mut self) -> Result<(), Never> {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => screen.reset(),
      None => Ok(()),
    }
  }

  fn draw_frame<const SIDE: usize>(
    &mut self,
    rows: &[[u32; SIDE]],
  ) -> Result<Presentation, Never> {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => screen.draw_frame(rows),
      None => Ok(Presentation::Skipped),
    }
  }

  fn draw_monochrome_frame(
    &mut self,
    size: Size<u32>,
    pixels: &[[u8; 4]],
  ) -> Result<Presentation, Never> {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => screen.draw_monochrome_frame(size, pixels),
      None => Ok(Presentation::Skipped),
    }
  }

  fn draw_bitmap_rows<const WORDS: usize>(
    &mut self,
    bitmap: &[[u32; WORDS]],
    rows: Range<u64>,
  ) -> Result<Presentation, Never> {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => screen.draw_bitmap_rows(bitmap, rows),
      None => Ok(Presentation::Skipped),
    }
  }

  fn write_without_waiting(&mut self, what: fmt::Arguments<'_>) -> Result<(), Never> {
    let Ok(display) = SCREEN.as_ref().map_err(|never| *never);
    let Ok(held) = display.try_lock();

    match held {
      Some(mut guard) => match guard.as_mut() {
        Some(screen) => match screen.write_fmt(what) {
          Ok(()) | Err(fmt::Error) => Ok(()),
        },
        None => Ok(()),
      },
      None => Ok(()),
    }
  }
}

#[cfg(feature = "consoleos")]
type Surfaces = [alloc::boxed::Box<[u32]>; 2];

#[cfg(feature = "consoleos")]
fn capture_size() -> Result<Option<Pixels>, Never> {
  let Ok(held) = lock_screen();
  held.as_ref().map(Screen::capture_pixels).transpose()
}

#[cfg(feature = "consoleos")]
#[doc = "Reserve one live and one saved surface at startup, each limited to 16 MiB."]
fn reserve_surfaces(Pixels(count): Pixels) -> Result<Option<Surfaces>, Never> {
  match count {
    1..=4_194_304 => {}
    _ => return Ok(None),
  }

  let Ok(length) = console_core_number_conversion::index(count);
  let mut pair: [alloc::vec::Vec<u32>; 2] = Default::default();

  for surface in &mut pair {
    let reserved = surface.try_reserve_exact(length.min(4_194_304));

    match reserved {
      Ok(()) => surface.resize(length.min(4_194_304), 0),
      Err(_unavailable) => return Ok(None),
    }
  }

  Ok(Some(pair.map(alloc::vec::Vec::into_boxed_slice)))
}

#[cfg(feature = "consoleos")]
#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn prepare_capture() -> impl Effect<Presentation, Never, FirmwareDisplay> {
  |_: &mut FirmwareDisplay| {
    let Ok(size) = capture_size();
    let Ok(surfaces) = match size {
      Some(count) => reserve_surfaces(count),
      None => return Ok(Presentation::Skipped),
    };
    let mut buffers = surfaces.into_iter().flatten();
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => screen.prepare_capture(move |_requested| Ok(buffers.next())),
      None => Ok(Presentation::Skipped),
    }
  }
}

#[cfg(feature = "consoleos")]
#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn capture(
  action: console_operating_system_consoleos::display::Capture,
) -> impl Effect<Presentation, Never, FirmwareDisplay> {
  move |_: &mut FirmwareDisplay| {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => screen.capture(action),
      None => Ok(Presentation::Skipped),
    }
  }
}

#[cfg(feature = "consoleos")]
#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn touch(
  tap: console_operating_system_consoleos::input::tablet::Raw,
) -> impl Effect<
  Option<console_operating_system_consoleos::input::tablet::Touch>,
  Never,
  FirmwareDisplay,
> {
  move |_: &mut FirmwareDisplay| {
    let Ok(held) = lock_screen();

    let screen = {
      let optional_screen = held.as_ref();

      match optional_screen {
        Some(matched_screen) => matched_screen,
        None => return Ok(None),
      }
    };

    let Ok(size) = screen.panel_size();
    let Ok(target) = tap.oriented(size);
    Ok(Some(target))
  }
}

#[cfg(feature = "consoleos")]
#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn headings() -> impl Effect<(), Never, FirmwareDisplay> {
  |_: &mut FirmwareDisplay| {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => {
        return screen.headings(["[ Wi-Fi ]", "[ Sound ]", "[ Battery ]", "[ Clock ]"]);
      }
      None => {}
    }

    Ok(())
  }
}

#[cfg(feature = "consoleos")]
#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn appearance(
  settings: console_operating_system_consoleos::display::Appearance,
) -> impl Effect<(), ScreenError, FirmwareDisplay> {
  move |_: &mut FirmwareDisplay| {
    let Ok(mut held) = lock_screen();
    let screen = held.as_mut().ok_or(ScreenError::InvalidFramebuffer)?;
    screen.appearance(settings)
  }
}

#[cfg(feature = "consoleos")]
#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn keypad() -> impl Effect<(), Never, FirmwareDisplay> {
  |_: &mut FirmwareDisplay| {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => screen.keypad(console_operating_system_consoleos::input::controls::LABELS),
      None => Ok(()),
    }
  }
}

#[cfg(feature = "consoleos")]
#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn exchange<'a>(
  other: &'a mut Screen<'static>,
) -> impl Effect<(), ScreenError, FirmwareDisplay> + 'a {
  move |_: &mut FirmwareDisplay| {
    let Ok(mut held) = lock_screen();
    let active = held.as_mut().ok_or(ScreenError::InvalidFramebuffer)?;
    let Ok(()) = active.reset();
    core::mem::swap(active, other);
    let Ok(()) = active.reset();
    Ok(())
  }
}
