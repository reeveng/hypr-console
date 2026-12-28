//! Held with both triggers, a shoulder carries the window rather than leaving it.

use console_input_controller::effect::{CompositorAction, Payload, WorkspaceTarget};
use console_test_stages::checking::{Body, Check, CheckResult, happened, not_same, same};
use console_test_stages::device::TriggerTravel;
use console_test_stages::device::{Device, OPENING, PATIENCE};
use console_test_stages::here::{Here, TURNS};

pub const CARRY: Check = Check {
  name: "020-carry-a-window",
  about: "Held with both triggers, a shoulder carries the window rather than leaving it.",
  feature: "carry",
  since: "2026-08-25",
  bodies: &[Body::Here(carry_here), Body::Device(carry_there)],
};

pub const HALF: Check = Check {
  name: "021-a-half-pull-is-not-a-hold",
  about: "A trigger short of held moves you, and leaves the window where it was.",
  feature: "carry",
  since: "2026-08-25",
  bodies: &[Body::Here(half_here), Body::Device(half_there)],
};

fn carry_here(stage: &mut Here) -> CheckResult {
  chord_here(stage, (1.0, Payload::Window))
}

fn carry_there(stage: &mut Device) -> CheckResult {
  let shifted = carry_out(stage)?;

  carry_back(stage, &shifted)
}

struct Shifted {
  where_: String,
  set_out: i64,
  there: String,
  arrived: i64,
}

fn carry_out(stage: &mut Device) -> Result<Shifted, console_test_stages::checking::Why> {
  let () = something_open(stage)?;
  let Ok(where_) = stage.workspace();
  let Ok(set_out) = stage.windows_here();
  let () = stage.trigger("l2", TriggerTravel(1.0))?;
  let () = stage.trigger("r2", TriggerTravel(1.0))?;
  let Ok(()) = stage.press("r1");
  let () = stage.trigger("r2", TriggerTravel(0.0))?;
  let () = stage.trigger("l2", TriggerTravel(0.0))?;
  let Ok(_) = stage.changed(Device::workspace, &where_, PATIENCE);
  let Ok(there) = stage.workspace();
  let Ok(arrived) = stage.windows_here();

  Ok(Shifted {
    where_,
    set_out,
    there,
    arrived,
  })
}

fn carry_back(stage: &mut Device, shifted: &Shifted) -> CheckResult {
  let () = stage.trigger("l2", TriggerTravel(1.0))?;
  let () = stage.trigger("r2", TriggerTravel(1.0))?;
  let Ok(()) = stage.press("l1");
  let () = stage.trigger("r2", TriggerTravel(0.0))?;
  let () = stage.trigger("l2", TriggerTravel(0.0))?;
  let Ok(_) = stage.changed(Device::workspace, &shifted.there, PATIENCE);
  let () = not_same(&shifted.there, &shifted.where_, || {
    "it did not move".to_string()
  })?;

  same(&shifted.arrived, &shifted.set_out, || {
    format!(
      "{set_out} window(s) set out and {arrived} arrived",
      set_out = shifted.set_out,
      arrived = shifted.arrived
    )
  })
}

fn half_here(stage: &mut Here) -> CheckResult {
  chord_here(stage, (0.4, Payload::None))
}

fn chord_here(stage: &mut Here, (second, carrying): (f64, Payload)) -> CheckResult {
  stage.trigger("l2", TriggerTravel(1.0))?;
  stage.trigger("r2", TriggerTravel(second))?;
  stage.press("r1")?;

  let Ok(()) = stage.settle(TURNS);
  let Ok(asked) = stage.dispatches();

  let wanted = CompositorAction::MoveWorkspace {
    target: WorkspaceTarget::Relative(1),
    carrying,
  };

  same(&asked, &[wanted], || format!("it asked for {asked:?}"))
}

fn half_there(stage: &mut Device) -> CheckResult {
  let () = something_open(stage)?;
  let Ok(where_) = stage.workspace();
  let () = stage.trigger("l2", TriggerTravel(1.0))?;
  let () = stage.trigger("r2", TriggerTravel(0.4))?;
  let Ok(()) = stage.press("r1");
  let () = stage.trigger("r2", TriggerTravel(0.0))?;
  let () = stage.trigger("l2", TriggerTravel(0.0))?;
  let Ok(moved) = stage.changed(Device::workspace, &where_, PATIENCE);
  let Ok(there) = stage.workspace();
  let Ok(came) = stage.windows_here();
  let Ok(()) = stage.press("l1");
  let Ok(_) = stage.changed(Device::workspace, &there, PATIENCE);

  half_landed(moved, &where_, came)
}

fn half_landed(
  moved: console_test_stages::device::Outcome,
  where_: &str,
  came: i64,
) -> CheckResult {
  let () = happened(moved, || {
    format!("a half pull left us on {where_}, and it should move")
  })?;

  same(&came, &0, || {
    format!("{came} window(s) came along and none should have")
  })
}

pub fn something_open(stage: &mut Device) -> CheckResult {
  let Ok(here) = stage.windows_here();

  match ::core::cmp::PartialOrd::partial_cmp(&(here), &(0)) {
    Some(::core::cmp::Ordering::Greater) => Ok(()),
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {
      let Ok(waited) = stage.open("alacritty", OPENING);

      happened(waited, || "nothing would open on the device".to_string())
    }
  }
}
