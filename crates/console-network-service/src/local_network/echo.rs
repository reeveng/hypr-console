//! One document on the isolated QEMU LAN. Only the pinned gateway can
//! receive the document. Address resolution first establishes the return
//! path. Each leg sends one frame, waits within the host's deadline and
//! tolerates at most sixteen wakes including unrelated traffic.

use super::{
  Error, MAC,
  protocol::{CLIENT, GATEWAY},
};
use crate::{Host, Link, Observation, ServiceError, Wait, WakeSignals};
use console_core_computer_concepts::Equality;
use console_core_effect::{Cause, Exit, acquire_release, portable::Effect};
use console_core_networking::device::{
  ChecksumCapabilities, Device, ReceiveToken, TransmitToken,
};
use console_core_networking::time::Instant;
use console_core_networking::wire::{
  AddressResolutionProtocolOperation, AddressResolutionProtocolPacket,
  AddressResolutionProtocolRepresentation, EthernetAddress, EthernetFrame, EthernetProtocol,
  EthernetRepresentation, InternetControlMessageProtocolVersion4Packet,
  InternetControlMessageProtocolVersion4Representation, InternetProtocol,
  InternetProtocolVersion4Address, InternetProtocolVersion4Packet,
  InternetProtocolVersion4Representation,
};
use console_core_never::Never;
use core::num::NonZeroU64;

const CLIENT_MAC: EthernetAddress = EthernetAddress(MAC);
const ROUTER_MAC: EthernetAddress = EthernetAddress([0x52, 0x55, 10, 0, 2, 2]);
const IDENTIFIER: u16 = 0x434f;
type Document = [u8; 8];
type Fault<E> = Cause<ServiceError<E, Error>>;

#[must_use = "run this exchange on the supervisor's isolated frame link"]
pub fn echo<H: Host>(
  document: Document,
  request: NonZeroU64,
) -> impl Effect<Document, Fault<H::Error>, H> {
  move |host: &mut H| {
    let Ok(scope) = acquire_release(
      |owner: &mut H| owner.open_device().map_err(ServiceError::Host),
      |device, _: &Exit<Document, ServiceError<H::Error, Error>>| {
        H::close_device(device).map_err(ServiceError::Host)
      },
    );
    let exit = scope.scoped(host, |_owner, link| {
      match exchange(link, document, request) {
        Ok(bytes) => Exit::Success(bytes),
        Err(cause) => Exit::Failure(cause),
      }
    });

    match exit {
      Exit::Success(bytes) => Ok(bytes),
      Exit::Failure(cause) => Err(cause),
    }
  }
}

fn exchange<L: Link>(
  link: &mut L,
  document: Document,
  request: NonZeroU64,
) -> Result<Document, Fault<L::Error>> {
  turn(link, discover, gateway)?;
  let Ok(question) = Question::new(document, request);
  let answer = turn(
    link,
    |out| question.write(out),
    |frame| question.read(frame),
  )?;
  link
    .drain()
    .map_err(|error| Cause::Fail(ServiceError::Host(error)))?;
  Ok(answer)
}

fn turn<L: Link, T>(
  link: &mut L,
  write: impl FnOnce(&mut [u8]) -> Result<(), Error>,
  read: impl Fn(&[u8]) -> Result<T, Error>,
) -> Result<T, Fault<L::Error>> {
  let outgoing = link
    .frames()
    .transmit(Instant::ZERO)
    .ok_or_else(|| Cause::Fail(ServiceError::Protocol(Error::Frame)))?;
  outgoing
    .consume(60, write)
    .map_err(|error| Cause::Fail(ServiceError::Protocol(error)))?;

  for _ in 0..16 {
    let signals = WakeSignals::default();
    let observation = link
      .wait(&signals, Wait::Until(None))
      .map_err(|error| Cause::Fail(ServiceError::Host(error)))?;
    let now = match observation {
      Observation::Ready(now) => now,
      Observation::Shutdown => return Err(Cause::Interrupt),
    };
    let incoming = match link.frames().receive(now) {
      Some((incoming, _)) => incoming,
      None => continue,
    };

    match incoming.consume(&read) {
      Ok(reply) => return Ok(reply),
      Err(Error::Frame) => continue,
      Err(Error::Socket) => return Err(Cause::Fail(ServiceError::Protocol(Error::Socket))),
    }
  }

  Err(Cause::Fail(ServiceError::Protocol(Error::Frame)))
}

fn payload(bytes: &[u8], protocol: EthernetProtocol) -> Result<&[u8], Error> {
  let frame = EthernetFrame::new_checked(bytes).map_err(|_| Error::Frame)?;
  let header = EthernetRepresentation::parse(&frame).map_err(|_| Error::Frame)?;
  let expected = EthernetRepresentation {
    src_addr: ROUTER_MAC,
    dst_addr: CLIENT_MAC,
    ethertype: protocol,
  };

  match Equality::from(header == expected) {
    Equality::Equal => {
      let Ok(data) = frame.payload();
      Ok(data)
    }
    Equality::Unequal => Err(Error::Frame),
  }
}

fn outgoing(
  output: &mut [u8],
  destination: EthernetAddress,
  protocol: EthernetProtocol,
) -> Result<EthernetFrame<&mut [u8]>, Error> {
  let frame = <&mut [u8; 60]>::try_from(output).map_err(|_| Error::Frame)?;
  frame.fill(0);
  let mut packet = EthernetFrame::new_checked(frame.as_mut_slice()).map_err(|_| Error::Frame)?;
  let header = EthernetRepresentation {
    src_addr: CLIENT_MAC,
    dst_addr: destination,
    ethertype: protocol,
  };
  let Ok(()) = header.emit(&mut packet);
  Ok(packet)
}

fn discover(output: &mut [u8]) -> Result<(), Error> {
  let mut frame = outgoing(
    output,
    EthernetAddress::BROADCAST,
    EthernetProtocol::AddressResolutionProtocol,
  )?;
  let Ok(body) = frame.payload_mut();
  let Ok(mut packet) = AddressResolutionProtocolPacket::new_unchecked(body);
  let query = AddressResolutionProtocolRepresentation::EthernetIpv4 {
    operation: AddressResolutionProtocolOperation::Request,
    source_hardware_addr: CLIENT_MAC,
    source_protocol_addr: InternetProtocolVersion4Address::from(CLIENT),
    target_hardware_addr: EthernetAddress([0; 6]),
    target_protocol_addr: InternetProtocolVersion4Address::from(GATEWAY),
  };
  let Ok(()) = query.emit(&mut packet);
  Ok(())
}

fn gateway(bytes: &[u8]) -> Result<(), Error> {
  let body = payload(bytes, EthernetProtocol::AddressResolutionProtocol)?;
  let packet = AddressResolutionProtocolPacket::new_checked(body).map_err(|_| Error::Frame)?;
  let answer =
    AddressResolutionProtocolRepresentation::parse(&packet).map_err(|_| Error::Frame)?;
  let expected = AddressResolutionProtocolRepresentation::EthernetIpv4 {
    operation: AddressResolutionProtocolOperation::Reply,
    source_hardware_addr: ROUTER_MAC,
    source_protocol_addr: InternetProtocolVersion4Address::from(GATEWAY),
    target_hardware_addr: CLIENT_MAC,
    target_protocol_addr: InternetProtocolVersion4Address::from(CLIENT),
  };

  match Equality::from(answer == expected) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Error::Frame),
  }
}

struct Question {
  sequence: u16,
  body: [u8; 18],
}

impl Question {
  fn new(document: Document, request: NonZeroU64) -> Result<Self, Never> {
    let number = request.get().to_be_bytes();
    let [.., high, low] = number;
    let mut body = [0; 18];
    let data = IDENTIFIER
      .to_be_bytes()
      .into_iter()
      .chain(number)
      .chain(document);

    for (out, byte) in body.iter_mut().zip(data) {
      *out = byte;
    }

    Ok(Self {
      sequence: u16::from_be_bytes([high, low]),
      body,
    })
  }

  fn write(&self, output: &mut [u8]) -> Result<(), Error> {
    let mut frame = outgoing(
      output,
      ROUTER_MAC,
      EthernetProtocol::InternetProtocolVersion4,
    )?;
    let Ok(body) = frame.payload_mut();
    let checksums = ChecksumCapabilities::default();
    let query = InternetControlMessageProtocolVersion4Representation::EchoRequest {
      ident: IDENTIFIER,
      seq_no: self.sequence,
      data: &self.body,
    };
    let Ok(payload_len) = query.buffer_len();
    let header = InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::from(CLIENT),
      dst_addr: InternetProtocolVersion4Address::from(GATEWAY),
      next_header: InternetProtocol::InternetControlMessageProtocol,
      payload_len,
      hop_limit: 64,
    };
    let Ok(mut datagram) = InternetProtocolVersion4Packet::new_unchecked(body);
    let Ok(()) = header.emit(&mut datagram, &checksums);
    let Ok(packet) = datagram.payload_mut();
    let Ok(mut control) = InternetControlMessageProtocolVersion4Packet::new_unchecked(packet);
    let Ok(()) = query.emit(&mut control, &checksums);
    Ok(())
  }

  fn read(&self, bytes: &[u8]) -> Result<Document, Error> {
    let body = payload(bytes, EthernetProtocol::InternetProtocolVersion4)?;
    let checksums = ChecksumCapabilities::default();
    let datagram = InternetProtocolVersion4Packet::new_checked(body).map_err(|_| Error::Frame)?;
    let header = InternetProtocolVersion4Representation::parse(&datagram, &checksums)
      .map_err(|_| Error::Frame)?;
    let Ok(length) = datagram.header_len();

    match (
      header.src_addr.octets(),
      header.dst_addr.octets(),
      header.next_header,
      length,
    ) {
      (GATEWAY, CLIENT, InternetProtocol::InternetControlMessageProtocol, 20) => {}
      _ => return Err(Error::Frame),
    }

    let Ok(packet) = datagram.payload();
    let control = InternetControlMessageProtocolVersion4Packet::new_checked(packet)
      .map_err(|_| Error::Frame)?;
    let reply = InternetControlMessageProtocolVersion4Representation::parse(&control, &checksums)
      .map_err(|_| Error::Frame)?;
    let expected = InternetControlMessageProtocolVersion4Representation::EchoReply {
      ident: IDENTIFIER,
      seq_no: self.sequence,
      data: &self.body,
    };

    match Equality::from(reply == expected) {
      Equality::Equal => packet.last_chunk::<8>().copied().ok_or(Error::Frame),
      Equality::Unequal => Err(Error::Frame),
    }
  }
}

#[cfg(test)]
mod tests;
