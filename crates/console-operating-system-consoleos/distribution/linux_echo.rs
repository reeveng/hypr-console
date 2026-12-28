//! Two Linux processes with one connected socket each, pinned by the parent.
//! Match the native benchmark's 24-byte packet, warmup and timed exchange counts.
#![forbid(unsafe_code)]

use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const WARMUP: u64 = 1_000;
const EXCHANGES: u64 = 20_000;

fn echo(mut socket: UnixStream) -> io::Result<()> {
  let mut packet = [0; 24];
  for _ in 0..WARMUP + EXCHANGES {
    socket.read_exact(&mut packet)?;
    socket.write_all(&packet)?;
  }
  Ok(())
}

fn exchanges(socket: &mut UnixStream, first: u64, count: u64) -> io::Result<()> {
  let mut reply = [0; 24];
  for number in first..first + count {
    let packet = [number.to_le_bytes(), [0; 8], number.to_le_bytes()];
    socket.write_all(packet.as_flattened())?;
    socket.read_exact(&mut reply)?;
    if reply != *packet.as_flattened() {
      return Err(io::Error::other("incorrect Linux echo"));
    }
  }
  Ok(())
}

fn trial() -> io::Result<Duration> {
  let (mut client, server) = UnixStream::pair()?;
  client.set_read_timeout(Some(Duration::from_secs(10)))?;
  let mut child = Command::new(std::env::current_exe()?)
    .arg("server")
    .stdin(Stdio::from(OwnedFd::from(server)))
    .spawn()?;
  let result = exchanges(&mut client, 0, WARMUP).and_then(|()| {
    let start = Instant::now();
    exchanges(&mut client, WARMUP, EXCHANGES)?;
    Ok(start.elapsed())
  });
  drop(client);
  let status = child.wait()?;
  if !status.success() {
    return Err(io::Error::other("Linux echo server failed"));
  }
  result
}

fn main() -> io::Result<()> {
  if std::env::args_os().nth(1).is_some() {
    use std::os::fd::AsFd;
    return echo(UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?));
  }
  for number in 0..7 {
    let elapsed = trial()?;
    println!(
      "Linux IPC unix-stream trial={number} exchanges={EXCHANGES} elapsed_ns={}",
      elapsed.as_nanos()
    );
  }
  Ok(())
}
