use console_core_state_machine::identity::Tagged;
use console_core_state_machine::latest::{Effect, Latest, Request, State};
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};

#[derive(Debug, PartialEq, Eq)]
struct Render(u8);

impl EffectDependencies for Render {
  fn services(&self) -> Result<&'static [Service], console_core_state_machine::Never> {
    Ok(&[Service::Compute])
  }
}

type Worker = Latest<u32, Render, Result<u8, &'static str>>;

#[test]
fn bursts_move_only_the_last_job_to_the_worker() {
  let job = |id| Tagged {
    id,
    value: Render(20),
  };
  let Ok(initial) = Worker::initialize(&(), None);
  assert_eq!(initial.state, State::Idle);
  assert_eq!(initial.effect, None);
  let mut state = initial.state;
  let Ok(started) = Worker::apply_to(&mut state, Request::Submit(job(1)));
  assert_eq!(started, Some(Effect::Start(job(1))));
  assert_eq!(
    started.as_ref().map(EffectDependencies::services),
    Some(Ok([Service::Compute].as_slice()))
  );

  for id in [2, 3, 1] {
    let Ok(queued) = Worker::apply_to(&mut state, Request::Submit(job(id)));
    assert_eq!(queued, None);
  }

  assert_eq!(
    state,
    State::Running {
      active: 1,
      pending: Some(job(3))
    }
  );

  for id in [2, 3] {
    let reply = Tagged { id, value: Ok(9) };
    let Ok(completed) = Worker::apply_to(&mut state, Request::Completed(reply));
    assert_eq!(completed, None);
    let Ok(rejected) = Worker::apply_to(&mut state, Request::Rejected(id));
    assert_eq!(rejected, None);
  }

  let old = Request::Completed(Tagged {
    id: 1,
    value: Ok(10),
  });
  let Ok(next) = Worker::handle(state, old);
  assert_eq!(next.effect, Some(Effect::Start(job(3))));
  assert_eq!(
    next.state,
    State::Running {
      active: 3,
      pending: None
    }
  );
  let Ok(late) = Worker::handle(next.state, Request::Rejected(1));
  assert_eq!(late.effect, None);
  let last = Tagged {
    id: 3,
    value: Err("failed"),
  };
  let Ok(done) = Worker::handle(late.state, Request::Completed(last));
  assert_eq!(done.state, State::Idle);
  assert_eq!(done.effect, Some(Effect::Ready(last)));
  let Ok(duplicate) = Worker::handle(done.state, Request::Completed(last));
  assert_eq!(duplicate.state, State::Idle);
  assert_eq!(duplicate.effect, None);
}

#[test]
fn a_rejection_releases_the_slot_even_with_a_replacement() {
  let job = || Tagged {
    id: 2,
    value: Render(5),
  };
  let waiting = State::Running {
    active: 1,
    pending: Some(job()),
  };
  let Ok(next) = Worker::handle(waiting, Request::Rejected(1));
  assert_eq!(next.effect, Some(Effect::Start(job())));
  let Ok(idle) = Worker::handle(next.state, Request::Rejected(2));
  assert_eq!(idle.state, State::Idle);
  assert_eq!(idle.effect, None);
}

#[test]
fn shutdown_discards_work_and_late_replies() {
  let waiting = State::Running {
    active: 1,
    pending: Some(Tagged {
      id: 2,
      value: Render(5),
    }),
  };
  let Ok(stopped) = Worker::handle(waiting, Request::Stop);
  assert_eq!(stopped.state, State::Stopped);
  assert_eq!(stopped.effect, None);

  for request in [
    Request::Submit(Tagged {
      id: 3,
      value: Render(9),
    }),
    Request::Completed(Tagged {
      id: 1,
      value: Ok(3),
    }),
    Request::Rejected(1),
    Request::Stop,
  ] {
    let Ok(late) = Worker::handle(State::Stopped, request);
    assert_eq!(late.state, State::Stopped);
    assert_eq!(late.effect, None);
  }

  let Ok(fresh) = Worker::initialize(&(), Some(stopped.state));
  assert_eq!(fresh.state, State::Idle);
  assert_eq!(fresh.effect, None);
}
