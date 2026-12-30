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
  move |display: &mut DisplayService| Display::print(display, line)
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
        channels,
      }) => {
        let region = FramebufferRegion {
          base,
          pixels: Pixels(pixels),
        };

        // SAFETY: GOP or the fixed Q35 viewer supplies the mapped framebuffer
        // and its 32-bit pixel count. The display lock owns the sole writer.
        // SAFETY REVIEW: owner=firmware display | bounds=validated framebuffer extent and panel stride | lifetime=while screen retains exclusive mapping | synchronization=screen lock serializes installation and writes
        match unsafe { Screen::from_framebuffer(region, panel) } {
          Ok(mut screen) => {
            let Ok(()) = screen.channels(channels);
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

#[cfg(feature = "installed-generation")]
mod native;
#[cfg(feature = "installed-generation")]
pub(crate) use native::*;

use console_application_native_launcher::{
  desktop::{self, Paint},
  output::{Mode, Output},
};

use console_application_native_launcher::desktop::Page;

enum Layer {
  Home,
  Panel,
  Content,
}

impl Layer {
  fn for_command(command: &Paint<'_>) -> Result<Self, Never> {
    Ok(match command {
      Paint::Open(Page::Home) => Layer::Home,
      Paint::Modal(_) => Layer::Panel,
      Paint::Open(_)
      | Paint::Highlight { .. }
      | Paint::Actions(_)
      | Paint::Field(_)
      | Paint::Guide(_)
      | Paint::Number(_)
      | Paint::Format(_) => Layer::Content,
    })
  }
}

fn draw_native(
  screen: &mut Screen<'_>,
  command: Paint<'_>,
) -> Result<desktop::Presentation, Never> {
  let Ok(layer) = Layer::for_command(&command);
  let Ok(shown) = desktop::paint(command).run(
    &mut console_operating_system_consoleos::display::Frame(screen),
  );

  match (layer, shown) {
    (Layer::Panel | Layer::Home, desktop::Presentation::Discarded) => {
      let Ok(()) = screen.reset();
    }
    (Layer::Panel, desktop::Presentation::Presented) => {
      let Ok(()) = screen.cover_page();
    }
    (Layer::Home, desktop::Presentation::Presented) | (Layer::Content, _) => {}
  }

  Ok(shown)
}

impl Output for FirmwareDisplay {
  const MODE: Mode = crate::generation::MODE;

  fn paint(&mut self, command: Paint<'_>) -> Result<desktop::Presentation, Never> {
    match Self::MODE {
      Mode::Preview => return Ok(desktop::Presentation::Discarded),
      Mode::Desktop => {}
    }

    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => draw_native(screen, command),
      None => Ok(desktop::Presentation::Discarded),
    }
  }

  fn print(&mut self, text: fmt::Arguments<'_>) -> Result<(), Never> {
    Display::print(self, text)
  }

  fn detail(&mut self, event: fmt::Arguments<'_>) -> Result<(), Never> {
    crate::input::detail(event)
  }
}
