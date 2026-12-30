//! Validate CBOR-wrapped authenticator data before sending it to the relying party.
//! The relying party still verifies the challenge, origin and signature.

use crate::{Challenge, Register, Registration, Verification};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_checksums::sha256;
use console_core_number_conversion::{fixed_index, index};
use std::io;

fn data_bytes(encoded: &[u8]) -> io::Result<&[u8]> {
  let (size, data) = match encoded {
    [0x58, length, rest @ ..] => (u64::from(*length), rest),
    [0x59, a, b, rest @ ..] => (u64::from(u16::from_be_bytes([*a, *b])), rest),
    [0x5a, a, b, c, d, rest @ ..] => (u64::from(u32::from_be_bytes([*a, *b, *c, *d])), rest),
    _ => return Err(io::Error::from(io::ErrorKind::InvalidData)),
  };
  let Ok(length) = fixed_index(data.len());

  (matches!((size, size == length), (37.., true)))
    .then_some(data)
    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
}

fn checked(request: Challenge<'_>, value: &[u8]) -> io::Result<()> {
  let Ok(relying) = sha256::of(request.relying_party.as_bytes());
  let prefix = value.get(..32).ok_or(io::ErrorKind::InvalidData)?;
  let flags = value.get(32).ok_or(io::ErrorKind::InvalidData)?;
  let verified = matches!(
    (request.verification, flags & 4),
    (Verification::Preferred, _) | (_, 4)
  );

  (matches!((prefix == relying, flags & 1, verified), (true, 1, true)))
    .then_some(())
    .ok_or_else(|| io::Error::other("The security key could not confirm this sign-in."))
}

#[doc = "Omit the device certificate and AAGUID for a WebAuthn none attestation."]
pub fn attestation(request: &Register<'_>, bytes: &[u8], id: &[u8]) -> io::Result<Registration> {
  let data = data_bytes(bytes)?;
  checked(request.challenge, data)?;
  let flags = data.get(32).ok_or(io::ErrorKind::InvalidData)?;
  let size = data.get(53..55).ok_or(io::ErrorKind::InvalidData)?;
  let pair = size.try_into().map_err(io::Error::other)?;
  let length = u16::from_be_bytes(pair);
  let Ok(end) = index(55_u32.within_limits_add(u32::from(length)));

  (match (flags & 64, data.get(55..end), id.len(), end < data.len()) {
    (64, Some(credential), 1.., true) => (credential == id)
      .then_some(id)
      .is_some_and(|identifier| !request.excluded.iter().any(|old| old == identifier)),
    _ => false,
  })
  .then_some(())
  .ok_or_else(|| io::Error::other("The security key did not create a new credential."))?;

  let mut object = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData".to_vec();
  let header = bytes.strip_suffix(data).ok_or(io::ErrorKind::InvalidData)?;
  let prefix = data.get(..37).ok_or(io::ErrorKind::InvalidData)?;
  let tail = data.get(53..).ok_or(io::ErrorKind::InvalidData)?;
  object.extend_from_slice(header);
  object.extend_from_slice(prefix);
  object.extend_from_slice(&[0; 16]);
  object.extend_from_slice(tail);
  Ok(Registration {
    attestation_object: object,
  })
}

pub fn assertion_data<'a>(request: Challenge<'_>, bytes: &'a [u8]) -> io::Result<&'a [u8]> {
  let data = data_bytes(bytes)?;
  checked(request, data)?;
  Ok(data)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn assertion_requires_the_requested_party_presence_and_verification() -> io::Result<()> {
    let request = Challenge {
      relying_party: "example.test",
      client_data: b"challenge",
      verification: Verification::Required,
    };
    let Ok(hash) = sha256::of(request.relying_party.as_bytes());
    let mut bytes = vec![0x58, 37];
    bytes.extend_from_slice(&hash);

    for flags in [0, 1, 4, 5] {
      let mut response = bytes.clone();
      response.extend_from_slice(&[flags, 0, 0, 0, 0]);

      match assertion_data(request, &response) {
        Ok(_) => assert_eq!(flags, 5),
        Err(fault) => {
          assert_eq!(fault.kind(), io::ErrorKind::Other);
          assert_ne!(flags, 5);
        }
      }

      let other = Challenge {
        relying_party: "other.test",
        ..request
      };
      assert!(
        matches!(assertion_data(other, &response), Err(fault) if fault.kind() == io::ErrorKind::Other)
      );
      response.push(0);
      assert!(
        matches!(assertion_data(request, &response), Err(fault) if fault.kind() == io::ErrorKind::InvalidData)
      );
    }

    Ok(())
  }
}
