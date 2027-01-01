//! Drive the public portable contracts without a clock, runtime or host process.

use console_core_effect::{
  persistence::{self, Failure, Store, Stored},
  portable::Effect,
  testing::{Denied, Memory},
  worker::{Assignment, Attempt, Outcome, Reply},
  workflow::{self, Completion, Fault, Issued, Operation, Progress, State},
};
use console_core_state_machine::identity::{Device, Generation, Grant};

const JOB: Issued<Assignment> = Issued {
  operation: Operation(1),
  stage: Assignment {
    attempt: Attempt {
      worker: Device(2),
      generation: Generation(3),
      inputs: Grant(4),
      budget: Grant(5),
    },
    publication: Operation(6),
    destination: Grant(7),
  },
};

type Job = Progress<Assignment>;
type Response = Completion<Assignment, Reply>;

struct Host {
  records: Memory<Operation, Job>,
  receipt: Option<Response>,
}

impl Store<Operation, Job> for Host {
  type Error = Denied;

  fn read(&mut self, key: &Operation) -> Result<Option<Stored<Job>>, Denied> {
    self.records.read(key)
  }

  fn replace(
    &mut self,
    key: &Operation,
    previous: Option<u64>,
    value: Job,
  ) -> Result<(), Failure<Denied>> {
    self.records.replace(key, previous, value)
  }
}

#[derive(Debug, PartialEq, Eq)]
enum Dispatch {
  Unacknowledged,
  Denied,
}

#[must_use]
fn execute(request: Issued<Assignment>) -> impl Effect<Response, Dispatch, Host> {
  move |host: &mut Host| {
    let snapshot = host
      .read(&request.operation)
      .map_err(|Denied| Dispatch::Denied)?;
    assert_eq!(
      snapshot.map(|saved| saved.value),
      Some(State::Pending(request))
    );

    match host.receipt {
      Some(saved) => Ok(saved),
      None => {
        host.receipt = Some(Completion {
          request,
          reply: Reply::Verified(Grant(8)),
        });
        Err(Dispatch::Unacknowledged)
      }
    }
  }
}

#[test]
fn a_full_checkpoint_refuses_dispatch_before_creating_a_receipt() {
  let pending = Stored {
    revision: u64::MAX,
    value: State::Pending(JOB),
  };
  let Ok(records) = Memory::restored(JOB.operation, pending);
  let mut host = Host {
    records,
    receipt: None,
  };
  assert_eq!(
    workflow::step(JOB, execute).run(&mut host),
    Err(Fault::Storage(Failure::Exhausted))
  );
  assert_eq!(host.receipt, None);
  assert_eq!(host.read(&JOB.operation), Ok(Some(pending)));
  assert_eq!(
    host.replace(
      &JOB.operation,
      Some(pending.revision),
      State::MismatchedOperation
    ),
    Err(Failure::Exhausted)
  );
  assert_eq!(host.read(&JOB.operation), Ok(Some(pending)));
}

#[test]
fn the_receipt_survives_an_unacknowledged_attempt() {
  let Ok(records) = Memory::empty(JOB.operation);
  let mut host = Host {
    records,
    receipt: None,
  };
  drop(workflow::step(JOB, execute));
  assert_eq!(host.read(&JOB.operation), Ok(None));
  assert_eq!(
    workflow::step(JOB, execute).run(&mut host),
    Ok(State::Pending(JOB))
  );
  assert_eq!(host.receipt, None);
  assert_eq!(
    workflow::step(JOB, execute).run(&mut host),
    Err(Fault::Dispatch(Dispatch::Unacknowledged))
  );
  assert_eq!(
    host.read(&JOB.operation),
    Ok(Some(Stored {
      revision: 1,
      value: State::Pending(JOB)
    }))
  );
  let settled = State::Finished(
    JOB.operation,
    Outcome::Publish(console_core_effect::worker::Publication {
      operation: JOB.stage.publication,
      destination: JOB.stage.destination,
      output: Grant(8),
    }),
  );
  assert_eq!(workflow::step(JOB, execute).run(&mut host), Ok(settled));
  host.receipt = None;
  assert_eq!(workflow::step(JOB, execute).run(&mut host), Ok(settled));
  assert_eq!(host.receipt, None);
  assert_eq!(
    host.read(&JOB.operation),
    Ok(Some(Stored {
      revision: 2,
      value: settled
    }))
  );
}

#[test]
fn stale_completion_and_corrupted_identity_cannot_advance_a_job() {
  let Ok(records) = Memory::empty(JOB.operation);
  let other = Issued {
    operation: Operation(90),
    ..JOB
  };
  let mut host = Host {
    records,
    receipt: Some(Completion {
      request: other,
      reply: Reply::Withdrawn,
    }),
  };
  let turn = || workflow::step(JOB, execute);
  assert_eq!(turn().run(&mut host), Ok(State::Pending(JOB)));
  assert_eq!(turn().run(&mut host), Err(Fault::StaleReply));
  assert_eq!(
    host.replace(&JOB.operation, Some(1), State::Pending(other)),
    Ok(())
  );
  assert_eq!(turn().run(&mut host), Err(Fault::MismatchedOperation));
  assert_eq!(
    host.read(&JOB.operation),
    Ok(Some(Stored {
      revision: 2,
      value: State::Pending(other)
    }))
  );
}

#[test]
fn withdrawal_is_terminal_and_revocation_also_blocks_completed_results() {
  let Ok(records) = Memory::empty(JOB.operation);
  let mut host = Host {
    records,
    receipt: Some(Completion {
      request: JOB,
      reply: Reply::Withdrawn,
    }),
  };
  assert_eq!(
    workflow::step(JOB, execute).run(&mut host),
    Ok(State::Pending(JOB))
  );
  assert_eq!(
    workflow::step(JOB, execute).run(&mut host),
    Ok(State::Finished(JOB.operation, Outcome::Withdrawn))
  );
  let pending = workflow::step(JOB, execute);
  assert_eq!(host.records.revoke(&JOB.operation), Ok(()));
  assert_eq!(
    pending.run(&mut host),
    Err(Fault::Storage(Failure::Provider(Denied)))
  );
}

#[test]
fn stale_writers_and_revoked_writers_preserve_the_other_slot() {
  let Ok(mut records) = Memory::granted([1_u8, 2]);
  assert_eq!(
    persistence::commit(&1, None, 10_u8).run(&mut records),
    Ok(())
  );
  assert_eq!(
    persistence::commit(&1, None, 90).run(&mut records),
    Err(Failure::Conflict)
  );
  assert_eq!(persistence::commit(&2, None, 11).run(&mut records), Ok(()));
  let write = persistence::commit(&2, Some(1), 88);
  assert_eq!(records.revoke(&2), Ok(()));
  assert_eq!(write.run(&mut records), Err(Failure::Provider(Denied)));
  assert_eq!(
    persistence::load(&1).run(&mut records),
    Ok(Some(Stored {
      revision: 1,
      value: 10
    }))
  );
  assert_eq!(
    persistence::load(&3).run(&mut records),
    Err(Failure::Provider(Denied))
  );
}

#[test]
fn the_previous_worker_cannot_settle_its_replacement() {
  let Ok(records) = Memory::empty(JOB.operation);
  let replacement = Attempt {
    worker: Device(9),
    generation: Generation(10),
    ..JOB.stage.attempt
  };
  let mut host = Host {
    records,
    receipt: Some(Completion {
      request: JOB,
      reply: Reply::Reassigned(replacement),
    }),
  };
  let replaced = Issued {
    stage: Assignment {
      attempt: replacement,
      ..JOB.stage
    },
    ..JOB
  };
  let turn = || workflow::step(JOB, execute);
  assert_eq!(turn().run(&mut host), Ok(State::Pending(JOB)));
  assert_eq!(turn().run(&mut host), Ok(State::Pending(replaced)));
  assert_eq!(turn().run(&mut host), Err(Fault::StaleReply));
  assert_eq!(
    host.read(&JOB.operation),
    Ok(Some(Stored {
      revision: 2,
      value: State::Pending(replaced),
    }))
  );
  host.receipt = Some(Completion {
    request: replaced,
    reply: Reply::Withdrawn,
  });
  assert_eq!(
    turn().run(&mut host),
    Ok(State::Finished(JOB.operation, Outcome::Withdrawn))
  );
}

#[test]
fn a_concurrent_withdrawal_wins_the_checkpoint_race() {
  let Ok(records) = Memory::empty(JOB.operation);
  let mut host = Host {
    records,
    receipt: None,
  };
  let cancelled = State::Finished(JOB.operation, Outcome::Withdrawn);
  let race = workflow::step(JOB, |request| {
    move |participant: &mut Host| {
      participant.replace(&request.operation, Some(1), cancelled)?;
      Ok::<_, Failure<Denied>>(Completion {
        request,
        reply: Reply::Verified(Grant(8)),
      })
    }
  });
  assert_eq!(
    workflow::step(JOB, execute).run(&mut host),
    Ok(State::Pending(JOB))
  );
  assert_eq!(race.run(&mut host), Err(Fault::Storage(Failure::Conflict)));
  assert_eq!(workflow::step(JOB, execute).run(&mut host), Ok(cancelled));
  assert_eq!(host.receipt, None);
}
