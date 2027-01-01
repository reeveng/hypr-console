//! Nothing holds a child process without saying how long it means to hold it.
//!
//! The fault this is here for did not look like a fault for six days. A
//! settings panel opened in a nested desktop starts `pactl subscribe` to hear
//! about the volume, and a nested desktop is torn down rather than closed, so
//! the panel died on a path that never reached the line that stopped its
//! watcher. One orphan per run, sixty-five runs, and then pipewire-pulse --
//! which serves sixty-four clients and refuses the sixty-fifth -- turned away
//! every `pactl` on the machine. What that looked like from a keyboard was the
//! volume keys not working.
//!
//! The panel's mistake is not visible at the line that made it. `spawn` hands
//! back a `Child`, a `Child` that is dropped is not killed, and a field holding
//! one says nothing about whether that is meant. The lifetime crates have
//! the answers as types -- `BoundToParent`, which dies with whoever started it,
//! `Detached`, which is meant not to, and `Forked`, which dies with whoever
//! started it, takes what it started along, and can be interrupted by a value
//! -- and every one of them survives the paths no one thought about, because
//! the kernel's signal and the drop are both under each. What this test does is
//! make them the only answers available: a `Child` named anywhere else is an
//! answer given by not answering.
//!
//! One thing it deliberately does not look at: it reads the type, not `spawn`.
//! A command that is spawned, read to the end and waited for inside one
//! function is over before that function returns and cannot be left behind --
//! `ffmpeg` decoding a wallpaper is that, and so is the `notify-send` that is
//! asked a question with a timeout on it. What is kept is what has to be
//! answered for, and keeping one means naming the type.
//! The bounded command provider owns temporary child handles for the duration
//! of the command and its timeout cleanup.
//! Login workers must outlive a command timeout along with their sessions.
//! The greeter's final acknowledgement after authentication may still time out.

mod reading;

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_repository::sources::{Spelled, Word, spells};
use reading::{Failure, missing, naming, read};

const EXCUSED: [&str; 4] = [
  "console-operating-system-processes",
  "console-program-lifetime",
  "console-operating-system-linux-process-supervision",
  "console-test-desktop",
];

// These crates also use Child for syntax, directory entries, UI text or
// ConsoleOS pipes. Keep checking any of their modules that use std.
const OTHER_USES: [&str; 7] = [
  "console-core-cascading-style-sheets",
  "console-core-base-media-boxes",
  "console-core-video-decoding-matroska-container",
  "console-core-effect-path",
  "console-application-native-launcher",
  "console-operating-system-consoleos-process-supervision",
  "console-operating-system-unified-extensible-firmware-interface",
];

#[test]
fn nothing_holds_a_child_without_saying_how_long_for() -> Result<(), Failure> {
  let word = format!("{}{}", "Chi", "ld");
  let Ok(root) = reading::root();
  let crates = root.join("crates");
  let mut holding = Vec::new();
  for file in naming(&word, &EXCUSED)? {
    let path = std::path::Path::new(&file);
    let source = LocalFiles::run(filesystem::read_text(path))?;
    let Ok(standard) = spells(&source, Word("std"));
    let other = OTHER_USES
      .iter()
      .any(|name| path.starts_with(crates.join(name)));
    match (other, standard) {
      (true, Spelled::No) => {}
      (true, Spelled::Yes) | (false, _) => holding.push(file),
    }
  }

  assert!(
    holding.is_empty(),
    "these hold a process without saying whether it outlives them; use \
         the platform's BoundToParent or console_program_lifetime's Detached: {holding:?}"
  );

  Ok(())
}

#[test]
fn the_lifetime_types_still_declare_their_guarantees() -> Result<(), Failure> {
  let said = read("crates/console-program-lifetime/src/process.rs")?;
  let native = read("crates/console-operating-system-linux-process-supervision/src/lib.rs")?;
  let forks = read("crates/console-operating-system-linux-process-supervision/src/forks.rs")?;

  assert!(
    native.contains("pub struct BoundToParent"),
    "the one that dies with us is gone"
  );
  assert!(
    said.contains("pub struct Detached"),
    "the one that is meant not to is gone"
  );
  assert!(
    forks.contains("pub struct Forked"),
    "the one that can be interrupted is gone"
  );
  assert!(
    native.contains("PR_SET_PDEATHSIG"),
    "the kernel's half is gone, and the drop is alone again"
  );

  Ok(())
}

#[test]
fn login_workers_and_their_sessions_have_no_command_deadline() -> Result<(), Failure> {
  let login = read("crates/console-login-window/src/bin/login-window.rs")?;

  for name in ["desktop", "desktop_session", "greeter_session"] {
    let (_, rest) = login.split_once(&format!("fn {name}(")).ok_or(name)?;
    let (body, _) = rest.split_once("\n}").ok_or(name)?;
    assert!(
      !body.contains(".wait("),
      "{name} must use the session supervisor"
    );
    assert!(
      body.contains("run_session("),
      "{name} must supervise its child until logout"
    );
  }

  Ok(())
}

#[test]
fn every_excused_crate_is_a_crate() {
  let Ok(missing) = missing(&[EXCUSED.as_slice(), OTHER_USES.as_slice()].concat());

  assert!(
    missing.is_empty(),
    "excused from a rule but not in the tree: {missing:?}"
  );
}
