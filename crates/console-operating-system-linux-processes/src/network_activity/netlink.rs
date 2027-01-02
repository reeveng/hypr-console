//! One private socket per dump. Only accept kernel replies to this request.
//! Netlink integers follow the kernel ABI. Ports and addresses stay in network order.

use super::{Duration, Equivalence, Identity, Instant, Never, Schema, Transport, time_left};
use console_core_bytes::Cursor;
use console_core_computer_concepts::ByteOrder;
use console_core_number_conversion::{fixed_index, index};
use rustix::net::{
  AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, netlink, recvfrom, sendto,
  socket_with, sockopt,
};
use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;

const REQUEST_DUMP: u16 = 0x301;
const DUMP_INTERRUPTED: u16 = 0x10;
const DONE: u16 = 3;
const GET_LINK: u16 = 18;
const NEW_LINK: u16 = 16;
const DIAG_BY_FAMILY: u16 = 20;
const HEADER: u32 = 16;

#[cfg(target_endian = "little")]
const KERNEL_ORDER: ByteOrder = ByteOrder::Little;
#[cfg(target_endian = "big")]
const KERNEL_ORDER: ByteOrder = ByteOrder::Big;

fn at(data: &[u8], offset: u16) -> io::Result<Cursor<'_>> {
  let Ok(start) = index(offset);
  let tail = data.get(start..).ok_or(ErrorKind::InvalidData)?;
  let Ok(cursor) = Cursor::new(tail);
  Ok(cursor)
}

pub(super) fn field<const N: usize>(data: &[u8], offset: u16) -> io::Result<[u8; N]> {
  let mut cursor = at(data, offset)?;
  cursor
    .array()
    .map_err(|_| io::Error::from(ErrorKind::InvalidData))
}

pub(super) trait KernelBytes {
  fn append_to(self, bytes: &mut Vec<u8>) -> Result<(), Never>;
}

fn short(data: &[u8], offset: u16) -> io::Result<u16> {
  let mut cursor = at(data, offset)?;
  let result = match KERNEL_ORDER {
    ByteOrder::Little => cursor.u16_le(),
    ByteOrder::Big => cursor.u16_be(),
  };
  result.map_err(|_| io::Error::from(ErrorKind::InvalidData))
}

impl KernelBytes for u16 {
  fn append_to(self, bytes: &mut Vec<u8>) -> Result<(), Never> {
    bytes.extend(match KERNEL_ORDER {
      ByteOrder::Little => self.to_le_bytes(),
      ByteOrder::Big => self.to_be_bytes(),
    });
    Ok(())
  }
}

pub(super) fn word(data: &[u8], offset: u16) -> io::Result<u32> {
  let mut cursor = at(data, offset)?;
  let result = match KERNEL_ORDER {
    ByteOrder::Little => cursor.u32_le(),
    ByteOrder::Big => cursor.u32_be(),
  };
  result.map_err(|_| io::Error::from(ErrorKind::InvalidData))
}

impl KernelBytes for u32 {
  fn append_to(self, bytes: &mut Vec<u8>) -> Result<(), Never> {
    bytes.extend(match KERNEL_ORDER {
      ByteOrder::Little => self.to_le_bytes(),
      ByteOrder::Big => self.to_be_bytes(),
    });
    Ok(())
  }
}

pub(super) fn counter(data: &[u8], offset: u16) -> io::Result<u64> {
  let mut cursor = at(data, offset)?;
  let result = match KERNEL_ORDER {
    ByteOrder::Little => cursor.u64_le(),
    ByteOrder::Big => cursor.u64_be(),
  };
  result.map_err(|_| io::Error::from(ErrorKind::InvalidData))
}

#[cfg(test)]
impl KernelBytes for u64 {
  fn append_to(self, bytes: &mut Vec<u8>) -> Result<(), Never> {
    bytes.extend(match KERNEL_ORDER {
      ByteOrder::Little => self.to_le_bytes(),
      ByteOrder::Big => self.to_be_bytes(),
    });
    Ok(())
  }
}

#[derive(Clone, Copy)]
enum Header {
  Attribute,
  Message,
}

struct Parts<'a> {
  remaining: &'a [u8],
  header: Header,
}

impl Header {
  fn size(self, data: &[u8]) -> io::Result<(u32, u32)> {
    match self {
      Header::Attribute => {
        let size = short(data, 0)?;
        Ok((4, u32::from(size)))
      }
      Header::Message => {
        let size = word(data, 0)?;
        Ok((HEADER, size))
      }
    }
  }
}

impl<'a> Parts<'a> {
  fn split(&mut self, data: &'a [u8]) -> io::Result<(&'a [u8], &'a [u8])> {
    let (header, length) = self.header.size(data)?;
    let aligned = length
      .checked_next_multiple_of(4)
      .ok_or(ErrorKind::InvalidData)?;
    let Ok(mut cursor) = Cursor::new(data);
    let frame = cursor
      .take(u64::from(aligned))
      .map_err(|_| ErrorKind::InvalidData)?;
    let Ok(start) = index(header);
    let Ok(end) = index(length);
    let payload = frame.get(start..end).ok_or(ErrorKind::InvalidData)?;
    let Ok(rest) = cursor.rest();
    self.remaining = rest;
    Ok((frame, payload))
  }
}

impl<'a> Iterator for Parts<'a> {
  type Item = io::Result<(&'a [u8], &'a [u8])>;

  fn next(&mut self) -> Option<Self::Item> {
    let remaining = std::mem::take(&mut self.remaining);

    match remaining {
      [] => None,
      data => {
        let part = self.split(data);
        Some(part)
      }
    }
  }
}

pub(super) fn attribute(data: &[u8], wanted: u16) -> io::Result<Option<&[u8]>> {
  let parts = Parts {
    remaining: data,
    header: Header::Attribute,
  };

  for item in parts {
    let (header, payload) = item?;
    let kind = short(header, 2)?;

    let Ok(selected) = Identity::SCHEMA.equivalent(&(kind & 0x3fff), &wanted);

    match selected {
      Equivalence::Equal => return Ok(Some(payload)),
      Equivalence::Different => {}
    }
  }

  Ok(None)
}

pub(super) enum Dump {
  Links,
  Sockets { family: u8, transport: Transport },
}

impl Dump {
  fn request(&self) -> Result<(Vec<u8>, u16), Never> {
    let (length, command, expected) = match self {
      Self::Links => (32u32, GET_LINK, NEW_LINK),
      Self::Sockets { .. } => (72u32, DIAG_BY_FAMILY, DIAG_BY_FAMILY),
    };
    let mut request = Vec::with_capacity(72);
    let Ok(()) = length.append_to(&mut request);
    let Ok(()) = command.append_to(&mut request);
    let Ok(()) = REQUEST_DUMP.append_to(&mut request);
    let Ok(()) = 1u32.append_to(&mut request);
    let Ok(()) = 0u32.append_to(&mut request);

    match self {
      Self::Links => request.extend([0; 16]),
      Self::Sockets { family, transport } => {
        let (protocol, extension) = match transport {
          Transport::Tcp => (6, 2),
          Transport::Udp => (17, 0),
        };
        request.extend([*family, protocol, extension, 0]);
        let Ok(()) = u32::MAX.append_to(&mut request);
        request.extend([0; 48]);
      }
    }

    Ok((request, expected))
  }

  fn send(&self) -> io::Result<(OwnedFd, u16)> {
    let protocol = match self {
      Self::Links => None,
      Self::Sockets { .. } => Some(netlink::SOCK_DIAG),
    };
    let socket = socket_with(
      AddressFamily::NETLINK,
      SocketType::DGRAM,
      SocketFlags::CLOEXEC,
      protocol,
    )?;
    let kernel = netlink::SocketAddrNetlink::new(0, 0);
    let Ok((request, expected)) = self.request();
    let Ok(length) = fixed_index(request.len());
    let sent = sendto(&socket, &request, SendFlags::DONTWAIT, &kernel).map(|written| {
      let Ok(bytes) = fixed_index(written);
      bytes
    })?;
    let Ok(complete) = Identity::SCHEMA.equivalent(&sent, &length);

    match complete {
      Equivalence::Equal => Ok((socket, expected)),
      Equivalence::Different => Err(io::Error::from(ErrorKind::WriteZero)),
    }
  }

  pub(super) fn run<State>(
    &self,
    deadline: Instant,
    state: &mut State,
    mut read: impl FnMut(&mut State, &[u8]) -> io::Result<()>,
  ) -> io::Result<()> {
    let (socket, expected) = self.send()?;
    let mut buffer = vec![0; 65536];

    for _ in 0..128 {
      let data = receive(&socket, deadline, &mut buffer)?;
      let progress = datagram(data, expected, state, &mut read)?;

      match progress {
        Progress::Done => return Ok(()),
        Progress::More => {}
      }
    }

    Err(io::Error::from(ErrorKind::QuotaExceeded))
  }
}

fn receive<'a>(
  socket: &OwnedFd,
  deadline: Instant,
  buffer: &'a mut [u8],
) -> io::Result<&'a [u8]> {
  let remaining = time_left(deadline)?;
  let timeout = remaining.min(Duration::from_millis(100));
  sockopt::set_socket_timeout(socket, sockopt::Timeout::Recv, Some(timeout))?;
  let (received, source) = recvfrom(socket, &mut *buffer, RecvFlags::TRUNC)
    .map(|(_, count, source)| (buffer.get(..count), source))?;
  let address = source.ok_or(ErrorKind::InvalidData)?;
  let sender =
    netlink::SocketAddrNetlink::try_from(address).map_err(|_| ErrorKind::InvalidData)?;

  match sender.pid() {
    0 => received.ok_or_else(|| io::Error::from(ErrorKind::InvalidData)),
    _ => Err(io::Error::from(ErrorKind::InvalidData)),
  }
}

#[derive(Debug, Eq, PartialEq)]
enum Progress {
  More,
  Done,
}

fn message_kind(data: &[u8]) -> io::Result<u16> {
  let flags = short(data, 6)?;
  let sequence = word(data, 8)?;

  match (sequence, flags & DUMP_INTERRUPTED) {
    (1, 0) => short(data, 4),
    _ => Err(io::Error::from(ErrorKind::Interrupted)),
  }
}

fn datagram<State>(
  data: &[u8],
  expected: u16,
  state: &mut State,
  read: &mut impl FnMut(&mut State, &[u8]) -> io::Result<()>,
) -> io::Result<Progress> {
  let parts = Parts {
    remaining: data,
    header: Header::Message,
  };
  let mut progress = Progress::More;

  for item in parts {
    match progress {
      Progress::Done => return Err(io::Error::from(ErrorKind::Interrupted)),
      Progress::More => {}
    }

    let (header, payload) = item?;
    let next = deliver(header, payload, expected, state, read)?;
    progress = next;
  }

  Ok(progress)
}

fn deliver<State>(
  header: &[u8],
  payload: &[u8],
  expected: u16,
  state: &mut State,
  read: &mut impl FnMut(&mut State, &[u8]) -> io::Result<()>,
) -> io::Result<Progress> {
  let kind = message_kind(header)?;
  let Ok(expected_kind) = Identity::SCHEMA.equivalent(&kind, &expected);

  match (kind, expected_kind) {
    (DONE, _) => finish(payload),
    (_, Equivalence::Equal) => {
      read(state, payload)?;
      Ok(Progress::More)
    }
    (_, Equivalence::Different) => Err(io::Error::from(ErrorKind::InvalidData)),
  }
}

fn finish(payload: &[u8]) -> io::Result<Progress> {
  let status = word(payload, 0)?;

  match status {
    0 => Ok(Progress::Done),
    _ => Err(io::Error::from(ErrorKind::Interrupted)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn message(kind: u16, sequence: u32) -> Result<Vec<u8>, Never> {
    let mut bytes = Vec::new();
    let Ok(()) = 20u32.append_to(&mut bytes);
    let Ok(()) = kind.append_to(&mut bytes);
    let Ok(()) = 2u16.append_to(&mut bytes);
    let Ok(()) = sequence.append_to(&mut bytes);
    bytes.extend([0; 8]);
    Ok(bytes)
  }

  #[test]
  fn require_matching_complete_kernel_dumps() -> io::Result<()> {
    let Ok(first) = message(NEW_LINK, 1);
    let mut seen = Vec::new();
    let mut visit = |records: &mut Vec<_>, payload: &[u8]| {
      let Ok(bytes) = fixed_index(payload.len());
      records.push(bytes);
      Ok(())
    };
    let progress = datagram(&first, NEW_LINK, &mut seen, &mut visit)?;
    assert_eq!(progress, Progress::More);
    let Ok(done) = message(DONE, 1);
    let mut last = first.clone();
    last.extend(&done);
    let complete = datagram(&last, NEW_LINK, &mut seen, &mut visit)?;
    assert_eq!(complete, Progress::Done);
    let Ok(stale) = message(NEW_LINK, 9);
    let Ok(unexpected) = message(2, 1);
    let mut interrupted = Vec::new();
    let Ok(()) = 20u32.append_to(&mut interrupted);
    let Ok(()) = DONE.append_to(&mut interrupted);
    let Ok(()) = DUMP_INTERRUPTED.append_to(&mut interrupted);
    let Ok(()) = 1u32.append_to(&mut interrupted);
    interrupted.extend([0; 8]);
    let mut late = done;
    late.extend(&first);

    for invalid in [
      stale,
      interrupted,
      unexpected,
      late,
      vec![0; 16],
      vec![0; 5],
    ] {
      let result = datagram(&invalid, NEW_LINK, &mut seen, &mut visit);
      match result {
        Err(fault) => assert!(matches!(
          fault.kind(),
          ErrorKind::Interrupted | ErrorKind::InvalidData
        )),
        Ok(_) => return Err(io::Error::from(ErrorKind::InvalidData)),
      }
    }

    assert_eq!(seen, [4, 4]);
    Ok(())
  }
}
