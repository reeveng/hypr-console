//! Preserve packet boundaries and transfer at most one close-on-exec descriptor.
//! Reject both data and control truncation before handing ownership to the reader.

use rustix::net::{
  RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, RecvMsg, ReturnFlags,
  SendAncillaryBuffer, SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};
use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

enum Attachment {
  Ready,
  Failed,
}

impl From<bool> for Attachment {
  fn from(attached: bool) -> Self {
    match attached {
      true => Self::Ready,
      false => Self::Failed,
    }
  }
}

enum PacketExtent {
  Complete,
  Truncated,
}

impl From<bool> for PacketExtent {
  fn from(truncated: bool) -> Self {
    match truncated {
      true => Self::Truncated,
      false => Self::Complete,
    }
  }
}

pub fn send(socket: BorrowedFd<'_>, payload: &[u8], frame: Option<&OwnedFd>) -> io::Result<()> {
  let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
  let mut control = SendAncillaryBuffer::new(&mut space);
  let rights = frame.map(|frame_2| [frame_2.as_fd()]);

  let attachment = match &rights {
    None => Attachment::Ready,
    Some(rights_2) => Attachment::from(control.push(SendAncillaryMessage::ScmRights(rights_2))),
  };

  match attachment {
    Attachment::Ready => {}
    Attachment::Failed => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "could not attach the frame descriptor",
      ));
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

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "recvmsg returns an index into the supplied payload buffer."
  )
)]
pub fn receive(socket: BorrowedFd<'_>, bytes: &mut [u8]) -> io::Result<(usize, Option<OwnedFd>)> {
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

  Ok((read.bytes, frame))
}

fn check_packet(read: &RecvMsg) -> io::Result<()> {
  match (
    read.bytes,
    PacketExtent::from(
      read
        .flags
        .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC),
    ),
  ) {
    (0, PacketExtent::Complete | PacketExtent::Truncated) => {
      Err(io::Error::from(io::ErrorKind::UnexpectedEof))
    }
    (1.., PacketExtent::Truncated) => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "truncated engine message",
    )),
    (1.., PacketExtent::Complete) => Ok(()),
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
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "rustix exposes a non-exhaustive enum and the frame channel rejects every ancillary message except SCM_RIGHTS"
    )
  )]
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
