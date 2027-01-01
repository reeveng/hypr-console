//! What the desktop's shape promises, asked of what the compiler saw.
//!
//! The dependency rules check current manifests even without the map feature.
//! Every package needs one home and consumers must use that home's public API.
//! The separate desktop rules below track exceptions in the saved map.
//! They fail when a new exception appears or a listed exception disappears.
//!
//! Run `just map-check` to check the facts collected in
//! `docs/architecture/facts.jsonl` by `just map`. A
//! test crate's own code is not in them -- the lint leaves test builds out --
//! and neither is a crate's use of its own definitions, so "names" below means
//! a crate reaching across into another one.

use console_core_iteration::reject::*;

mod dependencies;

use std::collections::BTreeSet;

use console_development_architecture::Architecture;
use console_development_architecture::facts::{self, Kind};
use console_core_never::Never;

type Failure = Box<dyn std::error::Error>;

fn architecture() -> Result<Architecture, Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let architecture = Architecture::read(&root)?;

  Ok(architecture)
}

#[cfg(test)]
fn ratchet(rule: &str, found: BTreeSet<String>, excused: &[(&str, &str)]) -> Result<(), Never> {
  let excused_2: BTreeSet<String> = excused
    .iter()
    .map(|(named, _why)| String::from(*named))
    .collect();
  let breaking: Vec<&String> = found.difference(&excused_2).collect();
  let mended: Vec<&String> = excused_2.difference(&found).collect();

  assert!(breaking.is_empty(), "{rule}: {breaking:?}");
  assert!(
    mended.is_empty(),
    "{rule} holds now for {mended:?}; take them out of the list of exceptions so it cannot come back"
  );

  Ok(())
}

const COMPOSITOR_EVENTS_EXCUSED: [(&str, &str); 2] = [
  (
    "console-device-events-service",
    "the pool: the one connection to the compositor's events, told to everyone else",
  ),
  (
    "console-device-visibility",
    "`console_device_visibility::events` is where the pool asks the socket's place; it spells a path and opens nothing",
  ),
];

#[test]
#[ignore = "uses the generated architecture snapshot; run just map-check"]
fn nothing_but_the_pool_opens_the_compositors_events() -> Result<(), Failure> {
  let architecture = architecture()?;
  let Ok(found) = facts::whose(&architecture.facts, Kind::Socket, "Events");

  let Ok(()) = ratchet(
    "these reach for the compositor's event socket themselves; subscribe to EventGroup::Compositor through \
         console_device_events_client instead",
    found,
    &COMPOSITOR_EVENTS_EXCUSED,
  );

  Ok(())
}

const SOURCELESS: [(&str, &str); 1] = [(
  "Units",
  "systemd says a unit changed only to a connection holding `Subscribe` open, and a monitor never asks; \
     what it wants is a program that subscribes and stays, which is not a line in sources.rs \
     (console-device-events-service/src/sources.rs says the rest)",
)];

#[test]
#[ignore = "uses the generated architecture snapshot; run just map-check"]
fn every_event_group_the_pool_serves_has_a_source() -> Result<(), Failure> {
  let architecture = architecture()?;
  let Ok(handled) = facts::of_kind(&architecture.facts, Kind::Handles);
  let Ok(sourced) = facts::of_kind(&architecture.facts, Kind::Sources);

  assert!(
    !handled.is_empty(),
    "nothing in console_device_events_service::sources::hold_with handles an event group, so this rule asks nothing; \
         the lint has lost the function"
  );

  let Ok(()) = ratchet(
    "a program can subscribe to these event groups and nothing in console_device_events_service::sources::hold_with says anything on them",
    handled.difference(&sourced).cloned().collect(),
    &SOURCELESS,
  );

  Ok(())
}

// Track each timed operation by package, target and timer kind. A bounded
// wait in one target does not excuse a new polling loop in another.
const TICKING: [(&str, &str); 8] = [
  (
    "console-application-device-launcher/lib/recv_timeout",
    "batch path changes and reconcile the file index after five minutes of silence",
  ),
  (
    "console-application-lock-screen/lock-screen/recv_timeout",
    "bound the account password check to two seconds while preparing the lock screen",
  ),
  (
    "console-application-music/music-bar/recv_timeout",
    "redraw elapsed playback time between player events",
  ),
  (
    "console-application-status-bar/console-bar/status-refresh",
    "refresh battery percentage and signal strength when the hardware sends no change",
  ),
  (
    "console-input-controller/lib/contract",
    "measure the button hold that leaves Game Mode",
  ),
  (
    "console-operating-system-linux-program-runtime/lib/recv_timeout",
    "deliver application timers and check for child exits when no process descriptor is available",
  ),
  (
    "console-panel-user-interface/lib/recv_timeout",
    "bound the wait for confirmation from the session writer",
  ),
  (
    "console-wallpaper/lib/contract",
    "refresh the solar picture and schedule weather retries",
  ),
];

#[test]
#[ignore = "uses the generated architecture snapshot; run just map-check"]
fn nothing_both_subscribes_and_keeps_a_clock() -> Result<(), Failure> {
  let architecture = architecture()?;
  let Ok(subscribing) = facts::packages(&architecture.facts, Kind::Subscribes);
  let found = architecture
    .facts
    .iter()
    .reject(|fact| fact.kind != Kind::Timer)
    .reject(|fact| fact.what == "deadline")
    .reject(|fact| !subscribing.contains_key(&fact.package))
    .map(|fact| format!("{}/{}/{}", fact.package, fact.target, fact.what))
    .collect();

  let Ok(()) = ratchet(
    "these subscribe to an event group and also keep a clock of their own; a reading the pool tells about needs no \
         tick behind it",
    found,
    &TICKING,
  );

  Ok(())
}
