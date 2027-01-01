//! Which apply this machine is running, and whether it reached the end.
//!
//! An apply rewrites packages, every program in `[build]`, the files and the
//! units, and until now it had no identity: one that stopped in the middle left
//! a machine that is neither what it was nor what it was asked to be, and
//! nothing on the device could say which. `snapshot` is the half that keeps a
//! previous; this is the half that names what is running. An apply becomes a
//! generation, numbered, recorded with the commit it came from, and an apply
//! that died partway is a generation that never finished rather than a machine
//! in an unnamed state.
//!
//! This is what the immutable systems buy with a read-only root, and it is the
//! part of it worth having: not that the machine cannot be written to, but that
//! what it is can be said out loud and put back. `desktop.conf` and the
//! migrations already describe the machine; what was missing was the
//! numbering.
//!
//! One file per generation, named for its number, holding the commit and a
//! word for how far it got -- the same shape and the same argument as
//! `console_manifest_migrations::done`, and under `/var/lib` for the same
//! reason: what an apply writes is `/etc` and `/usr/local/bin`, and the machine
//! is what has run it, not a person. It is one file rather than a list because
//! a list is a thing to rewrite, and the only rewrite here is the one that ends
//! a generation, which goes through the crate that writes a file whole or not
//! at all.
//!
//! A word this cannot read is read as an apply that did not finish. The two
//! wrong answers are not the same size: a generation wrongly called finished is
//! a machine nobody looks at again, and one wrongly called unfinished costs an
//! apply somebody was going to run anyway.
//!
//! A generation that finished is not yet one that came up. The line also keeps
//! the root snapshot taken before the apply, how many boots have tried it, and
//! whether one of them came up, which is what `boots` decides with. A line
//! written before any of that was kept reads as no snapshot, no tries and not
//! yet good, which is the same answer a machine that has not rebooted since
//! gives.

use console_operating_system_atomic_writes::LocalFiles;
use std::path::Path;

use console_core_never::Never;

use crate::unapplied::Unapplied;

pub const KEPT: &str = "/var/lib/console/generations";

const FINISHED: &str = "finished";
const STARTED: &str = "started";
const GOOD: &str = "good";
const PENDING: &str = "pending";
const NONE: &str = "-";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
  Started,
  Finished,
}

impl State {
  fn word(self) -> Result<&'static str, Never> {
    Ok(match self {
      State::Started => STARTED,
      State::Finished => FINISHED,
    })
  }

  fn read(said: &str) -> Result<State, Never> {
    Ok(match said.trim() {
      FINISHED => State::Finished,
      _ => State::Started,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boot {
  Pending,
  Good,
}

impl Boot {
  fn word(self) -> Result<&'static str, Never> {
    Ok(match self {
      Boot::Pending => PENDING,
      Boot::Good => GOOD,
    })
  }

  fn read(said: &str) -> Result<Boot, Never> {
    Ok(match said.trim() {
      GOOD => Boot::Good,
      _ => Boot::Pending,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SnapshotNumber(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Commit<'a>(pub &'a str);

const UNSAID: &str = "unknown";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generation {
  pub number: u32,
  pub commit: String,
  pub state: State,
  pub before: Option<SnapshotNumber>,
  pub tries: u32,
  pub boot: Boot,
}

impl Generation {
  pub fn serialize(&self) -> Result<String, Never> {
    let Ok(word) = self.state.word();
    let Ok(boot) = self.boot.word();
    let before = match self.before {
      Some(SnapshotNumber(number)) => number.to_string(),
      None => NONE.to_string(),
    };

    Ok(format!(
      "{} {word} {before} {} {boot}\n",
      self.commit, self.tries
    ))
  }

  pub fn label(&self) -> Result<String, Never> {
    Ok(format!("{} ({})", self.number, self.commit))
  }

  pub fn finished(&self) -> Result<Generation, Never> {
    Ok(Generation {
      state: State::Finished,
      ..self.clone()
    })
  }
}

pub fn newest(kept: &[Generation]) -> Result<Option<&Generation>, Never> {
  Ok(kept.iter().max_by_key(|one| one.number))
}

pub fn next(
  kept: &[Generation],
  commit: Commit<'_>,
  before: Option<SnapshotNumber>,
) -> Result<Generation, Unapplied> {
  let highest = match kept.iter().map(|one| one.number).max() {
    Some(highest) => highest,
    None => 0,
  };

  let named = match commit.0.trim().as_bytes() {
    [] => UNSAID,
    [_, ..] => commit.0.trim(),
  };

  let number = highest.checked_add(1).ok_or(Unapplied::GenerationExhausted)?;

  Ok(Generation {
    number,
    commit: named.to_string(),
    state: State::Started,
    before,
    tries: 0,
    boot: Boot::Pending,
  })
}

pub fn unfinished(kept: &[Generation]) -> Result<Option<&Generation>, Never> {
  let Ok(newest) = newest(kept);
  let newest_3 = match newest {
    Some(newest_2) => newest_2,
    None => return Ok(None),
  };

  Ok(match newest_3.state {
    State::Started => Some(newest_3),
    State::Finished => None,
  })
}

fn one(number: u32, held: &str) -> Result<Generation, Never> {
  let Ok((mut words, commit)) = prepare_words(held);
  let Ok(state) = State::read(match words.next() {
    Some(word) => word,
    None => STARTED,
  });
  let before = match words.next().map(str::parse::<u32>) {
    Some(Ok(number_2)) => Some(SnapshotNumber(number_2)),
    Some(Err(_not_a_number)) => None,
    None => None,
  };
  let Ok((tries, boot)) = prepare_tries(&mut words);

  Ok(Generation {
    number,
    commit: commit.to_string(),
    state,
    before,
    tries,
    boot,
  })
}

fn prepare_words(held: &str) -> Result<(std::str::SplitWhitespace<'_>, &str), Never> {
  let said = match held.lines().next() {
    Some(said) => said,
    None => "",
  };
  let mut words = said.split_whitespace();
  let commit = match words.next() {
    Some(commit) => commit,
    None => "",
  };
  Ok((words, commit))
}

fn prepare_tries(words: &mut std::str::SplitWhitespace<'_>) -> Result<(u32, Boot), Never> {
  let tries = match words.next().map(str::parse::<u32>) {
    Some(Ok(tries)) => tries,
    Some(Err(_not_a_number)) => 0,
    None => 0,
  };
  let Ok(boot) = Boot::read(match words.next() {
    Some(word) => word,
    None => PENDING,
  });
  Ok((tries, boot))
}

pub fn read(at: &Path) -> Result<Vec<Generation>, Unapplied> {
  let entries = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(at),
  ) {
    Ok(entries) => entries,
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => return Ok(Vec::new()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(Unapplied::Read(at.to_path_buf(), fault));
      }
    },
  };

  let mut kept: Vec<Generation> = Vec::new();

  for entry in entries.flatten() {
    let name = entry.file_name();
    let text = match name.to_str() {
      Some(text) => text,
      None => continue,
    };
    let number = match text.parse::<u32>() {
      Ok(number) => number,
      Err(_not_a_generation) => continue,
    };
    let Ok(held) = LocalFiles::run(console_operating_system_atomic_writes::read(&entry.path()));

    let said = match held {
      console_operating_system_atomic_writes::Stored::Text(said) => said,
      console_operating_system_atomic_writes::Stored::Absent => continue,
      console_operating_system_atomic_writes::Stored::Failed(fault) => {
        return Err(Unapplied::Unsaid(entry.path(), fault));
      }
    };

    let Ok(generation) = one(number, &said);

    kept.push(generation);
  }

  kept.sort_by_key(|one| one.number);

  Ok(kept)
}

pub fn remember(at: &Path, generation: &Generation) -> Result<(), Unapplied> {
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(at))
    .map_err(|fault| Unapplied::Making(at.to_path_buf(), fault))?;

  let Ok(said) = generation.serialize();
  let number = generation.number.to_string();
  let filename = console_operating_system_relative_paths::RelativePath::new(Path::new(&number))
    .map_err(|fault| Unapplied::Making(at.to_path_buf(), std::io::Error::other(fault)))?;

  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &at.join(filename),
    said.as_bytes(),
  ))
  .map_err(Unapplied::Wrote)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn started(number: u32, commit: &str) -> Result<Generation, Never> {
    Ok(Generation {
      number,
      commit: commit.to_string(),
      state: State::Started,
      before: None,
      tries: 0,
      boot: Boot::Pending,
    })
  }

  #[test]
  fn a_machine_that_has_never_applied_gets_the_first_generation() {
    let next = next(&[], Commit("a1b2c3d"), None);

    let Ok(first) = started(1, "a1b2c3d");
    assert!(matches!(next, Ok(record) if record == first));
  }

  #[test]
  fn the_next_generation_is_one_past_the_highest_and_not_one_past_the_last_read() {
    let Ok(seventh) = started(7, "a1b2c3d");
    let Ok(second) = started(2, "0ff0ff0");
    let kept = vec![seventh, second];
    let next = next(&kept, Commit("beefbee"), None);

    assert!(matches!(next, Ok(record) if record.number == 8));
  }

  #[test]
  fn a_tree_that_would_not_say_which_commit_is_still_a_generation() {
    let next = next(&[], Commit("  "), None);

    assert!(matches!(next, Ok(record) if record.commit == UNSAID));
  }

  #[test]
  fn exhaustion_never_overwrites_the_latest_generation() {
    let Ok(last) = started(u32::MAX, "prior");
    assert!(matches!(
      next(&[last], Commit("new"), None),
      Err(Unapplied::GenerationExhausted)
    ));
  }

  #[test]
  fn an_apply_that_reached_the_end_leaves_nothing_unfinished() {
    let Ok(third) = started(3, "a1b2c3d");
    let Ok(done) = third.finished();
    let kept = [done];
    let Ok(unfinished) = unfinished(&kept);

    assert_eq!(unfinished, None);
  }

  #[test]
  fn an_apply_that_stopped_partway_is_the_generation_that_never_finished() {
    let Ok(third) = started(3, "a1b2c3d");
    let kept = [third.clone()];
    let Ok(unfinished) = unfinished(&kept);

    assert_eq!(unfinished, Some(&third));
  }

  #[test]
  fn an_older_generation_that_never_finished_is_not_what_is_running() {
    let Ok(fourth) = started(4, "beefbee");
    let Ok(third) = started(3, "a1b2c3d");
    let Ok(done) = fourth.finished();
    let kept = vec![third, done];
    let Ok(unfinished) = unfinished(&kept);

    assert_eq!(unfinished, None);
  }

  #[test]
  fn what_was_written_is_what_is_read_back() {
    let Ok(twelfth) = started(12, "a1b2c3d");
    let Ok(done) = twelfth.finished();
    let Ok(serialize) = done.serialize();
    let Ok(read) = one(12, &serialize);

    assert_eq!(read, done);
  }

  #[test]
  fn a_generation_that_came_up_is_read_back_with_its_snapshot_and_tries() {
    let Ok(twelfth) = started(12, "a1b2c3d");
    let Ok(done) = twelfth.finished();
    let good = Generation {
      before: Some(SnapshotNumber(184)),
      tries: 2,
      boot: Boot::Good,
      ..done
    };
    let Ok(serialize) = good.serialize();
    let Ok(read) = one(12, &serialize);

    assert_eq!(read, good);
  }

  #[test]
  fn a_line_written_before_boots_were_counted_has_no_snapshot_and_has_not_come_up() {
    let Ok(read) = one(12, "a1b2c3d finished\n");
    let Ok(twelfth) = started(12, "a1b2c3d");
    let Ok(done) = twelfth.finished();

    assert_eq!(read, done);
  }

  #[test]
  fn a_word_nothing_here_wrote_is_an_apply_that_did_not_finish() {
    let Ok(read) = one(12, "a1b2c3d confirmed\n");

    assert_eq!(Ok(read), started(12, "a1b2c3d"));
  }
}
