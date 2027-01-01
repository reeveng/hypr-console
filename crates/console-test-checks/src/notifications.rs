//! The notifications panel opens, and a card comes up over whatever is there.
//!
//! The panel had a check and the card had none, which is the wrong way round:
//! the panel is a surface someone goes to, and the card is the one this
//! desktop puts in front of them without being asked. A package drew it until
//! now, so there was nothing here to break and nothing here to look at; it is
//! `console-notify` that draws it, out of this repository's own palette, and a
//! card that came up in the wrong color or did not come up at all looks from
//! every other angle exactly like a desktop with nothing to say.
//!
//! Both of the card's checks run against a bus of the stage's own, which is
//! [`Desktop::notifying`]. A notification daemon takes
//! `org.freedesktop.Notifications`, and the session bus a check inherits
//! belongs to the desktop of whoever is running it: a daemon started on that
//! one would take the name from whatever is holding it and leave the machine
//! unable to say anything for the rest of the day. A check may take away what
//! it made and may not take away what it found.
//!
//! On the handheld it is the other way round, and that is the point of the
//! card having a body there as well. The daemon is already up under its own
//! unit, so what is raised goes on the desktop's real bus and comes back
//! through everything the nested desktop does not have: the confinement, the
//! private `/dev`, the seccomp filter. That is not a second check of the same
//! thing -- a card drew here every time it was asked while every notification
//! on the device died of a SIGSYS the moment it tried to draw, and nothing
//! that ran here could have told anyone. A daemon that dies on its first
//! frame is also a daemon with a restart count of zero until something asks
//! it to draw, which is why `210-nothing-has-had-to-be-started-again` had
//! nothing to say either.
//!
//! Where to look is asked of the compositor rather than worked out: the layer
//! surface's own corner, a padding in. The stage's arithmetic for the same
//! point got it wrong once already, and on a handheld someone is holding
//! there is no second reading to catch it with. What is left behind is a row
//! in Earlier saying where it came from -- the card itself is touched away, on
//! the device, the way a thumb would.
//!
//! The nested desktop uses the default top bar. The card's top margin is
//! measured from the bottom of the bar's reserved area.
//!
//! Both checks ask the card to stay until dismissed. Otherwise a card that
//! expires during the touch check could make it pass without a working
//! touch handler.
//!
//! What the second one presses is the card itself. A notification is the only
//! thing on this desktop someone can reach without opening anything, and
//! touching it is how it goes -- it was mako's `on-touch=dismiss` and it is a
//! gesture on the card now, which is a line of code nothing but a screen would
//! ever catch the loss of.

use console_core_arithmetic::WithinLimitsDivide;
use console_core_computer_concepts::Equality;
use console_device_external_programs::Program;
use console_core_geometry::Point;
use console_core_never::Never;
use console_notifications_client::placement;
use console_notifications_client::requests;
use console_notifications_client::saying::{Content, Notification};
use console_test_stages::checking::{Body, Check, CheckResult, cannot, expect_ready, failed};
use console_test_stages::desktop::Desktop;
use console_test_stages::device::{Device, Outcome, PATIENCE, Ready};
use console_test_stages::palette::palette;
use console_test_stages::watching;

use crate::Unchecked;
use crate::panel::drew;

pub const DRAWS: Check = Check {
  name: "220-the-notifications-draw",
  about: "The notifications panel opens, and draws what the desktop has said.",
  feature: "notifications",
  since: "2026-08-30",
  bodies: &[Body::Desktop(draws)],
};

pub const CARD: Check = Check {
  name: "221-a-notification-draws-a-card",
  about: "A notification raised on the bus comes up as a card, top right.",
  feature: "notifications",
  since: "2026-09-10",
  bodies: &[Body::Desktop(card), Body::Device(on_the_device)],
};

pub const TOUCHED: Check = Check {
  name: "222-a-card-goes-when-it-is-touched",
  about: "Touching a notification card takes it off the screen.",
  feature: "notifications",
  since: "2026-09-10",
  bodies: &[Body::Desktop(dismiss_by_touch)],
};

const SUMMARY: &str = "A card on the screen";

const SAID: &str = "raised by the checks, on a bus of their own";

const RAISED_HERE: &str = "raised by the checks, on this desktop's own bus";

const JOURNAL: u32 = 20;

const OUT: f64 = 40.0;

fn draws(stage: &mut Desktop) -> CheckResult {
  stage.open("notifications-panel")?;
  drew(stage)
}

fn raising() -> Result<String, Never> {
  let Ok(notify) = Program::NotifySend.name();
  let Ok(wait) = Program::Gdbus.name();
  let service = requests::NOTIFICATIONS;

  Ok(format!(
    "console-notify >/dev/null 2>&1 & {wait} wait --session --timeout=5 {service} && \
         {notify} --expire-time=0 '{SUMMARY}' '{SAID}'"
  ))
}

fn inside(stage: &mut Desktop) -> Result<Point<f64>, Unchecked> {
  let room = stage.logical()?;
  let Ok(under) = crate::updating::reserved();

  Ok(Point {
    x: f64::from(room.width) - f64::from(placement::IN) - f64::from(placement::PAD),
    y: under + f64::from(placement::IN) + f64::from(placement::PAD),
  })
}

fn spent(name: &str) -> Result<String, Unchecked> {
  let Ok(wanted) = palette();

  wanted
    .get(name)
    .cloned()
    .ok_or_else(|| Unchecked::NoColor(name.to_string()))
}

fn card(stage: &mut Desktop) -> CheckResult {
  let () = raised_card(stage)?;

  sampled(stage)
}

fn raised_card(stage: &mut Desktop) -> CheckResult {
  let () = stage.notifying()?;
  let Ok(raising) = raising();

  let () = stage.open(&raising)?;

  Ok(())
}

fn sampled(stage: &mut Desktop) -> CheckResult {
  let panel = spent("panel")?;
  let at = inside(stage)?;
  let beside = Point { x: OUT, y: at.y };
  let on = stage.color(at)?;
  let off = stage.color(beside)?;

  card_drawn(&panel, at, [&on, &off])
}

fn card_drawn(panel: &str, at: Point<f64>, [on, off]: [&str; 2]) -> CheckResult {
  let drawn = match (on == panel, off == panel) {
    (true, false) => Ready::Yes,
    (true, true) | (false, true) | (false, false) => Ready::NotYet,
  };

  expect_ready(drawn, || {
    format!(
      "a notification was raised, so {} across and {} down is inside the card and should \
             be its own #{panel}, and {OUT} across on the same row is beside it and should not \
             be. What is there instead: #{on} on the card and #{off} beside it",
      at.x, at.y
    )
  })
}

const PRESS: i32 = 12;

fn dismiss_by_touch(stage: &mut Desktop) -> CheckResult {
  let () = raised_card(stage)?;

  touched(stage)
}

fn touched(stage: &mut Desktop) -> CheckResult {
  let Ok(across) =
    console_core_number_conversion::fitted::<i32, u32>(placement::WIDE.within_limits_divide(2));
  let Ok(down) = console_core_number_conversion::fitted::<i32, u32>(PRESS);
  let () = stage.click_in(placement::WHO, (across, down))?;

  after_touch(stage, (across, down))
}

fn after_touch(stage: &mut Desktop, (across, down): (u32, u32)) -> CheckResult {
  let panel = spent("panel")?;
  let at = inside(stage)?;
  let after = stage.color(at)?;
  let gone = match Equality::from(after == panel) {
    Equality::Equal => Ready::NotYet,
    Equality::Unequal => Ready::Yes,
  };

  expect_ready(gone, || {
    format!(
      "the card was touched {across} across and {down} down inside its own surface, so \
             nothing should be standing at {} across and {} down afterwards. What is there \
             instead is the card's own #{panel}",
      at.x, at.y
    )
  })
}

fn came_up(stage: &mut Device) -> Result<Ready, Never> {
  let Ok(where_) = stage.layer(placement::WHO);

  Ok(where_.as_ref().map_or(Ready::NotYet, |_| Ready::Yes))
}

fn closed_state(stage: &mut Device) -> Result<Ready, Never> {
  let Ok(up) = came_up(stage);

  up.flipped()
}

fn in_the_corner(box_: (u32, u32, u32, u32)) -> Result<Point<f64>, Never> {
  let (across, down, wide, _tall) = box_;

  Ok(Point {
    x: f64::from(across) + f64::from(wide) - f64::from(placement::PAD),
    y: f64::from(down) + f64::from(placement::PAD),
  })
}

fn on_the_device(stage: &mut Device) -> CheckResult {
  let Ok(already) = came_up(stage);

  match already {
    Ready::NotYet => raised_on_device(stage),
    Ready::Yes => cannot(
      "there is already a card on the screen, and a check may not take away what it \
                 found",
    ),
  }
}

fn raised_on_device(stage: &mut Device) -> CheckResult {
  let Ok(notification) = Notification::new(Content {
    summary: SUMMARY,
    body: RAISED_HERE,
  });
  let Ok(notification_2) = notification.urgent();
  let Ok(notification_3) = notification_2.staying();
  let Ok(_id) = watching::notify(stage, &notification_3);
  let Ok(up) = stage.until(came_up, PATIENCE);

  match up {
    Outcome::Happened => look_at_card(stage),
    Outcome::RanOut => {
      let Ok(said) = stage.journal("console-notify", JOURNAL);

      failed(format!(
        "a notification was raised on the device and no card came up, so the daemon \
                 under its own unit never drew what the nested desktop draws. What \
                 console-notify said: {said}"
      ))
    }
  }
}

fn look_at_card(stage: &mut Device) -> CheckResult {
  let Ok(where_) = stage.layer(placement::WHO);

  match where_ {
    Some(box_) => painted(stage, box_),
    None => failed(
      "the compositor had a card a moment ago and has none now, so there is nowhere \
                 to look for it"
        .to_string(),
    ),
  }
}

fn painted(stage: &mut Device, box_: (u32, u32, u32, u32)) -> CheckResult {
  let Ok(at) = in_the_corner(box_);
  let panel = spent("panel")?;
  let Ok(()) = stage.again();
  let on = stage.color(at)?;

  touched_away(stage, at, [&panel, &on])
}

fn touched_away(stage: &mut Device, at: Point<f64>, [panel, on]: [&str; 2]) -> CheckResult {
  let Ok(across) =
    console_core_number_conversion::fitted::<i32, u32>(placement::WIDE.within_limits_divide(2));
  let Ok(down) = console_core_number_conversion::fitted::<i32, u32>(PRESS);
  let () = stage.click_in(placement::WHO, (across, down))?;
  let Ok(away) = stage.until(closed_state, PATIENCE);
  let Ok(()) = stage.again();
  let after = stage.color(at)?;
  let drawn = match (on == panel, away, after == panel) {
    (true, Outcome::Happened, false) => Ready::Yes,
    (false, _, _) | (_, Outcome::RanOut, _) | (_, _, true) => Ready::NotYet,
  };

  expect_ready(drawn, || {
    format!(
      "a notification was raised on the device, so {} across and {} down is inside the \
             card the compositor says is there and should be its own #{panel}, and touching it \
             should leave something else in that place. What is there instead: #{on} while the \
             card was up and #{after} after it was touched",
      at.x, at.y
    )
  })
}
