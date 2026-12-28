use crate::network_byte_order::NetworkEndian;
use core::fmt;

use super::{Error, Result};
use super::{EthernetAddress, InternetProtocolVersion4Address};

use super::EthernetProtocol;

enum_with_unknown! {
    pub enum AddressResolutionProtocolHardware(u16) {
        Ethernet = 1
    }
}

enum_with_unknown! {
    pub enum AddressResolutionProtocolOperation(u16) {
        Request = 1,
        Reply = 2
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct AddressResolutionProtocolPacket<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;
  use console_core_arithmetic::WithinLimitsAdd;

  pub const HTYPE: Field = 0..2;
  pub const PTYPE: Field = 2..4;
  pub const HLEN: u32 = 4;
  pub const PLEN: u32 = 5;
  pub const OPER: Field = 6..8;

  #[derive(Clone, Copy)]
  pub(super) struct Lengths {
    pub hardware_len: u8,
    pub protocol_len: u8,
  }

  impl Lengths {
    pub fn sha(self) -> core::result::Result<Field, console_core_never::Never> {
      Ok(OPER.end..OPER.end.within_limits_add(u32::from(self.hardware_len)))
    }

    pub fn spa(self) -> core::result::Result<Field, console_core_never::Never> {
      let Ok(previous) = self.sha();
      Ok(previous.end..previous.end.within_limits_add(u32::from(self.protocol_len)))
    }

    pub fn tha(self) -> core::result::Result<Field, console_core_never::Never> {
      let Ok(previous) = self.spa();
      Ok(previous.end..previous.end.within_limits_add(u32::from(self.hardware_len)))
    }

    pub fn tpa(self) -> core::result::Result<Field, console_core_never::Never> {
      let Ok(previous) = self.tha();
      Ok(previous.end..previous.end.within_limits_add(u32::from(self.protocol_len)))
    }
  }
}

impl<T: AsRef<[u8]>> AddressResolutionProtocolPacket<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<AddressResolutionProtocolPacket<T>, console_core_never::Never> {
    Ok(AddressResolutionProtocolPacket { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<AddressResolutionProtocolPacket<T>> {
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

    match crate::explicit_answers::Flag::from(len < field::OPER.end) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => {
        let match_value = {
          let Ok(hardware_len) = self.hardware_len();
          let Ok(protocol_len) = self.protocol_len();

          crate::explicit_answers::Flag::from(
            len < {
              let Ok(explicit_value) = field::Lengths {
                hardware_len,
                protocol_len,
              }
              .tpa();
              explicit_value
            }
            .end,
          )
        };

        match match_value {
          crate::explicit_answers::Flag::Set => Err(Error),
          crate::explicit_answers::Flag::Clear => Ok(()),
        }
      }
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn hardware_type(
    &self,
  ) -> core::result::Result<AddressResolutionProtocolHardware, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::HTYPE);
      part
    });

    Ok(AddressResolutionProtocolHardware::from(raw))
  }

  #[inline]
  pub fn protocol_type(
    &self,
  ) -> core::result::Result<EthernetProtocol, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::PTYPE);
      part
    });

    Ok(EthernetProtocol::from(raw))
  }

  #[inline]
  pub fn hardware_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::HLEN)
  }

  #[inline]
  pub fn protocol_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::PLEN)
  }

  #[inline]
  pub fn operation(
    &self,
  ) -> core::result::Result<AddressResolutionProtocolOperation, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::OPER);
      part
    });

    Ok(AddressResolutionProtocolOperation::from(raw))
  }

  pub fn source_hardware_addr(&self) -> core::result::Result<&[u8], console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(hardware_len) = self.hardware_len();
    let Ok(protocol_len) = self.protocol_len();

    Ok({
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::Lengths {
          hardware_len,
          protocol_len,
        }
        .sha();
        explicit_value
      });
      part
    })
  }

  pub fn source_protocol_addr(&self) -> core::result::Result<&[u8], console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(hardware_len) = self.hardware_len();
    let Ok(protocol_len) = self.protocol_len();

    Ok({
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::Lengths {
          hardware_len,
          protocol_len,
        }
        .spa();
        explicit_value
      });
      part
    })
  }

  pub fn target_hardware_addr(&self) -> core::result::Result<&[u8], console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(hardware_len) = self.hardware_len();
    let Ok(protocol_len) = self.protocol_len();

    Ok({
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::Lengths {
          hardware_len,
          protocol_len,
        }
        .tha();
        explicit_value
      });
      part
    })
  }

  pub fn target_protocol_addr(&self) -> core::result::Result<&[u8], console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(hardware_len) = self.hardware_len();
    let Ok(protocol_len) = self.protocol_len();

    Ok({
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::Lengths {
          hardware_len,
          protocol_len,
        }
        .tpa();
        explicit_value
      });
      part
    })
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> AddressResolutionProtocolPacket<T> {
  #[inline]
  pub fn set_hardware_type(
    &mut self,
    value: AddressResolutionProtocolHardware,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::HTYPE);
          part
        },
        <u16 as ::core::convert::From<
          crate::wire::address_resolution_protocol::AddressResolutionProtocolHardware,
        >>::from(value),
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_protocol_type(
    &mut self,
    value: EthernetProtocol,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::PTYPE);
          part
        },
        <u16 as ::core::convert::From<crate::wire::ethernet::EthernetProtocol>>::from(value),
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_hardware_len(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::HLEN, octet);
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_protocol_len(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::PLEN, octet);
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_operation(
    &mut self,
    value: AddressResolutionProtocolOperation,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::OPER);
          part
        },
        <u16 as ::core::convert::From<
          crate::wire::address_resolution_protocol::AddressResolutionProtocolOperation,
        >>::from(value),
      );

      write_u16
    };

    Ok(())
  }

  pub fn set_source_hardware_addr(
    &mut self,
    value: &[u8],
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(own_hardware_len) = self.hardware_len();
      let Ok(own_protocol_len) = self.protocol_len();
      let (hardware_len, protocol_len) = (own_hardware_len, own_protocol_len);
      let data = self.buffer.as_mut();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, {
              let Ok(explicit_value) = field::Lengths {
                hardware_len,
                protocol_len,
              }
              .sha();
              explicit_value
            });
            part
          },
          value,
        );
      }
    };

    Ok(())
  }

  pub fn set_source_protocol_addr(
    &mut self,
    value: &[u8],
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(own_hardware_len) = self.hardware_len();
      let Ok(own_protocol_len) = self.protocol_len();
      let (hardware_len, protocol_len) = (own_hardware_len, own_protocol_len);
      let data = self.buffer.as_mut();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, {
              let Ok(explicit_value) = field::Lengths {
                hardware_len,
                protocol_len,
              }
              .spa();
              explicit_value
            });
            part
          },
          value,
        );
      }
    };

    Ok(())
  }

  pub fn set_target_hardware_addr(
    &mut self,
    value: &[u8],
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(own_hardware_len) = self.hardware_len();
      let Ok(own_protocol_len) = self.protocol_len();
      let (hardware_len, protocol_len) = (own_hardware_len, own_protocol_len);
      let data = self.buffer.as_mut();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, {
              let Ok(explicit_value) = field::Lengths {
                hardware_len,
                protocol_len,
              }
              .tha();
              explicit_value
            });
            part
          },
          value,
        );
      }
    };

    Ok(())
  }

  pub fn set_target_protocol_addr(
    &mut self,
    value: &[u8],
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(own_hardware_len) = self.hardware_len();
      let Ok(own_protocol_len) = self.protocol_len();
      let (hardware_len, protocol_len) = (own_hardware_len, own_protocol_len);
      let data = self.buffer.as_mut();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, {
              let Ok(explicit_value) = field::Lengths {
                hardware_len,
                protocol_len,
              }
              .tpa();
              explicit_value
            });
            part
          },
          value,
        );
      }
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for AddressResolutionProtocolPacket<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum AddressResolutionProtocolRepresentation {
  EthernetIpv4 {
    operation: AddressResolutionProtocolOperation,
    source_hardware_addr: EthernetAddress,
    source_protocol_addr: InternetProtocolVersion4Address,
    target_hardware_addr: EthernetAddress,
    target_protocol_addr: InternetProtocolVersion4Address,
  },
}

impl AddressResolutionProtocolRepresentation {
  pub fn parse<T: AsRef<[u8]>>(
    packet: &AddressResolutionProtocolPacket<T>,
  ) -> Result<AddressResolutionProtocolRepresentation> {
    packet.check_len()?;

    let Ok(hardware_type) = packet.hardware_type();
    let Ok(protocol_type) = packet.protocol_type();
    let Ok(hardware_len) = packet.hardware_len();
    let Ok(protocol_len) = packet.protocol_len();

    match (hardware_type, protocol_type, hardware_len, protocol_len) {
      (
        AddressResolutionProtocolHardware::Ethernet,
        EthernetProtocol::InternetProtocolVersion4,
        6,
        4,
      ) => {
        let Ok(operation) = packet.operation();
        let Ok(source_hardware_addr) = packet.source_hardware_addr();
        let Ok(ethernet_address) = EthernetAddress::from_bytes(source_hardware_addr);
        let Ok(source_protocol_addr) = packet.source_protocol_addr();

        Ok(AddressResolutionProtocolRepresentation::EthernetIpv4 {
          operation,
          source_hardware_addr: ethernet_address,
          source_protocol_addr: InternetProtocolVersion4Address::from_octets({
            let Ok(bytes) = crate::slice_storage::octets(source_protocol_addr);
            bytes
          }),
          target_hardware_addr: ({
            let Ok(explicit_value) = EthernetAddress::from_bytes({
              let Ok(explicit_value) = packet.target_hardware_addr();
              explicit_value
            });
            explicit_value
          }),
          target_protocol_addr: InternetProtocolVersion4Address::from_octets({
            let Ok(bytes) = crate::slice_storage::octets({
              let Ok(explicit_value) = packet.target_protocol_addr();
              explicit_value
            });
            bytes
          }),
        })
      }
      _ => Err(Error),
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match *self {
      AddressResolutionProtocolRepresentation::EthernetIpv4 { .. } => {
        {
          let Ok(explicit_value) = field::Lengths {
            hardware_len: 6,
            protocol_len: 4,
          }
          .tpa();
          explicit_value
        }
        .end
      }
    })
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]>>(
    &self,
    packet: &mut AddressResolutionProtocolPacket<T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    match *self {
      AddressResolutionProtocolRepresentation::EthernetIpv4 {
        operation,
        source_hardware_addr,
        source_protocol_addr,
        target_hardware_addr,
        target_protocol_addr,
      } => {
        let Ok(()) = packet.set_hardware_type(AddressResolutionProtocolHardware::Ethernet);
        let Ok(()) = packet.set_protocol_type(EthernetProtocol::InternetProtocolVersion4);
        let Ok(()) = packet.set_hardware_len(6);
        let Ok(()) = packet.set_protocol_len(4);
        let Ok(()) = packet.set_operation(operation);
        let Ok(bytes) = source_hardware_addr.as_bytes();
        let Ok(()) = packet.set_source_hardware_addr(bytes);
        let Ok(()) = packet.set_source_protocol_addr(&source_protocol_addr.octets());
        let Ok(target_hardware_addr_bytes) = target_hardware_addr.as_bytes();
        let Ok(()) = packet.set_target_hardware_addr(target_hardware_addr_bytes);
        let Ok(()) = packet.set_target_protocol_addr(&target_protocol_addr.octets());
      }
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]>> fmt::Display for AddressResolutionProtocolPacket<T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match AddressResolutionProtocolRepresentation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(crate::wire::Error) => {
        write!(f, "ARP (unrecognized)")?;
        let Ok(hardware_type) = self.hardware_type();
        let Ok(protocol_type) = self.protocol_type();
        let Ok(hardware_len) = self.hardware_len();
        let Ok(protocol_len) = self.protocol_len();
        let Ok(operation) = self.operation();
        write!(
          f,
          " htype={:?} ptype={:?} hlen={:?} plen={:?} op={:?}",
          hardware_type, protocol_type, hardware_len, protocol_len, operation
        )?;
        let Ok(source_hardware_addr) = self.source_hardware_addr();
        let Ok(source_protocol_addr) = self.source_protocol_addr();
        let Ok(target_hardware_addr) = self.target_hardware_addr();
        let Ok(target_protocol_addr) = self.target_protocol_addr();
        write!(
          f,
          " sha={:?} spa={:?} tha={:?} tpa={:?}",
          source_hardware_addr, source_protocol_addr, target_hardware_addr, target_protocol_addr
        )?;
        Ok(())
      }
    }
  }
}

impl fmt::Display for AddressResolutionProtocolRepresentation {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      AddressResolutionProtocolRepresentation::EthernetIpv4 {
        operation,
        source_hardware_addr,
        source_protocol_addr,
        target_hardware_addr,
        target_protocol_addr,
      } => {
        write!(
          f,
          "ARP type=Ethernet+IPv4 src={source_hardware_addr}/{source_protocol_addr} tgt={target_hardware_addr}/{target_protocol_addr} op={operation:?}"
        )
      }
    }
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for AddressResolutionProtocolPacket<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    match AddressResolutionProtocolPacket::new_checked(buffer) {
      Err(err) => write!(f, "{indent}({err})"),
      Ok(packet) => write!(f, "{indent}{packet}"),
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static PACKET_BYTES: [u8; 28] = [
    0x00, 0x01, 0x08, 0x00, 0x06, 0x04, 0x00, 0x01, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x21,
    0x22, 0x23, 0x24, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x41, 0x42, 0x43, 0x44,
  ];

  #[test]
  fn test_deconstruct() {
    let Ok(packet) = AddressResolutionProtocolPacket::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES),
    );
    let Ok(hardware_type) = packet.hardware_type();
    assert_eq!(hardware_type, AddressResolutionProtocolHardware::Ethernet);
    let Ok(protocol_type) = packet.protocol_type();
    assert_eq!(protocol_type, EthernetProtocol::InternetProtocolVersion4);
    let Ok(hardware_len) = packet.hardware_len();
    assert_eq!(hardware_len, 6);
    let Ok(protocol_len) = packet.protocol_len();
    assert_eq!(protocol_len, 4);
    let Ok(operation) = packet.operation();
    assert_eq!(operation, AddressResolutionProtocolOperation::Request);
    let Ok(source_hardware_addr) = packet.source_hardware_addr();
    assert_eq!(source_hardware_addr, &[0x11, 0x12, 0x13, 0x14, 0x15, 0x16]);
    let Ok(source_protocol_addr) = packet.source_protocol_addr();
    assert_eq!(source_protocol_addr, &[0x21, 0x22, 0x23, 0x24]);
    let Ok(target_hardware_addr) = packet.target_hardware_addr();
    assert_eq!(target_hardware_addr, &[0x31, 0x32, 0x33, 0x34, 0x35, 0x36]);
    let Ok(target_protocol_addr) = packet.target_protocol_addr();
    assert_eq!(target_protocol_addr, &[0x41, 0x42, 0x43, 0x44]);
  }

  #[test]
  fn test_construct() {
    let mut bytes = vec![0xa5; 28];
    let Ok(mut packet) = AddressResolutionProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_hardware_type(AddressResolutionProtocolHardware::Ethernet);
    let Ok(()) = packet.set_protocol_type(EthernetProtocol::InternetProtocolVersion4);
    let Ok(()) = packet.set_hardware_len(6);
    let Ok(()) = packet.set_protocol_len(4);
    let Ok(()) = packet.set_operation(AddressResolutionProtocolOperation::Request);
    let Ok(()) = packet.set_source_hardware_addr(&[0x11, 0x12, 0x13, 0x14, 0x15, 0x16]);
    let Ok(()) = packet.set_source_protocol_addr(&[0x21, 0x22, 0x23, 0x24]);
    let Ok(()) = packet.set_target_hardware_addr(&[0x31, 0x32, 0x33, 0x34, 0x35, 0x36]);
    let Ok(()) = packet.set_target_protocol_addr(&[0x41, 0x42, 0x43, 0x44]);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }

  fn packet_repr()
  -> core::result::Result<AddressResolutionProtocolRepresentation, console_core_never::Never> {
    let Ok(source_hardware_addr) =
      EthernetAddress::from_bytes(&[0x11, 0x12, 0x13, 0x14, 0x15, 0x16]);

    Ok(AddressResolutionProtocolRepresentation::EthernetIpv4 {
      operation: AddressResolutionProtocolOperation::Request,
      source_hardware_addr,
      source_protocol_addr: InternetProtocolVersion4Address::from_octets([
        0x21, 0x22, 0x23, 0x24,
      ]),
      target_hardware_addr: {
        let Ok(explicit_value) =
          EthernetAddress::from_bytes(&[0x31, 0x32, 0x33, 0x34, 0x35, 0x36]);
        explicit_value
      },
      target_protocol_addr: InternetProtocolVersion4Address::from_octets([
        0x41, 0x42, 0x43, 0x44,
      ]),
    })
  }

  #[test]
  fn test_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = AddressResolutionProtocolPacket::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES),
    );
    let repr = AddressResolutionProtocolRepresentation::parse(&packet)?;
    assert_eq!(repr, {
      let Ok(explicit_value) = packet_repr();
      explicit_value
    });
    Ok(())
  }

  #[test]
  fn test_emit() {
    let mut bytes = vec![0xa5; 28];
    let Ok(mut packet) = AddressResolutionProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = {
      let Ok(explicit_value) = packet_repr();
      explicit_value
    }
    .emit(&mut packet);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }
}
