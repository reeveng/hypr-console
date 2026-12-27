//! One decoder works while the displayed wallpaper continues. A newer request
//! replaces the queued job. The wake socket carries readiness and the playback
//! machine checks the ticket before installing decoded pixels.

use console_operating_system::{
  Effect, run_shared,
  unix_datagram::{self, DatagramPair, Datagrams, PairMode},
};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixDatagram;
use std::sync::{Arc, Mutex, MutexGuard};

use console_concurrency::{Failed, LatestValue, WorkerStopped, Workers};
use console_core_filesystem_contract::NonblockingFiles;
use console_core_never::Never;

use crate::picture::Decode;
use crate::play::{Decoded, LoadFault, Ticket};

struct Task {
  ticket: Ticket,
  input: Decode,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the display and its sole decode worker exchange completed pixels through one reply slot"
  )
)]
pub struct Decoder {
  worker: LatestValue<Task>,
  reply: Arc<Mutex<Option<Decoded>>>,
  waking: UnixDatagram,
}

impl Decoder {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "one display and one decoder own the shared handoff until the daemon exits"
    )
  )]
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<'s, 'w, S: Datagrams, W: Workers<StartError = io::Error>>(
    mut files: impl NonblockingFiles + Send + 'static,
  ) -> impl Effect<Self, io::Error, (&'s mut S, &'w mut W)> {
    move |(sockets, workers): &mut (&'s mut S, &'w mut W)| {
      let DatagramPair {
        receiver: waking,
        sender: wake,
      } = unix_datagram::pair(PairMode::Nonblocking).run(*sockets)?;
      let reply = Arc::new(Mutex::new(None));
      let publish = Arc::clone(&reply);
      let worker = LatestValue::start("wallpaper decoder".to_owned(), move |job: Task| {
        let result = job
          .input
          .prepare()
          .run(&mut files)
          .map_err(LoadFault::Decode);
        let displaced = {
          let Ok(mut held) = hold(&publish);
          held.replace(Decoded {
            ticket: job.ticket,
            result,
          })
        };
        drop(displaced);

        notify(&wake)
      })
      .run(*workers)?;

      Ok(Self {
        worker,
        reply,
        waking,
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn schedule(ticket: Ticket, input: Decode) -> impl Effect<(), LoadFault, Self> {
    move |decoder: &mut Self| {
      let Ok(()) = decoder.discard_reply();
      decoder
        .worker
        .submit(Task { ticket, input })
        .map_err(|WorkerStopped| LoadFault::WorkerStopped)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn cancel() -> impl Effect<(), Never, Self> {
    move |decoder: &mut Self| {
      let Ok(()) = decoder.worker.clear_pending();
      decoder.discard_reply()
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn close<Executor: Workers>(mut self) -> impl Effect<(), Failed, Executor> {
    move |executor: &mut Executor| {
      let Ok(()) = Self::cancel().run(&mut self);
      self.worker.drain().run(executor)
    }
  }

  fn discard_reply(&self) -> Result<(), Never> {
    let Ok(reply) = self.take_reply();
    drop(reply);

    Ok(())
  }

  pub fn descriptor(&self) -> Result<BorrowedFd<'_>, Never> {
    Ok(self.waking.as_fd())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn receive() -> impl Effect<Option<Decoded>, io::Error, Self> {
    move |decoder: &mut Self| {
      match run_shared(unix_datagram::receive(&mut [0; 1]), &decoder.waking) {
        Ok(_) => {}
        Err(fault) => match wakeup_fault(fault.kind()) {
          Ok(WakeupFault::Transient) => {}
          Ok(WakeupFault::Fatal) => return Err(fault),
        },
      }

      let Ok(decoded) = decoder.take_reply();
      Ok(decoded)
    }
  }

  fn take_reply(&self) -> Result<Option<Decoded>, Never> {
    let Ok(mut held) = hold(&self.reply);
    Ok(held.take())
  }
}

enum WakeupFault {
  Transient,
  Fatal,
}

fn wakeup_fault(kind: io::ErrorKind) -> Result<WakeupFault, Never> {
  use std::cmp::Ordering::{Equal, Greater, Less};

  Ok(
    match (
      kind.cmp(&io::ErrorKind::WouldBlock),
      kind.cmp(&io::ErrorKind::Interrupted),
    ) {
      (Equal, _) | (_, Equal) => WakeupFault::Transient,
      (Less | Greater, Less | Greater) => WakeupFault::Fatal,
    },
  )
}

fn notify(wake: &UnixDatagram) -> Result<(), Never> {
  let delivered = retried(run_shared(unix_datagram::send(&[1]), wake), wake);

  match delivered {
    Ok(()) => Ok(()),
    Err(fault) => quiet_block(fault),
  }
}

fn retried(sent: io::Result<()>, wake: &UnixDatagram) -> io::Result<()> {
  match sent {
    Err(fault) => resent(fault, wake),
    Ok(()) => Ok(()),
  }
}

fn resent(fault: io::Error, wake: &UnixDatagram) -> io::Result<()> {
  match fault.kind().cmp(&io::ErrorKind::Interrupted) {
    std::cmp::Ordering::Equal => run_shared(unix_datagram::send(&[1]), wake),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
  }
}

fn quiet_block(fault: io::Error) -> Result<(), Never> {
  match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      console_core_logging::warn!("could not wake the wallpaper display: {fault}")
    }
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the lock only covers moves of a single reply; decoding and dropping displaced pixels happen after unlocking"
  )
)]
fn hold(reply: &Mutex<Option<Decoded>>) -> Result<MutexGuard<'_, Option<Decoded>>, Never> {
  Ok(match reply.lock() {
    Ok(held) => held,
    Err(poisoned) => poisoned.into_inner(),
  })
}
