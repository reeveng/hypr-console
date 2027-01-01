//! Resolve pointer feedback, presses and taps against the submitted targets.

use super::activation::{carried_out, sought, took};
use super::adjustments::{keep_adjustment, nudge_level, press_picker, slide, sought_under};
use super::animation::stirred;
use super::navigation::{apply_meaning, row_action, selectable_row, stood_on};
use super::pictures::panning;
use super::prompts::{cancel_confirmation, request_close, toggle_secret};
use super::{
  Card, CardModel, Down, Dragged, Framing, HitRegion, HitTarget, Lands, Leaving, PageHit,
  PanelHit, Panelled, PointerFeedback, RowHit, SearchFocus, Selection, State, Touch, TrackHit,
};
use crate::keys::Meaning;
use crate::page::{ActionOutcome, Beside, Row, WakeOutcome};
use console_core_color::palette::Wearing;
use console_core_controls::Press;
use console_core_geometry::{Containment, Point};
use console_core_highlight::Activation;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::toward_zero_i32;
use console_core_shapes::Covers;
use console_core_shapes::hover_indicator;
use console_draw_surface::PointerCursor;
use console_draw_surface::Surface;

pub(super) fn hit_test(touching: &[HitRegion], hit: Point<i32>) -> Result<Option<Lands>, Never> {
  let Ok(region) = hit_region(touching, hit);

  Ok(region.map(|region_2| region_2.lands))
}

fn hit_region(touching: &[HitRegion], hit: Point<i32>) -> Result<Option<HitRegion>, Never> {
  Ok(
    touching
      .iter()
      .find(|region| region.panel.covers(hit) == Ok(Covers::Yes))
      .copied(),
  )
}

pub(super) fn hover_region(
  view: &Panelled,
  rows: &[Row],
  pointer: Option<Point<i32>>,
) -> Result<Option<HitRegion>, Never> {
  Ok(pointer.and_then(|point| {
    let Ok(hit) = hit_region(&view.touching, point);

    hit.reject(|region| !match region.lands {
      Lands::Row(index) => {
        let Ok(selectable) = selectable_row(rows, index);

        selectable.is_some()
      }
      Lands::Answer(_)
      | Lands::Nudge { .. }
      | Lands::Else(_)
      | Lands::ButtonPress { .. }
      | Lands::Seek { .. }
      | Lands::Slider { .. }
      | Lands::Picker { .. }
      | Lands::Tab(_)
      | Lands::More(_)
      | Lands::Back
      | Lands::Reveal => true,
      Lands::Search => false,
    })
  }))
}

pub(super) fn pointer_feedback(
  view: &Panelled,
  rows: &[Row],
  pointer: Option<Point<i32>>,
  finger: Option<&Touch>,
) -> Result<Option<PointerFeedback>, Never> {
  use crate::frame::Frame;

  let Ok(over) = hover_region(view, rows, pointer);
  let region = match over {
    Some(region) => region,
    None => return Ok(None),
  };
  let Ok(touch) = feedback_input(finger);
  let input = match touch {
    Some(input) => input,
    None => return Ok(None),
  };
  let frame = Frame { pointer, input };
  pointer_response(frame, region)
}

fn feedback_input(finger: Option<&Touch>) -> Result<Option<crate::frame::Input<Lands>>, Never> {
  use crate::frame::Input;
  Ok(match finger {
    Some(touch) => touch.lands.map(Input::Pressed),
    None => Some(Input::Resting),
  })
}

fn pointer_response(
  frame: crate::frame::Frame<Lands>,
  region: HitRegion,
) -> Result<Option<PointerFeedback>, Never> {
  use crate::frame::Feedback;
  let Ok(feedback) = frame.response(Some(&region.lands));

  Ok(match feedback {
    Feedback::Hovered | Feedback::Pressed => Some(PointerFeedback { region, feedback }),
    Feedback::Idle | Feedback::Activated => None,
  })
}

pub(super) fn decorate_hover(
  view: &mut Panelled,
  surface: &mut Surface,
  (hover, wearing): (Option<PointerFeedback>, &Wearing),
) -> Result<(), Never> {
  let cursor = match hover {
    Some(pointer) => {
      let ink = match pointer.feedback {
        crate::frame::Feedback::Pressed => wearing.text,
        crate::frame::Feedback::Idle
        | crate::frame::Feedback::Hovered
        | crate::frame::Feedback::Activated => wearing.pink,
      };

      let Ok(indicator) = hover_indicator(
        pointer.region.panel.at,
        pointer.region.panel.size,
        (ink, wearing.night),
      );
      view.shapes.extend(indicator);

      PointerCursor::Hand
    }
    None => PointerCursor::Default,
  };

  surface.set_pointer_cursor(cursor)
}

pub(super) fn finger_down(
  state: &State,
  panelled: &Panelled,
  at: (f64, f64),
) -> Result<Down, Never> {
  let Ok(stirred) = stirred(state);

  match stirred {
    WakeOutcome::Woke => return Ok(Down::Woke),
    WakeOutcome::AlreadyAwake => {}
  }

  let Ok(across_at) = toward_zero_i32(at.0);
  let Ok(down_at) = toward_zero_i32(at.1);
  let Ok(lands) = hit_test(
    &panelled.touching,
    Point {
      x: across_at,
      y: down_at,
    },
  );
  let Ok(pans) = panning(
    state,
    panelled.moving.as_ref(),
    Point {
      x: across_at,
      y: down_at,
    },
  );

  Ok(Down::Touched(Touch {
    from: at,
    latest: at,
    scroll: state.scroll,
    dragged: Dragged::No,
    lands,
    picker_drag: None,
    pans,
  }))
}

pub(super) fn outside(card: &Card, hit: Point<i32>) -> Result<Covers, Never> {
  let Ok(bounds) = card.bounds();
  let Ok(inside) = bounds.contains(hit);
  Ok(match inside {
    Containment::Inside => Covers::No,
    Containment::Outside => Covers::Yes,
  })
}

pub(super) fn tapped(
  state: &mut State,
  lands: Option<Lands>,
  hit: Point<i32>,
  card: &Card,
) -> Result<ActionOutcome, Never> {
  let Ok(()) = state.reveal_focus();
  let rows = &state.rows;
  let model = &mut state.model;

  match lands.map(HitTarget::from) {
    Some(HitTarget::RowHit(target)) => target.tap(model, rows),
    Some(HitTarget::TrackHit(target)) => target.tap(model, rows, hit),
    Some(HitTarget::PageHit(target)) => target.tap(model, rows),
    Some(HitTarget::PanelHit(target)) => target.tap(model, rows),
    None => {
      let Ok(away) = outside(card, hit);
      tapped_stay(rows, model, away)
    }
  }
}

impl RowHit {
  pub(super) fn tap(self, model: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
    match self {
      Self::Row(landed) => {
        let Ok(focus) = selectable_row(rows, landed);
        Self::choose(model, rows, focus)
      }
      Self::Nudge { row, step } => {
        model.at = Some(row);
        model.beside = Beside::No;
        let Ok(moved) = nudge_level(rows, row, step, &mut model.adjustment);
        carried_out(model, rows, moved)
      }
      Self::Else(row) => {
        model.at = Some(row);
        let Ok(action) = row_action(Activation::At(row), model.at, Selection::Else);
        carried_out(model, rows, action)
      }
      Self::ButtonPress { row, which } => {
        model.pressing = Some((row, which));
        Self::choose(model, rows, Some(row))
      }
    }
  }

  pub(super) fn choose(
    model: &mut CardModel,
    rows: &[Row],
    focus: Option<u32>,
  ) -> Result<ActionOutcome, Never> {
    let at = match focus {
      Some(at) => at,
      None => return Ok(ActionOutcome::Stay),
    };
    model.at = Some(at);
    model.beside = Beside::No;
    let Ok(action) = row_action(Activation::At(at), model.at, Selection::Chose);
    carried_out(model, rows, action)
  }
}

impl TrackHit {
  pub(super) fn tap(
    self,
    model: &mut CardModel,
    rows: &[Row],
    hit: Point<i32>,
  ) -> Result<ActionOutcome, Never> {
    Ok(match self {
      Self::Seek { row, frame } => {
        model.at = Some(row);
        model.beside = Beside::No;

        let Ok(landed) = sought_under(rows, row, (hit, frame));

        let Ok(()) = tapped_for_seek(rows, model, row, landed);

        ActionOutcome::Stay
      }
      Self::Slider { row, frame } => {
        model.at = Some(row);
        model.beside = Beside::No;

        let on_the_track = Point {
          x: hit.x,
          y: frame.origin.y,
        };
        let Ok(_moved) = slide(
          rows,
          row,
          (Press::Tap(on_the_track), frame),
          &mut model.adjustment,
        );
        let Ok(()) = keep_adjustment(&mut model.adjustment);

        ActionOutcome::Stay
      }
      Self::Picker { row, frame } => {
        let on_the_picker = Point {
          x: hit.x,
          y: frame.origin.y,
        };
        let Ok(()) = press_picker(model, rows, row, (Press::Tap(on_the_picker), frame));

        ActionOutcome::Stay
      }
    })
  }
}

impl PageHit {
  pub(super) fn tap(self, model: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
    Ok(match self {
      Self::Tab(which) => {
        let Ok(()) = stood_on(model, which);

        ActionOutcome::Stay
      }
      Self::More(step) => {
        let Ok(_turned) = apply_meaning(model, Meaning::Tab(step), rows);

        ActionOutcome::Stay
      }
      Self::Search => {
        let Ok(()) = model.focus_search(SearchFocus::Input);

        ActionOutcome::Stay
      }
    })
  }
}

impl PanelHit {
  pub(super) fn tap(self, model: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
    match self {
      Self::Answer(which) => answered(model, rows, Activation::At(which)),
      Self::Back => Self::back(model, rows),
      Self::Reveal => {
        let Ok(()) = toggle_secret(model);
        Ok(ActionOutcome::Stay)
      }
    }
  }

  pub(super) fn back(model: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
    model.leaving = Leaving::No;

    Ok(match (model.framing, &model.asking, &model.sure) {
      (Framing::Window, Some(_), _) => return request_close(model),
      (_, None, None) => {
        let Ok(said) = apply_meaning(model, Meaning::Close, rows);
        let Ok(gone) = carried_out(model, rows, said);

        gone
      }
      (Framing::Card | Framing::Compact, Some(_), _) | (_, None, Some(_)) => {
        model.asking = None;
        let Ok(()) = cancel_confirmation(model);
        ActionOutcome::Stay
      }
    })
  }
}

fn tapped_for_seek(
  rows: &[Row],
  model: &mut CardModel,
  row: u32,
  landed: Option<f64>,
) -> Result<(), Never> {
  match landed {
    Some(fraction) => {
      let Ok(()) = sought(model, rows, row, fraction);
    }
    None => {}
  }

  Ok(())
}

fn tapped_stay(
  rows: &[Row],
  model: &mut CardModel,
  away: Covers,
) -> Result<ActionOutcome, Never> {
  Ok(match (away, &model.asking, &model.sure) {
    (Covers::No, _, _) => ActionOutcome::Stay,
    (Covers::Yes, Some(_), _) | (Covers::Yes, None, Some(_)) => {
      model.asking = None;
      let Ok(()) = cancel_confirmation(model);

      ActionOutcome::Stay
    }
    (Covers::Yes, None, None) => {
      let Ok(said) = apply_meaning(model, Meaning::Close, rows);
      let Ok(gone) = carried_out(model, rows, said);

      gone
    }
  })
}

pub(super) fn answered(
  state: &mut CardModel,
  rows: &[Row],
  activation: Activation<u32>,
) -> Result<ActionOutcome, Never> {
  let Ok(answer) = activation.resolve(|| state.sure.as_ref().map(|sure| sure.at), Some);

  match answer {
    Some(which) => took(state, rows, which),
    None => Ok(ActionOutcome::Stay),
  }
}
