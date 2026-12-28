//! The sync machine compares one peer at a time. A head that descends from
//! the other updates the older replica. Independent edits stay readable
//! together. An acknowledgement advances only that peer's confirmed revision
//! and never replaces a newer local head. The save service owns the current
//! head on restart. A trace asks the provider for authenticated parent links,
//! nearest first, when comparing immediate parents cannot establish ancestry.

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
    match Fit::from(self.peer == peer) {
      Fit::Other => stay(self),
      Fit::Same => {
        self.phase = Phase::Repair;
        self.notice = Notice::Repair;
        stay(self)
      }
    }
  }

  pub fn retention(self) -> Result<Retention, Never> {
    Ok(match self.phase {
      Phase::Current => match Fit::from(self.confirmed == self.local.version.revision) {
        Fit::Same => Retention::Releasable,
        Fit::Other => Retention::Held,
      },
      Phase::Comparing
      | Phase::Tracing(_)
      | Phase::Publishing(_)
      | Phase::Confirming(_)
      | Phase::Conflict(_)
      | Phase::Repair => Retention::Held,
    })
  }
}

impl SingleEffectMachine for Sync {
  type Input = Input;
  type State = State;
  type Request = Event;
  type Effect = Action;

  fn initialize(input: &Input, previous: Option<State>) -> Result<Turn, Never> {
    match previous {
      None => current(input.local, input.confirmed, input.peer, Notice::Quiet),
      Some(saved) => {
        match Fit::from((&saved.peer, &saved.local) == (&input.peer, &input.local)) {
          Fit::Same => restore(saved),
          Fit::Other => current(input.local, input.confirmed, input.peer, Notice::Quiet),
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
    Event::Published { peer, incoming } => published(state, peer, incoming),
    Event::Found { peer, incoming } => found(state, peer, incoming),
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

#[derive(Clone, Copy)]
enum Fit {
  Same,
  Other,
}

impl From<bool> for Fit {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Other,
    }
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
  match Fit::from(state.peer == peer) {
    Fit::Other => stay(state),
    Fit::Same => match state.phase {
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
  match (state.phase, Fit::from(state.peer == peer)) {
    (Phase::Comparing, Fit::Same) => match remote {
      None => current(state.local, state.confirmed, state.peer, Notice::Offline),
      Some(other) => relate(state, other),
    },
    (Phase::Comparing, Fit::Other)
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
  match Fit::from(state.local.version.file == remote.version.file) {
    Fit::Other => current(state.local, state.confirmed, state.peer, Notice::Foreign),
    Fit::Same => reconcile(state, remote),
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
  match Fit::from(local.version.revision == remote.version.revision) {
    Fit::Same => return Ok(Kinship::Same),
    Fit::Other => {}
  }

  let Ok(descendant) = child_of(remote, local.version.revision);
  let Ok(ancestor) = child_of(local, remote.version.revision);
  direction(
    descendant,
    ancestor,
    Fit::from(local.parent == remote.parent),
  )
}

fn direction(descendant: Fit, ancestor: Fit, siblings: Fit) -> Result<Kinship, Never> {
  Ok(match (descendant, ancestor, siblings) {
    (Fit::Same, Fit::Other, _) => Kinship::Newer,
    (Fit::Other, Fit::Same, _) => Kinship::Older,
    (Fit::Other, Fit::Other, Fit::Same) => Kinship::Independent,
    (Fit::Same, Fit::Same, _) | (Fit::Other, Fit::Other, Fit::Other) => Kinship::Unknown,
  })
}

fn child_of(candidate: Lineage, base: [u8; 32]) -> Result<Fit, console_core_never::Never> {
  Ok(match candidate.parent {
    Some(parent) => Fit::from(parent == base),
    None => Fit::Other,
  })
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
    Some(revision) => match Fit::from(revision == target.revision) {
      Fit::Same => Path::Reached,
      Fit::Other => Path::Incomplete,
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

    let linked =
      (head.parent, parent.version.file) == (Some(parent.version.revision), target.file);

    match Fit::from(linked) {
      Fit::Same => head = *parent,
      Fit::Other => return Ok(Path::Incomplete),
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
    let fit = match Fit::from((&state.peer, &state.local) == (&self.peer, &self.local)) {
      Fit::Same => Fit::from(state.phase == Phase::Tracing(self.remote)),
      Fit::Other => Fit::Other,
    };

    match fit {
      Fit::Other => stay(state),
      Fit::Same => resolve(state, self.remote, self.relation),
    }
  }
}

fn published(state: State, peer: Device, incoming: Lineage) -> Result<Turn, Never> {
  match state.phase {
    Phase::Publishing(expected) => match (
      Fit::from(state.peer == peer),
      Fit::from(expected == incoming),
    ) {
      (Fit::Same, Fit::Same) => current(incoming, state.confirmed, state.peer, Notice::Updated),
      (Fit::Same, Fit::Other) | (Fit::Other, Fit::Same) | (Fit::Other, Fit::Other) => stay(state),
    },
    Phase::Current
    | Phase::Comparing
    | Phase::Tracing(_)
    | Phase::Confirming(_)
    | Phase::Conflict(_)
    | Phase::Repair => stay(state),
  }
}

fn match_publication_failure(state: State, peer: Device, event: Event) -> Result<Turn, Never> {
  match (state.phase, event) {
    (Phase::Publishing(_), Event::Rejected { .. }) | (Phase::Confirming(_), _) => {
      match Fit::from(state.peer == peer) {
        Fit::Same => current(state.local, state.confirmed, state.peer, Notice::Ahead),
        Fit::Other => stay(state),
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
      match Fit::from(state.peer == peer) {
        Fit::Same => state.inspect(incoming),
        Fit::Other => stay(state),
      }
    }
    Phase::Current
    | Phase::Comparing
    | Phase::Tracing(_)
    | Phase::Conflict(_)
    | Phase::Repair => stay(state),
  }
}

fn found(state: State, peer: Device, incoming: Lineage) -> Result<Turn, Never> {
  match state.phase {
    Phase::Confirming(expected) => match (
      Fit::from(state.peer == peer),
      Fit::from(expected == incoming),
    ) {
      (Fit::Same, Fit::Same) => current(incoming, state.confirmed, state.peer, Notice::Updated),
      (Fit::Same, Fit::Other) | (Fit::Other, Fit::Same) | (Fit::Other, Fit::Other) => stay(state),
    },
    Phase::Current
    | Phase::Comparing
    | Phase::Tracing(_)
    | Phase::Publishing(_)
    | Phase::Conflict(_)
    | Phase::Repair => stay(state),
  }
}

fn acknowledge(mut state: State, peer: Device, revision: [u8; 32]) -> Result<Turn, Never> {
  match Fit::from(state.peer == peer) {
    Fit::Other => stay(state),
    Fit::Same => {
      let Ok(confirmed) = advance(state.local, state.confirmed, revision);

      state.confirmed = confirmed;
      state.notice = Notice::Confirmed(revision);
      stay(state)
    }
  }
}

fn advance(local: Lineage, confirmed: [u8; 32], revision: [u8; 32]) -> Result<[u8; 32], Never> {
  match Fit::from(revision == local.version.revision) {
    Fit::Same => Ok(local.version.revision),
    Fit::Other => match Fit::from(revision == confirmed) {
      Fit::Same => Ok(confirmed),
      Fit::Other => ancestor(local, confirmed, revision),
    },
  }
}

fn ancestor(local: Lineage, confirmed: [u8; 32], revision: [u8; 32]) -> Result<[u8; 32], Never> {
  let Ok(parent) = child_of(local, revision);

  match (parent, Fit::from(confirmed == local.version.revision)) {
    (Fit::Same, Fit::Other) => Ok(revision),
    (Fit::Same, Fit::Same) | (Fit::Other, _) => Ok(confirmed),
  }
}
