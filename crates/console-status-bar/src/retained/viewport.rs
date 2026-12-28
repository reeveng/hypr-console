//! Bound the work sent to layout, hit testing and the retained painter.

use console_compositor::{Workspace, WorkspaceKind};
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use std::borrow::Cow;

use crate::arrangement::Widget;
use crate::measuring::every;
use crate::preferences::{Placement, Preferences};
use crate::showing::{self, Fitting, Slot};
use crate::state::BarState;

#[doc = "Maximum number of buttons before even empty labels overflow."]
fn capacity(room: Size<u32>, placement: Placement, fitting: Fitting) -> Result<u32, Never> {
  let (space, step) = match placement {
    Placement::Top | Placement::Bottom => (
      room.width,
      fitting
        .pad
        .within_limits_add(fitting.margin)
        .within_limits_multiply(2),
    ),
    Placement::Left | Placement::Right => (room.height, fitting.deep),
  };

  match step {
    0 => Ok(u32::MAX),
    _ => Ok(space.within_limits_divide(step)),
  }
}

#[doc = "Keep enough regular workspaces to trigger the normal overflow rule"]
#[doc = "(only the focused workspace survives). This also bounds the snapshot"]
#[doc = "compared and copied by the painter on each change."]
pub fn visible_state(
  state: &BarState,
  placement: Placement,
  fitting: Fitting,
  room: Size<u32>,
) -> Result<Cow<'_, BarState>, Never> {
  let Ok(limit) = capacity(room, placement, fitting);
  let Ok(sample) = index(limit.within_limits_add(1));

  match state.workspaces.len().cmp(&sample) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => return Ok(Cow::Borrowed(state)),
    std::cmp::Ordering::Greater => {}
  }

  let mut workspaces: Vec<_> = state
    .workspaces
    .iter()
    .reject(|workspace| WorkspaceKind::of(&workspace.named) == Ok(WorkspaceKind::Special))
    .take(sample)
    .cloned()
    .collect();

  match workspaces.len().cmp(&sample) {
    std::cmp::Ordering::Less => return Ok(Cow::Borrowed(state)),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {}
  }

  let Ok(front) = missing_front(state, &workspaces);
  workspaces.extend(front.cloned());

  Ok(Cow::Owned(BarState {
    workspaces,
    front: state.front,
    readings: state.readings.clone(),
    bell: state.bell.clone(),
    music: state.music.clone(),
    clock: state.clock.clone(),
    panels: state.panels.clone(),
    resources: state.resources,
  }))
}

fn missing_front<'a>(
  state: &'a BarState,
  shown: &[Workspace],
) -> Result<Option<&'a Workspace>, Never> {
  let id = match state
    .front
    .reject(|id| shown.iter().any(|one| one.id == *id))
  {
    Some(id) => id,
    None => return Ok(None),
  };

  Ok(
    match state.workspaces.binary_search_by_key(&id, |one| one.id) {
      Ok(position) => state.workspaces.get(position),
      Err(_not_sorted) => state.workspaces.iter().find(|one| one.id == id),
    },
  )
}

#[doc = "Constructed by the content worker. Only the screen dimensions can"]
#[doc = "change independently of this snapshot's placement, order and thickness."]
#[derive(Default)]
pub struct AppletSlots {
  placement: Placement,
  thickness: crate::preferences::Thickness,
  fixed: Vec<(Widget, Slot)>,
  ordinary: Vec<(Widget, Slot)>,
  runs: Vec<Run>,
  subset: Option<(Size<u32>, Vec<(Widget, Slot)>)>,
}

#[doc = "Adjacent indicators with the same label cost the same. Measure once"]
#[doc = "and skip the rest of the run as soon as the first one cannot fit."]
struct Run {
  width: u32,
  count: u64,
}

impl AppletSlots {
  pub fn new(all: Vec<(Widget, Slot)>, preferences: &Preferences) -> Result<Self, Never> {
    let Ok(fitting) = Fitting::for_thickness(preferences.thickness);
    Self::measured_by(all, preferences, |slot| {
      let Ok(measured) = every(std::slice::from_ref(slot), fitting);
      showing::group(&measured, fitting)
    })
  }

  fn measured_by(
    all: Vec<(Widget, Slot)>,
    preferences: &Preferences,
    width_of: impl Fn(&Slot) -> Result<u32, Never>,
  ) -> Result<Self, Never> {
    let Ok(positioned) = preferences.positioned_applets();
    let (fixed, mut ordinary): (Vec<_>, Vec<_>) =
      all.into_iter().partition(|(widget, _)| match widget {
        Widget::Applet(id) => positioned.contains(id),
        Widget::BuiltIn(_) | Widget::Settings(_) | Widget::Resource(_) => true,
      });
    ordinary.sort_by(|a, b| a.0.cmp(&b.0));
    let runs = match preferences.placement {
      Placement::Top | Placement::Bottom => ordinary
        .chunk_by(|a, b| a.1.spans == b.1.spans)
        .flat_map(|run| {
          let (_, slot) = run.first()?;
          let Ok(width) = width_of(slot);
          let Ok(count) = fixed_index(run.len());
          Some(Run { width, count })
        })
        .collect(),
      Placement::Left | Placement::Right => Vec::new(),
    };

    Ok(Self {
      placement: preferences.placement,
      thickness: preferences.thickness,
      fixed,
      ordinary,
      runs,
      subset: None,
    })
  }

  pub fn count(&self) -> Result<u64, Never> {
    fixed_index(self.fixed.len().within_limits_add(self.ordinary.len()))
  }

  pub fn for_room(&mut self, room: Size<u32>) -> Result<&[(Widget, Slot)], Never> {
    let Ok(fitting) = Fitting::for_thickness(self.thickness);
    let Ok(limit) = capacity(room, self.placement, fitting);
    let Ok(bound) = index(limit);

    match (self.fixed.is_empty(), self.ordinary.len() <= bound) {
      (true, true) => Ok(&self.ordinary),
      (false, _) | (true, false) => self.cached(room, limit),
    }
  }

  fn cached(&mut self, room: Size<u32>, limit: u32) -> Result<&[(Widget, Slot)], Never> {
    match Equality::from(self.subset.as_ref().is_some_and(|(size, _)| *size == room)) {
      Equality::Equal => {}
      Equality::Unequal => {
        let Ok(kept) = self.candidates(room, limit);
        self.subset = Some((room, kept));
      }
    }

    Ok(match &self.subset {
      Some((_, slots)) => slots,
      None => &self.ordinary,
    })
  }

  fn candidates(&self, room: Size<u32>, limit: u32) -> Result<Vec<(Widget, Slot)>, Never> {
    let mut kept = self.fixed.clone();

    match self.placement {
      Placement::Left | Placement::Right => {
        let Ok(bound) = index(limit);
        kept.extend(self.ordinary.iter().take(bound).cloned());
      }
      Placement::Top | Placement::Bottom => {
        let Ok(()) = self.horizontal(room.width, &mut kept);
      }
    }

    Ok(kept)
  }

  #[doc = "Default applets are consecutive in ID order. A fitting item consumes its width. A skipped item leaves strictly less than its width available. Keep the larger bound so later narrow items remain eligible."]
  fn horizontal(&self, mut maximum: u32, kept: &mut Vec<(Widget, Slot)>) -> Result<(), Never> {
    let mut pending = self.ordinary.as_slice();

    for run in &self.runs {
      let Ok(count) = index(run.count);
      let (same, rest) = match pending.split_at_checked(count) {
        Some(parts) => parts,
        None => {
          kept.extend_from_slice(pending);
          break;
        }
      };
      pending = rest;

      let Ok(remaining) = run.keep(same, maximum, kept);
      maximum = remaining;
    }

    Ok(())
  }
}

impl Run {
  fn keep(
    &self,
    same: &[(Widget, Slot)],
    mut maximum: u32,
    kept: &mut Vec<(Widget, Slot)>,
  ) -> Result<u32, Never> {
    for pair in same {
      let after = match maximum.checked_sub(self.width) {
        Some(after) => after,
        None => break,
      };
      maximum = after.max(self.width.within_limits_subtract(1));
      kept.push(pair.clone());
    }

    Ok(maximum)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::reading::Tone;
  use crate::showing::{BarAction, Face, Lit, Span};

  fn applets(count: u64) -> Result<Vec<(Widget, Slot)>, Never> {
    Ok(
      (0..count)
        .map(|id| {
          let text = match id.wrapping_rem(3) {
            0 => "long",
            1 => "medium",
            _ => "short",
          };
          (
            Widget::Applet(format!("test-{id:06}")),
            Slot {
              spans: vec![Span {
                text: text.to_owned(),
                face: Face::Reading,
              }],
              tone: Tone::Plain,
              lit: Lit::No,
              action: Some(BarAction::Applet(id)),
            },
          )
        })
        .collect(),
    )
  }

  fn width(slot: &Slot) -> Result<u32, Never> {
    Ok(match slot.spans.first().map(|one| one.text.as_str()) {
      Some("long") => 200,
      Some("medium") => 100,
      Some(_) | None => 40,
    })
  }

  #[test]
  fn skipping_wide_labels_still_leaves_room_for_later_narrow_ones() {
    let Ok(all) = applets(100);
    let Ok(mut slots) = AppletSlots::measured_by(all, &Preferences::default(), width);
    let Ok(kept) = slots.for_room(Size {
      width: 140,
      height: 640,
    });
    let actions: Vec<_> = kept.iter().map(|(_, slot)| slot.action).collect();
    assert_eq!(
      actions,
      [
        Some(BarAction::Applet(1)),
        Some(BarAction::Applet(2)),
        Some(BarAction::Applet(5))
      ]
    );
  }

  #[test]
  #[ignore = "million-item release benchmark with deterministic label widths"]
  fn million_applet_candidates() {
    let Ok(all) = applets(1_000_000);
    let Ok(mut slots) = AppletSlots::measured_by(all, &Preferences::default(), width);
    let Ok(kept) = slots.for_room(Size {
      width: 1024,
      height: 640,
    });
    assert!(matches!(kept.len(), 1..=25));
    assert_eq!(slots.count(), Ok(1_000_000));
  }
}
