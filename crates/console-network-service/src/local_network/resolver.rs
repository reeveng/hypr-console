//! Keep the isolated fixture pinned to one name, resolver and address.

use super::Error;
use crate::dns::{Mode, Query};
use console_core_networking::wire::{InternetAddress, InternetEndpoint, InternetVersion};

pub(super) const SERVER: [u8; 4] = [10, 0, 2, 53];

pub(super) fn query(port: u16, storage: &mut [u8; 30]) -> Result<Query<'_>, Error> {
  let Ok(server) = InternetAddress::v4(SERVER);
  Query::encode(
    server,
    port,
    ("console.test", InternetVersion::InternetProtocolVersion4),
    Mode::Isolated,
    storage,
  )
  .map_err(|_| Error::Frame)
}

pub(super) fn resolve(
  port: u16,
  source: InternetEndpoint,
  packet: &[u8],
) -> Result<Option<[u8; 4]>, Error> {
  let mut storage = [0; 30];
  let question = query(port, &mut storage)?;
  let Ok(answer) = question.answer(source, packet);
  Ok(match answer {
    Some(InternetAddress::InternetProtocolVersion4(address)) => match address.octets() {
      SERVER => Some(SERVER),
      _ => None,
    },
    Some(InternetAddress::InternetProtocolVersion6(_)) | None => None,
  })
}
