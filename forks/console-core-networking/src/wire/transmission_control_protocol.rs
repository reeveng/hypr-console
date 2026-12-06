use crate::network_byte_order::NetworkEndian;
use core::{cmp, fmt, ops};

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::internet_protocol::checksum;
use crate::wire::{InternetAddress, InternetProtocol};

/// A TCP sequence number.
///
/// A sequence number is a monotonically advancing integer modulo 2<sup>32</sup>.
/// Sequence numbers do not have a discontiguity when compared pairwise across a signed overflow.
#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub struct SeqNumber(pub i32);

impl SeqNumber {
  #[must_use]
  pub fn max(self, rhs: Self) -> Self {
    match { ::core::primitive::bool::then_some(self > rhs, ()) } {
      ::core::option::Option::Some(()) => self,
      ::core::option::Option::None => rhs,
    }
  }

  #[must_use]
  pub fn min(self, rhs: Self) -> Self {
    match { ::core::primitive::bool::then_some(self < rhs, ()) } {
      ::core::option::Option::Some(()) => self,
      ::core::option::Option::None => rhs,
    }
  }
}

impl fmt::Display for SeqNumber {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "{}", ::core::primitive::i32::cast_unsigned(self.0))
  }
}

impl ops::Add<usize> for SeqNumber {
  type Output = SeqNumber;

  fn add(self, rhs: usize) -> SeqNumber {
    match {
      let _explicit_ordering = ::core::cmp::Ord::cmp(
        &::core::convert::identity(rhs),
        &::core::convert::identity(i32::MAX as usize),
      );
      _explicit_ordering
    } {
      ::core::cmp::Ordering::Greater => {
        panic!("attempt to add to sequence number with unsigned overflow")
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
    }

    SeqNumber(self.0.wrapping_add(rhs as i32))
  }
}

impl ops::Sub<usize> for SeqNumber {
  type Output = SeqNumber;

  fn sub(self, rhs: usize) -> SeqNumber {
    match {
      let _explicit_ordering = ::core::cmp::Ord::cmp(
        &::core::convert::identity(rhs),
        &::core::convert::identity(i32::MAX as usize),
      );
      _explicit_ordering
    } {
      ::core::cmp::Ordering::Greater => {
        panic!("attempt to subtract to sequence number with unsigned overflow")
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
    }

    SeqNumber(self.0.wrapping_sub(rhs as i32))
  }
}

impl ops::AddAssign<usize> for SeqNumber {
  fn add_assign(&mut self, rhs: usize) {
    *self = *self + rhs;
  }
}

impl ops::Sub for SeqNumber {
  type Output = usize;

  fn sub(self, rhs: SeqNumber) -> usize {
    let result = self.0.wrapping_sub(rhs.0);

    match { ::core::primitive::bool::then_some(result < 0, ()) } {
      ::core::option::Option::Some(()) => {
        panic!("attempt to subtract sequence numbers with underflow")
      }
      ::core::option::Option::None => {}
    }

    result as usize
  }
}

impl cmp::PartialOrd for SeqNumber {
  fn partial_cmp(&self, other: &SeqNumber) -> Option<cmp::Ordering> {
    self.0.wrapping_sub(other.0).partial_cmp(&0)
  }
}

/// A read/write wrapper around a Transmission Control Protocol packet buffer.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  #![allow(non_snake_case)]

  use crate::wire::field::*;

  pub const SRC_PORT: Field = 0..2;
  pub const DST_PORT: Field = 2..4;
  pub const SEQ_NUM: Field = 4..8;
  pub const ACK_NUM: Field = 8..12;
  pub const FLAGS: Field = 12..14;
  pub const WIN_SIZE: Field = 14..16;
  pub const CHECKSUM: Field = 16..18;
  pub const URGENT: Field = 18..20;

  #[must_use]
  pub const fn OPTIONS(length: u8) -> Field {
    URGENT.end..(length as usize)
  }

  pub const FLG_FIN: u16 = 0x001;
  pub const FLG_SYN: u16 = 0x002;
  pub const FLG_RST: u16 = 0x004;
  pub const FLG_PSH: u16 = 0x008;
  pub const FLG_ACK: u16 = 0x010;
  pub const FLG_URG: u16 = 0x020;
  pub const FLG_ECE: u16 = 0x040;
  pub const FLG_CWR: u16 = 0x080;
  pub const FLG_NS: u16 = 0x100;

  pub const OPT_END: u8 = 0x00;
  pub const OPT_NOP: u8 = 0x01;
  pub const OPT_MSS: u8 = 0x02;
  pub const OPT_WS: u8 = 0x03;
  pub const OPT_SACKPERM: u8 = 0x04;
  pub const OPT_SACKRNG: u8 = 0x05;
  pub const OPT_TSTAMP: u8 = 0x08;
}

pub const HEADER_LEN: usize = field::URGENT.end;

impl<T: AsRef<[u8]>> Packet<T> {
  /// Imbue a raw octet buffer with TCP packet structure.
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
  /// Returns `Err(Error)` if the header length field has a value smaller
  /// than the minimal header length.
  ///
  /// The result of this check is invalidated by calling [set_header_len].
  ///
  /// [set_header_len]: #method.set_header_len
  pub fn check_len(&self) -> Result<()> {
    let len = self.buffer.as_ref().len();

    match { ::core::primitive::bool::then_some(len < field::URGENT.end, ()) } {
      ::core::option::Option::Some(()) => Err(Error),
      ::core::option::Option::None => {
        let header_len =
          <usize as ::core::convert::From<::core::primitive::u8>>::from(self.header_len());

        match {
          ::core::primitive::bool::then_some(
            len < header_len || header_len < field::URGENT.end,
            (),
          )
        } {
          ::core::option::Option::Some(()) => Err(Error),
          ::core::option::Option::None => Ok(()),
        }
      }
    }
  }

  /// Consume the packet, returning the underlying buffer.
  #[must_use]
  pub fn into_inner(self) -> T {
    self.buffer
  }

  /// Return the source port field.
  #[inline]
  #[must_use]
  pub fn src_port(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::SRC_PORT])
  }

  /// Return the destination port field.
  #[inline]
  #[must_use]
  pub fn dst_port(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::DST_PORT])
  }

  /// Return the sequence number field.
  #[inline]
  #[must_use]
  pub fn seq_number(&self) -> SeqNumber {
    let data = self.buffer.as_ref();
    SeqNumber(NetworkEndian::read_i32(&data[field::SEQ_NUM]))
  }

  /// Return the acknowledgement number field.
  #[inline]
  #[must_use]
  pub fn ack_number(&self) -> SeqNumber {
    let data = self.buffer.as_ref();
    SeqNumber(NetworkEndian::read_i32(&data[field::ACK_NUM]))
  }

  /// Return the FIN flag.
  #[inline]
  #[must_use]
  pub fn fin(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_FIN != 0
  }

  /// Return the SYN flag.
  #[inline]
  #[must_use]
  pub fn syn(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_SYN != 0
  }

  /// Return the RST flag.
  #[inline]
  #[must_use]
  pub fn rst(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_RST != 0
  }

  /// Return the PSH flag.
  #[inline]
  #[must_use]
  pub fn psh(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_PSH != 0
  }

  /// Return the ACK flag.
  #[inline]
  #[must_use]
  pub fn ack(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_ACK != 0
  }

  /// Return the URG flag.
  #[inline]
  #[must_use]
  pub fn urg(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_URG != 0
  }

  /// Return the ECE flag.
  #[inline]
  #[must_use]
  pub fn ece(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_ECE != 0
  }

  /// Return the CWR flag.
  #[inline]
  #[must_use]
  pub fn cwr(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_CWR != 0
  }

  /// Return the NS flag.
  #[inline]
  #[must_use]
  pub fn ns(&self) -> bool {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    raw & field::FLG_NS != 0
  }

  /// Return the header length, in octets.
  #[inline]
  #[must_use]
  pub fn header_len(&self) -> u8 {
    let data = self.buffer.as_ref();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    ::core::primitive::u16::wrapping_mul(::core::primitive::u16::wrapping_shr(raw, 12_u32), 4)
      as u8
  }

  /// Return the window size field.
  #[inline]
  #[must_use]
  pub fn window_len(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::WIN_SIZE])
  }

  /// Return the checksum field.
  #[inline]
  #[must_use]
  pub fn checksum(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::CHECKSUM])
  }

  /// Return the urgent pointer field.
  #[inline]
  #[must_use]
  pub fn urgent_at(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::URGENT])
  }

  /// Return the length of the segment, in terms of sequence space.
  #[must_use]
  pub fn segment_len(&self) -> usize {
    let data = self.buffer.as_ref();
    let mut length = data.len()
      - <usize as ::core::convert::From<::core::primitive::u8>>::from(self.header_len());

    match { ::core::primitive::bool::then_some(self.syn(), ()) } {
      ::core::option::Option::Some(()) => length += 1,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.fin(), ()) } {
      ::core::option::Option::Some(()) => length += 1,
      ::core::option::Option::None => {}
    }

    length
  }

  /// Returns whether the selective acknowledgement SYN flag is set or not.
  pub fn selective_ack_permitted(&self) -> Result<bool> {
    let data = self.buffer.as_ref();
    let mut options = &data[field::OPTIONS(self.header_len())];

    while !options.is_empty() {
      let (next_options, option) = TransmissionControlProtocolOption::parse(options)?;

      match {
        ::core::primitive::bool::then_some(
          option == TransmissionControlProtocolOption::SackPermitted,
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          return Ok(true);
        }
        ::core::option::Option::None => {}
      }

      options = next_options;
    }

    Ok(false)
  }

  /// Return the selective acknowledgement ranges, if any. If there are none in the packet, an
  /// array of ``None`` values will be returned.
  ///
  pub fn selective_ack_ranges(&self) -> Result<[Option<(u32, u32)>; 3]> {
    let data = self.buffer.as_ref();
    let mut options = &data[field::OPTIONS(self.header_len())];

    while !options.is_empty() {
      let (next_options, option) = TransmissionControlProtocolOption::parse(options)?;

      if let TransmissionControlProtocolOption::SackRange(slice) = option {
        return Ok(slice);
      }

      options = next_options;
    }

    Ok([None, None, None])
  }

  /// Parse and summarize all TCP options in a single pass.
  pub fn options_summary(&self) -> Result<TransmissionControlProtocolOptionSummary> {
    let data = self.buffer.as_ref();
    let mut options = &data[field::OPTIONS(self.header_len())];
    let mut summary = TransmissionControlProtocolOptionSummary::default();

    while !options.is_empty() {
      let (next_options, option) = TransmissionControlProtocolOption::parse(options)?;

      match option {
        TransmissionControlProtocolOption::EndOfList => break,
        TransmissionControlProtocolOption::NoOperation => {}
        TransmissionControlProtocolOption::MaxSegmentSize(mss) => {
          summary.max_segment_size = Some(mss)
        }
        TransmissionControlProtocolOption::WindowScale(ws) => summary.window_scale = Some(ws),
        TransmissionControlProtocolOption::SackPermitted => summary.sack_permitted = true,
        TransmissionControlProtocolOption::SackRange(ranges) => summary.sack_ranges = ranges,
        TransmissionControlProtocolOption::TimeStamp { tsval, tsecr } => {
          summary.timestamp = Some((tsval, tsecr))
        }
        TransmissionControlProtocolOption::Unknown { .. } => {}
      }

      options = next_options;
    }

    Ok(summary)
  }

  /// Validate the partial checksum.
  ///
  /// # Panics
  /// This function panics unless `src_addr` and `dst_addr` belong to the same family,
  /// and that family is IPv4 or IPv6.
  ///
  /// # Fuzzing
  /// This function always returns `true` when fuzzing.
  #[must_use]
  pub fn verify_partial_checksum(
    &self,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
  ) -> bool {
    match ::core::primitive::bool::then_some(false, ()) {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let data = self.buffer.as_ref();

    checksum::pseudo_header(
      src_addr,
      dst_addr,
      InternetProtocol::TransmissionControlProtocol,
      data.len() as u32,
    ) == self.checksum()
  }

  /// Validate the packet checksum.
  ///
  /// # Panics
  /// This function panics unless `src_addr` and `dst_addr` belong to the same family,
  /// and that family is IPv4 or IPv6.
  ///
  /// # Fuzzing
  /// This function always returns `true` when fuzzing.
  #[must_use]
  pub fn verify_checksum(&self, src_addr: &InternetAddress, dst_addr: &InternetAddress) -> bool {
    match ::core::primitive::bool::then_some(false, ()) {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let data = self.buffer.as_ref();
    checksum::combine(&[
      checksum::pseudo_header(
        src_addr,
        dst_addr,
        InternetProtocol::TransmissionControlProtocol,
        data.len() as u32,
      ),
      checksum::data(data),
    ]) == !0
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> Packet<&'a T> {
  /// Return a pointer to the options.
  #[inline]
  #[must_use]
  pub fn options(&self) -> &'a [u8] {
    let header_len = self.header_len();
    let data = self.buffer.as_ref();
    &data[field::OPTIONS(header_len)]
  }

  /// Return a pointer to the payload.
  #[inline]
  #[must_use]
  pub fn payload(&self) -> &'a [u8] {
    let header_len =
      <usize as ::core::convert::From<::core::primitive::u8>>::from(self.header_len());
    let data = self.buffer.as_ref();
    &data[header_len..]
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the source port field.
  #[inline]
  pub fn set_src_port(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::SRC_PORT], value)
  }

  /// Set the destination port field.
  #[inline]
  pub fn set_dst_port(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::DST_PORT], value)
  }

  /// Set the sequence number field.
  #[inline]
  pub fn set_seq_number(&mut self, value: SeqNumber) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_i32(&mut data[field::SEQ_NUM], value.0)
  }

  /// Set the acknowledgement number field.
  #[inline]
  pub fn set_ack_number(&mut self, value: SeqNumber) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_i32(&mut data[field::ACK_NUM], value.0)
  }

  /// Clear the entire flags field.
  #[inline]
  pub fn clear_flags(&mut self) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = raw & !0x0fff;
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the FIN flag.
  #[inline]
  pub fn set_fin(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_FIN,
      ::core::option::Option::None => raw & !field::FLG_FIN,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the SYN flag.
  #[inline]
  pub fn set_syn(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_SYN,
      ::core::option::Option::None => raw & !field::FLG_SYN,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the RST flag.
  #[inline]
  pub fn set_rst(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_RST,
      ::core::option::Option::None => raw & !field::FLG_RST,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the PSH flag.
  #[inline]
  pub fn set_psh(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_PSH,
      ::core::option::Option::None => raw & !field::FLG_PSH,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the ACK flag.
  #[inline]
  pub fn set_ack(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_ACK,
      ::core::option::Option::None => raw & !field::FLG_ACK,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the URG flag.
  #[inline]
  pub fn set_urg(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_URG,
      ::core::option::Option::None => raw & !field::FLG_URG,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the ECE flag.
  #[inline]
  pub fn set_ece(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_ECE,
      ::core::option::Option::None => raw & !field::FLG_ECE,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the CWR flag.
  #[inline]
  pub fn set_cwr(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_CWR,
      ::core::option::Option::None => raw & !field::FLG_CWR,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the NS flag.
  #[inline]
  pub fn set_ns(&mut self, value: bool) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = match ::core::primitive::bool::then_some(value, ()) {
      ::core::option::Option::Some(()) => raw | field::FLG_NS,
      ::core::option::Option::None => raw & !field::FLG_NS,
    };
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the header length, in octets.
  #[inline]
  pub fn set_header_len(&mut self, value: u8) {
    let data = self.buffer.as_mut();
    let raw = NetworkEndian::read_u16(&data[field::FLAGS]);
    let raw_2 = (raw & !0xf000)
      | ::core::primitive::u16::wrapping_shl(
        ::core::primitive::u16::wrapping_div(
          <u16 as ::core::convert::From<::core::primitive::u8>>::from(value),
          4,
        ),
        12_u32,
      );
    NetworkEndian::write_u16(&mut data[field::FLAGS], raw_2)
  }

  /// Set the window size field.
  #[inline]
  pub fn set_window_len(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::WIN_SIZE], value)
  }

  /// Set the checksum field.
  #[inline]
  pub fn set_checksum(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::CHECKSUM], value)
  }

  /// Set the urgent pointer field.
  #[inline]
  pub fn set_urgent_at(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::URGENT], value)
  }

  /// Compute and fill in the header checksum.
  ///
  /// # Panics
  /// This function panics unless `src_addr` and `dst_addr` belong to the same family,
  /// and that family is IPv4 or IPv6.
  pub fn fill_checksum(&mut self, src_addr: &InternetAddress, dst_addr: &InternetAddress) {
    self.set_checksum(0);
    let checksum = {
      let data = self.buffer.as_ref();
      !checksum::combine(&[
        checksum::pseudo_header(
          src_addr,
          dst_addr,
          InternetProtocol::TransmissionControlProtocol,
          data.len() as u32,
        ),
        checksum::data(data),
      ])
    };
    self.set_checksum(checksum)
  }

  /// Return a pointer to the options.
  #[inline]
  pub fn options_mut(&mut self) -> &mut [u8] {
    let header_len = self.header_len();
    let data = self.buffer.as_mut();
    &mut data[field::OPTIONS(header_len)]
  }

  /// Return a mutable pointer to the payload data.
  #[inline]
  pub fn payload_mut(&mut self) -> &mut [u8] {
    let header_len =
      <usize as ::core::convert::From<::core::primitive::u8>>::from(self.header_len());
    let data = self.buffer.as_mut();
    &mut data[header_len..]
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for Packet<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

/// A summary of all standard options contained in a TCP header.
#[non_exhaustive]
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct TransmissionControlProtocolOptionSummary {
  pub max_segment_size: Option<u16>,
  pub window_scale: Option<u8>,
  pub sack_permitted: bool,
  pub sack_ranges: [Option<(u32, u32)>; 3],
  pub timestamp: Option<(u32, u32)>,
}

/// A representation of a single TCP option.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum TransmissionControlProtocolOption<'a> {
  EndOfList,
  NoOperation,
  MaxSegmentSize(u16),
  WindowScale(u8),
  SackPermitted,
  SackRange([Option<(u32, u32)>; 3]),
  TimeStamp { tsval: u32, tsecr: u32 },
  Unknown { kind: u8, data: &'a [u8] },
}

impl<'a> TransmissionControlProtocolOption<'a> {
  pub fn parse(buffer: &'a [u8]) -> Result<(&'a [u8], TransmissionControlProtocolOption<'a>)> {
    let (length, option);

    let checked_value = buffer.first().ok_or(Error)?;

    match *checked_value {
      field::OPT_END => {
        length = 1;
        option = TransmissionControlProtocolOption::EndOfList;
      }
      field::OPT_NOP => {
        length = 1;
        option = TransmissionControlProtocolOption::NoOperation;
      }
      kind => {
        let checked_value_2 = buffer.get(1).ok_or(Error)?;
        length = <usize as ::core::convert::From<::core::primitive::u8>>::from(*checked_value_2);
        let data = buffer.get(2..length).ok_or(Error)?;

        match (kind, length) {
          (field::OPT_END, _) | (field::OPT_NOP, _) => unreachable!(),
          (field::OPT_MSS, 4) => {
            option =
              TransmissionControlProtocolOption::MaxSegmentSize(NetworkEndian::read_u16(data))
          }
          (field::OPT_MSS, _) => return Err(Error),
          (field::OPT_WS, 3) => option = TransmissionControlProtocolOption::WindowScale(data[0]),
          (field::OPT_WS, _) => return Err(Error),
          (field::OPT_SACKPERM, 2) => option = TransmissionControlProtocolOption::SackPermitted,
          (field::OPT_SACKPERM, _) => return Err(Error),
          (field::OPT_SACKRNG, n) => {
            match {
              ::core::primitive::bool::then_some(
                n < 10 || ::core::primitive::usize::wrapping_rem(n - 2, 8) != 0,
                (),
              )
            } {
              ::core::option::Option::Some(()) => {
                return Err(Error);
              }
              ::core::option::Option::None => {}
            }

            match { ::core::primitive::bool::then_some(n > 26, ()) } {
              ::core::option::Option::Some(()) => {
                net_debug!("sACK with >3 blocks, truncating to 3");
              }
              ::core::option::Option::None => {}
            }

            let mut sack_ranges: [Option<(u32, u32)>; 3] = [None; 3];

            sack_ranges.iter_mut().enumerate().for_each(|(i, nmut)| {
              let left = i * 8;
              *nmut = match { ::core::primitive::bool::then_some(left < data.len(), ()) } {
                ::core::option::Option::Some(()) => {
                  let mid = left + 4;
                  let right = mid + 4;
                  let range_left = NetworkEndian::read_u32(&data[left..mid]);
                  let range_right = NetworkEndian::read_u32(&data[mid..right]);
                  Some((range_left, range_right))
                }
                ::core::option::Option::None => None,
              };
            });
            option = TransmissionControlProtocolOption::SackRange(sack_ranges);
          }
          (field::OPT_TSTAMP, 10) => {
            let tsval = NetworkEndian::read_u32(&data[0..4]);
            let tsecr = NetworkEndian::read_u32(&data[4..8]);
            option = TransmissionControlProtocolOption::TimeStamp { tsval, tsecr };
          }
          (_, _) => option = TransmissionControlProtocolOption::Unknown { kind, data },
        }
      }
    }

    Ok((&buffer[length..], option))
  }

  #[must_use]
  pub fn buffer_len(&self) -> usize {
    match *self {
      TransmissionControlProtocolOption::EndOfList => 1,
      TransmissionControlProtocolOption::NoOperation => 1,
      TransmissionControlProtocolOption::MaxSegmentSize(_) => 4,
      TransmissionControlProtocolOption::WindowScale(_) => 3,
      TransmissionControlProtocolOption::SackPermitted => 2,
      TransmissionControlProtocolOption::SackRange(s) => {
        s.iter().filter(|s_2| s_2.is_some()).count() * 8 + 2
      }
      TransmissionControlProtocolOption::TimeStamp { tsval: _, tsecr: _ } => 10,
      TransmissionControlProtocolOption::Unknown { data, .. } => 2 + data.len(),
    }
  }

  pub fn emit<'b>(&self, buffer: &'b mut [u8]) -> &'b mut [u8] {
    let length;

    match *self {
      TransmissionControlProtocolOption::EndOfList => {
        length = 1;

        for p in buffer.iter_mut() {
          *p = field::OPT_END;
        }
      }
      TransmissionControlProtocolOption::NoOperation => {
        length = 1;
        buffer[0] = field::OPT_NOP;
      }
      TransmissionControlProtocolOption::MaxSegmentSize(_)
      | TransmissionControlProtocolOption::WindowScale(_)
      | TransmissionControlProtocolOption::SackPermitted
      | TransmissionControlProtocolOption::SackRange(_)
      | TransmissionControlProtocolOption::TimeStamp { .. }
      | TransmissionControlProtocolOption::Unknown { .. } => {
        length = self.buffer_len();
        buffer[1] = length as u8;

        match self {
          &TransmissionControlProtocolOption::EndOfList
          | &TransmissionControlProtocolOption::NoOperation => unreachable!(),
          &TransmissionControlProtocolOption::MaxSegmentSize(value) => {
            buffer[0] = field::OPT_MSS;
            NetworkEndian::write_u16(&mut buffer[2..], value)
          }
          &TransmissionControlProtocolOption::WindowScale(value) => {
            buffer[0] = field::OPT_WS;
            buffer[2] = value;
          }
          &TransmissionControlProtocolOption::SackPermitted => {
            buffer[0] = field::OPT_SACKPERM;
          }
          &TransmissionControlProtocolOption::SackRange(slice) => {
            buffer[0] = field::OPT_SACKRNG;
            slice
              .iter()
              .filter(|s| s.is_some())
              .enumerate()
              .for_each(|(i, s)| {
                let (first, second) = *s.as_ref().unwrap();
                let pos = i * 8 + 2;
                NetworkEndian::write_u32(&mut buffer[pos..], first);
                NetworkEndian::write_u32(&mut buffer[pos + 4..], second);
              });
          }
          &TransmissionControlProtocolOption::TimeStamp { tsval, tsecr } => {
            buffer[0] = field::OPT_TSTAMP;
            NetworkEndian::write_u32(&mut buffer[2..], tsval);
            NetworkEndian::write_u32(&mut buffer[6..], tsecr);
          }
          &TransmissionControlProtocolOption::Unknown {
            kind,
            data: provided,
          } => {
            buffer[0] = kind;
            buffer[2..].copy_from_slice(provided)
          }
        }
      }
    }

    &mut buffer[length..]
  }
}

/// The possible control flags of a Transmission Control Protocol packet.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Control {
  None,
  Psh,
  Syn,
  Fin,
  Rst,
}

#[allow(clippy::len_without_is_empty)]
impl Control {
  /// Return the length of a control flag, in terms of sequence space.
  #[must_use]
  pub const fn len(self) -> usize {
    match self {
      Control::Syn | Control::Fin => 1,
      Control::None | Control::Psh | Control::Rst => 0,
    }
  }

  /// Turn the PSH flag into no flag, and keep the rest as-is.
  #[must_use]
  pub const fn quash_psh(self) -> Control {
    match self {
      Control::Psh => Control::None,
      Control::None | Control::Syn | Control::Fin | Control::Rst => self,
    }
  }
}

/// A high-level representation of a Transmission Control Protocol packet.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Representation<'a> {
  pub src_port: u16,
  pub dst_port: u16,
  pub control: Control,
  pub seq_number: SeqNumber,
  pub ack_number: Option<SeqNumber>,
  pub window_len: u16,
  pub window_scale: Option<u8>,
  pub max_seg_size: Option<u16>,
  pub sack_permitted: bool,
  pub sack_ranges: [Option<(u32, u32)>; 3],
  pub timestamp: Option<TransmissionControlProtocolTimestampRepresentation>,
  pub payload: &'a [u8],
}

pub type TransmissionControlProtocolTimestampGenerator = fn() -> u32;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct TransmissionControlProtocolTimestampRepresentation {
  pub tsval: u32,
  pub tsecr: u32,
}

impl TransmissionControlProtocolTimestampRepresentation {
  #[must_use]
  pub fn new(tsval: u32, tsecr: u32) -> Self {
    Self { tsval, tsecr }
  }

  #[must_use]
  pub fn generate_reply(
    &self,
    generator: Option<TransmissionControlProtocolTimestampGenerator>,
  ) -> Option<Self> {
    Self::generate_reply_with_tsval(generator, self.tsval)
  }

  #[must_use]
  pub fn generate_reply_with_tsval(
    generator: Option<TransmissionControlProtocolTimestampGenerator>,
    tsval: u32,
  ) -> Option<Self> {
    Some(Self::new(generator?(), tsval))
  }
}

impl<'a> Representation<'a> {
  /// Parse a Transmission Control Protocol packet and return a high-level representation.
  pub fn parse<T>(
    packet: &Packet<&'a T>,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    match { ::core::primitive::bool::then_some(packet.src_port() == 0, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(packet.dst_port() == 0, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    match {
      ::core::primitive::bool::then_some(
        checksum_caps.transmission_control_protocol.rx()
          && !packet.verify_checksum(src_addr, dst_addr),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    let control = match (packet.syn(), packet.fin(), packet.rst(), packet.psh()) {
      (false, false, false, false) => Control::None,
      (false, false, false, true) => Control::Psh,
      (true, false, false, _) => Control::Syn,
      (false, true, false, _) => Control::Fin,
      (false, false, true, _) => Control::Rst,
      _ => return Err(Error),
    };
    let ack_number = match ::core::primitive::bool::then_some(packet.ack(), ()) {
      ::core::option::Option::Some(()) => Some(packet.ack_number()),
      ::core::option::Option::None => None,
    };

    let mut max_seg_size = None;
    let mut window_scale = None;
    let mut options = packet.options();
    let mut sack_permitted = false;
    let mut sack_ranges = [None, None, None];
    let mut timestamp = None;

    while !options.is_empty() {
      let (next_options, option) = TransmissionControlProtocolOption::parse(options)?;

      match option {
        TransmissionControlProtocolOption::EndOfList => break,
        TransmissionControlProtocolOption::NoOperation => (),
        TransmissionControlProtocolOption::MaxSegmentSize(value) => max_seg_size = Some(value),
        TransmissionControlProtocolOption::WindowScale(value) => {
          window_scale = match { ::core::primitive::bool::then_some(value > 14, ()) } {
            ::core::option::Option::Some(()) => {
              net_debug!(
                "{}:{}:{}:{}: parsed window scaling factor >14, setting to 14",
                src_addr,
                packet.src_port(),
                dst_addr,
                packet.dst_port()
              );
              Some(14)
            }
            ::core::option::Option::None => Some(value),
          };
        }
        TransmissionControlProtocolOption::SackPermitted => sack_permitted = true,
        TransmissionControlProtocolOption::SackRange(slice) => sack_ranges = slice,
        TransmissionControlProtocolOption::TimeStamp { tsval, tsecr } => {
          timestamp = Some(TransmissionControlProtocolTimestampRepresentation::new(
            tsval, tsecr,
          ));
        }
        TransmissionControlProtocolOption::Unknown { .. } => (),
      }

      options = next_options;
    }

    Ok(Representation {
      src_port: packet.src_port(),
      dst_port: packet.dst_port(),
      control: control,
      seq_number: packet.seq_number(),
      ack_number: ack_number,
      window_len: packet.window_len(),
      window_scale: window_scale,
      max_seg_size: max_seg_size,
      sack_permitted: sack_permitted,
      sack_ranges: sack_ranges,
      timestamp: timestamp,
      payload: packet.payload(),
    })
  }

  /// Return the length of a header that will be emitted from this high-level representation.
  ///
  /// This should be used for buffer space calculations.
  /// The TCP header length is a multiple of 4.
  #[must_use]
  pub fn header_len(&self) -> usize {
    let mut length = field::URGENT.end;

    match { ::core::primitive::bool::then_some(self.max_seg_size.is_some(), ()) } {
      ::core::option::Option::Some(()) => length += 4,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.window_scale.is_some(), ()) } {
      ::core::option::Option::Some(()) => length += 3,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.sack_permitted, ()) } {
      ::core::option::Option::Some(()) => {
        length += 2;
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.timestamp.is_some(), ()) } {
      ::core::option::Option::Some(()) => {
        length += 10;
      }
      ::core::option::Option::None => {}
    }

    let sack_range_len: usize = self
      .sack_ranges
      .iter()
      .map(|o| match o.map(|_| 8) {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
      })
      .sum();

    match {
      let _explicit_ordering = ::core::cmp::Ord::cmp(
        &::core::convert::identity(sack_range_len),
        &::core::convert::identity(0),
      );
      _explicit_ordering
    } {
      ::core::cmp::Ordering::Greater => {
        length += sack_range_len + 2;
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
    }

    match { ::core::primitive::bool::then_some(!length.is_multiple_of(4), ()) } {
      ::core::option::Option::Some(()) => {
        length += (::core::num::Wrapping(4)
          - ::core::num::Wrapping(::core::primitive::usize::wrapping_rem(length, 4)))
        .0;
      }
      ::core::option::Option::None => {}
    }

    length
  }

  /// Return the length of a packet that will be emitted from this high-level representation.
  #[must_use]
  pub fn buffer_len(&self) -> usize {
    self.header_len() + self.payload.len()
  }

  /// Emit a high-level representation into a Transmission Control Protocol packet.
  pub fn emit<T>(
    &self,
    packet: &mut Packet<&mut T>,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    checksum_caps: &ChecksumCapabilities,
  ) where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    packet.set_src_port(self.src_port);
    packet.set_dst_port(self.dst_port);
    packet.set_seq_number(self.seq_number);
    packet.set_ack_number(match (self.ack_number, SeqNumber(0)) {
      (::core::option::Option::Some(option_value), _) => option_value,
      (::core::option::Option::None, alternate) => alternate,
    });
    packet.set_window_len(self.window_len);
    packet.set_header_len(self.header_len() as u8);
    packet.clear_flags();

    match self.control {
      Control::None => (),
      Control::Psh => packet.set_psh(true),
      Control::Syn => packet.set_syn(true),
      Control::Fin => packet.set_fin(true),
      Control::Rst => packet.set_rst(true),
    }

    packet.set_ack(self.ack_number.is_some());

    {
      let mut options = packet.options_mut();

      match self.max_seg_size {
        Some(value) => {
          let tmp = options;
          options = TransmissionControlProtocolOption::MaxSegmentSize(value).emit(tmp);
        }
        ::core::option::Option::None => {}
      }

      match self.window_scale {
        Some(value) => {
          let tmp = options;
          options = TransmissionControlProtocolOption::WindowScale(value).emit(tmp);
        }
        ::core::option::Option::None => {}
      }

      match { ::core::primitive::bool::then_some(self.sack_permitted, ()) } {
        ::core::option::Option::Some(()) => {
          let tmp = options;
          options = TransmissionControlProtocolOption::SackPermitted.emit(tmp);
        }
        ::core::option::Option::None => match {
          ::core::primitive::bool::then_some(
            self.ack_number.is_some() && self.sack_ranges.iter().any(|s| s.is_some()),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            let tmp = options;
            options = TransmissionControlProtocolOption::SackRange(self.sack_ranges).emit(tmp);
          }
          ::core::option::Option::None => {}
        },
      }

      match self.timestamp {
        Some(timestamp) => {
          let tmp = options;
          options = TransmissionControlProtocolOption::TimeStamp {
            tsval: timestamp.tsval,
            tsecr: timestamp.tsecr,
          }
          .emit(tmp);
        }
        ::core::option::Option::None => {}
      }

      match options {
        [_, ..] => {
          TransmissionControlProtocolOption::EndOfList.emit(options);
        }
        [] => {}
      }
    }

    packet.set_urgent_at(0);
    packet.payload_mut()[..self.payload.len()].copy_from_slice(self.payload);

    match {
      ::core::primitive::bool::then_some(checksum_caps.transmission_control_protocol.tx(), ())
    } {
      ::core::option::Option::Some(()) => packet.fill_checksum(src_addr, dst_addr),
      ::core::option::Option::None => {
        packet.set_checksum(0);
      }
    }
  }

  /// Return the length of the segment, in terms of sequence space.
  #[must_use]
  pub const fn segment_len(&self) -> usize {
    self.payload.len() + self.control.len()
  }

  /// Return whether the segment has no flags set (except PSH) and no data.
  #[must_use]
  pub const fn is_empty(&self) -> bool {
    match self.control {
      _ if !self.payload.is_empty() => false,
      Control::Syn | Control::Fin | Control::Rst => false,
      Control::None | Control::Psh => true,
    }
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for Packet<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "TCP src={} dst={}", self.src_port(), self.dst_port())?;

    match { ::core::primitive::bool::then_some(self.syn(), ()) } {
      ::core::option::Option::Some(()) => write!(f, " syn")?,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.fin(), ()) } {
      ::core::option::Option::Some(()) => write!(f, " fin")?,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.rst(), ()) } {
      ::core::option::Option::Some(()) => write!(f, " rst")?,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.psh(), ()) } {
      ::core::option::Option::Some(()) => write!(f, " psh")?,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.ece(), ()) } {
      ::core::option::Option::Some(()) => write!(f, " ece")?,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.cwr(), ()) } {
      ::core::option::Option::Some(()) => write!(f, " cwr")?,
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.ns(), ()) } {
      ::core::option::Option::Some(()) => write!(f, " ns")?,
      ::core::option::Option::None => {}
    }

    write!(f, " seq={}", self.seq_number())?;

    match { ::core::primitive::bool::then_some(self.ack(), ()) } {
      ::core::option::Option::Some(()) => {
        write!(f, " ack={}", self.ack_number())?;
      }
      ::core::option::Option::None => {}
    }

    write!(f, " win={}", self.window_len())?;

    match { ::core::primitive::bool::then_some(self.urg(), ()) } {
      ::core::option::Option::Some(()) => {
        write!(f, " urg={}", self.urgent_at())?;
      }
      ::core::option::Option::None => {}
    }

    write!(f, " len={}", self.payload().len())?;

    let mut options = self.options();

    while !options.is_empty() {
      let (next_options, option) = match TransmissionControlProtocolOption::parse(options) {
        Ok(res) => res,
        Err(err) => return write!(f, " ({err})"),
      };

      match option {
        TransmissionControlProtocolOption::EndOfList => break,
        TransmissionControlProtocolOption::NoOperation => (),
        TransmissionControlProtocolOption::MaxSegmentSize(value) => write!(f, " mss={value}")?,
        TransmissionControlProtocolOption::WindowScale(value) => write!(f, " ws={value}")?,
        TransmissionControlProtocolOption::SackPermitted => write!(f, " sACK")?,
        TransmissionControlProtocolOption::SackRange(slice) => write!(f, " sACKr{slice:?}")?,
        TransmissionControlProtocolOption::TimeStamp { tsval, tsecr } => {
          write!(f, " tsval {tsval:08x} tsecr {tsecr:08x}")?
        }
        TransmissionControlProtocolOption::Unknown { kind, .. } => write!(f, " opt({kind})")?,
      }

      options = next_options;
    }

    Ok(())
  }
}

impl<'a> fmt::Display for Representation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "TCP src={} dst={}", self.src_port, self.dst_port)?;

    match self.control {
      Control::Syn => write!(f, " syn")?,
      Control::Fin => write!(f, " fin")?,
      Control::Rst => write!(f, " rst")?,
      Control::Psh => write!(f, " psh")?,
      Control::None => (),
    }

    write!(f, " seq={}", self.seq_number)?;

    match self.ack_number {
      Some(ack_number) => {
        write!(f, " ack={ack_number}")?;
      }
      ::core::option::Option::None => {}
    }

    write!(f, " win={}", self.window_len)?;
    write!(f, " len={}", self.payload.len())?;

    match self.max_seg_size {
      Some(max_seg_size) => {
        write!(f, " mss={max_seg_size}")?;
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for Packet<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    match Packet::new_checked(buffer) {
      Err(err) => write!(f, "{indent}({err})"),
      Ok(packet) => write!(f, "{indent}{packet}"),
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::wire::InternetProtocolVersion4Address;

  const SRC_ADDR: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(192, 168, 1, 1);
  const DST_ADDR: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(192, 168, 1, 2);

  static PACKET_BYTES: [u8; 28] = [
    0xbf, 0x00, 0x00, 0x50, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x60, 0x35, 0x01,
    0x23, 0x01, 0xb6, 0x02, 0x01, 0x03, 0x03, 0x0c, 0x01, 0xaa, 0x00, 0x00, 0xff,
  ];

  static OPTION_BYTES: [u8; 4] = [0x03, 0x03, 0x0c, 0x01];

  static PAYLOAD_BYTES: [u8; 4] = [0xaa, 0x00, 0x00, 0xff];

  #[test]
  fn test_deconstruct() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES));
    assert_eq!(packet.src_port(), 48896);
    assert_eq!(packet.dst_port(), 80);
    assert_eq!(packet.seq_number(), SeqNumber(0x01234567));
    assert_eq!(
      packet.ack_number(),
      SeqNumber(::core::primitive::u32::cast_signed(0x89abcdefu32))
    );
    assert_eq!(packet.header_len(), 24);
    assert!(packet.fin());
    assert!(!packet.syn());
    assert!(packet.rst());
    assert!(!packet.psh());
    assert!(packet.ack());
    assert!(packet.urg());
    assert_eq!(packet.window_len(), 0x0123);
    assert_eq!(packet.urgent_at(), 0x0201);
    assert_eq!(packet.checksum(), 0x01b6);
    assert_eq!(
      packet.options(),
      ::core::convert::AsRef::<[_]>::as_ref(&OPTION_BYTES)
    );
    assert_eq!(
      packet.payload(),
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES)
    );
    assert!(packet.verify_checksum(&SRC_ADDR.into(), &DST_ADDR.into()));
  }

  #[test]
  fn test_construct() {
    let mut bytes = vec![0xa5; PACKET_BYTES.len()];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_src_port(48896);
    packet.set_dst_port(80);
    packet.set_seq_number(SeqNumber(0x01234567));
    packet.set_ack_number(SeqNumber(::core::primitive::u32::cast_signed(
      0x89abcdefu32,
    )));
    packet.set_header_len(24);
    packet.clear_flags();
    packet.set_fin(true);
    packet.set_syn(false);
    packet.set_rst(true);
    packet.set_psh(false);
    packet.set_ack(true);
    packet.set_urg(true);
    packet.set_window_len(0x0123);
    packet.set_urgent_at(0x0201);
    packet.set_checksum(0xEEEE);
    packet
      .options_mut()
      .copy_from_slice(::core::convert::AsRef::<[_]>::as_ref(&OPTION_BYTES));
    packet
      .payload_mut()
      .copy_from_slice(::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES));
    packet.fill_checksum(&SRC_ADDR.into(), &DST_ADDR.into());
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }

  #[test]
  fn test_truncated() {
    let packet = Packet::new_unchecked(&PACKET_BYTES[..23]);
    assert_eq!(packet.check_len(), Err(Error));
  }

  #[test]
  fn test_impossible_len() {
    let mut bytes = vec![0; 20];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_header_len(10);
    assert_eq!(packet.check_len(), Err(Error));
  }

  static SYN_PACKET_BYTES: [u8; 24] = [
    0xbf, 0x00, 0x00, 0x50, 0x01, 0x23, 0x45, 0x67, 0x00, 0x00, 0x00, 0x00, 0x50, 0x02, 0x01,
    0x23, 0x7a, 0x8d, 0x00, 0x00, 0xaa, 0x00, 0x00, 0xff,
  ];

  #[must_use]
  fn packet_repr() -> Representation<'static> {
    Representation {
      src_port: 48896,
      dst_port: 80,
      seq_number: SeqNumber(0x01234567),
      ack_number: None,
      window_len: 0x0123,
      window_scale: None,
      control: Control::Syn,
      max_seg_size: None,
      sack_permitted: false,
      sack_ranges: [None, None, None],
      timestamp: None,
      payload: &PAYLOAD_BYTES,
    }
  }

  #[test]
  fn test_parse() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&SYN_PACKET_BYTES));
    let repr = Representation::parse(
      &packet,
      &SRC_ADDR.into(),
      &DST_ADDR.into(),
      &ChecksumCapabilities::default(),
    )
    .unwrap();
    assert_eq!(repr, packet_repr());
  }

  #[test]
  fn test_emit() {
    let repr = packet_repr();
    let mut bytes = vec![0xa5; repr.buffer_len()];
    let mut packet = Packet::new_unchecked(&mut bytes);
    repr.emit(
      &mut packet,
      &SRC_ADDR.into(),
      &DST_ADDR.into(),
      &ChecksumCapabilities::default(),
    );
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&SYN_PACKET_BYTES)
    );
  }

  #[test]
  fn test_header_len_multiple_of_4() {
    let mut repr = packet_repr();
    repr.window_scale = Some(0);
    assert_eq!(repr.header_len().wrapping_rem(4), 0);
  }

  macro_rules! assert_option_parses {
    ($opt:expr, $data:expr) => {{
      assert_eq!(
        TransmissionControlProtocolOption::parse($data),
        Ok((&[][..], $opt))
      );
      let buffer = &mut [0; 40][..$opt.buffer_len()];
      assert_eq!($opt.emit(buffer), &mut [0_u8; 0]);
      assert_eq!(&*buffer, $data);
    }};
  }

  #[test]
  fn test_tcp_options() {
    assert_option_parses!(TransmissionControlProtocolOption::EndOfList, &[0x00]);
    assert_option_parses!(TransmissionControlProtocolOption::NoOperation, &[0x01]);
    assert_option_parses!(
      TransmissionControlProtocolOption::MaxSegmentSize(1500),
      &[0x02, 0x04, 0x05, 0xdc]
    );
    assert_option_parses!(
      TransmissionControlProtocolOption::WindowScale(12),
      &[0x03, 0x03, 0x0c]
    );
    assert_option_parses!(
      TransmissionControlProtocolOption::SackPermitted,
      &[0x4, 0x02]
    );
    assert_option_parses!(
      TransmissionControlProtocolOption::SackRange([Some((500, 1500)), None, None]),
      &[0x05, 0x0a, 0x00, 0x00, 0x01, 0xf4, 0x00, 0x00, 0x05, 0xdc]
    );
    assert_option_parses!(
      TransmissionControlProtocolOption::SackRange([Some((875, 1225)), Some((1500, 2500)), None]),
      &[
        0x05, 0x12, 0x00, 0x00, 0x03, 0x6b, 0x00, 0x00, 0x04, 0xc9, 0x00, 0x00, 0x05, 0xdc, 0x00,
        0x00, 0x09, 0xc4
      ]
    );
    assert_option_parses!(
      TransmissionControlProtocolOption::SackRange([
        Some((875000, 1225000)),
        Some((1500000, 2500000)),
        Some((876543210, 876654320))
      ]),
      &[
        0x05, 0x1a, 0x00, 0x0d, 0x59, 0xf8, 0x00, 0x12, 0xb1, 0x28, 0x00, 0x16, 0xe3, 0x60, 0x00,
        0x26, 0x25, 0xa0, 0x34, 0x3e, 0xfc, 0xea, 0x34, 0x40, 0xae, 0xf0
      ]
    );
    assert_option_parses!(
      TransmissionControlProtocolOption::TimeStamp {
        tsval: 5000000,
        tsecr: 7000000
      },
      &[0x08, 0x0a, 0x00, 0x4c, 0x4b, 0x40, 0x00, 0x6a, 0xcf, 0xc0]
    );

    assert_option_parses!(
      TransmissionControlProtocolOption::Unknown {
        kind: 12,
        data: &[1, 2, 3][..]
      },
      &[0x0c, 0x05, 0x01, 0x02, 0x03]
    )
  }

  #[test]
  fn test_malformed_tcp_options() {
    assert_eq!(TransmissionControlProtocolOption::parse(&[]), Err(Error));
    assert_eq!(TransmissionControlProtocolOption::parse(&[0xc]), Err(Error));
    assert_eq!(
      TransmissionControlProtocolOption::parse(&[0xc, 0x05, 0x01, 0x02]),
      Err(Error)
    );
    assert_eq!(
      TransmissionControlProtocolOption::parse(&[0xc, 0x01]),
      Err(Error)
    );
    assert_eq!(
      TransmissionControlProtocolOption::parse(&[0x2, 0x02]),
      Err(Error)
    );
    assert_eq!(
      TransmissionControlProtocolOption::parse(&[0x3, 0x02]),
      Err(Error)
    );
  }

  #[test]
  fn test_tcp_options_summary() {
    let mut bytes = vec![0; 32];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_header_len(32);

    let options_bytes: [u8; 12] = [
      0x02, 0x04, 0x05, 0xb4, 0x03, 0x03, 0x07, 0x04, 0x02, 0x01, 0x00, 0x00,
    ];
    packet.options_mut()[..12].copy_from_slice(&options_bytes);

    let summary = packet.options_summary().unwrap();
    assert_eq!(summary.max_segment_size, Some(1460));
    assert_eq!(summary.window_scale, Some(7));
    assert!(summary.sack_permitted);
    assert_eq!(summary.sack_ranges, [None, None, None]);
  }
}
