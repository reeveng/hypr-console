//! Single-name Ethernet fixture. No listener and no upstream resolver.
use super::{BoundToParent, Failure, alongside};
use console_operating_system_workers::{HostWorkers, Worker, Workers};
use console_operating_system_atomic_writes::{LocalFiles, read_bounded_bytes};
use console_core_computer_concepts::Equality;
use console_core_iteration::{Step, iterate};
use console_core_number_conversion::{fixed_index, index};
use console_operating_system_processes::pipe::{LocalPipes, TimedPipe, TimedReadPipe};
use console_core_time::Duration;
use console_operating_system_waiting::clock::SystemMonotonicClock;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::Command;

const MAC: &[u8] = b"\x52\x54\0\0\0\x35";
const ADDRESS: &[u8] = &[10, 0, 2, 53];
const QUESTION: &[u8] = b"\x07console\x04test\0\0\x01\0\x01";

fn attach(command: &mut Command) -> Result<(Link, std::path::PathBuf), Failure> {
  let work = command
    .get_current_dir()
    .ok_or("missing fixture directory")?;
  let root = work.join("lan");
  // QEMU mirrors guest requests to the peer. Only fixture replies enter
  // the opposite direction. Both pipe endpoints expire with the child.
  let (reader, outgoing) = io::pipe()?;
  let (incoming, writer) = io::pipe()?;
  let out = BoundToParent::inherit(command, OwnedFd::from(outgoing))?;
  let input = BoundToParent::inherit(command, OwnedFd::from(incoming))?;
  command.args([
    "-chardev", &format!("file,id=questions,path=/dev/fd/{out}"),
    "-chardev", &format!("file,id=answers,path=/dev/null,input-path=/dev/fd/{input}"),
    "-object", "filter-mirror,id=mirror,netdev=lan,queue=rx,outdev=questions",
    "-object", "filter-redirector,id=resolver,netdev=lan,queue=tx,indev=answers",
  ]);
  let server = Link::open(reader, writer)?;
  Ok((server, root))
}

pub(super) fn with_guest(
  mut command: Command,
  run: impl FnOnce(&mut BoundToParent) -> Result<(), Failure>,
) -> Result<(), Failure> {
  let network = command
    .get_args()
    .any(|arg| arg == "hubport,id=card,hubid=0");

  match Equality::from(network) {
    Equality::Unequal => launch(command, run),
    Equality::Equal => {
      let (server, root) = attach(&mut command)?;
      let fixture = Fixture::start(server, root)?;
      let result = launch(command, run);
      fixture.stop()?;
      result
    }
  }
}

struct Fixture {
  worker: Worker,
  finished: std::sync::mpsc::Receiver<io::Result<()>>,
}

impl Fixture {
  fn start(link: Link, root: std::path::PathBuf) -> io::Result<Self> {
    let (done, finished) = std::sync::mpsc::sync_channel(1);
    let worker = HostWorkers::default().start("guest-resolver".to_owned(), move || {
      let outcome = serve(link, &root);
      let _receiver_closed = done.send(outcome);
    })?;
    Ok(Self {
      worker,
      finished,
    })
  }

  fn stop(self) -> Result<(), Failure> {
    let served = self.finished.recv_timeout(FRAME_TIMEOUT)?;
    self
      .worker
      .join()
      .map_err(|_panic| "fixture thread failed")?;
    served?;
    Ok(())
  }
}

fn launch(
  mut command: Command,
  run: impl FnOnce(&mut BoundToParent) -> Result<(), Failure>,
) -> Result<(), Failure> {
  let spawned = console_operating_system::Effect::run(alongside(), &mut command);
  drop(command);
  let mut guest = spawned?;
  run(&mut guest)
}

const FRAME_TIMEOUT: Duration = Duration::from_secs(10);

struct Link {
  input: TimedReadPipe,
  output: TimedPipe,
}

impl Link {
  fn open(reader: io::PipeReader, writer: io::PipeWriter) -> io::Result<Self> {
    let input = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(reader)))?;
    let output = LocalPipes::run(TimedPipe::new(OwnedFd::from(writer)))?;
    Ok(Self { input, output })
  }

  fn receive(input: &TimedReadPipe, buffer: &mut [u8]) -> io::Result<()> {
    let Ok(start) = SystemMonotonicClock::observe();
    let deadline = start
      .checked_add(FRAME_TIMEOUT)
      .ok_or(io::ErrorKind::TimedOut)?;
    let Ok(needed) = fixed_index(buffer.len());
    let received = LocalPipes::run(input.read_until(buffer, deadline, &SystemMonotonicClock))?;
    let Ok(actual) = fixed_index(received.len());
    (actual == needed)
      .then_some(())
      .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))
  }

  fn read_frame<'a>(input: &TimedReadPipe, buffer: &'a mut [u8]) -> io::Result<&'a [u8]> {
    let mut prefix = [0; 4];
    Self::receive(input, &mut prefix)?;
    let Ok(length) = index(u32::from_be_bytes(prefix));
    let frame = buffer.get_mut(..length).ok_or(io::ErrorKind::InvalidData)?;
    Self::receive(input, frame)?;
    Ok(frame)
  }

  fn write_part<'a>(&self, bytes: &'a [u8]) -> io::Result<&'a [u8]> {
    let count = LocalPipes::run(self.output.write_some(bytes, FRAME_TIMEOUT))?;
    let Ok(written) = index(count);
    let tail = bytes.get(written..).ok_or(io::ErrorKind::InvalidData)?;
    Ok(tail)
  }

  fn send(&self, response: &[u8]) -> io::Result<()> {
    let size = u32::try_from(response.len()).map_err(io::Error::other)?;
    let message = [&size.to_be_bytes(), response].concat();
    let mut remaining = message.as_slice();

    for _ in &message {
      let tail = self.write_part(remaining)?;
      remaining = tail;

      match remaining {
        [] => return Ok(()),
        [_, ..] => {}
      }
    }

    Err(io::Error::from(io::ErrorKind::WriteZero))
  }

  fn exchange(&self, buffer: &mut [u8], root: &Path) -> io::Result<()> {
    let frame = Self::read_frame(&self.input, buffer)?;

    match answer(frame, root) {
      Ok(response) => self.send(&response),
      Err(NoReply) => Ok(()),
    }
  }
}

fn serve(link: Link, root: &Path) -> io::Result<()> {
  let buffer = vec![0; 65_536];
  iterate(buffer, |mut bytes| {
    let progress = match LocalPipes::run(link.input.wait_readable(FRAME_TIMEOUT)) {
      Ok(()) => link.exchange(&mut bytes, root),
      Err(error) => idle(error),
    };

    Ok(match progress {
      Ok(()) => Step::Again(bytes),
      Err(_closed_or_invalid_frame) => Step::Halt(()),
    })
  })
  .map_err(io::Error::other)
}

fn idle(error: io::Error) -> io::Result<()> {
  match Equality::from(error.kind() == io::ErrorKind::TimedOut) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(error),
  }
}

#[derive(Debug)]
struct NoReply;

fn answer(packet: &[u8], root: &Path) -> Result<Vec<u8>, NoReply> {
  let peer = packet.get(6..12).ok_or(NoReply)?;

  match packet.get(12..22) {
    Some(b"\x08\x06\0\x01\x08\0\x06\x04\0\x01") => arp(packet, peer),
    Some(_) => datagram(packet, peer, root),
    None => Err(NoReply),
  }
}

fn arp(packet: &[u8], peer: &[u8]) -> Result<Vec<u8>, NoReply> {
  (packet.get(38..42) == Some(ADDRESS))
    .then_some(())
    .ok_or(NoReply)?;
  let sender = packet.get(28..32).ok_or(NoReply)?;
  Ok(
    [
      peer,
      MAC,
      b"\x08\x06\0\x01\x08\0\x06\x04\0\x02",
      MAC,
      ADDRESS,
      peer,
      sender,
    ]
    .concat(),
  )
}

fn payload(packet: &[u8]) -> Result<&[u8], NoReply> {
  let destination = packet.get(..6);
  let kind = packet.get(12..15);
  let protocol = packet.get(23);
  let endpoints = packet.get(26..34);

  match (destination, kind, protocol, endpoints) {
    (Some(MAC), Some(b"\x08\0\x45"), Some(17), Some([10, 0, 2, 15, 10, 0, 2, 53])) => {
      packet.get(34..).ok_or(NoReply)
    }
    _ => Err(NoReply),
  }
}

fn datagram(packet: &[u8], peer: &[u8], root: &Path) -> Result<Vec<u8>, NoReply> {
  let data = payload(packet)?;
  let (udp, body) = data.split_first_chunk::<8>().ok_or(NoReply)?;
  let [a, b, c, d, e, f, _, _] = *udp;
  let length = u16::from_be_bytes([e, f]).checked_sub(8).ok_or(NoReply)?;
  let Ok(end) = index(length);
  let query = body.get(..end).ok_or(NoReply)?;
  let (port, reply) = respond(u16::from_be_bytes([c, d]), query, root)?;
  envelope(peer, [a, b], port, &reply)
}

fn respond(port: u16, query: &[u8], root: &Path) -> Result<(u16, Vec<u8>), NoReply> {
  match port {
    53 => dns(query).map(|response| (53, response)),
    69 => file_block(query, root).map(|response| (2069, response)),
    _ => Err(NoReply),
  }
}

fn dns(query: &[u8]) -> Result<Vec<u8>, NoReply> {
  let (id, body) = query.split_first_chunk::<2>().ok_or(NoReply)?;
  let question = body
    .strip_prefix(b"\0\0\0\x01\0\0\0\0\0\0")
    .ok_or(NoReply)?;
  (question == QUESTION).then_some(()).ok_or(NoReply)?;
  Ok(
    [
      id.as_slice(),
      b"\x84\0\0\x01\0\x01\0\0\0\0",
      QUESTION,
      b"\xc0\x0c\0\x01\0\x01\0\0\0\0\0\x04",
      ADDRESS,
    ]
    .concat(),
  )
}

fn file_block(query: &[u8], root: &Path) -> Result<Vec<u8>, NoReply> {
  let path = match query {
    b"\0\x01fresh.bin\0octet\0" => root.join("fresh.bin"),
    b"\0\x01demo.001\0octet\0" => root.join("demo.001"),
    b"\0\x01demo.002\0octet\0" => root.join("demo.002"),
    _ => return Err(NoReply),
  };
  let data = LocalFiles::run(read_bounded_bytes(&path, 511)).map_err(|_unavailable| NoReply)?;
  Ok([b"\0\x03\0\x01".as_slice(), &data].concat())
}

fn envelope(
  peer: &[u8],
  destination: [u8; 2],
  port: u16,
  reply: &[u8],
) -> Result<Vec<u8>, NoReply> {
  let length = u16::try_from(reply.len()).map_err(|_too_large| NoReply)?;
  let size = length.checked_add(8).ok_or(NoReply)?;
  let total = size.checked_add(20).ok_or(NoReply)?;
  let ip = header(total)?;
  Ok(
    [
      peer,
      MAC,
      b"\x08\0",
      &ip,
      &port.to_be_bytes(),
      &destination,
      &size.to_be_bytes(),
      b"\0\0",
      reply,
    ]
    .concat(),
  )
}

fn header(total: u16) -> Result<[u8; 20], NoReply> {
  let [high, low] = total.to_be_bytes();
  let mut ip = [
    0x45_u8, 0, high, low, 0, 0, 0, 0, 0x40, 17, 0, 0, 10, 0, 2, 53, 10, 0, 2, 15,
  ];
  let sum = ip
    .as_chunks::<2>()
    .0
    .iter()
    .map(|word| u32::from(u16::from_be_bytes(*word)))
    .sum::<u32>();
  let folded = (sum & 65535)
    .checked_add(sum.wrapping_shr(16))
    .ok_or(NoReply)?;
  let final_sum = (folded & 65535)
    .checked_add(folded.wrapping_shr(16))
    .ok_or(NoReply)?;
  let checksum = u16::try_from(final_sum).map_err(|_overflow| NoReply)?;
  let field = ip
    .get_mut(10..12)
    .and_then(<[u8]>::first_chunk_mut::<2>)
    .ok_or(NoReply)?;
  *field = (!checksum).to_be_bytes();
  Ok(ip)
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write;

  fn local_link() -> io::Result<(Link, io::PipeWriter)> {
    let (reader, writer) = io::pipe()?;
    let copy = writer.try_clone()?;
    let input = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(reader)))?;
    let output = LocalPipes::run(TimedPipe::new(OwnedFd::from(copy)))?;

    Ok((Link { input, output }, writer))
  }

  #[test]
  fn local_frames_keep_their_length_and_reject_truncation() -> io::Result<()> {
    let (receiver, mut writer) = local_link()?;
    let mut buffer = [0; 32];

    receiver.send(b"fixture")?;
    let payload = Link::read_frame(&receiver.input, &mut buffer)?;
    assert_eq!(payload, b"fixture");
    writer.write_all(&33_u32.to_be_bytes())?;
    let oversized = Link::read_frame(&receiver.input, &mut buffer);
    assert!(matches!(oversized, Err(fault) if fault.kind() == io::ErrorKind::InvalidData));
    writer.write_all(b"\0\0\0\x05cut")?;
    drop(writer);
    drop(receiver.output);
    let truncated = Link::read_frame(&receiver.input, &mut buffer);
    assert!(matches!(truncated, Err(fault) if fault.kind() == io::ErrorKind::UnexpectedEof));
    Ok(())
  }

  #[test]
  fn replies_only_to_the_fixture_name_and_complete_packets() -> Result<(), NoReply> {
    let mut frame = vec![0; 42];
    frame[..6].copy_from_slice(MAC);
    frame[6..12].copy_from_slice(b"client");
    frame[12..15].copy_from_slice(b"\x08\0\x45");
    frame[23] = 17;
    frame[26..34].copy_from_slice(&[10, 0, 2, 15, 10, 0, 2, 53]);
    frame[34..38].copy_from_slice(&[1, 2, 0, 53]);
    frame.extend_from_slice(b"ID\0\0\0\x01\0\0\0\0\0\0");
    frame.extend_from_slice(QUESTION);
    let datagram = frame.get(34..).ok_or(NoReply)?;
    let length = u16::try_from(datagram.len()).map_err(|_too_large| NoReply)?;
    frame[38..40].copy_from_slice(&length.to_be_bytes());
    let root = Path::new(".");

    for end in 0..frame.len() {
      assert!(answer(&frame[..end], root).is_err());
    }

    let response = answer(&frame, root)?;
    assert_eq!(&response[..6], b"client");
    assert_eq!(&response[34..38], &[0, 53, 1, 2]);
    assert_eq!(&response[42..44], b"ID");
    assert!(response.ends_with(ADDRESS));
    let sum = response[14..34]
      .as_chunks::<2>()
      .0
      .iter()
      .map(|word| u32::from(u16::from_be_bytes(*word)))
      .sum::<u32>();
    assert_eq!((sum & 65535) + (sum >> 16), 65535);
    frame[55] ^= 1;
    assert!(answer(&frame, root).is_err());
    Ok(())
  }
}
