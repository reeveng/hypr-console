//! What a boot says about the newest generation, and when it sends the next
//! boot back to the snapshot before it.
//!
//! An apply does not restart the machine, so whether what it wrote comes up is
//! only ever answered by some later boot, often days after the person who
//! applied it has gone. A boot of the ordinary root counts a try against the
//! newest generation before the login window starts, and the login window
//! starting says it came up. A generation that has come up once is good and is
//! never gone back from: a fault after that is not the apply's, and the menu
//! that follows any boot that did not come up is still there.
//!
//! **The third try arms the way back, and does not take it.** The loader has read
//! its variables by the time anything here runs, so what this boot can do is
//! say where the next one goes. The try that reaches the limit writes the
//! snapshot's entry as the next boot's one-shot and still carries on; if it
//! comes up after all, the one-shot is taken back. Three and not one because a
//! boot also ends when a battery dies or somebody holds the power button, and
//! a person sent to last week's machine for that has lost something the
//! apply never broke. This is systemd's boot counting, kept by the machine
//! rather than by the loader, because this loader says it does not count.
//!
//! **The way back is to the last machine that came up**, which is the
//! snapshot before the oldest generation since the last good one. Two applies
//! with no restart between them are two generations neither of which has
//! come up, and the snapshot between them is a machine nobody has seen start.
//! A generation with no snapshot recorded -- a filesystem that could not take
//! one, or a line written before they were kept -- is passed over, and one
//! that finds nothing to go back to only counts.
//!
//! The recovery menu takes the word back, as it already does the menu's
//! timeout: a login window that fell until it stopped being restarted had
//! already said the boot came up.
//! A confirmed boot clears its rollback selection before committing the good
//! record. A retry after either write can then finish the same confirmation.

use console_core_arithmetic::WithinLimitsAdd;
use std::cmp::Ordering;

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service, Transition};

use crate::generations::{self, Boot, Generation, SnapshotNumber};
use crate::unapplied::Unapplied;

enum GenerationMatch {
  Same,
  Different,
}

impl From<bool> for GenerationMatch {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

pub const TRIES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OneShot {
  Snapshot(SnapshotNumber),
  Clear,
  Leave,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decided {
  pub generation: Option<Generation>,
  pub one_shot: OneShot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
  Started,
  Complete,
  Failed,
}

pub(crate) struct Recording {
  pub(crate) event: Event,
  pub(crate) kept: Vec<Generation>,
}

pub(crate) enum State {
  Remembering(OneShot),
  Clearing(Generation),
  Selecting,
  Finished(Result<(), Unapplied>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
  Remember(Generation),
  Select(Selection),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Remember(_) => &[Service::FileSystem, Service::Console],
      Self::Select(Selection::Clear) => &[Service::Process],
      Self::Select(Selection::Snapshot(_)) => {
        &[Service::FileSystem, Service::Console, Service::Process]
      }
    })
  }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Selection {
  Clear,
  Snapshot(SnapshotNumber),
}

pub(crate) enum Report {
  Remembered(Result<(), Unapplied>),
  Selected(Result<(), Unapplied>),
}

pub(crate) struct BootRecord;

impl Machine for BootRecord {
  type Input = Recording;
  type State = State;
  type Request = Report;
  type Effect = Effect;

  fn initialize(
    input: &Recording,
    _previous: Option<State>,
    effects: &mut Queue<Effect>,
  ) -> Result<State, Never> {
    let Ok(decision) = decide(input.event, &input.kept);

    match (decision.generation, decision.one_shot) {
      (Some(generation), OneShot::Clear) => {
        let Ok(()) = effects.offer(Effect::Select(Selection::Clear));

        Ok(State::Clearing(generation))
      }
      (Some(generation), next) => {
        let Ok(()) = effects.offer(Effect::Remember(generation));

        Ok(State::Remembering(next))
      }
      (None, next) => select(next, effects),
    }
  }

  fn handle(state: State, report: Report, effects: &mut Queue<Effect>) -> Result<State, Never> {
    match (state, report) {
      (State::Remembering(next), Report::Remembered(Ok(()))) => select(next, effects),
      (State::Remembering(_), Report::Remembered(Err(fault))) => Ok(State::Finished(Err(fault))),
      (State::Clearing(generation), Report::Selected(Ok(()))) => {
        let Ok(()) = effects.offer(Effect::Remember(generation));

        Ok(State::Remembering(OneShot::Leave))
      }
      (State::Clearing(_), Report::Selected(Err(fault))) => Ok(State::Finished(Err(fault))),
      split_rest => handle_continued(split_rest.0, split_rest.1, effects),
    }
  }
}

fn handle_continued(
  state: State,
  report: Report,
  effects: &mut Queue<Effect>,
) -> Result<State, Never> {
  match (state, report) {
    (State::Selecting, Report::Selected(result)) => Ok(State::Finished(result)),
    split_rest => handle_continued_2(split_rest.0, split_rest.1, effects),
  }
}

fn handle_continued_2(
  state: State,
  report: Report,
  _effects: &mut Queue<Effect>,
) -> Result<State, Never> {
  match (state, report) {
    (unchanged, _) => Ok(unchanged),
  }
}

pub(crate) fn record(
  input: &Recording,
  mut remember: impl FnMut(&Generation) -> Result<(), Unapplied>,
  mut select_boot: impl FnMut(Selection) -> Result<(), Unapplied>,
) -> Result<(), Unapplied> {
  let Ok(first) = BootRecord::initial_transition(input, None);
  let ended = iterate(
    (first, &mut remember, &mut select_boot),
    |(turn, save, choose)| {
      let Transition {
        state: current,
        effects,
      } = turn;
      let requested: Result<[Effect; 1], _> = effects.try_into();
      let (state, effect) = match (current, requested) {
        (State::Finished(result), _) => return Ok(Step::Halt(result)),
        (waiting, Ok([effect])) => (waiting, effect),
        (_, Err(_unexpected)) => return Ok(Step::Halt(Err(Unapplied::BootRecordingStopped))),
      };
      let report = match effect {
        Effect::Remember(generation) => Report::Remembered(save(&generation)),
        Effect::Select(selection) => Report::Selected(choose(selection)),
      };
      let Ok(next) = BootRecord::transition(state, report);

      Ok(Step::Again((next, save, choose)))
    },
  );

  ended.map_err(|_endless| Unapplied::BootRecordingStopped)?
}

fn select(one_shot: OneShot, effects: &mut Queue<Effect>) -> Result<State, Never> {
  let selection = match one_shot {
    OneShot::Leave => return Ok(State::Finished(Ok(()))),
    OneShot::Clear => Selection::Clear,
    OneShot::Snapshot(number) => Selection::Snapshot(number),
  };
  let Ok(()) = effects.offer(Effect::Select(selection));

  Ok(State::Selecting)
}

pub fn decide(event: Event, kept: &[Generation]) -> Result<Decided, Never> {
  match event {
    Event::Started => started(kept),
    Event::Complete => completed(kept),
    Event::Failed => failed(kept),
  }
}

const NOTHING: Decided = Decided {
  generation: None,
  one_shot: OneShot::Leave,
};

fn way_back(kept: &[Generation]) -> Result<Option<SnapshotNumber>, Never> {
  let mut newest_first: Vec<&Generation> = kept.iter().collect();

  newest_first.sort_by_key(|one| std::cmp::Reverse(one.number));

  Ok(
    newest_first
      .into_iter()
      .take_while(|one| one.boot == Boot::Pending)
      .flat_map(|one| one.before)
      .last(),
  )
}

fn armed(kept: &[Generation], tries: u32) -> Result<OneShot, Never> {
  let Ok(back) = way_back(kept);

  Ok(match (tries.cmp(&TRIES), back) {
    (Ordering::Less, Some(_) | None) => OneShot::Leave,
    (Ordering::Equal | Ordering::Greater, Some(number)) => OneShot::Snapshot(number),
    (Ordering::Equal | Ordering::Greater, None) => OneShot::Leave,
  })
}

pub fn started(kept: &[Generation]) -> Result<Decided, Never> {
  let Ok(newest) = generations::newest(kept);
  let newest_3 = match newest {
    Some(newest_2) => newest_2,
    None => return Ok(NOTHING),
  };

  match newest_3.boot {
    Boot::Good => Ok(NOTHING),
    Boot::Pending => {
      let tries = newest_3.tries.within_limits_add(1);
      let Ok(one_shot) = armed(kept, tries);

      Ok(Decided {
        generation: Some(Generation {
          tries,
          ..newest_3.clone()
        }),
        one_shot,
      })
    }
  }
}

pub fn completed(kept: &[Generation]) -> Result<Decided, Never> {
  let Ok(newest) = generations::newest(kept);
  let newest_3 = match newest {
    Some(newest_2) => newest_2,
    None => return Ok(NOTHING),
  };

  match newest_3.boot {
    Boot::Good => Ok(NOTHING),
    Boot::Pending => {
      let Ok(rollback) = armed(kept, newest_3.tries);
      completed_for_pending(newest_3, rollback)
    }
  }
}

fn completed_for_pending(newest_3: &Generation, rollback: OneShot) -> Result<Decided, Never> {
  let one_shot = match rollback {
    OneShot::Snapshot(_) => OneShot::Clear,
    OneShot::Clear | OneShot::Leave => OneShot::Leave,
  };

  Ok(Decided {
    generation: Some(Generation {
      boot: Boot::Good,
      ..newest_3.clone()
    }),
    one_shot,
  })
}

pub fn failed(kept: &[Generation]) -> Result<Decided, Never> {
  let Ok(newest) = generations::newest(kept);
  let newest_3 = match newest {
    Some(newest_2) => newest_2,
    None => return Ok(NOTHING),
  };
  let pending = Generation {
    boot: Boot::Pending,
    ..newest_3.clone()
  };
  let taken_back: Vec<Generation> = kept
    .iter()
    .map(
      |one| match GenerationMatch::from(one.number == newest_3.number) {
        GenerationMatch::Same => pending.clone(),
        GenerationMatch::Different => one.clone(),
      },
    )
    .collect();
  let Ok(one_shot) = armed(&taken_back, newest_3.tries);

  Ok(Decided {
    generation: Some(pending),
    one_shot,
  })
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use std::path::Path;

  use console_operating_system::program_lifetime::LocalSignals;
  use console_program_lifetime::Insistence;

  use super::*;
  use crate::generations::State;

  struct Tries(u32);

  const CLEARED: &[u8] = b"";
  const ARMED: &[u8] = b"snapshot-12";

  fn applied(
    number: u32,
    before: Option<u32>,
    Tries(tries): Tries,
    boot: Boot,
  ) -> Result<Generation, Never> {
    Ok(Generation {
      number,
      commit: format!("c{number}"),
      state: State::Finished,
      before: before.map(SnapshotNumber),
      tries,
      boot,
    })
  }

  #[test]
  fn the_rollback_entry_waits_for_the_generation_write() {
    let Ok(generation) = applied(1, Some(12), Tries(2), Boot::Pending);
    let input = Recording {
      event: Event::Started,
      kept: vec![generation],
    };

    let Ok(remembering) = BootRecord::initial_transition(&input, None);
    assert!(
      matches!(remembering.effects.as_slice(), [Effect::Remember(record)] if record.tries == TRIES)
    );
    let Ok(selecting) = BootRecord::transition(remembering.state, Report::Remembered(Ok(())));
    assert_eq!(
      selecting.effects,
      [Effect::Select(Selection::Snapshot(SnapshotNumber(12)))]
    );
    let Ok(done) = BootRecord::transition(selecting.state, Report::Selected(Ok(())));
    assert!(matches!(done.state, super::State::Finished(Ok(()))));

    let Ok(remembering_2) = BootRecord::initial_transition(&input, None);
    let failure = Unapplied::OneShotRefused("temporary disk failure".to_string());
    let Ok(failed) =
      BootRecord::transition(remembering_2.state, Report::Remembered(Err(failure)));
    assert!(failed.effects.is_empty());
    assert!(matches!(
      failed.state,
      super::State::Finished(Err(Unapplied::OneShotRefused(message))) if message == "temporary disk failure"
    ));
  }

  #[derive(Clone, Copy)]
  enum Failure {
    None,
    DiskFullBefore(u8),
    KillAfter(u8),
  }

  struct Writes {
    failure: Failure,
    completed: std::cell::Cell<u8>,
  }

  enum BootWrite {
    Full,
    SpaceAvailable,
  }

  impl From<bool> for BootWrite {
    fn from(full: bool) -> Self {
      match full {
        true => Self::Full,
        false => Self::SpaceAvailable,
      }
    }
  }

  enum BootWriteInterruption {
    Killed,
    Continued,
  }

  impl From<bool> for BootWriteInterruption {
    fn from(killed: bool) -> Self {
      match killed {
        true => Self::Killed,
        false => Self::Continued,
      }
    }
  }

  impl Writes {
    fn one(
      &self,
      at: &Path,
      write: impl FnOnce() -> Result<(), Unapplied>,
    ) -> Result<(), Unapplied> {
      let now = self.completed.get().within_limits_add(1);
      let full = matches!(self.failure, Failure::DiskFullBefore(cut) if cut == now);

      match BootWrite::from(full) {
        BootWrite::Full => {
          let fault = console_core_atomic_writes::Unwritten::Filling(
            at.to_path_buf(),
            std::io::Error::from(std::io::ErrorKind::StorageFull),
          );

          return Err(Unapplied::from(fault));
        }
        BootWrite::SpaceAvailable => {}
      }

      write()?;
      self.completed.set(now);
      let killed = matches!(self.failure, Failure::KillAfter(cut) if cut == now);

      match BootWriteInterruption::from(killed) {
        BootWriteInterruption::Killed => {
          let _sent = LocalSignals::interrupt_current(Insistence::Insist);
          Err(Unapplied::BootRecordingStopped)
        }
        BootWriteInterruption::Continued => Ok(()),
      }
    }
  }

  fn recorded_with(folder: &Path, event: Event, failure: Failure) -> Result<(), Unapplied> {
    let ledger = &folder.join("generations");
    let one_shot = &folder.join("loader-oneshot");
    let kept = generations::read(ledger)?;
    let writes = Writes {
      failure,
      completed: std::cell::Cell::new(0),
    };

    record(
      &Recording { event, kept },
      |generation| writes.one(ledger, || generations::remember(ledger, generation)),
      |selection| {
        let bytes: &[u8] = match selection {
          Selection::Clear => CLEARED,
          Selection::Snapshot(SnapshotNumber(12)) => ARMED,
          Selection::Snapshot(_) => return Err(Unapplied::BootRecordingStopped),
        };
        writes.one(one_shot, || {
          console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
            one_shot, bytes,
          ))
          .map_err(Unapplied::from)
        })
      },
    )
  }

  #[test]
  fn boot_recording_killed_writer() -> Result<(), Box<dyn std::error::Error>> {
    use console_core_places::{LocalPlaces, Locations};

    let mut places = LocalPlaces;
    let Ok(path) = places.variable("CONSOLE_BOOT_RECORDING_PATH");
    let folder = match path {
      Some(folder) => folder,
      None => return Ok(()),
    };
    let Ok(checkpoint_value) = places.variable_text("CONSOLE_BOOT_RECORDING_CUT");
    let checkpoint = checkpoint_value.ok_or("missing or invalid boot recording checkpoint")?;
    let cut = checkpoint.parse()?;
    let Ok(event_value) = places.variable_text("CONSOLE_BOOT_RECORDING_EVENT");
    let requested = event_value.ok_or("missing or invalid boot recording event")?;
    check_requested(&folder, cut, requested)
  }

  #[cfg(test)]
  fn check_requested(
    folder: &std::ffi::OsString,
    cut: u8,
    requested: std::string::String,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let event = match requested.as_str() {
      "start" => Event::Started,
      "complete" => Event::Complete,
      _ => return Err(Box::from("unknown boot recording event")),
    };
    recorded_with(Path::new(folder), event, Failure::KillAfter(cut))?;

    Err(Box::from("boot recording was not interrupted"))
  }

  #[test]
  fn rollback_and_confirmation_recover_after_each_durable_write()
  -> Result<(), Box<dyn std::error::Error>> {
    let executable = std::env::current_exe()?;

    for (event, spelling, tries, initial) in [
      (Event::Started, "start", 2, CLEARED),
      (Event::Complete, "complete", 3, ARMED),
    ] {
      for (failure, cut_after) in [
        (Failure::DiskFullBefore(1), 0),
        (Failure::DiskFullBefore(2), 1),
        (Failure::KillAfter(1), 1),
        (Failure::KillAfter(2), 2),
      ] {
        let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
          console_core_temporary_directories::private("boot-record-replay"),
        )?;
        let ledger = folder.join("generations");
        let one_shot = folder.join("loader-oneshot");
        let Ok(generation) = applied(1, Some(12), Tries(tries), Boot::Pending);
        generations::remember(&ledger, &generation)?;
        console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
          &one_shot, initial,
        ))?;

        match failure {
          Failure::DiskFullBefore(_) => {
            assert!(matches!(
              recorded_with(&folder, event, failure),
              Err(Unapplied::Wrote(console_core_atomic_writes::Unwritten::Filling(_, fault)))
                if fault.kind() == std::io::ErrorKind::StorageFull
            ));
          }
          Failure::KillAfter(cut) => {
            let status = console_program_lifetime::Effect::run(
              console_program_lifetime::wait_for_exit(),
              {
                let Ok(prepared_command) =
                  console_core_external_programs::command_for(&executable);
                prepared_command
              }
              .args([
                "--exact",
                "boots::tests::boot_recording_killed_writer",
                "--quiet",
              ])
              .env("CONSOLE_BOOT_RECORDING_PATH", &folder)
              .env("CONSOLE_BOOT_RECORDING_EVENT", spelling)
              .env("CONSOLE_BOOT_RECORDING_CUT", cut.to_string())
              .stdout(std::process::Stdio::null()),
            )?;
            let Ok(cause) = LocalSignals::interruption(status);
            assert_eq!(cause, Some(Insistence::Insist));
          }
          Failure::None => return Err(Box::from("missing injected failure")),
        }

        let interrupted = generations::read(&ledger)?;
        let pending_boot = console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::read_bytes(&one_shot),
        )?;

        let entry = match interrupted.as_slice() {
          [entry] => entry,
          _ => return Err(Box::from("expected a single interrupted generation")),
        };

        match event {
          Event::Started => {
            assert_eq!(
              pending_boot,
              match cut_after {
                0 | 1 => CLEARED,
                _ => ARMED,
              }
            );
            let Ok(expected_tries) = check_started(tries, cut_after);
            assert_eq!(entry.boot, Boot::Pending);
            assert_eq!(entry.tries, expected_tries);
          }
          Event::Complete => {
            assert_eq!(
              pending_boot,
              match cut_after {
                0 => ARMED,
                _ => CLEARED,
              }
            );
            let Ok(expected_boot) = check_complete(cut_after);
            assert_eq!(entry.boot, expected_boot);
          }
          Event::Failed => return Err(Box::from("unexpected event in boot replay")),
        }

        recorded_with(&folder, event, Failure::None)?;
        let final_ledger = generations::read(&ledger)?;
        let selected = console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::read_bytes(&one_shot),
        )?;
        let finished = match final_ledger.as_slice() {
          [completed_generation] => completed_generation,
          _ => return Err(Box::from("expected a single completed generation")),
        };

        match event {
          Event::Started => {
            assert_eq!(selected, ARMED);
            assert_eq!(finished.boot, Boot::Pending);
            assert!(finished.tries >= TRIES);
          }
          Event::Complete => {
            assert!(selected.is_empty());
            assert_eq!(finished.boot, Boot::Good);
          }
          Event::Failed => return Err(Box::from("unexpected event in boot replay")),
        }

        console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::filesystem::remove_folder_tree(folder),
        )?;
      }
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_started(tries: u32, cut_after: i32) -> core::result::Result<u32, Never> {
    Ok(match cut_after {
      0 => tries,
      _ => TRIES,
    })
  }

  #[cfg(test)]
  fn check_complete(cut_after: i32) -> core::result::Result<Boot, Never> {
    Ok(match cut_after {
      2 => Boot::Good,
      _ => Boot::Pending,
    })
  }

  fn tried(kept: &[Generation], times: u32) -> Result<(Vec<Generation>, Vec<OneShot>), Never> {
    Ok(
      (0..times).fold((kept.to_vec(), Vec::new()), |(kept_2, mut said), _| {
        let Ok(decided) = started(&kept_2);
        let kept_3: Vec<Generation> = match decided.generation {
          Some(counted) => kept_2
            .into_iter()
            .map(
              |one| match GenerationMatch::from(one.number == counted.number) {
                GenerationMatch::Same => counted.clone(),
                GenerationMatch::Different => one,
              },
            )
            .collect(),
          None => kept_2,
        };

        said.push(decided.one_shot);

        (kept_3, said)
      }),
    )
  }

  #[test]
  fn a_machine_that_never_applied_counts_nothing() {
    let Ok(decided) = started(&[]);

    assert_eq!(decided, NOTHING);
  }

  #[test]
  fn the_third_boot_that_does_not_come_up_arms_the_snapshot_before_the_apply() {
    let Ok(good) = applied(4, Some(170), Tries(1), Boot::Good);
    let Ok(fresh) = applied(5, Some(184), Tries(0), Boot::Pending);
    let Ok((_, said)) = tried(&[good, fresh], 3);

    assert_eq!(
      said,
      vec![
        OneShot::Leave,
        OneShot::Leave,
        OneShot::Snapshot(SnapshotNumber(184))
      ]
    );
  }

  #[test]
  fn a_generation_that_came_up_once_is_never_gone_back_from() {
    let Ok(good) = applied(5, Some(184), Tries(1), Boot::Good);
    let Ok((kept, said)) = tried(std::slice::from_ref(&good), 5);

    assert_eq!(said, vec![OneShot::Leave; 5]);
    assert_eq!(kept, vec![good]);
  }

  #[test]
  fn two_applies_with_no_restart_between_go_back_past_both() {
    let Ok(good) = applied(4, Some(170), Tries(1), Boot::Good);
    let Ok(first) = applied(5, Some(184), Tries(0), Boot::Pending);
    let Ok(second) = applied(6, Some(185), Tries(0), Boot::Pending);
    let Ok((_, said)) = tried(&[good, first, second], 3);

    assert_eq!(said.last(), Some(&OneShot::Snapshot(SnapshotNumber(184))));
  }

  #[test]
  fn a_generation_with_no_snapshot_only_counts() {
    let Ok(fresh) = applied(5, None, Tries(0), Boot::Pending);
    let Ok((kept, said)) = tried(&[fresh], 4);

    assert_eq!(said, vec![OneShot::Leave; 4]);
    assert_eq!(kept.first().map(|one| one.tries), Some(4));
  }

  #[test]
  fn confirming_without_a_rollback_leaves_the_one_shot_alone() {
    let Ok(generation) = applied(5, None, Tries(TRIES), Boot::Pending);
    let Ok(decided) = completed(&[generation]);

    assert_eq!(decided.one_shot, OneShot::Leave);
    assert_eq!(decided.generation.map(|one| one.boot), Some(Boot::Good));
  }

  #[test]
  fn a_boot_that_comes_up_on_the_last_try_takes_the_way_back_back() {
    let Ok(armed) = applied(5, Some(184), Tries(3), Boot::Pending);
    let Ok(decided) = completed(&[armed]);

    assert_eq!(decided.one_shot, OneShot::Clear);
    assert_eq!(decided.generation.map(|one| one.boot), Some(Boot::Good));
  }

  #[test]
  fn a_boot_that_comes_up_early_leaves_the_one_shot_alone() {
    let Ok(fresh) = applied(5, Some(184), Tries(1), Boot::Pending);
    let Ok(decided) = completed(&[fresh]);

    assert_eq!(decided.one_shot, OneShot::Leave);
  }

  #[test]
  fn a_login_window_that_fell_on_the_last_try_arms_the_way_back_again() {
    let Ok(good) = applied(4, Some(170), Tries(1), Boot::Good);
    let Ok(said_good) = applied(5, Some(184), Tries(3), Boot::Good);
    let Ok(decided) = failed(&[good, said_good]);

    assert_eq!(decided.one_shot, OneShot::Snapshot(SnapshotNumber(184)));
    assert_eq!(decided.generation.map(|one| one.boot), Some(Boot::Pending));
  }

  #[test]
  fn a_login_window_that_fell_early_only_takes_the_word_back() {
    let Ok(said_good) = applied(5, Some(184), Tries(1), Boot::Good);
    let Ok(decided) = failed(&[said_good]);

    assert_eq!(decided.one_shot, OneShot::Leave);
    assert_eq!(decided.generation.map(|one| one.boot), Some(Boot::Pending));
  }
}
