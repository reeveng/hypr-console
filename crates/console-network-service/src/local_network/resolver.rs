//! Single-name DNS for the isolated test LAN. The server and allowed
//! address are pinned. Accept only the fixture's exact authoritative,
//! nonrecursive, zero-TTL response. Never cache or follow a referral.

pub(super) const SERVER: [u8; 4] = [10, 0, 2, 53];
const QUESTION: &[u8; 18] = b"\x07console\x04test\0\0\x01\0\x01";
const HEADER: [u8; 10] = [0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
const REPLY: [u8; 10] = [0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0];
const ANSWER: [u8; 12] = [0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4];

pub(super) fn query(port: u16) -> Result<[u8; 30], console_core_never::Never> {
  let mut packet = [0; 30];
  let bytes = port
    .to_be_bytes()
    .into_iter()
    .chain(HEADER)
    .chain(QUESTION.iter().copied());

  for (target, value) in packet.iter_mut().zip(bytes) {
    *target = value;
  }

  Ok(packet)
}

pub(super) fn resolve(
  port: u16,
  packet: &[u8],
) -> Result<Option<[u8; 4]>, console_core_never::Never> {
  let expected = port
    .to_be_bytes()
    .into_iter()
    .chain(REPLY)
    .chain(QUESTION.iter().copied())
    .chain(ANSWER)
    .chain(SERVER);

  Ok(packet.iter().copied().eq(expected).then_some(SERVER))
}
