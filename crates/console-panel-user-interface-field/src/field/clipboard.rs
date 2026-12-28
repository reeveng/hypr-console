//! The clipboard effects issued by an editor and the worker that carries them out.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use console_concurrency::{HostWorkers, Latest, Workers};
use console_core_internal_programs::LocalInternalPrograms;
use console_core_internal_programs::{CLIPBOARD_COPY_TEXT, CLIPBOARD_READ_TEXT, InternalProgram};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_operation_slots::{InsertError, LatestOperation, ReplyStatus};
use console_core_processes::pipe::{LocalPipes, PipeService};
use console_core_state_machine::portable;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_draw_surface::{KeyPress, KeyPressKind, Keysym};
use console_operating_system::latch::{self, Latch, LocalWakeups};

const CAPACITY: u32 = 4;
const COMMAND_MODIFIERS: u32 = 1 | KeyPress::CONTROL | (1 << 3) | (1 << 6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
  Copy,
  Cut,
  Paste,
  Repeat,
  Other,
}

pub fn shortcut(press: KeyPress) -> Result<Shortcut, Never> {
  Ok(
    match (press.modifiers & COMMAND_MODIFIERS, press.key, press.kind) {
      (KeyPress::CONTROL, Keysym::c | Keysym::C, KeyPressKind::Initial) => Shortcut::Copy,
      (KeyPress::CONTROL, Keysym::x | Keysym::X, KeyPressKind::Initial) => Shortcut::Cut,
      (KeyPress::CONTROL, Keysym::v | Keysym::V, KeyPressKind::Initial) => Shortcut::Paste,
      (
        KeyPress::CONTROL,
        Keysym::c | Keysym::C | Keysym::x | Keysym::X | Keysym::v | Keysym::V,
        KeyPressKind::Repeated,
      ) => Shortcut::Repeat,
      _ => Shortcut::Other,
    },
  )
}

#[derive(Default)]
struct Pending {
  operation: LatestOperation,
}

enum Request {
  Copy(String),
  Cut(String),
  Paste,
  Cancel,
  Reply(Reply),
}

struct Reply {
  id: u64,
  change: Option<Change>,
}

enum Work {
  Write { text: String, cut: Option<u64> },
  Read(u64),
}

pub enum Change {
  Paste(String),
  Cut,
}

enum Effect {
  Clipboard(Work),
  Edit(Change),
  Rejected(InsertError),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Clipboard(_) => &[Service::Clipboard],
      Self::Edit(_) => &[],
      Self::Rejected(_) => &[Service::Console],
    })
  }
}

impl SingleEffectMachine for Pending {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Effect>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Effect>, Never> {
    let effect = match request {
      Request::Copy(text) => Some(Effect::Clipboard(Work::Write { text, cut: None })),
      Request::Cut(text) => Some(match state.operation.begin() {
        Ok(id) => Effect::Clipboard(Work::Write {
          text,
          cut: Some(id),
        }),
        Err(error) => Effect::Rejected(error),
      }),
      Request::Paste => Some(match state.operation.begin() {
        Ok(id) => Effect::Clipboard(Work::Read(id)),
        Err(error) => Effect::Rejected(error),
      }),
      Request::Cancel => {
        let Ok(()) = state.operation.cancel();
        None
      }
      Request::Reply(reply) => {
        let Ok(status) = state.operation.complete(reply.id);

        match status {
          ReplyStatus::Current => reply.change.map(Effect::Edit),
          ReplyStatus::Stale => None,
        }
      }
    };

    Ok(SingleTransition { state, effect })
  }
}

#[derive(Default)]
pub struct Clipboard {
  pending: Pending,
  worker: Option<Worker>,
}

impl Clipboard {
  pub fn descriptor(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    Ok(self.worker.as_ref().map(|worker| worker.ready.as_fd()))
  }

  pub fn copy(&mut self, text: &str) -> Result<(), Never> {
    self.submit(Request::Copy(text.to_owned()))
  }

  pub fn cut(&mut self, text: &str) -> Result<(), Never> {
    self.submit(Request::Cut(text.to_owned()))
  }

  pub fn paste(&mut self) -> Result<(), Never> {
    self.submit(Request::Paste)
  }

  pub fn cancel(&mut self) -> Result<(), Never> {
    let Ok(_effect) = self.request(Request::Cancel);
    Ok(())
  }

  pub fn receive(&mut self) -> Result<Option<Change>, Never> {
    let worker = match self.worker.as_ref() {
      Some(worker) => worker,
      None => return Ok(None),
    };
    let Ok(replies) = Self::pending_replies(worker);
    self.drain_replies(replies)
  }

  fn pending_replies(worker: &Worker) -> Result<Vec<Reply>, Never> {
    let mut notices = [0; 4];

    let heard = LocalPipes.read(worker.ready.as_fd(), &mut notices);

    match heard {
      Ok(_) => {}
      Err(fault) => match console_core_computer_concepts::Equality::from(
        fault.kind() == io::ErrorKind::WouldBlock,
      ) {
        console_core_computer_concepts::Equality::Equal => return Ok(Vec::new()),
        console_core_computer_concepts::Equality::Unequal => {
          console_core_logging::warn!("reading clipboard results: {fault}");
          return Ok(Vec::new());
        }
      },
    }

    let Ok(capacity) = index(CAPACITY);
    let replies: Vec<_> = worker.replies.try_iter().take(capacity).collect();
    Ok(replies)
  }

  fn drain_replies(&mut self, replies: Vec<Reply>) -> Result<Option<Change>, Never> {
    for reply in replies {
      let Ok(effect) = self.request(Request::Reply(reply));

      match effect {
        Some(Effect::Edit(change)) => return Ok(Some(change)),
        Some(Effect::Clipboard(_) | Effect::Rejected(_)) | None => {}
      }
    }

    Ok(None)
  }

  fn request(&mut self, request: Request) -> Result<Option<Effect>, Never> {
    Pending::apply_to(&mut self.pending, request)
  }

  fn submit(&mut self, request: Request) -> Result<(), Never> {
    enum Completion {
      Pending,
      Detached,
    }

    let Ok(effect) = self.request(request);
    let work = match effect {
      Some(Effect::Clipboard(work)) => work,
      Some(Effect::Rejected(error)) => {
        console_core_logging::warn!("starting clipboard work: {error:?}");
        return Ok(());
      }
      Some(Effect::Edit(_)) | None => return Ok(()),
    };
    let completion = match work {
      Work::Read(_) | Work::Write { cut: Some(_), .. } => Completion::Pending,
      Work::Write { cut: None, .. } => Completion::Detached,
    };
    let sent = self.send(work);

    match sent {
      Ok(()) => Ok(()),
      Err(fault) => {
        console_core_logging::warn!("queueing clipboard work: {fault}");

        match completion {
          Completion::Pending => {
            let Ok(()) = self.cancel();
          }
          Completion::Detached => {}
        }

        Ok(())
      }
    }
  }

  fn send(&mut self, work: Work) -> io::Result<()> {
    let worker = match self.worker.as_ref() {
      Some(worker) => worker,
      None => {
        let started = HostWorkers::run(Worker::start())?;
        self.worker.insert(started)
      }
    };
    worker
      .work
      .try_send(work)
      .map_err(|fault| io::Error::other(format!("{fault}")))?;
    worker
      .wake
      .schedule()
      .map_err(|_| io::Error::other("clipboard worker stopped"))
  }
}

struct Worker {
  work: SyncSender<Work>,
  replies: Receiver<Reply>,
  ready: OwnedFd,
  wake: Latest,
}

impl Worker {
  #[must_use = "this effect does nothing until it is run"]
  fn start<Dependency: Workers<StartError = io::Error>>()
  -> impl portable::Effect<Self, io::Error, Dependency> {
    move |workers: &mut Dependency| {
      let Latch {
        waiting: ready,
        saying: notify,
      } = LocalWakeups::run(latch::pipe())?;
      let Ok(capacity) = index(CAPACITY);
      let (work, jobs) = sync_channel(capacity);
      let (publish, replies) = sync_channel(capacity);
      let mut clipboard = LocalClipboard;
      let start = Latest::start("editor-clipboard".to_owned(), move || {
        for job in jobs.try_iter().take(capacity) {
          let Ok(()) = perform(job, &publish, &notify, &mut clipboard);
        }

        Ok(())
      });
      let wake = portable::Effect::run(start, workers)?;

      Ok(Self {
        work,
        replies,
        ready,
        wake,
      })
    }
  }
}

fn perform(
  work: Work,
  replies: &SyncSender<Reply>,
  notify: &File,
  clipboard: &mut impl ClipboardContents,
) -> Result<(), Never> {
  let reply = match work {
    Work::Write { text, cut } => {
      let change = match portable::Effect::run(copy_text(&text), clipboard) {
        Ok(()) => Some(Change::Cut),
        Err(fault) => {
          console_core_logging::warn!("copying editor selection: {fault}");
          None
        }
      };
      cut.map(|id| Reply { id, change })
    }
    Work::Read(id) => {
      let text = match portable::Effect::run(read_text(), clipboard) {
        Ok(text) => text,
        Err(fault) => {
          console_core_logging::warn!("pasting into an editor: {fault}");
          None
        }
      };
      Some(Reply {
        id,
        change: text.map(Change::Paste),
      })
    }
  };

  match reply {
    Some(answer) => match replies.send(answer) {
      Ok(()) => match LocalPipes::run(|pipes: &mut LocalPipes| pipes.write(notify.as_fd(), &[1]))
      {
        Ok(_) => {}
        Err(fault)
          if matches!(
            fault.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::BrokenPipe
          ) =>
        {
          return Ok(());
        }
        Err(fault) => console_core_logging::warn!("waking clipboard editor: {fault}"),
      },
      Err(_editor_closed) => return Ok(()),
    },
    None => {}
  }

  Ok(())
}

trait ClipboardContents {
  fn read_text(&mut self) -> io::Result<Option<String>>;

  fn copy_text(&mut self, text: &str) -> io::Result<()>;
}

struct LocalClipboard;

impl ClipboardContents for LocalClipboard {
  fn read_text(&mut self) -> io::Result<Option<String>> {
    let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Clipboard.command());
    command
      .arg(CLIPBOARD_READ_TEXT.spelling)
      .stdin(Stdio::null());
    let copied = portable::Effect::run(console_program_lifetime::capture_output(), &mut command)?;

    match copied.status.code() {
      Some(0) => String::from_utf8(copied.stdout)
        .map(Some)
        .map_err(io::Error::other),
      Some(_) | None => Ok(None),
    }
  }

  fn copy_text(&mut self, text: &str) -> io::Result<()> {
    let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Clipboard.command());
    command
      .arg(CLIPBOARD_COPY_TEXT.spelling)
      .stdin(Stdio::piped());
    let mut copying = portable::Effect::run(console_program_lifetime::let_go(), &mut command)?;
    let Ok(pipe) = copying.take_stdin();
    let written = match pipe {
      Some(mut input) => input.write_all(text.as_bytes()),
      None => Err(io::Error::other("clipboard opened no text stream")),
    };
    let status = console_program_lifetime::LocalChildren::run(copying.wait())?;
    written?;

    Self::copy_code(status)
  }
}

impl LocalClipboard {
  fn copy_code(status: std::process::ExitStatus) -> io::Result<()> {
    match status.code() {
      Some(0) => Ok(()),
      Some(_) | None => Err(io::Error::other(format!(
        "clipboard copy exited with {status}"
      ))),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn read_text<Dependency: ClipboardContents>()
-> impl portable::Effect<Option<String>, io::Error, Dependency> {
  Dependency::read_text
}

#[must_use = "this effect does nothing until it is run"]
fn copy_text<Dependency: ClipboardContents>(
  text: &str,
) -> impl portable::Effect<(), io::Error, Dependency> {
  move |clipboard: &mut Dependency| clipboard.copy_text(text)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_the_current_clipboard_reply_can_edit() {
    let Ok(first) = Pending::handle(Pending::default(), Request::Paste);
    let Ok(cancelled) = Pending::handle(first.state, Request::Cancel);
    let Ok(second) = Pending::handle(cancelled.state, Request::Cut("selection".to_owned()));
    let Ok(stale) = Pending::handle(
      second.state,
      Request::Reply(Reply {
        id: 1,
        change: Some(Change::Paste("wrong editor".to_owned())),
      }),
    );
    let Ok(current) = Pending::handle(
      stale.state,
      Request::Reply(Reply {
        id: 2,
        change: Some(Change::Cut),
      }),
    );

    assert!(stale.effect.is_none());
    assert!(matches!(current.effect, Some(Effect::Edit(Change::Cut))));
  }
}
