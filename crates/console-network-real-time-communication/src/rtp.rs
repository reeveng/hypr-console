//! RTP version 2 packets on a negotiated media track. Payloads borrow the
//! original datagram, excluding contributing sources, extensions and padding.
use alloc::vec::Vec;
use console_core_never::Never;

pub struct Packet<'a> {
  pub number: u16,
  pub timestamp: u32,
  pub boundary: Option<()>,
  pub body: &'a [u8],
}

impl Packet<'_> {
  #[doc = "Emit a fixed RTP header without extensions or contributing sources."]
  pub fn encode(&self, kind: u8, source: u32) -> Result<Vec<u8>, InvalidPacket> {
    match (kind, self.body.is_empty()) {
      (0..=127, false) => {}
      _ => return Err(InvalidPacket),
    }
    let marker = match self.boundary {
      Some(()) => 128,
      None => 0,
    };
    let mut packet = Vec::with_capacity(self.body.len().saturating_add(12));
    packet.extend_from_slice(&[0x80, kind | marker]);
    packet.extend_from_slice(&self.number.to_be_bytes());
    packet.extend_from_slice(&self.timestamp.to_be_bytes());
    packet.extend_from_slice(&source.to_be_bytes());
    packet.extend_from_slice(self.body);
    Ok(packet)
  }
}

#[derive(Debug)]
pub struct InvalidPacket;

pub fn unpack(packet: &[u8], kind: u8) -> Result<Option<Packet<'_>>, Never> {
  let (header, flags, number, timestamp, rest) = match packet {
    [
      header @ 128..=191,
      flags,
      hi,
      lo,
      a,
      b,
      c,
      d,
      _,
      _,
      _,
      _,
      rest @ ..,
    ] if flags & 127 == kind => (
      *header,
      *flags,
      u16::from_be_bytes([*hi, *lo]),
      u32::from_be_bytes([*a, *b, *c, *d]),
      rest,
    ),
    _ => return Ok(None),
  };
  let Ok(payload) = payload(header, rest);
  Ok(payload.filter(|body| !body.is_empty()).map(|body| Packet {
    number,
    timestamp,
    boundary: (flags & 128 != 0).then_some(()),
    body,
  }))
}

fn payload(header: u8, rest: &[u8]) -> Result<Option<&[u8]>, Never> {
  let sources = usize::from(header & 15).saturating_mul(4);
  let body = match (header & 16, rest.get(sources..)) {
    (0, Some(bytes)) => bytes,
    (_, Some([_, _, a, b, bytes @ ..])) => {
      let length = usize::from(u16::from_be_bytes([*a, *b])).saturating_mul(4);
      match bytes.get(length..) {
        Some(body) => body,
        None => return Ok(None),
      }
    }
    _ => return Ok(None),
  };
  Ok(match (header & 32, body.last()) {
    (0, _) => Some(body),
    (_, Some(pad @ 1..)) => body
      .len()
      .checked_sub(usize::from(*pad))
      .and_then(|end| body.get(..end)),
    _ => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn packet_bounds_and_marker_survive_the_wire() -> Result<(), InvalidPacket> {
    let packet = Packet {
      number: u16::MAX,
      timestamp: 123,
      boundary: Some(()),
      body: &[42],
    };
    let mut bytes = packet.encode(111, 1)?;
    let Ok(decoded) = unpack(&bytes, 111);
    let parsed = decoded.ok_or(InvalidPacket)?;
    assert_eq!(
      (
        parsed.number,
        parsed.timestamp,
        parsed.boundary,
        parsed.body
      ),
      (u16::MAX, 123, Some(()), packet.body)
    );
    let Ok(other) = unpack(&bytes, 96);
    assert!(other.is_none());
    bytes.truncate(12);
    *bytes.first_mut().ok_or(InvalidPacket)? = 0xb1;
    bytes.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 1, 2, 3, 4, 42, 0, 2]);
    let Ok(extended) = unpack(&bytes, 111);
    assert_eq!(extended.ok_or(InvalidPacket)?.body, packet.body);
    for end in 0..bytes.len() {
      let prefix = bytes.get(..end).ok_or(InvalidPacket)?;
      let Ok(short) = unpack(prefix, 111);
      assert!(short.is_none());
    }
    Ok(())
  }
}
