//! Device pixels for the latest scene and the damage a released buffer missed.

use console_core_arithmetic::{
  OutsideRange, WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract, checked_in,
};
use console_core_computer_concepts::Equality;
use std::io;
use std::num::NonZeroU32;
use std::{cmp::Ordering, collections::VecDeque};

use console_core_geometry::{Bounds, PixelRegions, Point, Size};
use console_core_number_conversion::{fitted, fixed_index, index};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_response_times::frames::Buffer;

use crate::memory::Shared;

use super::{Part, on_the_device};

const HISTORY: u8 = 8;
const PIXEL: u32 = 4;

enum AreaBounds {
  Within,
  Outside,
}

impl From<bool> for AreaBounds {
  fn from(within: bool) -> Self {
    match within {
      true => Self::Within,
      false => Self::Outside,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
  pub left: u32,
  pub top: u32,
  pub right: u32,
  pub bottom: u32,
}

impl Area {
  pub fn between(size: Size<u32>, before: &[u8], after: &[u8]) -> Result<Option<Self>, Never> {
    let Ok(width) = index(size.width);
    let mut damage: Option<Self> = None;

    for (row, (old, new)) in before
      .as_chunks::<4>()
      .0
      .chunks(width.max(1))
      .zip(after.as_chunks::<4>().0.chunks(width.max(1)))
      .enumerate()
    {
      match Equality::from(old == new) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      match old.iter().zip(new).position(|(a, b)| a != b) {
        Some(first) => {
          let Ok(left) = fitted::<_, u32>(first);
          let Ok(last_changed) = Self::between_for_old(old, new, left);
          let right = last_changed.within_limits_add(1);
          let Ok(top) = fitted::<_, u32>(row);
          let changed = Self {
            left,
            right,
            top,
            bottom: top.within_limits_add(1),
          };
          let Ok(()) = Self::between_on_old(&mut damage, changed);
        }
        None => {}
      }
    }

    Ok(damage)
  }

  fn between_for_old(old: &[[u8; 4]], new: &[[u8; 4]], left: u32) -> Result<u32, Never> {
    Ok(match old.iter().zip(new).rposition(|(a, b)| a != b) {
      Some(last) => {
        let Ok(last_pixel) = fitted::<_, u32>(last);
        last_pixel
      }
      None => left,
    })
  }

  fn between_on_old(damage: &mut Option<Area>, changed: Area) -> Result<(), Never> {
    *damage = Some(match *damage {
      Some(area) => {
        let Ok(combined) = area.union(changed);
        combined
      }
      None => changed,
    });
    Ok(())
  }

  #[must_use]
  pub fn union(self, other: Self) -> Result<Self, Never> {
    Ok(Self {
      left: self.left.min(other.left),
      top: self.top.min(other.top),
      right: self.right.max(other.right),
      bottom: self.bottom.max(other.bottom),
    })
  }

  #[must_use]
  pub fn width(self) -> Result<u32, Never> {
    Ok(self.right.within_limits_subtract(self.left))
  }

  #[must_use]
  pub fn height(self) -> Result<u32, Never> {
    Ok(self.bottom.within_limits_subtract(self.top))
  }

  #[doc = "Copy this area between two pixel buffers with the same full-frame layout."]
  pub fn copy_from(self, size: Size<u32>, source: &[u8], target: &mut [u8]) -> io::Result<()> {
    require_size(size, source)?;
    let rows = self.copy_rows(size, target)?;
    let Ok(stride) = index(rows.stride);
    let Ok(top) = index(rows.top);
    let Ok(height) = index(rows.height);
    let lines = target
      .chunks_exact_mut(stride.max(1))
      .zip(source.chunks_exact(stride.max(1)));

    for (target_line, source_line) in lines.skip(top).take(height) {
      let output = rows.span_mut(target_line)?;
      let input = rows.span(source_line)?;

      #[cfg_attr(
        dylint_lib = "explicit056_no_hidden_panic_api",
        expect(
          explicit056_no_hidden_panic_api,
          reason = "Both spans come from the same checked area on equal full-frame layouts, so they have identical lengths."
        )
      )]
      output.copy_from_slice(input);
    }

    Ok(())
  }

  fn copy_rows(self, size: Size<u32>, target: &mut [u8]) -> io::Result<Rows> {
    require_size(size, target)?;
    self.rows(size)
  }

  fn rows(self, size: Size<u32>) -> io::Result<Rows> {
    let nonempty = [(self.left, self.right), (self.top, self.bottom)]
      .into_iter()
      .all(|(lower, upper)| lower < upper);
    let in_bounds = [(self.right, size.width), (self.bottom, size.height)]
      .into_iter()
      .all(|(lower, upper)| lower <= upper);
    let bounds = match AreaBounds::from(nonempty) {
      AreaBounds::Within => AreaBounds::from(in_bounds),
      AreaBounds::Outside => AreaBounds::Outside,
    };

    match bounds {
      AreaBounds::Within => {}
      AreaBounds::Outside => return invalid_pixels(),
    }

    let pixel = u64::from(PIXEL);
    let Ok(width) = self.width();
    let Ok(height) = self.height();
    let stride = u64::from(size.width).within_limits_multiply(pixel);
    let left = u64::from(self.left).within_limits_multiply(pixel);
    let wide = u64::from(width).within_limits_multiply(pixel);

    Ok(Rows {
      stride,
      left,
      wide,
      top: self.top,
      height,
    })
  }
}

#[derive(Clone, Copy)]
pub struct Geometry {
  pub logical: Size<u32>,
  pub device: Size<u32>,
}

impl Geometry {
  pub fn area(self, part: Part) -> Result<Option<Area>, Never> {
    let Ok(damage) = on_the_device(part, self.logical, self.device);
    let Ok(left) = fitted::<_, u32>(damage.at.x.max(0));
    let Ok(top) = fitted::<_, u32>(damage.at.y.max(0));
    let Ok(right) = fitted::<_, u32>(damage.at.x.within_limits_add(damage.size.width).max(0));
    let Ok(bottom) = fitted::<_, u32>(damage.at.y.within_limits_add(damage.size.height).max(0));
    let area = Area {
      left,
      top,
      right: right.min(self.device.width),
      bottom: bottom.min(self.device.height),
    };

    Ok(
      [(area.left, area.right), (area.top, area.bottom)]
        .into_iter()
        .all(|(lower, upper)| lower < upper)
        .then_some(area),
    )
  }
}

#[derive(Clone, Copy)]
pub struct Tile {
  pub part: Part,
  pub area: Area,
}

impl Tile {
  #[doc = "Fit a device-pixel change inside a child surface with the parent's sampling phase."]
  #[doc = "The available region must also contain the unchanged texture-filter border."]
  pub fn aligned(
    geometry: Geometry,
    changed: Area,
    available: Area,
  ) -> Result<Option<Self>, Never> {
    let Ok(x) = AlignedAxis::of(
      AxisLengths {
        points: geometry.logical.width,
        device: geometry.device.width,
      },
      changed.left..changed.right,
    );
    let Ok(y) = AlignedAxis::of(
      AxisLengths {
        points: geometry.logical.height,
        device: geometry.device.height,
      },
      changed.top..changed.bottom,
    );
    let (x_axis, y_axis) = match x.zip(y) {
      Some(aligned) => aligned,
      None => return Ok(None),
    };
    let area = Area {
      left: x_axis.device.start,
      right: x_axis.device.end,
      top: y_axis.device.start,
      bottom: y_axis.device.end,
    };
    let fits = [
      area.left >= available.left,
      area.right <= available.right,
      area.top >= available.top,
      area.bottom <= available.bottom,
    ]
    .into_iter()
    .all(core::convert::identity);
    let Ok(x_origin) = fitted::<_, i32>(x_axis.points.start);
    let Ok(y_origin) = fitted::<_, i32>(y_axis.points.start);
    let part = Part {
      at: Point {
        x: x_origin,
        y: y_origin,
      },
      size: Size {
        width: x_axis
          .points
          .end
          .within_limits_subtract(x_axis.points.start),
        height: y_axis
          .points
          .end
          .within_limits_subtract(y_axis.points.start),
      },
    };

    Ok(fits.then_some(Self { part, area }))
  }
}

struct AlignedAxis {
  points: std::ops::Range<u32>,
  device: std::ops::Range<u32>,
}

#[derive(Clone, Copy)]
struct AxisLengths {
  points: u32,
  device: u32,
}

impl AlignedAxis {
  fn of(lengths: AxisLengths, changed: std::ops::Range<u32>) -> Result<Option<Self>, Never> {
    let Ok(common) = common_divisor(lengths);
    Ok(common.and_then(|divisor| {
      let device_step = lengths
        .device
        .checked_div(divisor.get())
        .and_then(NonZeroU32::new);
      let logical_step = lengths.points.checked_div(divisor.get());
      let (step, logical) = match (device_step, logical_step) {
        (Some(step), Some(logical)) => (step, logical),
        (None, _) | (_, None) => return None,
      };
      const TEXTURE_FILTER_BORDER: u32 = 2;
      let near = changed
        .start
        .within_limits_subtract(TEXTURE_FILTER_BORDER)
        .checked_div(step.get())?;
      let far = changed
        .end
        .within_limits_add(TEXTURE_FILTER_BORDER)
        .min(lengths.device)
        .div_ceil(step.get());

      Some(Self {
        points: near.within_limits_multiply(logical)..far.within_limits_multiply(logical),
        device: near.within_limits_multiply(step.get())..far.within_limits_multiply(step.get()),
      })
    }))
  }
}

fn common_divisor(lengths: AxisLengths) -> Result<Option<NonZeroU32>, Never> {
  let AxisLengths {
    points: mut a,
    device: mut b,
  } = lengths;

  match (a, b) {
    (0, _) | (_, 0) => return Ok(None),
    (1.., 1..) => {}
  }

  for _ in 0..64 {
    match NonZeroU32::new(b) {
      None => return Ok(NonZeroU32::new(a)),
      Some(divisor) => (a, b) = (b, a.wrapping_rem(divisor.get())),
    }
  }

  Ok(None)
}

struct Rows {
  stride: u64,
  left: u64,
  wide: u64,
  top: u32,
  height: u32,
}

impl Rows {
  fn span<'a>(&self, line: &'a [u8]) -> io::Result<&'a [u8]> {
    let Ok(left) = index(self.left);
    let Ok(right) = index(self.left.within_limits_add(self.wide));

    match line.get(left..right) {
      Some(span) => Ok(span),
      None => invalid_pixels(),
    }
  }

  fn span_mut<'a>(&self, line: &'a mut [u8]) -> io::Result<&'a mut [u8]> {
    let Ok(left) = index(self.left);
    let Ok(right) = index(self.left.within_limits_add(self.wide));

    match line.get_mut(left..right) {
      Some(span) => Ok(span),
      None => invalid_pixels(),
    }
  }
}

fn invalid_pixels<T>() -> io::Result<T> {
  Err(io::Error::new(
    io::ErrorKind::InvalidInput,
    "pixels do not fit the retained frame",
  ))
}

pub struct Patch {
  area: Area,
  pixels: Vec<u8>,
}

impl Patch {
  pub fn extract(size: Size<u32>, pixels: &[u8], area: Area) -> io::Result<Self> {
    require_size(size, pixels)?;
    let rows = area.rows(size)?;
    let Ok(stride) = index(rows.stride);
    let Ok(top) = index(rows.top);
    let Ok(height) = index(rows.height);
    let Ok(bytes) = index(rows.wide.within_limits_multiply(u64::from(rows.height)));
    let mut patch = Vec::new();
    patch
      .try_reserve_exact(bytes.min(pixels.len()))
      .map_err(io::Error::other)?;

    for line in pixels.chunks_exact(stride.max(1)).skip(top).take(height) {
      let span = rows.span(line)?;
      patch.extend_from_slice(span);
    }

    Ok(Self {
      area,
      pixels: patch,
    })
  }

  pub fn crop(&self, area: Area) -> io::Result<Self> {
    let Ok(bounds) = self.crop_bounds(area);

    match bounds {
      AreaBounds::Within => {}
      AreaBounds::Outside => return invalid_pixels(),
    }

    let Ok(size) = self.tile_size();
    let local = Area {
      left: area.left.within_limits_subtract(self.area.left),
      top: area.top.within_limits_subtract(self.area.top),
      right: area.right.within_limits_subtract(self.area.left),
      bottom: area.bottom.within_limits_subtract(self.area.top),
    };
    let cropped = Self::extract(size, &self.pixels, local)?;

    Ok(Self { area, ..cropped })
  }

  fn crop_bounds(&self, area: Area) -> core::result::Result<AreaBounds, Never> {
    Ok(match AreaBounds::from(area.left >= self.area.left) {
      AreaBounds::Within => match AreaBounds::from(area.top >= self.area.top) {
        AreaBounds::Within => {
          let Ok(area_bounds) = self.crop_bounds_for_within(area);
          area_bounds
        }
        AreaBounds::Outside => AreaBounds::Outside,
      },
      AreaBounds::Outside => AreaBounds::Outside,
    })
  }

  fn crop_bounds_for_within(&self, area: Area) -> Result<AreaBounds, Never> {
    Ok(match AreaBounds::from(area.right <= self.area.right) {
      AreaBounds::Within => AreaBounds::from(area.bottom <= self.area.bottom),
      AreaBounds::Outside => AreaBounds::Outside,
    })
  }

  pub fn tile_size(&self) -> Result<Size<u32>, Never> {
    let Ok(width) = self.area.width();
    let Ok(height) = self.area.height();

    Ok(Size { width, height })
  }

  pub fn write_tile(&self, buffer: &Shared) -> io::Result<()> {
    crate::memory::LocalSharedMemory::run(buffer.write_pixels(&self.pixels))
  }

  #[doc = "Restore the captured rectangle into a full frame, preserving all other pixels."]
  pub fn apply(&self, size: Size<u32>, pixels: &mut [u8]) -> io::Result<()> {
    require_size(size, pixels)?;
    let rows = self.area.rows(size)?;
    let Ok(stride) = index(rows.stride);
    let Ok(top) = index(rows.top);
    let Ok(height) = index(rows.height);
    let Ok(wide) = index(rows.wide);
    let lines = pixels
      .chunks_exact_mut(stride.max(1))
      .skip(top)
      .take(height);

    for (target, source) in lines.zip(self.pixels.chunks_exact(wide.max(1))) {
      let span = rows.span_mut(target)?;

      #[cfg_attr(
        dylint_lib = "explicit056_no_hidden_panic_api",
        expect(
          explicit056_no_hidden_panic_api,
          reason = "Both rows use the same patch width. The source is an exact-width chunk and the destination is a checked range of that width."
        )
      )]
      span.copy_from_slice(source);
    }

    Ok(())
  }
}

fn require_size(size: Size<u32>, pixels: &[u8]) -> io::Result<()> {
  let bytes = u64::from(size.width)
    .within_limits_multiply(u64::from(size.height))
    .within_limits_multiply(u64::from(PIXEL));
  let Ok(length) = index(bytes);

  match (length, pixels.len().cmp(&length)) {
    (1.., core::cmp::Ordering::Equal) => Ok(()),
    (_, _) => invalid_pixels(),
  }
}

#[doc = "A single repaint can move a marker between two independent device rectangles."]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Areas {
  One(Area),
  Pair([Area; 2]),
}

impl From<Area> for Areas {
  fn from(area: Area) -> Self {
    Self::One(area)
  }
}

impl Area {
  fn pixel_count(self) -> Result<u64, Never> {
    let Ok(width) = self.width();
    let Ok(height) = self.height();
    Ok(u64::from(width).within_limits_multiply(u64::from(height)))
  }
}

impl From<Bounds<u32>> for Area {
  fn from(bounds: Bounds<u32>) -> Self {
    Self {
      left: bounds.x0,
      top: bounds.y0,
      right: bounds.x1,
      bottom: bounds.y1,
    }
  }
}

impl From<Area> for Bounds<u32> {
  fn from(area: Area) -> Self {
    Self {
      x0: area.left,
      y0: area.top,
      x1: area.right,
      y1: area.bottom,
    }
  }
}

impl From<PixelRegions> for Areas {
  fn from(regions: PixelRegions) -> Self {
    match regions {
      PixelRegions::One(area) => Self::One(area.into()),
      PixelRegions::Pair(pair) => Self::Pair(pair.map(Area::from)),
    }
  }
}

impl From<Areas> for PixelRegions {
  fn from(areas: Areas) -> Self {
    match areas {
      Areas::One(area) => Self::One(area.into()),
      Areas::Pair(pair) => Self::Pair(pair.map(Bounds::from)),
    }
  }
}

impl Areas {
  fn parts(&self) -> Result<&[Area], Never> {
    Ok(match self {
      Self::One(area) => std::slice::from_ref(area),
      Self::Pair(areas) => areas,
    })
  }

  fn validate(self, size: Size<u32>) -> io::Result<Change> {
    let Ok(parts) = self.parts();

    for &part in parts {
      let _rows = part.rows(size)?;
    }

    let Ok(areas) = match self {
      Areas::One(_) => Ok(self),
      Areas::Pair([first, second]) => Areas::pair(first, second),
    };

    let Ok(change) = areas.coverage(size);
    Ok(change)
  }

  fn coverage(self, size: Size<u32>) -> Result<Change, Never> {
    match self {
      Areas::One(area) => {
        let Ok(count) = area.pixel_count();
        let full = u64::from(size.width).within_limits_multiply(u64::from(size.height));

        Ok(match checked_in(count, full..) {
          Ok(_) => Change::Full,
          Err(OutsideRange(_)) => Change::Partial(self),
        })
      }
      Areas::Pair(_) => Ok(Change::Partial(self)),
    }
  }

  fn pair(first: Area, second: Area) -> Result<Self, Never> {
    Self::One(first).include(second)
  }

  fn include(self, area: Area) -> Result<Self, Never> {
    let Ok(combined) = PixelRegions::from(self).include(area.into());
    Ok(combined.into())
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
  Clean,
  Partial(Areas),
  Full,
}

impl Change {
  pub(super) fn parts<'a>(&'a self, full: &'a Area) -> Result<&'a [Area], Never> {
    match self {
      Self::Clean => Ok(&[]),
      Self::Partial(areas) => areas.parts(),
      Self::Full => Ok(std::slice::from_ref(full)),
    }
  }

  #[must_use]
  fn union(self, other: Self) -> Result<Self, Never> {
    Ok(match (self, other) {
      (Self::Full, Self::Full | Self::Partial(_) | Self::Clean)
      | (Self::Clean | Self::Partial(_), Self::Full) => Self::Full,
      (Self::Clean, remaining @ (Self::Clean | Self::Partial(_)))
      | (remaining @ Self::Partial(_), Self::Clean) => remaining,
      (Self::Partial(mut total), Self::Partial(added)) => {
        let Ok(parts) = added.parts();

        for &area in parts {
          let Ok(combined) = total.include(area);
          total = combined;
        }

        Self::Partial(total)
      }
    })
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Revision(u64);

#[derive(Default)]
struct History {
  current: Revision,
  recent: VecDeque<Change>,
}

enum Request {
  Invalidate(Change),
  Commit {
    buffer: BufferRevision,
    shown: BufferRevision,
  },
}

#[derive(Clone, Copy)]
pub(super) struct Commit {
  pub(super) repair: Change,
  pub(super) damage: Change,
  pub(super) revision: BufferRevision,
}

#[doc = "Opaque buffers belong to an external scene. Keep their revisions separate"]
#[doc = "from the surface's retained ARGB pixels, which have a different lifetime."]
#[derive(Default)]
pub(super) struct OpaqueHistory(History);

impl OpaqueHistory {
  pub(super) fn plan(
    &mut self,
    size: Size<u32>,
    rows: std::ops::Range<u32>,
    buffer: BufferRevision,
    shown: BufferRevision,
  ) -> io::Result<Commit> {
    let change = match (
      shown.0,
      rows.start.cmp(&rows.end),
      rows.end.cmp(&size.height),
      rows.start,
    ) {
      (Some(_), Ordering::Less, Ordering::Less, _)
      | (Some(_), Ordering::Less, Ordering::Equal, 1..) => Change::Partial(Areas::One(Area {
        left: 0,
        right: size.width,
        top: rows.start,
        bottom: rows.end,
      })),
      _ => Change::Full,
    };
    let Ok(_) = History::apply_to(&mut self.0, Request::Invalidate(change));
    let Ok(commit) = History::apply_to(&mut self.0, Request::Commit { buffer, shown });
    commit.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
  }
}

impl EffectDependencies for Commit {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

#[doc = "Authorize Initialize by the retained scene -> none"]
#[doc = "Authorize Invalidate by the owner of the painted pixels -> none"]
#[doc = "Authorize Commit by the surface with its buffer and displayed revisions -> Commit"]
#[doc = "Owner = Each retained scene owns a separate revision history."]
#[doc = "Lifetime = 8 most recent invalidations for that scene."]
#[doc = "Cost = 2 bounded history scans per commit for buffer repair and display damage."]
#[doc = "Failure = Missing revisions require a full redraw."]
#[doc = "Recovery = A successful upload can record the current revision for reuse."]
#[doc = "Late events = Revisions older than the retained window require full repair."]
impl SingleEffectMachine for History {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Commit;

  fn initialize(
    _input: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Commit>, Never> {
    let state = match previous {
      Some(history) => history,
      None => Self::default(),
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Commit>, Never> {
    let effect = match request {
      Request::Invalidate(Change::Clean) => None,
      Request::Invalidate(change @ (Change::Full | Change::Partial(_))) => {
        state.current = Revision(state.current.0.wrapping_add(1));
        let Ok(history_limit) = index(HISTORY);

        match ::core::cmp::PartialOrd::partial_cmp(&(state.recent.len()), &(history_limit)) {
          Some(::core::cmp::Ordering::Equal) => {
            let _oldest = state.recent.pop_front();
          }
          Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater) | None => {}
        }

        state.recent.push_back(change);
        None
      }
      Request::Commit { buffer, shown } => {
        let revision = BufferRevision(Some(state.current));
        let Ok(repair) = state.since(buffer);
        let Ok(damage) = state.since(shown);
        Some(Commit {
          repair,
          damage,
          revision,
        })
      }
    };

    Ok(SingleTransition { state, effect })
  }
}

impl History {
  #[must_use]
  fn since(&self, revision: BufferRevision) -> Result<Change, Never> {
    let since = match revision.0 {
      Some(previous) => self.current.0.wrapping_sub(previous.0),
      None => return Ok(Change::Full),
    };
    let Ok(steps) = index(since);

    Ok(
      match ::core::cmp::PartialOrd::partial_cmp(&(steps), &(self.recent.len())) {
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => self
          .recent
          .iter()
          .rev()
          .take(steps)
          .copied()
          .fold(Change::Clean, |total, change| {
            let Ok(combined) = total.union(change);
            combined
          }),
        Some(::core::cmp::Ordering::Greater) | None => Change::Full,
      },
    )
  }
}

#[doc = "The revision of a buffer owned by the same retained scene."]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BufferRevision(Option<Revision>);

#[derive(Clone, Copy)]
pub(super) enum Ownership {
  Released(BufferRevision),
  Submitted(BufferRevision),
}

impl Default for Ownership {
  fn default() -> Self {
    Self::Released(BufferRevision::default())
  }
}

pub(super) enum BufferEvent {
  Release,
  Inherit(BufferRevision),
  Submit(BufferRevision),
}

#[doc = "Authorize Initialize by the buffer pool -> none"]
#[doc = "Authorize Inherit by the retained scene -> none"]
#[doc = "Authorize Submit by the surface attaching the buffer -> none"]
#[doc = "Authorize Release by the compositor for this buffer -> none"]
#[doc = "Owner = The buffer pool tracks the revision of each individual Wayland buffer."]
#[doc = "Lifetime = 1 outstanding attachment until release."]
#[doc = "Cost = 1 revision and one ownership state per buffer."]
#[doc = "Failure = Repeated submission leaves the acquired buffer unchanged."]
#[doc = "Recovery = Release permits a new attachment using the recorded revision."]
#[doc = "Late events = Duplicate release preserves the existing revision."]
impl SingleEffectMachine for Ownership {
  type Input = ();
  type State = Self;
  type Request = BufferEvent;
  type Effect = Never;

  fn initialize(
    _input: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Never>, Never> {
    let state = match previous {
      Some(ownership) => ownership,
      None => Self::default(),
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: BufferEvent) -> Result<SingleTransition<Self, Never>, Never> {
    let next = match (state, request) {
      (Self::Submitted(revision) | Self::Released(revision), BufferEvent::Release) => {
        Self::Released(revision)
      }
      (Self::Released(_), BufferEvent::Inherit(revision)) => Self::Released(revision),
      (Self::Submitted(_), BufferEvent::Inherit(revision))
      | (Self::Released(_), BufferEvent::Submit(revision)) => Self::Submitted(revision),
      (Self::Submitted(_), BufferEvent::Submit(_)) => state,
    };

    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

impl Ownership {
  #[must_use]
  pub(super) fn held(self) -> Result<Buffer, Never> {
    Ok(match self {
      Self::Submitted(_) => Buffer::Acquired,
      Self::Released(_) => Buffer::Released,
    })
  }

  #[must_use]
  pub(super) fn revision(self) -> Result<BufferRevision, Never> {
    Ok(match self {
      Self::Submitted(revision) | Self::Released(revision) => revision,
    })
  }

  pub(super) fn request(&mut self, event: BufferEvent) -> Result<(), Never> {
    let Ok(next) = Self::handle(*self, event);
    *self = next.state;

    Ok(())
  }
}

enum PartialUpload {
  ContiguousBand,
  PerRow,
}

impl From<bool> for PartialUpload {
  fn from(coalesce: bool) -> Self {
    match coalesce {
      true => Self::ContiguousBand,
      false => Self::PerRow,
    }
  }
}

#[derive(Default)]
pub struct Retained {
  size: Size<u32>,
  pixels: Vec<u8>,
  history: History,
}

impl Retained {
  #[doc = "Keep the revision sequence so a spare cannot match a new scene by accident."]
  pub(super) fn discard(&mut self) -> Result<(), Never> {
    self.size = Size::default();
    self.pixels.clear();
    self.invalidate(Change::Full)
  }

  pub(super) fn inherit(
    &mut self,
    device: Size<u32>,
    pixels: Vec<u8>,
  ) -> io::Result<BufferRevision> {
    require_size(device, &pixels)?;
    self.size = device;
    self.pixels = pixels;
    let Ok(()) = self.invalidate(Change::Full);

    Ok(BufferRevision(Some(self.history.current)))
  }

  #[doc = "Repaint the supplied area in the retained frame. The painter receives the full pixel buffer and confines writes to the area."]
  pub fn paint(
    &mut self,
    area: Area,
    paint: impl FnOnce(&mut [u8]) -> Result<(), Never>,
  ) -> io::Result<()> {
    self.paint_with(area, &mut (), |pixels, ()| paint(pixels))
  }

  #[doc = "Validate all supplied rectangles, then paint their pixels once in one revision."]
  pub fn paint_with<Dependency>(
    &mut self,
    area: impl Into<Areas>,
    dependency: &mut Dependency,
    paint: impl FnOnce(&mut [u8], &mut Dependency) -> Result<(), Never>,
  ) -> io::Result<()> {
    let areas = Into::<Areas>::into(area);
    let change = areas.validate(self.size)?;
    let Ok(()) = paint(&mut self.pixels, dependency);
    let Ok(()) = self.invalidate(change);

    Ok(())
  }

  #[doc = "Repaint the entire retained frame, reusing its allocation when possible."]
  pub fn repaint(
    &mut self,
    size: Size<u32>,
    paint: impl FnOnce(&mut [u8]) -> Result<(), Never>,
  ) -> io::Result<()> {
    self.repaint_with(size, &mut (), |pixels, ()| paint(pixels))
  }

  #[doc = "Repaint the entire retained frame with a mutable drawing dependency."]
  pub fn repaint_with<Dependency>(
    &mut self,
    size: Size<u32>,
    dependency: &mut Dependency,
    paint: impl FnOnce(&mut [u8], &mut Dependency) -> Result<(), Never>,
  ) -> io::Result<()> {
    let bytes = u64::from(size.width)
      .within_limits_multiply(u64::from(size.height))
      .within_limits_multiply(u64::from(PIXEL));

    match (bytes, bytes.cmp(&u64::from(i32::MAX.cast_unsigned()))) {
      (0, _) | (_, Ordering::Greater) => return invalid_pixels(),
      (_, Ordering::Less | Ordering::Equal) => {}
    }

    let Ok(length) = index(bytes);
    self
      .pixels
      .try_reserve_exact(
        length
          .within_limits_subtract(self.pixels.len())
          .min(const { 2_147_483_647 }),
      )
      .map_err(io::Error::other)?;
    self.pixels.resize(length.min(const { 2_147_483_647 }), 0);
    let Ok(()) = paint(&mut self.pixels, dependency);
    self.size = size;
    let Ok(()) = self.invalidate(Change::Full);

    Ok(())
  }

  pub fn replace(&mut self, size: Size<u32>, pixels: Vec<u8>) -> io::Result<()> {
    require_size(size, &pixels)?;
    let change = match Equality::from(size == self.size) {
      Equality::Equal => {
        let Ok(damage) = Area::between(size, &self.pixels, &pixels);
        damage.map_or(Change::Clean, |area| Change::Partial(Areas::One(area)))
      }
      Equality::Unequal => Change::Full,
    };

    self.size = size;
    self.pixels = pixels;
    let Ok(()) = self.invalidate(change);

    Ok(())
  }

  pub fn patch(&mut self, patch: &Patch) -> io::Result<()> {
    patch.apply(self.size, &mut self.pixels)?;
    let Ok(()) = self.invalidate(Change::Partial(Areas::One(patch.area)));

    Ok(())
  }

  pub fn copy_to(&mut self, buffer: &Shared, revision: &mut BufferRevision) -> io::Result<()> {
    let _damage = self.prepare(buffer, revision, BufferRevision::default())?;
    Ok(())
  }

  #[must_use]
  pub(super) fn damage_since(&self, revision: BufferRevision) -> Result<Change, Never> {
    self.history.since(revision)
  }

  pub(super) fn prepare(
    &mut self,
    buffer: &Shared,
    revision: &mut BufferRevision,
    shown: BufferRevision,
  ) -> io::Result<Change> {
    let request = Request::Commit {
      buffer: *revision,
      shown,
    };
    let Ok(effect) = History::apply_to(&mut self.history, request);
    let commit = match effect {
      Some(commit) => commit,
      None => return invalid_pixels(),
    };

    self.repair(buffer, commit.repair)?;
    *revision = commit.revision;

    Ok(commit.damage)
  }

  fn repair(&self, buffer: &Shared, change: Change) -> io::Result<()> {
    match change {
      Change::Clean => Ok(()),
      Change::Full => crate::memory::LocalSharedMemory::run(buffer.write_pixels(&self.pixels)),
      Change::Partial(areas) => {
        let Ok(parts) = areas.parts();

        for &area in parts {
          self.write_partial(buffer, area)?;
        }

        Ok(())
      }
    }
  }

  fn write_partial(&self, buffer: &Shared, area: Area) -> io::Result<()> {
    let rows = area.rows(self.size)?;
    let Ok(coalesce) = Self::prepare_partial(&rows);

    match coalesce {
      PartialUpload::ContiguousBand => self.write_band(buffer, rows),
      PartialUpload::PerRow => self.write_rows(buffer, rows),
    }
  }

  fn write_band(&self, buffer: &Shared, rows: Rows) -> io::Result<()> {
    let start = u64::from(rows.top).within_limits_multiply(rows.stride);
    let length = u64::from(rows.height).within_limits_multiply(rows.stride);
    let Ok(from) = index(start);
    let Ok(to) = index(start.within_limits_add(length));
    let band = match self.pixels.get(from..to) {
      Some(band) => band,
      None => return invalid_pixels(),
    };
    crate::memory::LocalSharedMemory::run(buffer.write_pixels_at(band, start))?;
    Ok(())
  }

  fn write_rows(&self, buffer: &Shared, rows: Rows) -> io::Result<()> {
    let Ok(stride) = index(rows.stride);
    let Ok(top) = index(rows.top);
    let Ok(height) = index(rows.height);
    let sources = self
      .pixels
      .chunks_exact(stride.max(1))
      .enumerate()
      .skip(top)
      .take(height);

    for (row, source) in sources {
      let pixels = rows.span(source)?;
      let Ok(row_index) = fixed_index(row);
      let offset = row_index
        .within_limits_multiply(rows.stride)
        .within_limits_add(rows.left);
      crate::memory::LocalSharedMemory::run(buffer.write_pixels_at(pixels, offset))?;
    }

    Ok(())
  }

  fn prepare_partial(rows: &Rows) -> core::result::Result<PartialUpload, Never> {
    Ok(match PartialUpload::from(rows.height > 1) {
      PartialUpload::ContiguousBand => PartialUpload::from(
        rows.wide.within_limits_multiply(4) >= rows.stride.within_limits_multiply(3),
      ),
      PartialUpload::PerRow => PartialUpload::PerRow,
    })
  }

  #[must_use]
  pub(super) fn size(&self) -> Result<Size<u32>, Never> {
    Ok(self.size)
  }

  pub(super) fn invalidate(&mut self, change: Change) -> Result<(), Never> {
    let Ok(next) = History::handle(
      std::mem::take(&mut self.history),
      Request::Invalidate(change),
    );
    self.history = next.state;

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn mark_ends(pixels: &mut [u8], _: &mut ()) -> Result<(), Never> {
    match pixels.first_chunk_mut::<4>() {
      Some(start) => start.fill(1),
      None => {}
    }

    match pixels.last_chunk_mut::<4>() {
      Some(end) => end.fill(2),
      None => {}
    }

    Ok(())
  }

  #[test]
  fn moving_a_marker_leaves_the_gap_in_the_spare_untouched() -> io::Result<()> {
    let size = Size {
      width: 4,
      height: 2,
    };
    let mut scene = Retained::default();
    let mut spare = scene.inherit(size, vec![0; 32])?;
    let shown = spare;
    let destination = prepare_destination()?;
    let first = Area {
      left: 0,
      top: 0,
      right: 1,
      bottom: 1,
    };
    let last = Area {
      left: 3,
      top: 1,
      right: 4,
      bottom: 2,
    };
    let pair = Areas::Pair([first, last]);

    scene.paint_with(pair, &mut (), mark_ends)?;
    let damage = scene.prepare(&destination, &mut spare, shown)?;
    assert_eq!(damage, Change::Partial(pair));
    assert_eq!(scene.damage_since(spare), Ok(Change::Clean));
    let mut actual = [0; 32];
    crate::memory::LocalSharedMemory::run(destination.read_pixels_at(&mut actual, 0))?;
    assert_eq!(actual.get(..4), Some([1; 4].as_slice()));
    assert_eq!(actual.get(4..28), Some([7; 24].as_slice()));
    assert_eq!(actual.get(28..), Some([2; 4].as_slice()));
    Ok(())
  }

  #[test]
  fn invalid_second_rectangle_refuses_the_entire_paint() -> io::Result<()> {
    let size = Size {
      width: 4,
      height: 2,
    };
    let mut scene = Retained::default();
    let shown = scene.inherit(size, vec![7; 32])?;
    let first = Area {
      left: 0,
      top: 0,
      right: 1,
      bottom: 1,
    };
    let invalid = Area { bottom: 0, ..first };
    let result = scene.paint_with(Areas::Pair([first, invalid]), &mut (), |pixels, ()| {
      pixels.fill(1);
      Ok(())
    });
    assert_eq!(
      result.map_err(|error| error.kind()),
      Err(io::ErrorKind::InvalidInput)
    );
    assert_eq!(scene.damage_since(shown), Ok(Change::Clean));
    assert_eq!(scene.pixels, [7; 32]);
    Ok(())
  }

  #[test]
  fn adjacent_rows_merge_and_a_third_separate_row_keeps_all_damage() {
    let band = |top, bottom| Area {
      left: 0,
      top,
      right: 800,
      bottom,
    };
    let Ok(pair) = Areas::pair(band(0, 60), band(420, 480));
    assert_eq!(
      pair.include(band(60, 120)),
      Ok(Areas::Pair([band(0, 120), band(420, 480)]))
    );
    assert_eq!(pair.include(band(60, 420)), Ok(Areas::One(band(0, 480))));
    assert_eq!(pair.include(band(180, 240)), Ok(Areas::One(band(0, 480))));
  }

  #[test]
  fn an_opaque_spare_repairs_missed_rows_but_only_damages_the_new_change() -> io::Result<()> {
    let mut scene = OpaqueHistory::default();
    let size = Size {
      width: 1280,
      height: 800,
    };
    let empty = BufferRevision::default();
    let first = scene.plan(size, 30..40, empty, empty)?;
    assert_eq!(first.repair, Change::Full);
    assert_eq!(first.damage, Change::Full);
    let second = scene.plan(size, 20..24, empty, first.revision)?;
    let rows = |top, bottom| Area {
      left: 0,
      right: 1280,
      top,
      bottom,
    };
    assert_eq!(second.repair, Change::Full);
    assert_eq!(second.damage, Change::Partial(Areas::One(rows(20, 24))));
    let third = scene.plan(size, 27..28, first.revision, second.revision)?;
    assert_eq!(
      third.repair,
      Change::Partial(Areas::Pair([rows(27, 28), rows(20, 24)]))
    );
    assert_eq!(third.damage, Change::Partial(Areas::One(rows(27, 28))));
    let covered = scene.plan(size, 0..800, second.revision, third.revision)?;
    assert_eq!(covered.repair, Change::Full);
    let recovery = scene.plan(size, 4..5, third.revision, covered.revision)?;
    assert_eq!(recovery.repair, Change::Full);
    Ok(())
  }

  #[test]
  fn invalid_rows_require_complete_repairs() -> io::Result<()> {
    let mut scene = OpaqueHistory::default();
    let size = Size {
      width: 1280,
      height: 800,
    };
    let empty = BufferRevision::default();
    let first = scene.plan(size, 0..800, empty, empty)?;
    let mut shown = first.revision;

    for band in [0..0, 799..801, 800..u32::MAX] {
      let next = scene.plan(size, band, shown, shown)?;
      assert_eq!(next.repair, Change::Full);
      assert_eq!(next.damage, Change::Full);
      shown = next.revision;
    }

    Ok(())
  }

  #[test]
  fn expired_opaque_history_requires_a_full_repair() -> io::Result<()> {
    let mut scene = OpaqueHistory::default();
    let size = Size {
      width: 1280,
      height: 800,
    };
    let empty = BufferRevision::default();
    let first = scene.plan(size, 0..800, empty, empty)?;
    let old = first.revision;
    let mut shown = old;

    for _ in 0..HISTORY {
      let commit = scene.plan(size, 2..3, shown, shown)?;
      shown = commit.revision;
    }

    let next = scene.plan(size, 4..5, old, shown)?;
    assert_eq!(next.repair, Change::Full);
    Ok(())
  }

  #[test]
  fn a_patch_rejects_a_truncated_frame_before_writing() -> io::Result<()> {
    let size = Size {
      width: 2,
      height: 2,
    };
    let area = Area {
      left: 0,
      top: 0,
      right: 1,
      bottom: 1,
    };
    let patch = Patch::extract(size, &[7; 16], area)?;
    let mut short = [0; 15];
    assert!(
      matches!(patch.apply(size, &mut short), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    );
    assert_eq!(short, [0; 15]);
    Ok(())
  }

  #[test]
  fn a_spare_from_before_a_packed_upload_cannot_match_the_next_scene() -> io::Result<()> {
    let size = Size {
      width: 4,
      height: 2,
    };
    let mut retained = Retained::default();
    let mut spare = retained.inherit(size, vec![7; 32])?;
    let destination = prepare_destination()?;

    let Ok(()) = retained.discard();
    let Ok(empty) = retained.size();
    assert_eq!(empty, Size::default());
    let _next = retained.inherit(size, vec![19; 32])?;
    let damage = retained.prepare(&destination, &mut spare, BufferRevision::default())?;
    let mut actual = [0; 32];
    crate::memory::LocalSharedMemory::run(destination.read_pixels_at(&mut actual, 0))?;
    assert_eq!(damage, Change::Full);
    assert_eq!(actual, [19; 32]);

    Ok(())
  }

  #[cfg(test)]
  fn prepare_destination() -> io::Result<Shared> {
    let destination = crate::memory::LocalSharedMemory::run(Shared::of(32))?;
    crate::memory::LocalSharedMemory::run(destination.write_pixels(&[7; 32]))?;
    Ok(destination)
  }

  #[test]
  fn adopting_a_displayed_frame_keeps_the_first_update_damage_local() -> io::Result<()> {
    let size = Size {
      width: 4,
      height: 2,
    };
    let mut retained = Retained::default();
    let shown = retained.inherit(size, vec![7; 32])?;
    let destination = crate::memory::LocalSharedMemory::run(Shared::of(32))?;
    let mut reusable = BufferRevision::default();
    let cursor = prepare_cursor(&mut retained)?;
    let damage = retained.prepare(&destination, &mut reusable, shown)?;
    let mut actual = [0; 32];
    crate::memory::LocalSharedMemory::run(destination.read_pixels_at(&mut actual, 0))?;

    assert_eq!(damage, Change::Partial(Areas::One(cursor)));
    assert_eq!(
      actual,
      [
        7, 7, 7, 7, 255, 255, 255, 255, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 255, 255, 255, 255,
        7, 7, 7, 7, 7, 7, 7, 7,
      ],
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_cursor(retained: &mut Retained) -> io::Result<Area> {
    let cursor = Area {
      left: 1,
      top: 0,
      right: 2,
      bottom: 2,
    };

    retained.paint(cursor, |pixels| {
      for row in pixels.chunks_exact_mut(16) {
        match row.get_mut(4..8) {
          Some(pixel) => pixel.fill(255),
          None => {}
        }
      }

      Ok(())
    })?;
    Ok(cursor)
  }

  #[test]
  fn cropping_a_patch_matches_extracting_the_same_region_of_the_frame() -> io::Result<()> {
    let size = Size {
      width: 5,
      height: 4,
    };
    let pixels: Vec<u8> = (0..80).collect();
    let captured = Patch::extract(
      size,
      &pixels,
      Area {
        left: 1,
        top: 1,
        right: 5,
        bottom: 4,
      },
    )?;
    let area = Area {
      left: 2,
      top: 2,
      right: 4,
      bottom: 4,
    };
    let expected = Patch::extract(size, &pixels, area)?;
    let cropped = captured.crop(area)?;

    assert_eq!(cropped.area, area);
    assert_eq!(cropped.pixels, expected.pixels);
    assert!(matches!(
      captured.crop(Area { left: 0, ..area }),
      Err(fault) if fault.kind() == io::ErrorKind::InvalidInput
    ));

    Ok(())
  }

  #[test]
  fn a_released_buffer_repairs_missed_pixels_without_expanding_commit_damage() -> io::Result<()> {
    let size = Size {
      width: 4,
      height: 2,
    };
    let destination = crate::memory::LocalSharedMemory::run(Shared::of(32))?;
    let mut retained = Retained::default();
    let (mut older, mut shown) = prepare_older(size, &destination, &mut retained)?;

    let first = Area {
      left: 0,
      top: 0,
      right: 1,
      bottom: 1,
    };
    let second = Area {
      left: 3,
      top: 1,
      right: 4,
      bottom: 2,
    };
    let first_patch = Patch::extract(size, &[1; 32], first)?;
    let second_patch =
      prepare_second_patch(size, &mut retained, &mut shown, second, &first_patch)?;

    let damage = retained.prepare(&destination, &mut older, shown)?;
    assert_eq!(damage, Change::Partial(Areas::One(second)));
    verify_patches(size, destination, [first_patch, second_patch])
  }

  fn verify_patches(
    size: Size<u32>,
    destination: Shared,
    [first_patch, second_patch]: [Patch; 2],
  ) -> io::Result<()> {
    let mut actual = [0; 32];
    crate::memory::LocalSharedMemory::run(destination.read_pixels_at(&mut actual, 0))?;
    let mut expected = [0; 32];
    first_patch.apply(size, &mut expected)?;
    second_patch.apply(size, &mut expected)?;

    assert_eq!(actual, expected);

    Ok(())
  }

  #[cfg(test)]
  fn prepare_older(
    size: Size<u32>,
    destination: &Shared,
    retained: &mut Retained,
  ) -> io::Result<(BufferRevision, BufferRevision)> {
    retained.replace(size, vec![0; 32])?;
    let mut older = BufferRevision::default();
    let mut shown = BufferRevision::default();
    retained.copy_to(destination, &mut older)?;
    let initial_frame = crate::memory::LocalSharedMemory::run(Shared::of(32))?;
    retained.copy_to(&initial_frame, &mut shown)?;
    Ok((older, shown))
  }

  #[cfg(test)]
  fn prepare_second_patch(
    size: Size<u32>,
    retained: &mut Retained,
    shown: &mut BufferRevision,
    second: Area,
    first_patch: &Patch,
  ) -> io::Result<Patch> {
    let second_patch = Patch::extract(size, &[2; 32], second)?;
    retained.patch(first_patch)?;
    let another = crate::memory::LocalSharedMemory::run(Shared::of(32))?;
    retained.copy_to(&another, shown)?;
    retained.patch(&second_patch)?;
    Ok(second_patch)
  }
}
