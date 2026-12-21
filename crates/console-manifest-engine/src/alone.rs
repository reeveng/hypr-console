//! One writer at a time.
//!
//! `apply` is the one operation that rewrites the whole machine: pacman, a
//! cargo build, sixty files, the profiles, then systemd. It can be started
//! from two places -- by hand on the device, and over ssh by
//! `console-deploy` -- and nothing has ever stopped the two from being
//! started a minute apart.
//!
//! Two of them interleaved is not two applies. One sweeps the staged copies
//! the other is about to swap in; one restarts a service against files the
//! other has half written; the `Deploy` each is holding names the other's
//! kept copies as the way back. Every guard in `laying` is written against a
//! run that stopped, and none of them is written against a second run.
//!
//! So a run that writes takes this first, and a second one is refused rather
//! than let in. Reading is never blocked: `check` and `list` change nothing,
//! and someone watching an apply from the other end of an ssh link is exactly
//! who wants to run one.
//!
//! # Why this is a socket and not a lock file
//!
//! It was `flock` on `/run/console/apply.lock`, for a good reason: the kernel
//! drops the lock when the process ends however it ended, so the power cut
//! this code already worries about leaves nothing behind to explain. That is
//! the right instinct and it was held the wrong way round. An advisory lock
//! is on the *inode*, and the second apply does not ask for the inode -- it
//! asks for the path. Remove the file, by hand or by anything that tidies
//! `/run`, and the holder goes on holding a lock on an inode with no name
//! while the next apply makes a fresh file, locks that instead, and runs.
//! `a_lock_whose_file_was_removed_still_refuses_the_next_one` is where that
//! was found, and no arrangement of `flock` closes it: there is no shared
//! inode left to contend for.
//!
//! An abstract-namespace socket has no filesystem entry at all, so there is
//! nothing to remove. The name lives in the kernel, binding it twice fails on
//! the second, and it goes when the process does -- which is every property
//! the lock file was chosen for, and the one it could not keep. It needs no
//! `unsafe`, and nothing has to be cleaned up on the way out.
//!
//! It is per network namespace, which is the one limit worth knowing: an
//! apply run inside a namespace of its own would not see one on the host.
//! Nothing here runs that way, and an apply that did would have a great deal
//! else wrong with it.
//!
//! It is also invisible to `ls`. `ss -xl | grep console-apply` is how you see
//! who holds it.

use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener};

use console_operating_system_linux::Effect;
pub use console_operating_system_linux::unix_stream::LocalSocket;
use console_operating_system_linux::unix_stream::{Listeners, bind_address};

use crate::unapplied::Unapplied;

pub const NAME: &str = "console/apply";

#[derive(Debug)]
pub struct Alone {
  _holding: UnixListener,
}

#[must_use = "this effect does nothing until it is run"]
pub fn taking<Dependency: Listeners>() -> impl Effect<Alone, Unapplied, Dependency> {
  claim(NAME)
}

#[must_use = "this effect does nothing until it is run"]
pub fn claim<Dependency: Listeners>(name: &str) -> impl Effect<Alone, Unapplied, Dependency> {
  move |sockets: &mut Dependency| {
    let who = SocketAddr::from_abstract_name(name.as_bytes())
      .map_err(|fault| Unapplied::NoKernelName(name.to_string(), fault))?;

    match bind_address(&who).run(sockets) {
      Ok(holding) => Ok(Alone { _holding: holding }),
      Err(_) => Err(Unapplied::AlreadyRunning),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_never::Never;

  type Failure = Box<dyn std::error::Error>;

  fn a_name_of_our_own(what: &str) -> Result<String, Never> {
    Ok(format!("console/test-{}-{what}", std::process::id()))
  }

  #[test]
  fn a_second_writer_is_refused() -> Result<(), Failure> {
    let Ok(name) = a_name_of_our_own("refused");
    let _first = LocalSocket::run(claim(&name))?;

    assert!(matches!(
      LocalSocket::run(claim(&name)),
      Err(Unapplied::AlreadyRunning)
    ));

    Ok(())
  }

  #[test]
  fn giving_it_back_lets_the_next_one_in() -> Result<(), Failure> {
    let Ok(name) = a_name_of_our_own("again");
    let first = LocalSocket::run(claim(&name))?;

    drop(first);

    let _again = LocalSocket::run(claim(&name))?;

    Ok(())
  }

  #[test]
  fn two_different_names_are_two_different_locks() -> Result<(), Failure> {
    let Ok(one) = a_name_of_our_own("one");
    let Ok(other) = a_name_of_our_own("other");
    let _one = LocalSocket::run(claim(&one))?;
    let _other = LocalSocket::run(claim(&other))
      .map_err(|fault| format!("an unrelated name was refused: {fault}"))?;

    Ok(())
  }

  #[test]
  fn the_refusal_says_what_is_actually_happening() -> Result<(), Failure> {
    let Ok(name) = a_name_of_our_own("said");
    let _first = LocalSocket::run(claim(&name))?;
    let said = match LocalSocket::run(claim(&name)) {
      Ok(_) => return Err(Failure::from("the second one was let in")),
      Err(said) => said,
    };

    assert!(
      said
        .to_string()
        .contains("another console apply is running"),
      "the refusal does not say another apply is running: {said:?}"
    );
    assert!(
      !said.to_string().contains("os error"),
      "the refusal hands over an errno: {said:?}"
    );

    Ok(())
  }

  #[test]
  fn the_lock_is_not_a_file_anyone_can_remove() -> Result<(), Failure> {
    let Ok(name) = a_name_of_our_own("nofile");
    let held = LocalSocket::run(claim(&name))?;
    let address = held._holding.local_addr()?;

    assert_eq!(
      address.as_abstract_name(),
      Some(name.as_bytes()),
      "an apply lock must have an abstract socket address"
    );

    assert!(
      matches!(
        LocalSocket::run(claim(&name)),
        Err(Unapplied::AlreadyRunning)
      ),
      "the name stopped excluding once nothing named it"
    );

    Ok(())
  }
}
