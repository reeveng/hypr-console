use crate::network_byte_order::NetworkEndian;
use core::{cmp, fmt, ops};

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::internet_protocol::checksum;
use crate::wire::{InternetAddress, InternetProtocol};

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub struct TransmissionControlProtocolSeqNumber(pub i32);

impl TransmissionControlProtocolSeqNumber {
  pub fn max(self, rhs: Self) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match self.0.wrapping_sub(rhs.0).cmp(&0) {
      core::cmp::Ordering::Greater => self,
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => rhs,
    })
  }

  pub fn min(self, rhs: Self) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match self.0.wrapping_sub(rhs.0).cmp(&0) {
      core::cmp::Ordering::Less => self,
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => rhs,
    })
  }
}

impl fmt::Display for TransmissionControlProtocolSeqNumber {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "{}", i32::cast_unsigned(self.0))
  }
}

impl ops::Add<u32> for TransmissionControlProtocolSeqNumber {
  type Output = TransmissionControlProtocolSeqNumber;

  fn add(self, rhs: u32) -> TransmissionControlProtocolSeqNumber {
    TransmissionControlProtocolSeqNumber(self.0.wrapping_add(rhs.cast_signed()))
  }
}

impl ops::Sub<u32> for TransmissionControlProtocolSeqNumber {
  type Output = TransmissionControlProtocolSeqNumber;

  fn sub(self, rhs: u32) -> TransmissionControlProtocolSeqNumber {
    TransmissionControlProtocolSeqNumber(self.0.wrapping_sub(rhs.cast_signed()))
  }
}

impl ops::AddAssign<u32> for TransmissionControlProtocolSeqNumber {
  fn add_assign(&mut self, rhs: u32) {
    *self = *self + rhs;
  }
}

impl ops::Sub for TransmissionControlProtocolSeqNumber {
  type Output = u32;

  fn sub(self, rhs: TransmissionControlProtocolSeqNumber) -> u32 {
    self.0.wrapping_sub(rhs.0).cast_unsigned()
  }
}

impl cmp::PartialOrd for TransmissionControlProtocolSeqNumber {
  fn partial_cmp(&self, other: &TransmissionControlProtocolSeqNumber) -> Option<cmp::Ordering> {
    self.0.wrapping_sub(other.0).partial_cmp(&0)
  }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct TransmissionControlProtocolPacket<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const SRC_PORT: Field = 0..2;
  pub const DST_PORT: Field = 2..4;
  pub const SEQ_NUM: Field = 4..8;
  pub const ACK_NUM: Field = 8..12;
  pub const FLAGS: Field = 12..14;
  pub const WIN_SIZE: Field = 14..16;
  pub const CHECKSUM: Field = 16..18;
  pub const URGENT: Field = 18..20;

  pub fn options(length: u8) -> core::result::Result<Field, console_core_never::Never> {
    Ok(URGENT.end..(u32::from(length)))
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

pub const TCP_HEADER_LEN: u32 = field::URGENT.end;

impl<T: AsRef<[u8]>> TransmissionControlProtocolPacket<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<TransmissionControlProtocolPacket<T>, console_core_never::Never> {
    Ok(TransmissionControlProtocolPacket { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<TransmissionControlProtocolPacket<T>> {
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

    match crate::explicit_answers::Flag::from(len < field::URGENT.end) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => {
        let Ok(own_header_len) = self.header_len();
        let header_len = u32::from(own_header_len);

        match crate::explicit_answers::Flag::from(
          !(field::URGENT.end..=len).contains(&header_len),
        ) {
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
  pub fn src_port(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::SRC_PORT);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn dst_port(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::DST_PORT);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn seq_number(
    &self,
  ) -> core::result::Result<TransmissionControlProtocolSeqNumber, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(TransmissionControlProtocolSeqNumber({
      let Ok(explicit_value) = NetworkEndian::read_i32({
        let Ok(part) = crate::slice_storage::region(data, field::SEQ_NUM);
        part
      });
      explicit_value
    }))
  }

  #[inline]
  pub fn ack_number(
    &self,
  ) -> core::result::Result<TransmissionControlProtocolSeqNumber, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(TransmissionControlProtocolSeqNumber({
      let Ok(explicit_value) = NetworkEndian::read_i32({
        let Ok(part) = crate::slice_storage::region(data, field::ACK_NUM);
        part
      });
      explicit_value
    }))
  }

  #[inline]
  pub fn fin(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_FIN != 0,
    ))
  }

  #[inline]
  pub fn syn(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_SYN != 0,
    ))
  }

  #[inline]
  pub fn rst(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_RST != 0,
    ))
  }

  #[inline]
  pub fn psh(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_PSH != 0,
    ))
  }

  #[inline]
  pub fn ack(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_ACK != 0,
    ))
  }

  #[inline]
  pub fn urg(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_URG != 0,
    ))
  }

  #[inline]
  pub fn ece(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_ECE != 0,
    ))
  }

  #[inline]
  pub fn cwr(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_CWR != 0,
    ))
  }

  #[inline]
  pub fn ns(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(crate::explicit_answers::Flag::from(
      raw & field::FLG_NS != 0,
    ))
  }

  #[inline]
  pub fn header_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(raw) = NetworkEndian::read_u16({
      let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
      part
    });

    Ok(
      match console_core_number_conversion::wrapped::<_, u8>(u16::wrapping_mul(
        u16::wrapping_shr(raw, 12_u32),
        4,
      )) {
        Ok(converted_position) => converted_position,
      },
    )
  }

  #[inline]
  pub fn window_len(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::WIN_SIZE);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn checksum(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::CHECKSUM);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn urgent_at(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::URGENT);
        part
      });
      explicit_value
    })
  }

  pub fn segment_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let mut length = {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
      length
    }
    .wrapping_sub(u32::from({
      let Ok(explicit_value) = self.header_len();
      explicit_value
    }));

    {
      let Ok(syn) = self.syn();

      match syn {
        crate::explicit_answers::Flag::Set => length = length.wrapping_add(1),
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let Ok(fin) = self.fin();

      match fin {
        crate::explicit_answers::Flag::Set => length = length.wrapping_add(1),
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    Ok(length)
  }

  pub fn selective_ack_permitted(
    &self,
  ) -> Result<crate::explicit_answers::SelectiveAckPermission> {
    let summary = self.options_summary()?;
    Ok(
      match crate::explicit_answers::Flag::from(summary.sack_permitted) {
        crate::explicit_answers::Flag::Set => {
          crate::explicit_answers::SelectiveAckPermission::Permitted
        }
        crate::explicit_answers::Flag::Clear => {
          crate::explicit_answers::SelectiveAckPermission::NotPermitted
        }
      },
    )
  }

  pub fn selective_ack_ranges(&self) -> Result<[Option<(u32, u32)>; 3]> {
    let summary = self.options_summary()?;
    Ok(summary.sack_ranges)
  }

  pub fn options_summary(&self) -> Result<TransmissionControlProtocolOptionSummary> {
    let data = self.buffer.as_ref();
    let Ok(header_len) = self.header_len();
    let mut options = {
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::options(header_len);
        explicit_value
      });
      part
    };
    let mut summary = TransmissionControlProtocolOptionSummary::default();

    for _octet in options.iter() {
      match options {
        [] => break,
        [_, ..] => {}
      }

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

  pub fn verify_partial_checksum(
    &self,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
  ) -> core::result::Result<crate::explicit_answers::ChecksumValidity, console_core_never::Never>
  {
    let data = self.buffer.as_ref();

    let pseudo_header = match checksum::pseudo_header(
      src_addr,
      dst_addr,
      InternetProtocol::TransmissionControlProtocol,
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
        length
      },
    ) {
      Ok(value) => value,
      Err(crate::wire::Error) => {
        net_debug!("Mismatched IP address families");
        return Ok(crate::explicit_answers::ChecksumValidity::Invalid);
      }
    };
    let Ok(checksum) = self.checksum();

    Ok(crate::explicit_answers::ChecksumValidity::from(
      pseudo_header == checksum,
    ))
  }

  pub fn verify_checksum(
    &self,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
  ) -> core::result::Result<crate::explicit_answers::ChecksumValidity, console_core_never::Never>
  {
    let data = self.buffer.as_ref();
    let pseudo_header = match checksum::pseudo_header(
      src_addr,
      dst_addr,
      InternetProtocol::TransmissionControlProtocol,
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
        length
      },
    ) {
      Ok(value) => value,
      Err(crate::wire::Error) => {
        net_debug!("Mismatched IP address families");
        return Ok(crate::explicit_answers::ChecksumValidity::Invalid);
      }
    };
    let Ok(combine) = checksum::combine(&[pseudo_header, {
      let Ok(explicit_value) = checksum::data(data);
      explicit_value
    }]);

    Ok(crate::explicit_answers::ChecksumValidity::from(
      combine == !0,
    ))
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> TransmissionControlProtocolPacket<&'a T> {
  #[inline]
  pub fn options(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let data = self.buffer.as_ref();

    Ok({
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::options(header_len);
        explicit_value
      });
      part
    })
  }

  #[inline]
  pub fn payload(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let Ok(own_header_len) = self.header_len();
    let header_len = u32::from(own_header_len);
    let data = self.buffer.as_ref();

    crate::slice_storage::region(data, header_len..)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> TransmissionControlProtocolPacket<T> {
  #[inline]
  pub fn set_src_port(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::SRC_PORT);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_dst_port(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::DST_PORT);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_seq_number(
    &mut self,
    value: TransmissionControlProtocolSeqNumber,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_i32) = NetworkEndian::write_i32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::SEQ_NUM);
          part
        },
        value.0,
      );

      write_i32
    };

    Ok(())
  }

  #[inline]
  pub fn set_ack_number(
    &mut self,
    value: TransmissionControlProtocolSeqNumber,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_i32) = NetworkEndian::write_i32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::ACK_NUM);
          part
        },
        value.0,
      );

      write_i32
    };

    Ok(())
  }

  #[inline]
  pub fn clear_flags(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = raw & !0x0fff;
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_fin(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_FIN,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_FIN,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_syn(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_SYN,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_SYN,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_rst(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_RST,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_RST,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_psh(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_PSH,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_PSH,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_ack(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_ACK,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_ACK,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_urg(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_URG,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_URG,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_ece(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_ECE,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_ECE,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_cwr(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_CWR,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_CWR,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_ns(
    &mut self,
    value: crate::explicit_answers::Flag,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Flag::Set => raw | field::FLG_NS,
        crate::explicit_answers::Flag::Clear => raw & !field::FLG_NS,
      };
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_header_len(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLAGS);
        part
      });
      let raw_2 =
        (raw & !0xf000) | u16::wrapping_shl(u16::wrapping_div(u16::from(value), 4), 12_u32);
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLAGS);
          part
        },
        raw_2,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_window_len(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::WIN_SIZE);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_checksum(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::CHECKSUM);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_urgent_at(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::URGENT);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  pub fn fill_checksum(
    &mut self,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = self.set_checksum(0);
      let checksum = {
        let data = self.buffer.as_ref();
        let pseudo_header = match checksum::pseudo_header(
          src_addr,
          dst_addr,
          InternetProtocol::TransmissionControlProtocol,
          {
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
            length
          },
        ) {
          Ok(value) => value,
          Err(crate::wire::Error) => {
            net_debug!("Mismatched IP address families");
            return Ok(());
          }
        };
        let Ok(combine) = checksum::combine(&[pseudo_header, {
          let Ok(explicit_value) = checksum::data(data);
          explicit_value
        }]);

        !combine
      };
      let Ok(set_checksum) = self.set_checksum(checksum);

      set_checksum
    };

    Ok(())
  }

  #[inline]
  pub fn options_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let data = self.buffer.as_mut();

    Ok({
      let Ok(part) = crate::slice_storage::region_mut(data, {
        let Ok(explicit_value) = field::options(header_len);
        explicit_value
      });
      part
    })
  }

  #[inline]
  pub fn payload_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(own_header_len) = self.header_len();
    let header_len = u32::from(own_header_len);
    let data = self.buffer.as_mut();

    crate::slice_storage::region_mut(data, header_len..)
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for TransmissionControlProtocolPacket<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

#[non_exhaustive]
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "SACK permission is an independent wire option that may be present with or without timestamps, segment size or window scaling."
  )
)]
pub struct TransmissionControlProtocolOptionSummary {
  pub max_segment_size: Option<u16>,
  pub window_scale: Option<u8>,
  pub sack_permitted: bool,
  pub sack_ranges: [Option<(u32, u32)>; 3],
  pub timestamp: Option<(u32, u32)>,
}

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
  fn parse_sack(data: &[u8]) -> Result<Self> {
    let (blocks, trailing) = data.as_chunks::<8>();

    match (blocks, trailing) {
      ([], _) | (_, [_, ..]) => return Err(Error),
      ([_, ..], []) => {}
    }

    let mut ranges = [None; 3];

    for (slot, block) in ranges.iter_mut().zip(blocks) {
      let [a, b, c, d, e, f, g, h] = *block;
      *slot = Some((
        u32::from_be_bytes([a, b, c, d]),
        u32::from_be_bytes([e, f, g, h]),
      ));
    }

    Ok(Self::SackRange(ranges))
  }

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
        length = u32::from(*checked_value_2);
        let Ok(end) = console_core_number_conversion::index(length);
        let data = buffer.get(2..end).ok_or(Error)?;

        match (kind, length) {
          (field::OPT_MSS, 4) => {
            option = TransmissionControlProtocolOption::MaxSegmentSize({
              let Ok(explicit_value) = NetworkEndian::read_u16(data);
              explicit_value
            })
          }
          (field::OPT_MSS, _) => return Err(Error),
          (field::OPT_WS, 3) => {
            option = TransmissionControlProtocolOption::WindowScale({
              let Ok(byte) = crate::slice_storage::byte(data, 0);
              byte
            })
          }
          (field::OPT_WS, _) => return Err(Error),
          (field::OPT_SACKPERM, 2) => option = TransmissionControlProtocolOption::SackPermitted,
          (field::OPT_SACKPERM, _) => return Err(Error),
          (field::OPT_SACKRNG, _) => {
            let sack = Self::parse_sack(data)?;
            option = sack;
          }
          (field::OPT_TSTAMP, 10) => {
            let Ok(tsval) = NetworkEndian::read_u32({
              let Ok(part) = crate::slice_storage::region(data, 0..4);
              part
            });
            let Ok(tsecr) = NetworkEndian::read_u32({
              let Ok(part) = crate::slice_storage::region(data, 4..8);
              part
            });
            option = TransmissionControlProtocolOption::TimeStamp { tsval, tsecr };
          }
          (_, _) => option = TransmissionControlProtocolOption::Unknown { kind, data },
        }
      }
    }

    Ok((
      {
        let Ok(part) = crate::slice_storage::region(buffer, length..);
        part
      },
      option,
    ))
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match *self {
      TransmissionControlProtocolOption::EndOfList => 1,
      TransmissionControlProtocolOption::NoOperation => 1,
      TransmissionControlProtocolOption::MaxSegmentSize(_) => 4,
      TransmissionControlProtocolOption::WindowScale(_) => 3,
      TransmissionControlProtocolOption::SackPermitted => 2,
      TransmissionControlProtocolOption::SackRange(s) => s
        .iter()
        .flatten()
        .fold(2_u32, |size, _range| size.wrapping_add(8)),
      TransmissionControlProtocolOption::TimeStamp { tsval: _, tsecr: _ } => 10,
      TransmissionControlProtocolOption::Unknown { data, .. } => {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
        length
      }
      .wrapping_add(2),
    })
  }

  fn emit_sack_ranges(
    buffer: &mut [u8],
    slice: [Option<(u32, u32)>; 3],
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let octet = field::OPT_SACKRNG;
      let Ok(()) = crate::slice_storage::put(buffer, 0, octet);
    };

    let Ok(payload) = crate::slice_storage::region_mut(buffer, 2..);

    for (block, &(start, end)) in payload.chunks_exact_mut(8).zip(slice.iter().flatten()) {
      let Ok(()) = NetworkEndian::write_u32(block, start);
      let Ok(upper) = crate::slice_storage::region_mut(block, 4..);
      let Ok(()) = NetworkEndian::write_u32(upper, end);
    }

    Ok(())
  }

  pub fn emit<'b>(
    &self,
    buffer: &'b mut [u8],
  ) -> core::result::Result<&'b mut [u8], console_core_never::Never> {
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

        {
          let octet = field::OPT_NOP;
          let Ok(()) = crate::slice_storage::put(buffer, 0, octet);
        };
      }
      TransmissionControlProtocolOption::MaxSegmentSize(_)
      | TransmissionControlProtocolOption::WindowScale(_)
      | TransmissionControlProtocolOption::SackPermitted
      | TransmissionControlProtocolOption::SackRange(_)
      | TransmissionControlProtocolOption::TimeStamp { .. }
      | TransmissionControlProtocolOption::Unknown { .. } => {
        let Ok(buffer_len) = self.buffer_len();
        length = buffer_len;

        {
          let Ok(octet) = console_core_number_conversion::wrapped::<_, u8>(length);
          let Ok(()) = crate::slice_storage::put(buffer, 1, octet);
        };

        match self {
          &TransmissionControlProtocolOption::EndOfList
          | &TransmissionControlProtocolOption::NoOperation => {}
          &TransmissionControlProtocolOption::MaxSegmentSize(value) => {
            {
              let octet = field::OPT_MSS;
              let Ok(()) = crate::slice_storage::put(buffer, 0, octet);
            };

            let Ok(write_u16) = NetworkEndian::write_u16(
              {
                let Ok(part) = crate::slice_storage::region_mut(buffer, 2..);
                part
              },
              value,
            );

            write_u16
          }
          &TransmissionControlProtocolOption::WindowScale(value) => {
            {
              let octet = field::OPT_WS;
              let Ok(()) = crate::slice_storage::put(buffer, 0, octet);
            };

            {
              let octet = value;
              let Ok(()) = crate::slice_storage::put(buffer, 2, octet);
            };
          }
          &TransmissionControlProtocolOption::SackPermitted => {
            {
              let octet = field::OPT_SACKPERM;
              let Ok(()) = crate::slice_storage::put(buffer, 0, octet);
            };
          }
          &TransmissionControlProtocolOption::SackRange(slice) => {
            let Ok(()) = Self::emit_sack_ranges(buffer, slice);
          }
          &TransmissionControlProtocolOption::TimeStamp { tsval, tsecr } => {
            {
              let octet = field::OPT_TSTAMP;
              let Ok(()) = crate::slice_storage::put(buffer, 0, octet);
            };

            let Ok(()) = NetworkEndian::write_u32(
              {
                let Ok(part) = crate::slice_storage::region_mut(buffer, 2..);
                part
              },
              tsval,
            );
            let Ok(()) = NetworkEndian::write_u32(
              {
                let Ok(part) = crate::slice_storage::region_mut(buffer, 6..);
                part
              },
              tsecr,
            );
          }
          &TransmissionControlProtocolOption::Unknown {
            kind,
            data: provided,
          } => {
            {
              let octet = kind;
              let Ok(()) = crate::slice_storage::put(buffer, 0, octet);
            };

            let Ok(part) = crate::slice_storage::region_mut(buffer, 2..);
            let Ok(()) = crate::slice_storage::copy(part, provided);
          }
        }
      }
    }

    crate::slice_storage::region_mut(buffer, length..)
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum TransmissionControlProtocolControl {
  None,
  Psh,
  Syn,
  Fin,
  Rst,
}

impl TransmissionControlProtocolControl {
  #[allow(
    clippy::len_without_is_empty,
    reason = "len counts sequence numbers consumed by a SYN or FIN flag, not elements in a collection"
  )]
  pub const fn len(self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self {
      TransmissionControlProtocolControl::Syn | TransmissionControlProtocolControl::Fin => 1,
      TransmissionControlProtocolControl::None
      | TransmissionControlProtocolControl::Psh
      | TransmissionControlProtocolControl::Rst => 0,
    })
  }

  pub const fn quash_psh(
    self,
  ) -> core::result::Result<TransmissionControlProtocolControl, console_core_never::Never> {
    Ok(match self {
      TransmissionControlProtocolControl::Psh => TransmissionControlProtocolControl::None,
      TransmissionControlProtocolControl::None
      | TransmissionControlProtocolControl::Syn
      | TransmissionControlProtocolControl::Fin
      | TransmissionControlProtocolControl::Rst => self,
    })
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "SACK permission is an independent wire option that may be present with or without timestamps, segment size or window scaling."
  )
)]
pub struct TransmissionControlProtocolRepresentation<'a> {
  pub src_port: u16,
  pub dst_port: u16,
  pub control: TransmissionControlProtocolControl,
  pub seq_number: TransmissionControlProtocolSeqNumber,
  pub ack_number: Option<TransmissionControlProtocolSeqNumber>,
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
  pub fn generate_reply(
    &self,
    generator: Option<TransmissionControlProtocolTimestampGenerator>,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    Self::generate_reply_with_tsval(generator, self.tsval)
  }

  pub fn generate_reply_with_tsval(
    generator: Option<TransmissionControlProtocolTimestampGenerator>,
    tsval: u32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    Ok(generator.map(|generate| Self {
      tsval: generate(),
      tsecr: tsval,
    }))
  }
}

impl<'a> TransmissionControlProtocolRepresentation<'a> {
  pub fn parse<T>(
    packet: &TransmissionControlProtocolPacket<&'a T>,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<TransmissionControlProtocolRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    use crate::explicit_answers::{ChecksumComputation, ChecksumValidity, Flag};

    packet.check_len()?;
    let Ok(src_port) = packet.src_port();
    let Ok(dst_port) = packet.dst_port();

    match (src_port, dst_port) {
      (0, _) | (_, 0) => return Err(Error),
      (1.., 1..) => {}
    }

    let Ok(rx) = checksum_caps.transmission_control_protocol.rx();

    match rx {
      ChecksumComputation::Computed => {
        let Ok(checksum) = packet.verify_checksum(src_addr, dst_addr);

        match checksum {
          ChecksumValidity::Valid => {}
          ChecksumValidity::Invalid => return Err(Error),
        }
      }
      ChecksumComputation::Skipped => {}
    }

    let Ok(syn) = packet.syn();
    let Ok(fin) = packet.fin();
    let Ok(rst) = packet.rst();
    let Ok(psh) = packet.psh();
    let control = match (syn, fin, rst, psh) {
      (Flag::Clear, Flag::Clear, Flag::Clear, Flag::Clear) => {
        TransmissionControlProtocolControl::None
      }
      (Flag::Clear, Flag::Clear, Flag::Clear, Flag::Set) => {
        TransmissionControlProtocolControl::Psh
      }
      (Flag::Set, Flag::Clear, Flag::Clear, _) => TransmissionControlProtocolControl::Syn,
      (Flag::Clear, Flag::Set, Flag::Clear, _) => TransmissionControlProtocolControl::Fin,
      (Flag::Clear, Flag::Clear, Flag::Set, _) => TransmissionControlProtocolControl::Rst,
      (Flag::Set, Flag::Set, _, _)
      | (Flag::Set, _, Flag::Set, _)
      | (_, Flag::Set, Flag::Set, _) => return Err(Error),
    };
    let Ok(ack) = packet.ack();
    let ack_number = match ack {
      crate::explicit_answers::Flag::Set => {
        let Ok(packet_ack_number) = packet.ack_number();

        Some(packet_ack_number)
      }
      crate::explicit_answers::Flag::Clear => None,
    };

    let summary = packet.options_summary()?;
    let max_seg_size = summary.max_segment_size;
    let window_scale = summary.window_scale.map(|scale| scale.min(14));
    let sack_permitted = summary.sack_permitted;
    let sack_ranges = summary.sack_ranges;
    let timestamp = summary
      .timestamp
      .map(|(tsval, tsecr)| TransmissionControlProtocolTimestampRepresentation { tsval, tsecr });
    let Ok(seq_number) = packet.seq_number();
    let Ok(window_len) = packet.window_len();
    let Ok(payload) = packet.payload();

    Ok(TransmissionControlProtocolRepresentation {
      src_port,
      dst_port,
      control,
      seq_number,
      ack_number,
      window_len,
      window_scale,
      max_seg_size,
      sack_permitted,
      sack_ranges,
      timestamp,
      payload,
    })
  }

  pub fn header_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    let mut length = field::URGENT.end;

    match self.max_seg_size.as_ref() {
      Some(_present) => length = length.wrapping_add(4),
      None => {}
    }

    match self.window_scale.as_ref() {
      Some(_present) => length = length.wrapping_add(3),
      None => {}
    }

    match crate::explicit_answers::Flag::from(self.sack_permitted) {
      crate::explicit_answers::Flag::Set => {
        length = u32::wrapping_add(length, 2);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    match self.timestamp.as_ref() {
      Some(_present) => {
        length = u32::wrapping_add(length, 10);
      }
      None => {}
    }

    let sack_range_len: u32 = self
      .sack_ranges
      .iter()
      .map(|o| match o.map(|_| 8) {
        Some(option_value) => option_value,
        None => 0,
      })
      .sum();

    {
      let match_value = {
        ::core::cmp::Ord::cmp(
          &::core::convert::identity(sack_range_len),
          &::core::convert::identity(0),
        )
      };

      match match_value {
        core::cmp::Ordering::Greater => {
          length = u32::wrapping_add(
            length,
            (::core::num::Wrapping(sack_range_len) + ::core::num::Wrapping(2)).0,
          );
        }
        core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
      }
    }

    match crate::explicit_answers::Flag::from(!length.is_multiple_of(4)) {
      crate::explicit_answers::Flag::Set => {
        {
          let (explicit_arithmetic_amount, explicit_arithmetic_place) = (
            (::core::num::Wrapping(4) - ::core::num::Wrapping(u32::wrapping_rem(length, 4))).0,
            &mut length,
          );
          *explicit_arithmetic_place =
            u32::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount)
        };
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(length)
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(header_len) = self.header_len();

    Ok(header_len.wrapping_add({
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(self.payload.len());
      length
    }))
  }

  pub fn emit<T>(
    &self,
    packet: &mut TransmissionControlProtocolPacket<&mut T>,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    checksum_caps: &ChecksumCapabilities,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    {
      let Ok(()) = packet.set_src_port(self.src_port);
      let Ok(()) = packet.set_dst_port(self.dst_port);
      let Ok(()) = packet.set_seq_number(self.seq_number);
      let Ok(()) = packet.set_ack_number(
        match (self.ack_number, TransmissionControlProtocolSeqNumber(0)) {
          (Some(option_value), _) => option_value,
          (None, alternate) => alternate,
        },
      );
      let Ok(()) = packet.set_window_len(self.window_len);
      let Ok(header_len) = self.header_len();
      let Ok(()) = packet.set_header_len({
        let Ok(converted_position) = console_core_number_conversion::wrapped::<_, u8>(header_len);
        converted_position
      });
      let Ok(()) = packet.clear_flags();

      match self.control {
        TransmissionControlProtocolControl::None => (),
        TransmissionControlProtocolControl::Psh => {
          let Ok(set_psh) = packet.set_psh(crate::explicit_answers::Flag::Set);

          set_psh
        }
        TransmissionControlProtocolControl::Syn => {
          let Ok(set_syn) = packet.set_syn(crate::explicit_answers::Flag::Set);

          set_syn
        }
        TransmissionControlProtocolControl::Fin => {
          let Ok(set_fin) = packet.set_fin(crate::explicit_answers::Flag::Set);

          set_fin
        }
        TransmissionControlProtocolControl::Rst => {
          let Ok(set_rst) = packet.set_rst(crate::explicit_answers::Flag::Set);

          set_rst
        }
      }

      let Ok(()) = packet.set_ack(crate::explicit_answers::Flag::from(
        self.ack_number.is_some(),
      ));

      {
        let Ok(mut options) = packet.options_mut();

        match self.max_seg_size {
          Some(value) => {
            let tmp = options;
            let Ok(emit) = TransmissionControlProtocolOption::MaxSegmentSize(value).emit(tmp);
            options = emit;
          }
          None => {}
        }

        match self.window_scale {
          Some(value) => {
            let tmp = options;
            let Ok(emit) = TransmissionControlProtocolOption::WindowScale(value).emit(tmp);
            options = emit;
          }
          None => {}
        }

        match crate::explicit_answers::Flag::from(self.sack_permitted) {
          crate::explicit_answers::Flag::Set => {
            let tmp = options;
            let Ok(emit) = TransmissionControlProtocolOption::SackPermitted.emit(tmp);
            options = emit;
          }
          crate::explicit_answers::Flag::Clear => match crate::explicit_answers::Flag::from(
            self
              .ack_number
              .is_some_and(|_| self.sack_ranges.iter().any(Option::is_some)),
          ) {
            crate::explicit_answers::Flag::Set => {
              let tmp = options;
              let Ok(emit) =
                TransmissionControlProtocolOption::SackRange(self.sack_ranges).emit(tmp);
              options = emit;
            }
            crate::explicit_answers::Flag::Clear => {}
          },
        }

        match self.timestamp {
          Some(timestamp) => {
            let tmp = options;
            let Ok(emit) = TransmissionControlProtocolOption::TimeStamp {
              tsval: timestamp.tsval,
              tsecr: timestamp.tsecr,
            }
            .emit(tmp);
            options = emit;
          }
          None => {}
        }

        match options {
          [_, ..] => {
            let Ok(_) = TransmissionControlProtocolOption::EndOfList.emit(options);
          }
          [] => {}
        }
      }

      let Ok(()) = packet.set_urgent_at(0);
      let Ok(payload_mut) = packet.payload_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(
            payload_mut,
            ..{
              let Ok(length) =
                console_core_number_conversion::fitted::<_, u32>(self.payload.len());
              length
            },
          );
          part
        },
        self.payload,
      );

      {
        let Ok(tx) = checksum_caps.transmission_control_protocol.tx();

        match tx {
          crate::explicit_answers::ChecksumComputation::Computed => {
            let Ok(fill_checksum) = packet.fill_checksum(src_addr, dst_addr);

            fill_checksum
          }
          crate::explicit_answers::ChecksumComputation::Skipped => {
            let Ok(()) = packet.set_checksum(0);
          }
        }
      }
    };

    Ok(())
  }

  pub fn segment_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(u32::wrapping_add(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(self.payload.len());
        length
      },
      {
        let Ok(explicit_value) = self.control.len();
        explicit_value
      },
    ))
  }

  pub fn is_empty(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Emptiness, console_core_never::Never> {
    Ok(crate::explicit_answers::Emptiness::from({
      match self.control {
        TransmissionControlProtocolControl::Syn
        | TransmissionControlProtocolControl::Fin
        | TransmissionControlProtocolControl::Rst => false,
        TransmissionControlProtocolControl::None | TransmissionControlProtocolControl::Psh => {
          self.payload.is_empty()
        }
      }
    }))
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for TransmissionControlProtocolPacket<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let Ok(src_port) = self.src_port();
    let Ok(dst_port) = self.dst_port();
    write!(f, "TCP src={} dst={}", src_port, dst_port)?;

    {
      let Ok(syn) = self.syn();

      match syn {
        crate::explicit_answers::Flag::Set => write!(f, " syn")?,
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let Ok(fin) = self.fin();

      match fin {
        crate::explicit_answers::Flag::Set => write!(f, " fin")?,
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let Ok(rst) = self.rst();

      match rst {
        crate::explicit_answers::Flag::Set => write!(f, " rst")?,
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let Ok(psh) = self.psh();

      match psh {
        crate::explicit_answers::Flag::Set => write!(f, " psh")?,
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let Ok(ece) = self.ece();

      match ece {
        crate::explicit_answers::Flag::Set => write!(f, " ece")?,
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let Ok(cwr) = self.cwr();

      match cwr {
        crate::explicit_answers::Flag::Set => write!(f, " cwr")?,
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let Ok(ns) = self.ns();

      match ns {
        crate::explicit_answers::Flag::Set => write!(f, " ns")?,
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(seq_number) = self.seq_number();
    write!(f, " seq={}", seq_number)?;

    {
      let Ok(ack) = self.ack();

      match ack {
        crate::explicit_answers::Flag::Set => {
          let Ok(ack_number) = self.ack_number();
          write!(f, " ack={}", ack_number)?;
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(window_len) = self.window_len();
    write!(f, " win={}", window_len)?;

    {
      let Ok(urg) = self.urg();

      match urg {
        crate::explicit_answers::Flag::Set => {
          let Ok(urgent_at) = self.urgent_at();
          write!(f, " urg={}", urgent_at)?;
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(payload) = self.payload();
    write!(f, " len={}", {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
      length
    })?;

    let Ok(mut options) = self.options();

    for _octet in options.iter() {
      match options {
        [] => break,
        [_, ..] => {}
      }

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

impl<'a> fmt::Display for TransmissionControlProtocolRepresentation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "TCP src={} dst={}", self.src_port, self.dst_port)?;

    match self.control {
      TransmissionControlProtocolControl::Syn => write!(f, " syn")?,
      TransmissionControlProtocolControl::Fin => write!(f, " fin")?,
      TransmissionControlProtocolControl::Rst => write!(f, " rst")?,
      TransmissionControlProtocolControl::Psh => write!(f, " psh")?,
      TransmissionControlProtocolControl::None => (),
    }

    write!(f, " seq={}", self.seq_number)?;

    match self.ack_number {
      Some(ack_number) => {
        write!(f, " ack={ack_number}")?;
      }
      None => {}
    }

    write!(f, " win={}", self.window_len)?;
    write!(f, " len={}", {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(self.payload.len());
      length
    })?;

    match self.max_seg_size {
      Some(max_seg_size) => {
        write!(f, " mss={max_seg_size}")?;
      }
      None => {}
    }

    Ok(())
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for TransmissionControlProtocolPacket<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    match TransmissionControlProtocolPacket::new_checked(buffer) {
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
    let Ok(packet) =
      TransmissionControlProtocolPacket::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(
        &PACKET_BYTES,
      ));
    let Ok(src_port) = packet.src_port();
    assert_eq!(src_port, 48896);
    let Ok(dst_port) = packet.dst_port();
    assert_eq!(dst_port, 80);
    let Ok(seq_number) = packet.seq_number();
    assert_eq!(seq_number, TransmissionControlProtocolSeqNumber(0x01234567));
    let Ok(ack_number) = packet.ack_number();
    assert_eq!(
      ack_number,
      TransmissionControlProtocolSeqNumber(u32::cast_signed(0x89abcdefu32))
    );
    let Ok(header_len) = packet.header_len();
    assert_eq!(header_len, 24);
    let Ok(fin) = packet.fin();
    assert!(matches!(fin, crate::explicit_answers::Flag::Set));
    let Ok(syn) = packet.syn();
    assert!(!matches!(syn, crate::explicit_answers::Flag::Set));
    let Ok(rst) = packet.rst();
    assert!(matches!(rst, crate::explicit_answers::Flag::Set));
    let Ok(psh) = packet.psh();
    assert!(!matches!(psh, crate::explicit_answers::Flag::Set));
    let Ok(ack) = packet.ack();
    assert!(matches!(ack, crate::explicit_answers::Flag::Set));
    let Ok(urg) = packet.urg();
    assert!(matches!(urg, crate::explicit_answers::Flag::Set));
    let Ok(window_len) = packet.window_len();
    assert_eq!(window_len, 0x0123);
    let Ok(urgent_at) = packet.urgent_at();
    assert_eq!(urgent_at, 0x0201);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x01b6);
    let Ok(options) = packet.options();
    assert_eq!(
      options,
      ::core::convert::AsRef::<[_]>::as_ref(&OPTION_BYTES)
    );
    let Ok(payload) = packet.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES)
    );
    let Ok(verify_checksum) = packet.verify_checksum(
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
    );
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
  }

  #[test]
  fn test_construct() {
    let mut bytes = vec![0xa5; PACKET_BYTES.len()];
    let Ok(mut packet) = TransmissionControlProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_src_port(48896);
    let Ok(()) = packet.set_dst_port(80);
    let Ok(()) = packet.set_seq_number(TransmissionControlProtocolSeqNumber(0x01234567));
    let Ok(()) = packet.set_ack_number(TransmissionControlProtocolSeqNumber(u32::cast_signed(
      0x89abcdefu32,
    )));
    let Ok(()) = packet.set_header_len(24);
    let Ok(()) = packet.clear_flags();
    let Ok(()) = packet.set_fin(crate::explicit_answers::Flag::Set);
    let Ok(()) = packet.set_syn(crate::explicit_answers::Flag::Clear);
    let Ok(()) = packet.set_rst(crate::explicit_answers::Flag::Set);
    let Ok(()) = packet.set_psh(crate::explicit_answers::Flag::Clear);
    let Ok(()) = packet.set_ack(crate::explicit_answers::Flag::Set);
    let Ok(()) = packet.set_urg(crate::explicit_answers::Flag::Set);
    let Ok(()) = packet.set_window_len(0x0123);
    let Ok(()) = packet.set_urgent_at(0x0201);
    let Ok(()) = packet.set_checksum(0xEEEE);
    let Ok(options_mut) = packet.options_mut();
    let Ok(()) = crate::slice_storage::copy(
      options_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&OPTION_BYTES),
    );
    let Ok(payload_mut) = packet.payload_mut();
    let Ok(()) = crate::slice_storage::copy(
      payload_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES),
    );
    let Ok(()) = packet.fill_checksum(
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }

  #[test]
  fn test_truncated() {
    let Ok(packet) = TransmissionControlProtocolPacket::new_unchecked({
      let Ok(part) = crate::slice_storage::region(&PACKET_BYTES, ..23);
      part
    });
    assert_eq!(packet.check_len(), Err(Error));
  }

  #[test]
  fn test_impossible_len() {
    let mut bytes = vec![0; 20];
    let Ok(mut packet) = TransmissionControlProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_header_len(10);
    assert_eq!(packet.check_len(), Err(Error));
  }

  static SYN_PACKET_BYTES: [u8; 24] = [
    0xbf, 0x00, 0x00, 0x50, 0x01, 0x23, 0x45, 0x67, 0x00, 0x00, 0x00, 0x00, 0x50, 0x02, 0x01,
    0x23, 0x7a, 0x8d, 0x00, 0x00, 0xaa, 0x00, 0x00, 0xff,
  ];
  fn packet_repr() -> core::result::Result<
    TransmissionControlProtocolRepresentation<'static>,
    console_core_never::Never,
  > {
    Ok(TransmissionControlProtocolRepresentation {
      src_port: 48896,
      dst_port: 80,
      seq_number: TransmissionControlProtocolSeqNumber(0x01234567),
      ack_number: None,
      window_len: 0x0123,
      window_scale: None,
      control: TransmissionControlProtocolControl::Syn,
      max_seg_size: None,
      sack_permitted: false,
      sack_ranges: [None, None, None],
      timestamp: None,
      payload: &PAYLOAD_BYTES,
    })
  }

  #[test]
  fn test_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) =
      TransmissionControlProtocolPacket::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(
        &SYN_PACKET_BYTES,
      ));
    let repr = TransmissionControlProtocolRepresentation::parse(
      &packet,
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
      &ChecksumCapabilities::default(),
    )?;
    assert_eq!(repr, {
      let Ok(explicit_value) = packet_repr();
      explicit_value
    });
    Ok(())
  }

  #[test]
  fn test_emit() {
    let Ok(repr) = packet_repr();

    let mut bytes = vec![
      0xa5;
      {
        let Ok(native) = console_core_number_conversion::index({
          let Ok(explicit_value) = repr.buffer_len();
          explicit_value
        });
        native
      }
      .min(65535)
    ];

    let Ok(mut packet) = TransmissionControlProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(
      &mut packet,
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
      &ChecksumCapabilities::default(),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&SYN_PACKET_BYTES)
    );
  }

  #[test]
  fn test_header_len_multiple_of_4() {
    let Ok(mut repr) = packet_repr();
    repr.window_scale = Some(0);
    let Ok(header_len) = repr.header_len();
    assert_eq!(header_len.wrapping_rem(4), 0);
  }

  #[cfg_attr(
    dylint_lib = "explicit080_macro_budget",
    allow(
      explicit080_macro_budget,
      reason = "Each wire fixture checks parsing and exact re-encoding with the same borrowed option and byte literals."
    )
  )]
  macro_rules! assert_option_parses {
    ($opt:expr, $data:expr) => {{
      assert_eq!(
        TransmissionControlProtocolOption::parse($data),
        Ok((&[][..], $opt))
      );
      let Ok(buffer_len) = $opt.buffer_len();
      let mut storage = [0; 40];
      let Ok(buffer) = crate::slice_storage::region_mut(&mut storage, ..buffer_len);
      let Ok(emitted) = $opt.emit(buffer);
      assert_eq!(emitted, &mut [0_u8; 0]);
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
        data: &[1, 2, 3]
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
  fn test_tcp_options_summary() -> ::core::result::Result<(), crate::wire::Error> {
    let mut bytes = vec![0; 32];
    let Ok(mut packet) = TransmissionControlProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_header_len(32);

    let options_bytes: [u8; 12] = [
      0x02, 0x04, 0x05, 0xb4, 0x03, 0x03, 0x07, 0x04, 0x02, 0x01, 0x00, 0x00,
    ];
    let Ok(options_mut) = packet.options_mut();
    let Ok(()) = crate::slice_storage::copy(
      {
        let Ok(part) = crate::slice_storage::region_mut(options_mut, ..12);
        part
      },
      &options_bytes,
    );

    let summary = packet.options_summary()?;
    assert_eq!(summary.max_segment_size, Some(1460));
    assert_eq!(summary.window_scale, Some(7));
    assert!(summary.sack_permitted);
    assert_eq!(summary.sack_ranges, [None, None, None]);
    Ok(())
  }
}
