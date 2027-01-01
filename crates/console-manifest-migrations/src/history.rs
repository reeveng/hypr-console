//! Every migration this desktop has needed, oldest first.
//!
//! One module per migration, named for its moment, because the argument for a
//! sweep is as long as the reason a thing cannot be left on a machine and it
//! belongs at the head of the one file that does it. The list below is the
//! order they run in, and `every_file_is_a_migration_that_runs` is what keeps a
//! module written and never listed from being a sweep that never happens.

mod at_1788609965;
mod at_1788696995;
mod at_1788700566;
mod at_1788805664;
mod at_1788813808;
mod at_1788815507;
mod at_1789073080;
mod at_1789084417;
mod at_1789413352;
mod at_1789848578;
mod at_1789933892;
mod at_1789935190;
mod at_1789954335;
mod at_1790200080;
mod at_1790212903;
mod at_1790218469;
mod at_1790221016;
mod at_1790221017;
mod at_1795535160;
mod at_1795614091;
mod at_1795621878;
mod at_1795729529;
mod at_1797713935;

use crate::sweeping::Migration;

pub const EVERY: &[Migration] = &[
  at_1788609965::MIGRATION,
  at_1788696995::MIGRATION,
  at_1788700566::MIGRATION,
  at_1788805664::MIGRATION,
  at_1788813808::MIGRATION,
  at_1788815507::MIGRATION,
  at_1789073080::MIGRATION,
  at_1789084417::MIGRATION,
  at_1789413352::MIGRATION,
  at_1789848578::MIGRATION,
  at_1789933892::MIGRATION,
  at_1789935190::MIGRATION,
  at_1789954335::MIGRATION,
  at_1790200080::MIGRATION,
  at_1790212903::MIGRATION,
  at_1790218469::MIGRATION,
  at_1790221016::MIGRATION,
  at_1790221017::MIGRATION,
  at_1795535160::MIGRATION,
  at_1795614091::MIGRATION,
  at_1795621878::MIGRATION,
  at_1795729529::MIGRATION,
  at_1797713935::MIGRATION,
];

pub const CRATE: &str = "crates/console-manifest-migrations";

pub const DIRECTORY: &str = "src/history";

pub const PREFIX: &str = "at_";

#[cfg(test)]
mod tests {
  use super::*;
  use crate::sweeping::Moment;
  use std::collections::BTreeSet;

  #[test]
  fn they_run_oldest_first_and_no_two_share_a_moment() {
    let moments: Vec<Moment> = EVERY.iter().map(|one| one.moment).collect();

    assert!(moments.windows(2).all(|pair| pair.first() < pair.last()));
  }

  #[test]
  fn only_upgrades_retire_wvkbd_after_installing_the_console_keyboard() {
    use crate::sweeping::{FirstApply, Step, Timing};

    let keyboard = at_1797713935::MIGRATION;
    assert_eq!(keyboard.first_apply(), Ok(FirstApply::Remember));
    assert_eq!(keyboard.timing(), Ok(Timing::AfterDeployment));
    assert_eq!(keyboard.steps, &[Step::RemovePackage("wvkbd")]);
  }

  #[test]
  fn the_old_night_light_package_is_removed_after_deployment() {
    use crate::sweeping::{Step, Timing};

    let night_light = at_1795535160::MIGRATION;
    assert_eq!(night_light.timing(), Ok(Timing::AfterDeployment));
    assert!(
      night_light
        .steps
        .contains(&Step::RemovePackage("hyprsunset"))
    );
  }

  #[test]
  fn the_nix_daemon_is_configured_after_deployment_even_on_the_first_apply() {
    use crate::sweeping::{FirstApply, Timing};

    let nix = at_1795614091::MIGRATION;
    assert_eq!(nix.timing(), Ok(Timing::AfterDeployment));
    assert_eq!(nix.first_apply(), Ok(FirstApply::Run));
    assert_eq!(
      at_1795535160::MIGRATION.first_apply(),
      Ok(FirstApply::Remember)
    );
  }

  #[test]
  fn every_file_is_a_migration_that_runs() -> Result<(), std::io::Error> {
    let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(DIRECTORY);
    let history = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_directory(&at),
    )?;

    let written: BTreeSet<String> = history
      .flatten()
      .flat_map(|entry| {
        let name = entry.file_name();
        let text = name.to_str()?;

        text
          .strip_prefix(PREFIX)
          .and_then(|rest| rest.strip_suffix(".rs"))
          .map(str::to_owned)
      })
      .collect();

    let listed: BTreeSet<String> = EVERY.iter().map(|one| one.moment.to_string()).collect();

    assert_eq!(
      written, listed,
      "a module under {DIRECTORY} is not in EVERY, or is in it under another moment"
    );

    Ok(())
  }
}
