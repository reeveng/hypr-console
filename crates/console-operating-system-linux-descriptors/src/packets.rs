//! Preserve packet boundaries and transfer at most one close-on-exec descriptor.
//! Reject both data and control truncation before handing ownership to the reader.

use rustix::net::{
  RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, RecvMsg, ReturnFlags,
  SendAncillaryBuffer, SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};
use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

#[doc = "Return two owned packet endpoints that close on exec."]
pub fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
  use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};
  socketpair(
    AddressFamily::UNIX,
    SocketType::SEQPACKET,
    SocketFlags::CLOEXEC,
    None,
  )
  .map_err(io::Error::from)
}

pub fn send(socket: BorrowedFd<'_>, payload: &[u8], frame: Option<&OwnedFd>) -> io::Result<()> {
  let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
  let mut control = SendAncillaryBuffer::new(&mut space);
  let rights = frame.map(|frame_2| [frame_2.as_fd()]);

  match &rights {
    None => {}
    Some(descriptors) => {
      control
        .push(SendAncillaryMessage::ScmRights(descriptors))
        .then_some(())
        .ok_or_else(|| {
          io::Error::new(
            io::ErrorKind::InvalidData,
            "could not attach the frame descriptor",
          )
        })?;
    }
  }

  sendmsg(
    socket,
    &[IoSlice::new(payload)],
    &mut control,
    SendFlags::NOSIGNAL,
  )
  .map(|_| ())
  .map_err(io::Error::from)
}

pub fn receive(socket: BorrowedFd<'_>, bytes: &mut [u8]) -> io::Result<(u64, Option<OwnedFd>)> {
  let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
  let mut control = RecvAncillaryBuffer::new(&mut space);
  let read = recvmsg(
    socket,
    &mut [IoSliceMut::new(bytes)],
    &mut control,
    RecvFlags::CMSG_CLOEXEC,
  )?;

  check_packet(&read)?;
  let frame = received_frame(&mut control)?;

  let Ok(length) = console_core_number_conversion::fixed_index(read.bytes);
  Ok((length, frame))
}

fn check_packet(read: &RecvMsg) -> io::Result<()> {
  let truncated = (read.flags & (ReturnFlags::TRUNC | ReturnFlags::CTRUNC)).bits();

  match (read.bytes, truncated) {
    (0, _) => Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
    (1.., 0) => Ok(()),
    (1.., _) => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "truncated engine message",
    )),
  }
}

fn received_frame(control: &mut RecvAncillaryBuffer<'_>) -> io::Result<Option<OwnedFd>> {
  let mut frame = None;

  for message in control.drain() {
    receive_rights(message, &mut frame)?;
  }

  Ok(frame)
}

fn receive_rights(
  message: RecvAncillaryMessage<'_>,
  frame: &mut Option<OwnedFd>,
) -> io::Result<()> {
  let rights = match message {
    RecvAncillaryMessage::ScmRights(rights) => rights,
    _unsupported => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "unexpected ancillary engine data",
      ));
    }
  };

  for descriptor in rights {
    match frame.replace(descriptor) {
      None => {}
      Some(_previous) => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "engine message carried more than one frame",
        ));
      }
    }
  }

  Ok(())
}
