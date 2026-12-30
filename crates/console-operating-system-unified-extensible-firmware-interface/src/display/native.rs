//! Additional display operations needed by the installed session.
use super::{
  Effect, FirmwareDisplay, Never, Pixels, Presentation, Screen, ScreenError, lock_screen,
};

type Surfaces = [alloc::boxed::Box<[u32]>; 2];

fn capture_size() -> Result<Option<Pixels>, Never> {
  let Ok(held) = lock_screen();
  held.as_ref().map(Screen::capture_pixels).transpose()
}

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

#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn button(
  page: console_application_native_launcher::desktop::Page,
  touch: console_operating_system_consoleos::input::tablet::Touch,
) -> impl Effect<Option<console_application_native_launcher::desktop::Press>, Never, FirmwareDisplay>
{
  move |_: &mut FirmwareDisplay| {
    let Ok(held) = lock_screen();
    let Ok(active) = held.as_ref().map(Screen::graphics).transpose();

    match active {
      Some(Presentation::Presented) => page.hit(touch.position),
      Some(Presentation::Skipped) | None => Ok(None),
    }
  }
}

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

#[must_use = "run on the display that owns the framebuffer"]
pub(crate) fn headings() -> impl Effect<(), Never, FirmwareDisplay> {
  |_: &mut FirmwareDisplay| {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => {
        let Ok(size) = screen.text_size();
        let Ok(headings) = console_application_native_launcher::desktop::text_tabs(size);
        return screen.headings(headings);
      }
      None => {}
    }

    Ok(())
  }
}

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

#[must_use = "collect the physical span touched since the last publication"]
pub(crate) fn damage() -> impl Effect<core::ops::Range<u64>, Never, FirmwareDisplay> {
  |_: &mut FirmwareDisplay| {
    let Ok(mut held) = lock_screen();

    match held.as_mut() {
      Some(screen) => screen.take_damage(),
      None => Ok(0..0),
    }
  }
}
