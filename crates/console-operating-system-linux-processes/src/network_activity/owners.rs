//! Scan descriptors once, only for this account and network namespace.
//! Commit a process's matches only after rechecking its identity.

use super::{
  Account, Coverage, DisplayName, Equivalence, Full, Holder, Identity, Instant, LocalFiles,
  Never, Record, Schema, filesystem, io, time_left,
};
use crate::{descriptor_target, socket_inode};
use console_core_number_conversion::index;
use console_operating_system_atomic_writes::read_bounded_text;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const PROCESSES: u32 = 4096;
const DESCRIPTORS: u32 = 32768;
const STAT_BYTES: u32 = 4096;

fn identity(root: &Path) -> io::Result<Holder> {
  let stat = LocalFiles::run(read_bounded_text(&root.join("stat"), STAT_BYTES))?;
  parse_identity(&stat)
}

#[doc = "Field 2 (comm) can itself contain parentheses and whitespace."]
fn parse_identity(line: &str) -> io::Result<Holder> {
  let (number, rest) = line.split_once(" (").ok_or(io::ErrorKind::InvalidData)?;
  let (name, fields) = rest.rsplit_once(')').ok_or(io::ErrorKind::InvalidData)?;
  let stamp = fields
    .split_ascii_whitespace()
    .nth(19)
    .ok_or(io::ErrorKind::InvalidData)?;
  let pid = number.parse().map_err(|_| io::ErrorKind::InvalidData)?;
  let started = stamp.parse().map_err(|_| io::ErrorKind::InvalidData)?;

  Ok(Holder {
    pid,
    started,
    name: DisplayName::from(name),
  })
}

fn observed_inode(entry: io::Result<filesystem::DirectoryEntry>) -> io::Result<Option<u32>> {
  let target = descriptor_target(entry, &mut LocalFiles)?;
  let name = match target.to_str() {
    Some(name) => name,
    None => return Ok(None),
  };
  let inode = socket_inode(name)?;

  inode
    .map(u32::try_from)
    .transpose()
    .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
}

struct Scan<'a> {
  account: Account,
  deadline: Instant,
  remaining: std::ops::Range<u32>,
  sockets: &'a BTreeMap<u32, u32>,
  records: &'a mut [Record],
  coverage: Coverage,
}

impl Scan<'_> {
  fn process(&mut self, root: &Path) -> io::Result<()> {
    let metadata = LocalFiles::run(filesystem::metadata(root))?;

    let Ok(user) = Identity::SCHEMA.equivalent(&metadata.uid(), &self.account.uid);

    match user {
      Equivalence::Different => return Ok(()),
      Equivalence::Equal => {}
    }

    let before = identity(root)?;
    let owner = Account::at(root)?;

    let Ok(account) = Identity::SCHEMA.equivalent(&owner, &self.account);

    match account {
      Equivalence::Different => return Err(io::Error::from(io::ErrorKind::PermissionDenied)),
      Equivalence::Equal => {}
    }

    let matched = self.descriptors(root)?;

    match matched.len() {
      0 => Ok(()),
      1.. => self.recheck(root, before, matched),
    }
  }

  fn descriptors(&mut self, root: &Path) -> io::Result<BTreeSet<u32>> {
    let mut matched = BTreeSet::new();
    let entries = LocalFiles::run(filesystem::read_directory(root.join("fd")))?;

    for entry in entries {
      time_left(self.deadline)?;
      let left = self.remaining.next();

      match left {
        Some(_slot) => {}
        None => {
          self.coverage = Coverage::Partial;
          break;
        }
      }

      let result = observed_inode(entry);

      match result {
        Ok(Some(inode)) => matched.extend(self.sockets.get(&inode).copied()),
        Ok(None) => {}
        Err(_closed_or_denied) => self.coverage = Coverage::Partial,
      }
    }

    Ok(matched)
  }

  fn recheck(&mut self, root: &Path, before: Holder, matched: BTreeSet<u32>) -> io::Result<()> {
    let after = identity(root)?;
    let account = Account::at(root)?;
    let Ok(()) = self.commit(before, after, account, matched);
    Ok(())
  }

  fn commit(
    &mut self,
    before: Holder,
    after: Holder,
    account: Account,
    matched: BTreeSet<u32>,
  ) -> Result<(), Never> {
    let Ok(identity) = Identity::SCHEMA.equivalent(&(&before, account), &(&after, self.account));

    match identity {
      Equivalence::Equal => {}
      Equivalence::Different => {
        self.coverage = Coverage::Partial;
        return Ok(());
      }
    }

    for position in matched {
      let Ok(slot) = index(position);
      let record = self.records.get_mut(slot);
      let socket = match record {
        Some(Record::Socket(socket)) => socket,
        Some(Record::Link(_)) | None => {
          self.coverage = Coverage::Partial;
          continue;
        }
      };
      let added = socket.holders.push(Holder {
        name: before.name.clone(),
        ..before
      });

      match added {
        Ok(_) => {}
        Err(Full) => self.coverage = Coverage::Partial,
      }
    }

    Ok(())
  }

  fn visit(&mut self, entry: filesystem::DirectoryEntry) -> io::Result<()> {
    let name = entry.file_name();

    for byte in name.as_encoded_bytes() {
      match byte {
        b'0'..=b'9' => {}
        _ => return Ok(()),
      }
    }

    self.process(&entry.path())
  }

  fn collect(&mut self) -> io::Result<Coverage> {
    let entries = LocalFiles::run(filesystem::read_directory("/proc"))?;
    let mut budget = 0..PROCESSES;

    for entry in entries {
      let remaining = budget.next();
      let time = time_left(self.deadline);

      match (remaining, self.remaining.len(), time) {
        (Some(_), 1.., Ok(_)) => {}
        (None, _, _) | (_, 0, _) => return Ok(Coverage::Partial),
        (Some(_), 1.., Err(_expired)) => return Ok(Coverage::Partial),
      }

      let observed = match entry {
        Ok(item) => self.visit(item),
        Err(fault) => Err(fault),
      };

      match observed {
        Ok(()) => {}
        Err(_missing_or_unreadable) => self.coverage = Coverage::Partial,
      }
    }

    Ok(self.coverage)
  }
}

pub(super) fn attach(
  account: Account,
  deadline: Instant,
  sockets: &BTreeMap<u32, u32>,
  records: &mut [Record],
) -> Result<Coverage, Never> {
  match sockets.len() {
    0 => return Ok(Coverage::Observed),
    1.. => {}
  }

  let mut scan = Scan {
    account,
    deadline,
    sockets,
    records,
    remaining: 0..DESCRIPTORS,
    coverage: Coverage::Observed,
  };
  let result = scan.collect();

  Ok(match result {
    Ok(coverage) => coverage,
    Err(_no_procfs) => Coverage::Unavailable,
  })
}

#[cfg(test)]
mod tests {
  use super::super::{Holders, Socket, SocketUse, SystemMonotonicClock};
  use super::*;

  #[test]
  fn non_sockets_are_absent_but_malformed_socket_ids_are_errors() -> io::Result<()> {
    let other = socket_inode("pipe:[42]")?;
    let socket = socket_inode("socket:[42]")?;
    assert_eq!(other, None);
    assert_eq!(socket, Some(42));

    for name in [
      "socket:[NaN]",
      "socket:[42",
      "socket:[18446744073709551616]",
    ] {
      match socket_inode(name) {
        Err(fault) => assert_eq!(fault.kind(), io::ErrorKind::InvalidData),
        Ok(_) => return Err(io::Error::from(io::ErrorKind::InvalidData)),
      }
    }

    Ok(())
  }

  #[test]
  fn shared_holders_survive_but_reused_pids_and_foreign_namespaces_do_not() -> io::Result<()> {
    let account = Account {
      uid: 1000,
      namespace: 1,
    };
    let mut records = [Record::Socket(Socket {
      id: 8,
      local: std::net::SocketAddr::from(([127, 0, 0, 1], 7000)),
      usage: SocketUse::TcpListener,
      holders: Holders::default(),
      tcp: None,
    })];
    let Ok(deadline) = SystemMonotonicClock::observe();
    let mut scan = Scan {
      account,
      deadline,
      remaining: 0..DESCRIPTORS,
      sockets: &BTreeMap::new(),
      records: &mut records,
      coverage: Coverage::Observed,
    };
    let holder = |pid, started| Holder {
      pid,
      started,
      name: DisplayName::from("worker"),
    };
    let matches = || BTreeSet::from([0, 0]);
    let Ok(()) = scan.commit(holder(1, 5), holder(1, 6), account, matches());
    let Ok(()) = scan.commit(
      holder(2, 5),
      holder(2, 5),
      Account {
        namespace: 2,
        ..account
      },
      matches(),
    );

    for pid in [3, 4] {
      let Ok(()) = scan.commit(holder(pid, 5), holder(pid, 5), account, matches());
    }

    assert_eq!(scan.coverage, Coverage::Partial);

    let [record] = records;
    let socket = match record {
      Record::Socket(socket) => socket,
      Record::Link(_) => return Err(io::Error::from(io::ErrorKind::InvalidData)),
    };
    assert_eq!(&*socket.holders, &[holder(3, 5), holder(4, 5)]);
    Ok(())
  }
}
