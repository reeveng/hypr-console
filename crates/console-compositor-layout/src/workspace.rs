//! A Dwindle workspace stores the split tree across window lifetimes.
//!
//! A pixel resize changes the closest ancestor that divides along the
//! requested axis. The branch stores the first child's share.

use crate::{LayoutError, RatioChange, Split, SplitAxis};
use alloc::{boxed::Box, vec::Vec};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use core::cmp::Ordering;

mod aligned;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
  pub window: u64,
  pub area: Rectangle<f64>,
}

#[doc = "Inset a tile after rounding its edges, keeping at least one pixel on each axis of a nonempty tile."]
pub fn inset_tile(tile: Rectangle<i32>, inset: u8) -> Result<Rectangle<i32>, Never> {
  let pixels = i32::from(inset);
  let x = pixels.min(
    tile
      .size
      .width
      .within_limits_subtract(1)
      .max(0)
      .wrapping_div(2),
  );
  let y = pixels.min(
    tile
      .size
      .height
      .within_limits_subtract(1)
      .max(0)
      .wrapping_div(2),
  );

  Ok(Rectangle {
    origin: Point {
      x: tile.origin.x.within_limits_add(x),
      y: tile.origin.y.within_limits_add(y),
    },
    size: Size {
      width: tile
        .size
        .width
        .within_limits_subtract(x.within_limits_multiply(2)),
      height: tile
        .size
        .height
        .within_limits_subtract(y.within_limits_multiply(2)),
    },
  })
}

#[derive(Debug, Clone, Copy)]
pub enum BranchChange {
  ResizeWindow { x: i32, y: i32 },
  ResizeAligned { axis: SplitAxis, pixels: i32 },
  Swap,
  Resize(RatioChange),
  Toggle,
}

pub(super) struct Beside {
  pub window: u64,
  pub anchor: u64,
  pub side: crate::workspaces::Direction,
}

enum Axis {
  FollowArea,
  Fixed,
}

struct Branch {
  split: Split,
  axis: Axis,
}

impl Branch {
  fn next(pending: &mut Option<Self>) -> Result<Self, Never> {
    pending.take().map_or_else(Self::equal, Ok)
  }

  fn orient(&mut self, side: crate::workspaces::Direction) -> Result<(), Never> {
    use crate::workspaces::Direction;
    self.split.axis = match side {
      Direction::Left | Direction::Right => SplitAxis::LeftRight,
      Direction::Up | Direction::Down => SplitAxis::TopBottom,
    };
    self.axis = Axis::Fixed;
    Ok(())
  }

  fn equal() -> Result<Self, Never> {
    let Ok(split) = Split::equal(SplitAxis::LeftRight);
    Ok(Self {
      split,
      axis: Axis::FollowArea,
    })
  }

  fn resolved(&self, size: Size<f64>) -> Result<Split, Never> {
    let axis = match self.axis {
      Axis::FollowArea => match size.height.partial_cmp(&size.width) {
        Some(Ordering::Greater) => SplitAxis::TopBottom,
        Some(Ordering::Less | Ordering::Equal) | None => SplitAxis::LeftRight,
      },
      Axis::Fixed => self.split.axis,
    };

    Ok(Split { axis, ..self.split })
  }

  fn change(&mut self, command: BranchChange, area: Rectangle<f64>) -> Result<(), Never> {
    match command {
      BranchChange::ResizeWindow { .. }
      | BranchChange::ResizeAligned { .. }
      | BranchChange::Swap => {}
      BranchChange::Resize(ratio) => {
        let Ok(next) = self.split.resized(ratio);
        self.split = next;
      }
      BranchChange::Toggle => {
        let Ok(current) = self.resolved(area.size);
        let Ok(next) = current.toggled();
        self.split = next;
        self.axis = Axis::Fixed;
      }
    }

    Ok(())
  }
}

enum Node {
  Window(u64),
  Split {
    branch: Branch,
    first: Box<Node>,
    second: Box<Node>,
  },
}

enum Side {
  First,
  Second,
}

struct Resize {
  window: u64,
  axis: SplitAxis,
  pixels: i32,
}

impl Resize {
  fn extent(&self, axis: SplitAxis, size: Size<f64>) -> Result<Option<f64>, Never> {
    Ok(match (axis, self.axis) {
      (SplitAxis::LeftRight, SplitAxis::LeftRight) => Some(size.width),
      (SplitAxis::TopBottom, SplitAxis::TopBottom) => Some(size.height),
      (SplitAxis::LeftRight, SplitAxis::TopBottom)
      | (SplitAxis::TopBottom, SplitAxis::LeftRight) => None,
    })
  }

  fn descend<'tree>(
    &self,
    node: &'tree mut Node,
    room: Rectangle<f64>,
    pending: &mut Vec<(&'tree mut Node, Rectangle<f64>)>,
  ) -> Result<Option<(&'tree mut Branch, f64, f64)>, LayoutError> {
    let (branch, first, second) = match node {
      Node::Window(_) => return Ok(None),
      Node::Split {
        branch,
        first,
        second,
      } => (branch, first, second),
    };
    let Ok(split) = branch.resolved(room.size);
    let tiles = split.tiles(room)?;
    let first_window = {
      let Ok(mut windows) = first.windows();

      windows.find(|id| *id == self.window)
    };
    let signed = match first_window.cmp(&Some(self.window)) {
      Ordering::Equal => {
        pending.push((first.as_mut(), tiles.first));
        f64::from(self.pixels)
      }
      Ordering::Less | Ordering::Greater => {
        pending.push((second.as_mut(), tiles.second));
        -f64::from(self.pixels)
      }
    };
    let Ok(extent) = self.extent(split.axis, room.size);
    Ok(extent.map(|length| (branch, signed, length)))
  }
}

struct Walk<Pending, Visit> {
  pending: Vec<Pending>,
  visit: Visit,
}

impl<Pending, Visit, Seen> Iterator for Walk<Pending, Visit>
where
  Visit: Fn(Pending, &mut Vec<Pending>) -> Seen,
{
  type Item = Seen;

  fn next(&mut self) -> Option<Seen> {
    let node = self.pending.pop()?;

    Some((self.visit)(node, &mut self.pending))
  }
}

fn walk<Pending, Seen>(
  root: Pending,
  visit: impl Fn(Pending, &mut Vec<Pending>) -> Seen,
) -> Result<impl Iterator<Item = Seen>, Never> {
  Ok(Walk {
    pending: Vec::from([root]),
    visit,
  })
}

impl Node {
  fn windows(&self) -> Result<impl Iterator<Item = u64>, Never> {
    let Ok(nodes) = walk(self, |node, pending| match node {
      Self::Window(id) => Some(*id),
      Self::Split { first, second, .. } => {
        pending.extend([second.as_ref(), first.as_ref()]);

        None
      }
    });

    Ok(nodes.flatten())
  }

  fn anchor(&self, focused: Option<u64>) -> Result<Option<u64>, Never> {
    match focused {
      Some(selected) => {
        let Ok(mut windows) = self.windows();

        match windows.find(|id| *id == selected) {
          Some(found) => return Ok(Some(found)),
          None => {}
        }
      }
      None => {}
    }

    self.anchor_rightmost()
  }

  fn anchor_rightmost(&self) -> Result<Option<u64>, Never> {
    let Ok(rightmost) = walk(self, |node, pending| match node {
      Self::Window(id) => Some(*id),
      Self::Split { second, .. } => {
        pending.push(second.as_ref());

        None
      }
    });

    Ok(rightmost.flatten().next())
  }

  fn insertion_anchor(&self, window: u64, focused: Option<u64>) -> Result<Option<u64>, Never> {
    let Ok(mut windows) = self.windows();

    match windows.find(|id| *id == window) {
      Some(_present) => Ok(None),
      None => self.anchor(focused),
    }
  }

  fn insert_at(&mut self, anchor: u64, next: Self, branch: Branch) -> Result<(), Never> {
    let Ok(nodes) = walk(self, |node, pending| match node {
      Self::Window(id) => (*id == anchor).then_some(node),
      Self::Split { first, second, .. } => {
        pending.extend([second.as_mut(), first.as_mut()]);

        None
      }
    });

    match nodes.flatten().next() {
      Some(leaf) => {
        *leaf = Self::Split {
          branch,
          first: Box::new(Self::Window(anchor)),
          second: Box::new(next),
        };
      }
      None => {}
    }

    Ok(())
  }

  fn window_id(&self) -> Result<Option<u64>, Never> {
    match self {
      Self::Window(id) => Ok(Some(*id)),
      Self::Split { .. } => Ok(None),
    }
  }

  fn parent_side(&self, window: u64) -> Result<Option<Side>, Never> {
    let (first, second) = match self {
      Self::Window(_) => return Ok(None),
      Self::Split { first, second, .. } => (first, second),
    };
    let Ok(first_id) = first.window_id();
    let Ok(second_id) = second.window_id();

    match (first_id.cmp(&Some(window)), second_id.cmp(&Some(window))) {
      (Ordering::Equal, _) => Ok(Some(Side::First)),
      (Ordering::Less | Ordering::Greater, Ordering::Equal) => Ok(Some(Side::Second)),
      (Ordering::Less | Ordering::Greater, Ordering::Less | Ordering::Greater) => Ok(None),
    }
  }

  fn remove_child(&mut self, window: u64) -> Result<(), Never> {
    let Ok(nodes) = walk(self, |node, pending| {
      let Ok(side) = node.parent_side(window);

      match side {
        Some(removed) => Some((node, removed)),
        None => {
          match node {
            Self::Window(_) => {}
            Self::Split { first, second, .. } => {
              pending.extend([second.as_mut(), first.as_mut()]);
            }
          }

          None
        }
      }
    });

    nodes.flatten().next().map_or(Ok(()), |(parent, removed)| {
      parent.promote_sibling(window, removed)
    })
  }

  fn promote_sibling(&mut self, window: u64, removed: Side) -> Result<(), Never> {
    let sibling = match (&mut *self, removed) {
      (Self::Window(_), _) => return Ok(()),
      (Self::Split { second, .. }, Side::First) => second,
      (Self::Split { first, .. }, Side::Second) => first,
    };
    *self = core::mem::replace(sibling.as_mut(), Self::Window(window));
    Ok(())
  }

  fn arrange(&self, area: Rectangle<f64>) -> Result<Vec<Tile>, LayoutError> {
    let Ok(nodes) = walk((self, area), |(node, room), pending| match node {
      Self::Window(window) => Ok(Some(Tile {
        window: *window,
        area: room,
      })),
      Self::Split {
        branch,
        first,
        second,
      } => {
        let Ok(split) = branch.resolved(room.size);
        let divided = split.tiles(room)?;
        pending.extend([
          (second.as_ref(), divided.second),
          (first.as_ref(), divided.first),
        ]);

        Ok(None)
      }
    });
    let mut tiles = Vec::new();

    for node in nodes {
      Self::arrange_for_node(&mut tiles, node)?;
    }

    Ok(tiles)
  }

  fn arrange_for_node(
    tiles: &mut Vec<Tile>,
    node: Result<Option<Tile>, LayoutError>,
  ) -> Result<(), LayoutError> {
    let tile = node?;

    match tile {
      Some(placed) => tiles.push(placed),
      None => {}
    }

    Ok(())
  }

  fn resize_axis(
    &mut self,
    window: u64,
    area: Rectangle<f64>,
    axis: SplitAxis,
    pixels: i32,
  ) -> Result<(), LayoutError> {
    match pixels {
      0 => return Ok(()),
      _ => {}
    }

    let resize = Resize {
      window,
      axis,
      pixels,
    };
    let Ok(path) = walk((self, area), |(node, room), pending| {
      resize.descend(node, room, pending)
    });
    let mut nearest = None;

    for step in path {
      let candidate = step?;
      nearest = candidate.or(nearest);
    }

    Self::resize_axis_with_nearest(nearest)
  }

  fn resize_axis_with_nearest(
    nearest: Option<(&mut Branch, f64, f64)>,
  ) -> Result<(), LayoutError> {
    match nearest {
      Some((branch, delta, length)) => {
        let Ok(value) = crate::nearest_f32_from_f64(2.0 * delta / length.max(1.0));
        let Ok(finite) = crate::FiniteF32::of(value);
        let change = match finite {
          Some(ratio) => ratio,
          None => crate::FiniteF32::default(),
        };
        let Ok(next) = branch.split.resized(RatioChange::By(change));
        branch.split = next;
      }
      None => {}
    }

    Ok(())
  }

  fn adjust(
    &mut self,
    window: u64,
    change: BranchChange,
    area: Rectangle<f64>,
  ) -> Result<(), LayoutError> {
    match change {
      BranchChange::ResizeAligned { axis, pixels } => {
        self.resize_aligned(window, area, axis, pixels)
      }
      BranchChange::ResizeWindow { x, y } => {
        self.resize_axis(window, area, SplitAxis::LeftRight, x)?;
        self.resize_axis(window, area, SplitAxis::TopBottom, y)
      }
      BranchChange::Resize(_) | BranchChange::Swap | BranchChange::Toggle => {
        self.adjust_parent(window, change, area)
      }
    }
  }

  fn adjust_parent(
    &mut self,
    window: u64,
    change: BranchChange,
    area: Rectangle<f64>,
  ) -> Result<(), LayoutError> {
    let Ok(nodes) = walk((self, area), |(node, room), pending| {
      let Ok(side) = node.parent_side(window);
      node.visit_parent(side, change, room, pending)
    });

    for node in nodes {
      let adjusted = node?;

      match adjusted {
        Some(_containing_side) => return Ok(()),
        None => {}
      }
    }

    Ok(())
  }

  fn visit_parent<'tree>(
    &'tree mut self,
    side: Option<Side>,
    change: BranchChange,
    room: Rectangle<f64>,
    pending: &mut Vec<(&'tree mut Node, Rectangle<f64>)>,
  ) -> Result<Option<Side>, LayoutError> {
    match (self, side) {
      (Self::Window(_), _) => Ok(None),
      (parent, Some(containing_side)) => {
        let Ok(()) = parent.apply_change(change, room);
        Ok(Some(containing_side))
      }
      (
        Self::Split {
          branch,
          first,
          second,
        },
        None,
      ) => {
        let Ok(split) = branch.resolved(room.size);
        let divided = split.tiles(room)?;
        pending.extend([
          (second.as_mut(), divided.second),
          (first.as_mut(), divided.first),
        ]);
        Ok(None)
      }
    }
  }

  fn apply_change(&mut self, change: BranchChange, room: Rectangle<f64>) -> Result<(), Never> {
    match (self, change) {
      (Self::Split { first, second, .. }, BranchChange::Swap) => core::mem::swap(first, second),
      (Self::Split { branch, .. }, command) => return branch.change(command, room),
      (Self::Window(_), _) => {}
    }

    Ok(())
  }
}

pub struct Workspace {
  root: Option<Node>,
  pending: Option<Branch>,
  preselected: Option<crate::workspaces::Direction>,
}

impl Workspace {
  #[cfg(any(test, kani))]
  pub(crate) fn proof_windows(&self) -> Result<impl Iterator<Item = u64> + '_, Never> {
    Ok(self.root.iter().flat_map(|node| {
      let Ok(windows) = node.windows();
      windows
    }))
  }

  pub const fn empty() -> Result<Self, Never> {
    Ok(Self {
      root: None,
      pending: None,
      preselected: None,
    })
  }

  pub(super) fn preselect(
    &mut self,
    direction: Option<crate::workspaces::Direction>,
  ) -> Result<(), Never> {
    self.preselected = direction;
    Ok(())
  }

  pub fn insert(&mut self, window: u64, focused: Option<u64>) -> Result<(), Never> {
    let root = match &mut self.root {
      None => {
        self.root = Some(Node::Window(window));

        return Ok(());
      }
      Some(tree) => tree,
    };
    let Ok(target) = root.insertion_anchor(window, focused);

    match (target, self.preselected) {
      (None, _) => Ok(()),
      (Some(anchor), Some(side)) => {
        let Ok(branch) = Branch::next(&mut self.pending);
        self.preselected = None;
        self.insert_beside(
          Beside {
            window,
            anchor,
            side,
          },
          branch,
        )
      }
      (Some(anchor), None) => {
        let Ok(branch) = Branch::next(&mut self.pending);
        root.insert_at(anchor, Node::Window(window), branch)
      }
    }
  }

  pub(super) fn raise_to_root(&mut self, window: u64) -> Result<(), Never> {
    let Ok(()) = self.remove(window);
    let next = Node::Window(window);
    self.root = Some(match self.root.take() {
      Some(tree) => {
        let Ok(branch) = Branch::equal();
        Node::Split {
          branch,
          first: Box::new(next),
          second: Box::new(tree),
        }
      }
      None => next,
    });
    Ok(())
  }

  pub(super) fn beside(&mut self, placement: Beside) -> Result<(), Never> {
    let Ok(()) = self.remove(placement.window);
    let Ok(branch) = Branch::equal();

    self.insert_beside(placement, branch)
  }

  fn insert_beside(
    &mut self,
    Beside {
      window,
      anchor,
      side,
    }: Beside,
    mut branch: Branch,
  ) -> Result<(), Never> {
    use crate::workspaces::Direction;

    let tree = match self.root.as_mut() {
      Some(root) => root,
      None => {
        self.root = Some(Node::Window(window));

        return Ok(());
      }
    };
    let Ok(()) = branch.orient(side);
    let Ok(()) = tree.insert_at(anchor, Node::Window(window), branch);

    match side {
      Direction::Left | Direction::Up => self.swap([window, anchor]),
      Direction::Right | Direction::Down => Ok(()),
    }
  }

  pub(super) fn swap(&mut self, pair: [u64; 2]) -> Result<(), Never> {
    let root = match self.root.as_mut() {
      Some(root) => root,
      None => return Ok(()),
    };

    let Ok(leaves) = walk(root, |node, pending| match node {
      Node::Window(id) => Some(id),
      Node::Split {
        first: left,
        second: right,
        ..
      } => {
        pending.extend([left.as_mut(), right.as_mut()]);
        None
      }
    });

    for leaf in leaves.flatten() {
      let Ok(replacement) = Self::swapped(*leaf, pair);
      *leaf = replacement;
    }

    Ok(())
  }

  fn swapped(window: u64, [first, second]: [u64; 2]) -> Result<u64, Never> {
    Ok(match (window == first, window == second) {
      (true, _) => second,
      (false, true) => first,
      (false, false) => window,
    })
  }

  pub fn remove(&mut self, window: u64) -> Result<(), Never> {
    match self.root.as_mut() {
      None => Ok(()),
      Some(Node::Window(id)) => {
        match window.cmp(id) {
          Ordering::Equal => self.root = None,
          Ordering::Less | Ordering::Greater => {}
        }

        Ok(())
      }
      Some(tree) => tree.remove_child(window),
    }
  }

  pub fn adjust(
    &mut self,
    focused: Option<u64>,
    change: BranchChange,
    area: Rectangle<f64>,
  ) -> Result<(), LayoutError> {
    match self.root.as_mut() {
      Some(root @ Node::Split { .. }) => {
        let Ok(anchor) = root.anchor(focused);

        match anchor {
          Some(window) => root.adjust(window, change, area),
          None => Ok(()),
        }
      }
      None | Some(Node::Window(_)) => {
        let Ok(equal) = Branch::equal();
        let branch = self.pending.get_or_insert(equal);
        let Ok(()) = branch.change(change, area);

        Ok(())
      }
    }
  }

  pub fn arrange(&self, area: Rectangle<f64>) -> Result<Vec<Tile>, LayoutError> {
    match &self.root {
      Some(root) => root.arrange(area),
      None => Ok(Vec::new()),
    }
  }
}
