//! Microphone controls shared by hosted and freestanding audio providers.
//! Device identifiers are opaque and remain valid across list reordering.

use alloc::{string::String, vec::Vec};
use console_core_state_machine::portable::Effect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mute {
  Muted,
  Live,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Input {
  pub id: String,
  pub label: String,
  pub mute: Mute,
  pub percent: i32,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Inputs {
  pub devices: Vec<Input>,
  pub selected: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
  Select,
  SetMute(Mute),
  SetVolume { from: i32, to: i32 },
}

pub trait Microphones {
  type Error: core::error::Error;

  fn inputs(&mut self) -> Result<Inputs, Self::Error>;

  fn level(&mut self, device: &str) -> Result<i32, Self::Error>;

  fn change(&mut self, device: &str, change: Change) -> Result<(), Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn inputs<P: Microphones>() -> impl Effect<Inputs, P::Error, P> {
  P::inputs
}

#[must_use = "this effect does nothing until it is run"]
pub fn level<P: Microphones>(device: &str) -> impl Effect<i32, P::Error, P> {
  move |provider: &mut P| provider.level(device)
}

#[must_use = "this effect does nothing until it is run"]
pub fn change<P: Microphones>(device: &str, change: Change) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.change(device, change)
}
