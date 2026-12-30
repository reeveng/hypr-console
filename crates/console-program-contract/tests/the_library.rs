use console_core_computer_concepts::Equality;
use console_core_effect::portable::Effect;
use console_core_state_machine::identity::Grant;
use console_core_state_machine::{Never, SingleEffectMachine};
use console_program_contract::replication::{
  self, Device, Failure, File, Intent, Local, Operation, Outcome, Placement, Protection, Replica,
  Step, Store, Transfer, Version, reclaim, transfer,
};
use console_program_contract::save::{self, Edit, Reason, Save};
use console_program_contract::sharing::{
  self, App, Collection, Freshness, Gate, Link, Permit, Sight, Write,
};
use console_program_contract::sync::{self, Input, Lineage, Phase, Retention, Sync};

const HANDHELD: Device = Device(1);
const LAPTOP: Device = Device(2);
const FILE_ID: File = File {
  namespace: 7,
  identity: [9; 16],
};
const ORIGINAL: &[u8] = b"original";
const EDITED: &[u8] = b"edited!!";
const NOTE: &[u8] = b"note";
const V1: [u8; 32] = [1; 32];
const V2: [u8; 32] = [2; 32];
const V3: [u8; 32] = [3; 32];
const READER: App = App(1);
const OTHER: App = App(2);
const NOTES: Collection = Collection(1);
const PHOTOS: Collection = Collection(2);
const NOTES_GRANT: Grant = Grant(4);

struct Page {
  bytes: &'static [u8],
}

#[test]
fn a_granted_app_sees_only_its_collection_and_a_queued_write_stops_at_revocation() {
  let Ok(state) = sharing_notes();
  assert_eq!(state.see(READER, NOTES), Ok(Sight::Shown));
  assert_eq!(state.see(OTHER, NOTES), Ok(Sight::Hidden));
  assert_eq!(state.see(READER, PHOTOS), Ok(Sight::Hidden));

  let Ok(disconnected) = scope_step(state, sharing::Event::Disconnect);
  let queued = Write {
    app: READER,
    collection: NOTES,
    operation: Operation(12),
  };
  let Ok(offline) = Gate::<4>::handle(disconnected, sharing::Event::Enqueue(queued));
  assert_eq!(offline.effect, None);
  assert_eq!(
    offline.state.notice(),
    Ok(sharing::Notice::Queued(Operation(12)))
  );
  assert_eq!(offline.state.see(READER, NOTES), Ok(Sight::Shown));

  let Ok(ignored) = Gate::<4>::handle(offline.state, sharing::Event::Revoke(NOTES_GRANT));
  assert_eq!(ignored.effect, None);
  assert_eq!(ignored.state.queued(), Ok(Some(queued)));
  assert_eq!(ignored.state.see(READER, NOTES), Ok(Sight::Shown));

  let Ok(checking) = Gate::<4>::handle(ignored.state, sharing::Event::Reconnect);
  assert_eq!(checking.effect, Some(sharing::Action::Refresh));
  let Ok(revoked) = Gate::<4>::handle(
    checking.state,
    sharing::Event::Scope(Freshness::Revoked(NOTES_GRANT)),
  );
  assert_eq!(revoked.effect, Some(sharing::Action::Reject(Operation(12))));
  assert_eq!(revoked.state.see(READER, NOTES), Ok(Sight::Hidden));
  assert_eq!(revoked.state.queued(), Ok(None));
  assert_eq!(revoked.state.link(), Ok(Link::Paired));
}

#[test]
fn an_offline_edit_survives_restart_a_full_disk_and_an_old_acknowledgement() {
  let original = Page { bytes: ORIGINAL };
  let Ok(open) = Save::initialize(&BASE, None);
  let Ok(edit) = change(4, V1, V2);
  let Ok(saving) = Save::handle(open.state, save::Event::Save(edit));
  assert_eq!(saving.effect, Some(save::Action::Commit(edit)));
  let Ok(lost) = Save::handle(saving.state, save::Event::Lost(Operation(4)));
  assert_eq!(lost.effect, Some(save::Action::Lookup(Operation(4))));
  let Ok(restarted) = Save::initialize(&BASE, Some(lost.state));
  assert_eq!(restarted.effect, Some(save::Action::Lookup(Operation(4))));
  let Ok(saved) = Save::handle(
    restarted.state,
    save::Event::Receipt(Operation(4), Some(UPDATED)),
  );
  let Ok(page) = remember(original, saved.state, EDITED);
  assert_eq!(page.bytes, EDITED);

  let Ok(reopened) = Save::initialize(&BASE, Some(saved.state));
  assert_eq!(reopened.state.head(), Ok(UPDATED));
  assert_eq!(page.bytes, EDITED);

  let Ok(overflow) = change(5, V2, V3);
  let Ok(filling) = Save::handle(reopened.state, save::Event::Save(overflow));
  assert_eq!(filling.effect, Some(save::Action::Commit(overflow)));
  let Ok(full) = Save::handle(
    filling.state,
    save::Event::Refused(Operation(5), Reason::Full),
  );
  let Ok(preserved) = remember(page, full.state, b"unsaved");
  assert_eq!(full.state.head(), Ok(UPDATED));
  assert_eq!(preserved.bytes, EDITED);

  let Ok(acknowledged) = acknowledge(LAPTOP_EDIT, V1, V1);
  assert_eq!(acknowledged.local.version, UPDATED);
  assert_eq!(acknowledged.retention(), Ok(Retention::Held));
  assert_eq!(preserved.bytes, EDITED);
}

#[test]
fn a_reconnect_publishes_the_edit_and_pressure_releases_only_the_temporary_copy()
-> Result<(), Failure> {
  let Ok(laptop) = acknowledge(LAPTOP_EDIT, V1, V1);
  assert_eq!(laptop.retention(), Ok(Retention::Held));
  let Ok(copy) = temporary(laptop, Protection::Free);
  kept(copy, Failure::NotRetained)?;

  let Ok(compared) = Sync::handle(laptop, sync::Event::Due(HANDHELD));
  let older = ORIGINAL_LINE;
  let Ok(ahead) = Sync::handle(
    compared.state,
    sync::Event::Heads {
      peer: HANDHELD,
      remote: Some(older),
    },
  );
  assert_eq!(ahead.state.local.version, UPDATED);
  assert_eq!(ahead.state.notice, sync::Notice::Ahead);

  let Ok(handheld) = publish(older, LAPTOP_EDIT);
  assert_eq!(handheld.local.version, UPDATED);
  let Ok(reopened) = Save::initialize(&handheld.local.version, None);
  let Ok(restarted) = Save::initialize(&BASE, Some(reopened.state));
  assert_eq!(restarted.state.head(), Ok(UPDATED));
  let Ok(head) = restarted.state.head();
  let Ok(bytes) = text(head.revision);
  assert_eq!(bytes, EDITED);

  let Ok(confirmed) = Sync::handle(
    ahead.state,
    sync::Event::Acknowledged {
      peer: HANDHELD,
      revision: V2,
    },
  );
  assert_eq!(confirmed.state.retention(), Ok(Retention::Releasable));
  let Ok(confirmed_copy) = temporary(confirmed.state, Protection::Free);
  let mut shelf = Hold {
    handheld: Some(Local {
      replica: Replica {
        version: UPDATED,
        ..SOURCE
      },
      ..RESPONSIBLE
    }),
    laptop: Some(confirmed_copy),
    laptop_bytes: Some(EDITED),
    catalogue: FILE_ID,
  };
  let candidate_copy = shelf.laptop.ok_or(Failure::Changed)?;
  let candidate = candidate_copy.under_pressure()?;
  reclaim(candidate).run(&mut shelf)?;
  assert_eq!(shelf.laptop_bytes, None);
  assert_eq!(shelf.catalogue, FILE_ID);
  assert_eq!(
    shelf.handheld.map(|held| held.replica.version),
    Some(UPDATED)
  );
  let Ok(retained) = text(V2);
  assert_eq!(retained, EDITED);
  Ok(())
}

#[test]
fn a_pin_or_a_missing_durable_copy_keeps_the_temporary_bytes() -> Result<(), Failure> {
  let Ok(edited) = acknowledge(LAPTOP_EDIT, V1, V1);
  let Ok(copy) = temporary(edited, Protection::Free);
  kept(copy, Failure::NotRetained)?;
  let Ok(bytes) = text(edited.local.version.revision);
  assert_eq!(bytes, EDITED);

  let Ok(releasable) = acknowledge(LAPTOP_EDIT, V2, V2);
  let Ok(pinned) = temporary(releasable, Protection::Pinned);
  kept(pinned, Failure::Protected)?;
  let Ok(retained) = text(releasable.local.version.revision);
  assert_eq!(retained, EDITED);
  Ok(())
}

#[test]
fn offline_edits_on_both_devices_stay_readable_in_either_reconnect_order() -> Result<(), Failure>
{
  let laptop_first = compare(LAPTOP_EDIT, HANDHELD_EDIT, HANDHELD)?;
  let handheld_second = compare(HANDHELD_EDIT, LAPTOP_EDIT, LAPTOP)?;
  let handheld_first = compare(HANDHELD_EDIT, LAPTOP_EDIT, LAPTOP)?;
  let laptop_second = compare(LAPTOP_EDIT, HANDHELD_EDIT, HANDHELD)?;
  assert_eq!(laptop_first.local, laptop_second.local);
  assert_eq!(handheld_second.local, handheld_first.local);
  assert_eq!(remote_of(laptop_first), Ok(V3));
  assert_eq!(remote_of(handheld_second), Ok(V2));
  let Ok(copy) = temporary(laptop_first, Protection::Free);
  assert_eq!(kept(copy, Failure::Protected), Ok(()));
  let Ok(remote) = temporary(handheld_second, Protection::Free);
  assert_eq!(kept(remote, Failure::Protected), Ok(()));
  let Ok(bytes) = text(laptop_first.local.version.revision);
  assert_eq!(bytes, EDITED);
  let Ok(remote_bytes) = text(handheld_second.local.version.revision);
  assert_eq!(remote_bytes, b"handheld");
  Ok(())
}

#[test]
fn a_recovered_move_keeps_the_file_identity_and_a_later_source_edit() {
  let Ok(mut books) = open_books(Outcome::Unknown);
  let Ok(pending) = transfer(MOVE, None, 1).run(&mut books);
  let Ok(done) = transfer(MOVE, Some(pending), 2).run(&mut books);
  assert_eq!(done, replication::State::Complete(MOVE));
  assert_eq!(books.handheld, None);
  assert_eq!(books.laptop_bytes, Some(NOTE));
  assert_eq!(books.catalogue, FILE_ID);
  assert_eq!(
    books.laptop.map(|copy| copy.replica.version.file),
    Some(FILE_ID)
  );

  let Ok(mut full) = open_books(Outcome::Refused(Failure::Full));
  let Ok(refused) = transfer(MOVE, None, 2).run(&mut full);
  assert_eq!(
    refused,
    replication::State::Refused(Step::Commit(MOVE), Failure::Full)
  );
  assert_eq!(full.handheld_bytes, Some(NOTE));
  assert_eq!(full.laptop, None);

  let Ok(mut edited) = open_books(Outcome::Confirmed);
  let Ok(committed) = transfer(MOVE, None, 1).run(&mut edited);
  edited.handheld = Some(Local {
    replica: Replica {
      generation: 2,
      ..SOURCE
    },
    ..RESPONSIBLE
  });
  let Ok(stopped) = transfer(MOVE, Some(committed), 2).run(&mut edited);
  assert_eq!(
    stopped,
    replication::State::Refused(Step::Release(MOVE), Failure::Changed)
  );
  assert_eq!(edited.handheld_bytes, Some(NOTE));
  assert_eq!(edited.catalogue, FILE_ID);
}

const BASE: Version = Version {
  file: FILE_ID,
  revision: V1,
};
const UPDATED: Version = Version {
  file: FILE_ID,
  revision: V2,
};
const ORIGINAL_LINE: Lineage = Lineage {
  version: BASE,
  parent: None,
};
const LAPTOP_EDIT: Lineage = Lineage {
  version: UPDATED,
  parent: Some(V1),
};
const HANDHELD_EDIT: Lineage = Lineage {
  version: Version {
    file: FILE_ID,
    revision: V3,
  },
  parent: Some(V1),
};

fn change(operation: u128, base: [u8; 32], revision: [u8; 32]) -> Result<Edit, Never> {
  Ok(Edit {
    operation: Operation(operation),
    base: Version {
      file: FILE_ID,
      revision: base,
    },
    revision,
  })
}

fn text(revision: [u8; 32]) -> Result<&'static [u8], Never> {
  Ok(match (revision == V1, revision == V2, revision == V3) {
    (true, false, false) => ORIGINAL,
    (false, true, false) => EDITED,
    (false, false, true) => b"handheld",
    (true, true, true)
    | (true, true, false)
    | (true, false, true)
    | (false, true, true)
    | (false, false, false) => b"",
  })
}

fn remember(page: Page, state: save::State, attempted: &'static [u8]) -> Result<Page, Never> {
  Ok(match state {
    save::State::Open {
      head,
      notice: save::Notice::Saved(saved),
    } => match Equality::from(saved == head) {
      Equality::Equal => Page { bytes: attempted },
      Equality::Unequal => page,
    },
    save::State::Open { .. }
    | save::State::Saving { .. }
    | save::State::Checking { .. }
    | save::State::Held { .. } => page,
  })
}

fn acknowledge(
  local: Lineage,
  confirmed: [u8; 32],
  revision: [u8; 32],
) -> Result<sync::State, Never> {
  let input = Input {
    local,
    confirmed,
    peer: HANDHELD,
  };
  let Ok(start) = Sync::initialize(&input, None);
  let Ok(done) = Sync::handle(
    start.state,
    sync::Event::Acknowledged {
      peer: HANDHELD,
      revision,
    },
  );

  Ok(done.state)
}

fn publish(local: Lineage, remote: Lineage) -> Result<sync::State, Never> {
  let input = Input {
    local,
    confirmed: local.version.revision,
    peer: LAPTOP,
  };
  let Ok(start) = Sync::initialize(&input, None);
  let Ok(due) = Sync::handle(start.state, sync::Event::Due(LAPTOP));
  let Ok(publishing) = Sync::handle(
    due.state,
    sync::Event::Heads {
      peer: LAPTOP,
      remote: Some(remote),
    },
  );
  let incoming = match publishing.effect {
    Some(sync::Action::Publish { incoming, .. }) => incoming,
    Some(
      sync::Action::Exchange { .. } | sync::Action::Trace { .. } | sync::Action::Inspect { .. },
    )
    | None => remote,
  };
  let Ok(done) = Sync::handle(
    publishing.state,
    sync::Event::Published {
      peer: LAPTOP,
      incoming,
    },
  );

  Ok(done.state)
}

fn compare(local: Lineage, remote: Lineage, peer: Device) -> Result<sync::State, Failure> {
  let input = Input {
    local,
    confirmed: V1,
    peer,
  };
  let Ok(start) = Sync::initialize(&input, None);
  let Ok(due) = Sync::handle(start.state, sync::Event::Due(peer));
  let Ok(done) = Sync::handle(
    due.state,
    sync::Event::Heads {
      peer,
      remote: Some(remote),
    },
  );

  match done.state.phase {
    Phase::Conflict(_) => Ok(done.state),
    Phase::Current
    | Phase::Comparing
    | Phase::Tracing(_)
    | Phase::Publishing(_)
    | Phase::Confirming(_)
    | Phase::Repair => Err(Failure::Changed),
  }
}

fn remote_of(state: sync::State) -> Result<[u8; 32], Failure> {
  match state.phase {
    Phase::Conflict(remote) => Ok(remote.version.revision),
    Phase::Current
    | Phase::Comparing
    | Phase::Tracing(_)
    | Phase::Publishing(_)
    | Phase::Confirming(_)
    | Phase::Repair => Err(Failure::Changed),
  }
}

fn kept(local: Local, reason: Failure) -> Result<(), Failure> {
  match local.under_pressure() {
    Err(got) => match Equality::from(got == reason) {
      Equality::Equal => Ok(()),
      Equality::Unequal => Err(got),
    },
    Ok(_) => Err(Failure::Changed),
  }
}

fn temporary(state: sync::State, requested: Protection) -> Result<Local, Never> {
  let replica = Replica {
    device: LAPTOP,
    version: state.local.version,
    generation: 2,
  };
  let protection = match state.phase {
    Phase::Conflict(_) => Protection::Conflict,
    Phase::Current
    | Phase::Comparing
    | Phase::Tracing(_)
    | Phase::Publishing(_)
    | Phase::Confirming(_)
    | Phase::Repair => requested,
  };
  let Ok(retention) = state.retention();
  let sync = match retention {
    Retention::Releasable => replication::Sync::RetainedBy(Replica {
      device: HANDHELD,
      version: state.local.version,
      generation: 1,
    }),
    Retention::Held => replication::Sync::Pending,
  };

  Ok(Local {
    replica,
    placement: Placement::Temporary,
    protection,
    sync,
  })
}

const SOURCE: Replica = Replica {
  device: HANDHELD,
  version: BASE,
  generation: 1,
};
const RESPONSIBLE: Local = Local {
  replica: SOURCE,
  placement: Placement::Responsible,
  protection: Protection::Free,
  sync: replication::Sync::Pending,
};
const MOVE: Transfer = Transfer {
  operation: Operation(8),
  grant: Grant(9),
  source: SOURCE,
  destination: LAPTOP,
  intent: Intent::Move,
};

struct Hold {
  handheld: Option<Local>,
  laptop: Option<Local>,
  laptop_bytes: Option<&'static [u8]>,
  catalogue: File,
}

impl Store for Hold {
  fn commit(&mut self, _plan: Transfer) -> Result<Outcome<Failure>, Never> {
    Ok(Outcome::Refused(Failure::Denied))
  }

  fn release(&mut self, _plan: Transfer) -> Result<Outcome<Failure>, Never> {
    Ok(Outcome::Refused(Failure::Denied))
  }

  fn inspect(&mut self, _step: Step<Transfer>) -> Result<Outcome<Failure>, Never> {
    Ok(Outcome::NotApplied)
  }

  fn reclaim(
    &mut self,
    candidate: console_program_contract::replication::Reclaim,
  ) -> Result<(), Failure> {
    let current = self.laptop.ok_or(Failure::Changed)?;
    let retained = self.handheld.ok_or(Failure::NotRetained)?;
    candidate.validate(current, retained)?;
    self.laptop = None;
    self.laptop_bytes = None;
    Ok(())
  }

  fn synchronize(&mut self, _local: Replica, _peer: Device) -> Result<Local, Failure> {
    Err(Failure::Offline)
  }
}

struct Books {
  handheld: Option<Local>,
  laptop: Option<Local>,
  handheld_bytes: Option<&'static [u8]>,
  laptop_bytes: Option<&'static [u8]>,
  receipt: Option<Transfer>,
  released: Option<Transfer>,
  reply: Outcome<Failure>,
  catalogue: File,
}

fn open_books(reply: Outcome<Failure>) -> Result<Books, Never> {
  Ok(Books {
    handheld: Some(RESPONSIBLE),
    laptop: None,
    handheld_bytes: Some(NOTE),
    laptop_bytes: None,
    receipt: None,
    released: None,
    reply,
    catalogue: FILE_ID,
  })
}

fn receipt_status(
  requested: Transfer,
  receipt: Option<Transfer>,
) -> Result<Outcome<Failure>, Never> {
  Ok(match receipt {
    Some(found) => match Equality::from(found == requested) {
      Equality::Equal => Outcome::Confirmed,
      Equality::Unequal => Outcome::Unknown,
    },
    None => Outcome::NotApplied,
  })
}

impl Store for Books {
  fn commit(&mut self, plan: Transfer) -> Result<Outcome<Failure>, Never> {
    match self.reply {
      Outcome::Confirmed | Outcome::Unknown => {}
      Outcome::Refused(_) | Outcome::NotApplied => return Ok(self.reply),
    }

    let placement = match plan.intent {
      Intent::Move => Placement::Responsible,
      Intent::KeepTemporarily => Placement::Temporary,
    };
    self.laptop = Some(Local {
      replica: Replica {
        device: plan.destination,
        version: plan.source.version,
        generation: 1,
      },
      placement,
      protection: Protection::Free,
      sync: replication::Sync::Pending,
    });
    self.laptop_bytes = self.handheld_bytes;
    self.receipt = Some(plan);
    Ok(self.reply)
  }

  fn release(&mut self, plan: Transfer) -> Result<Outcome<Failure>, Never> {
    let (source, destination) = match (self.handheld, self.laptop) {
      (Some(from), Some(to)) => (from, to),
      (None, _) | (_, None) => return Ok(Outcome::Refused(Failure::NotRetained)),
    };

    match plan.validate_release(source, destination) {
      Ok(()) => {
        self.handheld = None;
        self.handheld_bytes = None;
        self.released = Some(plan);
        Ok(Outcome::Confirmed)
      }
      Err(reason) => Ok(Outcome::Refused(reason)),
    }
  }

  fn inspect(&mut self, step: Step<Transfer>) -> Result<Outcome<Failure>, Never> {
    match step {
      Step::Commit(plan) => receipt_status(plan, self.receipt),
      Step::Release(plan) => receipt_status(plan, self.released),
    }
  }

  fn reclaim(
    &mut self,
    _candidate: console_program_contract::replication::Reclaim,
  ) -> Result<(), Failure> {
    Err(Failure::Denied)
  }

  fn synchronize(&mut self, _local: Replica, _peer: Device) -> Result<Local, Failure> {
    Err(Failure::Offline)
  }
}

const NOTES_PERMIT: Permit = Permit {
  app: READER,
  collection: NOTES,
  grant: NOTES_GRANT,
};

fn sharing_notes() -> Result<sharing::State<4>, Never> {
  let Ok(turn) = Gate::<4>::initialize(&(), None);
  let Ok(discovered) = scope_step(turn.state, sharing::Event::Discover);
  let Ok(paired) = scope_step(discovered, sharing::Event::Confirm);
  scope_step(paired, sharing::Event::Share(NOTES_PERMIT))
}

fn scope_step(
  state: sharing::State<4>,
  event: sharing::Event,
) -> Result<sharing::State<4>, Never> {
  let Ok(turn) = Gate::<4>::handle(state, event);

  Ok(turn.state)
}

#[test]
fn reconnect_waits_for_the_grant_covering_the_queued_write() {
  let Ok(state) = sharing_notes();
  let photos = Permit {
    collection: PHOTOS,
    grant: Grant(5),
    ..NOTES_PERMIT
  };
  let Ok(both) = scope_step(state, sharing::Event::Share(photos));
  let Ok(disconnected) = scope_step(both, sharing::Event::Disconnect);
  let write = Write {
    app: READER,
    collection: NOTES,
    operation: Operation(13),
  };
  let Ok(offline) = scope_step(disconnected, sharing::Event::Enqueue(write));
  let Ok(checking) = scope_step(offline, sharing::Event::Reconnect);

  for reply in [
    Freshness::Live(photos.grant),
    Freshness::Revoked(photos.grant),
  ] {
    let Ok(other) = Gate::<4>::handle(checking, sharing::Event::Scope(reply));
    assert_eq!(other.effect, None);
    assert_eq!(other.state.link(), Ok(Link::Checking));
    let Ok(blocked) = Gate::<4>::handle(other.state, sharing::Event::Dispatch);
    assert_eq!(blocked.effect, None);
    assert_eq!(blocked.state.queued(), Ok(Some(write)));

    let Ok(live) = scope_step(
      blocked.state,
      sharing::Event::Scope(Freshness::Live(NOTES_GRANT)),
    );
    let Ok(sent) = Gate::<4>::handle(live, sharing::Event::Dispatch);
    assert_eq!(sent.effect, Some(sharing::Action::Release(write.operation)));
    assert_eq!(sent.state.queued(), Ok(None));
  }
}

#[test]
fn a_missing_receipt_matters_only_after_a_lost_publication_to_that_peer() {
  let input = Input {
    local: ORIGINAL_LINE,
    confirmed: V1,
    peer: LAPTOP,
  };
  let Ok(start) = Sync::initialize(&input, None);
  let Ok(due) = Sync::handle(start.state, sync::Event::Due(LAPTOP));
  let Ok(publishing) = Sync::handle(
    due.state,
    sync::Event::Heads {
      peer: LAPTOP,
      remote: Some(LAPTOP_EDIT),
    },
  );
  assert_eq!(publishing.state.phase, Phase::Publishing(LAPTOP_EDIT));
  let Ok(early) = Sync::handle(publishing.state, sync::Event::Missing(LAPTOP));
  assert_eq!(early.state, publishing.state);
  assert_eq!(early.effect, None);

  let Ok(lost) = Sync::handle(early.state, sync::Event::Lost(LAPTOP));
  assert_eq!(lost.state.phase, Phase::Confirming(LAPTOP_EDIT));
  assert_eq!(
    lost.effect,
    Some(sync::Action::Inspect {
      peer: LAPTOP,
      incoming: LAPTOP_EDIT,
    })
  );
  let Ok(foreign) = Sync::handle(lost.state, sync::Event::Missing(HANDHELD));
  assert_eq!(foreign.state, lost.state);
  assert_eq!(foreign.effect, None);
  let Ok(missing) = Sync::handle(foreign.state, sync::Event::Missing(LAPTOP));
  let Ok(refused) = Sync::handle(publishing.state, sync::Event::Rejected { peer: LAPTOP });
  assert_eq!(missing, refused);
  assert_eq!(missing.state.phase, Phase::Current);
  assert_eq!(missing.state.local, ORIGINAL_LINE);
  assert_eq!(missing.state.notice, sync::Notice::Ahead);
  assert_eq!(missing.effect, None);
}

#[test]
fn restarting_sync_uses_the_current_edit_and_the_requested_peer() {
  let base = Input {
    local: ORIGINAL_LINE,
    confirmed: V1,
    peer: LAPTOP,
  };
  let Ok(start) = Sync::initialize(&base, None);
  let Ok(saved) = Sync::handle(start.state, sync::Event::Due(LAPTOP));
  let edited = Input {
    local: LAPTOP_EDIT,
    ..base
  };
  let Ok(reopened) = Sync::initialize(&edited, Some(saved.state));
  assert_eq!(reopened.state.local, LAPTOP_EDIT);
  assert_eq!(reopened.state.retention(), Ok(Retention::Held));

  let Ok(confirmed) = acknowledge(LAPTOP_EDIT, V2, V2);
  let Ok(switched) = Sync::initialize(&edited, Some(confirmed));
  assert_eq!(switched.state.retention(), Ok(Retention::Held));
  let Ok(due) = Sync::handle(switched.state, sync::Event::Due(LAPTOP));
  assert_eq!(
    due.effect,
    Some(sync::Action::Exchange {
      peer: LAPTOP,
      local: LAPTOP_EDIT
    })
  );
}

#[test]
fn skipped_revisions_require_verified_history_in_both_directions() {
  let latest = Lineage {
    parent: Some(V2),
    ..HANDHELD_EDIT
  };

  for (local, remote) in [(ORIGINAL_LINE, latest), (latest, ORIGINAL_LINE)] {
    let input = Input {
      local,
      peer: LAPTOP,
      confirmed: V1,
    };
    let Ok(start) = Sync::initialize(&input, None);
    let Ok(due) = Sync::handle(start.state, sync::Event::Due(LAPTOP));
    let Ok(trace) = Sync::handle(
      due.state,
      sync::Event::Heads {
        peer: LAPTOP,
        remote: Some(remote),
      },
    );
    assert_eq!(
      trace.effect,
      Some(sync::Action::Trace {
        peer: LAPTOP,
        local,
        remote
      })
    );
    let Ok(resumed) = Sync::initialize(&input, Some(trace.state));
    assert_eq!(resumed.effect, trace.effect);
    let Ok(missing) = sync::History::compare(LAPTOP, local, remote, &[], &[]);
    let Ok(repair) = Sync::handle(trace.state, sync::Event::Traced(missing));
    assert_eq!(repair.state.retention(), Ok(Retention::Held));
    let Ok(retry) = Sync::handle(repair.state, sync::Event::Due(LAPTOP));
    assert_eq!(retry.effect, due.effect);

    let Ok(other) =
      sync::History::compare(HANDHELD, local, remote, &[LAPTOP_EDIT], &[LAPTOP_EDIT]);
    let Ok(ignored) = Sync::handle(trace.state, sync::Event::Traced(other));
    assert_eq!(ignored.state, trace.state);
    let Ok(history) =
      sync::History::compare(LAPTOP, local, remote, &[LAPTOP_EDIT], &[LAPTOP_EDIT]);
    let Ok(done) = Sync::handle(trace.state, sync::Event::Traced(history));

    match Equality::from(local == ORIGINAL_LINE) {
      Equality::Equal => assert_eq!(
        done.effect,
        Some(sync::Action::Publish {
          expected: BASE,
          incoming: latest,
          peer: LAPTOP,
        })
      ),
      Equality::Unequal => {
        assert_eq!(done.state.notice, sync::Notice::Ahead);
        assert_eq!(done.state.local, latest);
        assert_eq!(done.effect, None);
      }
    }
  }
}
