//! `dwindleRotateSplit` uses a 1920 × 1080 output with gaps and borders off.
//! The expected tile coordinates come from Hyprland v0.56.2's fixture at
//! https://github.com/hyprwm/Hyprland/blob/v0.56.2/hyprtester/src/tests/main/dwindle.cpp#L116.

use console_compositor_layout::{
  BranchChange, LayoutError, RatioChange, Split, SplitAxis, Tiles, Workspace,
};
use console_core_finite_numbers::{FiniteF32, NonZeroPositiveF32};
use console_core_geometry::{Point, Rectangle, Size};

const SCREEN: Rectangle<f64> = Rectangle {
  origin: Point { x: 0.0, y: 0.0 },
  size: Size {
    width: 1920.0,
    height: 1080.0,
  },
};

#[derive(Debug)]
enum FixtureError {
  WorkArea,
  WidthMultiplier,
  Ratio,
}

impl From<LayoutError> for FixtureError {
  fn from(error: LayoutError) -> Self {
    match error {
      LayoutError::InvalidWorkArea => Self::WorkArea,
    }
  }
}

#[test]
fn hyprtester_equal_split_rectangles() -> Result<(), LayoutError> {
  let Ok(split) = Split::equal(SplitAxis::LeftRight);
  let side_by_side = split.tiles(SCREEN)?;

  assert_eq!(
    side_by_side,
    Tiles {
      first: Rectangle {
        origin: SCREEN.origin,
        size: Size {
          width: 960.0,
          height: 1080.0
        },
      },
      second: Rectangle {
        origin: Point { x: 960.0, y: 0.0 },
        size: Size {
          width: 960.0,
          height: 1080.0
        },
      },
    },
  );

  let Ok(stacked) = split.toggled();
  let top_and_bottom = stacked.tiles(SCREEN)?;

  assert_eq!(
    top_and_bottom,
    Tiles {
      first: Rectangle {
        origin: SCREEN.origin,
        size: Size {
          width: 1920.0,
          height: 540.0
        },
      },
      second: Rectangle {
        origin: Point { x: 0.0, y: 540.0 },
        size: Size {
          width: 1920.0,
          height: 540.0
        },
      },
    },
  );

  Ok(())
}

#[test]
fn the_shipped_width_multiplier_chooses_when_to_stack() -> Result<(), FixtureError> {
  let Ok(positive) = NonZeroPositiveF32::of(0.125);
  let multiplier = positive.ok_or(FixtureError::WidthMultiplier)?;

  let room = Rectangle {
    origin: Point { x: -216.0, y: 80.0 },
    size: Size {
      width: 192.0,
      height: 960.0,
    },
  };

  let Ok(split) = Split::automatic(room.size, multiplier);
  let original_tiles = split.tiles(room)?;
  let pane = original_tiles.second;
  let Ok(nested) = Split::automatic(pane.size, multiplier);
  let stacked = nested.tiles(pane)?;

  assert_eq!(
    stacked.second.origin,
    Point {
      x: -120.0,
      y: 560.0
    }
  );
  assert_eq!(
    stacked.second.size,
    Size {
      width: 96.0,
      height: 480.0
    }
  );

  let wider_pane = Rectangle {
    size: Size {
      width: 120.0,
      height: 960.0,
    },
    ..pane
  };
  let Ok(at_equal_aspect) = Split::automatic(wider_pane.size, multiplier);
  let side_by_side = at_equal_aspect.tiles(wider_pane)?;

  assert_eq!(side_by_side.second.origin, Point { x: -60.0, y: 80.0 });
  assert_eq!(
    side_by_side.second.size,
    Size {
      width: 60.0,
      height: 960.0
    }
  );

  Ok(())
}

#[test]
fn exact_and_relative_changes_use_hyprlands_ratio_and_limits() -> Result<(), FixtureError> {
  let Ok(split) = Split::equal(SplitAxis::LeftRight);
  let Ok(relative_amount) = FiniteF32::of(-0.2);
  let delta = relative_amount.ok_or(FixtureError::Ratio)?;
  check_delta(split, delta)
}

#[cfg(test)]
fn check_delta(split: Split, delta: FiniteF32) -> Result<(), FixtureError> {
  let Ok(requested_ratio) = FiniteF32::of(1.6);
  let exact_ratio = requested_ratio.ok_or(FixtureError::Ratio)?;
  let Ok(large_change) = FiniteF32::of(2.0);
  let over_limit = large_change.ok_or(FixtureError::Ratio)?;

  let Ok(relative) = split.resized(RatioChange::By(delta));
  let after_relative = relative.tiles(SCREEN)?;
  let Ok(exact) = relative.resized(RatioChange::To(exact_ratio));
  let after_exact = exact.tiles(SCREEN)?;
  let Ok(clamped) = exact.resized(RatioChange::By(over_limit));
  let after_limit = clamped.tiles(SCREEN)?;

  assert_eq!(after_relative.second.origin, Point { x: 768.0, y: 0.0 });
  assert_eq!(after_exact.second.origin, Point { x: 1536.0, y: 0.0 });
  assert_eq!(after_limit.second.origin, Point { x: 1824.0, y: 0.0 });
  assert_eq!(
    after_limit.second.size,
    Size {
      width: 96.0,
      height: 1080.0
    }
  );

  Ok(())
}

#[test]
fn invalid_work_area_is_reported() {
  let Ok(split) = Split::equal(SplitAxis::LeftRight);
  let inverted = Rectangle {
    size: Size {
      width: -1.0,
      height: 20.0,
    },
    ..SCREEN
  };
  let infinite = Rectangle {
    origin: Point {
      x: f64::INFINITY,
      y: 0.0,
    },
    ..SCREEN
  };

  assert_eq!(split.tiles(inverted), Err(LayoutError::InvalidWorkArea));
  assert_eq!(split.tiles(infinite), Err(LayoutError::InvalidWorkArea));
}

#[test]
fn a_new_window_splits_the_focused_tile_and_closing_it_promotes_its_sibling()
-> Result<(), LayoutError> {
  let Ok(mut workspace) = Workspace::empty();
  let Ok(()) = workspace.insert(1, None);
  let Ok(()) = workspace.insert(2, Some(1));
  let Ok(()) = workspace.insert(3, Some(1));

  let arranged = workspace.arrange(SCREEN)?;
  let tiles: Vec<_> = arranged
    .iter()
    .map(|tile| {
      (
        tile.window,
        tile.area.origin.x,
        tile.area.origin.y,
        tile.area.size.width,
        tile.area.size.height,
      )
    })
    .collect();
  assert_eq!(
    tiles,
    [
      (1, 0.0, 0.0, 960.0, 540.0),
      (3, 0.0, 540.0, 960.0, 540.0),
      (2, 960.0, 0.0, 960.0, 1080.0),
    ]
  );
  let Ok(()) = workspace.remove(1);
  let remaining = workspace.arrange(SCREEN)?;
  let tiles_2: Vec<_> = remaining
    .iter()
    .map(|tile| (tile.window, tile.area.size))
    .collect();
  assert_eq!(
    tiles_2,
    [
      (
        3,
        Size {
          width: 960.0,
          height: 1080.0
        }
      ),
      (
        2,
        Size {
          width: 960.0,
          height: 1080.0
        }
      ),
    ]
  );

  Ok(())
}

#[test]
fn aligned_resizes_follow_the_focused_side_and_stop_at_a_misaligned_row()
-> Result<(), LayoutError> {
  let mut workspace = two_rows()?;
  let wider = BranchChange::ResizeAligned {
    axis: SplitAxis::LeftRight,
    pixels: 32,
  };
  workspace.adjust(Some(4), wider, SCREEN)?;
  assert_eq!(
    widths(&workspace),
    Ok(vec![(1, 928), (3, 992), (2, 928), (4, 992)])
  );
  workspace.adjust(Some(1), BranchChange::ResizeWindow { x: 16, y: 0 }, SCREEN)?;
  workspace.adjust(Some(4), wider, SCREEN)?;
  assert_eq!(
    widths(&workspace),
    Ok(vec![(1, 944), (3, 976), (2, 896), (4, 1024)])
  );
  Ok(())
}

fn two_rows() -> Result<Workspace, LayoutError> {
  let Ok(mut workspace) = Workspace::empty();
  let Ok(()) = workspace.insert(1, None);
  let Ok(()) = workspace.insert(2, Some(1));
  workspace.adjust(Some(1), BranchChange::Toggle, SCREEN)?;
  let Ok(()) = workspace.insert(3, Some(1));
  let Ok(()) = workspace.insert(4, Some(2));
  Ok(workspace)
}

fn widths(workspace: &Workspace) -> Result<Vec<(u64, i32)>, LayoutError> {
  let arranged = workspace.arrange(SCREEN)?;
  Ok(
    arranged
      .iter()
      .map(|tile| {
        let Ok(width) = console_core_number_conversion::whole_i32(tile.area.size.width);
        (tile.window, width)
      })
      .collect(),
  )
}

#[test]
fn a_full_height_column_breaks_an_aligned_row() -> Result<(), LayoutError> {
  let Ok(mut workspace) = Workspace::empty();
  let Ok(()) = workspace.insert(1, None);
  let Ok(()) = workspace.insert(2, Some(1));
  let Ok(()) = workspace.insert(3, Some(2));
  workspace.adjust(Some(2), BranchChange::Toggle, SCREEN)?;
  let Ok(()) = workspace.insert(4, Some(1));
  let Ok(()) = workspace.insert(5, Some(3));
  let taller = BranchChange::ResizeAligned {
    axis: SplitAxis::TopBottom,
    pixels: 32,
  };
  workspace.adjust(Some(1), taller, SCREEN)?;
  let arranged = workspace.arrange(SCREEN)?;
  let heights: Vec<_> = arranged
    .iter()
    .map(|tile| {
      let Ok(height) = console_core_number_conversion::whole_i32(tile.area.size.height);
      (tile.window, height)
    })
    .collect();
  assert_eq!(heights, [(1, 572), (4, 508), (2, 1080), (3, 540), (5, 540)]);
  Ok(())
}

#[test]
fn only_automatic_branches_follow_the_shape_of_their_new_area() -> Result<(), FixtureError> {
  let Ok(mut workspace) = Workspace::empty();
  let Ok(()) = workspace.insert(1, None);
  let Ok(()) = workspace.insert(2, Some(1));
  let Ok(()) = workspace.insert(3, Some(2));
  let Ok(value) = FiniteF32::of(0.5);
  let ratio = value.ok_or(FixtureError::Ratio)?;
  workspace.adjust(
    Some(1),
    BranchChange::Resize(RatioChange::To(ratio)),
    SCREEN,
  )?;

  let automatic = workspace.arrange(SCREEN)?;
  let right = automatic
    .iter()
    .find(|tile| tile.window == 3)
    .map(|tile| tile.area);
  assert_eq!(
    right.map(|area| area.origin),
    Some(Point { x: 1200.0, y: 0.0 })
  );

  workspace.adjust(Some(3), BranchChange::Toggle, SCREEN)?;
  let fixed = workspace.arrange(SCREEN)?;
  let bottom = fixed
    .iter()
    .find(|tile| tile.window == 3)
    .map(|tile| tile.area);
  assert_eq!(
    bottom.map(|area| area.origin),
    Some(Point { x: 480.0, y: 540.0 })
  );

  Ok(())
}
