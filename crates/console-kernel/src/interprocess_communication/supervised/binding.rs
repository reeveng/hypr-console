//! Endpoint ownership is independent of request credit. The route runs one
//! grant callback synchronously and returns its result before accepting
//! another bind. Only a connected server can advance the retired process ID.

use super::{ChannelHandle, Failure, ProcessId};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy)]
pub(super) struct Link {
  pub(super) client: ChannelHandle,
  pub(super) server: ChannelHandle,
}

#[derive(Clone, Copy)]
enum State {
  Detached(Option<ProcessId>),
  Granting {
    previous: Option<ProcessId>,
    instance: ProcessId,
  },
  Connected(Link),
  Revoked,
}

#[derive(Clone, Copy)]
pub(super) struct Binding {
  pub(super) owner: ProcessId,
  state: State,
}

pub(super) enum Request {
  Bind(ProcessId),
  Granted(ProcessId, Result<(ChannelHandle, ChannelHandle), Failure>),
  Detach(ProcessId),
  Revoke,
}

pub(super) enum Work {
  Grant(ProcessId),
  Connected(ChannelHandle),
  Settle,
  Refused(Failure),
}

impl Work {
  fn outcome(result: Result<Self, Failure>) -> Result<Self, Never> {
    Ok(match result {
      Ok(work) => work,
      Err(fault) => Self::Refused(fault),
    })
  }
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Grant(_) => &[Service::Channels],
      Self::Connected(_) | Self::Settle | Self::Refused(_) => &[],
    })
  }
}

#[doc = "Owner = The route owner holds the client endpoint and binds one server instance."]
#[doc = "Lifetime = 1 synchronous grant callback per bind until connected or refused"]
#[doc = "Cost = 2 channel endpoints and one pending instance per route"]
#[doc = "Failure = An invalid grant cannot publish endpoints. Detach must match the connected server."]
#[doc = "Recovery = Detach settles the route for a newer instance. Revocation is terminal."]
#[doc = "Late events = Only the pending instance can complete the grant and retired servers cannot rebind."]
#[doc = "Authorize Initialize by route supervisor -> none"]
#[doc = "Authorize Bind by supervisor selecting a server -> Grant, Refused"]
#[doc = "Authorize Granted by synchronous channel provider -> Connected, Refused"]
#[doc = "Authorize Detach by connected server supervisor -> Settle, Refused"]
#[doc = "Authorize Revoke by route supervisor -> Settle"]
impl SingleEffectMachine for Binding {
  type Input = ProcessId;
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    owner: &ProcessId,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, Work>, Never> {
    let state = Self {
      owner: *owner,
      state: State::Detached(None),
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Work>, Never> {
    let result = match request {
      Request::Bind(instance) => state.begin(instance),
      Request::Granted(instance, result) => state.finish(instance, result),
      Request::Detach(server) => state.detach(server),
      Request::Revoke => {
        let Ok(effect) = state.revoke();
        return Ok(SingleTransition { state, effect });
      }
    };
    let Ok(work) = Work::outcome(result);
    Ok(SingleTransition {
      state,
      effect: Some(work),
    })
  }
}

impl Binding {
  pub(super) fn link(&self) -> Result<&Link, Failure> {
    match &self.state {
      State::Connected(link) => Ok(link),
      State::Revoked => Err(Failure::Revoked),
      State::Detached(_) | State::Granting { .. } => Err(Failure::Offline),
    }
  }

  fn begin(&mut self, instance: ProcessId) -> Result<Work, Failure> {
    (instance != self.owner)
      .then_some(())
      .ok_or(Failure::Stale)?;
    let previous = match self.state {
      State::Revoked => return Err(Failure::Revoked),
      State::Connected(_) | State::Granting { .. } => return Err(Failure::Busy),
      State::Detached(previous) => previous,
    };

    match previous.map(|retired| instance.cmp(&retired)) {
      Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal) => return Err(Failure::Stale),
      None | Some(core::cmp::Ordering::Greater) => {}
    }

    self.state = State::Granting { previous, instance };
    Ok(Work::Grant(instance))
  }

  fn finish(
    &mut self,
    reply: ProcessId,
    result: Result<(ChannelHandle, ChannelHandle), Failure>,
  ) -> Result<Work, Failure> {
    let (previous, instance) = match self.state {
      State::Granting { previous, instance } => (previous, instance),
      State::Revoked | State::Connected(_) | State::Detached(_) => return Err(Failure::Stale),
    };
    (reply == instance).then_some(()).ok_or(Failure::Stale)?;
    self.state = State::Detached(previous);
    let (client, server) = result?;
    ((client.process, server.process) == (self.owner, instance))
      .then_some(())
      .ok_or(Failure::Stale)?;
    self.state = State::Connected(Link { client, server });
    Ok(Work::Connected(client))
  }

  fn detach(&mut self, server: ProcessId) -> Result<Work, Failure> {
    let link = self.link()?;
    (link.server.process == server)
      .then_some(())
      .ok_or(Failure::Stale)?;
    self.state = State::Detached(Some(server));
    Ok(Work::Settle)
  }

  fn revoke(&mut self) -> Result<Option<Work>, Never> {
    let previous = core::mem::replace(&mut self.state, State::Revoked);
    Ok(match previous {
      State::Connected(_) => Some(Work::Settle),
      State::Detached(_) | State::Granting { .. } | State::Revoked => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::handles::{ByteCount, Kernel};

  #[test]
  fn a_late_grant_cannot_replace_the_pending_server_or_reverse_revocation() -> Result<(), Failure>
  {
    let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
    let server = boot.kernel.create_process(boot.root, boot.root_job)?;
    let other = boot.kernel.create_process(boot.root, boot.root_job)?;
    let Ok(start) = Binding::initialize(&boot.root, None);
    let mut binding = start.state;
    let Ok(grant) = binding.observe(Request::Bind(server.id));
    assert!(matches!(grant, Some(Work::Grant(_))));
    let Ok(late) = binding.observe(Request::Granted(other.id, Err(Failure::Offline)));
    assert!(matches!(late, Some(Work::Refused(Failure::Stale))));
    let Ok(busy) = binding.observe(Request::Bind(other.id));
    assert!(matches!(busy, Some(Work::Refused(Failure::Busy))));
    let Ok(revoked) = binding.observe(Request::Revoke);
    assert!(revoked.is_none());
    let handles = boot.kernel.handles(server.id)?;
    let handle = handles.first().copied().ok_or(Failure::Offline)?;
    let client = ChannelHandle {
      process: boot.root,
      handle: server.channel,
    };
    let endpoint = ChannelHandle {
      process: server.id,
      handle,
    };
    let Ok(reply) = binding.observe(Request::Granted(server.id, Ok((client, endpoint))));
    assert!(matches!(reply, Some(Work::Refused(Failure::Stale))));
    assert!(matches!(binding.link(), Err(Failure::Revoked)));
    Ok(())
  }
}
