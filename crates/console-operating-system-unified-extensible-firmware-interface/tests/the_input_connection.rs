#[path = "../src/input/connection.rs"]
mod connection;

use connection::{
  Connection::{Reading, Waiting},
  Event, Sample, Source,
};
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::input::BootReport;
use console_operating_system_consoleos::input::controllers::{
  Controllers,
  Owner::{Keyboard, Tablet, Volume},
};

#[derive(Debug, PartialEq, Eq)]
enum Call {
  Read,
  Retire,
  Attach,
}

use Call::{Attach, Read, Retire};

struct Device {
  sample: Option<Sample>,
  attached: Option<()>,
  retirement: Result<(), ()>,
  calls: Vec<Call>,
}

impl Source for Device {
  type Failure = ();

  fn sample(&mut self) -> Result<Sample, ()> {
    self.calls.push(Read);
    self.sample.take().ok_or(())
  }

  fn retire_ring(&mut self) -> Result<(), ()> {
    self.calls.push(Retire);
    self.retirement
  }

  fn reconnect_port(&mut self) -> Result<Option<()>, ()> {
    self.calls.push(Attach);
    Ok(self.attached)
  }
}

#[test]
fn the_old_ring_is_retired_once_before_polling_a_replacement() {
  let mut source = Device {
    sample: Some(Sample::Disconnected),
    attached: None,
    retirement: Ok(()),
    calls: Vec::new(),
  };
  let mut state = Reading;
  let first = state.poll();
  assert!(source.calls.is_empty());
  assert!(matches!(first.run(&mut source), Ok(Event::Retired)));
  assert_eq!(state, Waiting);
  source.sample = Some(Sample::Report(Some(BootReport::EMPTY)));
  assert!(matches!(
    state.poll().run(&mut source),
    Ok(Event::Report(None))
  ));
  source.attached = Some(());
  assert!(matches!(state.poll().run(&mut source), Ok(Event::Restored)));
  assert_eq!(state, Reading);
  assert!(matches!(
    state.poll().run(&mut source),
    Ok(Event::Report(Some(_)))
  ));
  assert_eq!(source.calls, [Read, Retire, Attach, Attach, Read]);
}

#[test]
fn a_controller_failure_never_authorizes_a_new_device() {
  let mut source = Device {
    sample: Some(Sample::Disconnected),
    attached: Some(()),
    retirement: Err(()),
    calls: Vec::new(),
  };
  let mut state = Reading;
  assert!(matches!(state.poll().run(&mut source), Err(())));
  assert_eq!(source.calls, [Read, Retire]);
  assert_eq!(state, Reading);
}

#[test]
fn only_two_virtual_functions_belong_to_non_keyboard_services() {
  let mut reserved = Vec::new();

  for id in 0..=u16::MAX {
    assert_eq!(Controllers::Keyboard.owner(id), Ok(Keyboard));
    let Ok(owner) = Controllers::Dedicated.owner(id);

    match owner {
      Keyboard => {}
      Tablet | Volume => reserved.push((id, owner)),
    }
  }

  assert_eq!(reserved, [(0x48, Tablet), (0x50, Volume)]);
}
