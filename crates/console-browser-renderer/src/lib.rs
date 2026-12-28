//! Linux channels carry the same frame metadata as the Console kernel, with
//! one sealed memory descriptor alongside a frame and none alongside control.

#![forbid(unsafe_code)]

pub mod keys;
pub mod privacy;
pub mod tracking;

use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{BorrowedFd, OwnedFd};

pub use console_core_state_machine::portable::Effect;
use console_core_web_engine::{FrameLayout, Page, Request, decoded_request};
use console_operating_system_descriptors::{memory, packets};
use console_operating_system_files_local::transactions::descriptor_metadata;

type PacketBytes = [u8; 65_536];

pub const MAX_SIDE: u32 = 2048;
pub const RELEASED: &str = "frame-released";

pub fn worker_exit(
  engine: &str,
  result: io::Result<()>,
) -> Result<std::process::ExitCode, console_core_never::Never> {
  Ok(match result {
    Ok(()) => std::process::ExitCode::SUCCESS,
    Err(error) => {
      console_core_logging::error!("{engine} renderer: {error}");
      std::process::ExitCode::FAILURE
    }
  })
}

pub struct Packet {
  pub line: String,
  pub frame: Option<OwnedFd>,
}

pub trait RendererChannel {
  fn send(
    &mut self,
    socket: BorrowedFd<'_>,
    line: &str,
    frame: Option<&OwnedFd>,
  ) -> io::Result<()>;

  fn receive(&mut self, socket: BorrowedFd<'_>) -> io::Result<Packet>;
}

pub enum Instruction {
  Release,
  Command(Request),
}

impl Instruction {
  fn read(packet: Packet) -> io::Result<Option<Self>> {
    match packet.frame {
      Some(_unexpected) => return Err(invalid("a renderer request carried frame memory")),
      None => {}
    }

    match packet.line.as_str() {
      RELEASED => Ok(Some(Self::Release)),
      line => {
        let Ok(request) = decoded_request(line);
        Ok(request.map(Self::Command))
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn instruction<Channel: RendererChannel>(
  socket: BorrowedFd<'_>,
) -> impl Effect<Option<Instruction>, io::Error, Channel> {
  move |channel: &mut Channel| channel.receive(socket).and_then(Instruction::read)
}

#[must_use = "this effect does nothing until it is run"]
pub fn opening_page<Channel: RendererChannel>(
  socket: BorrowedFd<'_>,
) -> impl Effect<Page, io::Error, Channel> {
  move |channel: &mut Channel| {
    let first = instruction(socket).run(channel)?;
    let viewport = match first {
      Some(Instruction::Command(Request::Resize(size))) => size,
      Some(_) | None => return Err(invalid("the first renderer request must set the viewport")),
    };

    let second = instruction(socket).run(channel)?;
    page_at(viewport, second)
  }
}

fn page_at(
  viewport: console_core_geometry::Size<u32>,
  request: Option<Instruction>,
) -> io::Result<Page> {
  match request {
    Some(Instruction::Command(Request::Open(address))) => Ok(Page { viewport, address }),
    Some(_) | None => Err(invalid("the second renderer request must open the page")),
  }
}

pub trait FrameStorage {
  fn seal(&mut self, pixels: &[u8]) -> io::Result<OwnedFd>;

  fn validate(&mut self, frame: &OwnedFd, layout: FrameLayout) -> io::Result<()>;
}

pub struct LocalRenderer;

impl LocalRenderer {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl RendererChannel for LocalRenderer {
  fn send(
    &mut self,
    socket: BorrowedFd<'_>,
    line: &str,
    frame: Option<&OwnedFd>,
  ) -> io::Result<()> {
    send_packet(socket, line, frame)
  }

  fn receive(&mut self, socket: BorrowedFd<'_>) -> io::Result<Packet> {
    receive_packet(socket)
  }
}

impl FrameStorage for LocalRenderer {
  fn seal(&mut self, pixels: &[u8]) -> io::Result<OwnedFd> {
    seal_pixels(pixels)
  }

  fn validate(&mut self, frame: &OwnedFd, layout: FrameLayout) -> io::Result<()> {
    validate_frame(frame, layout)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn send<Channel: RendererChannel>(
  socket: BorrowedFd<'_>,
  line: &str,
  frame: Option<&OwnedFd>,
) -> impl Effect<(), io::Error, Channel> {
  move |channel: &mut Channel| channel.send(socket, line, frame)
}

#[must_use = "this effect does nothing until it is run"]
pub fn receive<Channel: RendererChannel>(
  socket: BorrowedFd<'_>,
) -> impl Effect<Packet, io::Error, Channel> {
  move |channel: &mut Channel| channel.receive(socket)
}

#[must_use = "this effect does nothing until it is run"]
pub fn sealed<Storage: FrameStorage>(pixels: &[u8]) -> impl Effect<OwnedFd, io::Error, Storage> {
  move |storage: &mut Storage| storage.seal(pixels)
}

#[must_use = "this effect does nothing until it is run"]
pub fn validate<Storage: FrameStorage>(
  frame: &OwnedFd,
  layout: FrameLayout,
) -> impl Effect<(), io::Error, Storage> {
  move |storage: &mut Storage| storage.validate(frame, layout)
}

fn outgoing(line: &str) -> io::Result<&[u8]> {
  let payload = line.as_bytes();

  match (payload, payload.len().cmp(&size_of::<PacketBytes>())) {
    ([_, ..], Ordering::Less | Ordering::Equal) => Ok(payload),
    ([], _) | (_, Ordering::Greater) => Err(invalid("invalid engine message length")),
  }
}

fn send_packet(socket: BorrowedFd<'_>, line: &str, frame: Option<&OwnedFd>) -> io::Result<()> {
  let payload = outgoing(line)?;
  packets::send(socket, payload, frame)
}

fn receive_packet(socket: BorrowedFd<'_>) -> io::Result<Packet> {
  let mut bytes: PacketBytes = [0; _];
  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "The received byte count is a native slice index into this packet."
    )
  )]
  let (length, frame) = packets::receive(socket, &mut bytes)?;
  let payload = bytes
    .get(..length)
    .ok_or_else(|| invalid("invalid engine message length"))?;
  let line = std::str::from_utf8(payload).map_err(io::Error::other)?;

  Ok(Packet {
    line: line.to_owned(),
    frame,
  })
}

fn seal_pixels(pixels: &[u8]) -> io::Result<OwnedFd> {
  let fd = memory::sealable("console-browser-frame")?;
  let mut file = File::from(fd);
  file.write_all(pixels)?;
  memory::freeze(&file)?;
  Ok(OwnedFd::from(file))
}

fn validate_frame(frame: &OwnedFd, layout: FrameLayout) -> io::Result<()> {
  let protection = memory::protection(frame)?;
  let () = (protection == memory::Protection::Immutable)
    .then_some(())
    .ok_or_else(|| invalid("frame memory must be immutable"))?;
  let stat = descriptor_metadata(frame)?;
  (u64::try_from(stat.st_size) == Ok(layout.bytes))
    .then_some(())
    .ok_or_else(|| invalid("frame memory must match its dimensions"))
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the renderer projects use this constructor to supply an io::Error to map_err and ok_or_else"
  )
)]
pub fn invalid(message: &'static str) -> io::Error {
  io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Size;

  #[test]
  fn the_window_refuses_writable_or_wrong_sized_frames() -> io::Result<()> {
    let layout = FrameLayout::rgba(Size {
      width: 1,
      height: 1,
    })
    .map_err(|_invalid_layout| invalid("one pixel fits"))?;
    let immutable = LocalRenderer::run(sealed(&[1, 2, 3, 255]))?;

    LocalRenderer::run(validate(&immutable, layout))?;

    let wrong_size = LocalRenderer::run(sealed(&[0; 8]))?;

    assert_eq!(
      LocalRenderer::run(validate(&wrong_size, layout)).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::InvalidData)
    );
    reject_writable(layout)
  }

  fn reject_writable(layout: FrameLayout) -> io::Result<()> {
    let writable = memory::fixed_size("unsealed-frame", layout.bytes)?;
    assert_eq!(
      LocalRenderer::run(validate(&writable, layout)).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::InvalidData)
    );

    Ok(())
  }
}
