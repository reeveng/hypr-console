use crate::network_byte_order::NetworkEndian;
use core::{cmp, fmt};

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::internet_protocol::checksum;
use crate::wire::{InternetProtocolVersion4Packet, InternetProtocolVersion4Representation};

enum_with_unknown! {
    /// Internet protocol control message type.
    pub enum Message(u8) {
        /// Echo reply
        EchoReply      =  0,
        /// Destination unreachable
        DstUnreachable =  3,
        /// Message redirect
        Redirect       =  5,
        /// Echo request
        EchoRequest    =  8,
        /// Router advertisement
        RouterAdvert   =  9,
        /// Router solicitation
        RouterSolicit  = 10,
        /// Time exceeded
        TimeExceeded   = 11,
        /// Parameter problem
        ParamProblem   = 12,
        /// Timestamp
        Timestamp      = 13,
        /// Timestamp reply
        TimestampReply = 14
    }
}

impl fmt::Display for Message {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Message::EchoReply => write!(f, "echo reply"),
      Message::DstUnreachable => write!(f, "destination unreachable"),
      Message::Redirect => write!(f, "message redirect"),
      Message::EchoRequest => write!(f, "echo request"),
      Message::RouterAdvert => write!(f, "router advertisement"),
      Message::RouterSolicit => write!(f, "router solicitation"),
      Message::TimeExceeded => write!(f, "time exceeded"),
      Message::ParamProblem => write!(f, "parameter problem"),
      Message::Timestamp => write!(f, "timestamp"),
      Message::TimestampReply => write!(f, "timestamp reply"),
      Message::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    /// Internet protocol control message subtype for type "Destination Unreachable".
    pub enum DstUnreachable(u8) {
        /// Destination network unreachable
        NetUnreachable   =  0,
        /// Destination host unreachable
        HostUnreachable  =  1,
        /// Destination protocol unreachable
        ProtoUnreachable =  2,
        /// Destination port unreachable
        PortUnreachable  =  3,
        /// Fragmentation required, and DF flag set
        FragRequired     =  4,
        /// Source route failed
        SrcRouteFailed   =  5,
        /// Destination network unknown
        DstNetUnknown    =  6,
        /// Destination host unknown
        DstHostUnknown   =  7,
        /// Source host isolated
        SrcHostIsolated  =  8,
        /// Network administratively prohibited
        NetProhibited    =  9,
        /// Host administratively prohibited
        HostProhibited   = 10,
        /// Network unreachable for ToS
        NetUnreachToS    = 11,
        /// Host unreachable for ToS
        HostUnreachToS   = 12,
        /// Communication administratively prohibited
        CommProhibited   = 13,
        /// Host precedence violation
        HostPrecedViol   = 14,
        /// Precedence cutoff in effect
        PrecedCutoff     = 15
    }
}

impl fmt::Display for DstUnreachable {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      DstUnreachable::NetUnreachable => write!(f, "destination network unreachable"),
      DstUnreachable::HostUnreachable => write!(f, "destination host unreachable"),
      DstUnreachable::ProtoUnreachable => write!(f, "destination protocol unreachable"),
      DstUnreachable::PortUnreachable => write!(f, "destination port unreachable"),
      DstUnreachable::FragRequired => write!(f, "fragmentation required, and DF flag set"),
      DstUnreachable::SrcRouteFailed => write!(f, "source route failed"),
      DstUnreachable::DstNetUnknown => write!(f, "destination network unknown"),
      DstUnreachable::DstHostUnknown => write!(f, "destination host unknown"),
      DstUnreachable::SrcHostIsolated => write!(f, "source host isolated"),
      DstUnreachable::NetProhibited => write!(f, "network administratively prohibited"),
      DstUnreachable::HostProhibited => write!(f, "host administratively prohibited"),
      DstUnreachable::NetUnreachToS => write!(f, "network unreachable for ToS"),
      DstUnreachable::HostUnreachToS => write!(f, "host unreachable for ToS"),
      DstUnreachable::CommProhibited => {
        write!(f, "communication administratively prohibited")
      }
      DstUnreachable::HostPrecedViol => write!(f, "host precedence violation"),
      DstUnreachable::PrecedCutoff => write!(f, "precedence cutoff in effect"),
      DstUnreachable::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    /// Internet protocol control message subtype for type "Redirect Message".
    pub enum Redirect(u8) {
        /// Redirect Datagram for the Network
        Net     = 0,
        /// Redirect Datagram for the Host
        Host    = 1,
        /// Redirect Datagram for the ToS & network
        NetToS  = 2,
        /// Redirect Datagram for the ToS & host
        HostToS = 3
    }
}

enum_with_unknown! {
    /// Internet protocol control message subtype for type "Time Exceeded".
    pub enum TimeExceeded(u8) {
        /// TTL expired in transit
        TtlExpired  = 0,
        /// Fragment reassembly time exceeded
        FragExpired = 1
    }
}

impl fmt::Display for TimeExceeded {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      TimeExceeded::TtlExpired => write!(f, "time-to-live exceeded in transit"),
      TimeExceeded::FragExpired => write!(f, "fragment reassembly time exceeded"),
      TimeExceeded::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    /// Internet protocol control message subtype for type "Parameter Problem".
    pub enum ParamProblem(u8) {
        /// Pointer indicates the error
        AtPointer     = 0,
        /// Missing a required option
        MissingOption = 1,
        /// Bad length
        BadLength     = 2
    }
}

/// A read/write wrapper around an Internet Control Message Protocol version 4 packet buffer.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const TYPE: usize = 0;
  pub const CODE: usize = 1;
  pub const CHECKSUM: Field = 2..4;

  pub const UNUSED: Field = 4..8;

  pub const ECHO_IDENT: Field = 4..6;
  pub const ECHO_SEQNO: Field = 6..8;

  pub const HEADER_END: usize = 8;
}

impl<T: AsRef<[u8]>> Packet<T> {
  /// Imbue a raw octet buffer with ICMPv4 packet structure.
  #[must_use]
  pub const fn new_unchecked(buffer: T) -> Packet<T> {
    Packet { buffer }
  }

  /// Shorthand for a combination of [new_unchecked] and [check_len].
  ///
  /// [new_unchecked]: #method.new_unchecked
  /// [check_len]: #method.check_len
  pub fn new_checked(buffer: T) -> Result<Packet<T>> {
    let packet = Self::new_unchecked(buffer);
    packet.check_len()?;
    Ok(packet)
  }

  /// Ensure that no accessor method will panic if called.
  /// Returns `Err(Error)` if the buffer is too short.
  ///
  /// The result of this check is invalidated by calling [set_header_len].
  ///
  /// [set_header_len]: #method.set_header_len
  pub fn check_len(&self) -> Result<()> {
    let len = self.buffer.as_ref().len();

    match { ::core::primitive::bool::then_some(len < field::HEADER_END, ()) } {
      ::core::option::Option::Some(()) => Err(Error),
      ::core::option::Option::None => Ok(()),
    }
  }

  /// Consume the packet, returning the underlying buffer.
  #[must_use]
  pub fn into_inner(self) -> T {
    self.buffer
  }

  /// Return the message type field.
  #[inline]
  #[must_use]
  pub fn msg_type(&self) -> Message {
    let data = self.buffer.as_ref();
    Message::from(data[field::TYPE])
  }

  /// Return the message code field.
  #[inline]
  #[must_use]
  pub fn msg_code(&self) -> u8 {
    let data = self.buffer.as_ref();
    data[field::CODE]
  }

  /// Return the checksum field.
  #[inline]
  #[must_use]
  pub fn checksum(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::CHECKSUM])
  }

  /// Return the identifier field (for echo request and reply packets).
  ///
  /// # Panics
  /// This function may panic if this packet is not an echo request or reply packet.
  #[inline]
  #[must_use]
  pub fn echo_ident(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::ECHO_IDENT])
  }

  /// Return the sequence number field (for echo request and reply packets).
  ///
  /// # Panics
  /// This function may panic if this packet is not an echo request or reply packet.
  #[inline]
  #[must_use]
  pub fn echo_seq_no(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::ECHO_SEQNO])
  }

  /// Return the header length.
  /// The result depends on the value of the message type field.
  #[must_use]
  pub fn header_len(&self) -> usize {
    match self.msg_type() {
      Message::EchoRequest => field::ECHO_SEQNO.end,
      Message::EchoReply => field::ECHO_SEQNO.end,
      Message::DstUnreachable => field::UNUSED.end,
      _ => field::UNUSED.end,
    }
  }

  /// Validate the header checksum.
  ///
  /// # Fuzzing
  /// This function always returns `true` when fuzzing.
  #[must_use]
  pub fn verify_checksum(&self) -> bool {
    match ::core::primitive::bool::then_some(false, ()) {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let data = self.buffer.as_ref();
    checksum::data(data) == !0
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> Packet<&'a T> {
  /// Return a pointer to the type-specific data.
  #[inline]
  #[must_use]
  pub fn data(&self) -> &'a [u8] {
    let data = self.buffer.as_ref();
    &data[self.header_len()..]
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the message type field.
  #[inline]
  pub fn set_msg_type(&mut self, value: Message) {
    let data = self.buffer.as_mut();
    data[field::TYPE] = <::core::primitive::u8 as ::core::convert::From<
      crate::wire::internet_control_message_protocol_version_4::Message,
    >>::from(value)
  }

  /// Set the message code field.
  #[inline]
  pub fn set_msg_code(&mut self, value: u8) {
    let data = self.buffer.as_mut();
    data[field::CODE] = value
  }

  /// Set the checksum field.
  #[inline]
  pub fn set_checksum(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::CHECKSUM], value)
  }

  /// Set the identifier field (for echo request and reply packets).
  ///
  /// # Panics
  /// This function may panic if this packet is not an echo request or reply packet.
  #[inline]
  pub fn set_echo_ident(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::ECHO_IDENT], value)
  }

  /// Set the sequence number field (for echo request and reply packets).
  ///
  /// # Panics
  /// This function may panic if this packet is not an echo request or reply packet.
  #[inline]
  pub fn set_echo_seq_no(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::ECHO_SEQNO], value)
  }

  /// Compute and fill in the header checksum.
  pub fn fill_checksum(&mut self) {
    self.set_checksum(0);
    let checksum = {
      let data = self.buffer.as_ref();
      !checksum::data(data)
    };
    self.set_checksum(checksum)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> Packet<&mut T> {
  /// Return a mutable pointer to the type-specific data.
  #[inline]
  pub fn data_mut(&mut self) -> &mut [u8] {
    let range = self.header_len()..;
    let data = self.buffer.as_mut();
    &mut data[range]
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for Packet<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

/// A high-level representation of an Internet Control Message Protocol version 4 packet header.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum Representation<'a> {
  EchoRequest {
    ident: u16,
    seq_no: u16,
    data: &'a [u8],
  },
  EchoReply {
    ident: u16,
    seq_no: u16,
    data: &'a [u8],
  },
  DstUnreachable {
    reason: DstUnreachable,
    header: InternetProtocolVersion4Representation,
    data: &'a [u8],
  },
  TimeExceeded {
    reason: TimeExceeded,
    header: InternetProtocolVersion4Representation,
    data: &'a [u8],
  },
}

impl<'a> Representation<'a> {
  /// Parse an Internet Control Message Protocol version 4 packet and return
  /// a high-level representation.
  pub fn parse<T>(
    packet: &Packet<&'a T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    match {
      ::core::primitive::bool::then_some(
        checksum_caps
          .internet_control_message_protocol_version_4
          .rx()
          && !packet.verify_checksum(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    match (packet.msg_type(), packet.msg_code()) {
      (Message::EchoRequest, 0) => Ok(Representation::EchoRequest {
        ident: packet.echo_ident(),
        seq_no: packet.echo_seq_no(),
        data: packet.data(),
      }),

      (Message::EchoReply, 0) => Ok(Representation::EchoReply {
        ident: packet.echo_ident(),
        seq_no: packet.echo_seq_no(),
        data: packet.data(),
      }),

      (Message::DstUnreachable, code) => {
        let ip_packet = InternetProtocolVersion4Packet::new_checked(packet.data())?;

        let payload = &packet.data()
          [<usize as ::core::convert::From<::core::primitive::u8>>::from(
            ip_packet.header_len(),
          )..];

        match { ::core::primitive::bool::then_some(payload.len() < 8, ()) } {
          ::core::option::Option::Some(()) => {
            return Err(Error);
          }
          ::core::option::Option::None => {}
        }

        Ok(Representation::DstUnreachable {
          reason: DstUnreachable::from(code),
          header: InternetProtocolVersion4Representation {
            src_addr: ip_packet.src_addr(),
            dst_addr: ip_packet.dst_addr(),
            next_header: ip_packet.next_header(),
            payload_len: payload.len(),
            hop_limit: ip_packet.hop_limit(),
          },
          data: payload,
        })
      }

      (Message::TimeExceeded, code) => {
        let ip_packet = InternetProtocolVersion4Packet::new_checked(packet.data())?;

        let payload = &packet.data()
          [<usize as ::core::convert::From<::core::primitive::u8>>::from(
            ip_packet.header_len(),
          )..];

        match { ::core::primitive::bool::then_some(payload.len() < 8, ()) } {
          ::core::option::Option::Some(()) => {
            return Err(Error);
          }
          ::core::option::Option::None => {}
        }

        Ok(Representation::TimeExceeded {
          reason: TimeExceeded::from(code),
          header: InternetProtocolVersion4Representation {
            src_addr: ip_packet.src_addr(),
            dst_addr: ip_packet.dst_addr(),
            next_header: ip_packet.next_header(),
            payload_len: payload.len(),
            hop_limit: ip_packet.hop_limit(),
          },
          data: payload,
        })
      }

      _ => Err(Error),
    }
  }

  /// Return the length of a packet that will be emitted from this high-level representation.
  #[must_use]
  pub const fn buffer_len(&self) -> usize {
    match self {
      &Representation::EchoRequest { data, .. } | &Representation::EchoReply { data, .. } => {
        field::ECHO_SEQNO.end + data.len()
      }
      &Representation::DstUnreachable { header, data, .. }
      | &Representation::TimeExceeded { header, data, .. } => {
        field::UNUSED.end + header.buffer_len() + data.len()
      }
    }
  }

  /// Emit a high-level representation into an Internet Control Message Protocol version 4
  /// packet.
  pub fn emit<T>(&self, packet: &mut Packet<&mut T>, checksum_caps: &ChecksumCapabilities)
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    packet.set_msg_code(0);

    match *self {
      Representation::EchoRequest {
        ident,
        seq_no,
        data,
      } => {
        packet.set_msg_type(Message::EchoRequest);
        packet.set_msg_code(0);
        packet.set_echo_ident(ident);
        packet.set_echo_seq_no(seq_no);
        let data_len = cmp::min(packet.data_mut().len(), data.len());
        packet.data_mut()[..data_len].copy_from_slice(&data[..data_len])
      }

      Representation::EchoReply {
        ident,
        seq_no,
        data,
      } => {
        packet.set_msg_type(Message::EchoReply);
        packet.set_msg_code(0);
        packet.set_echo_ident(ident);
        packet.set_echo_seq_no(seq_no);
        let data_len = cmp::min(packet.data_mut().len(), data.len());
        packet.data_mut()[..data_len].copy_from_slice(&data[..data_len])
      }

      Representation::DstUnreachable {
        reason,
        header,
        data,
      } => {
        packet.set_msg_type(Message::DstUnreachable);
        packet.set_msg_code(<::core::primitive::u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_4::DstUnreachable,
        >>::from(reason));

        let mut ip_packet = InternetProtocolVersion4Packet::new_unchecked(packet.data_mut());
        header.emit(&mut ip_packet, checksum_caps);
        let payload = &mut ip_packet.into_inner()[header.buffer_len()..];
        payload.copy_from_slice(data)
      }

      Representation::TimeExceeded {
        reason,
        header,
        data,
      } => {
        packet.set_msg_type(Message::TimeExceeded);
        packet.set_msg_code(<::core::primitive::u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_4::TimeExceeded,
        >>::from(reason));

        let mut ip_packet = InternetProtocolVersion4Packet::new_unchecked(packet.data_mut());
        header.emit(&mut ip_packet, checksum_caps);
        let payload = &mut ip_packet.into_inner()[header.buffer_len()..];
        payload.copy_from_slice(data)
      }
    }

    match {
      ::core::primitive::bool::then_some(
        checksum_caps
          .internet_control_message_protocol_version_4
          .tx(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => packet.fill_checksum(),
      ::core::option::Option::None => {
        packet.set_checksum(0);
      }
    }
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for Packet<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match Representation::parse(self, &ChecksumCapabilities::default()) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "ICMPv4 ({err})")?;
        write!(f, " type={:?}", self.msg_type())?;

        match self.msg_type() {
          Message::DstUnreachable => {
            write!(f, " code={:?}", DstUnreachable::from(self.msg_code()))
          }
          Message::TimeExceeded => {
            write!(f, " code={:?}", TimeExceeded::from(self.msg_code()))
          }
          _ => write!(f, " code={}", self.msg_code()),
        }
      }
    }
  }
}

impl<'a> fmt::Display for Representation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Representation::EchoRequest {
        ident,
        seq_no,
        data,
      } => write!(
        f,
        "ICMPv4 echo request id={} seq={} len={}",
        ident,
        seq_no,
        data.len()
      ),
      Representation::EchoReply {
        ident,
        seq_no,
        data,
      } => write!(
        f,
        "ICMPv4 echo reply id={} seq={} len={}",
        ident,
        seq_no,
        data.len()
      ),
      Representation::DstUnreachable { reason, .. } => {
        write!(f, "ICMPv4 destination unreachable ({reason})")
      }
      Representation::TimeExceeded { reason, .. } => {
        write!(f, "ICMPv4 time exceeded ({reason})")
      }
    }
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for Packet<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    let packet = match Packet::new_checked(buffer) {
      Err(err) => return write!(f, "{indent}({err})"),
      Ok(packet) => packet,
    };
    write!(f, "{indent}{packet}")?;

    match packet.msg_type() {
      Message::DstUnreachable | Message::TimeExceeded => {
        indent.increase(f)?;
        super::InternetProtocolVersion4Packet::<&[u8]>::pretty_print(&packet.data(), f, indent)
      }
      _ => Ok(()),
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static ECHO_PACKET_BYTES: [u8; 12] = [
    0x08, 0x00, 0x8e, 0xfe, 0x12, 0x34, 0xab, 0xcd, 0xaa, 0x00, 0x00, 0xff,
  ];

  static ECHO_DATA_BYTES: [u8; 4] = [0xaa, 0x00, 0x00, 0xff];

  #[test]
  fn test_echo_deconstruct() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES));
    assert_eq!(packet.msg_type(), Message::EchoRequest);
    assert_eq!(packet.msg_code(), 0);
    assert_eq!(packet.checksum(), 0x8efe);
    assert_eq!(packet.echo_ident(), 0x1234);
    assert_eq!(packet.echo_seq_no(), 0xabcd);
    assert_eq!(
      packet.data(),
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_DATA_BYTES)
    );
    assert!(packet.verify_checksum());
  }

  #[test]
  fn test_echo_construct() {
    let mut bytes = vec![0xa5; 12];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_msg_type(Message::EchoRequest);
    packet.set_msg_code(0);
    packet.set_echo_ident(0x1234);
    packet.set_echo_seq_no(0xabcd);
    packet
      .data_mut()
      .copy_from_slice(::core::convert::AsRef::<[_]>::as_ref(&ECHO_DATA_BYTES));
    packet.fill_checksum();
    assert_eq!(
      &packet.into_inner()[..],
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES)
    );
  }

  #[must_use]
  fn echo_packet_repr() -> Representation<'static> {
    Representation::EchoRequest {
      ident: 0x1234,
      seq_no: 0xabcd,
      data: &ECHO_DATA_BYTES,
    }
  }

  #[test]
  fn test_echo_parse() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES));
    let repr = Representation::parse(&packet, &ChecksumCapabilities::default()).unwrap();
    assert_eq!(repr, echo_packet_repr());
  }

  #[test]
  fn test_echo_emit() {
    let repr = echo_packet_repr();
    let mut bytes = vec![0xa5; repr.buffer_len()];
    let mut packet = Packet::new_unchecked(&mut bytes);
    repr.emit(&mut packet, &ChecksumCapabilities::default());
    assert_eq!(
      &packet.into_inner()[..],
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES)
    );
  }

  #[test]
  fn test_check_len() {
    let bytes = [0x0b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    assert_eq!(Packet::new_checked(&[]), Err(Error));
    assert_eq!(
      Packet::new_checked({
        let [_explicit_part @ .., _, _, _, _] = &bytes;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      }),
      Err(Error)
    );
    assert!(
      Packet::new_checked({
        let _explicit_part = &bytes;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .is_ok()
    );
  }
}
