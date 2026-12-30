//! DHCP handshake for the isolated QEMU LAN. Match the adapter, transaction,
//! offered address, expected phase and server before making a request.

use super::{Error, MAC};
use console_core_never::Never;
use console_core_number_conversion::index;

pub(super) fn discover(transaction: [u8; 4]) -> Result<[u8; 300], Never> {
  let mut packet = [0; 300];

  for (destination, source) in packet.iter_mut().zip(
    [1, 1, 6, 0]
      .into_iter()
      .chain(transaction)
      .chain([0, 0, 128, 0]),
  ) {
    *destination = source;
  }

  for (destination, source) in packet.iter_mut().skip(28).zip(MAC) {
    *destination = source;
  }

  for (destination, source) in packet
    .iter_mut()
    .skip(236)
    .zip([99, 130, 83, 99, 53, 1, 1, 255])
  {
    *destination = source;
  }

  Ok(packet)
}

pub(super) fn offer(bytes: &[u8], transaction: [u8; 4]) -> Result<Option<[u8; 4]>, Error> {
  reply(bytes, transaction, 2)
}

pub(super) fn acknowledge(bytes: &[u8], transaction: [u8; 4]) -> Result<Option<[u8; 4]>, Error> {
  reply(bytes, transaction, 5)
}

pub(super) fn request(transaction: [u8; 4], address: [u8; 4]) -> Result<[u8; 300], Never> {
  let Ok(mut packet) = discover(transaction);

  for (place, byte) in packet.iter_mut().skip(240).zip(
    [53, 1, 3, 50, 4]
      .into_iter()
      .chain(address)
      .chain([54, 4, 10, 0, 2, 2, 255]),
  ) {
    *place = byte;
  }

  Ok(packet)
}

fn reply(bytes: &[u8], transaction: [u8; 4], expected: u8) -> Result<Option<[u8; 4]>, Error> {
  let header = bytes.first_chunk::<240>().ok_or(Error::Frame)?;
  let xid = match header {
    [2, 1, 6, 0, a, b, c, d, ..] => [*a, *b, *c, *d],
    _ => return Ok(None),
  };
  let mac = header.get(28..34).ok_or(Error::Frame)?;
  check_identity(bytes, (xid, transaction), mac, expected)
}

fn check_identity(
  bytes: &[u8],
  (xid, transaction): ([u8; 4], [u8; 4]),
  mac: &[u8],
  expected: u8,
) -> Result<Option<[u8; 4]>, Error> {
  match (xid == transaction, mac == MAC) {
    (true, true) => address(bytes, expected),
    _ => Ok(None),
  }
}

fn address(bytes: &[u8], expected: u8) -> Result<Option<[u8; 4]>, Error> {
  let address = bytes.get(16..20).ok_or(Error::Frame)?;
  let options = bytes.get(236..).ok_or(Error::Frame)?;

  match (address, options) {
    ([10, 0, 2, last @ 15..=30], [99, 130, 83, 99, rest @ ..]) => {
      let found = offered(rest, expected)?;
      Ok(found.map(|()| [10, 0, 2, *last]))
    }
    _ => Ok(None),
  }
}

fn offered(mut options: &[u8], expected: u8) -> Result<Option<()>, Error> {
  let mut found = None;

  for _ in options {
    let next = advance(options, found, expected)?;

    match next {
      Step::Done(result) => return Ok(result),
      Step::Continue(rest, seen) => {
        options = rest;
        found = seen;
      }
    }
  }

  Err(Error::Frame)
}

enum Step<'a> {
  Done(Option<()>),
  Continue(&'a [u8], Option<()>),
}

fn advance(options: &[u8], found: Option<()>, expected: u8) -> Result<Step<'_>, Error> {
  let option = read_option(options)?;

  Ok(match (option, found) {
    (OptionField::End, _) => Step::Done(found),
    (OptionField::Skip(rest), _) => Step::Continue(rest, found),
    (OptionField::Message(kind, rest), None) => {
      let Ok(next) = message(rest, kind.cmp(&expected));
      next
    }
    (OptionField::Message(_, _), Some(())) => Step::Done(None),
  })
}

fn message(rest: &[u8], kind: core::cmp::Ordering) -> Result<Step<'_>, Never> {
  Ok(match kind {
    core::cmp::Ordering::Equal => Step::Continue(rest, Some(())),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Step::Done(None),
  })
}

enum OptionField<'a> {
  End,
  Skip(&'a [u8]),
  Message(u8, &'a [u8]),
}

fn read_option(bytes: &[u8]) -> Result<OptionField<'_>, Error> {
  match bytes {
    [0, rest @ ..] => Ok(OptionField::Skip(rest)),
    [255, ..] => Ok(OptionField::End),
    [53, 1, kind, rest @ ..] => Ok(OptionField::Message(*kind, rest)),
    [53, ..] | [] | [_] => Err(Error::Frame),
    [_, length, rest @ ..] => {
      let Ok(count) = index(u32::from(*length));
      rest.get(count..).map(OptionField::Skip).ok_or(Error::Frame)
    }
  }
}
