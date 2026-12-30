mod boot;
mod jobs;
mod network;

use console_core_effect::portable::Effect;
use console_core_state_machine::prompt::{Answer, Prompt};
use console_core_state_machine::{SingleEffectMachine, sequence};
use console_program_contract::services::Delivery;
use console_program_contract::services::control::{
  Access, Attachment, Consent, Cursor, Destination, Event, Fault, Scope, SequenceNumber, State,
  Target,
};
use console_program_contract::services::feed::{Notice, Sequence, Watch};
use console_program_contract::services::identity::{Grant, Operation};
use console_program_contract::services::registration::{Close, Sight};
use console_program_contract::services::{
  connectivity, control, prompt, publish, receive, startup, subscribe, work,
};

use boot::{BLANK, Computer, DISK, IMAGE, LOGIN, PREVIOUS, ROOT, Status};
use network::{Button, FIRST, Network, SECOND, WORK};

fn authorize(
  network: &mut Network,
  login: startup::Login,
  cursor: Cursor,
  target: Target,
  access: Access,
) -> Result<Attachment, Fault> {
  let found = control::discover(cursor).run(network)?;
  let (candidate, _) = found.ok_or(Fault::Offline)?;
  let consent = Consent {
    candidate,
    confirmation: Grant(30),
  };
  let device = connectivity::confirm_peer(consent).run(network)?;
  (device == target.device)
    .then_some(())
    .ok_or(Fault::Denied)?;
  let grant =
    connectivity::share(device, login.access, Scope::Desktop(target, access)).run(network)?;
  Ok(Attachment {
    operation: Operation(device.0),
    controller: login.session,
    target,
    access,
    grant,
  })
}

fn select(network: &mut Network, current: State, request: Attachment) -> Result<State, Fault> {
  let event = Event::Select(Destination::Remote(request));
  let Ok(selected) = control::transition(current, event).run(network);
  let frame = control::frame(&selected, SequenceNumber(0)).run(network)?;
  (frame.contents == request.target.surface)
    .then_some(())
    .ok_or(Fault::Stale)?;
  Ok(selected)
}

fn connect(network: &mut Network, login: startup::Login) -> Result<(State, Attachment), Fault> {
  let first = authorize(network, login, Cursor(0), FIRST, Access::Interactive)?;
  let second = authorize(network, login, Cursor(1), SECOND, Access::Interactive)?;
  let original = select(network, State::Local, first)?;
  Ok((original, second))
}

fn submit(
  network: &mut Network,
  login: startup::Login,
  operation: Operation,
) -> Result<Grant, Fault> {
  let scope = Scope::Work(Grant(65));
  let grant = connectivity::share(FIRST.device, login.access, scope).run(network)?;
  let progress = work::submit(operation, grant, FIRST.device).run(network)?;
  (progress == work::Progress::Accepted(FIRST.device))
    .then_some(())
    .ok_or(Fault::Offline)?;
  work::wake().run(network)?;
  let started = work::resume(operation).run(network)?;
  (started == work::Progress::Running(FIRST.device))
    .then_some(grant)
    .ok_or(Fault::Offline)
}

#[test]
fn routing_requires_a_running_job_a_live_grant_and_the_active_destination() -> Result<(), Fault> {
  let mut network = Network::default();
  let (original, second) = connect(&mut network, LOGIN)?;
  let _active = select(&mut network, original, second)?;
  let operation = Operation(66);
  let grant = submit(&mut network, LOGIN, operation)?;
  let session = second.target.session;
  assert_eq!(
    control::route_result(Operation(67), grant, session).run(&mut network),
    Err(Fault::Stale)
  );
  assert_eq!(
    control::route_result(operation, LOGIN.access, session).run(&mut network),
    Err(Fault::Denied)
  );
  assert_eq!(
    control::route_result(operation, grant, FIRST.session).run(&mut network),
    Err(Fault::Denied)
  );
  control::route_result(operation, grant, session).run(&mut network)?;

  let next = Operation(67);
  assert_eq!(
    work::submit(next, grant, FIRST.device).run(&mut network),
    Ok(work::Progress::Accepted(FIRST.device))
  );
  assert_eq!(
    work::resume(next).run(&mut network),
    Ok(work::Progress::Running(FIRST.device))
  );
  assert_eq!(
    control::route_result(operation, grant, session).run(&mut network),
    Err(Fault::Stale)
  );
  assert_eq!(
    work::observe(next).run(&mut network),
    Ok(work::Progress::Running(FIRST.device))
  );
  connectivity::revoke(grant).run(&mut network)?;
  assert_eq!(
    control::route_result(next, grant, session).run(&mut network),
    Err(Fault::Denied)
  );
  assert_eq!(
    work::cancel(next).run(&mut network),
    Ok(work::Progress::Withdrawn)
  );
  assert_eq!(
    control::route_result(next, grant, session).run(&mut network),
    Err(Fault::Stale)
  );
  Ok(())
}

#[test]
fn blank_machine_to_two_remote_desktops_and_back_to_local_control() -> Result<(), Fault> {
  let mut computer = Computer {
    firmware: startup::Firmware::Bios,
    ..BLANK
  };
  let target = boot::setup(&mut computer).map_err(|_| Fault::Denied)?;
  let Ok(staged) = startup::start(Operation(1), target, None, 5).run(&mut computer);
  assert_eq!(computer.status, Status::Trial);
  assert_eq!(computer.desktop, None);
  let Ok(done) = startup::start(Operation(1), target, Some(staged), 8).run(&mut computer);
  assert_eq!(
    done,
    sequence::State::Finished(Operation(1), startup::Outcome::Desktop(LOGIN))
  );
  assert_eq!(computer.status, Status::Installed(ROOT));
  let login = computer.desktop.ok_or(Fault::Denied)?;
  let mut network = Network::default();
  let (original, second) = connect(&mut network, login)?;
  assert_eq!(
    control::forward(&original, SequenceNumber(1), Button::Press).run(&mut network),
    Ok(())
  );
  assert_eq!(network.held, Some(FIRST.device));
  let active = select(&mut network, original, second)?;
  assert_eq!(network.held, None);
  assert_eq!(
    control::renew(&original).run(&mut network),
    Err(Fault::Stale)
  );
  assert_eq!(
    control::forward(&active, SequenceNumber(2), Button::Press).run(&mut network),
    Ok(())
  );
  assert_eq!(network.held, Some(SECOND.device));

  let operation = Operation(66);
  let grant = submit(&mut network, login, operation)?;
  let session = second.target.session;
  assert_eq!(
    control::route_result(operation, grant, session).run(&mut network),
    Ok(())
  );
  assert_eq!(
    work::observe(operation).run(&mut network),
    Ok(work::Progress::Complete(session))
  );

  let Ok(local) =
    control::transition(active, Event::Disconnected(second.operation)).run(&mut network);
  assert_eq!(local, State::Local);
  assert_eq!(network.held, None);
  assert_eq!(
    control::forward(&local, SequenceNumber(3), Button::Release).run(&mut network),
    Err(Fault::Stale)
  );
  Ok(())
}

#[test]
fn revoking_a_queued_target_does_not_repeat_the_pending_release() -> Result<(), Fault> {
  let mut network = Network::default();
  let first = authorize(&mut network, LOGIN, Cursor(0), FIRST, Access::Interactive)?;
  let second = authorize(&mut network, LOGIN, Cursor(1), SECOND, Access::Interactive)?;
  let original = select(&mut network, State::Local, first)?;
  let switch = Event::Select(Destination::Remote(second));
  let Ok(releasing) = control::Control::handle(original, switch);
  assert_eq!(releasing.effect, Some(control::Action::Release(first)));
  let Ok(cancelled) = control::Control::handle(releasing.state, Event::Revoked(second.grant));
  assert_eq!(cancelled.effect, None);
  let Ok(stale) = control::Control::handle(cancelled.state, Event::Released(second, Ok(())));
  assert_eq!(stale.state, State::Releasing(first, Destination::Local));
  let Ok(blocked) =
    control::Control::handle(stale.state, Event::Released(first, Err(Fault::Offline)));
  assert_eq!(blocked.state, State::Blocked(first, Fault::Offline));
  assert_eq!(blocked.effect, None);
  let Ok(local) =
    control::transition(blocked.state, Event::Select(Destination::Local)).run(&mut network);
  assert_eq!(local, State::Local);
  assert_eq!(network.focused, None);
  Ok(())
}

#[test]
fn viewing_does_not_grant_input_and_revocation_prevents_reopening() -> Result<(), Fault> {
  let mut network = Network::default();
  let request = authorize(&mut network, LOGIN, Cursor(0), FIRST, Access::View)?;
  let state = select(&mut network, State::Local, request)?;
  assert_eq!(
    control::forward(&state, SequenceNumber(1), Button::Press).run(&mut network),
    Err(Fault::Denied)
  );
  connectivity::revoke(request.grant).run(&mut network)?;
  let Ok(local) = control::transition(state, Event::Revoked(request.grant)).run(&mut network);
  let reopen = Event::Select(Destination::Remote(request));
  let Ok(denied) = control::transition(local, reopen).run(&mut network);
  assert_eq!(denied, State::Refused(Fault::Denied));
  assert_eq!(network.focused, None);
  Ok(())
}

#[test]
fn changing_the_selected_disk_does_not_reuse_the_approval() -> Result<(), startup::Fault> {
  let mut computer = BLANK;
  let approved = boot::setup(&mut computer)?;
  assert_eq!(approved, startup::Target::Install(IMAGE, DISK));
  let changed = startup::Destination::Provision {
    disk: startup::Disk(99),
    approval: Grant(6),
  };
  let target = startup::Target::Install(IMAGE, changed);
  let Ok(done) = startup::start(Operation(7), target, None, 16).run(&mut computer);
  let denied = startup::Outcome::Failed(startup::Fault::Denied);
  assert_eq!(done, sequence::State::Finished(Operation(7), denied));
  assert_eq!(computer.status, Status::Blank);
  Ok(())
}

#[test]
fn a_rejected_image_leaves_the_disk_blank() {
  let mut computer = Computer {
    verification: Err(startup::Fault::InvalidImage),
    ..BLANK
  };
  let target = startup::Target::Install(IMAGE, DISK);
  let Ok(done) = startup::start(Operation(2), target, None, 16).run(&mut computer);
  let failed = startup::Outcome::Failed(startup::Fault::InvalidImage);
  assert_eq!(done, sequence::State::Finished(Operation(2), failed));
  assert_eq!(computer.status, Status::Blank);
  assert_eq!(computer.desktop, None);
}

#[test]
fn a_failed_trial_restores_the_previous_generation_before_login() {
  let mut computer = Computer {
    status: Status::Installed(PREVIOUS),
    mount: Err(startup::Fault::Damaged),
    ..BLANK
  };
  let destination = startup::Destination::Update {
    volume: PREVIOUS.volume,
    installed: PREVIOUS.generation,
  };
  let target = startup::Target::Install(IMAGE, destination);
  let Ok(done) = startup::start(Operation(3), target, None, 16).run(&mut computer);
  let recovered = startup::Outcome::Recovered {
    cause: startup::Fault::Damaged,
    fallback: startup::Fallback::Previous(PREVIOUS),
  };
  assert_eq!(done, sequence::State::Finished(Operation(3), recovered));
  assert_eq!(computer.status, Status::Installed(PREVIOUS));
  assert_eq!(computer.desktop, None);
}

#[test]
fn hosted_and_installed_sessions_skip_provisioning() {
  for (firmware, target) in [
    (startup::Firmware::Hosted, startup::Target::Hosted),
    (startup::Firmware::Uefi, startup::Target::Installed),
  ] {
    let mut computer = Computer {
      firmware,
      status: Status::Installed(ROOT),
      ..BLANK
    };
    let Ok(done) = startup::start(Operation(4), target, None, 12).run(&mut computer);
    assert_eq!(
      done,
      sequence::State::Finished(Operation(4), startup::Outcome::Desktop(LOGIN))
    );
  }
}

#[test]
fn a_fragment_does_not_advance_the_cursor() -> Result<(), Fault> {
  let mut network = Network::default();
  let durable = subscribe((), Watch::Durable { after: Sequence(0) }).run(&mut network)?;
  publish(Notice::Fragment(9)).run(&mut network)?;
  assert_eq!(receive(durable).run(&mut network), Ok(Delivery::CaughtUp));
  publish(Notice::Durable(3)).run(&mut network)?;
  assert_eq!(receive(durable).run(&mut network), Ok(Delivery::Changed(3)));
  Ok(())
}

#[test]
fn a_full_subscriber_retires_alone() -> Result<(), Fault> {
  let mut network = Network::default();
  let slow = subscribe(
    (),
    Watch::Live {
      after: Sequence(0),
      limit: 1,
    },
  )
  .run(&mut network)?;
  let kept = subscribe(
    (),
    Watch::Live {
      after: Sequence(0),
      limit: 2,
    },
  )
  .run(&mut network)?;
  publish(Notice::Fragment(9)).run(&mut network)?;
  publish(Notice::Fragment(8)).run(&mut network)?;
  assert_eq!(receive(slow).run(&mut network), Ok(Delivery::Fragment(9)));
  assert_eq!(receive(slow).run(&mut network), Ok(Delivery::Closed));
  assert_eq!(receive(kept).run(&mut network), Ok(Delivery::Fragment(9)));
  assert_eq!(receive(kept).run(&mut network), Ok(Delivery::Fragment(8)));
  Ok(())
}

#[test]
fn admission_waits_for_resume_and_restore_does_not_run_it_again() -> Result<(), Fault> {
  let mut network = Network::default();
  network.paired.push(FIRST.device);
  let grant =
    connectivity::share(FIRST.device, LOGIN.access, Scope::Work(Grant(65))).run(&mut network)?;
  let operation = Operation(66);
  assert_eq!(
    work::submit(operation, grant, FIRST.device).run(&mut network),
    Ok(work::Progress::Accepted(FIRST.device))
  );
  work::wake().run(&mut network)?;
  work::wake().run(&mut network)?;
  assert_eq!(
    work::observe(operation).run(&mut network),
    Ok(work::Progress::Accepted(FIRST.device))
  );
  assert_eq!(
    work::resume(operation).run(&mut network),
    Ok(work::Progress::Running(FIRST.device))
  );
  assert_eq!(
    work::interrupt(operation).run(&mut network),
    Ok(work::Progress::Accepted(FIRST.device))
  );
  assert_eq!(
    work::resume(operation).run(&mut network),
    Ok(work::Progress::Running(FIRST.device))
  );
  work::restore().run(&mut network)?;
  assert_eq!(
    work::observe(operation).run(&mut network),
    Ok(work::Progress::Failed(Fault::Lost))
  );
  assert_eq!(
    work::resume(operation).run(&mut network),
    Ok(work::Progress::Accepted(FIRST.device))
  );
  Ok(())
}

#[test]
fn closing_the_latest_grant_reveals_the_previous_registration() -> Result<(), Fault> {
  let mut network = Network::default();
  network.paired.push(FIRST.device);
  let first = connectivity::share(
    FIRST.device,
    LOGIN.access,
    Scope::Desktop(FIRST, Access::View),
  )
  .run(&mut network)?;
  let second = connectivity::share(
    FIRST.device,
    LOGIN.access,
    Scope::Desktop(FIRST, Access::View),
  )
  .run(&mut network)?;
  assert_eq!(first, Grant(31));
  assert_eq!(second, Grant(31));
  let Ok(desktop) = network::desktop_name();
  assert_eq!(
    connectivity::effective(desktop).run(&mut network),
    Ok(Sight::Grant(Grant(31)))
  );
  assert_eq!(
    connectivity::release(desktop).run(&mut network),
    Ok(Close::Revealed(Sight::Grant(Grant(31))))
  );
  connectivity::share(FIRST.device, LOGIN.access, Scope::Work(Grant(65))).run(&mut network)?;
  assert_eq!(
    connectivity::effective(WORK).run(&mut network),
    Ok(Sight::Grant(Grant(32)))
  );
  assert_eq!(
    connectivity::release(WORK).run(&mut network),
    Ok(Close::Revealed(Sight::None))
  );
  Ok(())
}

#[test]
fn a_correction_is_the_next_prompt_and_a_settled_prompt_ignores_a_later_answer()
-> Result<(), Fault> {
  let mut network = Network::default();
  let Ok(()) = network.answer(Answer::Corrected("use the other disk"));
  let Ok(()) = network.answer(Answer::Chosen(1));
  let Ok(()) = network.answer(Answer::Corrected("no"));
  let Ok(open) = Prompt::<u8, &'static str>::initialize(&(), None);
  let correction = prompt(&"disk").run(&mut network)?;
  let Ok(revised) = Prompt::<u8, &'static str>::handle(open.state, correction);
  assert_eq!(
    revised.state,
    console_core_state_machine::prompt::State::Revising("use the other disk")
  );
  let choice = prompt(&"disk").run(&mut network)?;
  let Ok(settled) = Prompt::<u8, &'static str>::handle(revised.state, choice);
  assert_eq!(
    settled.state,
    console_core_state_machine::prompt::State::Chosen(1)
  );
  let late = prompt(&"disk").run(&mut network)?;
  let Ok(ignored) = Prompt::<u8, &'static str>::handle(settled.state, late);
  assert_eq!(
    ignored.state,
    console_core_state_machine::prompt::State::Chosen(1)
  );
  Ok(())
}

#[test]
fn a_subscription_closes_on_success_and_failure() -> Result<(), &'static str> {
  use console_core_effect::portable::{ScopeError, from_result};
  use console_program_contract::services::with_subscription;

  let mut network = Network::default();
  let watch = Watch::Durable { after: Sequence(0) };
  let read = with_subscription((), watch, |id| {
    receive(id).map(move |delivery| (id, delivery))
  });
  let (id, delivery) = read.run(&mut network).map_err(|_| "failed to subscribe")?;
  assert_eq!(delivery, Delivery::CaughtUp);
  assert_eq!(receive(id).run(&mut network), Err(Fault::Stale));

  let failed = with_subscription((), watch, |_| from_result(Err::<(), _>(Fault::Denied)));
  assert_eq!(
    failed.run(&mut network),
    Err(ScopeError::Use(Fault::Denied))
  );
  Ok(())
}
