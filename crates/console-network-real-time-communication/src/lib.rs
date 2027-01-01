//! Network effects for a persistent line and negotiated, encrypted media.
//! The application supplies signalling and decides when audio is permitted.
//! Linux hosts run media requests through `console_operating_system::real_time_communication`.

#![forbid(unsafe_code)]

use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};
use std::io;

pub mod screen;
pub mod sound;

pub trait Transport {
  type Connection: Channel;
  type Peer: Peer;

  fn connect(&mut self, request: Connect<'_>) -> io::Result<Self::Connection>;

  fn negotiate(&mut self, request: Negotiate<'_>) -> io::Result<Self::Peer>;
}

pub trait Channel {
  type Track;

  fn send(&mut self, data: Send<'_>) -> io::Result<()>;

  fn next_event(&self) -> io::Result<Option<Event<Self::Track>>>;
}

pub trait Peer {
  fn configure(&mut self, change: Set<'_>) -> io::Result<()>;
}

#[must_use]
pub struct Connect<'a> {
  pub url: &'a str,
  pub protocols: &'a [&'a str],
}

#[must_use]
pub struct Negotiate<'a> {
  pub servers: &'a [String],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Description {
  Offer,
  Answer,
}

pub enum Event<Track> {
  Text(String),
  Binary(Vec<u8>),
  Local(Description, String),
  Candidate { mid: String, candidate: String },
  Incoming(Track),
  Connected,
  Closed,
  Failed,
}

#[must_use]
pub enum Send<'a> {
  Text(&'a str),
  Binary(&'a [u8]),
}

#[must_use]
pub enum Set<'a> {
  Remote(Description, &'a str),
  Local(Description),
  Candidate { mid: &'a str, candidate: &'a str },
}

impl EffectDependencies for Connect<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Network])
  }
}

impl EffectDependencies for Negotiate<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Network])
  }
}

impl EffectDependencies for Send<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Network])
  }
}

impl EffectDependencies for Set<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Network])
  }
}

impl<Host: Transport> Effect<Host::Connection, io::Error, Host> for Connect<'_> {
  fn run(self, host: &mut Host) -> io::Result<Host::Connection> {
    host.connect(self)
  }
}

impl<Host: Transport> Effect<Host::Peer, io::Error, Host> for Negotiate<'_> {
  fn run(self, host: &mut Host) -> io::Result<Host::Peer> {
    host.negotiate(self)
  }
}

impl<Host: Channel> Effect<(), io::Error, Host> for Send<'_> {
  fn run(self, host: &mut Host) -> io::Result<()> {
    host.send(self)
  }
}

impl<Host: Peer> Effect<(), io::Error, Host> for Set<'_> {
  fn run(self, host: &mut Host) -> io::Result<()> {
    host.configure(self)
  }
}
