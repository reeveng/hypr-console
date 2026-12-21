use crate::network_byte_order::NetworkEndian;
use core::fmt;

use super::{Error, Result};

enum_with_unknown! {
    pub enum EthernetProtocol(u16) {
        InternetProtocolVersion4 = 0x0800,
        AddressResolutionProtocol  = 0x0806,
        InternetProtocolVersion6 = 0x86DD
    }
}

impl fmt::Display for EthernetProtocol {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      EthernetProtocol::InternetProtocolVersion4 => write!(f, "IPv4"),
      EthernetProtocol::InternetProtocolVersion6 => write!(f, "IPv6"),
      EthernetProtocol::AddressResolutionProtocol => write!(f, "ARP"),
      EthernetProtocol::Unknown(id) => write!(f, "0x{id:04x}"),
    }
  }
}

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Default)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  allow(
    explicit065_checked_constructors,
    reason = "All six-octet patterns including zero are valid wire values. The parser rejects malformed text and assigns no further invariant."
  )
)]
pub struct EthernetAddress(pub [u8; 6]);

impl EthernetAddress {
  pub const BROADCAST: EthernetAddress = EthernetAddress([0xff; 6]);

  pub fn from_bytes(
    data: &[u8],
  ) -> core::result::Result<EthernetAddress, console_core_never::Never> {
    let mut bytes = [0; 6];
    let Ok(()) = crate::slice_storage::copy(&mut bytes, data);

    Ok(EthernetAddress(bytes))
  }

  pub const fn as_bytes(&self) -> core::result::Result<&[u8], console_core_never::Never> {
    Ok(&self.0)
  }

  pub fn is_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Unicast, console_core_never::Never> {
    let Ok(is_broadcast) = self.is_broadcast();

    Ok(crate::explicit_answers::Unicast::from(
      !(matches!(is_broadcast, crate::explicit_answers::Broadcast::Broadcast)
        || matches!(
          {
            let Ok(explicit_value) = self.is_multicast();
            explicit_value
          },
          crate::explicit_answers::Multicast::Multicast
        )),
    ))
  }

  pub fn is_broadcast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Broadcast, console_core_never::Never> {
    Ok(crate::explicit_answers::Broadcast::from(
      *self == Self::BROADCAST,
    ))
  }

  pub fn is_multicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Multicast, console_core_never::Never> {
    Ok(crate::explicit_answers::Multicast::from(
      {
        let [first, ..] = self.0;
        first
      } & 0x01
        != 0,
    ))
  }

  pub fn is_local(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Locality, console_core_never::Never> {
    Ok(crate::explicit_answers::Locality::from(
      {
        let [first, ..] = self.0;
        first
      } & 0x02
        != 0,
    ))
  }

  pub fn as_eui_64(&self) -> core::result::Result<Option<[u8; 8]>, console_core_never::Never> {
    let mut bytes = [0; 8];
    let Ok(()) = crate::slice_storage::copy(
      {
        let Ok(part) = crate::slice_storage::region_mut(&mut bytes, 0..3);
        part
      },
      {
        let Ok(part) = crate::slice_storage::region(&self.0, 0..3);
        part
      },
    );
    *{
      let [_, _, _, _explicit_part, ..] = &mut bytes;
      _explicit_part
    } = 0xFF;
    *{
      let [_, _, _, _, _explicit_part, ..] = &mut bytes;
      _explicit_part
    } = 0xFE;
    let Ok(()) = crate::slice_storage::copy(
      {
        let Ok(part) = crate::slice_storage::region_mut(&mut bytes, 5..8);
        part
      },
      {
        let Ok(part) = crate::slice_storage::region(&self.0, 3..6);
        part
      },
    );
    *{
      let [_explicit_part, ..] = &mut bytes;
      _explicit_part
    } ^= u8::wrapping_shl(1, 1_u32);

    Ok(Some(bytes))
  }
}

impl fmt::Display for EthernetAddress {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let bytes = self.0;
    write!(
      f,
      "{:02x}-{:02x}-{:02x}-{:02x}-{:02x}-{:02x}",
      *match &bytes {
        [element, ..] => element,
      },
      *match &bytes {
        [_, element, ..] => element,
      },
      *match &bytes {
        [_, _, element, ..] => element,
      },
      *match &bytes {
        [_, _, _, element, ..] => element,
      },
      *match &bytes {
        [_, _, _, _, element, ..] => element,
      },
      *match &bytes {
        [_, _, _, _, _, element, ..] => element,
      }
    )
  }
}

#[derive(Debug, Clone)]
pub struct EthernetFrame<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const DESTINATION: Field = 0..6;
  pub const SOURCE: Field = 6..12;
  pub const ETHERTYPE: Field = 12..14;
  pub const PAYLOAD: Rest = 14..;
}

pub const ETHERNET_HEADER_LEN: u32 = 14;

impl<T: AsRef<[u8]>> EthernetFrame<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<EthernetFrame<T>, console_core_never::Never> {
    Ok(EthernetFrame { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<EthernetFrame<T>> {
    let Ok(packet) = Self::new_unchecked(buffer);
    packet.check_len()?;
    Ok(packet)
  }

  pub fn check_len(&self) -> Result<()> {
    let len = {
      let Ok(length) =
        console_core_number_conversion::fitted::<_, u32>(self.buffer.as_ref().len());
      length
    };

    let header_len = ETHERNET_HEADER_LEN;

    match len.cmp(&header_len) {
      core::cmp::Ordering::Less => Err(Error),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => Ok(()),
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  pub const fn header_len() -> core::result::Result<u32, console_core_never::Never> {
    Ok(ETHERNET_HEADER_LEN)
  }

  pub fn buffer_len(payload_len: u32) -> core::result::Result<u32, console_core_never::Never> {
    Ok(ETHERNET_HEADER_LEN.wrapping_add(payload_len))
  }

  #[inline]
  pub fn dst_addr(&self) -> core::result::Result<EthernetAddress, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(address) = EthernetAddress::from_bytes({
      let Ok(part) = crate::slice_storage::region(data, field::DESTINATION);
      part
    });

    Ok(address)
  }

  #[inline]
  pub fn src_addr(&self) -> core::result::Result<EthernetAddress, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(address) = EthernetAddress::from_bytes({
      let Ok(part) = crate::slice_storage::region(data, field::SOURCE);
      part
    });

    Ok(address)
  }

  #[inline]
  pub fn ethertype(&self) -> core::result::Result<EthernetProtocol, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::ETHERTYPE);
      part
    });

    Ok(EthernetProtocol::from(raw))
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> EthernetFrame<&'a T> {
  #[inline]
  pub fn payload(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::region(data, field::PAYLOAD)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> EthernetFrame<T> {
  #[inline]
  pub fn set_dst_addr(
    &mut self,
    value: EthernetAddress,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(bytes) = value.as_bytes();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, field::DESTINATION);
            part
          },
          bytes,
        );
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_src_addr(
    &mut self,
    value: EthernetAddress,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(bytes) = value.as_bytes();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, field::SOURCE);
            part
          },
          bytes,
        );
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_ethertype(
    &mut self,
    value: EthernetProtocol,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::ETHERTYPE);
          part
        },
        <u16 as ::core::convert::From<crate::wire::ethernet::EthernetProtocol>>::from(value),
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn payload_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let data = self.buffer.as_mut();

    crate::slice_storage::region_mut(data, field::PAYLOAD)
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for EthernetFrame<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

impl<T: AsRef<[u8]>> fmt::Display for EthernetFrame<T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let Ok(src_addr) = self.src_addr();
    let Ok(dst_addr) = self.dst_addr();
    let Ok(ethertype) = self.ethertype();

    write!(
      f,
      "EthernetII src={} dst={} type={}",
      src_addr, dst_addr, ethertype
    )
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for EthernetFrame<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    let frame = match EthernetFrame::new_checked(buffer) {
      Err(err) => return write!(f, "{indent}({err})"),
      Ok(frame) => frame,
    };
    write!(f, "{indent}{frame}")?;

    let Ok(ethertype) = frame.ethertype();

    match ethertype {
      EthernetProtocol::AddressResolutionProtocol => {
        indent.increase(f)?;
        let Ok(payload) = frame.payload();

        super::AddressResolutionProtocolPacket::<&[u8]>::pretty_print(&payload, f, indent)
      }
      EthernetProtocol::InternetProtocolVersion4 => {
        indent.increase(f)?;
        let Ok(payload) = frame.payload();

        super::InternetProtocolVersion4Packet::<&[u8]>::pretty_print(&payload, f, indent)
      }
      EthernetProtocol::InternetProtocolVersion6 => {
        indent.increase(f)?;
        let Ok(payload) = frame.payload();

        super::InternetProtocolVersion6Packet::<&[u8]>::pretty_print(&payload, f, indent)
      }
      EthernetProtocol::Unknown(_) => Ok(()),
    }
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct EthernetRepresentation {
  pub src_addr: EthernetAddress,
  pub dst_addr: EthernetAddress,
  pub ethertype: EthernetProtocol,
}

impl EthernetRepresentation {
  pub fn parse<T: AsRef<[u8]> + ?Sized>(
    frame: &EthernetFrame<&T>,
  ) -> Result<EthernetRepresentation> {
    frame.check_len()?;
    let Ok(src_addr) = frame.src_addr();
    let Ok(dst_addr) = frame.dst_addr();
    let Ok(ethertype) = frame.ethertype();

    Ok(EthernetRepresentation {
      src_addr,
      dst_addr,
      ethertype,
    })
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(ETHERNET_HEADER_LEN)
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]>>(
    &self,
    frame: &mut EthernetFrame<T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = frame.set_src_addr(self.src_addr);
      let Ok(()) = frame.set_dst_addr(self.dst_addr);
      let Ok(()) = frame.set_ethertype(self.ethertype);
    };

    Ok(())
  }
}

#[cfg(test)]
mod test {

  use super::*;

  #[test]
  fn test_broadcast() {
    let Ok(is_broadcast) = EthernetAddress::BROADCAST.is_broadcast();
    assert!(matches!(
      is_broadcast,
      crate::explicit_answers::Broadcast::Broadcast
    ));
    let Ok(is_unicast) = EthernetAddress::BROADCAST.is_unicast();
    assert!(!matches!(
      is_unicast,
      crate::explicit_answers::Unicast::Unicast
    ));
    let Ok(is_multicast) = EthernetAddress::BROADCAST.is_multicast();
    assert!(matches!(
      is_multicast,
      crate::explicit_answers::Multicast::Multicast
    ));
    let Ok(is_local) = EthernetAddress::BROADCAST.is_local();
    assert!(matches!(is_local, crate::explicit_answers::Locality::Local));
  }
}

#[cfg(test)]
mod test_ipv4 {

  use super::*;

  static FRAME_BYTES: [u8; 64] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x08, 0x00, 0xaa,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0xff,
  ];

  static PAYLOAD_BYTES: [u8; 50] = [
    0xaa, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0xff,
  ];

  #[test]
  fn test_deconstruct() {
    let Ok(frame) =
      EthernetFrame::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&FRAME_BYTES));
    let Ok(dst_addr) = frame.dst_addr();
    assert_eq!(
      dst_addr,
      EthernetAddress([0x01, 0x02, 0x03, 0x04, 0x05, 0x06])
    );
    let Ok(src_addr) = frame.src_addr();
    assert_eq!(
      src_addr,
      EthernetAddress([0x11, 0x12, 0x13, 0x14, 0x15, 0x16])
    );
    let Ok(ethertype) = frame.ethertype();
    assert_eq!(ethertype, EthernetProtocol::InternetProtocolVersion4);
    let Ok(payload) = frame.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES)
    );
  }

  #[test]
  fn test_construct() {
    let mut bytes = vec![0xa5; 64];
    let Ok(mut frame) = EthernetFrame::new_unchecked(&mut bytes);
    let Ok(()) = frame.set_dst_addr(EthernetAddress([0x01, 0x02, 0x03, 0x04, 0x05, 0x06]));
    let Ok(()) = frame.set_src_addr(EthernetAddress([0x11, 0x12, 0x13, 0x14, 0x15, 0x16]));
    let Ok(()) = frame.set_ethertype(EthernetProtocol::InternetProtocolVersion4);
    let Ok(payload_mut) = frame.payload_mut();
    let Ok(()) = crate::slice_storage::copy(
      payload_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES),
    );
    let Ok(inner) = frame.into_inner();
    assert_eq!(
      ::core::convert::AsRef::<[_]>::as_ref(&*inner),
      ::core::convert::AsRef::<[_]>::as_ref(&FRAME_BYTES)
    );
  }
}

#[cfg(test)]
mod test_ipv6 {

  use super::*;

  static FRAME_BYTES: [u8; 54] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x86, 0xdd, 0x60,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
  ];

  static PAYLOAD_BYTES: [u8; 40] = [
    0x60, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
  ];

  #[test]
  fn test_deconstruct() {
    let Ok(frame) =
      EthernetFrame::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&FRAME_BYTES));
    let Ok(dst_addr) = frame.dst_addr();
    assert_eq!(
      dst_addr,
      EthernetAddress([0x01, 0x02, 0x03, 0x04, 0x05, 0x06])
    );
    let Ok(src_addr) = frame.src_addr();
    assert_eq!(
      src_addr,
      EthernetAddress([0x11, 0x12, 0x13, 0x14, 0x15, 0x16])
    );
    let Ok(ethertype) = frame.ethertype();
    assert_eq!(ethertype, EthernetProtocol::InternetProtocolVersion6);
    let Ok(payload) = frame.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES)
    );
  }

  #[test]
  fn test_construct() {
    let mut bytes = vec![0xa5; 54];
    let Ok(mut frame) = EthernetFrame::new_unchecked(&mut bytes);
    let Ok(()) = frame.set_dst_addr(EthernetAddress([0x01, 0x02, 0x03, 0x04, 0x05, 0x06]));
    let Ok(()) = frame.set_src_addr(EthernetAddress([0x11, 0x12, 0x13, 0x14, 0x15, 0x16]));
    let Ok(()) = frame.set_ethertype(EthernetProtocol::InternetProtocolVersion6);
    assert_eq!(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(PAYLOAD_BYTES.len());
        length
      },
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(
          {
            let Ok(explicit_value) = frame.payload_mut();
            explicit_value
          }
          .len(),
        );
        length
      }
    );
    let Ok(payload_mut) = frame.payload_mut();
    let Ok(()) = crate::slice_storage::copy(
      payload_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES),
    );
    let Ok(inner) = frame.into_inner();
    assert_eq!(
      ::core::convert::AsRef::<[_]>::as_ref(&*inner),
      ::core::convert::AsRef::<[_]>::as_ref(&FRAME_BYTES)
    );
  }
}
