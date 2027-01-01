//! Submit card regions, layers and feedback to the drawing surface.

use super::opening::fixed_appearance;
use super::{
  Card, Framing, Opened, Panelled, PointerFeedback, Preparing, Reported, RowPresentation, State,
  feedback, first_drawn, prepared,
};
use console_core_color::palette::Wearing;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::Shape;
use console_draw_painting::Frame;
use console_draw_surface::standing::DrawingSender;
use console_draw_surface::{Part, Surface, Visible};

pub(super) fn card_region(card: &Card) -> Result<Part, Never> {
  let Ok(width) = fitted::<i32, u32>(card.width);
  let Ok(height) = fitted::<i32, u32>(card.height);
  Ok(Part {
    at: Point {
      x: card.x,
      y: card.y,
    },
    size: Size { width, height },
  })
}

pub(super) fn redraw_card(
  surface: &mut Surface,
  (state, panelled): (&State, &Panelled),
  (points, wearing, hover): (Size<u32>, Wearing, Option<PointerFeedback>),
  card: &Card,
  reported: &mut Reported,
) -> Result<(), console_draw_surface::standing::SurfaceError> {
  let Ok(()) = surface.resize(points);
  let Ok(part) = redraw_card_part(surface, state, panelled, card);

  let preparation = reported.preparation.take();
  let Ok(candidate) = match (&preparation, hover) {
    (Some(_), None) => fixed_appearance(state, points, wearing),
    (None, _) | (_, Some(_)) => Ok(None),
  };
  let Ok(rows) = fitted::<_, u64>(state.rows.len());
  let fixed =
    candidate.and_then(
      |appearance| match (&appearance.identity, state.row_presentation) {
        (prepared::Identity::Loading { .. }, RowPresentation::Rows) => None,
        (prepared::Identity::Loading { .. }, RowPresentation::Loading)
        | (prepared::Identity::Preview { .. }, _)
        | (prepared::Identity::Fixed(_), _) => Some(prepared::Fixed { appearance, rows }),
      },
    );
  let mut context = (surface, &mut reported.backdrop);
  let drawn = reported.first_frame.draw(
    &mut context,
    |(surface_2, backdrop), finished| {
      paint_card(
        surface_2,
        panelled,
        (points, part),
        (finished, preparation, fixed),
        backdrop,
      )
    },
    |(_surface, _backdrop)| crate::picker::mark_drawn(),
  );
  drawn?;
  let Ok(()) = first_drawn(rows);

  Ok(())
}

fn redraw_card_part(
  surface: &mut Surface,
  state: &State,
  panelled: &Panelled,
  card: &Card,
) -> Result<Option<Part>, Never> {
  let Ok(layer) = surface.layer_support();
  Ok(
    match (state.framing, state.opened, layer, &panelled.moving) {
      (Framing::Compact, Opened::No, console_draw_surface::LayerSupport::Available, _)
      | (Framing::Card, Opened::No, console_draw_surface::LayerSupport::Available, None) => {
        let Ok(region) = card_region(card);
        Some(region)
      }
      (Framing::Compact | Framing::Card, Opened::Expanded, _, _) => {
        let Ok(()) = surface.perform(Surface::clear_layer());
        None
      }
      (
        Framing::Compact | Framing::Card,
        Opened::No,
        console_draw_surface::LayerSupport::Unavailable,
        _,
      )
      | (Framing::Card, Opened::No, console_draw_surface::LayerSupport::Available, Some(_))
      | (Framing::Window, _, _, _) => None,
    },
  )
}

fn paint_card(
  surface: &mut Surface,
  panelled: &Panelled,
  (points, part): (Size<u32>, Option<Part>),
  (mut finished, preparation, fixed): (
    Option<DrawingSender>,
    Option<Preparing>,
    Option<prepared::Fixed>,
  ),
  backdrop: &mut feedback::Backdrop,
) -> Result<(), console_draw_surface::standing::SurfaceError> {
  match part {
    Some(region) => {
      let visible = paint_layer(
        surface,
        (region, panelled),
        (preparation, fixed),
        &mut finished,
        backdrop,
      )?;

      match visible {
        Visible::Yes => return Ok(()),
        Visible::NotYet => {}
      }
    }
    None => {}
  }

  let paint = |backdrop_3: &mut feedback::Backdrop, pixels: &mut [u8], device, _scale| {
    let frame = Frame { device, points };

    paint_with_feedback(
      backdrop_3,
      pixels,
      frame,
      feedback::Place::Window,
      &panelled.shapes,
    )
  };

  let draw = Surface::replace_with(finished, paint);

  console_draw_surface::Effect::run(draw, &mut (surface, backdrop))
}

fn paint_layer(
  surface: &mut Surface,
  (region, panelled): (Part, &Panelled),
  (preparation, fixed): (Option<Preparing>, Option<prepared::Fixed>),
  finished: &mut Option<DrawingSender>,
  backdrop: &mut feedback::Backdrop,
) -> Result<Visible, console_draw_surface::standing::SurfaceError> {
  match preparation {
    Some(ready) => ready.draw(surface, (region, panelled, fixed), finished),
    None => {
      let draw = Surface::replace_layer_on_backdrop_with(
        region,
        finished,
        |backdrop_2: &mut feedback::Backdrop, pixels, device, _scale| {
          let frame = Frame {
            device,
            points: region.size,
          };
          paint_with_feedback(
            backdrop_2,
            pixels,
            frame,
            feedback::Place::Layer(region),
            &panelled.shapes,
          )
        },
      );

      console_draw_surface::Effect::run(draw, &mut (surface, backdrop))
    }
  }
}

fn paint_with_feedback(
  backdrop: &mut feedback::Backdrop,
  pixels: &mut [u8],
  frame: Frame,
  place: feedback::Place,
  shapes: &[Shape],
) -> Result<(), Never> {
  match backdrop.paint(pixels, frame, place, shapes) {
    Ok(()) => {}
    Err(fault) => {
      pixels.fill(0);
      console_core_logging::warn!("console-panel: painting the card: {fault}");
    }
  }

  Ok(())
}

pub(super) fn paint_region(
  pixels: &mut [u8],
  device: Size<u32>,
  (part, shapes): (Part, &[Shape]),
) -> Result<(), Never> {
  let frame = Frame {
    device,
    points: part.size,
  };

  match console_draw_painting::onto_region(pixels, frame, shapes, part.at) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("console-panel: painting the card region: {fault}"),
  }

  Ok(())
}
