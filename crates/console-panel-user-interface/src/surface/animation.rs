//! Wait for animation frames and update the device layer or the painted image.

use super::pictures::{picture_part, said_over};
use super::{Dirty, Moving, Panelled, Stale, State, nth};
use crate::page::WakeOutcome;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_shapes::{Clip, Pixels, Shape};
use console_draw_painting::Frame;
use console_draw_surface::standing::AnimationFrame;
use console_draw_surface::{Part, Surface, Visible};
use std::os::fd::AsFd;

pub(super) fn stirred(state: &State) -> Result<WakeOutcome, Never> {
  let Ok(page) = nth(&state.pages, state.here);

  Ok(match page.and_then(|page_2| page_2.stirs.as_ref()) {
    Some(stirs) => stirs(),
    None => WakeOutcome::AlreadyAwake,
  })
}

pub(super) fn wait_for_turn(
  waking: &crate::frames::WakeReceiver,
  timeout: Option<super::Duration>,
  clipboard: Option<std::os::fd::BorrowedFd<'_>>,
  surface: &mut Surface,
  was: (Dirty, Stale),
  pending: &mut crate::frames::FrameReceived,
) -> Result<(Dirty, Stale), console_draw_surface::SurfaceError> {
  let (mut dirty, mut stale) = was;
  let Ok(descriptor) = waking.descriptor();
  let waited = match clipboard {
    Some(ready) => surface.perform(Surface::wait(&[descriptor, ready], timeout)),
    None => surface.perform(Surface::wait(&[descriptor], timeout)),
  };
  waited?;
  let Ok(woken) = wait_for_turn_woken(waking, &mut dirty, &mut stale);

  match woken.frame {
    crate::frames::FrameReceived::Yes => *pending = crate::frames::FrameReceived::Yes,
    crate::frames::FrameReceived::No => {}
  }

  Ok((dirty, stale))
}

fn wait_for_turn_woken(
  waking: &crate::frames::WakeReceiver,
  dirty: &mut Dirty,
  stale: &mut Stale,
) -> Result<crate::frames::WakeState, Never> {
  let Ok(woken) = waking.state();

  match woken.rows {
    crate::frames::FrameReceived::Yes => *stale = Stale::Yes,
    crate::frames::FrameReceived::No => {}
  }

  match woken.card {
    crate::frames::FrameReceived::Yes => *dirty = Dirty::Yes,
    crate::frames::FrameReceived::No => {}
  }

  Ok(woken)
}

pub(super) fn paint_animation(
  surface: &mut Surface,
  panelled: &Panelled,
  logical: Size<u32>,
  dirty: Dirty,
  pending: &mut crate::frames::FrameReceived,
) -> Result<Dirty, console_draw_surface::SurfaceError> {
  let moved = match (*pending, dirty, &panelled.moving) {
    (crate::frames::FrameReceived::Yes, Dirty::No, Some(moving)) => moving,
    (crate::frames::FrameReceived::No, _, _)
    | (crate::frames::FrameReceived::Yes, Dirty::Yes, _)
    | (crate::frames::FrameReceived::Yes, Dirty::No, None) => {
      *pending = crate::frames::FrameReceived::No;

      return Ok(dirty);
    }
  };
  let Ok(available) = surface.animation_frame();

  match available {
    AnimationFrame::Waiting => return Ok(dirty),
    AnimationFrame::Ready => {}
  }

  *pending = crate::frames::FrameReceived::No;
  paint_moved(surface, logical, dirty, moved)
}

fn paint_moved(
  surface: &mut Surface,
  logical: Size<u32>,
  dirty: Dirty,
  moved: &Moving,
) -> Result<Dirty, console_draw_surface::SurfaceError> {
  let next = match repainted(surface, moved, logical) {
    Ok(Visible::Yes) => dirty,
    Ok(Visible::NotYet) => Dirty::Yes,
  };
  surface.perform(Surface::pace_animation())?;

  Ok(next)
}

fn repainted(
  surface: &mut Surface,
  moving: &Moving,
  logical: Size<u32>,
) -> Result<Visible, Never> {
  let Ok(device) = repaint_device(surface, moving);

  match device {
    Visible::Yes => return Ok(Visible::Yes),
    Visible::NotYet => {}
  }

  let Ok(painted) = crate::frames::with_current(
    &moving.of,
    moving.room,
    surface,
    |target, pixels, caption| repaint_layer(target, moving, logical, pixels, caption),
  );
  paint_visibility(painted)
}

fn repaint_device(surface: &mut Surface, moving: &Moving) -> Result<Visible, Never> {
  let frame = match crate::frames::device_frame(&moving.of) {
    Ok(Some(frame)) => frame,
    Ok(None) => return Ok(Visible::NotYet),
    Err(fault) => {
      console_core_logging::warn!("console-panel: borrowing a video frame: {fault}");
      let Ok(()) = retire_device(surface);
      return Ok(Visible::NotYet);
    }
  };

  present_device(surface, moving, frame)
}

fn present_device(
  surface: &mut Surface,
  moving: &Moving,
  frame: crate::frames::DeviceFrame,
) -> Result<Visible, Never> {
  let Ok(part) = picture_part(moving, frame.size);
  let imported = surface.present_dma_buf(
    part,
    console_draw_surface::DmaBufView {
      fd: frame.fd.as_fd(),
      size: frame.size,
      stride: frame.stride,
    },
  );

  match imported {
    Ok(Visible::Yes) => return Ok(Visible::Yes),
    Ok(Visible::NotYet) => {}
    Err(fault) => {
      console_core_logging::warn!("console-panel: importing the video frame: {fault}")
    }
  }

  let Ok(()) = retire_device(surface);
  Ok(Visible::NotYet)
}

fn repaint_layer(
  surface: &mut Surface,
  moving: &Moving,
  logical: Size<u32>,
  pixels: &Pixels,
  caption: &[String],
) -> Result<Visible, Never> {
  let Ok(size) = pixels.size();
  let Ok(part) = picture_part(moving, size);
  let Ok(picture) = console_core_shapes::Picture::rectangular(part.at, part.size, pixels);
  let Ok(local) = console_core_shapes::Picture::rectangular(Point::default(), part.size, pixels);
  let Ok(caption_here) = said_over(moving, &local, caption);

  match surface.perform(Surface::draw_layer(part, |target, buffer_size, _scale| {
    let _painted = console_draw_painting::over_picture(
      target,
      Frame {
        device: buffer_size,
        points: part.size,
      },
      local,
      &caption_here,
    );
    Ok(())
  })) {
    Ok(Visible::Yes) => return Ok(Visible::Yes),
    Ok(Visible::NotYet) => {
      let Ok(()) = surface.perform(Surface::clear_layer());
    }
    Err(fault) => {
      console_core_logging::warn!("console-panel: painting the video layer: {fault}");
      let Ok(()) = surface.perform(Surface::clear_layer());
    }
  }

  repaint_over(surface, moving, logical, (part, picture), caption)
}

fn repaint_over(
  surface: &mut Surface,
  moving: &Moving,
  logical: Size<u32>,
  (part, picture): (Part, console_core_shapes::Picture<&Pixels>),
  caption: &[String],
) -> Result<Visible, Never> {
  let Ok(caption_shapes) = said_over(moving, &picture, caption);
  let mut said = Vec::new();

  match caption_shapes.as_slice() {
    [] => {}
    [_, ..] => {
      said.push(Shape::Clip(Clip::To {
        at: part.at,
        size: part.size,
      }));
      said.extend(caption_shapes);
    }
  }

  Ok(
    match surface.perform(Surface::draw_over(part, |target, buffer_size, _scale| {
      let _painted = console_draw_painting::over_picture(
        target,
        Frame {
          device: buffer_size,
          points: logical,
        },
        picture,
        &said,
      );

      Ok(())
    })) {
      Ok(drawn) => drawn,
      Err(fault) => {
        console_core_logging::warn!("console-panel: the frame could not be repainted: {fault}");
        Visible::NotYet
      }
    },
  )
}

fn paint_visibility(painted: Option<Visible>) -> Result<Visible, Never> {
  Ok(match painted {
    Some(visible) => visible,
    None => Visible::Yes,
  })
}

fn retire_device(surface: &mut Surface) -> Result<(), Never> {
  let Ok(_retired) = crate::frames::set_device_target(None);

  surface.perform(Surface::clear_layer())
}
