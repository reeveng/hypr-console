//! Each tab owns one request. A renderer may reuse its chooser number after
//! navigation or a restart. Only the local ticket can authorize a completion.

use crate::file_picker::Choice;
use console_core_never::Never;
use console_core_operation_slots::{InsertError, LatestOperation};
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ticket {
  tab: u32,
  generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
  Requested,
  Picking,
  Typing,
  Preparing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
  Hidden,
  Picker(Ticket),
  Prompt(Ticket),
}

struct Pending {
  ticket: Ticket,
  chooser: u64,
  phase: Phase,
}

#[derive(Default)]
pub(crate) struct Chooser {
  operation: LatestOperation<Pending>,
}

pub(crate) enum Request {
  Start { tab: u32, chooser: u64 },
  Cancel,
  Present,
  Picked(Ticket, Choice),
  Reply(Ticket, Reply),
}

pub(crate) enum Reply {
  Typed(Option<PathBuf>),
  Prepared,
  Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Work {
  Open(Ticket),
  Prompt(Ticket, &'static str),
  Prepare(Ticket, PathBuf),
  Upload(u64),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Open(_) => &[Service::Configuration, Service::FileSystem],
      Self::Prompt(..) => &[Service::Display],
      Self::Prepare(..) => &[Service::FileSystem],
      Self::Upload(_) => &[Service::Channels],
    })
  }
}

impl Chooser {
  pub(crate) fn view(&self) -> Result<View, Never> {
    let Ok(pending) = self.operation.pending();
    Ok(match pending {
      Some(Pending {
        phase: Phase::Picking,
        ticket,
        ..
      }) => View::Picker(*ticket),
      Some(Pending {
        phase: Phase::Typing,
        ticket,
        ..
      }) => View::Prompt(*ticket),
      Some(Pending {
        phase: Phase::Preparing | Phase::Requested,
        ..
      })
      | None => View::Hidden,
    })
  }

  pub(crate) fn current(&self) -> Result<Option<Ticket>, Never> {
    let Ok(pending) = self.operation.pending();
    Ok(pending.map(|request| request.ticket))
  }

  pub(crate) fn advance(&mut self, request: Request) -> Result<Option<Work>, Never> {
    Self::apply_to(self, request)
  }

  #[cfg(test)]
  pub(crate) fn present(&mut self) -> Result<Option<Ticket>, Never> {
    let Ok(work) = self.advance(Request::Present);
    Ok(match work {
      Some(Work::Open(ticket)) => Some(ticket),
      Some(Work::Prepare(..) | Work::Prompt(..) | Work::Upload(_)) | None => None,
    })
  }

  fn begin(&mut self, tab: u32, chooser: u64, phase: Phase) -> Result<Option<Ticket>, Never> {
    let started = self.operation.begin_with(|generation| Pending {
      ticket: Ticket { tab, generation },
      chooser,
      phase,
    });
    Ok(match started {
      Ok(generation) => Some(Ticket { tab, generation }),
      Err(InsertError::Exhausted | InsertError::Occupied) => None,
    })
  }

  fn matching(&mut self, ticket: Ticket, phase: Phase) -> Result<Option<&mut Pending>, Never> {
    let pending = match self.operation.progress(ticket.generation) {
      Ok(Some(active)) => active,
      Ok(None) => return Ok(None),
    };
    let Ok(relation) =
      Identity::SCHEMA.equivalent(&(ticket.tab, phase), &(pending.ticket.tab, pending.phase));

    Ok(match relation {
      Equivalence::Equal => Some(pending),
      Equivalence::Different => None,
    })
  }

  fn decide(&mut self, request: Request) -> Result<Option<Work>, Never> {
    match request {
      Request::Start { tab, chooser } => {
        let Ok(_) = self.begin(tab, chooser, Phase::Requested);
        Ok(None)
      }
      Request::Cancel => {
        let Ok(()) = self.operation.cancel();
        Ok(None)
      }
      Request::Present => self.open(),
      Request::Picked(ticket, choice) => self.pick(ticket, choice),
      Request::Reply(ticket, reply) => self.complete(ticket, reply),
    }
  }

  fn open(&mut self) -> Result<Option<Work>, Never> {
    let ticket = match self.current() {
      Ok(Some(ticket)) => ticket,
      Ok(None) => return Ok(None),
    };
    let Ok(requested) = self.matching(ticket, Phase::Requested);

    match requested {
      Some(active) => active.open(),
      None => Ok(None),
    }
  }

  fn pick(&mut self, ticket: Ticket, choice: Choice) -> Result<Option<Work>, Never> {
    let Ok(active) = self.matching(ticket, Phase::Picking);

    match (active, choice) {
      (None, Choice::Waiting | Choice::Cancelled | Choice::PathEntry | Choice::Selected(_))
      | (Some(_), Choice::Waiting) => Ok(None),
      (Some(_), Choice::Cancelled) => {
        let Ok(()) = self.operation.cancel();
        Ok(None)
      }
      (Some(picker), Choice::PathEntry) => picker.prompt(),
      (Some(picker), Choice::Selected(path)) => picker.prepare(path),
    }
  }

  fn complete(&mut self, ticket: Ticket, reply: Reply) -> Result<Option<Work>, Never> {
    match reply {
      Reply::Typed(path) => self.typed(ticket, path),
      Reply::Failed => self.retry(ticket, Phase::Preparing),
      Reply::Prepared => self.authorize(ticket),
    }
  }

  fn typed(&mut self, ticket: Ticket, path: Option<PathBuf>) -> Result<Option<Work>, Never> {
    match path {
      Some(candidate) => match self.matching(ticket, Phase::Typing) {
        Ok(Some(active)) => active.prepare(candidate),
        Ok(None) => Ok(None),
      },
      None => self.retry(ticket, Phase::Typing),
    }
  }

  fn retry(&mut self, ticket: Ticket, phase: Phase) -> Result<Option<Work>, Never> {
    let chooser = match self.matching(ticket, phase) {
      Ok(Some(active)) => active.chooser,
      Ok(None) => return Ok(None),
    };
    let Ok(retry) = self.begin(ticket.tab, chooser, Phase::Typing);
    Ok(retry.map(|next| Work::Prompt(next, "Choose an existing local file")))
  }

  fn authorize(&mut self, ticket: Ticket) -> Result<Option<Work>, Never> {
    let chooser = match self.matching(ticket, Phase::Preparing) {
      Ok(Some(active)) => active.chooser,
      Ok(None) => return Ok(None),
    };
    let Ok(()) = self.operation.cancel();
    Ok(Some(Work::Upload(chooser)))
  }
}

impl Pending {
  fn open(&mut self) -> Result<Option<Work>, Never> {
    self.phase = Phase::Picking;
    Ok(Some(Work::Open(self.ticket)))
  }

  fn prompt(&mut self) -> Result<Option<Work>, Never> {
    self.phase = Phase::Typing;
    Ok(Some(Work::Prompt(self.ticket, "File path to upload")))
  }

  fn prepare(&mut self, path: PathBuf) -> Result<Option<Work>, Never> {
    self.phase = Phase::Preparing;
    Ok(Some(Work::Prepare(self.ticket, path)))
  }
}

#[doc = "Owner = Foreground browser tab"]
#[doc = "Lifetime = 1 page until navigation, replacement, cancellation or renderer loss"]
#[doc = "Cost = 1 pending ticket per tab and at most two driver transitions per input"]
#[doc = "Failure = An unavailable picker or refused copy offers path entry. Failed sends drop the private copy."]
#[doc = "Recovery = A retry issues a fresh generation. Exhaustion revokes the previous ticket."]
#[doc = "Late events = Only the current tab, generation and phase can authorize one upload."]
#[doc = "Authorize Initialize by tab -> none"]
#[doc = "Authorize Start by renderer -> none"]
#[doc = "Authorize Cancel by tab or page lifecycle -> none"]
#[doc = "Authorize Present by foreground browser -> Open"]
#[doc = "Authorize Picked by file picker -> Prompt, Prepare"]
#[doc = "Authorize Reply by path prompt or checked copy for the pending ticket -> Prompt, Prepare, Upload"]
impl SingleEffectMachine for Chooser {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize((): &(), previous: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    let mut state = match previous {
      Some(existing) => existing,
      None => Self::default(),
    };
    let Ok(()) = state.operation.cancel();
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Work>, Never> {
    let Ok(effect) = state.decide(request);
    Ok(SingleTransition { state, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io;

  fn open(machine: &mut Chooser, tab: u32) -> io::Result<Ticket> {
    assert_eq!(
      machine.advance(Request::Start { tab, chooser: 17 }),
      Ok(None)
    );
    let Ok(started) = machine.present();
    let ticket = started.ok_or_else(|| io::Error::other("missing chooser"))?;
    assert_eq!(machine.advance(Request::Present), Ok(None));
    Ok(ticket)
  }

  #[test]
  fn waiting_keeps_the_picker_and_cancellation_dismisses_only_its_request() -> io::Result<()> {
    let mut chooser = Chooser::default();
    let ticket = open(&mut chooser, 1)?;
    assert_eq!(
      chooser.advance(Request::Picked(ticket, Choice::Waiting)),
      Ok(None)
    );
    assert_eq!(chooser.view(), Ok(View::Picker(ticket)));
    assert_eq!(
      chooser.advance(Request::Picked(ticket, Choice::Cancelled)),
      Ok(None)
    );
    assert_eq!(chooser.view(), Ok(View::Hidden));
    assert_eq!(
      chooser.advance(Request::Picked(ticket, Choice::PathEntry)),
      Ok(None)
    );
    let replacement = open(&mut chooser, 1)?;
    assert_ne!(replacement, ticket);
    let Ok(_) = chooser.advance(Request::Picked(replacement, Choice::PathEntry));
    assert_eq!(chooser.view(), Ok(View::Prompt(replacement)));
    assert_eq!(chooser.advance(Request::Cancel), Ok(None));
    assert_eq!(chooser.view(), Ok(View::Hidden));
    Ok(())
  }

  #[test]
  fn a_reused_renderer_number_cannot_authorize_an_old_or_foreign_choice() -> io::Result<()> {
    let mut chooser = Chooser::default();
    let old = open(&mut chooser, 1)?;
    let other = open(&mut Chooser::default(), 2)?;
    let path = PathBuf::from("/report");
    assert_eq!(
      chooser.advance(Request::Picked(other, Choice::Selected(path.clone()))),
      Ok(None)
    );
    let current = open(&mut chooser, 1)?;
    assert_ne!(old, current);
    assert_eq!(
      chooser.advance(Request::Picked(old, Choice::Cancelled)),
      Ok(None)
    );
    assert_eq!(
      chooser.advance(Request::Picked(old, Choice::Selected(path.clone()))),
      Ok(None)
    );
    assert_eq!(
      chooser.advance(Request::Reply(current, Reply::Prepared)),
      Ok(None)
    );
    assert_eq!(
      chooser.advance(Request::Picked(current, Choice::Selected(path.clone()))),
      Ok(Some(Work::Prepare(current, path)))
    );
    assert_eq!(
      chooser.advance(Request::Reply(old, Reply::Prepared)),
      Ok(None)
    );
    assert_eq!(
      chooser.advance(Request::Reply(current, Reply::Prepared)),
      Ok(Some(Work::Upload(17)))
    );
    assert_eq!(
      chooser.advance(Request::Reply(current, Reply::Prepared)),
      Ok(None)
    );
    assert_eq!(chooser.current(), Ok(None));
    Ok(())
  }

  #[test]
  fn fallback_and_failed_copies_issue_a_fresh_prompt_and_cancel_revokes_it() -> io::Result<()> {
    let mut chooser = Chooser::default();
    let picker = open(&mut chooser, 1)?;
    assert_eq!(
      chooser.advance(Request::Picked(picker, Choice::PathEntry)),
      Ok(Some(Work::Prompt(picker, "File path to upload")))
    );
    let Ok(retry) = chooser.advance(Request::Reply(picker, Reply::Typed(None)));
    let first = match retry {
      Some(Work::Prompt(ticket, _)) => ticket,
      Some(Work::Open(_) | Work::Upload(_) | Work::Prepare(..)) | None => {
        return Err(io::Error::other("missing path retry"));
      }
    };
    assert_ne!(first, picker);
    assert_eq!(
      chooser.advance(Request::Reply(
        first,
        Reply::Typed(Some(PathBuf::from("/report")))
      )),
      Ok(Some(Work::Prepare(first, PathBuf::from("/report"))))
    );
    let Ok(failed) = chooser.advance(Request::Reply(first, Reply::Failed));
    let second = match failed {
      Some(Work::Prompt(ticket, _)) => ticket,
      Some(Work::Open(_) | Work::Upload(_) | Work::Prepare(..)) | None => {
        return Err(io::Error::other("missing copy retry"));
      }
    };
    assert_ne!(first, second);
    assert_eq!(
      chooser.advance(Request::Reply(
        second,
        Reply::Typed(Some(PathBuf::from("/other")))
      )),
      Ok(Some(Work::Prepare(second, PathBuf::from("/other"))))
    );
    assert_eq!(
      chooser.advance(Request::Reply(first, Reply::Prepared)),
      Ok(None)
    );
    assert_eq!(chooser.advance(Request::Cancel), Ok(None));
    assert_eq!(
      chooser.advance(Request::Reply(second, Reply::Prepared)),
      Ok(None)
    );
    assert_eq!(chooser.current(), Ok(None));
    Ok(())
  }
}
