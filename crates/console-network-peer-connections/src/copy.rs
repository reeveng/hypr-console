//! One bounded message. Only the local operator can name a source or destination.

use crate::identity::Identity;
use crate::transport::{Pair, Protocol, read_frame};
use crate::{Failure, expect, incoming, outgoing, reply};
use console_operating_system_atomic_writes::{Effect, LocalFiles, create_private, read_bounded_bytes};
use console_core_bounded_reads::{bytes, run};
use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::path::Path;

const COPY_LIMIT: u64 = 8 * 1024 * 1024;

pub fn send(
  pair: Pair,
  address: SocketAddr,
  path: &Path,
  files: &mut LocalFiles,
) -> Result<&'static str, Failure> {
  let limit = u32::try_from(COPY_LIMIT)?;
  let data = read_bounded_bytes(path, limit).run(files)?;
  Identity::check_payload(&data)?;
  let stream = outgoing(address)?;
  let mut channel = pair.connect(stream, Protocol::Copy)?;
  send_copy(&mut channel, &data).map(|()| "Peer confirmed the copy")
}

pub fn receive(
  pair: Pair,
  address: SocketAddr,
  path: &Path,
  files: &mut LocalFiles,
) -> Result<&'static str, Failure> {
  let stream = incoming(address)?;
  let mut channel = pair.accept(stream, Protocol::Copy)?;
  receive_copy(&mut channel, path, files)?;

  Ok("Copy saved")
}

pub fn send_copy(channel: &mut (impl Read + Write), data: &[u8]) -> Result<(), Failure> {
  let length = u32::try_from(data.len())?;
  channel.write_all(&length.to_be_bytes())?;
  reply(channel, data)?;
  expect(channel, *b"DONE").map_err(|fault| {
    io::Error::new(
      fault.kind(),
      format!("copy unconfirmed, check the destination before retrying ({fault})"),
    )
  })?;

  Ok(())
}

fn body(channel: &mut impl Read) -> Result<Vec<u8>, Failure> {
  let mut header = [0; 4];
  read_frame(channel, &mut header)?;
  let length = u32::from_be_bytes(header);
  let bounded = u64::from(length).min(COPY_LIMIT);
  (bounded == u64::from(length))
    .then_some(())
    .ok_or_else(|| io::Error::from(io::ErrorKind::FileTooLarge))?;
  let data = run(channel.take(bounded), bytes(length))?;
  let actual = u32::try_from(data.len())?;
  (actual == length)
    .then_some(())
    .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;

  Ok(data)
}

pub fn receive_copy(
  channel: &mut (impl Read + Write),
  path: &Path,
  files: &mut LocalFiles,
) -> Result<(), Failure> {
  let data = body(channel)?;
  create_private(path, &data).run(files)?;
  reply(channel, b"DONE").map_err(|fault| {
    io::Error::new(
      fault.kind(),
      format!("copy saved but receipt failed ({fault})"),
    )
  })?;

  Ok(())
}
