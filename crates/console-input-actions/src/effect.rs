//! What the daemon decided to do, said without doing it.
//!
//! Everything in this crate that thinks is a function from what arrived to one
//! of these. Nothing that thinks touches a device, which is why the arithmetic
//! can be held still and asked the same question twice.
//!
//! Input notices record a change of device or a reconnection. The host publishes
//! the active input for other processes and records how long a device was gone.

use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};
use console_core_words::Words;
use console_input_event_devices::EventType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Words)]
pub enum From {
  #[words(said = "pad", called = "CONSOLE_PAD")]
  Pad,
  #[words(said = "keyboard", called = "CONSOLE_KEYS")]
  Keys,
  #[words(said = "touchpad", called = "CONSOLE_TOUCHPAD")]
  Touch,
  #[words(said = "keyboard someone plugged in", called = "CONSOLE_TYPING")]
  Typing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Output {
  pub kind: EventType,
  pub code: u16,
  pub value: i32,
}

impl Output {
  pub fn relative(code: u16, value: i32) -> Result<Self, Never> {
    Ok(Output {
      kind: EventType::RELATIVE,
      code,
      value,
    })
  }

  pub fn key(code: u16, value: i32) -> Result<Self, Never> {
    Ok(Output {
      kind: EventType::KEY,
      code,
      value,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Effect {
  Run(Vec<String>),
  Dispatch(CompositorAction),
  Frame(Vec<Output>),
  Tell(console_input_home_screen::PadInput),
  Input(InputNotice),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum InputNotice {
  Using(console_input_bindings::bound::Input),
  Reconnected(Reconnected),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Run(_) => &[Service::Process],
      Self::Dispatch(_) => &[Service::Compositor],
      Self::Frame(_) => &[Service::Input],
      Self::Tell(_) => &[Service::Panels],
      Self::Input(notice) => return notice.services(),
    })
  }
}

impl EffectDependencies for InputNotice {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Using(_) => &[Service::Events, Service::FileSystem],
      Self::Reconnected(_) => &[Service::Console],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reconnected {
  pub device: From,
  pub gone: console_core_time::Duration,
}

pub use console_compositor::{RequestedDirection, WorkspaceTarget};

pub type CompositorAction = console_compositor::Action;
pub type Payload = console_compositor::Carrying;

impl Effect {
  pub fn run(arguments: &[&str]) -> Result<Self, Never> {
    Ok(Effect::Run(
      arguments.iter().map(|word| (*word).to_string()).collect(),
    ))
  }

  pub fn workspace(target: WorkspaceTarget, carrying: Payload) -> Result<Self, Never> {
    Ok(Effect::Dispatch(CompositorAction::MoveWorkspace {
      target,
      carrying,
    }))
  }
}
