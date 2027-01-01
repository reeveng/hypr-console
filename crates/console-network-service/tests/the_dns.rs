use console_core_networking::wire::{InternetAddress, InternetEndpoint, InternetVersion};
use console_network_service::dns::{Error, Query, QueryBuffer};

const V4: InternetVersion = InternetVersion::InternetProtocolVersion4;
const V6: InternetVersion = InternetVersion::InternetProtocolVersion6;
const SERVER: InternetAddress = {
  let Ok(address) = InternetAddress::v4([192, 0, 2, 1]);
  address
};
const NAME: &[u8] = b"\x03www\x07example\x04test\0";
const A: &[u8] = b"\xc0\x0c\0\x01\0\x01\0\0\0\x1e\0\x04\xc0\0\x02\x02";
const HEADER: &[u8] = b"ID\x81\x80\0\x01\0\x01\0\0\0\0";
const ID: u16 = u16::from_be_bytes(*b"ID");

#[test]
fn the_complete_address_set_must_belong_to_this_question() -> Result<(), Error> {
  let mut buffer: QueryBuffer = [0; _];
  let query = Query::recursive(SERVER, ID, "www.example.test.", V4, &mut buffer)?;
  let Ok((peer, bytes)) = query.datagram();
  assert_eq!(
    peer,
    InternetEndpoint {
      addr: SERVER,
      port: 53
    }
  );
  let expected = [
    b"ID\x01\0\0\x01\0\0\0\0\0\0".as_slice(),
    NAME,
    b"\0\x01\0\x01",
  ]
  .concat();
  assert_eq!(bytes, expected);
  let mut response = [HEADER, NAME, b"\0\x01\0\x01", A].concat();
  let Ok(first) = InternetAddress::v4([192, 0, 2, 2]);
  assert_eq!(query.answer(peer, &response), Ok(Some(first)));
  assert_eq!(
    query.answer(
      InternetEndpoint {
        addr: first,
        port: 53
      },
      &response
    ),
    Ok(None)
  );
  assert_eq!(
    query.answer(InternetEndpoint { port: 54, ..peer }, &response),
    Ok(None)
  );

  let count = response.get_mut(7).ok_or(Error::BufferTooSmall)?;
  *count = 2;
  assert_eq!(query.answer(peer, &response), Ok(None));
  response.extend_from_slice(NAME);
  response.extend_from_slice(b"\0\x01\0\x01\0\0\0\x1e\0\x04\xc0\0\x02\x03");
  assert_eq!(query.answer(peer, &response), Ok(Some(first)));
  response.push(0);
  assert_eq!(query.answer(peer, &response), Ok(None));
  Ok(())
}

#[test]
fn ipv6_answers_check_lengths_flags_owner_and_every_question_field() -> Result<(), Error> {
  let mut buffer: QueryBuffer = [0; _];
  let query = Query::recursive(SERVER, ID, "www.example.test", V6, &mut buffer)?;
  let Ok((peer, bytes)) = query.datagram();
  assert_eq!(
    bytes.get(12..),
    Some(b"\x03www\x07example\x04test\0\0\x1c\0\x01".as_slice())
  );
  let ipv6 = b"\x20\x01\x0d\xb8\0\0\0\0\0\0\0\0\0\0\0\x02";
  let fields = b"\xc0\x0c\0\x1c\0\x01\0\0\0\x1e\0\x10";
  let response = [HEADER, NAME, b"\0\x1c\0\x01", fields, ipv6].concat();
  let Ok(address) = InternetAddress::v6([0x2001, 0xdb8, 0, 0, 0, 0, 0, 2]);
  assert_eq!(query.answer(peer, &response), Ok(Some(address)));

  for (offset, _) in response.iter().enumerate() {
    let truncated = response.get(..offset).ok_or(Error::BufferTooSmall)?;
    assert_eq!(query.answer(peer, truncated), Ok(None));
  }

  for offset in 0..40 {
    let mut invalid = response.clone();
    let byte = invalid.get_mut(offset).ok_or(Error::BufferTooSmall)?;
    *byte ^= 2;
    assert_eq!(query.answer(peer, &invalid), Ok(None));
  }

  Ok(())
}

#[test]
fn hostnames_and_output_are_bounded_before_transmission() -> Result<(), Error> {
  let mut buffer: QueryBuffer = [0; _];

  for name in [
    "",
    ".",
    "..",
    ".abc",
    "a..b",
    "ab..",
    "-a",
    "a-",
    "a_2",
    "é",
    "a\0b",
    "x:80",
    &"a".repeat(64),
  ] {
    let result = Query::recursive(SERVER, ID, name, V4, &mut buffer);
    assert_eq!(result, Err(Error::InvalidName));
  }

  let label = "a".repeat(63);
  let longest = format!("{label}.{label}.{label}.{}", "b".repeat(61));
  let question = Query::recursive(SERVER, ID, &longest, V6, &mut buffer)?;
  let Ok((_, bytes)) = question.datagram();
  assert_eq!(bytes.len(), 271);
  let too_long = Query::recursive(SERVER, ID, &format!("{longest}b"), V6, &mut buffer);
  assert_eq!(too_long, Err(Error::InvalidName));
  let mut short = [0; 18];
  let too_small = Query::recursive(SERVER, ID, "a", V6, &mut short);
  assert_eq!(too_small, Err(Error::BufferTooSmall));
  Ok(())
}
