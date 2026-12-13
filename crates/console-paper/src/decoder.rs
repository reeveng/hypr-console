//! One decoder works while the displayed wallpaper continues. A newer request
//! replaces the queued job. The wake socket carries readiness and the playback
//! machine checks the ticket before installing decoded pixels.

use console_operating_system_linux::{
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

struct Job {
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
  worker: LatestValue<Job>,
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
  pub fn start(
    sockets: &mut impl Datagrams,
    workers: &mut impl Workers<StartError = io::Error>,
    mut files: impl NonblockingFiles + Send + 'static,
  ) -> io::Result<Self> {
    let DatagramPair {
      receiver: waking,
      sender: wake,
    } = unix_datagram::pair(PairMode::Nonblocking).run(sockets)?;
    let reply = Arc::new(Mutex::new(None));
    let publish = Arc::clone(&reply);
    #[cfg_attr(
      dylint_lib = "explicit047_no_captured_permission",
      expect(
        explicit047_no_captured_permission,
        reason = "the decoder worker owns the supplied file provider across successive jobs"
      )
    )]
    let worker = LatestValue::start("wallpaper decoder".to_owned(), move |job: Job| {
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
    .run(workers)?;

    Ok(Self {
      worker,
      reply,
      waking,
    })
  }

  pub fn schedule(&mut self, ticket: Ticket, input: Decode) -> Result<(), LoadFault> {
    let Ok(()) = self.discard_reply();
    self
      .worker
      .submit(Job { ticket, input })
      .map_err(|WorkerStopped| LoadFault::WorkerStopped)
  }

  pub fn cancel(&mut self) -> Result<(), Never> {
    let Ok(()) = self.worker.clear_pending();
    self.discard_reply()
  }

  pub fn close(mut self) -> Result<(), Failed> {
    let Ok(()) = self.cancel();

    self.worker.close()
  }

  fn discard_reply(&self) -> Result<(), Never> {
    let Ok(reply) = self.take_reply();
    drop(reply);

    Ok(())
  }

  pub fn descriptor(&self) -> Result<BorrowedFd<'_>, Never> {
    Ok(self.waking.as_fd())
  }

  pub fn receive(&self) -> io::Result<Option<Decoded>> {
    match run_shared(unix_datagram::receive(&mut [0; 1]), &self.waking) {
      Ok(_) => {}
      Err(fault) => match wakeup_fault(fault.kind()) {
        Ok(WakeupFault::Transient) => {}
        Ok(WakeupFault::Fatal) => return Err(fault),
      },
    }

    let Ok(decoded) = self.take_reply();
    Ok(decoded)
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
  let sent = run_shared(unix_datagram::send(&[1]), wake);
  let delivered = match sent {
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::Interrupted) {
      std::cmp::Ordering::Equal => run_shared(unix_datagram::send(&[1]), wake),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
    Ok(()) => Ok(()),
  };

  match delivered {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        console_core_logging::warn!("could not wake the wallpaper display: {fault}")
      }
    },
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
