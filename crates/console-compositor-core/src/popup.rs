//! Popup positioning and the configure handshake. The driver supplies
//! the constraint rectangle, serials, and buffer I/O.

use crate::{SurfaceEffect, SurfaceRequest};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition};
use core::cmp::Ordering;

#[derive(Clone, Copy, Default)]
pub enum Edge {
  Start,
  #[default]
  Center,
  End,
}

impl Edge {
  const fn offset(self, length: i32) -> Result<i32, Never> {
    Ok(match self {
      Self::Start => 0,
      Self::Center => length.div_euclid(2),
      Self::End => length,
    })
  }

  const fn opposite(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Start => Self::End,
      Self::Center => Self::Center,
      Self::End => Self::Start,
    })
  }
}

#[derive(Clone, Copy)]
pub enum Adjustment {
  Flip,
  Slide,
  Resize,
}

impl Adjustment {
  const fn mask(self) -> Result<u8, Never> {
    Ok(match self {
      Self::Flip => 1,
      Self::Slide => 2,
      Self::Resize => 4,
    })
  }
}

#[derive(Clone, Copy, Default)]
pub struct Adjustments(u8);

enum Decision {
  Adjust,
  Retain,
}

enum Fit {
  Inside,
  Constrained,
}

impl Adjustments {
  pub fn from_rules(rules: impl IntoIterator<Item = Adjustment>) -> Result<Self, Never> {
    let mask = rules.into_iter().fold(0, |mask, rule| {
      let Ok(bit) = rule.mask();

      mask | bit
    });

    Ok(Self(mask))
  }

  fn decide(self, rule: Adjustment, fit: Fit) -> Result<Decision, Never> {
    let Ok(mask) = rule.mask();

    Ok(match (self.0 & mask, fit) {
      (0, _) | (_, Fit::Inside) => Decision::Retain,
      (_, Fit::Constrained) => Decision::Adjust,
    })
  }
}

#[derive(Clone, Copy, Default)]
pub struct Alignment {
  pub anchor: Edge,
  pub gravity: Edge,
  pub adjustments: Adjustments,
}

#[derive(Clone, Copy)]
pub struct Positioner {
  pub anchor: Rectangle<i32>,
  pub size: Size<i32>,
  pub offset: Point<i32>,
  pub horizontal: Alignment,
  pub vertical: Alignment,
}

impl Positioner {
  pub fn place(self, bounds: Rectangle<i32>) -> Result<Rectangle<i32>, Never> {
    let axis = |anchor_start: i32,
                anchor_length: i32,
                offset: i32,
                length: i32,
                start: i32,
                available: i32,
                alignment: Alignment| {
      let aligned = |anchor: Edge, gravity: Edge| {
        let Ok(at) = anchor.offset(anchor_length);
        let Ok(opposite) = gravity.opposite();
        let Ok(extent) = opposite.offset(length);
        anchor_start
          .within_limits_add(at)
          .within_limits_add(offset)
          .within_limits_subtract(extent)
      };
      let end = start.within_limits_add(available);
      let fits = |position: i32| {
        let far_edge = i64::from(position).within_limits_add(i64::from(length));

        match (position.cmp(&start), far_edge.cmp(&i64::from(end))) {
          (Ordering::Less, _) | (_, Ordering::Greater) => Fit::Constrained,
          (Ordering::Equal | Ordering::Greater, Ordering::Less | Ordering::Equal) => Fit::Inside,
        }
      };
      let initial = aligned(alignment.anchor, alignment.gravity);
      let Ok(flip) = alignment
        .adjustments
        .decide(Adjustment::Flip, fits(initial));
      let flipped = match flip {
        Decision::Retain => initial,
        Decision::Adjust => {
          let Ok(anchor) = alignment.anchor.opposite();
          let Ok(gravity) = alignment.gravity.opposite();
          let candidate = aligned(anchor, gravity);

          match fits(candidate) {
            Fit::Inside => candidate,
            Fit::Constrained => initial,
          }
        }
      };
      let Ok(slide) = alignment
        .adjustments
        .decide(Adjustment::Slide, fits(flipped));
      let slid = match slide {
        Decision::Retain => flipped,
        Decision::Adjust => flipped.clamp(start, end.within_limits_subtract(length).max(start)),
      };
      let Ok(resize) = alignment.adjustments.decide(Adjustment::Resize, fits(slid));

      match resize {
        Decision::Retain => (slid, length),
        Decision::Adjust => {
          let clipped_start = slid.max(start);
          let clipped_end = slid.within_limits_add(length).min(end);

          match clipped_start.cmp(&clipped_end) {
            Ordering::Less => (
              clipped_start,
              clipped_end.within_limits_subtract(clipped_start),
            ),
            Ordering::Equal | Ordering::Greater => (slid, length),
          }
        }
      }
    };
    let (x, width) = axis(
      self.anchor.origin.x,
      self.anchor.size.width,
      self.offset.x,
      self.size.width,
      bounds.origin.x,
      bounds.size.width,
      self.horizontal,
    );
    let (y, height) = axis(
      self.anchor.origin.y,
      self.anchor.size.height,
      self.offset.y,
      self.size.height,
      bounds.origin.y,
      bounds.size.height,
      self.vertical,
    );

    Ok(Rectangle {
      origin: Point { x, y },
      size: Size { width, height },
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configure {
  pub area: Rectangle<i32>,
  pub serial: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
  Initial,
  NeedsConfigure,
  Awaiting(Configure),
  Ready(Placement),
  Dismissed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
  geometry: Geometry,
  awaiting: Option<Configure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Geometry {
  Initial(Rectangle<i32>),
  Current(Rectangle<i32>),
  Staged {
    current: Rectangle<i32>,
    next: Rectangle<i32>,
  },
}

impl Placement {
  fn acknowledge(self, configure: Configure) -> Result<Self, Never> {
    let geometry = match self.geometry {
      Geometry::Initial(_) => Geometry::Initial(configure.area),
      Geometry::Current(current) | Geometry::Staged { current, .. } => Geometry::Staged {
        current,
        next: configure.area,
      },
    };

    Ok(Self {
      geometry,
      awaiting: None,
    })
  }

  fn commit(self) -> Result<Phase, Never> {
    let area = match self.geometry {
      Geometry::Initial(area) | Geometry::Current(area) | Geometry::Staged { next: area, .. } => {
        area
      }
    };

    Ok(Phase::Ready(Self {
      geometry: Geometry::Current(area),
      ..self
    }))
  }
}

impl Phase {
  pub fn committed_area(self) -> Result<Option<Rectangle<i32>>, Never> {
    Ok(match self {
      Self::Ready(Placement {
        geometry: Geometry::Current(area) | Geometry::Staged { current: area, .. },
        ..
      }) => Some(area),
      Self::Initial
      | Self::NeedsConfigure
      | Self::Awaiting(_)
      | Self::Ready(_)
      | Self::Dismissed => None,
    })
  }

  pub fn reconfigure_from(self) -> Result<Option<Rectangle<i32>>, Never> {
    Ok(match self {
      Self::Ready(Placement {
        geometry: Geometry::Current(area) | Geometry::Staged { next: area, .. },
        awaiting: None,
      }) => Some(area),
      Self::Initial
      | Self::NeedsConfigure
      | Self::Awaiting(_)
      | Self::Ready(_)
      | Self::Dismissed => None,
    })
  }
}

pub type Request = SurfaceRequest<Configure>;
pub type Effect = SurfaceEffect<Configure>;

pub struct Popup;

#[doc = "Owner = compositor surface role"]
#[doc = "Lifetime = 1 surface through close"]
#[doc = "Cost = 1 configuration or buffer decision per request"]
#[doc = "Failure = Reject invalid serials and unconfigured buffers"]
#[doc = "Recovery = Configure before accepting a new buffer"]
#[doc = "Late events = Only the outstanding serial can advance configuration"]
#[doc = "Authorize Initialize by role owner -> none"]
#[doc = "Authorize Acknowledge by surface client -> InvalidSerial"]
#[doc = "Authorize Attach by surface client -> ReadBuffer, UnconfiguredBuffer"]
#[doc = "Authorize Close by compositor -> Close"]
#[doc = "Authorize Commit by surface client -> none"]
#[doc = "Authorize Detach by surface client -> Unmap"]
#[doc = "Authorize OfferConfigure by compositor -> Configure"]
impl SingleEffectMachine for Popup {
  type Input = ();
  type State = Phase;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _: &(),
    previous: Option<Phase>,
  ) -> Result<SingleTransition<Phase, Effect>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(phase) => phase,
        None => Phase::Initial,
      },
      effect: None,
    })
  }

  fn handle(state: Phase, request: Request) -> Result<SingleTransition<Phase, Effect>, Never> {
    let (next, effect) = match (state, request) {
      (Phase::Dismissed, _) => (state, None),
      (Phase::Initial, Request::Commit | Request::Detach) => (Phase::NeedsConfigure, None),
      (Phase::NeedsConfigure, Request::OfferConfigure(configure)) => (
        Phase::Awaiting(configure),
        Some(Effect::Configure(configure)),
      ),
      (Phase::Awaiting(configure), Request::Acknowledge(serial)) => {
        match serial.cmp(&configure.serial) {
          Ordering::Equal => (
            Phase::Ready(Placement {
              geometry: Geometry::Initial(configure.area),
              awaiting: None,
            }),
            None,
          ),
          Ordering::Less | Ordering::Greater => (state, Some(Effect::InvalidSerial)),
        }
      }
      (Phase::Ready(placement), Request::Acknowledge(serial)) => match placement.awaiting {
        Some(configure) => match serial.cmp(&configure.serial) {
          Ordering::Equal => {
            let Ok(ready) = placement.acknowledge(configure);
            (Phase::Ready(ready), None)
          }
          Ordering::Less | Ordering::Greater => (state, Some(Effect::InvalidSerial)),
        },
        None => (state, Some(Effect::InvalidSerial)),
      },
      (_, Request::Acknowledge(_)) => (state, Some(Effect::InvalidSerial)),
      (
        Phase::Ready(placement @ Placement { awaiting: None, .. }),
        Request::OfferConfigure(configure),
      ) => (
        Phase::Ready(Placement {
          awaiting: Some(configure),
          ..placement
        }),
        Some(Effect::Configure(configure)),
      ),
      (Phase::Ready(placement), commit @ (Request::Attach | Request::Commit)) => {
        let Ok(next) = placement.commit();
        let attached = matches!(commit, Request::Attach);

        (next, attached.then_some(Effect::ReadBuffer))
      }
      (_, Request::Attach) => (state, Some(Effect::UnconfiguredBuffer)),
      (Phase::Ready(_), Request::Detach) => (Phase::Initial, Some(Effect::Unmap)),
      (_, Request::Close) => (Phase::Dismissed, Some(Effect::Close)),
      (_, Request::OfferConfigure(_) | Request::Commit | Request::Detach) => (state, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unacknowledged_popup_cannot_read_a_buffer() {
    let configure = Configure {
      serial: 18,
      area: Rectangle::default(),
    };
    let Ok(committed) = Popup::handle(Phase::Initial, Request::Commit);
    let Ok(sent) = Popup::handle(committed.state, Request::OfferConfigure(configure));
    let Ok(wrong) = Popup::handle(sent.state, Request::Acknowledge(17));
    let Ok(early) = Popup::handle(wrong.state, Request::Attach);
    let Ok(ready) = Popup::handle(early.state, Request::Acknowledge(configure.serial));
    let Ok(mapped) = Popup::handle(ready.state, Request::Attach);
    let Ok(done) = Popup::handle(mapped.state, Request::Close);
    let Ok(late) = Popup::handle(done.state, Request::Attach);
    assert_eq!(sent.effect, Some(Effect::Configure(configure)));
    assert_eq!(wrong.effect, Some(Effect::InvalidSerial));
    assert_eq!(early.effect, Some(Effect::UnconfiguredBuffer));
    assert_eq!(mapped.effect, Some(Effect::ReadBuffer));
    assert_eq!(done.effect, Some(Effect::Close));
    assert_eq!(late.state, Phase::Dismissed);
    assert_eq!(late.effect, None);
  }

  #[test]
  fn reposition_waits_for_acknowledgement_and_commit() {
    let first = Configure {
      serial: 18,
      area: Rectangle::default(),
    };
    let later = Configure {
      serial: 19,
      area: Rectangle {
        origin: Point { x: 30, y: 25 },
        size: Size {
          width: 40,
          height: 20,
        },
      },
    };
    let Ok(committed) = Popup::handle(Phase::Initial, Request::Commit);
    let Ok(sent) = Popup::handle(committed.state, Request::OfferConfigure(first));
    let Ok(acknowledged) = Popup::handle(sent.state, Request::Acknowledge(first.serial));
    let Ok(mapped) = Popup::handle(acknowledged.state, Request::Attach);
    let Ok(repositioned) = Popup::handle(mapped.state, Request::OfferConfigure(later));
    assert_eq!(repositioned.effect, Some(Effect::Configure(later)));
    assert_eq!(repositioned.state.reconfigure_from(), Ok(None));
    let Ok(old_frame) = Popup::handle(repositioned.state, Request::Attach);
    assert_eq!(old_frame.effect, Some(Effect::ReadBuffer));
    assert_eq!(old_frame.state.committed_area(), Ok(Some(first.area)));

    let Ok(staged) = Popup::handle(old_frame.state, Request::Acknowledge(later.serial));
    assert_eq!(staged.state.reconfigure_from(), Ok(Some(later.area)));
    assert_eq!(staged.state.committed_area(), Ok(Some(first.area)));
    let Ok(presented) = Popup::handle(staged.state, Request::Commit);
    assert_eq!(presented.state.committed_area(), Ok(Some(later.area)));
  }

  #[test]
  fn flip_precedes_slide_and_resize_can_shrink_an_oversized_popup() {
    let Ok(horizontal) = Adjustments::from_rules([Adjustment::Flip, Adjustment::Slide]);
    let Ok(vertical) = Adjustments::from_rules([Adjustment::Slide, Adjustment::Resize]);
    let rules = Positioner {
      anchor: Rectangle {
        origin: Point { x: 90, y: 30 },
        size: Size {
          width: 10,
          height: 10,
        },
      },
      size: Size {
        width: 40,
        height: 80,
      },
      offset: Point::default(),
      horizontal: Alignment {
        anchor: Edge::End,
        gravity: Edge::End,
        adjustments: horizontal,
      },
      vertical: Alignment {
        anchor: Edge::End,
        gravity: Edge::End,
        adjustments: vertical,
      },
    };
    let Ok(placed) = rules.place(Rectangle {
      origin: Point::default(),
      size: Size {
        width: 100,
        height: 60,
      },
    });
    assert_eq!(
      placed,
      Rectangle {
        origin: Point { x: 50, y: 0 },
        size: Size {
          width: 40,
          height: 60
        },
      }
    );
  }
}
