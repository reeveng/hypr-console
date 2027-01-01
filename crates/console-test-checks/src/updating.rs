//! The strip under the bar fills to how far along the long thing is.
//!
//! Every other surface on this desktop has a check that it draws. This one had
//! none, and that is how a release shipped with a strip that filled to nothing:
//! back when the bar was waybar, a GTK stylesheet naming a color no one
//! defined dropped the declaration and carried on, so the file parsed, the
//! widget laid out, the bar exited 0 and the journal was empty. Asked three
//! ways the machine said it worked, and all three answers were about the
//! plumbing rather than about a pixel.
//!
//! So this one looks. A number goes in the file the strip reads, the desktop
//! comes up with it already there, and the row at the bottom of the bar is read
//! back off the screen: filled on the left of where the number says, the bar's
//! own ground on the right of it. No amount of correct JSON passes that.
//!
//! Where the row is cannot be a number written here. How deep the bar is and
//! how thin the strip is are shares of the screen's own height, this screen is
//! the device's cut to whatever room the machine running it has, and a row
//! worked out from the device's own scale is a row a third of the way into the
//! wallpaper. Both come out of `console_application_status_bar::showing`, which is the
//! arithmetic the bar itself lays out from, and every row the strip covers is
//! looked at, because reading the wrong row looks exactly like a strip that
//! does not paint.
//!
//! `reserved` gives the height of the bar's exclusive area. Notification
//! cards count their top margin from the bottom of that area on the nested
//! desktop.

use console_core_geometry::Point;
use console_core_never::Never;
use console_notifications_client::updating::Progress;
use console_application_status_bar::showing::Fitting;
use console_test_stages::checking::{Body, Check, CheckResult, Why, expect_ready};
use console_test_stages::desktop::Desktop;
use console_test_stages::device::Ready;
use console_test_stages::palette::palette;

use crate::Unchecked;

pub const FILLS: Check = Check {
  name: "440-the-strip-under-the-bar-fills",
  about: "The strip under the bar fills to how far along the long thing is.",
  feature: "updating",
  since: "2026-09-08",
  bodies: &[Body::Desktop(fills)],
};

const HOW_FAR: u16 = 600;

const DOING: &str = "the checks";

const LEFT: f64 = 0.25;

const NEARLY: f64 = 0.55;

const PAST: f64 = 0.65;

const RIGHT: f64 = 0.85;

const EVERY: f64 = 0.5;

fn fitting() -> Result<Fitting, Never> {
  Fitting::of_em()
}

pub fn rows(fitting: Fitting) -> Result<Vec<f64>, Never> {
  let deep = f64::from(fitting.deep);
  Ok(
    (0..fitting.thin)
      .flat_map(|row| {
        let first = deep + f64::from(row);

        [first, first + EVERY]
      })
      .collect(),
  )
}

pub fn reserved() -> Result<f64, Never> {
  let Ok(fitting) = fitting();
  let Ok(tall) = fitting.height();

  Ok(f64::from(tall))
}

fn spent(name: &str) -> Result<String, Unchecked> {
  let Ok(wanted) = palette();

  wanted
    .get(name)
    .cloned()
    .ok_or_else(|| Unchecked::NoColor(name.to_string()))
}

fn fills(stage: &mut Desktop) -> CheckResult {
  let () = stage.filling(&Progress {
    permille: HOW_FAR,
    label: DOING.to_string(),
  })?;
  let fill = spent("fill")?;
  let ground = spent("ground")?;
  let room = stage.logical()?;
  let Ok(fitting) = fitting();
  let Ok(down) = rows(fitting);
  let (saw, filled) = scanned(
    stage,
    &Strip {
      fill: &fill,
      ground: &ground,
      width: room.width,
    },
    down,
  )?;

  expect_ready(filled, || {
    format!(
      "the strip was told it was {HOW_FAR} thousandths of the way through, so the row \
             under the bar \
             should be #{fill} at {LEFT} and {NEARLY} across and #{ground} at {PAST} and {RIGHT}. \
             What is there instead, row by row: {}",
      saw.join(", ")
    )
  })
}

struct Strip<'a> {
  fill: &'a str,
  ground: &'a str,
  width: u32,
}

fn scanned(
  stage: &mut Desktop,
  strip: &Strip<'_>,
  down: Vec<f64>,
) -> Result<(Vec<String>, Ready), Why> {
  let mut saw = Vec::new();
  let mut filled = Ready::NotYet;

  for row in down {
    let samples = [LEFT, NEARLY, PAST, RIGHT].map(|part| Point {
      x: f64::from(strip.width) * part,
      y: row,
    });
    let (said, next) = one_row(stage, strip, samples, filled)?;

    filled = next;
    saw.push(said);
  }

  Ok((saw, filled))
}

fn one_row(
  stage: &mut Desktop,
  strip: &Strip<'_>,
  samples: [Point<f64>; 4],
  filled: Ready,
) -> Result<(String, Ready), Why> {
  let mut read: Vec<String> = Vec::new();

  let [first, ..] = &samples;
  let row = first.y;

  for point in samples {
    let said = stage.color(point)?;

    read.push(said);
  }

  Ok(match read.as_slice() {
    [left, nearly, past, right] => {
      let Ok(next) = painted_row((left, nearly, past, right), strip, filled);

      (format!("{row}: {left} {nearly} {past} {right}"), next)
    }
    _fewer_than_four => (format!("{row}: nothing was read"), filled),
  })
}

fn painted_row(
  colors: (&str, &str, &str, &str),
  strip: &Strip<'_>,
  filled: Ready,
) -> Result<Ready, Never> {
  let painted = (&colors.0, &colors.1, &colors.2, &colors.3)
    == (&strip.fill, &strip.fill, &strip.ground, &strip.ground);

  Ok(Ready::from(matches!(
    (painted, filled),
    (true, _) | (_, Ready::Yes)
  )))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn every_row_looked_at_is_one_the_strip_covers() {
    let Ok(fitting) = fitting();
    let Ok(rows) = rows(fitting);
    let deep = f64::from(fitting.deep);
    let Ok(tall) = fitting.height();
    let bottom = f64::from(tall);

    assert!(
      rows.iter().all(|row| (deep..bottom).contains(row)),
      "{rows:?}"
    );
    assert!(
      rows.first() == Some(&deep),
      "the top of the strip is not looked at: {rows:?}"
    );
  }

  #[test]
  fn the_rows_under_the_bar_are_the_bars_own_arithmetic() {
    let Ok(fitting) = fitting();
    let Ok(tall) = fitting.height();

    assert_eq!(
      fitting.deep.within_limits_add(fitting.thin),
      tall,
      "the strip is drawn in rows the bar does not reserve"
    );
  }
}
