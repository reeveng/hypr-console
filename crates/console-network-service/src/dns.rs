//! Direct DNS address questions over UDP (RFC 1035 and RFC 3596).
//! The service supplies the authorized resolver, a fresh transaction ID
//! and a dedicated local socket for the lifetime of one question. It owns
//! the wait budget and must discard the question on link replacement.
//! No cache, search suffix, alias following or address grants.

use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_networking::wire::{
  InternetAddress, InternetEndpoint, InternetProtocolVersion6Address, InternetVersion,
};
use console_core_never::Never;

#[doc = "Space for a 12-byte header, 255-byte wire name, type and class."]
pub type QueryBuffer = [u8; 271];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
  InvalidName,
  BufferTooSmall,
}

struct Rejected;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
  Recursive,
  Isolated,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Query<'a> {
  peer: InternetEndpoint,
  packet: &'a [u8],
  version: InternetVersion,
  mode: Mode,
}

impl<'a> Query<'a> {
  #[doc = "Encode a single ASCII hostname into caller storage. The socket owner"]
  #[doc = "chooses the source port and transaction independently for each request."]
  pub fn recursive(
    server: InternetAddress,
    id: u16,
    name: &str,
    version: InternetVersion,
    buffer: &'a mut [u8],
  ) -> Result<Self, Error> {
    Self::encode(server, id, (name, version), Mode::Recursive, buffer)
  }

  pub(crate) fn encode(
    server: InternetAddress,
    id: u16,
    (name, version): (&str, InternetVersion),
    mode: Mode,
    buffer: &'a mut [u8],
  ) -> Result<Self, Error> {
    let (host, packet) = reserve(name, buffer)?;
    let (header, question) = packet
      .split_first_chunk_mut::<12>()
      .ok_or(Error::BufferTooSmall)?;
    let [a, b] = id.to_be_bytes();
    let flags = match mode {
      Mode::Recursive => 1,
      Mode::Isolated => 0,
    };
    *header = [a, b, flags, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    write_question(host, version, question)?;
    let Ok(peer) = InternetEndpoint::new(server, 53);
    Ok(Self {
      peer,
      packet,
      version,
      mode,
    })
  }

  pub fn datagram(&self) -> Result<(InternetEndpoint, &[u8]), Never> {
    Ok((self.peer, self.packet))
  }

  #[doc = "Inspect one datagram from the question's socket. Return the first"]
  #[doc = "direct address only after validating the complete answer section."]
  #[doc = "Ignore unrelated, malformed, truncated and unsupported replies."]
  pub fn answer(
    &self,
    source: InternetEndpoint,
    packet: &[u8],
  ) -> Result<Option<InternetAddress>, Never> {
    let Ok(peer) = Identity::<InternetEndpoint>::SCHEMA.equivalent(&source, &self.peer);

    match (peer, packet.len()) {
      (Equivalence::Equal, 12..=512) => {}
      _ => return Ok(None),
    }

    Ok(match self.decode(packet) {
      Ok(address) => Some(address),
      Err(Rejected) => None,
    })
  }

  fn decode(&self, packet: &[u8]) -> Result<InternetAddress, Rejected> {
    let id = self.packet.first_chunk::<2>().ok_or(Rejected)?;
    let response = packet.strip_prefix(id).ok_or(Rejected)?;
    let (fields, body) = response.split_first_chunk::<10>().ok_or(Rejected)?;
    let count = self.mode.answer_count(fields)?;
    let question = self.packet.get(12..).ok_or(Rejected)?;
    self.addresses(question, body, count)
  }

  fn addresses(
    &self,
    question: &[u8],
    body: &[u8],
    count: u8,
  ) -> Result<InternetAddress, Rejected> {
    let mut records = body.strip_prefix(question).ok_or(Rejected)?;
    let mut first = None;

    for _ in 0..count {
      let (address, rest) = self.record(question, records)?;
      first = first.or(Some(address));
      records = rest;
    }

    match records {
      [] => first.ok_or(Rejected),
      [_, ..] => Err(Rejected),
    }
  }

  fn record<'record>(
    &self,
    question: &[u8],
    records: &'record [u8],
  ) -> Result<(InternetAddress, &'record [u8]), Rejected> {
    let (name, kind) = question.split_last_chunk::<4>().ok_or(Rejected)?;
    let fields = self.mode.owner(name, records)?;
    let data = fields.strip_prefix(kind).ok_or(Rejected)?;
    let payload = self.mode.skip_ttl(data)?;
    address(self.version, payload)
  }
}

impl Mode {
  fn answer_count(self, fields: &[u8; 10]) -> Result<u8, Rejected> {
    match (self, *fields) {
      (Self::Isolated, [0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0]) => Ok(1),
      (Self::Recursive, [0x81 | 0x85, 0x80 | 0xa0, 0, 1, 0, n @ 1..=8, 0, 0, 0, 0]) => Ok(n),
      _ => Err(Rejected),
    }
  }

  fn owner<'a>(self, name: &[u8], records: &'a [u8]) -> Result<&'a [u8], Rejected> {
    match (self, records) {
      (_, [0xc0, 12, rest @ ..]) => Ok(rest),
      (Self::Recursive, _) => records.strip_prefix(name).ok_or(Rejected),
      (Self::Isolated, _) => Err(Rejected),
    }
  }

  fn skip_ttl(self, data: &[u8]) -> Result<&[u8], Rejected> {
    match (self, data) {
      (Self::Isolated, [0, 0, 0, 0, payload @ ..])
      | (Self::Recursive, [_, _, _, _, payload @ ..]) => Ok(payload),
      _ => Err(Rejected),
    }
  }
}

fn reserve<'a, 'b>(
  name: &'a str,
  buffer: &'b mut [u8],
) -> Result<(&'a str, &'b mut [u8]), Error> {
  let host = match name.strip_suffix('.') {
    Some(absolute) => absolute,
    None => name,
  };
  let Ok(size) = console_core_number_conversion::fitted::<_, u32>(host.len());
  let length = match size {
    1..=253 => size.checked_add(18).ok_or(Error::InvalidName)?,
    _ => return Err(Error::InvalidName),
  };
  let Ok(end) = console_core_number_conversion::index(length);
  let packet = buffer.get_mut(..end).ok_or(Error::BufferTooSmall)?;
  Ok((host, packet))
}

fn write_question(
  host: &str,
  version: InternetVersion,
  mut output: &mut [u8],
) -> Result<(), Error> {
  for label in host.split('.') {
    let next = write_label(label, output)?;
    output = next;
  }

  let kind = match version {
    InternetVersion::InternetProtocolVersion4 => 1,
    InternetVersion::InternetProtocolVersion6 => 28,
  };
  let tail = output.first_chunk_mut::<5>().ok_or(Error::BufferTooSmall)?;
  *tail = [0, 0, kind, 0, 1];
  Ok(())
}

fn write_label<'a>(label: &str, output: &'a mut [u8]) -> Result<&'a mut [u8], Error> {
  let (size, rest) = output.split_first_mut().ok_or(Error::BufferTooSmall)?;
  let length = label_size(label)?;
  *size = length;
  let (target, next) = rest
    .split_at_mut_checked(label.len())
    .ok_or(Error::BufferTooSmall)?;

  for (place, byte) in target.iter_mut().zip(label.bytes()) {
    let character = hostname_byte(byte)?;
    *place = character;
  }

  Ok(next)
}

fn hostname_byte(byte: u8) -> Result<u8, Error> {
  match byte {
    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' => Ok(byte),
    _ => Err(Error::InvalidName),
  }
}

fn label_size(label: &str) -> Result<u8, Error> {
  let length = u8::try_from(label.len()).map_err(|_| Error::InvalidName)?;

  match (length, label.as_bytes()) {
    (_, [b'-', ..] | [.., b'-']) => Err(Error::InvalidName),
    (1..=63, _) => Ok(length),
    _ => Err(Error::InvalidName),
  }
}

fn address(
  version: InternetVersion,
  record: &[u8],
) -> Result<(InternetAddress, &[u8]), Rejected> {
  match (version, record) {
    (InternetVersion::InternetProtocolVersion4, [0, 4, body @ ..]) => {
      let (octets, rest) = body.split_first_chunk::<4>().ok_or(Rejected)?;
      let Ok(value) = InternetAddress::v4(*octets);
      Ok((value, rest))
    }
    (InternetVersion::InternetProtocolVersion6, [0, 16, body @ ..]) => {
      let (octets, rest) = body.split_first_chunk::<16>().ok_or(Rejected)?;
      let value = InternetProtocolVersion6Address::from_octets(*octets);
      Ok((InternetAddress::InternetProtocolVersion6(value), rest))
    }
    _ => Err(Rejected),
  }
}
