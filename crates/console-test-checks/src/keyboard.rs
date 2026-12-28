//! The on-screen keyboard: X brings it up, X puts it away, and it has depth.

use console_core_computer_concepts::Equality;
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use std::collections::BTreeSet;

use console_core_never::Never;
use console_test_stages::checking::{Body, Check, CheckResult, empty, failed, happened};
use console_test_stages::desktop::Desktop;
use console_test_stages::device::{Device, Outcome, Ready, shell_quote};
use console_test_stages::palette::palette;

pub const KEYBOARD: Check = Check {
  name: "110-the-keyboard",
  about: "X shows the keyboard, and X puts it away.",
  feature: "keyboard",
  since: "2026-08-25",
  bodies: &[Body::Device(there)],
};

pub const DRAWS: Check = Check {
  name: "170-the-keyboard-draws",
  about: "The on-screen keyboard comes up, and every key has a key under it.",
  feature: "keyboard",
  since: "2026-08-28",
  bodies: &[Body::Desktop(draws)],
};

const ACROSS: (i32, i32, u32) = (20, 1010, 14);
const DOWN: (i32, i32, u32) = (390, 636, 12);

const SHADES: [&str; 3] = ["ground", "night", "panel"];

fn away(seen: &mut Device) -> Result<Ready, Never> {
  let Ok(up) = seen.keyboard();

  up.flipped()
}

fn there(stage: &mut Device) -> CheckResult {
  let Ok(up) = stage.keyboard();

  match up {
    Ready::Yes => {
      let Ok(()) = stage.press("x");
      let Ok(_) = stage.until(away, ANSWERS);
    }
    Ready::NotYet => {}
  }

  let Ok(()) = stage.press("x");
  let Ok(came) = stage.until(Device::keyboard, ANSWERS);

  happened(came, || "the keyboard did not come up".to_string())?;

  let Ok(()) = stage.press("x");
  let Ok(went) = stage.until(away, ANSWERS);

  happened(went, || "the keyboard would not go away".to_string())
}

fn draws(stage: &mut Desktop) -> CheckResult {
  let Ok(wanted) = palette();
  let () = stage.open("keyboard-toggle")?;
  let there = slab(stage)?;

  missing_shades(&wanted, &there)
}

fn slab(stage: &mut Desktop) -> Result<BTreeSet<String>, console_test_stages::checking::Why> {
  let mut there = BTreeSet::new();
  let Ok(across_by) = console_core_number_conversion::index(ACROSS.2);
  let Ok(down_by) = console_core_number_conversion::index(DOWN.2);

  for across in (ACROSS.0..ACROSS.1).step_by(across_by.max(1)) {
    for down in (DOWN.0..DOWN.1).step_by(down_by.max(1)) {
      let color = stage.color(Point {
        x: f64::from(across),
        y: f64::from(down),
      })?;
      there.insert(color);
    }
  }

  Ok(there)
}

enum Shade {
  Missing,
  Present,
}

fn shade_of(
  wanted: &std::collections::BTreeMap<String, String>,
  there: &BTreeSet<String>,
  name: &str,
) -> Result<Shade, Never> {
  Ok(match wanted.get(name) {
    Some(color) => match Equality::from(there.contains(color)) {
      Equality::Equal => Shade::Present,
      Equality::Unequal => Shade::Missing,
    },
    None => Shade::Missing,
  })
}

fn missing_shades(
  wanted: &std::collections::BTreeMap<String, String>,
  there: &BTreeSet<String>,
) -> CheckResult {
  let missing: Vec<&str> = SHADES
    .into_iter()
    .reject(|name| {
      let Ok(shade) = shade_of(wanted, there, name);

      !match shade {
        Shade::Missing => true,
        Shade::Present => false,
      }
    })
    .collect();

  empty(&missing, || {
    format!(
      "the keyboard is not three shades; nothing is {}. The slab, a letter key and a key \
             that is not a letter have to differ or some of the keys have nothing under them.",
      missing.join(" or ")
    )
  })
}

pub const EVERY_TIME: Check = Check {
  name: "240-the-keyboard-comes-back-with-the-desktop",
  about: "X raises the keyboard on every one of twenty restarts, not most of them.",
  feature: "keyboard",
  since: "2026-08-31",
  bodies: &[Body::Device(every_time)],
};

const RESTARTS: u32 = 20;

const UP: f64 = 90.0;

const ANSWERS: f64 = 4.0;

fn routing(stage: &mut Device) -> Result<Ready, Never> {
  let Ok(worn) = stage.profile();

  Ok(match worn.as_str() {
    "Router" => Ready::Yes,
    _ => Ready::NotYet,
  })
}

fn every_time(stage: &mut Device) -> CheckResult {
  for round in 1..=RESTARTS {
    let () = one_restart(stage, round)?;
  }

  Ok(())
}

fn one_restart(stage: &mut Device, round: u32) -> CheckResult {
  let Ok(_) = stage.user("systemctl --user restart console.target");
  let Ok(up) = stage.until(routing, UP);
  let () = happened(up, || {
    format!(
      "round {round} of {RESTARTS}: the controller never loaded the router, so nothing \
                 here has been asked yet. journalctl --user -u console-input-controller says why."
    )
  })?;
  let Ok(already) = stage.keyboard();

  match already {
    Ready::Yes => {
      let Ok(()) = stage.press("x");
      let Ok(_) = stage.until(away, ANSWERS);
    }
    Ready::NotYet => {}
  }

  raised(stage, round)
}

fn raised(stage: &mut Device, round: u32) -> CheckResult {
  let Ok(()) = stage.press("x");
  let Ok(came) = stage.until(Device::keyboard, ANSWERS);
  let () = happened(came, || {
    format!(
      "round {round} of {RESTARTS}: X did not raise the keyboard. Either the daemon \
                 never saw the key -- X arrives on the keyboard InputPlumber publishes, not on \
                 the pad -- or the keyboard could not take the devices when its surface went up. \
                 journalctl --user -u console-input-keyboard says which."
    )
  })?;
  let Ok(()) = stage.press("x");
  let Ok(went) = stage.until(away, ANSWERS);

  happened(went, || {
    format!(
      "round {round} of {RESTARTS}: X raised the keyboard and would not put it away, \
                 which is one pad read twice rather than none read at all."
    )
  })
}

pub const IN_A_PAGE: Check = Check {
  name: "250-the-keyboard-types-into-a-page",
  about: "X raises the keyboard over the browser, and what it types reaches the page.",
  feature: "keyboard",
  since: "2026-09-01",
  bodies: &[Body::Device(in_a_page)],
};

#[path = "../../../generated/console-browser-scripts/keyboard.rs"]
mod keyboard;

const PAGE: &str = r#"<!doctype html><title>keyboard-check</title>
<input id=i autofocus style="font-size:32px;width:90%">
<script>"#;

const TYPED: &str = "hello";

const OPENS: f64 = 45.0;

const ARRIVES: f64 = 6.0;

fn titled(stage: &mut Device, part: &str) -> Result<Ready, Never> {
  let Ok(titles) = stage.titles();

  Ok(Ready::from(titles.iter().any(|title| title.contains(part))))
}

fn in_a_page(stage: &mut Device) -> CheckResult {
  let Ok(home) = stage.home();
  let at = format!("{home}/.cache/console-keyboard-check.html");
  let Ok(page) = shell_quote(&format!("{PAGE}{}</script>", keyboard::SCRIPT));
  let Ok(_) = stage.user(&format!(
    "mkdir -p {home}/.cache && printf %s {page} > {at}"
  ));
  let Ok(ours) = stage.opening(&format!("librewolf --new-window file://{at}"), OPENS);

  let ours_3 = match ours {
    Some(ours_2) => ours_2,
    None => {
      let Ok(_) = stage.user(&format!("rm -f {at}"));

      return failed("the browser never came up, so nothing here has been asked yet".to_string());
    }
  };

  let Ok(asked) = type_into_page(stage);
  let Ok(_) = stage.close_window(&ours_3);
  let Ok(_) = stage.user(&format!("rm -f {at}"));

  asked
}

fn type_into_page(stage: &mut Device) -> Result<CheckResult, Never> {
  let Ok(page) = stage.until(|stage_2| titled(stage_2, "keyboard-check"), OPENS);

  match page {
    Outcome::Happened => raise_over(stage),
    Outcome::RanOut => Ok(failed(
      "the browser came up on something other than the page this check wrote".to_string(),
    )),
  }
}

fn raise_over(stage: &mut Device) -> Result<CheckResult, Never> {
  let Ok(already) = stage.keyboard();

  match already {
    Ready::Yes => {
      let Ok(()) = stage.press("x");
      let Ok(_) = stage.until(away, ARRIVES);
    }
    Ready::NotYet => {}
  }

  let Ok(()) = stage.press("x");
  let Ok(over) = stage.until(Device::keyboard, ARRIVES);

  match over {
    Outcome::Happened => typed(stage),
    Outcome::RanOut => Ok(failed(
      "X did not raise the keyboard over the browser, though it does over everything \
                 else. The browser is a layer surface away from the pad, not a profile away from it."
        .to_string(),
    )),
  }
}

fn typed(stage: &mut Device) -> Result<CheckResult, Never> {
  match stage.types(TYPED) {
    Ok(_) => {}
    Err(cause) => {
      return Ok(Err(
        <::console_test_stages::checking::Why as ::core::convert::From<
          ::console_test_stages::Error,
        >>::from(cause),
      ));
    }
  }

  let Ok(arrived) = stage.until(|stage_3| titled(stage_3, &format!("GOT[{TYPED}]")), ARRIVES);
  let Ok(()) = stage.press("x");
  let Ok(_) = stage.until(away, ARRIVES);

  Ok(happened(arrived, || {
    format!(
      "the keyboard came up over the browser and {TYPED:?} did not reach the field. The \
             keys go to whoever holds the focus, so either the page never had it or the browser \
             is not taking a virtual keyboard -- MOZ_ENABLE_WAYLAND is what decides the second."
    )
  }))
}
