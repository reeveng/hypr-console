//! Contract between the manifest's service lifecycle and the host.
//! The host selects the user session. Each request addresses at most one
//! unit in that session. Verification follows all start attempts, and
//! recovery must attempt every previously started unit even after refusal.

use console_core_never::Never;

use crate::machine::{Ran, user_systemctl};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change<'a> {
  Reload,
  Enable(&'a str),
  Start(&'a str),
  Restart(&'a str),
  DisableNow(&'a str),
  Mask(&'a str),
  Unmask(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enablement {
  Enabled,
  Masked,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  Active,
  Failed,
  Other,
}

pub trait UnitManager {
  fn change(&mut self, action: Change<'_>) -> Result<Ran, Never>;

  fn enablement(&self, unit: &str) -> Result<Enablement, Never>;

  fn activity(&self, unit: &str) -> Result<Activity, Never>;
}

pub struct LocalUnits;

impl UnitManager for LocalUnits {
  fn change(&mut self, action: Change<'_>) -> Result<Ran, Never> {
    let Ok(result) = match action {
      Change::Reload => user_systemctl(&["daemon-reload"]),
      Change::Enable(unit) => user_systemctl(&["enable", unit]),
      Change::Start(unit) => user_systemctl(&["start", unit]),
      Change::Restart(unit) => user_systemctl(&["restart", unit]),
      Change::DisableNow(unit) => user_systemctl(&["disable", "--now", unit]),
      Change::Mask(unit) => user_systemctl(&["mask", unit]),
      Change::Unmask(unit) => user_systemctl(&["unmask", unit]),
    };

    Ok(result.ran)
  }

  fn enablement(&self, unit: &str) -> Result<Enablement, Never> {
    let Ok(reply) = user_systemctl(&["is-enabled", unit]);

    Ok(match reply.out.as_str() {
      "enabled" => Enablement::Enabled,
      "masked" => Enablement::Masked,
      _other => Enablement::Other,
    })
  }

  fn activity(&self, unit: &str) -> Result<Activity, Never> {
    let Ok(reply) = user_systemctl(&["is-active", unit]);

    Ok(match reply.out.as_str() {
      "active" => Activity::Active,
      "failed" => Activity::Failed,
      _other => Activity::Other,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Cores, fallen, restart_after_undo};

  #[derive(Debug, PartialEq, Eq)]
  enum Recorded {
    Reload,
    Restart(String),
    Unexpected,
  }

  #[derive(Default)]
  struct Session(Vec<Recorded>);

  impl UnitManager for Session {
    fn change(&mut self, action: Change<'_>) -> Result<Ran, Never> {
      self.0.push(match action {
        Change::Reload => Recorded::Reload,
        Change::Restart(unit) => Recorded::Restart(unit.to_owned()),
        Change::Enable(_)
        | Change::Start(_)
        | Change::Mask(_)
        | Change::Unmask(_)
        | Change::DisableNow(_) => Recorded::Unexpected,
      });
      Ok(Ran::Badly)
    }

    fn enablement(&self, _unit: &str) -> Result<Enablement, Never> {
      Ok(Enablement::Enabled)
    }

    fn activity(&self, unit: &str) -> Result<Activity, Never> {
      Ok(match unit {
        "failed.service" => Activity::Failed,
        "running.service" => Activity::Active,
        _inactive => Activity::Other,
      })
    }
  }

  #[test]
  fn verification_and_recovery_only_touch_attempted_units() {
    let mut manager = Session::default();
    let Ok(one) = Cores::one();
    let failed = String::from("failed.service");
    let running = String::from("running.service");
    let attempts = [&failed, &running];
    let Ok(failures) = fallen(&manager, one, &attempts);
    assert_eq!(failures, ["failed.service"]);
    let written = [String::from("/etc/systemd/user/failed.service")];
    let Ok(()) = restart_after_undo(&mut manager, &written, &attempts);
    let Ok(()) = restart_after_undo(&mut manager, &[String::from("/etc/other")], &[]);
    assert_eq!(
      manager.0,
      [
        Recorded::Reload,
        Recorded::Restart(failed),
        Recorded::Restart(running)
      ]
    );
  }
}
