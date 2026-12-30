//! Pull one effect at a time from a machine without copying its state.

use console_core_effect_pull::{Pull, Take};
use console_core_state_machine::{
  Never, SingleEffectMachine, SingleTransition, portable::Effect,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Update<Progress, State> {
  Progress(Progress),
  Finished(State),
}

#[doc = "Owns the next unexecuted turn. Each pull runs at most one effect and"]
#[doc = "projects only the progress the consumer needs. The last pull with data"]
#[doc = "transfers the settled state exactly once, including for a silent start."]
#[doc = "Stopping a pump retains the next effect. Drop the stream to cancel it."]
#[doc = "A sink failure consumes that update. Resuming runs the next effect once,"]
#[doc = "so a provider failure that needs a retry belongs in the machine's reply."]
pub struct Machine<M: SingleEffectMachine, Interpret, Project> {
  pending: Option<SingleTransition<M::State, M::Effect>>,
  interpret: Interpret,
  project: Project,
}

impl<M: SingleEffectMachine, Interpret, Project> Machine<M, Interpret, Project> {
  pub fn new(
    turn: SingleTransition<M::State, M::Effect>,
    interpret: Interpret,
    project: Project,
  ) -> Result<Self, Never> {
    Ok(Self {
      pending: Some(turn),
      interpret,
      project,
    })
  }
}

impl<M, Interpret, Project, R, Work, Progress> Pull<R> for Machine<M, Interpret, Project>
where
  M: SingleEffectMachine,
  Interpret: Fn(M::Effect) -> Work,
  Work: Effect<M::Request, Never, R>,
  Project: FnMut(&M::State) -> Result<Progress, Never>,
{
  type Item = Update<Progress, M::State>;
  type Error = Never;

  fn pull(&mut self) -> impl Effect<Take<Self::Item>, Never, R> {
    move |services: &mut R| {
      let turn = match self.pending.take() {
        Some(turn) => turn,
        None => return Ok(Take::End),
      };

      match M::resume(turn, 1, &self.interpret).run(services) {
        Ok(done) => Ok(Take::Item(Update::Finished(done))),
        Err(next) => {
          let Ok(value) = (self.project)(&next.state);
          self.pending = Some(next);
          Ok(Take::Item(Update::Progress(value)))
        }
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Demand, Failure, Stop, pump};
  use console_core_state_machine::identity::Operation;
  use console_core_state_machine::sequence::{Completion, Issued, Next, Sequence, Stage, State};
  use console_core_state_machine::{EffectDependencies, Service};

  #[derive(Clone, Copy, Debug, Eq, PartialEq)]
  enum Read {
    First,
    Last,
  }

  impl EffectDependencies for Read {
    fn services(&self) -> Result<&'static [Service], Never> {
      Ok(&[])
    }
  }

  impl Stage for Read {
    type Reply = ();
    type Output = ();

    fn advance(self, (): ()) -> Result<Next<Self, ()>, Never> {
      Ok(match self {
        Self::First => Next::Run(Self::Last),
        Self::Last => Next::Finish(()),
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  fn perform(request: Issued<Read>) -> impl Effect<Completion<Read, ()>, Never, Option<Read>> {
    move |last: &mut Option<Read>| {
      *last = Some(request.stage);
      Ok(Completion { request, reply: () })
    }
  }

  #[test]
  fn restoring_a_finished_sequence_transfers_its_state_without_a_read() {
    let first = Issued {
      operation: Operation(2),
      stage: Read::First,
    };
    let finished = State::Finished(first.operation, ());
    let Ok(turn) = Sequence::initialize(&first, Some(finished));
    let Ok(mut source) =
      Machine::<Sequence<Read>, _, _>::new(turn, perform, |_: &State<Read, ()>| Ok(()));
    let mut last = None;
    assert_eq!(
      source.pull().run(&mut last),
      Ok(Take::Item(Update::Finished(finished)))
    );
    assert_eq!(source.pull().run(&mut last), Ok(Take::End));
    assert_eq!(last, None);
  }

  #[test]
  fn a_failed_progress_delivery_neither_runs_ahead_nor_repeats_a_read() {
    #[derive(Debug, PartialEq, Eq)]
    struct Closed;

    let first = Issued {
      operation: Operation(3),
      stage: Read::First,
    };
    let Ok(turn) = Sequence::initialize(&first, None);
    let Ok(mut source) =
      Machine::<Sequence<Read>, _, _>::new(turn, perform, |state: &State<Read, ()>| Ok(*state));
    let next = Issued {
      stage: Read::Last,
      ..first
    };
    let mut reject = |item, _: &mut Option<Read>| {
      assert_eq!(item, Update::Progress(State::Pending(next)));
      Err(Closed)
    };
    let mut last = None;
    assert_eq!(
      pump(&mut source, &mut reject, 2).run(&mut last),
      Err(Failure::Write(Closed))
    );
    assert_eq!(last, Some(Read::First));
    assert_eq!(
      source.pull().run(&mut last),
      Ok(Take::Item(Update::Finished(State::Finished(
        first.operation,
        ()
      ))))
    );
    assert_eq!(last, Some(Read::Last));
  }

  #[test]
  fn progress_stops_before_the_next_effect_and_resume_settles_once() {
    let first = Issued {
      operation: Operation(1),
      stage: Read::First,
    };
    let Ok(turn) = Sequence::initialize(&first, None);
    let Ok(mut source) =
      Machine::<Sequence<Read>, _, _>::new(turn, perform, |_: &State<Read, ()>| Ok(()));
    let mut last = None;
    let mut pause = |item, _: &mut Option<Read>| {
      assert_eq!(item, Update::Progress(()));
      Ok::<_, Never>(Demand::Stop)
    };
    drop(source.pull());
    assert_eq!(
      pump(&mut source, &mut pause, 0).run(&mut last),
      Ok(Stop::Budget)
    );
    assert_eq!(last, None);
    assert_eq!(
      pump(&mut source, &mut pause, 2).run(&mut last),
      Ok(Stop::Sink)
    );
    assert_eq!(last, Some(Read::First));
    assert_eq!(
      source.pull().run(&mut last),
      Ok(Take::Item(Update::Finished(State::Finished(
        Operation(1),
        ()
      ))))
    );
    assert_eq!(last, Some(Read::Last));
    assert_eq!(source.pull().run(&mut last), Ok(Take::End));
    assert_eq!(source.pull().run(&mut last), Ok(Take::End));
  }
}
