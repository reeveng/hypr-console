//! Earlier installs can still have the pacman package after the old
//! /usr/local/bin copy was retired. Console now starts console-keyboard.

use crate::sweeping::{Migration, Moment, Step};

pub const MIGRATION: Migration = Migration {
  moment: Moment(1_797_713_935),
  says: "removing wvkbd after installing Console’s keyboard",
  steps: &[Step::RemovePackage("wvkbd")],
};
