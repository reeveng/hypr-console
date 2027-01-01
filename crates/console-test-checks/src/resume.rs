//! The windows that were open are open again.
//!
//! `console-resume` is the one feature on this desktop whose whole subject is
//! what happens between two compositors, so it is the one check that cannot be
//! written as a thing done to a screen and then looked at. It is two nested
//! sessions: the first has a window in it and is saved, the second starts with
//! nothing and is asked to put it back. Nothing in the second session opens a
//! terminal, so a terminal in the second session was put there by the thing
//! under test.
//!
//! What this stage can answer is that the windows come back. Where they land it
//! cannot: a window is moved onto the workspace it was saved from by the loop
//! that listens for windows opening, and what that listens to is this desktop's
//! own event pool, which the nested session does not run. On a screen with one
//! workspace there is nothing for that half to get wrong anyway. It is the
//! device's question and the backlog says so.
//!
//! ## It saves into a directory of its own, under the name the unit uses
//!
//! `CONSOLE_RESUME_PATH` is what the program takes for where sessions live, so
//! the check hands it a directory of its own and takes it away at the end. The
//! session inside it is called `default`, because `default` is what the unit
//! saves and this check is about what the unit does -- the rule that a check may
//! not touch someone's `default` is about the person's sessions, and none of
//! these are.
//!
//! What it cannot point somewhere of its own is `XDG_RUNTIME_DIR`, which is
//! where the mark that says this compositor has been put back already lives.
//! hyprctl finds the compositor through the same variable, so a keeper with a
//! runtime directory of its own is a keeper that cannot see the desktop at all.
//! The marks are left where they belong, and the ones a run made are taken away
//! by name afterwards: they are keyed to a compositor that has stopped, and a
//! check may take away what it made.
//!
//! ## What a second start would take is a window no one saved
//!
//! Counting the windows after a second start says nothing, because a keeper
//! that sweeps the screen puts the same session back on it and the count comes
//! out where it started. What tells them apart is a window that is *not* in the
//! session: the check opens one after the putting back has finished, so the
//! screen holds one window the file knows and one it does not, and a second
//! start that sweeps comes back with only the first.
//!
//! That is also why the keeper that puts back is told to save an hour from now.
//! Left on the interval the check saves with, it would write the second window
//! into the session while the check was still setting it up, and then a sweep
//! would put both back and the count would say nothing again. Neither number is
//! a wait: what the check waits for is each step saying it has happened.
//!
//! ## A word it does not know is pressed here, where there is no desktop to lose
//!
//! The other half of this feature is what the program does with a word no one
//! wrote it for, and that half needs no compositor at all -- which is as well,
//! because the way it fails is by sweeping the screen of whoever ran it. So it
//! is pressed with no compositor within reach: the runtime directory it is
//! handed is one of the check's own and empty, so hyprctl can find nothing to
//! talk to, and `HYPRLAND_INSTANCE_SIGNATURE` is taken away, which is the
//! answer `already` refuses to act on. Either of those alone means a fallen-
//! through mode closes no windows, and the check has both.
//!
//! What it presses is the whole program rather than the reading of its words.
//! That the words parse is a unit test in the crate; that a word no one knows
//! reaches a status and not a mode is only true if `main` wires it that way,
//! and the day it did not was the day `cargo run -- --help` closed every window
//! on this laptop.
//!
//! ## The keeper is told to save often
//!
//! It saves when it hears a window open and otherwise when the interval comes
//! round, and what it hears window openings through is the event pool the nested
//! session does not run. So the interval is the one that has to arrive, and it
//! is asked for a second rather than the minute the unit uses. The check does
//! not wait on that number: it waits for the session file to have a line in it,
//! and if the file never comes the check says the session was never written,
//! which is a true sentence about the feature.

use console_device_internal_programs::LocalInternalPrograms;
use console_core_iteration::reject::*;
use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use console_compositor::Window;
use console_core_never::Never;
use console_operating_system::program_lifetime::BoundToParent;
use console_program_lifetime::Still;
use console_session::SAVE_EVERY;
use console_test_stages::checking::{Body, Check, CheckResult, cannot, failed, same};
use console_test_stages::desktop::{Desktop, Installed};
use console_test_stages::here::Here;
use console_operating_system_waiting::{Outcome, Ready, Schedule};

use crate::{Unchecked, after_removal};

const TERMINAL: &str = "alacritty";

const CLASS: &str = "Alacritty";

const SAVED: &str = "default";

const SAVING: Duration = Duration::from_secs(1);

const NOT_SAVING_AGAIN: Duration = Duration::from_secs(3600);

const ASKING_AGAIN: &str = "0.2";

const TWO: u32 = 2;

const ONE: u32 = 1;

const KEEPER: &str = "console-resume";

const UNKNOWN: &str = "--version";

const REFUSING: Duration = Duration::from_secs(5);

const ASKING: Duration = Duration::from_millis(50);

pub const REFUSED: Check = Check {
  name: "360-a-word-the-session-keeper-does-not-know",
  about: "A word the session keeper does not know is refused rather than read as no word at all.",
  feature: "resume",
  since: "2026-09-07",
  bodies: &[Body::Here(refused)],
};

pub const AGAIN: Check = Check {
  name: "370-the-windows-that-were-open",
  about: "A window open when the desktop went away is open again when it comes back.",
  feature: "resume",
  since: "2026-09-07",
  bodies: &[Body::Desktop(again)],
};

pub const NOT_TWICE: Check = Check {
  name: "380-a-restart-is-not-a-desktop-starting",
  about: "The session keeper started again leaves the windows that are on the screen.",
  feature: "resume",
  since: "2026-09-07",
  bodies: &[Body::Desktop(not_twice)],
};

fn ours(name: &str) -> Result<PathBuf, Unchecked> {
  console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(&format!("resume-{name}")),
  )
  .map_err(Unchecked::Temporary)
}

fn resume_command(at: &Path, how_often: Duration) -> Result<String, Never> {
  Ok(format!(
    "CONSOLE_RESUME_PATH={} {KEEPER} {} {}",
    at.display(),
    SAVE_EVERY.spelling,
    how_often.as_secs()
  ))
}

fn logged_resume_command(at: &Path, how_often: Duration, said: &Path) -> Result<String, Never> {
  let Ok(keeping) = resume_command(at, how_often);

  Ok(format!("{keeping} >> {} 2>&1", said.display()))
}

fn after_file(there: &Path, then: &str) -> Result<String, Never> {
  Ok(format!(
    "until [ -s {} ]; do sleep {ASKING_AGAIN}; done; {then}",
    there.display()
  ))
}

fn marked() -> Result<PathBuf, Unchecked> {
  let Ok(runtime) = LocalPlaces::run(console_device_locations::runtime());

  let runtime_3 = match runtime {
    Some(runtime_2) => runtime_2,
    None => return Err(Unchecked::NoRuntime),
  };

  Ok(runtime_3.join(console_session::APPLICATION))
}

fn marks() -> Result<BTreeSet<PathBuf>, Unchecked> {
  let at = marked()?;

  let read = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(&at),
  ) {
    Ok(read) => read,
    Err(_nothing_has_been_put_back_here) => return Ok(BTreeSet::new()),
  };

  Ok(read.flatten().map(|entry| entry.path()).collect())
}

fn unmark(before: &BTreeSet<PathBuf>, checked: CheckResult) -> CheckResult {
  let after = match marks() {
    Ok(after) => after,
    Err(_nothing_says_where_the_marks_are) => return checked,
  };
  let mut cleared = checked;

  for at in after.difference(before) {
    cleared = after_removal(
      cleared,
      at,
      console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::remove_file(at),
      ),
    );
  }

  cleared
}

fn refused(_stage: &mut Here) -> CheckResult {
  let Ok(keeper) =
    LocalInternalPrograms::run(console_device_internal_programs::beside_this_program(KEEPER));
  let at = ours("refused")?;

  let Ok(mut command) = console_device_external_programs::command_for(&keeper);

  command
    .arg(UNKNOWN)
    .env("CONSOLE_RESUME_PATH", at.join("sessions"))
    .env("XDG_RUNTIME_DIR", &at)
    .env_remove(console_compositor::session::SIGNATURE)
    .stdout(Stdio::null())
    .stderr(Stdio::null());

  let mut running = match console_operating_system::Effect::run(
    console_operating_system::program_lifetime::alongside(),
    &mut command,
  ) {
    Ok(running) => running,
    Err(fault) => return failed(format!("{}: {fault}", keeper.display())),
  };

  let Ok(patience) = Schedule::asking_every(REFUSING, ASKING);

  let Ok(waited) = console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until_handed(
    patience,
    &mut running,
    |running_2| {
      let Ok(still) = console_program_lifetime::LocalChildren::run(running_2.still());

      Ok(match still {
        Still::Ended => Ready::Yes,
        Still::Running => Ready::NotYet,
      })
    },
  ));

  let done = ended(running, waited);

  after_removal(
    done,
    &at,
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&at),
    ),
  )
}

fn ended(mut running: BoundToParent, waited: Outcome) -> CheckResult {
  match waited {
    Outcome::RanOut => failed(format!(
      "{KEEPER} {UNKNOWN} was still running after {}s, so the word was read as no word at \
             all -- and no word at all is the mode that closes every window",
      REFUSING.as_secs()
    )),
    Outcome::Happened => ended_as(&mut running),
  }
}

fn ended_as(running: &mut BoundToParent) -> CheckResult {
  let how = match console_operating_system_waiting::clock::LiveClock::run(running.wait()) {
    Ok(how) => how,
    Err(cause) => return failed(format!("what {KEEPER} ended as: {cause}")),
  };

  match how.code() {
    Some(0) => failed(format!(
      "{KEEPER} {UNKNOWN} ended saying all was well, so a word no one wrote it \
                     for is a word it takes"
    )),
    Some(_) | None => Ok(()),
  }
}

fn terminal(saying: &Path) -> Result<String, Never> {
  Ok(format!(
    "{TERMINAL} -e sh -c 'echo up > {}; exec sh'",
    saying.display()
  ))
}

fn terminals(open: &[Window]) -> Result<u32, Never> {
  console_core_number_conversion::fitted(
    open
      .iter()
      .reject(|window| window.first_class != CLASS)
      .count(),
  )
}

fn saving(stage: &mut Desktop, at: &Path) -> CheckResult {
  let Ok(keeping) = resume_command(at, SAVING);

  stage.open(TERMINAL)?;
  stage.open(&keeping)?;
  stage.not_before(&at.join(SAVED).join("exec.conf"))?;

  let open = stage.windows()?;
  let Ok(many) = terminals(&open);

  same(&many, &ONE, || {
    format!(
      "the session was saved with {many} terminals in it, so what it is about to be asked \
             to put back is not what this check opened"
    )
  })
}

fn with_a_terminal(
  stage: &mut Desktop,
  named: &str,
  then: fn(&mut Desktop, &Path) -> CheckResult,
) -> CheckResult {
  let Ok(installed) = stage.installed(TERMINAL);

  match installed {
    Installed::No => return cannot("alacritty is not installed on this machine"),
    Installed::Yes => {}
  }

  let at = ours(named)?;
  let before = marks()?;

  let done = then(stage, &at);
  let cleared = unmark(&before, done);

  after_removal(
    cleared,
    &at,
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&at),
    ),
  )
}

fn again(stage: &mut Desktop) -> CheckResult {
  with_a_terminal(stage, "came-back", saved_and_put_back)
}

fn saved_and_put_back(stage: &mut Desktop, at: &Path) -> CheckResult {
  saving(stage, at)?;

  let Ok(keeping) = resume_command(at, NOT_SAVING_AGAIN);
  let Ok(()) = stage.fresh();

  stage.open(&keeping)?;

  let open = stage.windows()?;
  let Ok(many) = terminals(&open);

  same(&many, &ONE, || {
    format!(
      "a desktop that came up with nothing on it has {many} terminals on it after the \
             session keeper ran, where the session it was handed has one"
    )
  })
}

fn not_twice(stage: &mut Desktop) -> CheckResult {
  with_a_terminal(stage, "not-twice", put_back_and_started_again)
}

fn put_back_and_started_again(stage: &mut Desktop, at: &Path) -> CheckResult {
  saving(stage, at)?;

  let put_back = at.join("put-back");
  let opened = at.join("opened");
  let again = at.join("again");

  let Ok(first) = logged_resume_command(at, NOT_SAVING_AGAIN, &put_back);
  let Ok(second) = logged_resume_command(at, NOT_SAVING_AGAIN, &again);
  let Ok(terminal) = terminal(&opened);
  let Ok(no_one_saved_it) = after_file(&put_back, &terminal);
  let Ok(started_again) = after_file(&opened, &second);

  let Ok(()) = stage.fresh();
  let () = stage.open(&first)?;
  let () = stage.open(&no_one_saved_it)?;
  let () = stage.open(&started_again)?;

  opened_twice(stage, &again)
}

fn opened_twice(stage: &mut Desktop, again: &std::path::Path) -> CheckResult {
  let () = stage.not_before(again)?;
  let open = stage.windows()?;
  let Ok(many) = terminals(&open);

  same(&many, &TWO, || {
    format!(
      "the session keeper started a second time on a desktop it had already put back, and \
             the screen went from two terminals to {many}. The one it opened itself was in the \
             session; the other was not, so a screen swept and rebuilt out of the file comes \
             back with only the first"
    )
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_compositor::{Filling, Floating, Pinned};

  fn windows(classes: &[&str]) -> Result<Vec<Window>, Never> {
    Ok(
      classes
        .iter()
        .map(|class| Window {
          address: "0x1".to_string(),
          title: "a shell".to_string(),
          first_class: class.to_string(),
          first_title: "a shell".to_string(),
          workspace: 1,
          workspace_named: "1".to_string(),
          monitor: Some(0),
          floating: Floating::No,
          pinned: Pinned::No,
          filling: Filling::None,
          at: (0, 0),
          size: (800, 600),
          pid: 42,
        })
        .collect(),
    )
  }

  #[test]
  fn the_terminals_are_counted_and_nothing_else_is() {
    let Ok(open) = windows(&[CLASS, "org.kde.dolphin", CLASS]);

    assert_eq!(terminals(&open), Ok(2));
    assert_eq!(terminals(&[]), Ok(0));
  }

  #[test]
  fn the_keeper_is_told_where_to_keep_the_session_and_how_often() {
    let Ok(keeping) = resume_command(Path::new("/home/console-test/somewhere"), SAVING);

    assert!(
      keeping.starts_with("CONSOLE_RESUME_PATH=/home/console-test/somewhere "),
      "{keeping}"
    );
    assert!(
      keeping.ends_with(&format!("{KEEPER} {} 1", SAVE_EVERY.spelling)),
      "{keeping}"
    );
  }

  #[test]
  fn the_keeper_that_is_putting_back_is_not_the_one_that_saves() {
    let Ok(saving) = resume_command(Path::new("/home/console-test/somewhere"), SAVING);
    let Ok(putting_back) =
      resume_command(Path::new("/home/console-test/somewhere"), NOT_SAVING_AGAIN);

    assert_ne!(
      saving, putting_back,
      "a keeper that goes on saving while the check presses it saves the window the check \
             opened next, and the second start then has two to put back"
    );
  }

  #[test]
  fn nothing_is_started_until_the_thing_it_waits_for_is_there() {
    let Ok(waited) = after_file(Path::new("/home/console-test/said"), "alacritty");

    assert!(
      waited.starts_with("until [ -s /home/console-test/said ];"),
      "{waited}"
    );
    assert!(waited.ends_with("; alacritty"), "{waited}");
  }

  #[test]
  fn the_second_terminal_says_when_its_shell_is_up_rather_than_when_it_was_asked_for() {
    let Ok(terminal) = terminal(Path::new("/home/console-test/two"));

    assert!(
      terminal.contains("echo up > /home/console-test/two"),
      "{terminal}"
    );
    assert!(terminal.starts_with(TERMINAL), "{terminal}");
  }
}
