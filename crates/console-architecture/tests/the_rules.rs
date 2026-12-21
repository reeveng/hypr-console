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

mod dependencies;

#[cfg(feature = "map")]
use std::collections::BTreeSet;

#[cfg(feature = "map")]
use console_architecture::Architecture;
#[cfg(feature = "map")]
use console_architecture::facts::{self, Kind};
#[cfg(feature = "map")]
use console_core_never::Never;

type Failure = Box<dyn std::error::Error>;

#[cfg(feature = "map")]
fn architecture() -> Result<Architecture, Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let architecture = Architecture::read(&root)?;

  Ok(architecture)
}

#[cfg(test)]
#[cfg(feature = "map")]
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

#[cfg(feature = "map")]
const COMPOSITOR_EVENTS_EXCUSED: [(&str, &str); 2] = [
  (
    "console-events",
    "the pool: the one connection to the compositor's events, told to everyone else",
  ),
  (
    "console-onscreen",
    "`console_onscreen::events` is where the pool asks the socket's place; it spells a path and opens nothing",
  ),
];

#[cfg(feature = "map")]
#[test]
#[ignore = "uses the generated architecture snapshot; run just map-check"]
fn nothing_but_the_pool_opens_the_compositors_events() -> Result<(), Failure> {
  let architecture = architecture()?;
  let Ok(found) = facts::whose(&architecture.facts, Kind::Socket, "Events");

  let Ok(()) = ratchet(
    "these reach for the compositor's event socket themselves; subscribe to EventGroup::Compositor through \
         console_events instead",
    found,
    &COMPOSITOR_EVENTS_EXCUSED,
  );

  Ok(())
}

#[cfg(feature = "map")]
const SOURCELESS: [(&str, &str); 1] = [(
  "Units",
  "systemd says a unit changed only to a connection holding `Subscribe` open, and a monitor never asks; \
     what it wants is a program that subscribes and stays, which is not a line in sources.rs \
     (console-events/src/sources.rs says the rest)",
)];

#[cfg(feature = "map")]
#[test]
#[ignore = "uses the generated architecture snapshot; run just map-check"]
fn every_event_group_the_pool_serves_has_a_source() -> Result<(), Failure> {
  let architecture = architecture()?;
  let Ok(handled) = facts::of_kind(&architecture.facts, Kind::Handles);
  let Ok(sourced) = facts::of_kind(&architecture.facts, Kind::Sources);

  assert!(
    !handled.is_empty(),
    "nothing in console_events::sources::hold_with handles an event group, so this rule asks nothing; \
         the lint has lost the function"
  );

  let Ok(()) = ratchet(
    "a program can subscribe to these event groups and nothing in console_events::sources::hold_with says anything on them",
    handled.difference(&sourced).cloned().collect(),
    &SOURCELESS,
  );

  Ok(())
}

#[cfg(feature = "map")]
const TICKING: [(&str, &str); 7] = [
  (
    "console-application-music",
    "`music-bar` draws its line again every ten seconds underneath its Player and Compositor \
         subscriptions; a tick, the same shape as the bar's",
  ),
  (
    "console-wallpaper",
    "uses shared runtime timers to refresh the solar picture and schedule weather retries",
  ),
  (
    "console-status-bar",
    "`watch::tick` keeps two clocks, each for something no source says: the battery every thirty seconds, \
         because the firmware is not obliged to raise a uevent per percent, and the network every sixty, because \
         `nmcli monitor` never says how strong the signal is. When both go this line goes with them",
  ),
  (
    "console-lock-screen",
    "the password availability request has a bounded receive during lock-screen preparation",
  ),
  (
    "console-panel-service",
    "the service bounds each wait for a panel's first drawing",
  ),
  (
    "console-operating-system-linux",
    "the loop that carries out the timers and subscriptions other programs ask for; the clock is theirs",
  ),
  (
    "console-input-controller",
    "the profile loader asks the bus again every second until it answers, which is waiting for a thing to \
         come up rather than reading an event group again",
  ),
];

#[cfg(feature = "map")]
#[test]
#[ignore = "uses the generated architecture snapshot; run just map-check"]
fn nothing_both_subscribes_and_keeps_a_clock() -> Result<(), Failure> {
  let architecture = architecture()?;
  let Ok(subscribing) = facts::packages(&architecture.facts, Kind::Subscribes);
  let timing: BTreeSet<_> = architecture
    .facts
    .iter()
    .filter(|fact| fact.kind == Kind::Timer && fact.what != "deadline")
    .map(|fact| &fact.package)
    .collect();
  let found = subscribing
    .keys()
    .filter(|package| timing.contains(package))
    .cloned()
    .collect();

  let Ok(()) = ratchet(
    "these subscribe to an event group and also keep a clock of their own; a reading the pool tells about needs no \
         tick behind it",
    found,
    &TICKING,
  );

  Ok(())
}
