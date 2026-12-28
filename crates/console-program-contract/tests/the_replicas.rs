use console_core_effect::portable::Effect;
use console_core_state_machine::{Never, SingleEffectMachine};
use console_program_contract::replication::{
  Action, Device, Failure, File, Handoff, Intent, Local, Operation, Outcome, Placement,
  Protection, Replica, Reply, State, Step, Store, Sync, Transfer, Version, reclaim, synchronize,
  transfer,
};
use console_program_contract::services::Grant;

const HANDHELD: Device = Device(1);
const LAPTOP: Device = Device(2);
const ORIGINAL: Replica = Replica {
  device: HANDHELD,
  version: Version {
    file: File {
      namespace: 7,
      identity: [3; 16],
    },
    revision: [4; 32],
  },
  generation: 1,
};
const OWNER: Local = Local {
  replica: ORIGINAL,
  placement: Placement::Responsible,
  protection: Protection::Free,
  sync: Sync::Pending,
};
const COPY: Local = Local {
  replica: Replica {
    device: LAPTOP,
    ..ORIGINAL
  },
  placement: Placement::Temporary,
  sync: Sync::RetainedBy(ORIGINAL),
  ..OWNER
};
const MOVE: Transfer = Transfer {
  operation: Operation(8),
  grant: Grant(9),
  source: ORIGINAL,
  destination: LAPTOP,
  intent: Intent::Move,
};
const TEMPORARY: Transfer = Transfer {
  intent: Intent::KeepTemporarily,
  ..MOVE
};

struct Pair {
  handheld: Option<Local>,
  laptop: Option<Local>,
  receipt: Option<Transfer>,
  released: Option<Transfer>,
  reply: Outcome<Failure>,
}

const PAIRED: Pair = Pair {
  handheld: Some(OWNER),
  laptop: None,
  receipt: None,
  released: None,
  reply: Outcome::Confirmed,
};

impl Store for Pair {
  fn commit(&mut self, plan: Transfer) -> Result<Outcome<Failure>, Never> {
    match self.reply {
      Outcome::Confirmed | Outcome::Unknown => {}
      Outcome::Refused(_) | Outcome::NotApplied => return Ok(self.reply),
    }

    self.laptop = Some(match plan.intent {
      Intent::KeepTemporarily => COPY,
      Intent::Move => Local {
        placement: Placement::Responsible,
        ..COPY
      },
    });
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
        self.released = Some(plan);
        Ok(Outcome::Confirmed)
      }
      Err(reason) => Ok(Outcome::Refused(reason)),
    }
  }

  fn inspect(&mut self, step: Step<Transfer>) -> Result<Outcome<Failure>, Never> {
    let (requested, receipt) = match step {
      Step::Commit(plan) => (plan, self.receipt),
      Step::Release(plan) => (plan, self.released),
    };

    Ok(match (receipt, receipt == Some(requested)) {
      (Some(_), true) => Outcome::Confirmed,
      (Some(_), false) => Outcome::Unknown,
      (None, _) => Outcome::NotApplied,
    })
  }

  fn reclaim(
    &mut self,
    candidate: console_program_contract::replication::Reclaim,
  ) -> Result<(), Failure> {
    let current = self.laptop.ok_or(Failure::Changed)?;
    let retained = self.handheld.ok_or(Failure::NotRetained)?;
    candidate.validate(current, retained)?;

    self.laptop = None;
    Ok(())
  }

  fn synchronize(&mut self, local: Replica, peer: Device) -> Result<Local, Failure> {
    let edited = self.laptop.ok_or(Failure::Changed)?;
    let remote = self.handheld.ok_or(Failure::Offline)?;

    match (edited.replica == local, remote.replica.device == peer) {
      (true, true) => {}
      (false, _) | (true, false) => return Err(Failure::Changed),
    }

    let stored = Replica {
      version: local.version,
      ..remote.replica
    };
    let confirmed = Local {
      sync: Sync::RetainedBy(stored),
      ..edited
    };
    self.handheld = Some(Local {
      replica: stored,
      ..remote
    });
    self.laptop = Some(confirmed);
    Ok(confirmed)
  }
}

#[test]
fn space_pressure_waits_for_the_edited_version_to_reach_the_other_device() -> Result<(), Failure>
{
  let mut pair = PAIRED;
  let Ok(done) = transfer(TEMPORARY, None, 1).run(&mut pair);
  assert_eq!(done, State::Complete(TEMPORARY));
  assert_eq!(pair.handheld, Some(OWNER));
  assert_eq!(pair.laptop, Some(COPY));

  let candidate = COPY.under_pressure()?;
  let version = Version {
    revision: [5; 32],
    ..ORIGINAL.version
  };
  let local = Replica {
    version,
    generation: 2,
    ..COPY.replica
  };
  let edited = Local {
    replica: local,
    ..COPY
  };
  pair.laptop = Some(edited);
  assert_eq!(reclaim(candidate).run(&mut pair), Err(Failure::NotRetained));
  assert_eq!(pair.laptop, Some(edited));

  let synced = synchronize(local, HANDHELD).run(&mut pair)?;
  assert_eq!(reclaim(candidate).run(&mut pair), Err(Failure::Changed));
  let eligible = synced.under_pressure()?;
  reclaim(eligible).run(&mut pair)?;

  assert_eq!(pair.laptop, None);
  assert_eq!(
    pair.handheld.map(|copy| copy.replica.version),
    Some(version)
  );
  Ok(())
}

#[test]
fn a_late_pin_or_loss_of_responsibility_invalidates_the_candidate() -> Result<(), Failure> {
  let candidate = COPY.under_pressure()?;
  let pinned = Local {
    protection: Protection::Pinned,
    ..COPY
  };
  let mut pair = Pair {
    laptop: Some(pinned),
    ..PAIRED
  };
  assert_eq!(reclaim(candidate).run(&mut pair), Err(Failure::Protected));
  assert_eq!(pair.laptop, Some(pinned));
  pair.laptop = Some(COPY);
  pair.handheld = Some(Local {
    placement: Placement::Temporary,
    ..OWNER
  });
  assert_eq!(reclaim(candidate).run(&mut pair), Err(Failure::NotRetained));
  pair.handheld = None;
  assert_eq!(reclaim(candidate).run(&mut pair), Err(Failure::NotRetained));
  assert_eq!(pair.laptop, Some(COPY));
  Ok(())
}

#[test]
fn a_move_recovers_the_receipt_before_releasing_the_original() {
  let mut pair = Pair {
    reply: Outcome::Unknown,
    ..PAIRED
  };
  let Ok(pending) = transfer(MOVE, None, 1).run(&mut pair);
  assert_eq!(pending, State::Pending(Action::Inspect(Step::Commit(MOVE))));
  assert_eq!(pair.handheld, Some(OWNER));

  pair.reply = Outcome::Refused(Failure::Full);
  let Ok(done) = transfer(MOVE, Some(pending), 2).run(&mut pair);
  assert_eq!(done, State::Complete(MOVE));
  assert_eq!(pair.handheld, None);
  assert_eq!(
    pair.laptop.map(|copy| copy.placement),
    Some(Placement::Responsible)
  );
}

#[test]
fn a_full_destination_or_changed_source_keeps_the_original() {
  let mut full = Pair {
    reply: Outcome::Refused(Failure::Full),
    ..PAIRED
  };
  let Ok(failed) = transfer(MOVE, None, 2).run(&mut full);
  assert_eq!(failed, State::Refused(Step::Commit(MOVE), Failure::Full));
  assert_eq!(full.handheld, Some(OWNER));

  let mut pair = PAIRED;
  let Ok(pending) = transfer(MOVE, None, 1).run(&mut pair);
  let edited = Local {
    replica: Replica {
      generation: 2,
      ..ORIGINAL
    },
    ..OWNER
  };
  pair.handheld = Some(edited);
  let Ok(stopped) = transfer(MOVE, Some(pending), 2).run(&mut pair);
  assert_eq!(
    stopped,
    State::Refused(Step::Release(MOVE), Failure::Changed)
  );
  assert_eq!(pair.handheld, Some(edited));
}

#[test]
fn a_receipt_from_another_move_cannot_release_a_source() {
  let other = Transfer {
    operation: Operation(11),
    ..MOVE
  };
  let Ok(first) = Handoff::initialize(&MOVE, None);
  let stale = Reply {
    action: Action::Apply(Step::Commit(other)),
    outcome: Outcome::Confirmed,
  };
  let Ok(ignored) = Handoff::handle(first.state, stale);
  assert_eq!(ignored.state, first.state);
  assert_eq!(ignored.effect, None);
  let Ok(restarted) = Handoff::initialize(&other, Some(ignored.state));
  assert_eq!(restarted.state, State::MismatchedPlan);
  assert_eq!(restarted.effect, None);
}
