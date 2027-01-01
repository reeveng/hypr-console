//! Exercise the real DHCP, DNS and file exchange through a fresh Ethernet
//! adapter after cancellation. A late answer from the first lookup arrives
//! on the second socket before the matching answer.

extern crate std;

use super::{Invalid, dhcp, prepare_reply};
use crate::frames::{Activity, Frames};
use crate::local_network::{Attempt, MAC, Resource, Response, download};
use crate::{Host, Link, Observation, Wait, WakeSignals};
use console_core_effect::{Cause, portable::Effect};
use console_core_networking::time::Instant;
use console_core_networking::wire::InternetProtocolVersion4Packet;
use core::cell::Cell;
use core::net::Ipv4Addr;
use std::collections::VecDeque;
use std::vec::Vec;

const ROUTER: [u8; 4] = [10, 0, 2, 2];
const PEER: [u8; 4] = [10, 0, 2, 53];
const CLIENT: [u8; 4] = [10, 0, 2, 15];
const REMOTE: [u8; 6] = [0x52, 0x54, 0, 0, 0, 0x35];
const QUESTION: &[u8] = b"\x07console\x04test\0\0\x01\0\x01";

fn udp((source, port): ([u8; 4], u16), local: u16, body: &[u8]) -> Result<Vec<u8>, Invalid> {
  let payload = u16::try_from(body.len()).map_err(|_| Invalid)?;
  let length = payload.checked_add(8).ok_or(Invalid)?;
  let total = length.checked_add(20).ok_or(Invalid)?;
  let mut header = [
    0x45, 0, 0, 0, 0, 0, 0, 0, 64, 17, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  ];
  let Ok(mut ip) = InternetProtocolVersion4Packet::new_unchecked(&mut header);
  let Ok(()) = ip.set_total_len(total);
  let Ok(()) = ip.set_src_addr(Ipv4Addr::from(source));
  let Ok(()) = ip.set_dst_addr(Ipv4Addr::from(CLIENT));
  let Ok(()) = ip.fill_checksum();
  Ok(
    [
      MAC.as_slice(),
      &REMOTE,
      &[8, 0],
      &header,
      &port.to_be_bytes(),
      &local.to_be_bytes(),
      &length.to_be_bytes(),
      &[0, 0],
      body,
    ]
    .concat(),
  )
}

fn lease(port: u16, kind: u8) -> Result<Vec<u8>, Invalid> {
  let Ok(mut packet) = dhcp::discover(u32::from(port).to_be_bytes());
  prepare_reply(&mut packet, CLIENT)?;
  let field = packet.get_mut(242).ok_or(Invalid)?;
  *field = kind;
  udp((ROUTER, 67), 68, &packet)
}

fn resolution(port: u16, id: [u8; 2]) -> Result<Vec<u8>, Invalid> {
  let reply = [
    id.as_slice(),
    b"\x84\0\0\x01\0\x01\0\0\0\0",
    QUESTION,
    b"\xc0\x0c\0\x01\0\x01\0\0\0\0\0\x04",
    &PEER,
  ]
  .concat();
  udp((PEER, 53), port, &reply)
}

enum Step {
  Arp,
  Send(Vec<u8>, Vec<u8>),
  Receive(Vec<u8>),
  Cancel(Vec<u8>),
  Finish,
}

struct Lan<'a> {
  frames: Frames,
  steps: VecDeque<Step>,
  retired: &'a Cell<Option<Activity>>,
  tick: u32,
}

struct Adapter<'a>(Option<Lan<'a>>);

impl<'a> Host for Adapter<'a> {
  type Link = Lan<'a>;
  type Error = Invalid;

  fn open_device(&mut self) -> Result<Lan<'a>, Invalid> {
    self.0.take().ok_or(Invalid)
  }

  fn close_device(link: Lan<'a>) -> Result<(), Invalid> {
    let totals = link.frames.activity().map_err(|_| Invalid)?;
    assert_eq!(link.retired.replace(Some(totals)), None);
    assert_eq!(link.steps.len(), 0);
    Ok(())
  }
}

impl Link for Lan<'_> {
  type Frames = Frames;
  type Error = Invalid;

  fn frames(&mut self) -> &mut Frames {
    &mut self.frames
  }

  fn wait(&mut self, signals: &WakeSignals, _: Wait) -> Result<Observation, Invalid> {
    let now = self.time()?;
    let action = self.advance()?;

    match action {
      Action::Receive(packet) => {
        self.frames.deliver(&packet).map_err(|_| Invalid)?;
        let Ok(()) = signals.device_ready();
        Ok(Observation::Ready(now))
      }
      Action::Continue => Ok(Observation::Ready(now)),
      Action::Cancel => Ok(Observation::Shutdown),
    }
  }

  fn drain(&mut self) -> Result<(), Invalid> {
    assert_eq!(self.steps.len(), 0);
    Ok(())
  }
}

enum Action {
  Receive(Vec<u8>),
  Continue,
  Cancel,
}

impl Lan<'_> {
  fn time(&mut self) -> Result<Instant, Invalid> {
    let tick = self.tick.checked_add(1).ok_or(Invalid)?;

    match tick {
      1..=32 => self.tick = tick,
      _ => return Err(Invalid),
    }

    let Ok(now) = Instant::from_millis(tick);
    Ok(now)
  }

  fn advance(&mut self) -> Result<Action, Invalid> {
    let submission = self.frames.submit().map_err(|_| Invalid)?;

    match submission {
      Some((ticket, frame)) => {
        let step = self.steps.pop_front().ok_or(Invalid)?;
        let action = step.sent(frame)?;
        self.frames.complete(ticket).map_err(|_| Invalid)?;
        Ok(action)
      }
      None => self.idle(),
    }
  }

  fn idle(&mut self) -> Result<Action, Invalid> {
    Ok(match self.steps.pop_front() {
      Some(Step::Receive(packet)) => Action::Receive(packet),
      Some(pending) => {
        self.steps.push_front(pending);
        Action::Continue
      }
      None => Action::Continue,
    })
  }
}

impl Step {
  fn sent(self, frame: &[u8]) -> Result<Action, Invalid> {
    match self {
      Self::Arp => {
        assert_eq!(frame.get(38..42), Some(PEER.as_slice()));
        let reply = [
          MAC.as_slice(),
          &REMOTE,
          &[8, 6, 0, 1, 8, 0, 6, 4, 0, 2],
          &REMOTE,
          &PEER,
          &MAC,
          &CLIENT,
        ]
        .concat();
        Ok(Action::Receive(reply))
      }
      Self::Send(expected, reply) => {
        assert_eq!(frame.get(42..), Some(expected.as_slice()));
        Ok(Action::Receive(reply))
      }
      Self::Cancel(expected) => {
        assert_eq!(frame.get(42..), Some(expected.as_slice()));
        Ok(Action::Cancel)
      }
      Self::Finish => {
        assert_eq!(frame.get(42..), Some([0, 4, 0, 1].as_slice()));
        Ok(Action::Continue)
      }
      Self::Receive(_) => Err(Invalid),
    }
  }
}

fn adapter(port: u16, retired: &Cell<Option<Activity>>) -> Result<Adapter<'_>, Invalid> {
  let transaction = u32::from(port).to_be_bytes();
  let Ok(discover) = dhcp::discover(transaction);
  let Ok(request) = dhcp::request(transaction, CLIENT);
  let offer = lease(port, 2)?;
  let ack = lease(port, 5)?;
  let mut steps = VecDeque::from([
    Step::Send(discover.to_vec(), offer),
    Step::Send(request.to_vec(), ack),
    Step::Arp,
  ]);
  finish_steps(&mut steps, port)?;
  let Ok(frames) = Frames::new(u64::from(port));
  Ok(Adapter(Some(Lan {
    frames,
    steps,
    retired,
    tick: 0,
  })))
}

fn finish_steps(steps: &mut VecDeque<Step>, port: u16) -> Result<(), Invalid> {
  let question = [
    port.to_be_bytes().as_slice(),
    b"\0\0\0\x01\0\0\0\0\0\0",
    QUESTION,
  ]
  .concat();

  match port {
    49152 => steps.push_back(Step::Cancel(question)),
    49153 => return reconnected(steps, port, question),
    49154 => {
      let current = resolution(port, port.to_be_bytes())?;
      steps.push_back(Step::Send(question, current));
    }
    _ => return Err(Invalid),
  }

  Ok(())
}

fn reconnected(steps: &mut VecDeque<Step>, port: u16, question: Vec<u8>) -> Result<(), Invalid> {
  let stale = resolution(port, 49152_u16.to_be_bytes())?;
  let current = resolution(port, port.to_be_bytes())?;
  let block = udp((PEER, 2069), port, b"\0\x03\0\x01EFGH")?;
  steps.push_back(Step::Send(question, stale));
  steps.push_back(Step::Receive(current));
  steps.push_back(Step::Send(b"\0\x01fresh.bin\0octet\0".to_vec(), block));
  steps.push_back(Step::Finish);
  Ok(())
}

#[test]
fn reconnect_renews_the_lease_and_ignores_the_cancelled_lookup() -> Result<(), Invalid> {
  let retired = Cell::new(None);
  let mut old = adapter(49152, &retired)?;
  let cancelled = download(Attempt::Fetch(49152, Resource::Token)).run(&mut old);
  assert!(matches!(cancelled, Err(Cause::Interrupt)));
  let first = retired.take().ok_or(Invalid)?;
  assert_eq!(first.generation, 49152);
  assert_eq!(first.submitted.frames, 4);
  assert_eq!(first.delivered.frames, 3);
  let mut fresh = adapter(49153, &retired)?;
  let value = download(Attempt::Fetch(49153, Resource::Token)).run(&mut fresh);
  let response = value.map_err(|_| Invalid)?;
  assert_eq!(response, Response::Value(*b"EFGH"));
  let second = retired.take().ok_or(Invalid)?;
  assert_eq!(second.generation, 49153);
  assert_eq!(second.submitted.frames, 6);
  assert_eq!(second.delivered.frames, 6);
  assert_eq!(second.submitted, second.completed);
  Ok(())
}

#[test]
fn automatic_reconnect_stops_at_dns_without_replaying_the_file_request() -> Result<(), Invalid> {
  let retired = Cell::new(None);
  let mut link = adapter(49154, &retired)?;
  let answer = download(Attempt::Reconnect(49154))
    .run(&mut link)
    .map_err(|_| Invalid)?;
  assert_eq!(answer, Response::Reachable);
  let activity = retired.get().ok_or(Invalid)?;
  assert_eq!(activity.submitted.frames, 4);
  assert_eq!(activity.submitted, activity.completed);
  Ok(())
}
