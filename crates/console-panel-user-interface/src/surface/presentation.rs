//! Compose the panel's synchronous rendering decisions. A marker only touches
//! pixels. A rebuilt view replaces hit targets even when its pixels compare
//! equal. Only successful submission can advance the frame and acknowledge input.

use super::{
  Dirty, Dragged, KeyboardFocus, LocalPalette, PageVisit, Panelled, PointerFeedback, Redraw,
  TurnLayout, Turning, Viewport, accessibility, decorate_hover, frame_target, hover_marker_start,
  measured_now, media, observe_hover, pointer_feedback, record_position, redraw_card, shapes,
  tell,
};
use console_core_geometry::{Point, Size};
use console_core_iteration::RejectSome;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine::SingleEffectMachine;
use console_draw_surface::{SurfaceError, Visible};

#[derive(Clone, Copy)]
pub(super) struct Presentation<'a> {
  pub(super) layout: &'a TurnLayout,
  pub(super) visit: PageVisit,
  pub(super) room: i32,
  pub(super) marks: super::MeasuredMarks,
}

struct Scene {
  view: Panelled,
  hover: Option<PointerFeedback>,
  marker: Option<u32>,
}

impl Turning<'_> {
  pub(super) fn present(
    &mut self,
    presentation: Presentation<'_>,
  ) -> Result<accessibility::ViewChange, SurfaceError> {
    let Ok((pointer, feedback)) = observe_hover(
      &self.surface,
      &self.panelled,
      &self.state.rows,
      self.finger.as_ref(),
      &mut self.hover,
    );
    let Ok(cached) = self.reported.backdrop.reusable_marker();
    let Ok(request) = Redraw::requested(self.dirty, feedback, cached);
    let work = match LocalPalette::run(request.resolve(&mut self.palette)) {
      Ok(work) => work,
      Err(fault) => {
        console_core_logging::warn!("console-panel: loading theme: {fault}");
        Redraw::Rebuild
      }
    };

    match work {
      Redraw::Idle => Ok(accessibility::ViewChange::Unchanged),
      Redraw::Marker(marker) => self
        .repaint_marker(presentation.layout, marker)
        .map(|()| accessibility::ViewChange::Unchanged),
      Redraw::Rebuild => self.rebuild(presentation, pointer),
    }
  }

  fn repaint_marker(&mut self, layout: &TurnLayout, marker: u32) -> Result<(), SurfaceError> {
    let Ok(offset) = index(marker);
    self.panelled.shapes.truncate(offset);
    let Ok(hover) = self.hover.target();
    let wearing = self.palette.colors;
    let Ok(()) = decorate_hover(&mut self.panelled, &mut self.surface, (hover, &wearing));
    let indicator = match self.panelled.shapes.get(offset..) {
      Some(shapes) => shapes,
      None => &[],
    };
    let drawn = self
      .reported
      .backdrop
      .update(&mut self.surface, indicator)?;

    match drawn {
      Visible::Yes => Ok(()),
      Visible::NotYet => redraw_card(
        &mut self.surface,
        (&self.state, &self.panelled),
        (layout.target.logical, wearing, hover),
        &layout.card,
        self.reported,
      ),
    }
  }

  fn place_rows(&mut self, room: i32) -> Result<(), Never> {
    match self.finger.as_ref().map(|touch| touch.dragged) {
      Some(Dragged::Yes) => {}
      Some(Dragged::No) | None => {
        let Ok(scroll) = self.state.visible_scroll(Viewport {
          room,
          y: self.state.scroll,
        });
        self.state.scroll = scroll;
      }
    }

    Ok(())
  }

  fn scene(
    &mut self,
    presentation: &Presentation<'_>,
    pointer: Option<Point<i32>>,
  ) -> Result<Scene, Never> {
    let Ok(()) = self.place_rows(presentation.room);
    let Ok(measured) = measured_now(
      &self.state,
      &self.measured_tabs,
      &self.measured_rows,
      presentation.marks,
    );
    let wearing = &self.palette.colors;
    let Ok(mut view) = shapes(
      &self.state,
      &presentation.layout.card,
      self.fits,
      &measured,
      wearing,
    );
    let Ok(hover) = pointer_feedback(&view, &self.state.rows, pointer, self.finger.as_ref());
    let Ok(marker) = hover_marker_start(&view);
    let Ok(()) = decorate_hover(&mut view, &mut self.surface, (hover, wearing));
    let Ok(end) = fixed_index(view.shapes.len());
    let Ok(()) = self.state.edit_menu.paint(&mut view.shapes, wearing);
    let Ok(_painted) = self.hover.observe(hover);
    let Ok(count) = fixed_index(view.shapes.len());

    Ok(Scene {
      view,
      hover,
      marker: marker.reject(|_| count != end),
    })
  }

  fn rebuild(
    &mut self,
    presentation: Presentation<'_>,
    pointer: Option<Point<i32>>,
  ) -> Result<accessibility::ViewChange, SurfaceError> {
    let Ok(scene) = self.scene(&presentation, pointer);
    let layout = presentation.layout;
    let comparison =
      match (self.panelled.shapes == scene.view.shapes).then_some(frame_target::Scene::Same) {
        Some(same) => same,
        None => frame_target::Scene::Different,
      };
    let Ok(drawing) = frame_target::Frame::handle(
      self.frame,
      frame_target::Request::Display(layout.target, comparison),
    );
    let Ok(()) = self
      .reported
      .backdrop
      .prepare(drawing.effect.as_ref(), scene.marker);
    let Ok(()) = media::synchronize(
      &mut self.surface,
      self.panelled.moving.as_ref(),
      scene.view.moving.as_ref(),
      self.state.zoom.as_ref(),
    );
    self.panelled = scene.view;
    self.state.shown = self.panelled.moving.clone();
    let painted = drawing.effect.as_ref().map(|paint| paint.0);
    let ready = frame_target::Frame::submit(
      drawing,
      (&mut self.surface, &mut *self.reported),
      |(surface, report), target| {
        redraw_card(
          surface,
          (&self.state, &self.panelled),
          (target.logical, self.palette.colors, scene.hover),
          &layout.card,
          report,
        )
      },
    )?;
    self.frame = ready;
    let Ok(()) = self.acknowledge(presentation.visit, painted, layout.surface_size);
    self.dirty = Dirty::No;
    Ok(accessibility::ViewChange::Different)
  }

  fn acknowledge(
    &mut self,
    visit: PageVisit,
    painted: Option<frame_target::Target>,
    size: Size<i32>,
  ) -> Result<(), Never> {
    let Ok(pending) = self.reads.pending();
    let Ok(()) = pending.map_or_else(|| record_position(&self.state), |_| Ok(()));
    let presses = pending.map_or(self.reported.presses, |_| self.reported.told_presses);
    let Ok(keyboard) = self.surface.keyboard_focus();
    self.reported.keyboard = keyboard;
    let Ok(notification) = notification(
      visit,
      painted,
      (self.reported.told_presses, self.reported.told_keyboard),
      (presses, keyboard),
    );

    match notification {
      Some(count) => tell(
        &self.state,
        &self.panelled,
        (size.width, size.height),
        count,
        self.reported,
      ),
      None => Ok(()),
    }
  }
}

fn notification(
  visit: PageVisit,
  painted: Option<frame_target::Target>,
  last: (u64, KeyboardFocus),
  current: (u64, KeyboardFocus),
) -> Result<Option<u64>, Never> {
  Ok(match (visit, painted) {
    (PageVisit::Entering, _) | (_, Some(_)) => Some(current.0),
    (PageVisit::Continuing, None) => (last != current).then_some(current.0),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn descriptions_follow_page_entry_paint_and_acknowledged_input() {
    let last = (9, KeyboardFocus::Here);

    for visit in [PageVisit::Entering, PageVisit::Continuing] {
      for painted in [None, Some(frame_target::Target::EXAMPLE)] {
        for presses in [9, 10] {
          for focus in [KeyboardFocus::Here, KeyboardFocus::Elsewhere] {
            let current = (presses, focus);
            let Ok(update) = notification(visit, painted, last, current);
            let unchanged = (visit, painted, current) == (PageVisit::Continuing, None, last);
            assert_eq!(update, (!unchanged).then_some(presses));
          }
        }
      }
    }
  }
}
