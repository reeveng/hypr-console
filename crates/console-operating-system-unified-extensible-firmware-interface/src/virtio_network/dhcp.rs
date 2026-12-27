//! A DHCPDISCOVER probe for the isolated QEMU LAN. Accept only the offer
//! corresponding to this attempt. This fixture never requests a lease.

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
  let header = bytes.first_chunk::<240>().ok_or(Error::Frame)?;
  let xid = match header {
    [2, 1, 6, 0, a, b, c, d, ..] => [*a, *b, *c, *d],
    _ => return Ok(None),
  };
  let mac = header.get(28..34).ok_or(Error::Frame)?;
  check_identity(bytes, (xid, transaction), mac)
}

fn check_identity(
  bytes: &[u8],
  (xid, transaction): ([u8; 4], [u8; 4]),
  mac: &[u8],
) -> Result<Option<[u8; 4]>, Error> {
  match (xid == transaction, mac == MAC) {
    (true, true) => address(bytes),
    _ => Ok(None),
  }
}

fn address(bytes: &[u8]) -> Result<Option<[u8; 4]>, Error> {
  let address = bytes.get(16..20).ok_or(Error::Frame)?;
  let options = bytes.get(236..).ok_or(Error::Frame)?;

  match (address, options) {
    ([10, 0, 2, last @ 15..=30], [99, 130, 83, 99, rest @ ..]) => {
      let found = offered(rest)?;
      Ok(found.map(|()| [10, 0, 2, *last]))
    }
    _ => Ok(None),
  }
}

fn offered(mut options: &[u8]) -> Result<Option<()>, Error> {
  let mut found = None;

  for _ in options {
    let next = advance(options, found)?;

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

fn advance(options: &[u8], found: Option<()>) -> Result<Step<'_>, Error> {
  let option = read_option(options)?;

  Ok(match (option, found) {
    (OptionField::End, _) => Step::Done(found),
    (OptionField::Skip(rest), _) => Step::Continue(rest, found),
    (OptionField::Message(2, rest), None) => Step::Continue(rest, Some(())),
    (OptionField::Message(_, _), _) => Step::Done(None),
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
