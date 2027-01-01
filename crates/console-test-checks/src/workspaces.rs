//! The shoulders move between workspaces, and so does a thumb on the bar.
//!
//! The tap is written for the nested desktop because a bar that answers a
//! finger can only be answered by a bar: the daemon is not in this press at
//! all, and what the bar sends the compositor is hyprctl's business rather
//! than the arithmetic's. It went untapped for as long as the bar has drawn
//! workspaces, and the fault was a dispatcher spelled in hyprctl's own words
//! against a lua config, which answers with a lua syntax error no one was
//! reading.
//!
//! Where the slab is, is measured rather than counted in. The workspace you
//! are on wears a pink slab and the rest wear nothing, so the run of pink
//! along a row of the bar is the one in front and its width is what a
//! workspace slab is on this screen; the other one is a slab away, on the side
//! its number puts it. Which of the two windows the session chose to show is
//! read off the same picture rather than assumed, because the nested session
//! brings a window to the front itself and either of them can be it. A check
//! with the places written in it would be pressing wherever the last font
//! change left the bar.
//!
//! The pointer is stood in the middle of the screen before the picture is
//! taken, because the compositor draws a cursor where the last motion left it
//! and a color read under it is the cursor's.

use console_compositor::Window;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_computer_concepts::Equality;
use console_device_external_programs::Program;
use console_core_geometry::{Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_input_controller::effect::{CompositorAction, Payload, WorkspaceTarget};
use console_test_stages::checking::{Body, Check, CheckResult, Why, cannot, not_same, same};
use console_test_stages::desktop::{Desktop, Installed};
use console_test_stages::device::{Device, PATIENCE};
use console_test_stages::here::{Here, TURNS};
use console_test_stages::palette::palette;

pub const RIGHT: Check = Check {
  name: "010-workspaces-right",
  about: "R1 moves to the next workspace.",
  feature: "workspaces",
  since: "2026-08-24",
  bodies: &[Body::Here(right_here), Body::Device(right_there)],
};

pub const LEFT: Check = Check {
  name: "011-workspaces-left",
  about: "L1 moves to the workspace before.",
  feature: "workspaces",
  since: "2026-08-24",
  bodies: &[Body::Here(left_here), Body::Device(left_there)],
};

pub const TAPPED: Check = Check {
  name: "012-a-workspace-on-the-bar-is-tapped",
  about: "A tap on a workspace along the bar moves to it.",
  feature: "workspaces",
  since: "2026-09-19",
  bodies: &[Body::Desktop(tapped_here)],
};

pub const ANOTHER: Check = Check {
  name: "013-the-plus-on-the-bar-opens-a-workspace",
  about: "A tap on the + past the workspaces moves to one that was not there.",
  feature: "workspaces",
  since: "2026-09-20",
  bodies: &[Body::Desktop(another_here)],
};

const WINDOWS: u32 = 2;

const ROW: u32 = 4;

const ALONG: u32 = 400;

fn move_here(stage: &mut Here, button: &str, offset: i32) -> CheckResult {
  stage.press(button)?;

  let Ok(()) = stage.settle(TURNS);
  let Ok(asked) = stage.dispatches();

  same(
    &asked,
    &[CompositorAction::MoveWorkspace {
      target: WorkspaceTarget::Relative(offset),
      carrying: Payload::None,
    }],
    || format!("{button} asked for {asked:?}"),
  )
}

fn right_here(stage: &mut Here) -> CheckResult {
  move_here(stage, "r1", 1)
}

struct Moved {
  was: String,
  now: String,
}

fn moved_by(stage: &mut Device, button: &str) -> Result<Moved, Never> {
  let Ok(was) = stage.workspace();
  let Ok(()) = stage.press(button);
  let Ok(_) = stage.changed(Device::workspace, &was, PATIENCE);
  let Ok(now) = stage.workspace();

  Ok(Moved { was, now })
}

fn right_there(stage: &mut Device) -> CheckResult {
  let Ok(Moved { was, now }) = moved_by(stage, "r1");

  not_same(&now, &was, || format!("still on workspace {was}"))
}

fn left_here(stage: &mut Here) -> CheckResult {
  move_here(stage, "l1", -1)
}

fn left_there(stage: &mut Device) -> CheckResult {
  let Ok(Moved { was, now: there }) = moved_by(stage, "l1");
  let Ok(_) = moved_by(stage, "r1");

  not_same(&there, &was, || format!("L1 left us on {was}"))
}

fn another_here(stage: &mut Desktop) -> CheckResult {
  let () = window_ready(stage)?;
  let wearing = pink()?;
  let () = two_workspaces(stage)?;

  plus_tapped(stage, &wearing)
}

fn window_ready(stage: &mut Desktop) -> CheckResult {
  let Ok(window) = Program::Alacritty.name();
  let Ok(installed) = stage.installed(window);

  match installed {
    Installed::No => cannot("there is no window to open on this machine"),
    Installed::Yes => Ok(()),
  }
}

fn plus_tapped(stage: &mut Desktop, wearing: &str) -> CheckResult {
  let windows = both_opened(stage)?;
  let front = stage.front()?;
  let Ok(past) = console_core_number_conversion::fitted::<_, u32>(
    windows
      .iter()
      .reject(|window_2| window_2.workspace <= front.id)
      .count(),
  );

  aim_and_click(stage, wearing, &windows, past)
}

fn aim_and_click(
  stage: &mut Desktop,
  wearing: &str,
  windows: &[Window],
  past: u32,
) -> CheckResult {
  let (from, wide) = lit(stage, wearing)?;
  let half = wide.within_limits_divide(2);
  let at = from
    .within_limits_add(wide.within_limits_multiply(past.within_limits_add(1)))
    .within_limits_add(half);
  let room = stage.logical()?;
  let () = stage.click_in(console_device_visibility::BAR, (at, ROW))?;
  let () = stage.point((
    room.width.within_limits_divide(2),
    room.height.within_limits_divide(2),
  ))?;

  front_after(stage, windows)
}

fn front_after(stage: &mut Desktop, windows: &[Window]) -> CheckResult {
  let now = stage.front()?;
  let opened = windows.iter().any(|window_3| window_3.workspace == now.id);

  match console_test_stages::device::Ready::from(opened) {
    console_test_stages::device::Ready::Yes => Err(Why::Failed(format!(
      "the + left workspace {} in front, which is one a window was already on",
      now.id
    ))),
    console_test_stages::device::Ready::NotYet => Ok(()),
  }
}

fn pink() -> Result<String, Why> {
  let Ok(wanted) = palette();

  wanted
    .get("pink")
    .cloned()
    .ok_or_else(|| Why::Cannot("the palette says no pink".to_string()))
}

fn two_workspaces(stage: &mut Desktop) -> Result<(), Why> {
  stage.open(r#"hyprctl eval 'hl.exec_cmd("alacritty", {workspace = "1"})'"#)?;
  stage.open(r#"hyprctl eval 'hl.exec_cmd("alacritty", {workspace = "9"})'"#)?;

  Ok(())
}

fn both_opened(stage: &mut Desktop) -> Result<Vec<Window>, Why> {
  let windows = stage.windows()?;

  let Ok(opened) = console_core_number_conversion::fitted::<_, u32>(windows.len());

  match opened {
    WINDOWS => Ok(windows),
    _ => Err(Why::Cannot(format!(
      "{} windows opened rather than {WINDOWS}, so there was no second workspace to tap",
      windows.len()
    ))),
  }
}

fn lit(stage: &mut Desktop, wearing: &str) -> Result<(u32, u32), Why> {
  let room = stage.logical()?;
  let widest = scan_bar(stage, wearing, room.width)?;

  match widest.1 {
    0 => Err(Why::Failed(
      "no workspace along the bar was lit, so there was nothing beside it to tap".to_string(),
    )),
    _ => Ok(widest),
  }
}

struct Run {
  from: u32,
  wide: u32,
  widest: (u32, u32),
}

fn scan_bar(stage: &mut Desktop, wearing: &str, width: u32) -> Result<(u32, u32), Why> {
  let along = ALONG.min(width);
  let mut run = Run {
    from: 0,
    wide: 0,
    widest: (0, 0),
  };

  for across in 0..along {
    let () = one_pixel(stage, wearing, across, &mut run)?;
  }

  Ok(run.widest)
}

fn one_pixel(stage: &mut Desktop, wearing: &str, across: u32, run: &mut Run) -> Result<(), Why> {
  let read = stage.color(Point {
    x: f64::from(across),
    y: f64::from(ROW),
  })?;

  lit_run(Equality::from(read == wearing), across, run)
}

fn lit_run(lit: Equality, across: u32, run: &mut Run) -> Result<(), Why> {
  match lit {
    Equality::Equal => grown(across, run),
    Equality::Unequal => {
      run.wide = 0;

      compared(run)
    }
  }
}

fn grown(across: u32, run: &mut Run) -> Result<(), Why> {
  run.from = match run.wide {
    0 => across,
    _ => run.from,
  };
  run.wide = run.wide.within_limits_add(1);

  compared(run)
}

fn compared(run: &mut Run) -> Result<(), Why> {
  match ::core::cmp::PartialOrd::partial_cmp(&(run.wide), &(run.widest.1)) {
    Some(::core::cmp::Ordering::Greater) => {
      run.widest = (run.from, run.wide);

      Ok(())
    }
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => Ok(()),
  }
}

fn tapped_here(stage: &mut Desktop) -> CheckResult {
  let () = window_ready(stage)?;
  let wearing = pink()?;
  let () = two_workspaces(stage)?;
  let tap = beside_tap(stage, &wearing)?;

  tap_and_check(stage, &wearing, tap)
}

fn beside_tap(stage: &mut Desktop, wearing: &str) -> Result<(u32, i64), Why> {
  let windows = both_opened(stage)?;
  let front = stage.front()?;
  let beside = windows
    .iter()
    .map(|window_2| window_2.workspace)
    .find(|workspace| *workspace != front.id)
    .ok_or_else(|| {
      Why::Cannot("both windows opened on one workspace, so there is only one slab".to_string())
    })?;
  let (from, wide) = lit(stage, wearing)?;
  adjacent_tap((from, wide), (beside, front.id))
}

fn adjacent_tap(
  (from, wide): (u32, u32),
  (beside, front): (i64, i64),
) -> Result<(u32, i64), Why> {
  let half = wide.within_limits_divide(2);
  let at = match ::core::cmp::PartialOrd::partial_cmp(&(beside), &(front)) {
    Some(::core::cmp::Ordering::Less) => from.within_limits_subtract(half),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
      from.within_limits_add(wide).within_limits_add(half)
    }
  };

  Ok((at, beside))
}

fn tap_and_check(stage: &mut Desktop, wearing: &str, tap: (u32, i64)) -> CheckResult {
  let quiet = stage.color(Point {
    x: f64::from(tap.0),
    y: f64::from(ROW),
  })?;
  let () = not_same(&quiet, &wearing, || {
    format!(
      "the workspace at {} is lit as well as the one in front",
      tap.0
    )
  })?;
  let room = stage.logical()?;

  reopen_and_tap(stage, wearing, tap, room)
}

fn reopen_and_tap(
  stage: &mut Desktop,
  wearing: &str,
  tap: (u32, i64),
  room: Size<u32>,
) -> CheckResult {
  let Ok(()) = stage.fresh();
  let () = two_workspaces(stage)?;
  let () = stage.click_in(console_device_visibility::BAR, (tap.0, ROW))?;
  let () = stage.point((
    room.width.within_limits_divide(2),
    room.height.within_limits_divide(2),
  ))?;

  landed(stage, wearing, tap)
}

fn landed(stage: &mut Desktop, wearing: &str, tap: (u32, i64)) -> CheckResult {
  let _both = both_opened(stage)?;
  let now = stage.front()?;
  let () = same(&now.id, &tap.1, || {
    format!(
      "a tap on workspace {} left workspace {} in front",
      tap.1, now.id
    )
  })?;
  let lit_now = stage.color(Point {
    x: f64::from(tap.0),
    y: f64::from(ROW),
  })?;

  same(&lit_now, &wearing, || {
    format!(
      "workspace {} is in front and its slab is {lit_now} rather than {wearing}",
      tap.1
    )
  })
}
