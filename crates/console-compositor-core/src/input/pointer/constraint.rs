//! Pointer constraint lifetime and movement through the intersection of input regions.

use super::super::Axis;
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::{Bounds, Containment, LineSegment, Point, Rectangle};
use console_core_iteration::reject::*;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use core::cmp::Ordering;

#[derive(Clone, Copy)]
pub enum Lifetime {
  Oneshot,
  Reusable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
  Waiting,
  Active,
  Released,
  Finished,
}

pub enum Request {
  Inside,
  Outside,
  Release,
}

pub enum Effect {
  Activate,
  Deactivate,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Input])
  }
}

#[derive(Clone, Copy)]
pub enum Constraint {
  Waiting(Lifetime),
  Active(Lifetime),
  Released,
  Finished,
}

impl Constraint {
  pub const fn new(lifetime: Lifetime) -> Result<Self, Never> {
    Ok(Self::Waiting(lifetime))
  }

  pub const fn phase(&self) -> Result<Phase, Never> {
    Ok(match self {
      Self::Waiting(_) => Phase::Waiting,
      Self::Active(_) => Phase::Active,
      Self::Released => Phase::Released,
      Self::Finished => Phase::Finished,
    })
  }

  pub fn request(&mut self, request: Request) -> Result<Option<Effect>, Never> {
    let Ok(SingleTransition { state, effect }) = Self::handle(*self, request);
    *self = state;
    Ok(effect)
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = pointer constraint owner"]
#[doc = "Lifetime = 1 constraint lifetime"]
#[doc = "Cost = 1 activation change per event"]
#[doc = "Failure = Deactivate on exit or release"]
#[doc = "Recovery = Only reusable constraints can reactivate"]
#[doc = "Late events = Retired constraints stay inactive"]
#[doc = "Authorize Initialize by seat owner -> none"]
#[doc = "Authorize Inside by region test -> Activate"]
#[doc = "Authorize Outside by region test -> Deactivate"]
#[doc = "Authorize Release by seat owner -> Deactivate"]
impl SingleEffectMachine for Constraint {
  type Input = Lifetime;
  type State = Self;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    lifetime: &Lifetime,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Effect>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(state) => state,
        None => Self::Waiting(*lifetime),
      },
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<SingleTransition<Self, Effect>, Never> {
    let (next, effect) = match (state, request) {
      (Self::Waiting(lifetime), Request::Inside) => {
        (Self::Active(lifetime), Some(Effect::Activate))
      }
      (Self::Active(Lifetime::Oneshot), Request::Outside | Request::Release) => {
        (Self::Finished, Some(Effect::Deactivate))
      }
      (Self::Active(Lifetime::Reusable), Request::Outside) => {
        (Self::Waiting(Lifetime::Reusable), Some(Effect::Deactivate))
      }
      (Self::Active(Lifetime::Reusable), Request::Release) => {
        (Self::Released, Some(Effect::Deactivate))
      }
      (Self::Released, Request::Outside) => (Self::Waiting(Lifetime::Reusable), None),
      (unchanged, _) => (unchanged, None),
    };
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[derive(Clone, Copy)]
pub enum Operation {
  Add(Rectangle<i32>),
  Subtract(Rectangle<i32>),
}

impl Operation {
  fn area(self) -> Result<Rectangle<i32>, Never> {
    Ok(match self {
      Self::Add(area) | Self::Subtract(area) => area,
    })
  }
}

#[derive(Clone, Default)]
pub struct Region(Vec<Operation>);

impl Region {
  pub fn operations(&self) -> Result<&[Operation], Never> {
    Ok(&self.0)
  }

  pub fn update(&mut self, operation: Operation) -> Result<(), Never> {
    self.0.push(operation);
    Ok(())
  }

  pub fn contains(&self, point: Point<i32>) -> Result<Containment, Never> {
    for operation in self.0.iter().rev() {
      let Ok(area) = operation.area();

      match (area.contains(point), operation) {
        (Ok(Containment::Inside), Operation::Add(_)) => return Ok(Containment::Inside),
        (Ok(Containment::Inside), Operation::Subtract(_)) => return Ok(Containment::Outside),
        (Ok(Containment::Outside), _) => {}
      }
    }

    Ok(Containment::Outside)
  }
}

pub struct Area<'region> {
  pub bounds: Bounds<i32>,
  pub input: Option<&'region Region>,
  pub constraint: Option<&'region Region>,
}

impl Area<'_> {
  pub fn contains(&self, point: Point<i32>) -> Result<Containment, Never> {
    let Ok(bound) = self.bounds.contains(point);
    let inside = |region: &Region| matches!(region.contains(point), Ok(Containment::Inside));

    Ok(
      match (
        bound,
        self.input.is_none_or(inside),
        self.constraint.is_none_or(inside),
      ) {
        (Containment::Inside, true, true) => Containment::Inside,
        _ => Containment::Outside,
      },
    )
  }

  pub fn confine(&self, motion: LineSegment<i32>) -> Result<Point<i32>, Never> {
    match self.contains(motion.start) {
      Ok(Containment::Outside) => return Ok(motion.start),
      Ok(Containment::Inside) => {}
    }

    let Ok(x) = self.slide(Axis::Horizontal, motion);
    let Ok(y) = self.slide(
      Axis::Vertical,
      LineSegment {
        start: Point {
          x,
          y: motion.start.y,
        },
        end: motion.end,
      },
    );

    Ok(Point { x, y })
  }

  fn slide(&self, axis: Axis, motion: LineSegment<i32>) -> Result<i32, Never> {
    let (start, end, across, lower, upper) = match axis {
      Axis::Horizontal => (
        motion.start.x,
        motion.end.x,
        motion.start.y,
        self.bounds.x0,
        self.bounds.x1,
      ),
      Axis::Vertical => (
        motion.start.y,
        motion.end.y,
        motion.start.x,
        self.bounds.y0,
        self.bounds.y1,
      ),
    };
    let target = end.clamp(lower, upper.within_limits_subtract(1));
    let direction = target.cmp(&start);
    let adjust = match direction {
      Ordering::Equal => return Ok(start),
      Ordering::Greater => 0,
      Ordering::Less => 1,
    };
    let mut limit = target;

    for operation in self
      .input
      .into_iter()
      .chain(self.constraint)
      .flat_map(|region| &region.0)
    {
      let Ok(area) = operation.area();
      let Ok(edges) = area.bounds();
      let Ok((span, boundaries)) = Self::slide_for_flat_map(axis, edges);

      'boundary: for boundary in boundaries.into_iter().reject(|_| !span.contains(&across)) {
        let edge = boundary.within_limits_subtract(adjust);
        let crossing = match direction {
          Ordering::Greater => ((start < edge, edge <= limit) == (true, true)).then_some(edge),
          Ordering::Less => ((limit..start).contains(&edge)).then_some(edge),
          Ordering::Equal => None,
        };
        let candidate = match (axis, crossing) {
          (Axis::Horizontal, Some(x)) => Point { x, y: across },
          (Axis::Vertical, Some(y)) => Point { x: across, y },
          (_, None) => continue 'boundary,
        };
        let Ok(containment) = self.contains(candidate);

        let Ok(()) = Self::slide_for_boundary(direction, &mut limit, edge, containment);
      }
    }

    Ok(limit)
  }

  fn slide_for_flat_map(
    axis: Axis,
    edges: Bounds<i32>,
  ) -> Result<(core::ops::Range<i32>, [i32; 2]), Never> {
    Ok(match axis {
      Axis::Horizontal => (edges.y0..edges.y1, [edges.x0, edges.x1]),
      Axis::Vertical => (edges.x0..edges.x1, [edges.y0, edges.y1]),
    })
  }

  fn slide_for_boundary(
    direction: Ordering,
    limit: &mut i32,
    edge: i32,
    containment: Containment,
  ) -> Result<(), Never> {
    match (direction, containment) {
      (Ordering::Greater, Containment::Outside) => *limit = edge.within_limits_subtract(1),
      (Ordering::Less, Containment::Outside) => *limit = edge.within_limits_add(1),
      (Ordering::Equal, Containment::Outside) | (_, Containment::Inside) => {}
    }

    Ok(())
  }
}
