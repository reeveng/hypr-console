//! A loop, made into a picture that rests and then stirs.
//!
//! An artist's wallpaper is a video: nine to twenty-two seconds, thirty frames
//! a second, every frame a whole picture. Played as it is, the compositor
//! redraws the screen thirty times a second for as long as the machine is on,
//! and this machine runs off a battery. The `theme.md` note in Orbit has the
//! argument in full; the short of it is that a WebP frame declares how long it
//! lasts and the wallpaper daemon sleeps in `poll()` for exactly that long, so
//! a picture that rests costs nothing at all while it is resting.
//!
//! So the loop is cut down to two things. A still, which is what is on the
//! screen almost all of the time, and a stir, which is a few seconds of the
//! artist's animation played out of it and back into it.
//!
//! Two problems come with cutting a loop short, and both are solved here.
//!
//! The first is where to cut. The stir has to end somewhere it can jump back to
//! the still without the jump being seen, so the slice taken is the one whose
//! last frame is nearest its first: `stir` measures every candidate and takes
//! the closest. A loop of frogs bobbing on water has such a stretch in it about
//! once a cycle, and finding it is cheaper than asking someone to.
//!
//! The second is size. Every frame at the size of this screen is four megabytes
//! before it is compressed, and a picture made of fifty of them is not a
//! wallpaper, it is a video by another name. But almost nothing in these
//! pictures moves: a campfire flickers, some water shifts, and the rest of the
//! frame is the same paint it was a second ago. `changed` finds the rectangle
//! that actually differs from the frame before it, and only that rectangle is
//! encoded. The frames are muxed to neither blend nor dispose, so a rectangle
//! painted over the still leaves the rest of the still exactly where it was.

use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index};

const THE_FIRST_FRAME: u32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patch {
  pub x: u32,
  pub y: u32,
  pub width: u32,
  pub height: u32,
}

impl Patch {
  pub fn whole(size: Size<u32>) -> Result<Self, Never> {
    Ok(Patch {
      x: 0,
      y: 0,
      width: size.width,
      height: size.height,
    })
  }

  pub fn area(&self) -> Result<u64, Never> {
    Ok(u64::from(self.width).saturating_mul(u64::from(self.height)))
  }
}

pub fn apart(one: &[u8], other: &[u8]) -> Result<f64, Never> {
  let mut total = 0u64;
  let mut counted = 0u64;

  for (first, second) in one.iter().step_by(7).zip(other.iter().step_by(7)) {
    total = total.saturating_add(u64::from(first.abs_diff(*second)));
    counted = counted.saturating_add(1);
  }

  let Ok(seen) = total.float();
  let Ok(many) = counted.float();

  Ok(match counted {
    0 => 0.0,
    _ => seen / many,
  })
}

pub fn stir(frames: &[Vec<u8>], want: u32) -> Result<(u32, u32), Never> {
  let Ok(many) = fitted::<_, u32>(frames.len());

  match (want, many.cmp(&want)) {
    (0, _) | (_, std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => {
      return Ok((0, many.saturating_sub(1)));
    }
    (1.., std::cmp::Ordering::Greater) => {}
  }

  let gap = |one: &u32| {
    let Ok(here) = index(*one);
    let Ok(there) = index(one.saturating_add(want));

    match (frames.get(here), frames.get(there)) {
      (Some(here_2), Some(there_2)) => {
        let Ok(apart) = apart(here_2, there_2);

        apart
      }
      (Some(_), None) | (None, _) => f64::INFINITY,
    }
  };

  let closest =
    (0..many.saturating_sub(want)).min_by(|one, other| gap(one).total_cmp(&gap(other)));

  let best = match closest {
    Some(best) => best,
    None => THE_FIRST_FRAME,
  };

  Ok((best, best.saturating_add(want)))
}

enum PixelChange {
  Moved,
  Still,
}

impl From<bool> for PixelChange {
  fn from(moved: bool) -> Self {
    match moved {
      true => Self::Moved,
      false => Self::Still,
    }
  }
}

pub fn changed(
  before: &[u8],
  after: &[u8],
  wide: u32,
  tolerance: u8,
) -> Result<Option<Patch>, Never> {
  let Ok(rows) = fitted::<_, u32>(before.len().saturating_div(3));

  let tall = rows.saturating_div(wide.max(1));
  let (mut left, mut right) = (wide, 0u32);
  let (mut top, mut bottom) = (tall, 0u32);

  for row in 0..tall {
    for column in 0..wide {
      let Ok(at) = index(
        row
          .saturating_mul(wide)
          .saturating_add(column)
          .saturating_mul(3),
      );
      let moved = match (
        before.get(at..at.saturating_add(3)),
        after.get(at..at.saturating_add(3)),
      ) {
        (Some(before_2), Some(after_2)) => PixelChange::from(
          before_2
            .iter()
            .zip(after_2)
            .any(|(prior, next)| prior.abs_diff(*next) > tolerance),
        ),
        (Some(_), None) | (None, _) => PixelChange::Still,
      };

      match moved {
        PixelChange::Moved => {
          left = left.min(column);
          right = right.max(column);
          top = top.min(row);
          bottom = bottom.max(row);
        }
        PixelChange::Still => {}
      }
    }
  }

  match left.cmp(&right) {
    std::cmp::Ordering::Greater => return Ok(None),
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
  }

  let x = left & !1;
  let y = top & !1;

  Ok(Some(Patch {
    x,
    y,
    width: right.saturating_sub(x).saturating_add(1),
    height: bottom.saturating_sub(y).saturating_add(1),
  }))
}

pub fn cut(frame: &[u8], wide: u32, patch: &Patch) -> Result<Vec<u8>, Never> {
  let area = patch.area()?;

  let Ok(room) = index(area.saturating_mul(3));

  let mut out = Vec::with_capacity(frame.len().min(room));

  for row in patch.y..patch.y.saturating_add(patch.height) {
    let Ok(from) = index(
      row
        .saturating_mul(wide)
        .saturating_add(patch.x)
        .saturating_mul(3),
    );
    let Ok(wanted) = index(
      row
        .saturating_mul(wide)
        .saturating_add(patch.x)
        .saturating_add(patch.width)
        .saturating_mul(3),
    );

    match frame.get(from..wanted) {
      Some(row_2) => out.extend_from_slice(row_2),
      None => {}
    }
  }

  Ok(out)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn dotted() -> Result<Vec<u8>, Never> {
    let mut picture = vec![30; 192];
    let at = 3_u32.saturating_mul(8).saturating_add(5).saturating_mul(3);
    let Ok(at_2) = console_core_number_conversion::index(at);

    for byte in picture.iter_mut().skip(at_2).take(3) {
      *byte = 200;
    }

    Ok(picture)
  }

  #[test]
  fn two_pictures_the_same_are_no_distance_apart() {
    assert_eq!(apart(&[30; 192], &[30; 192]), Ok(0.0));
  }

  #[test]
  fn a_picture_further_from_another_measures_further() {
    let Ok(near) = apart(&[30; 192], &[40; 192]);

    let Ok(far) = apart(&[30; 192], &[90; 192]);

    assert!(near < far, "{near} was not under {far}");
  }

  #[test]
  fn the_stir_is_the_slice_that_ends_nearest_where_it_began() {
    let shades = [10, 90, 200, 90, 10, 90, 200];
    let frames: Vec<Vec<u8>> = shades.iter().map(|shade| vec![*shade; 48]).collect();

    assert_eq!(stir(&frames, 4), Ok((0, 4)));
  }

  #[test]
  fn a_loop_shorter_than_the_stir_asked_for_is_taken_whole() {
    let frames: Vec<Vec<u8>> = [0, 20, 40]
      .into_iter()
      .map(|shade| vec![shade; 48])
      .collect();

    assert_eq!(stir(&frames, 9), Ok((0, 2)));
  }

  #[test]
  fn nothing_moving_is_no_rectangle_at_all() {
    assert_eq!(changed(&[30; 192], &[30; 192], 8, 0), Ok(None));
  }

  #[test]
  fn a_change_under_the_tolerance_is_not_a_change() {
    assert_eq!(changed(&[30; 192], &[32; 192], 8, 3), Ok(None));

    let Ok(moved) = changed(&[30; 192], &[40; 192], 8, 3);

    assert!(moved.is_some());
  }

  #[test]
  fn the_rectangle_is_the_bounds_of_what_moved_on_an_even_corner() {
    let Ok(dotted) = dotted();
    let moved = changed(&[30; 192], &dotted, 8, 0);

    assert_eq!(
      moved,
      Ok(Some(Patch {
        x: 4,
        y: 2,
        width: 2,
        height: 2
      }))
    );
  }

  #[test]
  fn a_rectangle_cut_out_holds_that_rectangle_and_no_more() {
    let Ok(picture) = dotted();
    let patch = Patch {
      x: 4,
      y: 2,
      width: 2,
      height: 2,
    };
    let Ok(taken) = cut(&picture, 8, &patch);

    assert_eq!(taken.len(), 12);
    assert_eq!(taken.get(9..12), Some([200, 200, 200].as_slice()));
  }
}
