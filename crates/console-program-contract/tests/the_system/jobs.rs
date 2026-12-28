use super::network::{FIRST, SECOND};
use console_core_effect::portable::Effect;
use console_core_state_machine::sequence::{Completion, Sequence, State};
use console_core_state_machine::{Never, SingleEffectMachine};
use console_program_contract::services::identity::{Generation, Grant, Operation};
use console_program_contract::services::work::{
  self, Assignment, Attempt, Dispatch, Failure, Outcome, Publication, Publisher, Publishing,
  Receipt, Reply,
};

const JOB: Operation = Operation(66);
const INITIAL: Attempt = Attempt {
  worker: FIRST.device,
  generation: Generation(1),
  inputs: Grant(10),
  budget: Grant(11),
};
const REPLACEMENT: Attempt = Attempt {
  worker: SECOND.device,
  generation: Generation(2),
  inputs: Grant(12),
  budget: Grant(13),
};
const RESULT: Publication = Publication {
  operation: Operation(67),
  destination: Grant(14),
  output: Grant(15),
};

struct Queue {
  published: Vec<Publication>,
}

impl Dispatch for Queue {
  fn assign(&mut self, operation: Operation) -> Result<Assignment, Failure> {
    (operation == JOB).then_some(()).ok_or(Failure::Denied)?;
    Ok(Assignment {
      attempt: INITIAL,
      publication: RESULT.operation,
      destination: RESULT.destination,
    })
  }

  fn execute(&mut self, _: Operation, attempt: Attempt) -> Result<Reply, Never> {
    Ok(match attempt {
      INITIAL => Reply::Reassigned(REPLACEMENT),
      REPLACEMENT => Reply::Verified(RESULT.output),
      Attempt { .. } => Reply::Failed(Failure::Denied),
    })
  }
}

impl Publisher for Queue {
  fn publish(&mut self, publication: Publication) -> Result<Receipt, Never> {
    self.published.push(publication);
    Ok(Receipt::Unknown)
  }

  fn receipt(&mut self, publication: Publication) -> Result<Receipt, Never> {
    Ok(
      match (self.published.last(), self.published.contains(&publication)) {
        (Some(_), true) => Receipt::Confirmed,
        (Some(_), false) => Receipt::Unknown,
        (None, _) => Receipt::NotApplied,
      },
    )
  }
}

#[test]
fn losing_a_worker_and_a_publication_reply_still_publishes_only_the_replacement_result()
-> Result<(), Failure> {
  let mut queue = Queue {
    published: Vec::new(),
  };
  let request = work::assign(JOB).run(&mut queue)?;
  let Ok(first) = Sequence::initialize(&request, None);
  let Ok(lost) = work::execute(request).run(&mut queue);
  let Ok(reassigned) = Sequence::handle(first.state, lost);
  let next = reassigned.effect.ok_or(Failure::Unavailable)?;
  assert_eq!(next.stage.attempt, REPLACEMENT);

  let late = Completion {
    request,
    reply: Reply::Verified(Grant(16)),
  };
  let Ok(ignored) = Sequence::handle(reassigned.state, late);
  assert_eq!(ignored.state, State::Pending(next));
  assert_eq!(ignored.effect, None);
  let Ok(done) = work::dispatch(request, Some(ignored.state), 1).run(&mut queue);
  let publication = match done {
    State::Finished(JOB, Outcome::Publish(publication)) => publication,
    State::Finished(..) | State::Pending(_) | State::MismatchedOperation => {
      return Err(Failure::InvalidOutput);
    }
  };

  let Ok(pending) = work::publish(publication, None, 1).run(&mut queue);
  let Ok(confirmed) = work::publish(publication, Some(pending), 1).run(&mut queue);
  assert_eq!(confirmed, Publishing::Complete(RESULT));
  assert_eq!(queue.published, [RESULT]);
  Ok(())
}
