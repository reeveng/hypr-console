//! The sync machine compares one peer at a time. A head that descends from
//! the other updates the older replica. Independent edits stay readable
//! together. An acknowledgement advances only that peer's confirmed revision
//! and never replaces a newer local head. The save service owns the current
//! head on restart. A trace asks the provider for authenticated parent links,
//! nearest first, when comparing immediate parents cannot establish ancestry.

use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_state_machine::identity::Device;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::replication::Version;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lineage {
  pub version: Version,
  pub parent: Option<[u8; 32]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Input {
  pub local: Lineage,
  pub confirmed: [u8; 32],
  pub peer: Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
  Quiet,
  Offline,
  Matched,
  Ahead,
  Updated,
  Foreign,
  Conflict,
  Confirmed([u8; 32]),
  Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
  Current,
  Comparing,
  Tracing(Lineage),
  Publishing(Lineage),
  Confirming(Lineage),
  Conflict(Lineage),
  Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
  pub local: Lineage,
  pub confirmed: [u8; 32],
  pub peer: Device,
  pub phase: Phase,
  pub notice: Notice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
  Due(Device),
  Heads {
    peer: Device,
    remote: Option<Lineage>,
  },
  Traced(History),
  Published {
    peer: Device,
    incoming: Lineage,
  },
  Rejected {
    peer: Device,
  },
  Lost(Device),
  Found {
    peer: Device,
    incoming: Lineage,
  },
  Missing(Device),
  Acknowledged {
    peer: Device,
    revision: [u8; 32],
  },
  Damaged(Device),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
  Exchange {
    peer: Device,
    local: Lineage,
  },
  Trace {
    peer: Device,
    local: Lineage,
    remote: Lineage,
  },
  Publish {
    expected: Version,
    incoming: Lineage,
    peer: Device,
  },
  Inspect {
    peer: Device,
    incoming: Lineage,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retention {
  Releasable,
  Held,
}

pub struct Sync;

type Turn = SingleTransition<State, Action>;

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Action::Exchange { .. } | Action::Trace { .. } => &[Service::FileSystem, Service::Network],
      Action::Publish { .. } | Action::Inspect { .. } => &[Service::FileSystem],
    })
  }
}

impl State {
  fn exchange(mut self) -> Result<Turn, Never> {
    let local = self.local;
    let peer = self.peer;

    self.phase = Phase::Comparing;
    self.notice = Notice::Quiet;

    Ok(Turn {
      state: self,
      effect: Some(Action::Exchange { peer, local }),
    })
  }

  fn inspect(mut self, incoming: Lineage) -> Result<Turn, Never> {
    let peer = self.peer;

    self.phase = Phase::Confirming(incoming);

    Ok(Turn {
      state: self,
      effect: Some(Action::Inspect { peer, incoming }),
    })
  }

  fn publish(mut self, incoming: Lineage) -> Result<Turn, Never> {
    let expected = self.local.version;
    let peer = self.peer;

    self.phase = Phase::Publishing(incoming);
    self.notice = Notice::Quiet;

    Ok(Turn {
      state: self,
      effect: Some(Action::Publish {
        expected,
        incoming,
        peer,
      }),
    })
  }

  fn trace(mut self, remote: Lineage) -> Result<Turn, Never> {
    self.phase = Phase::Tracing(remote);
    Ok(Turn {
      state: self,
      effect: Some(Action::Trace {
        peer: self.peer,
        local: self.local,
        remote,
      }),
    })
  }

  fn conflict(mut self, remote: Lineage) -> Result<Turn, Never> {
    self.phase = Phase::Conflict(remote);
    self.notice = Notice::Conflict;

    stay(self)
  }

  fn damaged(mut self, peer: Device) -> Result<Turn, Never> {
    match Identity::SCHEMA.equivalent(&self.peer, &peer) {
      Ok(Equivalence::Different) => stay(self),
      Ok(Equivalence::Equal) => {
        self.phase = Phase::Repair;
        self.notice = Notice::Repair;
        stay(self)
      }
    }
  }

  pub fn retention(self) -> Result<Retention, Never> {
    Ok(match self.phase {
      Phase::Current => {
        match Identity::SCHEMA.equivalent(&self.confirmed, &self.local.version.revision) {
          Ok(Equivalence::Equal) => Retention::Releasable,
          Ok(Equivalence::Different) => Retention::Held,
        }
      }
      Phase::Comparing
      | Phase::Tracing(_)
      | Phase::Publishing(_)
      | Phase::Confirming(_)
      | Phase::Conflict(_)
      | Phase::Repair => Retention::Held,
    })
  }
}

#[doc = "Owner = the replica service for one file and one authorized peer"]
#[doc = "Lifetime = 1 transition per input, with each external request bounded by its provider"]
#[doc = "Cost = 1 comparison state and at most one exchange, trace, publication or inspection per turn"]
#[doc = "Failure = keep the local head and retain unresolved conflicts or damage for repair"]
#[doc = "Recovery = compare again or inspect the uncertain publication against the saved head"]
#[doc = "Late events = match peer and pending publication, never install an acknowledged head"]
#[doc = "Authorize Initialize by the replica owner -> Exchange, Trace, Inspect"]
#[doc = "Authorize Due by the replica scheduler -> Exchange"]
#[doc = "Authorize Heads by the authenticated peer -> Trace, Publish"]
#[doc = "Authorize Traced by the lineage provider -> Publish"]
#[doc = "Authorize Published by the local file owner -> none"]
#[doc = "Authorize Rejected by the local file owner -> none"]
#[doc = "Authorize Lost by the publication transport -> Inspect"]
#[doc = "Authorize Found by the local file owner -> none"]
#[doc = "Authorize Missing by the local file owner -> none"]
#[doc = "Authorize Acknowledged by the authenticated peer -> none"]
#[doc = "Authorize Damaged by the replica verifier -> none"]
impl SingleEffectMachine for Sync {
  type Input = Input;
  type State = State;
  type Request = Event;
  type Effect = Action;

  fn initialize(input: &Input, previous: Option<State>) -> Result<Turn, Never> {
    match previous {
      None => current(input.local, input.confirmed, input.peer, Notice::Quiet),
      Some(saved) => {
        match Identity::SCHEMA
          .equivalent(&(&saved.peer, &saved.local), &(&input.peer, &input.local))
        {
          Ok(Equivalence::Equal) => restore(saved),
          Ok(Equivalence::Different) => {
            current(input.local, input.confirmed, input.peer, Notice::Quiet)
          }
        }
      }
    }
  }

  fn handle(state: State, event: Event) -> Result<Turn, Never> {
    match event {
      Event::Due(peer) => due(state, peer),
      Event::Heads { .. } | Event::Traced(_) => comparison(state, event),
      Event::Published { .. }
      | Event::Rejected { .. }
      | Event::Lost(_)
      | Event::Found { .. }
      | Event::Missing(_) => publication(state, event),
      Event::Acknowledged { peer, revision } => acknowledge(state, peer, revision),
      Event::Damaged(peer) => state.damaged(peer),
    }
  }
}

fn comparison(state: State, event: Event) -> Result<Turn, Never> {
  match event {
    Event::Heads { peer, remote } => heads(state, peer, remote),
    Event::Traced(history) => history.apply(state),
    Event::Due(_)
    | Event::Acknowledged { .. }
    | Event::Damaged(_)
    | Event::Published { .. }
    | Event::Rejected { .. }
    | Event::Lost(_)
    | Event::Found { .. }
    | Event::Missing(_) => stay(state),
  }
}

fn publication(state: State, event: Event) -> Result<Turn, Never> {
  match event {
    Event::Published { .. } | Event::Found { .. } => completed(state, event),
    Event::Lost(peer) => lost(state, peer),
    Event::Rejected { peer } | Event::Missing(peer) => {
      match_publication_failure(state, peer, event)
    }
    Event::Due(_)
    | Event::Heads { .. }
    | Event::Traced(_)
    | Event::Acknowledged { .. }
    | Event::Damaged(_) => stay(state),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kinship {
  Unknown,
  Same,
  Newer,
  Older,
  Independent,
}

fn current(
  local: Lineage,
  confirmed: [u8; 32],
  peer: Device,
  notice: Notice,
) -> Result<Turn, Never> {
  Ok(Turn {
    state: State {
      local,
      confirmed,
      peer,
      phase: Phase::Current,
      notice,
    },
    effect: None,
  })
}

fn stay(state: State) -> Result<Turn, Never> {
  Ok(Turn {
    state,
    effect: None,
  })
}

fn restore(state: State) -> Result<Turn, Never> {
  match state.phase {
    Phase::Current | Phase::Conflict(_) | Phase::Repair => stay(state),
    Phase::Comparing => state.exchange(),
    Phase::Tracing(remote) => state.trace(remote),
    Phase::Publishing(incoming) | Phase::Confirming(incoming) => state.inspect(incoming),
  }
}

fn due(state: State, peer: Device) -> Result<Turn, Never> {
  match Identity::SCHEMA.equivalent(&state.peer, &peer) {
    Ok(Equivalence::Different) => stay(state),
    Ok(Equivalence::Equal) => match state.phase {
      Phase::Current | Phase::Repair => state.exchange(),
      Phase::Comparing
      | Phase::Tracing(_)
      | Phase::Publishing(_)
      | Phase::Confirming(_)
      | Phase::Conflict(_) => stay(state),
    },
  }
}

fn heads(state: State, peer: Device, remote: Option<Lineage>) -> Result<Turn, Never> {
  let Ok(owner) = Identity::SCHEMA.equivalent(&state.peer, &peer);

  match (state.phase, owner) {
    (Phase::Comparing, Equivalence::Equal) => match remote {
      None => current(state.local, state.confirmed, state.peer, Notice::Offline),
      Some(other) => relate(state, other),
    },
    (Phase::Comparing, Equivalence::Different)
    | (
      Phase::Current
      | Phase::Tracing(_)
      | Phase::Publishing(_)
      | Phase::Confirming(_)
      | Phase::Conflict(_)
      | Phase::Repair,
      _,
    ) => stay(state),
  }
}

fn relate(state: State, remote: Lineage) -> Result<Turn, Never> {
  match Identity::SCHEMA.equivalent(&state.local.version.file, &remote.version.file) {
    Ok(Equivalence::Different) => {
      current(state.local, state.confirmed, state.peer, Notice::Foreign)
    }
    Ok(Equivalence::Equal) => reconcile(state, remote),
  }
}

fn reconcile(state: State, remote: Lineage) -> Result<Turn, Never> {
  let Ok(relation) = kinship(state.local, remote);

  match relation {
    Kinship::Unknown => state.trace(remote),
    Kinship::Same | Kinship::Newer | Kinship::Older | Kinship::Independent => {
      resolve(state, remote, relation)
    }
  }
}

fn resolve(state: State, remote: Lineage, relation: Kinship) -> Result<Turn, Never> {
  match relation {
    Kinship::Unknown => state.damaged(state.peer),
    Kinship::Same => matched(state, remote),
    Kinship::Newer => state.publish(remote),
    Kinship::Older => current(state.local, state.confirmed, state.peer, Notice::Ahead),
    Kinship::Independent => state.conflict(remote),
  }
}

fn matched(state: State, remote: Lineage) -> Result<Turn, Never> {
  let Ok(confirmed) = advance(state.local, state.confirmed, remote.version.revision);

  current(state.local, confirmed, state.peer, Notice::Matched)
}

fn kinship(local: Lineage, remote: Lineage) -> Result<Kinship, Never> {
  match Identity::SCHEMA.equivalent(&local.version.revision, &remote.version.revision) {
    Ok(Equivalence::Equal) => return Ok(Kinship::Same),
    Ok(Equivalence::Different) => {}
  }

  let Ok(descendant) = child_of(remote, local.version.revision);
  let Ok(ancestor) = child_of(local, remote.version.revision);
  let Ok(siblings) = Identity::SCHEMA.equivalent(&local.parent, &remote.parent);
  use Equivalence::{Different, Equal};
  Ok(match (descendant, ancestor, siblings) {
    (Equal, Different, _) => Kinship::Newer,
    (Different, Equal, _) => Kinship::Older,
    (Different, Different, Equal) => Kinship::Independent,
    (Equal, Equal, _) | (Different, Different, Different) => Kinship::Unknown,
  })
}

fn child_of(candidate: Lineage, base: [u8; 32]) -> Result<Equivalence, Never> {
  Identity::SCHEMA.equivalent(&candidate.parent, &Some(base))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct History {
  peer: Device,
  local: Lineage,
  remote: Lineage,
  relation: Kinship,
}

#[derive(Clone, Copy)]
enum Path {
  Reached,
  Root,
  Incomplete,
}

fn position(head: Lineage, target: Version) -> Result<Path, Never> {
  Ok(match head.parent {
    None => Path::Root,
    Some(revision) => match Identity::SCHEMA.equivalent(&revision, &target.revision) {
      Ok(Equivalence::Equal) => Path::Reached,
      Ok(Equivalence::Different) => Path::Incomplete,
    },
  })
}

fn follow(mut head: Lineage, parents: &[Lineage], target: Version) -> Result<Path, Never> {
  for parent in parents {
    let Ok(progress) = position(head, target);

    match progress {
      Path::Root | Path::Reached => return Ok(progress),
      Path::Incomplete => {}
    }

    let candidate = (head.parent, parent.version.file);
    let expected = (Some(parent.version.revision), target.file);

    match Identity::SCHEMA.equivalent(&candidate, &expected) {
      Ok(Equivalence::Equal) => head = *parent,
      Ok(Equivalence::Different) => return Ok(Path::Incomplete),
    }
  }

  position(head, target)
}

impl History {
  pub fn compare(
    peer: Device,
    local: Lineage,
    remote: Lineage,
    local_parents: &[Lineage],
    remote_parents: &[Lineage],
  ) -> Result<Self, Never> {
    let Ok(forward) = follow(remote, remote_parents, local.version);
    let Ok(backward) = follow(local, local_parents, remote.version);
    let relation = match (forward, backward) {
      (Path::Reached, Path::Root | Path::Incomplete) => Kinship::Newer,
      (Path::Root | Path::Incomplete, Path::Reached) => Kinship::Older,
      (Path::Root, Path::Root) => Kinship::Independent,
      (Path::Reached, Path::Reached)
      | (Path::Incomplete, Path::Root | Path::Incomplete)
      | (Path::Root, Path::Incomplete) => Kinship::Unknown,
    };
    Ok(Self {
      peer,
      local,
      remote,
      relation,
    })
  }

  fn apply(self, state: State) -> Result<Turn, Never> {
    let observed = (&state.peer, &state.local, &state.phase);
    let expected = (&self.peer, &self.local, &Phase::Tracing(self.remote));

    match Identity::SCHEMA.equivalent(&observed, &expected) {
      Ok(Equivalence::Different) => stay(state),
      Ok(Equivalence::Equal) => resolve(state, self.remote, self.relation),
    }
  }
}

fn completed(state: State, event: Event) -> Result<Turn, Never> {
  match (state.phase, event) {
    (Phase::Publishing(expected), Event::Published { peer, incoming })
    | (Phase::Confirming(expected), Event::Found { peer, incoming }) => {
      match Identity::SCHEMA.equivalent(&(state.peer, expected), &(peer, incoming)) {
        Ok(Equivalence::Equal) => current(incoming, state.confirmed, state.peer, Notice::Updated),
        Ok(Equivalence::Different) => stay(state),
      }
    }
    _ => stay(state),
  }
}

fn match_publication_failure(state: State, peer: Device, event: Event) -> Result<Turn, Never> {
  match (state.phase, event) {
    (Phase::Publishing(_), Event::Rejected { .. }) | (Phase::Confirming(_), _) => {
      match Identity::SCHEMA.equivalent(&state.peer, &peer) {
        Ok(Equivalence::Equal) => {
          current(state.local, state.confirmed, state.peer, Notice::Ahead)
        }
        Ok(Equivalence::Different) => stay(state),
      }
    }
    (Phase::Publishing(_), _)
    | (
      Phase::Current | Phase::Comparing | Phase::Tracing(_) | Phase::Conflict(_) | Phase::Repair,
      _,
    ) => stay(state),
  }
}

fn lost(state: State, peer: Device) -> Result<Turn, Never> {
  match state.phase {
    Phase::Publishing(incoming) | Phase::Confirming(incoming) => {
      match Identity::SCHEMA.equivalent(&state.peer, &peer) {
        Ok(Equivalence::Equal) => state.inspect(incoming),
        Ok(Equivalence::Different) => stay(state),
      }
    }
    Phase::Current
    | Phase::Comparing
    | Phase::Tracing(_)
    | Phase::Conflict(_)
    | Phase::Repair => stay(state),
  }
}

fn acknowledge(mut state: State, peer: Device, revision: [u8; 32]) -> Result<Turn, Never> {
  match Identity::SCHEMA.equivalent(&state.peer, &peer) {
    Ok(Equivalence::Different) => stay(state),
    Ok(Equivalence::Equal) => {
      let Ok(confirmed) = advance(state.local, state.confirmed, revision);

      state.confirmed = confirmed;
      state.notice = Notice::Confirmed(revision);
      stay(state)
    }
  }
}

fn advance(local: Lineage, confirmed: [u8; 32], revision: [u8; 32]) -> Result<[u8; 32], Never> {
  match Identity::SCHEMA.equivalent(&revision, &local.version.revision) {
    Ok(Equivalence::Equal) => Ok(local.version.revision),
    Ok(Equivalence::Different) => match Identity::SCHEMA.equivalent(&revision, &confirmed) {
      Ok(Equivalence::Equal) => Ok(confirmed),
      Ok(Equivalence::Different) => ancestor(local, confirmed, revision),
    },
  }
}

fn ancestor(local: Lineage, confirmed: [u8; 32], revision: [u8; 32]) -> Result<[u8; 32], Never> {
  let Ok(parent) = child_of(local, revision);

  let Ok(current) = Identity::SCHEMA.equivalent(&confirmed, &local.version.revision);

  match (parent, current) {
    (Equivalence::Equal, Equivalence::Different) => Ok(revision),
    (Equivalence::Equal, Equivalence::Equal) | (Equivalence::Different, _) => Ok(confirmed),
  }
}
