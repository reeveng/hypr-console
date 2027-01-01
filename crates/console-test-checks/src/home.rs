//! The home screen: whose buttons are whose, and whether the bar can be
//! pressed while it is drawn.
//!
//! Both of these are one fault, found on the device after everything about it
//! had been asked from the wrong side and answered yes. The home screen asked
//! the compositor for the keyboard exclusively, which is the only way a layer
//! drawn under everything can have it -- and Hyprland answers an exclusive
//! layer by handing it every pointer and every touch on the screen, wherever
//! they land, because that is what a lock screen needs. So a finger on the
//! launcher, the keyboard, the music or the sound reached the home screen
//! instead, which opened whatever the highlight happened to be standing on.
//!
//! Nothing caught it, and the reason is worth keeping. Every check that
//! touched this asked about plumbing: the bar's surface is there, at the right
//! size, on the right layer, with the right modules, and the daemon binds the
//! buttons it says it binds. Every one of those answers was yes. None of them
//! is a finger. `PRESSABLE` is the one that presses, and it is the shape any
//! check of a surface that answers a touch should have.
//!
//! `POINTED` is the same shape with the other hand. The squares answer a
//! pointer as well as a d-pad, and until `console-point` there was nothing but
//! a person to move one, so the hover was written and never pressed by
//! anything. It runs in the emulator as well as on the device, because what
//! says the highlight moved is the color of the screen and both of them have
//! one. It reads the same edge `ARRANGING` reads, for the same reason and so
//! that there is one answer here to where the highlight is standing: a square
//! the pointer has raised is a square wearing `#square.here`, and that rule
//! is the border.
//!
//! That color is what the waiting is made of too. A repaint is not a thing the
//! home screen announces, so there is nothing to ask but the screen itself, and
//! the checks here used to hand that to a number of seconds instead. They read
//! it now: `settled` waits for the same reading twice running, which is a
//! screen that has finished arriving, and `newly` waits for a square that was
//! not lit to light, or for one that lit to go out. Each is the assertion after
//! it asked as the wait, which is why neither carries a message of its own.
//!
//! `ARRANGING` asks the machine and never looks at it.
//!
//! What it is checking is where an application is, and where an application is
//! is a line in the home screen's own file. Every version of this before it
//! asserted exactly that and then spent its whole patience reading the screen
//! anyway, for two things that were never the assertion: which square the
//! highlight was standing on, and whether the square was in the hand yet.
//!
//! The first does not need reading, because the grid has walls. `moved`
//! saturates at both ends of a row and both ends of a pane, so a d-pad walked
//! left and then up far enough *is* the first square, wherever it started
//! from, and there is nothing to confirm. So the icon in the top left corner
//! is carried to the bottom right corner, and then carried back, and the file
//! says both times. How far is far enough is worked out from the shape the
//! person chose rather than counted into this file: a home screen five across
//! is not one nine across, and a walk written for the first stops halfway
//! across the second.
//!
//! The walk is a press per square and not a held d-pad, and that is not a
//! preference. InputPlumber cannot hold a button down at all -- `SendEvent`
//! panics on its own runtime rather than emitting anything -- so the hold this
//! was written as was a hold nothing ever felt, and the highlight never left
//! the square it started on. Pressing also says what it means: the number in
//! the message is squares, which is what a grid is measured in, rather than a
//! number of seconds worked back from the key-repeat timing and wrong the
//! moment someone changes it.
//!
//! The corner it is carried to is a pane further out than the file has. A
//! square in the hand adds one to what `shown` answers, so there is always an
//! empty pane past the last one to put something on, and the bottom right of
//! the home screen while you are holding something is on it. That is the
//! behavior and this asserts it rather than working around it; the way back
//! is the same walk in reverse and the pane goes when the square leaves it.
//!
//! The second is the only thing here the file cannot say, and the answer was
//! to say it. The card sends `carry` on its way out, so the card being gone is
//! a moment before the square is in the hand, and a d-pad press in that gap
//! walks the highlight and then lifts whatever it landed on -- the wrong icon
//! moves, and the check goes red for a race. `console_input_home_screen::carrying` is
//! that moment written down, the way being awake already was, and asking for
//! it costs one question rather than a screenshot.
//!
//! What that took away is worth naming, because it will be proposed again. The
//! screen was read for `panel`, which is a dark neutral, against a wallpaper
//! that is an animated photograph -- so the reading was hundreds of points of
//! someone's picture, moving, and the highlight was never in it. Reading the
//! `mint` edge instead of the plate would have worked, and it would still have
//! been a screenshot per look, on a machine someone else is using, for a fact
//! the home screen could simply have said.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_geometry::Point;
use std::cmp::Ordering;
use std::collections::BTreeSet;

use console_core_never::Never;
use console_application_home_screen::{Holding, HomeScreen, Spot};
use console_test_stages::checking::{
  Body, Check, CheckResult, Why, empty, expect_ready, failed, happened, happened_handed,
  less_than, same,
};
use console_test_stages::desktop::Desktop;
use console_test_stages::device::{Device, Outcome, PATIENCE, Ready};
use console_test_stages::here::{Here, TURNS};
use console_test_stages::palette::palette;

use console_test_stages::Error;

use crate::Unchecked;

const THE_HOME_SCREEN: &str = r#"{"eDP-1":{"levels":{
    "0":[{"namespace":"console-paper","h":1600},{"namespace":"console-home","h":1562}],
    "2":[{"namespace":"console-bar","h":40}]}}}"#;

pub const WHOSE_BUTTONS: Check = Check {
  name: "260-the-home-screens-buttons",
  about: "A is the pointer's until the d-pad wakes the home screen, and the \
            home screen's after.",
  feature: "home",
  since: "2026-09-03",
  bodies: &[Body::Here(whose_here), Body::Device(whose_there)],
};

pub const ARRANGING: Check = Check {
  name: "290-arranging-the-home-screen",
  about: "Y on a square offers to move it, the d-pad carries it, and A puts \
            it down where the highlight is.",
  feature: "home",
  since: "2026-09-04",
  bodies: &[Body::Device(arranging_there)],
};

pub const PRESSABLE: Check = Check {
  name: "270-the-bar-answers-a-finger",
  about: "Tapping the launcher icon opens and closes the menu, with the home \
            screen drawn underneath.",
  feature: "home",
  since: "2026-09-03",
  bodies: &[Body::Device(pressable_there)],
};

pub const POINTED: Check = Check {
  name: "310-the-pointer-stands-on-a-square",
  about: "The square under the pointer is lit the way the d-pad lights one, \
            and the home screen stays asleep while it is.",
  feature: "home",
  since: "2026-09-05",
  bodies: &[Body::Desktop(pointed_here), Body::Device(pointed_there)],
};

fn whose_here(stage: &mut Here) -> CheckResult {
  let () = asleep_pointer(stage)?;

  let () = awake_press(stage)?;

  given_back(stage)
}

fn asleep_pointer(stage: &mut Here) -> CheckResult {
  let () = stage.set_layers(THE_HOME_SCREEN)?;
  let () = stage.press("a")?;
  let Ok(()) = stage.settle(TURNS);
  let Ok(clicked) = stage.check_sent(
    console_input_event_devices::EventType::KEY,
    console_input_event_devices::KeyCode::BTN_LEFT.0,
    1,
  );
  let () = expect_ready(clicked, || {
    "A on a sleeping home screen was not the pointer's button".to_string()
  })?;
  let Ok(asleep) = stage.pad_inputs();

  empty(asleep, || {
    format!("the home screen was told {asleep:?} while asleep")
  })
}

fn awake_press(stage: &mut Here) -> CheckResult {
  let Ok(()) = stage.fresh();
  let () = stage.press("dpad-right")?;
  let Ok(()) = stage.settle(TURNS);
  let Ok(walked) = stage.pad_inputs();
  let () = same(
    &walked,
    &[console_input_home_screen::PadInput::Right].as_slice(),
    || format!("the d-pad said {walked:?} to the home screen"),
  )?;
  let Ok(()) = stage.fresh();
  let () = stage.press("a")?;
  let Ok(()) = stage.settle(TURNS);
  let Ok(awake) = stage.pad_inputs();
  let () = same(
    &awake,
    &[console_input_home_screen::PadInput::Pressed].as_slice(),
    || format!("A on an awake home screen said {awake:?}"),
  )?;
  let Ok(written) = stage.written();

  empty(written, || "A was still the pointer's button".to_string())
}

fn given_back(stage: &mut Here) -> CheckResult {
  let Ok(()) = stage.fresh();
  let () = stage.press("b")?;
  let Ok(()) = stage.settle(TURNS);
  let () = stage.press("a")?;
  let Ok(()) = stage.settle(TURNS);
  let Ok(back) = stage.check_sent(
    console_input_event_devices::EventType::KEY,
    console_input_event_devices::KeyCode::BTN_LEFT.0,
    1,
  );

  expect_ready(back, || "B did not give A back to the pointer".to_string())
}

fn whose_there(stage: &mut Device) -> CheckResult {
  cleared(stage)?;
  let Ok(holding) = stage.home_awake();

  same(&holding, &Ready::NotYet, || {
    "the home screen was holding a highlight with no one having asked for one".to_string()
  })?;

  let Ok(()) = stage.press("dpad-right");
  let Ok(_) = stage.until(Device::home_awake, PATIENCE);
  let Ok(woken) = stage.home_awake();

  same(&woken, &Ready::Yes, || {
    "the d-pad did not wake the home screen".to_string()
  })?;

  let Ok(()) = stage.press("y");
  let Ok(_) = wait_for_menu(stage, "home-square");
  let Ok(up) = stage.menus();
  let Ok(on_screen) = on_screen(&up, "home-square");

  expect_ready(on_screen, || {
    format!("Y on an awake home screen opened {up:?}")
  })?;

  let Ok(()) = stage.press("b");
  let Ok(_) = stage.wait_for_close(PATIENCE);
  let Ok(()) = stage.press("b");
  let Ok(_) = stage.until(asleep, PATIENCE);
  let Ok(away) = stage.home_awake();

  same(&away, &Ready::NotYet, || {
    "B did not put the highlight away".to_string()
  })
}

fn pressable_there(stage: &mut Device) -> CheckResult {
  let at = bar_press(stage)?;

  let () = close_launcher(stage, at)?;

  reopen_launcher(stage, at)
}

fn bar_press(stage: &mut Device) -> Result<(u32, u32), Why> {
  let () = cleared(stage)?;
  let at = launcher_at(stage)?;

  first_tap(stage, at)
}

fn launcher_at(stage: &mut Device) -> Result<(u32, u32), Why> {
  let Ok(bar) = stage.layer(console_device_visibility::BAR);

  Ok(match bar {
    Some((left, top, _taken_2, tall)) => (
      left.within_limits_add(tall.within_limits_divide(2)),
      top.within_limits_add(tall.within_limits_divide(2)),
    ),
    None => {
      return Err(Why::Cannot(
        "the bar is not on the screen to be pressed".to_string(),
      ));
    }
  })
}

fn first_tap(stage: &mut Device, at: (u32, u32)) -> Result<(u32, u32), Why> {
  let Ok(before) = stage.menus();
  let () = empty(&before, || format!("something was already up: {before:?}"))?;
  let () = stage.touch(at)?;
  let Ok(_) = wait_for_menu(stage, "launcher");
  let Ok(up) = stage.menus();
  let Ok(first) = on_screen(&up, "launcher");
  let () = expect_ready(first, || {
    format!("a finger on the launcher icon at {at:?} opened {up:?}")
  })?;

  Ok(at)
}

fn close_launcher(stage: &mut Device, at: (u32, u32)) -> CheckResult {
  let () = stage.touch(at)?;
  let Ok(closed) = stage.wait_for_close(PATIENCE);

  happened_handed(closed, stage, |seen| {
    let Ok(up_2) = seen.menus();

    format!(
      "a second tap on the launcher icon at {at:?} left {up:?} open",
      up = up_2
    )
  })
}

fn reopen_launcher(stage: &mut Device, at: (u32, u32)) -> CheckResult {
  let () = stage.touch(at)?;
  let Ok(_) = wait_for_menu(stage, "launcher");
  let Ok(again) = stage.menus();
  let Ok(second) = on_screen(&again, "launcher");
  let () = expect_ready(second, || {
    format!("tapping the launcher icon after closing it opened {again:?}")
  })?;

  cleared(stage)
}

fn cleared(stage: &mut Device) -> CheckResult {
  let Ok(()) = stage.fresh();
  let Ok(ready) = stage.until::<Never>(
    |seen| {
      let Ok(menus) = seen.menus();
      let Ok(worn) = seen.profile();

      Ok(match (menus.as_slice(), worn.as_str()) {
        ([], crate::picker::WORN) => Ready::Yes,
        ([], _) | ([_, ..], _) => Ready::NotYet,
      })
    },
    PATIENCE,
  );

  happened_handed(ready, stage, |stage_2| {
    let Ok(left) = stage_2.menus();
    let Ok(worn) = stage_2.profile();

    format!(
      "clearing the screen left {left:?} on it and the pad wearing {worn}, so a press \
             would not reach the home screen"
    )
  })
}

fn arranging_there(stage: &mut Device) -> CheckResult {
  let laid = empty_home(stage)?;
  let back = carry_away(stage, &laid)?;

  carry_home(stage, &laid, &back)
}

struct LaidOut {
  before: HomeScreen,
  one: String,
  far: Spot,
  shape: console_application_home_screen::Shape,
  panes: u32,
}

fn empty_home(stage: &mut Device) -> Result<LaidOut, Why> {
  let () = cleared(stage)?;
  let Ok(emptied) = stage.to_an_empty_workspace();
  let () = happened(emptied, || {
    "no empty workspace would come to the front to show the home screen on".to_string()
  })?;
  let Ok(before) = home_layout(stage);
  let Ok(holding) = before.occupancy();

  match holding {
    Holding::Occupied => taken_square(stage, before),
    Holding::Empty => Err(Why::Cannot(
      "the home screen has nothing on it to move".to_string(),
    )),
  }
}

fn taken_square(stage: &mut Device, before: HomeScreen) -> Result<LaidOut, Why> {
  let Ok(shape) = shaped(stage);
  let Ok(panes) = before.panes();
  let far = Spot {
    pane: panes,
    row: shape.rows.within_limits_subtract(1),
    column: shape.columns.within_limits_subtract(1),
  };
  let one = match before.at(Spot::FIRST) {
    Ok(Some(one)) => one.to_string(),
    Ok(None) | Err(_) => {
      return Err(Why::Cannot(
        "the first square of the first pane has nothing on it to carry".to_string(),
      ));
    }
  };

  Ok(LaidOut {
    before,
    one,
    far,
    shape,
    panes,
  })
}

fn carry_away(stage: &mut Device, laid: &LaidOut) -> Result<Vec<(&'static str, u32)>, Why> {
  let Ok(()) = stage.press("dpad-right");
  let Ok(woke) = stage.until(Device::home_awake, PATIENCE);
  let () = happened_handed(woke, stage, |stage_2| {
    let Ok(up) = stage_2.menus();
    let Ok(here) = stage_2.windows_here();

    format!(
      "the d-pad did not wake the home screen, with {up:?} drawn over it and {here} \
             windows on the workspace"
    )
  })?;
  let Ok(panes_2) = console_core_number_conversion::fitted::<_, u32>(laid.panes);
  let Ok(there) = far_corner(laid.shape, panes_2);
  let Ok(back) = first_corner(laid.shape, panes_2);
  let () = walking(stage, &back)?;
  let () = carry_square(stage, &there)?;
  let Ok(after) = home_layout(stage);
  let Ok(went) = after.where_(&laid.one);
  let () = same(&went, &Some(laid.far), || {
    format!(
      "{one:?} was carried from {first:?} to the far corner and the home screen keeps it \
             at {went:?}",
      one = laid.one,
      first = Spot::FIRST
    )
  })?;

  Ok(back)
}

fn carry_home(stage: &mut Device, laid: &LaidOut, back: &[(&str, u32)]) -> CheckResult {
  let () = carry_square(stage, back)?;
  let Ok(again) = home_layout(stage);
  let () = same(&again, &laid.before, || {
    "carried back, the home screen is not the one this started with".to_string()
  })?;
  let Ok(()) = stage.press("b");
  let Ok(_) = stage.until(asleep, PATIENCE);

  Ok(())
}

fn shaped(stage: &mut Device) -> Result<console_application_home_screen::Shape, Never> {
  let Ok(home) = stage.home();
  let Ok(standing) = stage.standing();
  let Ok(at) = console_application_home_screen::shape::at(std::path::Path::new(&home), standing);
  let Ok(said) = stage.user(&format!("cat {} 2>/dev/null", at.display()));

  console_application_home_screen::Shape::read(&said, standing)
}

fn first_corner(
  shape: console_application_home_screen::Shape,
  panes: u32,
) -> Result<Vec<(&'static str, u32)>, Never> {
  let Ok(across) = crossing(shape, panes);
  let Ok(rows) = console_core_number_conversion::fitted::<_, u32>(shape.rows);

  Ok(vec![("dpad-left", across), ("dpad-up", rows)])
}

fn far_corner(
  shape: console_application_home_screen::Shape,
  panes: u32,
) -> Result<Vec<(&'static str, u32)>, Never> {
  let Ok(across) = crossing(shape, panes);
  let Ok(rows) = console_core_number_conversion::fitted::<_, u32>(shape.rows);

  Ok(vec![("dpad-right", across), ("dpad-down", rows)])
}

fn crossing(shape: console_application_home_screen::Shape, panes: u32) -> Result<u32, Never> {
  let Ok(columns) = console_core_number_conversion::fitted::<_, u32>(shape.columns);

  Ok(columns.within_limits_multiply(panes.within_limits_add(1)))
}

fn walking(stage: &mut Device, ways: &[(&str, u32)]) -> CheckResult {
  for (way, steps) in ways {
    stage.presses(way, *steps)?;
  }

  Ok(())
}

fn carry_square(stage: &mut Device, ways: &[(&str, u32)]) -> CheckResult {
  let Ok(was) = home_layout(stage);
  let Ok(awake) = stage.home_awake();

  same(&awake, &Ready::Yes, || {
    "the home screen is asleep, so Y is the desktop's menu rather than what else can be \
         done with the square"
      .to_string()
  })?;

  let Ok(()) = stage.press("y");
  let Ok(_) = wait_for_menu(stage, "home-square");
  let Ok(up) = stage.menus();
  let Ok(on_screen) = on_screen(&up, "home-square");

  expect_ready(on_screen, || {
    format!("Y on the square under the highlight opened {up:?}")
  })?;

  let Ok(()) = stage.press("a");
  let Ok(went) = stage.wait_for_close(PATIENCE);

  happened_handed(went, stage, |stage_2| {
    let Ok(up_2) = stage_2.menus();

    format!(
      "A on the card left {up:?} on the screen, so the card said nothing on its way out",
      up = up_2
    )
  })?;

  let Ok(lifted) = stage.until(Device::home_carrying, PATIENCE);

  happened(lifted, || {
    "the card was answered and the home screen says its hand is empty, so there is nothing \
         to carry and the d-pad would only walk the highlight"
      .to_string()
  })?;

  walking(stage, ways)?;

  let Ok(()) = stage.press("a");
  let Ok(landed) = stage.changed(home_layout, &was, PATIENCE);

  happened_handed(landed, stage, |stage_3| {
    let Ok(hand) = stage_3.home_carrying();

    format!(
      "the square was carried {ways:?} and put down, what the home screen keeps is what it \
             was before, and its hand says {hand:?}"
    )
  })
}

fn home_layout(stage: &mut Device) -> Result<HomeScreen, Never> {
  let home = stage.home()?;
  let standing = stage.standing()?;
  let at = console_application_home_screen::file(std::path::Path::new(&home), standing)?;
  let said = stage.user(&format!("cat {} 2>/dev/null", at.display()))?;

  HomeScreen::read(&said)
}

fn asleep(seen: &mut Device) -> Result<Ready, Never> {
  let Ok(awake) = seen.home_awake();

  awake.flipped()
}

fn wait_for_menu(stage: &mut Device, namespace: &str) -> Result<Outcome, Never> {
  stage.until(
    |seen| {
      let Ok(up) = seen.menus();

      on_screen(&up, namespace)
    },
    PATIENCE,
  )
}

fn on_screen(up: &[String], namespace: &str) -> Result<Ready, Never> {
  for name in up {
    match name.as_str().cmp(namespace) {
      Ordering::Equal => return Ok(Ready::Yes),
      Ordering::Less | Ordering::Greater => {}
    }
  }

  Ok(Ready::NotYet)
}

const STANDING: &str = "mint";

const ACROSS: u32 = 1;
const DOWN: u32 = 8;

const EDGE: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lit {
  Somewhere,
  Nowhere,
}

fn sample_until_settled(
  stage: &mut Device,
  over: (u32, u32, u32, u32),
  spent: &str,
) -> Result<BTreeSet<u32>, Unchecked> {
  let mut settling = Settling {
    twice: None,
    now: BTreeSet::new(),
    over,
    spent: spent.to_string(),
  };
  let waited = stage.until_handed::<Settling, Unchecked>(&mut settling, sample_step, PATIENCE)?;

  match waited {
    Outcome::Happened => Ok(settling.now),
    Outcome::RanOut => Err(Unchecked::StillRepainting),
  }
}

struct Settling {
  twice: Option<BTreeSet<u32>>,
  now: BTreeSet<u32>,
  over: (u32, u32, u32, u32),
  spent: String,
}

fn sample_step(settling: &mut Settling, seen: &mut Device) -> Result<Ready, Unchecked> {
  let Ok(()) = seen.again();
  let found = lit(seen, settling.over, &settling.spent, Device::color)?;
  let same = settling.twice.as_ref().cmp(&Some(&found));

  settling.twice = Some(found.clone());
  settling.now = found;

  Ok(match same {
    Ordering::Equal => Ready::Yes,
    Ordering::Less | Ordering::Greater => Ready::NotYet,
  })
}

struct Lighting<'a> {
  found: BTreeSet<u32>,
  over: (u32, u32, u32, u32),
  spent: &'a str,
  before: &'a BTreeSet<u32>,
  want: Lit,
}

fn newly(
  stage: &mut Device,
  over: (u32, u32, u32, u32),
  spent: &str,
  before: &BTreeSet<u32>,
  want: Lit,
) -> Result<BTreeSet<u32>, Unchecked> {
  let mut lighting = Lighting {
    found: BTreeSet::new(),
    over,
    spent,
    before,
    want,
  };
  let _waited =
    stage.until_handed::<Lighting<'_>, Unchecked>(&mut lighting, light_step, PATIENCE)?;

  Ok(lighting.found)
}

fn light_step(lighting: &mut Lighting<'_>, seen: &mut Device) -> Result<Ready, Unchecked> {
  let Ok(()) = seen.again();
  let now = lit(seen, lighting.over, lighting.spent, Device::color)?;

  lighting.found = now.difference(lighting.before).copied().collect();

  let lighting_now = match lighting.found.len() {
    0 => Lit::Nowhere,
    1.. => Lit::Somewhere,
  };

  Ok(match (lighting_now, lighting.want) {
    (Lit::Somewhere, Lit::Somewhere) | (Lit::Nowhere, Lit::Nowhere) => Ready::Yes,
    (Lit::Somewhere, Lit::Nowhere) | (Lit::Nowhere, Lit::Somewhere) => Ready::NotYet,
  })
}

fn lit<S>(
  stage: &mut S,
  over: (u32, u32, u32, u32),
  spent: &str,
  color: impl Fn(&mut S, Point<f64>) -> Result<String, Error>,
) -> Result<BTreeSet<u32>, Unchecked> {
  let found = lit_at(stage, over, spent, color)?;

  Ok(found.into_iter().map(|(across, _down)| across).collect())
}

fn lit_at<S>(
  stage: &mut S,
  over: (u32, u32, u32, u32),
  spent: &str,
  color: impl Fn(&mut S, Point<f64>) -> Result<String, Error>,
) -> Result<BTreeSet<(u32, u32)>, Unchecked> {
  let Ok(every) = palette();

  match every.get(spent) {
    Some(plate) => scan_plate(stage, over, plate, color),
    None => Err(Unchecked::NoPlate(spent.to_string())),
  }
}

fn scan_plate<S>(
  stage: &mut S,
  over: (u32, u32, u32, u32),
  plate: &str,
  color: impl Fn(&mut S, Point<f64>) -> Result<String, Error>,
) -> Result<BTreeSet<(u32, u32)>, Unchecked> {
  let (left, top, wide, tall) = over;
  let band = top..top.within_limits_add(tall);
  let side = left..left.within_limits_add(wide);
  let mut found = BTreeSet::new();
  let Ok(down_by) = console_core_number_conversion::index(DOWN);
  let Ok(across_by) = console_core_number_conversion::index(ACROSS);

  for down in band.step_by(down_by.max(1)) {
    for across in side.clone().step_by(across_by.max(1)) {
      let () = note_lit(stage, &mut found, plate, (across, down), &color)?;
    }
  }

  Ok(found)
}

fn note_lit<S>(
  stage: &mut S,
  found: &mut BTreeSet<(u32, u32)>,
  plate: &str,
  at: (u32, u32),
  color: &impl Fn(&mut S, Point<f64>) -> Result<String, Error>,
) -> Result<(), Unchecked> {
  let said = color(
    stage,
    Point {
      x: f64::from(at.0),
      y: f64::from(at.1),
    },
  )?;

  match said.as_str().cmp(plate) {
    Ordering::Equal => {
      let _ = found.insert(at);

      Ok(())
    }
    Ordering::Less | Ordering::Greater => Ok(()),
  }
}

fn reaches(found: &BTreeSet<u32>) -> Result<Option<(u32, u32)>, Never> {
  let first = match found.iter().next() {
    Some(first) => first,
    None => return Ok(None),
  };

  let last = match found.iter().next_back() {
    Some(last) => last,
    None => return Ok(None),
  };

  Ok(Some((*first, *last)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Under {
  ThePointer,
  SomewhereElse,
}

fn under(reaches: (u32, u32), at: u32) -> Result<Under, Never> {
  Ok(match (at.cmp(&reaches.0), at.cmp(&reaches.1)) {
    (Ordering::Greater | Ordering::Equal, Ordering::Less | Ordering::Equal) => Under::ThePointer,
    (Ordering::Less, _) | (_, Ordering::Greater) => Under::SomewhereElse,
  })
}

fn stood_on(reaches: (u32, u32), at: (u32, u32), wide: u32) -> CheckResult {
  let Ok(under) = under(reaches, at.0);

  same(&under, &Under::ThePointer, || {
    format!("the pointer stood at {at:?} and what lit up was {reaches:?}")
  })?;

  less_than(
    reaches.1.within_limits_subtract(reaches.0),
    wide.within_limits_divide(2),
    || format!("{reaches:?} is wider than a square, so more than one is lit"),
  )
}

fn pointed_here(stage: &mut Desktop) -> CheckResult {
  let screen = console_test_stages::screen()?;
  let Ok(room) = screen.logical();
  let over = (0, 0, room.width, room.height);
  let at = (
    room.width.within_limits_divide(2),
    room.height.within_limits_divide(2),
  );
  let () = stage.open("console-home")?;
  let () = stage.point(at)?;
  let found = lit(stage, over, STANDING, Desktop::color)?;

  stood_where(&found, at, room.width)
}

fn stood_where(found: &BTreeSet<u32>, at: (u32, u32), wide: u32) -> CheckResult {
  let reached = match reaches(found) {
    Ok(Some(reached)) => reached,
    Ok(None) | Err(_) => {
      return failed(format!(
        "the pointer stood at {at:?} on the home screen and no square lit up"
      ));
    }
  };

  stood_on(reached, at, wide)
}

fn pointed_there(stage: &mut Device) -> CheckResult {
  let placed = home_over(stage)?;
  let reached = lit_square(stage, &placed)?;

  left_the_square(stage, &placed, reached)
}

fn home_over(stage: &mut Device) -> Result<(u32, u32, u32, u32), Why> {
  let () = cleared(stage)?;
  let Ok(drawn) = stage.layer("console-home");

  Ok(match drawn {
    Some(over) => over,
    None => {
      return Err(Why::Cannot(
        "the home screen is not drawn, so there is nothing to point at".to_string(),
      ));
    }
  })
}

fn lit_square(
  stage: &mut Device,
  over: &(u32, u32, u32, u32),
) -> Result<((u32, u32), BTreeSet<u32>, (u32, u32), (u32, u32)), Why> {
  let middle = over.1.within_limits_add(over.3.within_limits_divide(2));
  let away = (over.0.within_limits_add(EDGE), middle);
  let at = (
    over.0.within_limits_add(over.2.within_limits_divide(2)),
    middle,
  );
  let () = stage.point(away)?;
  let before = sample_until_settled(stage, *over, STANDING)?;
  let () = stage.point(at)?;
  let found = newly(stage, *over, STANDING, &before, Lit::Somewhere)?;

  square_reached(&found, away, at, before)
}

fn square_reached(
  found: &BTreeSet<u32>,
  away: (u32, u32),
  at: (u32, u32),
  before: BTreeSet<u32>,
) -> Result<((u32, u32), BTreeSet<u32>, (u32, u32), (u32, u32)), Why> {
  match reaches(found) {
    Ok(Some(reached)) => Ok((reached, before, away, at)),
    Ok(None) | Err(_) => Err(Why::Failed(format!(
      "the pointer moved from {away:?} to {at:?} and no square lit up"
    ))),
  }
}

fn left_the_square(
  stage: &mut Device,
  over: &(u32, u32, u32, u32),
  reached: ((u32, u32), BTreeSet<u32>, (u32, u32), (u32, u32)),
) -> CheckResult {
  let () = stood_on(reached.0, reached.3, over.2)?;
  let Ok(awake) = stage.home_awake();
  let () = same(&awake, &Ready::NotYet, || {
    "the pointer woke the home screen, so A is the home screen's and not the pointer's"
      .to_string()
  })?;
  let () = stage.point(reached.2)?;
  let last = newly(stage, *over, STANDING, &reached.1, Lit::Nowhere)?;

  squares_dark(&last)
}

fn squares_dark(last: &BTreeSet<u32>) -> CheckResult {
  let Ok(still) = reaches(last);

  match still {
    Some(reached_2) => failed(format!(
      "the pointer left the squares and {reached:?} is lit without it",
      reached = reached_2
    )),
    None => Ok(()),
  }
}
