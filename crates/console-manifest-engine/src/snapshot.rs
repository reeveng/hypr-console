//! What the machine was before an apply, kept where someone can get back to it.
//!
//! An apply rewrites this machine: packages, every program in `[build]`, sixty
//! files across /etc and a home directory, and a dozen units restarted. It is
//! the one thing here that can leave a handheld unable to come up, and the
//! person holding it has no keyboard, no terminal and no idea what the word
//! manifest means. The `deploy.md` note in Orbit has the argument for why an
//! apply is not a transaction yet; this is the cheap half of it, which is not a
//! rollback and does not pretend to be one. It is only *there is a previous*.
//!
//! It is nearly free because the machine was already doing it. The root
//! filesystem is btrfs with the `@` layout, snapper has a configuration for `/`
//! and one for `/home`, `snap-pac` already brackets every pacman transaction,
//! and `limine-snapper-sync` writes a boot entry for each root snapshot. So a
//! snapshot before an apply costs a subvolume the kernel makes in a moment, and
//! what it buys is an entry in the boot menu of a machine that will not come
//! up. Nothing here writes a boot entry, walks a generation or counts a failed
//! boot: those are the rest of that entry and they are not this.
//!
//! Two configurations and not one. The apply writes `/etc` and
//! `/usr/local/bin`, which are the root subvolume, and it writes files under
//! the person's home, which is a subvolume of its own with a snapper
//! configuration of its own. A snapshot of `/` alone would put back a machine
//! whose home is still holding what the apply left, which is exactly the
//! half-and-half state the whole entry is about.
//!
//! **A machine that cannot hold one says so and the apply goes on.** This is
//! read on machines this desktop was not written for, and refusing to install
//! on a filesystem that cannot snapshot would be trading the whole desktop for
//! a safety net. What it must not do is be quiet about it: an apply that
//! printed nothing would leave someone believing there is a previous when
//! there is not, and a rollback no one can take is worse than one no one was
//! promised.
//!
//! **An apply refuses to run on a snapshot.** Limine boots one as the root
//! filesystem, so whatever an apply wrote there would be written into the way
//! back rather than the machine, and the next boot of the ordinary entry would
//! not have it. `/proc/self/mountinfo` says which subvolume `/` is, and one
//! under `/.snapshots/` is a snapshot whatever its number.

use std::io;
use std::num::NonZeroU32;
use std::path::PathBuf;

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_device_external_programs::Program;
use console_core_never::Never;

use crate::generations::SnapshotNumber;
use crate::machine::{self, Ran};

const ROOT: &str = "root";

pub const KEPT: [&str; 2] = [ROOT, "home"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Snapshot {
  Made {
    configuration: String,
    number: String,
  },
  Not {
    configuration: String,
    why: String,
  },
}

impl Snapshot {
  pub fn describe(&self) -> Result<String, Never> {
    Ok(match self {
      Snapshot::Made {
        configuration,
        number,
      } => format!("{configuration} #{number}"),
      Snapshot::Not { configuration, why } => format!("{configuration}: {why}"),
    })
  }
}

pub fn before(what: &str) -> Result<Vec<Snapshot>, Never> {
  Ok(
    KEPT
      .into_iter()
      .map(|configuration| {
        let Ok(made) = create(configuration, &["--type", "pre"], Description(what));

        made
      })
      .collect(),
  )
}

pub fn after(before: &[Snapshot], what: &str) -> Result<Vec<Snapshot>, Never> {
  Ok(
    before
      .iter()
      .flat_map(|held| match held {
        Snapshot::Made {
          configuration,
          number,
        } => {
          let Ok(made) = create(
            configuration,
            &["--type", "post", "--pre-number", number],
            Description(what),
          );

          Some(made)
        }
        Snapshot::Not { .. } => None,
      })
      .collect(),
  )
}

pub fn root(taken: &[Snapshot]) -> Result<Option<SnapshotNumber>, Never> {
  Ok(taken.iter().find_map(|held| match held {
    Snapshot::Made {
      configuration,
      number,
    } => match configuration.as_str() {
      ROOT => number.parse::<u32>().map_or_else(
        |_not_a_number| None,
        |number_2| Some(SnapshotNumber(number_2)),
      ),
      _ => None,
    },
    Snapshot::Not { .. } => None,
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Description<'a>(&'a str);

fn create(configuration: &str, kind: &[&str], what: Description<'_>) -> Result<Snapshot, Never> {
  let Ok(snapper) = Program::Snapper.name();

  let arguments: Vec<&str> = [snapper, "--config", configuration, "create"]
    .into_iter()
    .chain(kind.iter().copied())
    .chain([
      "--cleanup-algorithm",
      "number",
      "--print-number",
      "--description",
      what.0,
    ])
    .collect();

  let Ok(answered) = machine::LocalCommands::run(machine::run_captured(&arguments));

  match answered.ran {
    Ran::Fine => {}
    Ran::Badly => {
      let Ok(why) = why(&answered.said);

      return Ok(Snapshot::Not {
        configuration: configuration.to_string(),
        why,
      });
    }
  }

  Ok(match answered.out.trim().as_bytes() {
    [] => Snapshot::Not {
      configuration: configuration.to_string(),
      why: "snapper took it and would not say which one".to_string(),
    },
    [_, ..] => Snapshot::Made {
      configuration: configuration.to_string(),
      number: answered.out.trim().to_string(),
    },
  })
}

pub const MOUNTS: &str = "/proc/self/mountinfo";

pub fn mount_table_path() -> io::Result<PathBuf> {
  let process = LocalFiles::run(filesystem::read_link("/proc/self"))?;
  let number = process.to_str().ok_or(io::ErrorKind::InvalidData)?;
  let pid = number
    .parse::<NonZeroU32>()
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))?;

  Ok(PathBuf::from(format!("/proc/{pid}/mountinfo")))
}

const SNAPSHOTS: &str = "/.snapshots/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Running {
  Ordinary,
  Snapshot(SnapshotNumber),
}

fn parts(source: &[u8], delimiter: u8) -> Result<impl Iterator<Item = &[u8]>, Never> {
  use console_core_arithmetic::WithinLimitsAdd;
  use std::cmp::Ordering;

  Ok(
    source
      .iter()
      .enumerate()
      .flat_map(move |(position, byte)| match byte.cmp(&delimiter) {
        Ordering::Equal => Some(position),
        Ordering::Less | Ordering::Greater => None,
      })
      .chain(std::iter::once(source.len()))
      .scan(0, move |start, end| {
        let part = source.get(*start..end);
        *start = end.within_limits_add(1);

        part
      }),
  )
}

#[must_use]
pub fn root_in(mounts: &[u8]) -> Result<Option<&[u8]>, Never> {
  let Ok(lines) = parts(mounts, b'\n');
  let mut root = None;

  for line in lines {
    let record = match line.strip_suffix(b"\r") {
      Some(record) => record,
      None => line,
    };
    let Ok(mut fields) = parts(record, b' ');

    match (fields.nth(3), fields.next()) {
      (Some(held), Some(b"/")) => root = Some(held),
      (Some(_), Some(_) | None) | (None, _) => {}
    }
  }

  Ok(root)
}

pub fn running(mounts: &str) -> Result<Running, Never> {
  let Ok(root) = root_in(mounts.as_bytes());
  let number = root
    .and_then(|held| match std::str::from_utf8(held) {
      Ok(text) => Some(text),
      Err(_not_utf8) => None,
    })
    .and_then(|held| held.split_once(SNAPSHOTS))
    .and_then(|(_, under)| under.split('/').next());

  Ok(match number.map(str::parse::<u32>) {
    Some(Ok(number_2)) => Running::Snapshot(SnapshotNumber(number_2)),
    Some(Err(_not_a_number)) => Running::Ordinary,
    None => Running::Ordinary,
  })
}

fn why(said: &str) -> Result<String, Never> {
  Ok(match said.trim_start().lines().next() {
    Some(first) => first.trim().to_string(),
    None => "snapper would not, and would not say why".to_string(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  const ORDINARY: &str = "\
22 1 0:23 / /proc rw,nosuid,nodev,noexec,relatime shared:13 - proc proc rw
26 1 0:28 /@ / rw,noatime shared:1 - btrfs /dev/nvme0n1p2 rw,subvol=/@
27 26 0:28 /@home /home rw,noatime shared:2 - btrfs /dev/nvme0n1p2 rw,subvol=/@home
";

  #[test]
  fn the_ordinary_root_is_not_a_snapshot() {
    let Ok(said) = running(ORDINARY);

    assert_eq!(said, Running::Ordinary);
  }

  #[test]
  fn a_root_booted_from_a_snapshot_is_named_by_its_number() {
    let mounts = ORDINARY.replace("/@ / rw", "/@/.snapshots/184/snapshot / ro");
    let Ok(said) = running(&mounts);

    assert_eq!(said, Running::Snapshot(SnapshotNumber(184)));
  }

  #[test]
  fn an_unrelated_non_utf8_path_does_not_hide_the_root_mount() {
    let mounts =
      b"22 1 0:23 / /proc/\xff rw - proc proc rw\n26 1 0:28 /@ / rw - btrfs /dev/disk rw\n";
    let Ok(root) = root_in(mounts);

    assert_eq!(root, Some(b"/@".as_slice()));
  }

  #[test]
  fn the_last_root_wins_even_with_non_utf8_bytes_and_crlf() {
    let mounts = b"22 1 0:23 /old / rw\n26 1 0:28 /\xff / rw\r\n27 1 0:23 /last /elsewhere rw";

    assert_eq!(root_in(mounts), Ok(Some(b"/\xff".as_slice())));
    assert_eq!(
      root_in(b"26 1 0:28 /last /\r"),
      Ok(Some(b"/last".as_slice()))
    );
    assert_eq!(root_in(b"26 1 0:28 /last  / rw"), Ok(None));
  }

  #[test]
  fn a_snapshot_mounted_somewhere_other_than_the_root_is_not_the_one_running() {
    let mounts = format!(
      "{ORDINARY}30 26 0:28 /@/.snapshots/6/snapshot /mnt ro - btrfs /dev/nvme0n1p2 ro\n"
    );
    let Ok(said) = running(&mounts);

    assert_eq!(said, Running::Ordinary);
  }

  #[test]
  fn a_machine_with_no_subvolumes_is_ordinary() {
    let Ok(said) = running("21 0 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n");

    assert_eq!(said, Running::Ordinary);
  }

  #[test]
  fn a_configuration_that_was_taken_is_named_by_its_number() {
    let held = Snapshot::Made {
      configuration: "root".to_string(),
      number: "412".to_string(),
    };
    let Ok(said) = held.describe();

    assert_eq!(said, "root #412");
  }

  #[test]
  fn the_generation_keeps_the_root_snapshot_and_not_the_home_one() {
    let taken = vec![
      Snapshot::Made {
        configuration: "home".to_string(),
        number: "90".to_string(),
      },
      Snapshot::Made {
        configuration: "root".to_string(),
        number: "184".to_string(),
      },
    ];
    let Ok(root) = root(&taken);

    assert_eq!(root, Some(SnapshotNumber(184)));
  }

  #[test]
  fn a_root_that_could_not_be_taken_leaves_nothing_to_go_back_to() {
    let taken = vec![Snapshot::Not {
      configuration: "root".to_string(),
      why: "Unknown config.".to_string(),
    }];
    let Ok(root) = root(&taken);

    assert_eq!(root, None);
  }

  #[test]
  fn a_configuration_that_was_not_taken_carries_the_reason() {
    let held = Snapshot::Not {
      configuration: "home".to_string(),
      why: "Unknown config.".to_string(),
    };
    let Ok(said) = held.describe();

    assert_eq!(said, "home: Unknown config.");
  }

  #[test]
  fn the_end_is_only_asked_of_the_configurations_that_had_a_beginning() {
    let before = vec![
      Snapshot::Not {
        configuration: "root".to_string(),
        why: "Unknown config.".to_string(),
      },
      Snapshot::Not {
        configuration: "home".to_string(),
        why: "Unknown config.".to_string(),
      },
    ];

    let Ok(after) = after(&before, "console apply");

    assert!(after.is_empty());
  }

  #[test]
  fn the_reason_is_the_first_line_and_not_the_usage_under_it() {
    let said = "Unknown config.\n\nUsage:\n  snapper create\n";
    let Ok(why) = why(said);

    assert_eq!(why, "Unknown config.");
  }

  #[test]
  fn a_program_that_said_nothing_at_all_still_gives_a_reason() {
    let Ok(why) = why("   \n \n");

    assert_eq!(why, "snapper would not, and would not say why");
  }
}
