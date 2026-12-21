use crate::network_byte_order::NetworkEndian;

use super::{Error, Result};
use crate::wire::InternetProtocolVersion6Address;
use crate::wire::internet_control_message_protocol_version_6::{
  InternetControlMessageProtocolVersion6Message, InternetControlMessageProtocolVersion6Packet,
  field,
};

enum_with_unknown! {
    pub enum MulticastListenerDiscoveryRecordType(u8) {
        ModeIsInclude   = 0x01,
        ModeIsExclude   = 0x02,
        ChangeToInclude = 0x03,
        ChangeToExclude = 0x04,
        AllowNewSources = 0x05,
        BlockOldSources = 0x06
    }
}

impl<T: AsRef<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn max_resp_code(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::MAX_RESP_CODE);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn mcast_addr(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::QUERY_MCAST_ADDR);
        part
      });
      bytes
    }))
  }

  #[inline]
  pub fn s_flag(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(crate::explicit_answers::Flag::from(
      ({
        let Ok(byte) = crate::slice_storage::byte(data, field::SQRV);
        byte
      } & 0x08)
        != 0,
    ))
  }

  #[inline]
  pub fn qrv(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::SQRV);
        byte
      } & 0x7,
    )
  }

  #[inline]
  pub fn qqic(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::QQIC)
  }

  #[inline]
  pub fn num_srcs(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::QUERY_NUM_SRCS);
        part
      });
      explicit_value
    })
  }
}

impl<T: AsRef<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn nr_mcast_addr_rcrds(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::NR_MCAST_RCRDS);
        part
      });
      explicit_value
    })
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn set_max_resp_code(
    &mut self,
    code: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::MAX_RESP_CODE);
          part
        },
        code,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_mcast_addr(
    &mut self,
    addr: InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::QUERY_MCAST_ADDR);
          part
        },
        &addr.octets(),
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_s_flag(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let current = {
        let Ok(byte) = crate::slice_storage::byte(data, field::SQRV);
        byte
      };

      {
        let octet = 0x8 | (current & 0x7);
        let Ok(()) = crate::slice_storage::put(data, field::SQRV, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn clear_s_flag(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = {
          let Ok(byte) = crate::slice_storage::byte(data, field::SQRV);
          byte
        } & 0x7;
        let Ok(()) = crate::slice_storage::put(data, field::SQRV, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_qrv(&mut self, value: u8) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = ({
          let Ok(byte) = crate::slice_storage::byte(data, field::SQRV);
          byte
        } & 0x8)
          | value & 0x7;
        let Ok(()) = crate::slice_storage::put(data, field::SQRV, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_qqic(&mut self, value: u8) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::QQIC, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_num_srcs(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::QUERY_NUM_SRCS);
          part
        },
        value,
      );
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn set_nr_mcast_addr_rcrds(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::NR_MCAST_RCRDS);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct MulticastListenerDiscoveryAddressRecord<T: AsRef<[u8]>> {
  buffer: T,
}

impl<T: AsRef<[u8]>> MulticastListenerDiscoveryAddressRecord<T> {
  pub const fn new_unchecked(buffer: T) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<Self> {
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

    match crate::explicit_answers::Flag::from(len < field::RECORD_MCAST_ADDR.end) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => Ok(()),
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }
}

impl<T: AsRef<[u8]>> MulticastListenerDiscoveryAddressRecord<T> {
  #[inline]
  pub fn record_type(
    &self,
  ) -> core::result::Result<MulticastListenerDiscoveryRecordType, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(MulticastListenerDiscoveryRecordType::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::RECORD_TYPE);
      byte
    }))
  }

  #[inline]
  pub fn aux_data_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::AUX_DATA_LEN)
  }

  #[inline]
  pub fn num_srcs(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::RECORD_NUM_SRCS);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn mcast_addr(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::RECORD_MCAST_ADDR);
        part
      });
      bytes
    }))
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> MulticastListenerDiscoveryAddressRecord<&'a T> {
  #[inline]
  pub fn payload(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::region(data, field::RECORD_MCAST_ADDR.end..)
  }
}

impl<T: AsMut<[u8]> + AsRef<[u8]>> MulticastListenerDiscoveryAddressRecord<T> {
  #[inline]
  pub fn set_record_type(
    &mut self,
    rty: MulticastListenerDiscoveryRecordType,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<
          crate::wire::multicast_listener_discovery::MulticastListenerDiscoveryRecordType,
        >>::from(rty);
        let Ok(()) = crate::slice_storage::put(data, field::RECORD_TYPE, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_aux_data_len(
    &mut self,
    len: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = len;
        let Ok(()) = crate::slice_storage::put(data, field::AUX_DATA_LEN, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_num_srcs(
    &mut self,
    num_srcs: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::RECORD_NUM_SRCS);
          part
        },
        num_srcs,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_mcast_addr(
    &mut self,
    addr: InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      match crate::explicit_answers::Multicast::from(addr.is_multicast()) {
        crate::explicit_answers::Multicast::Other => {
          net_debug!("Invalid multicast record address {}", addr);
          return Ok(());
        }
        crate::explicit_answers::Multicast::Multicast => {}
      }

      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::RECORD_MCAST_ADDR);
          part
        },
        &addr.octets(),
      );
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> MulticastListenerDiscoveryAddressRecord<T> {
  #[inline]
  pub fn payload_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let data = self.buffer.as_mut();

    crate::slice_storage::region_mut(data, field::RECORD_MCAST_ADDR.end..)
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct MulticastListenerDiscoveryAddressRecordRepresentation<'a> {
  pub record_type: MulticastListenerDiscoveryRecordType,
  pub aux_data_len: u8,
  pub num_srcs: u16,
  pub mcast_addr: InternetProtocolVersion6Address,
  pub payload: &'a [u8],
}

impl<'a> MulticastListenerDiscoveryAddressRecordRepresentation<'a> {
  pub const fn new(
    record_type: MulticastListenerDiscoveryRecordType,
    mcast_addr: InternetProtocolVersion6Address,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      record_type,
      aux_data_len: 0,
      num_srcs: 0,
      mcast_addr,
      payload: &[],
    })
  }

  pub fn parse<T>(record: &MulticastListenerDiscoveryAddressRecord<&'a T>) -> Result<Self>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    let Ok(num_srcs) = record.num_srcs();
    let Ok(mcast_addr) = record.mcast_addr();
    let Ok(record_type) = record.record_type();
    let Ok(aux_data_len) = record.aux_data_len();
    let Ok(payload) = record.payload();

    Ok(Self {
      num_srcs,
      mcast_addr,
      record_type,
      aux_data_len,
      payload,
    })
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(field::RECORD_MCAST_ADDR.end)
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]>>(
    &self,
    record: &mut MulticastListenerDiscoveryAddressRecord<T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = record.set_record_type(self.record_type);
      let Ok(()) = record.set_aux_data_len(self.aux_data_len);
      let Ok(()) = record.set_num_srcs(self.num_srcs);
      let Ok(()) = record.set_mcast_addr(self.mcast_addr);
    };

    Ok(())
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum MulticastListenerDiscoveryRepresentation<'a> {
  Query {
    max_resp_code: u16,
    mcast_addr: InternetProtocolVersion6Address,
    s_flag: bool,
    qrv: u8,
    qqic: u8,
    num_srcs: u16,
    data: &'a [u8],
  },
  Report {
    nr_mcast_addr_rcrds: u16,
    data: &'a [u8],
  },
  ReportRecordReprs(&'a [MulticastListenerDiscoveryAddressRecordRepresentation<'a>]),
}

impl<'a> MulticastListenerDiscoveryRepresentation<'a> {
  pub fn parse<T>(
    packet: &InternetControlMessageProtocolVersion6Packet<&'a T>,
  ) -> Result<MulticastListenerDiscoveryRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    let Ok(msg_type) = packet.msg_type();

    match msg_type {
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery => {
        let Ok(max_resp_code) = packet.max_resp_code();
        let Ok(mcast_addr) = packet.mcast_addr();

        let Ok(s_flag) = packet.s_flag();

        Ok(MulticastListenerDiscoveryRepresentation::Query {
          max_resp_code,
          mcast_addr,
          s_flag: matches!(s_flag, crate::explicit_answers::Flag::Set),
          qrv: {
            let Ok(explicit_value) = packet.qrv();
            explicit_value
          },
          qqic: {
            let Ok(explicit_value) = packet.qqic();
            explicit_value
          },
          num_srcs: {
            let Ok(explicit_value) = packet.num_srcs();
            explicit_value
          },
          data: {
            let Ok(explicit_value) = packet.payload();
            explicit_value
          },
        })
      }
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport => {
        let Ok(nr_mcast_addr_rcrds) = packet.nr_mcast_addr_rcrds();
        let Ok(data) = packet.payload();

        Ok(MulticastListenerDiscoveryRepresentation::Report {
          nr_mcast_addr_rcrds,
          data,
        })
      }
      InternetControlMessageProtocolVersion6Message::DstUnreachable
      | InternetControlMessageProtocolVersion6Message::PktTooBig
      | InternetControlMessageProtocolVersion6Message::TimeExceeded
      | InternetControlMessageProtocolVersion6Message::ParamProblem
      | InternetControlMessageProtocolVersion6Message::EchoRequest
      | InternetControlMessageProtocolVersion6Message::EchoReply
      | InternetControlMessageProtocolVersion6Message::RouterSolicit
      | InternetControlMessageProtocolVersion6Message::RouterAdvert
      | InternetControlMessageProtocolVersion6Message::NeighborSolicit
      | InternetControlMessageProtocolVersion6Message::NeighborAdvert
      | InternetControlMessageProtocolVersion6Message::Redirect
      | InternetControlMessageProtocolVersion6Message::RplControl
      | InternetControlMessageProtocolVersion6Message::Unknown(_) => Err(Error),
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self {
      MulticastListenerDiscoveryRepresentation::Query { data, .. } => {
        u32::wrapping_add(field::QUERY_NUM_SRCS.end, {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
          length
        })
      }
      MulticastListenerDiscoveryRepresentation::Report { data, .. } => {
        u32::wrapping_add(field::NR_MCAST_RCRDS.end, {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
          length
        })
      }
      MulticastListenerDiscoveryRepresentation::ReportRecordReprs(_data) => {
        field::NR_MCAST_RCRDS.end
      }
    })
  }

  pub fn emit<T>(
    &self,
    packet: &mut InternetControlMessageProtocolVersion6Packet<&mut T>,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match self {
      MulticastListenerDiscoveryRepresentation::Query {
        max_resp_code,
        mcast_addr,
        s_flag,
        qrv,
        qqic,
        num_srcs,
        data,
      } => {
        let Ok(()) = packet.set_msg_type(
          InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery,
        );
        let Ok(()) = packet.set_msg_code(0);
        let Ok(()) = packet.clear_reserved();
        let Ok(()) = packet.set_max_resp_code(*max_resp_code);
        let Ok(()) = packet.set_mcast_addr(*mcast_addr);

        match crate::explicit_answers::Flag::from(*s_flag) {
          crate::explicit_answers::Flag::Set => {
            let Ok(()) = packet.set_s_flag();
          }
          crate::explicit_answers::Flag::Clear => {
            let Ok(()) = packet.clear_s_flag();
          }
        }

        let Ok(()) = packet.set_qrv(*qrv);
        let Ok(()) = packet.set_qqic(*qqic);
        let Ok(()) = packet.set_num_srcs(*num_srcs);
        let Ok(payload_mut) = packet.payload_mut();
        let Ok(()) = crate::slice_storage::copy(payload_mut, data);
      }
      MulticastListenerDiscoveryRepresentation::Report {
        nr_mcast_addr_rcrds,
        data,
      } => {
        let Ok(()) = packet.set_msg_type(
          InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport,
        );
        let Ok(()) = packet.set_msg_code(0);
        let Ok(()) = packet.clear_reserved();
        let Ok(()) = packet.set_nr_mcast_addr_rcrds(*nr_mcast_addr_rcrds);
        let Ok(payload_mut) = packet.payload_mut();
        let Ok(()) = crate::slice_storage::copy(payload_mut, data);
      }
      MulticastListenerDiscoveryRepresentation::ReportRecordReprs(records) => {
        let Ok(()) = packet.set_msg_type(
          InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport,
        );
        let Ok(()) = packet.set_msg_code(0);
        let Ok(()) = packet.clear_reserved();
        let Ok(()) = packet.set_nr_mcast_addr_rcrds(
          match console_core_number_conversion::wrapped::<_, u16>({
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(records.len());
            length
          }) {
            Ok(converted_position) => converted_position,
          },
        );
        let Ok(mut payload) = packet.payload_mut();

        for record in *records {
          let Ok(mut address_record) =
            MulticastListenerDiscoveryAddressRecord::new_unchecked(&mut *payload);
          let Ok(()) = record.emit(&mut address_record);
          let Ok(buffer_len) = record.buffer_len();
          payload = {
            let Ok(part) = crate::slice_storage::region_mut(payload, buffer_len..);
            part
          };
        }
      }
    };

    Ok(())
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::device::ChecksumCapabilities;
  use crate::wire::internet_control_message_protocol_version_6::InternetControlMessageProtocolVersion6Message;
  use crate::wire::{
    IPV6_LINK_LOCAL_ALL_NODES, IPV6_LINK_LOCAL_ALL_ROUTERS,
    InternetControlMessageProtocolVersion6Representation,
  };

  static QUERY_PACKET_BYTES: [u8; 44] = [
    0x82, 0x00, 0x73, 0x74, 0x04, 0x00, 0x00, 0x00, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x12, 0x00, 0x01, 0xff, 0x02,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02,
  ];

  static QUERY_PACKET_PAYLOAD: [u8; 16] = [
    0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x02,
  ];

  static REPORT_PACKET_BYTES: [u8; 44] = [
    0x8f, 0x00, 0x73, 0x85, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0xff, 0x02, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x02,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02,
  ];

  static REPORT_PACKET_PAYLOAD: [u8; 36] = [
    0x01, 0x00, 0x00, 0x01, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x02,
  ];
  enum Fixture {
    Query,
    Report,
  }

  fn create_repr<'a>(
    ty: Fixture,
  ) -> core::result::Result<
    InternetControlMessageProtocolVersion6Representation<'a>,
    console_core_never::Never,
  > {
    Ok(match ty {
      Fixture::Query => {
        InternetControlMessageProtocolVersion6Representation::MulticastListenerDiscovery(
          MulticastListenerDiscoveryRepresentation::Query {
            max_resp_code: 0x400,
            mcast_addr: IPV6_LINK_LOCAL_ALL_NODES,
            s_flag: true,
            qrv: 0x02,
            qqic: 0x12,
            num_srcs: 0x01,
            data: &QUERY_PACKET_PAYLOAD,
          },
        )
      }
      Fixture::Report => {
        InternetControlMessageProtocolVersion6Representation::MulticastListenerDiscovery(
          MulticastListenerDiscoveryRepresentation::Report {
            nr_mcast_addr_rcrds: 1,
            data: &REPORT_PACKET_PAYLOAD,
          },
        )
      }
    })
  }

  #[test]
  fn test_query_deconstruct() -> ::core::result::Result<(), ::core::array::TryFromSliceError> {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&QUERY_PACKET_BYTES),
    );
    let Ok(msg_type) = packet.msg_type();
    assert_eq!(
      msg_type,
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery
    );
    let Ok(msg_code) = packet.msg_code();
    assert_eq!(msg_code, 0);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x7374);
    let Ok(max_resp_code) = packet.max_resp_code();
    assert_eq!(max_resp_code, 0x0400);
    let Ok(mcast_addr) = packet.mcast_addr();
    assert_eq!(mcast_addr, IPV6_LINK_LOCAL_ALL_NODES);
    let Ok(s_flag) = packet.s_flag();
    assert!(matches!(s_flag, crate::explicit_answers::Flag::Set));
    let Ok(qrv) = packet.qrv();
    assert_eq!(qrv, 0x02);
    let Ok(qqic) = packet.qqic();
    assert_eq!(qqic, 0x12);
    let Ok(num_srcs) = packet.num_srcs();
    assert_eq!(num_srcs, 0x01);
    let Ok(payload) = packet.payload();
    let octets = payload.try_into()?;
    assert_eq!(
      InternetProtocolVersion6Address::from_octets(octets),
      IPV6_LINK_LOCAL_ALL_ROUTERS
    );
    Ok(())
  }

  #[test]
  fn test_query_construct() {
    let mut bytes = [0xff; 44];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = packet.set_msg_type(
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery,
    );
    let Ok(()) = packet.set_msg_code(0);
    let Ok(()) = packet.set_max_resp_code(0x0400);
    let Ok(()) = packet.set_mcast_addr(IPV6_LINK_LOCAL_ALL_NODES);
    let Ok(()) = packet.set_s_flag();
    let Ok(()) = packet.set_qrv(0x02);
    let Ok(()) = packet.set_qqic(0x12);
    let Ok(()) = packet.set_num_srcs(0x01);
    let Ok(payload_mut) = packet.payload_mut();
    let Ok(()) = crate::slice_storage::copy(payload_mut, &IPV6_LINK_LOCAL_ALL_ROUTERS.octets());
    let Ok(()) = packet.clear_reserved();
    let Ok(()) = packet.fill_checksum(&IPV6_LINK_LOCAL_ALL_NODES, &IPV6_LINK_LOCAL_ALL_ROUTERS);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&QUERY_PACKET_BYTES)
    );
  }

  #[test]
  fn test_record_deconstruct() -> ::core::result::Result<(), ::core::array::TryFromSliceError> {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&REPORT_PACKET_BYTES),
    );
    let Ok(msg_type) = packet.msg_type();
    assert_eq!(
      msg_type,
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport
    );
    let Ok(msg_code) = packet.msg_code();
    assert_eq!(msg_code, 0);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x7385);
    let Ok(nr_mcast_addr_rcrds) = packet.nr_mcast_addr_rcrds();
    assert_eq!(nr_mcast_addr_rcrds, 0x01);
    let Ok(payload) = packet.payload();
    let Ok(addr_rcrd) = MulticastListenerDiscoveryAddressRecord::new_unchecked(payload);
    let Ok(record_type) = addr_rcrd.record_type();
    assert_eq!(
      record_type,
      MulticastListenerDiscoveryRecordType::ModeIsInclude
    );
    let Ok(aux_data_len) = addr_rcrd.aux_data_len();
    assert_eq!(aux_data_len, 0x00);
    let Ok(num_srcs) = addr_rcrd.num_srcs();
    assert_eq!(num_srcs, 0x01);
    let Ok(mcast_addr) = addr_rcrd.mcast_addr();
    assert_eq!(mcast_addr, IPV6_LINK_LOCAL_ALL_NODES);
    let Ok(addr_rcrd_payload) = addr_rcrd.payload();
    let octets = addr_rcrd_payload.try_into()?;
    assert_eq!(
      InternetProtocolVersion6Address::from_octets(octets),
      IPV6_LINK_LOCAL_ALL_ROUTERS
    );
    Ok(())
  }

  #[test]
  fn test_record_construct() {
    let mut bytes = [0xff; 44];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = packet.set_msg_type(
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport,
    );
    let Ok(()) = packet.set_msg_code(0);
    let Ok(()) = packet.clear_reserved();
    let Ok(()) = packet.set_nr_mcast_addr_rcrds(1);

    {
      let Ok(payload_mut) = packet.payload_mut();
      let Ok(mut addr_rcrd) = MulticastListenerDiscoveryAddressRecord::new_unchecked(payload_mut);
      let Ok(()) = addr_rcrd.set_record_type(MulticastListenerDiscoveryRecordType::ModeIsInclude);
      let Ok(()) = addr_rcrd.set_aux_data_len(0);
      let Ok(()) = addr_rcrd.set_num_srcs(1);
      let Ok(()) = addr_rcrd.set_mcast_addr(IPV6_LINK_LOCAL_ALL_NODES);
      let Ok(addr_rcrd_payload_mut) = addr_rcrd.payload_mut();
      let Ok(()) =
        crate::slice_storage::copy(addr_rcrd_payload_mut, &IPV6_LINK_LOCAL_ALL_ROUTERS.octets());
    }

    let Ok(()) = packet.fill_checksum(&IPV6_LINK_LOCAL_ALL_NODES, &IPV6_LINK_LOCAL_ALL_ROUTERS);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&REPORT_PACKET_BYTES)
    );
  }

  #[test]
  fn test_query_repr_parse() {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&QUERY_PACKET_BYTES),
    );
    let repr = InternetControlMessageProtocolVersion6Representation::parse(
      &IPV6_LINK_LOCAL_ALL_NODES,
      &IPV6_LINK_LOCAL_ALL_ROUTERS,
      &packet,
      &ChecksumCapabilities::default(),
    );
    assert_eq!(
      repr,
      Ok({
        let Ok(expected) = create_repr(Fixture::Query);
        expected
      })
    );
  }

  #[test]
  fn test_report_repr_parse() {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&REPORT_PACKET_BYTES),
    );
    let repr = InternetControlMessageProtocolVersion6Representation::parse(
      &IPV6_LINK_LOCAL_ALL_NODES,
      &IPV6_LINK_LOCAL_ALL_ROUTERS,
      &packet,
      &ChecksumCapabilities::default(),
    );
    assert_eq!(
      repr,
      Ok({
        let Ok(expected) = create_repr(Fixture::Report);
        expected
      })
    );
  }

  #[test]
  fn test_query_repr_emit() {
    let mut bytes = [0x2a; 44];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(repr) = create_repr(Fixture::Query);
    let Ok(()) = repr.emit(
      &IPV6_LINK_LOCAL_ALL_NODES,
      &IPV6_LINK_LOCAL_ALL_ROUTERS,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&QUERY_PACKET_BYTES)
    );
  }

  #[test]
  fn test_report_repr_emit() {
    let mut bytes = [0x2a; 44];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(repr) = create_repr(Fixture::Report);
    let Ok(()) = repr.emit(
      &IPV6_LINK_LOCAL_ALL_NODES,
      &IPV6_LINK_LOCAL_ALL_ROUTERS,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&REPORT_PACKET_BYTES)
    );
  }
}
