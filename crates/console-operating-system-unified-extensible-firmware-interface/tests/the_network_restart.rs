#[path = "../src/virtio_network/clients.rs"]
mod clients;

use console_kernel::interprocess_communication::supervised::Failure;

#[test]
fn two_clients_keep_independent_receipts_and_only_one_reconnects() -> Result<(), Failure> {
  let mut clients = clients::Clients::start()?;
  let pending = clients.request()?;
  let late = clients.retire(pending)?;
  let retry = clients.retry(late)?;
  clients.finish(retry, 42)
}

#[path = "../src/virtio_network/supervision.rs"]
mod supervision;

use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_time::Duration;
use supervision::{Error, Stage, Transport};

struct Faults {
  calls: Vec<Stage>,
  refusal: Option<Error>,
}

impl Transport for Faults {
  fn exchange(&mut self, stage: Stage) -> Result<[u8; 4], Error> {
    self.calls.push(stage);

    match self.refusal.take() {
      Some(error) => Err(error),
      None => Err(Error::Stalled),
    }
  }

  fn elapsed() -> Result<Duration, Never> {
    Ok(Duration::ZERO)
  }
}

#[test]
fn reset_failure_and_combined_scope_failure_must_stop_before_replacement() {
  for fault in [
    Error::Reset,
    Error::Scope,
    Error::Allocation,
    Error::Discovery,
    Error::Queue,
    Error::Completion,
    Error::Socket,
    Error::Timeout,
    Error::Frame,
  ] {
    let expected = core::mem::discriminant(&fault);
    let mut device = Faults {
      calls: Vec::new(),
      refusal: Some(fault),
    };
    let outcome = supervision::check().run(&mut device);
    assert_eq!(
      outcome.map_err(|refusal| core::mem::discriminant(&refusal)),
      Err(expected)
    );
    assert_eq!(device.calls, [Stage::First]);
  }
}

#[test]
fn the_replacement_cannot_restart_indefinitely() {
  let mut device = Faults {
    calls: Vec::new(),
    refusal: None,
  };
  assert_eq!(supervision::check().run(&mut device), Err(Error::Stalled));
  assert_eq!(device.calls, [Stage::First, Stage::Replacement]);
}

#[test]
fn link_reuse_requires_clean_retirement_and_a_fresh_port() {
  let answer = Ok([0; 4]);
  assert_eq!(
    supervision::next_port::<[u8; 4]>(49152, &answer),
    Ok(Some(49153))
  );
  assert_eq!(
    supervision::next_port::<[u8; 4]>(u16::MAX, &answer),
    Ok(None)
  );

  for fault in [Error::Timeout, Error::Stalled, Error::Frame, Error::Socket] {
    assert_eq!(
      supervision::next_port::<[u8; 4]>(49152, &Err(fault)),
      Ok(Some(49153))
    );
  }

  for fault in [
    Error::Allocation,
    Error::Discovery,
    Error::Queue,
    Error::Reset,
    Error::Completion,
    Error::Scope,
    Error::Route(Failure::Offline),
  ] {
    assert_eq!(
      supervision::next_port::<[u8; 4]>(49152, &Err(fault)),
      Ok(None)
    );
  }
}

#[test]
fn a_failed_attempt_returns_all_processes_channels_and_credits() -> Result<(), Failure> {
  let mut first = clients::Clients::start()?;
  let pending = first.request()?;
  let _late = first.retire(pending)?;
  first.close()?;

  let mut second = clients::Clients::start()?;
  let replacement = second.request()?;
  let late = second.retire(replacement)?;
  let retry = second.retry(late)?;
  second.abort_retry(retry)
}

#[test]
fn immediate_wakeups_share_one_budget_even_with_a_frozen_clock() -> Result<(), Error> {
  let Ok(mut budget) = supervision::PollBudget::new(73);

  for _ in 0..2_000_000 {
    let _elapsed = budget.sample(73)?;
  }

  assert_eq!(budget.sample(73), Err(Error::Timeout));
  assert_eq!(budget.sample(74), Err(Error::Timeout));

  let Ok(mut expiring) = supervision::PollBudget::new(73);
  assert_eq!(expiring.sample(1096), Ok(1023));
  assert_eq!(expiring.sample(1097), Err(Error::Timeout));
  let Ok(mut regressed) = supervision::PollBudget::new(73);
  assert_eq!(regressed.sample(72), Err(Error::Timeout));
  Ok(())
}
