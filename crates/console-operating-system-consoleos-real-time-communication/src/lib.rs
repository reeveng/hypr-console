//! Forward complete time-sensitive packets to a single granted peer before their deadlines.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_time::Duration;
use console_program_contract::services::links::Datagrams;

#[derive(Debug, Eq, PartialEq)]
pub enum Failure<E> {
  Late,
  Size,
  Network(E),
}

pub struct Stream<P: Datagrams> {
  pub device: P,
  peer: P::Endpoint,
  maximum: u16,
}

impl<P: Datagrams> Stream<P>
where
  P::Endpoint: Copy,
{
  pub fn bind(device: P, peer: P::Endpoint, maximum: u16) -> Result<Self, Never> {
    Ok(Self {
      device,
      peer,
      maximum,
    })
  }

  pub fn send(
    &mut self,
    now: Duration,
    deadline: Duration,
    packet: &[u8],
  ) -> Result<(), Failure<P::Error>> {
    let length = u16::try_from(packet.len());

    match (now.cmp(&deadline), length) {
      (core::cmp::Ordering::Equal | core::cmp::Ordering::Greater, _) => Err(Failure::Late),
      (core::cmp::Ordering::Less, Ok(count @ 1..)) => match count.cmp(&self.maximum) {
        core::cmp::Ordering::Greater => Err(Failure::Size),
        core::cmp::Ordering::Less | core::cmp::Ordering::Equal => self
          .device
          .send_to(self.peer, packet)
          .map_err(Failure::Network),
      },
      (core::cmp::Ordering::Less, Ok(0) | Err(_)) => Err(Failure::Size),
    }
  }
}
