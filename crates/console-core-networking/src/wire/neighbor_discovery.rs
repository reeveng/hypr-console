use crate::network_byte_order::NetworkEndian;
use console_core_arithmetic::WithinLimitsAdd;

use super::{Error, Result};
use crate::time::Duration;
use crate::wire::InternetProtocolVersion6Address;
use crate::wire::RawHardwareAddress;
use crate::wire::internet_control_message_protocol_version_6::{
  InternetControlMessageProtocolVersion6Message, InternetControlMessageProtocolVersion6Packet,
  field,
};
use crate::wire::{NeighborDiscoveryOption, NeighborDiscoveryOptionRepresentation};
use crate::wire::{NeighborDiscoveryPrefixInformation, NeighborDiscoveryRedirectedHeader};

wire_flags! {

    pub struct NeighborDiscoveryRouterFlags {
        const MANAGED = 0b10000000;
        const OTHER   = 0b01000000;
    }
}

wire_flags! {

    pub struct NeighborDiscoveryNeighborFlags {
        const ROUTER    = 0b10000000;
        const SOLICITED = 0b01000000;
        const OVERRIDE  = 0b00100000;
    }
}

impl<T: AsRef<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn current_hop_limit(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::CUR_HOP_LIMIT)
  }

  #[inline]
  pub fn router_flags(
    &self,
  ) -> core::result::Result<NeighborDiscoveryRouterFlags, console_core_never::Never> {
    let data = self.buffer.as_ref();

    let Ok(flags) = NeighborDiscoveryRouterFlags::from_bits_truncate({
      let Ok(byte) = crate::slice_storage::byte(data, field::ROUTER_FLAGS);
      byte
    });

    Ok(flags)
  }

  #[inline]
  pub fn router_lifetime(&self) -> core::result::Result<Duration, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(duration) = Duration::from_secs(u64::from({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::ROUTER_LT);
        part
      });
      explicit_value
    }));

    Ok(duration)
  }

  #[inline]
  pub fn reachable_time(&self) -> core::result::Result<Duration, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(duration) = Duration::from_millis(u64::from({
      let Ok(explicit_value) = NetworkEndian::read_u32({
        let Ok(part) = crate::slice_storage::region(data, field::REACHABLE_TM);
        part
      });
      explicit_value
    }));

    Ok(duration)
  }

  #[inline]
  pub fn retrans_time(&self) -> core::result::Result<Duration, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(duration) = Duration::from_millis(u64::from({
      let Ok(explicit_value) = NetworkEndian::read_u32({
        let Ok(part) = crate::slice_storage::region(data, field::RETRANS_TM);
        part
      });
      explicit_value
    }));

    Ok(duration)
  }
}

impl<T: AsRef<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn target_addr(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::TARGET_ADDR);
        part
      });
      bytes
    }))
  }
}

impl<T: AsRef<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn neighbor_flags(
    &self,
  ) -> core::result::Result<NeighborDiscoveryNeighborFlags, console_core_never::Never> {
    let data = self.buffer.as_ref();

    let Ok(flags) = NeighborDiscoveryNeighborFlags::from_bits_truncate({
      let Ok(byte) = crate::slice_storage::byte(data, field::NEIGH_FLAGS);
      byte
    });

    Ok(flags)
  }
}

impl<T: AsRef<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn dest_addr(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::DEST_ADDR);
        part
      });
      bytes
    }))
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn set_current_hop_limit(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::CUR_HOP_LIMIT, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_router_flags(
    &mut self,
    flags: NeighborDiscoveryRouterFlags,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(bits) = flags.bits();

      {
        let octet = bits;
        let Ok(()) = crate::slice_storage::put(self.buffer.as_mut(), field::ROUTER_FLAGS, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_router_lifetime(
    &mut self,
    value: Duration,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(secs) = value.secs();
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::ROUTER_LT);
          part
        },
        match console_core_number_conversion::wrapped::<_, u16>(secs) {
          Ok(converted_position) => converted_position,
        },
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_reachable_time(
    &mut self,
    value: Duration,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(total_millis) = value.total_millis();
      let Ok(()) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::REACHABLE_TM);
          part
        },
        match console_core_number_conversion::wrapped::<_, u32>(total_millis) {
          Ok(converted_position) => converted_position,
        },
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_retrans_time(
    &mut self,
    value: Duration,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(total_millis) = value.total_millis();
      let Ok(()) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::RETRANS_TM);
          part
        },
        match console_core_number_conversion::wrapped::<_, u32>(total_millis) {
          Ok(converted_position) => converted_position,
        },
      );
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn set_target_addr(
    &mut self,
    value: InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::TARGET_ADDR);
          part
        },
        &value.octets(),
      );
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn set_neighbor_flags(
    &mut self,
    flags: NeighborDiscoveryNeighborFlags,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(bits) = flags.bits();

      {
        let octet = bits;
        let Ok(()) = crate::slice_storage::put(self.buffer.as_mut(), field::NEIGH_FLAGS, octet);
      };
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn set_dest_addr(
    &mut self,
    value: InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::DEST_ADDR);
          part
        },
        &value.octets(),
      );
    };

    Ok(())
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum NeighborDiscoveryRepresentation<'a> {
  RouterSolicit {
    lladdr: Option<RawHardwareAddress>,
  },
  RouterAdvert {
    hop_limit: u8,
    flags: NeighborDiscoveryRouterFlags,
    router_lifetime: Duration,
    reachable_time: Duration,
    retrans_time: Duration,
    lladdr: Option<RawHardwareAddress>,
    mtu: Option<u32>,
    prefix_info: Option<NeighborDiscoveryPrefixInformation>,
  },
  NeighborSolicit {
    target_addr: InternetProtocolVersion6Address,
    lladdr: Option<RawHardwareAddress>,
  },
  NeighborAdvert {
    flags: NeighborDiscoveryNeighborFlags,
    target_addr: InternetProtocolVersion6Address,
    lladdr: Option<RawHardwareAddress>,
  },
  Redirect {
    target_addr: InternetProtocolVersion6Address,
    dest_addr: InternetProtocolVersion6Address,
    lladdr: Option<RawHardwareAddress>,
    redirected_hdr: Option<NeighborDiscoveryRedirectedHeader<'a>>,
  },
}

impl<'a> NeighborDiscoveryRepresentation<'a> {
  pub fn parse<T>(
    packet: &InternetControlMessageProtocolVersion6Packet<&'a T>,
  ) -> Result<NeighborDiscoveryRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    let (mut src_ll_addr, mut mtu, mut prefix_info, mut target_ll_addr, mut redirected_hdr) =
      (None, None, None, None, None);

    let mut offset = 0;
    let Ok(payload) = packet.payload();
    let Ok(total) = console_core_number_conversion::fitted::<_, u32>(payload.len());

    for _unit in payload.chunks(8) {
      match total.cmp(&offset) {
        core::cmp::Ordering::Greater => {}
        core::cmp::Ordering::Equal | core::cmp::Ordering::Less => break,
      }

      let pkt = NeighborDiscoveryOption::new_checked({
        let Ok(part) = crate::slice_storage::region(payload, offset..);
        part
      })?;

      match NeighborDiscoveryOptionRepresentation::parse(&pkt) {
        Ok(opt) => match opt {
          NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(addr) => {
            src_ll_addr = Some(addr)
          }
          NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(addr) => {
            target_ll_addr = Some(addr)
          }
          NeighborDiscoveryOptionRepresentation::PrefixInformation(prefix) => {
            prefix_info = Some(prefix)
          }
          NeighborDiscoveryOptionRepresentation::RedirectedHeader(redirect) => {
            redirected_hdr = Some(redirect)
          }
          NeighborDiscoveryOptionRepresentation::Mtu(m) => mtu = Some(m),
          NeighborDiscoveryOptionRepresentation::Unknown { .. } => {}
        },
        Err(error) => net_debug!("Ignoring invalid neighbor option {:?}", error),
      }

      let Ok(data_len) = pkt.data_len();
      let len = u32::wrapping_mul(u32::from(data_len), 8);

      match len {
        0 => {
          return Err(Error);
        }
        _ => {}
      }

      offset = u32::wrapping_add(offset, len);
    }

    let Ok(msg_type) = packet.msg_type();

    match msg_type {
      InternetControlMessageProtocolVersion6Message::RouterSolicit => {
        Ok(NeighborDiscoveryRepresentation::RouterSolicit {
          lladdr: src_ll_addr,
        })
      }
      InternetControlMessageProtocolVersion6Message::RouterAdvert => {
        let Ok(hop_limit) = packet.current_hop_limit();
        let Ok(flags) = packet.router_flags();
        let Ok(router_lifetime) = packet.router_lifetime();
        let Ok(reachable_time) = packet.reachable_time();
        let Ok(retrans_time) = packet.retrans_time();

        Ok(NeighborDiscoveryRepresentation::RouterAdvert {
          hop_limit,
          flags,
          router_lifetime,
          reachable_time,
          retrans_time,
          lladdr: src_ll_addr,
          mtu,
          prefix_info,
        })
      }
      InternetControlMessageProtocolVersion6Message::NeighborSolicit => {
        let Ok(target_addr) = packet.target_addr();

        Ok(NeighborDiscoveryRepresentation::NeighborSolicit {
          target_addr,
          lladdr: src_ll_addr,
        })
      }
      InternetControlMessageProtocolVersion6Message::NeighborAdvert => {
        let Ok(flags) = packet.neighbor_flags();
        let Ok(target_addr) = packet.target_addr();

        Ok(NeighborDiscoveryRepresentation::NeighborAdvert {
          flags,
          target_addr,
          lladdr: target_ll_addr,
        })
      }
      InternetControlMessageProtocolVersion6Message::Redirect => {
        let Ok(target_addr) = packet.target_addr();
        let Ok(dest_addr) = packet.dest_addr();

        Ok(NeighborDiscoveryRepresentation::Redirect {
          target_addr,
          dest_addr,

          lladdr: target_ll_addr,
          redirected_hdr,
        })
      }
      InternetControlMessageProtocolVersion6Message::DstUnreachable
      | InternetControlMessageProtocolVersion6Message::PktTooBig
      | InternetControlMessageProtocolVersion6Message::TimeExceeded
      | InternetControlMessageProtocolVersion6Message::ParamProblem
      | InternetControlMessageProtocolVersion6Message::EchoRequest
      | InternetControlMessageProtocolVersion6Message::EchoReply
      | InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery
      | InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport
      | InternetControlMessageProtocolVersion6Message::RplControl
      | InternetControlMessageProtocolVersion6Message::Unknown(_) => Err(Error),
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self {
      &NeighborDiscoveryRepresentation::RouterSolicit { lladdr } => {
        let Ok(selected_lladdr) = Self::buffer_len_lladdr(lladdr);
        selected_lladdr
      }
      &NeighborDiscoveryRepresentation::RouterAdvert {
        lladdr,
        mtu,
        prefix_info,
        ..
      } => {
        let Ok(mut offset) = Self::buffer_len_for_router_advert(lladdr, mtu);

        let Ok(()) = Self::buffer_len_on_router_advert(prefix_info, &mut offset);

        u32::wrapping_add(field::RETRANS_TM.end, offset)
      }
      &NeighborDiscoveryRepresentation::NeighborSolicit { lladdr, .. }
      | &NeighborDiscoveryRepresentation::NeighborAdvert { lladdr, .. } => {
        let Ok(offset) = Self::buffer_len_offset(lladdr);

        offset
      }
      &NeighborDiscoveryRepresentation::Redirect {
        lladdr,
        redirected_hdr,
        ..
      } => {
        let Ok(offset) = Self::buffer_len_for_redirect(lladdr, redirected_hdr);

        offset
      }
    })
  }

  fn buffer_len_lladdr(
    lladdr: Option<RawHardwareAddress>,
  ) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match lladdr {
      Some(addr) => u32::wrapping_add(field::UNUSED.end, {
        let Ok(buffer_len) =
          NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(addr).buffer_len();

        buffer_len
      }),
      None => field::UNUSED.end,
    })
  }

  fn buffer_len_for_router_advert(
    lladdr: Option<RawHardwareAddress>,
    mtu: Option<u32>,
  ) -> core::result::Result<u32, console_core_never::Never> {
    let mut offset = 0;

    match lladdr {
      Some(lladdr_2) => {
        let Ok(length) =
          NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_2).buffer_len();
        offset = u32::within_limits_add(offset, length);
      }
      None => {}
    }

    match mtu {
      Some(mtu_2) => {
        let Ok(length) = NeighborDiscoveryOptionRepresentation::Mtu(mtu_2).buffer_len();
        offset = u32::within_limits_add(offset, length);
      }
      None => {}
    }

    Ok(offset)
  }

  fn buffer_len_on_router_advert(
    prefix_info: Option<NeighborDiscoveryPrefixInformation>,
    offset: &mut u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match prefix_info {
      Some(prefix_info_2) => {
        let Ok(length) =
          NeighborDiscoveryOptionRepresentation::PrefixInformation(prefix_info_2).buffer_len();
        *offset = u32::wrapping_add(*offset, length);
      }
      None => {}
    }

    Ok(())
  }

  fn buffer_len_offset(
    lladdr: Option<RawHardwareAddress>,
  ) -> core::result::Result<u32, console_core_never::Never> {
    let mut offset = field::TARGET_ADDR.end;

    match lladdr {
      Some(lladdr_3) => {
        let Ok(length) =
          NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(lladdr_3).buffer_len();
        offset = u32::within_limits_add(offset, length);
      }
      None => {}
    }

    Ok(offset)
  }

  fn buffer_len_for_redirect(
    lladdr: Option<RawHardwareAddress>,
    redirected_hdr: Option<NeighborDiscoveryRedirectedHeader<'_>>,
  ) -> core::result::Result<u32, console_core_never::Never> {
    let mut offset = field::DEST_ADDR.end;

    match lladdr {
      Some(lladdr_4) => {
        let Ok(length) =
          NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_4).buffer_len();
        offset = u32::within_limits_add(offset, length);
      }
      None => {}
    }

    match redirected_hdr {
      Some(NeighborDiscoveryRedirectedHeader { header, data }) => {
        let Ok(length) = NeighborDiscoveryOptionRepresentation::RedirectedHeader(
          NeighborDiscoveryRedirectedHeader { header, data },
        )
        .buffer_len();
        offset = u32::wrapping_add(offset, length);
      }
      None => {}
    }

    Ok(offset)
  }

  pub fn emit<T>(
    &self,
    packet: &mut InternetControlMessageProtocolVersion6Packet<&mut T>,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match *self {
      NeighborDiscoveryRepresentation::RouterSolicit { lladdr } => {
        let Ok(()) =
          packet.set_msg_type(InternetControlMessageProtocolVersion6Message::RouterSolicit);
        let Ok(()) = packet.set_msg_code(0);
        let Ok(()) = packet.clear_reserved();

        let Ok(()) = Self::emit_link_layer_address(
          packet,
          lladdr.map(NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr),
        );
      }

      NeighborDiscoveryRepresentation::RouterAdvert {
        hop_limit,
        flags,
        router_lifetime,
        reachable_time,
        retrans_time,
        lladdr,
        mtu,
        prefix_info,
      } => {
        let Ok(()) =
          packet.set_msg_type(InternetControlMessageProtocolVersion6Message::RouterAdvert);
        let Ok(()) = packet.set_msg_code(0);
        let Ok(()) = packet.set_current_hop_limit(hop_limit);
        let Ok(()) = packet.set_router_flags(flags);
        let Ok(()) = packet.set_router_lifetime(router_lifetime);
        let Ok(()) = packet.set_reachable_time(reachable_time);
        let Ok(()) = packet.set_retrans_time(retrans_time);
        let Ok(offset) = Self::emit_router_advert(packet, lladdr, mtu);

        let Ok(()) = Self::emit_on_router_advert(packet, prefix_info, offset);
      }

      NeighborDiscoveryRepresentation::NeighborSolicit {
        target_addr,
        lladdr,
      } => {
        let Ok(()) =
          packet.set_msg_type(InternetControlMessageProtocolVersion6Message::NeighborSolicit);
        let Ok(()) = packet.set_msg_code(0);
        let Ok(()) = packet.clear_reserved();
        let Ok(()) = packet.set_target_addr(target_addr);

        let Ok(()) = Self::emit_link_layer_address(
          packet,
          lladdr.map(NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr),
        );
      }

      NeighborDiscoveryRepresentation::NeighborAdvert {
        flags,
        target_addr,
        lladdr,
      } => {
        let Ok(()) =
          packet.set_msg_type(InternetControlMessageProtocolVersion6Message::NeighborAdvert);
        let Ok(()) = packet.set_msg_code(0);
        let Ok(()) = packet.clear_reserved();
        let Ok(()) = packet.set_neighbor_flags(flags);
        let Ok(()) = packet.set_target_addr(target_addr);

        let Ok(()) = Self::emit_link_layer_address(
          packet,
          lladdr.map(NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr),
        );
      }

      NeighborDiscoveryRepresentation::Redirect {
        target_addr,
        dest_addr,
        lladdr,
        redirected_hdr,
      } => {
        let Ok(()) = packet.set_msg_type(InternetControlMessageProtocolVersion6Message::Redirect);
        let Ok(()) = packet.set_msg_code(0);
        let Ok(()) = packet.clear_reserved();
        let Ok(()) = packet.set_target_addr(target_addr);
        let Ok(()) = packet.set_dest_addr(dest_addr);
        let Ok(()) = Self::emit_redirect(packet, lladdr, redirected_hdr);
      }
    }

    Ok(())
  }

  fn emit_on_router_advert<T>(
    packet: &mut InternetControlMessageProtocolVersion6Packet<&mut T>,
    prefix_info: Option<NeighborDiscoveryPrefixInformation>,
    offset: u32,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match prefix_info {
      Some(prefix_info_2) => {
        let Ok(payload_mut) = packet.payload_mut();
        let Ok(part) = crate::slice_storage::region_mut(payload_mut, offset..);
        let Ok(mut opt_pkt) = NeighborDiscoveryOption::new_unchecked(part);
        let Ok(emit) = NeighborDiscoveryOptionRepresentation::PrefixInformation(prefix_info_2)
          .emit(&mut opt_pkt);

        emit
      }
      None => {}
    }

    Ok(())
  }

  fn emit_link_layer_address<T>(
    packet: &mut InternetControlMessageProtocolVersion6Packet<&mut T>,
    address: Option<NeighborDiscoveryOptionRepresentation<'_>>,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match address {
      Some(option) => {
        let Ok(payload) = packet.payload_mut();
        let Ok(mut option_packet) = NeighborDiscoveryOption::new_unchecked(payload);
        let Ok(()) = option.emit(&mut option_packet);
      }
      None => {}
    }

    Ok(())
  }

  fn emit_router_advert<T>(
    packet: &mut InternetControlMessageProtocolVersion6Packet<&mut T>,
    lladdr: Option<RawHardwareAddress>,
    mtu: Option<u32>,
  ) -> core::result::Result<u32, console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    let mut offset = 0;

    match lladdr {
      Some(lladdr_3) => {
        let Ok(payload_mut) = packet.payload_mut();
        let Ok(mut opt_pkt) = NeighborDiscoveryOption::new_unchecked(payload_mut);
        let opt = NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(lladdr_3);
        let Ok(()) = opt.emit(&mut opt_pkt);

        let Ok(buffer_len) = opt.buffer_len();

        offset = u32::wrapping_add(offset, buffer_len);
      }
      None => {}
    }

    match mtu {
      Some(mtu_2) => {
        let Ok(payload_mut) = packet.payload_mut();
        let Ok(part) = crate::slice_storage::region_mut(payload_mut, offset..);
        let Ok(mut opt_pkt) = NeighborDiscoveryOption::new_unchecked(part);
        let Ok(()) = NeighborDiscoveryOptionRepresentation::Mtu(mtu_2).emit(&mut opt_pkt);

        let Ok(buffer_len) = NeighborDiscoveryOptionRepresentation::Mtu(mtu_2).buffer_len();

        offset = u32::wrapping_add(offset, buffer_len);
      }
      None => {}
    }

    Ok(offset)
  }

  fn emit_redirect<T>(
    packet: &mut InternetControlMessageProtocolVersion6Packet<&mut T>,
    lladdr: Option<RawHardwareAddress>,
    redirected_hdr: Option<NeighborDiscoveryRedirectedHeader<'_>>,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    let offset = match lladdr {
      Some(lladdr_6) => {
        let Ok(payload_mut) = packet.payload_mut();
        let Ok(mut opt_pkt) = NeighborDiscoveryOption::new_unchecked(payload_mut);
        let Ok(()) =
          NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_6).emit(&mut opt_pkt);
        NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_6).buffer_len()?
      }
      None => 0,
    };

    match redirected_hdr {
      Some(redirected_hdr_2) => {
        let Ok(payload_mut) = packet.payload_mut();
        let Ok(part) = crate::slice_storage::region_mut(payload_mut, offset..);
        let Ok(mut opt_pkt) = NeighborDiscoveryOption::new_unchecked(part);
        let Ok(()) = NeighborDiscoveryOptionRepresentation::RedirectedHeader(redirected_hdr_2)
          .emit(&mut opt_pkt);
      }
      None => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::device::ChecksumCapabilities;
  use crate::wire::EthernetAddress;
  use crate::wire::InternetControlMessageProtocolVersion6Representation;

  const MOCK_IP_ADDR_1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
  const MOCK_IP_ADDR_2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);

  static ROUTER_ADVERT_BYTES: [u8; 24] = [
    0x86, 0x00, 0xa9, 0xde, 0x40, 0x80, 0x03, 0x84, 0x00, 0x00, 0x03, 0x84, 0x00, 0x00, 0x03,
    0x84, 0x01, 0x01, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56,
  ];
  static SOURCE_LINK_LAYER_OPT: [u8; 8] = [0x01, 0x01, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56];

  fn create_repr<'a>() -> core::result::Result<
    InternetControlMessageProtocolVersion6Representation<'a>,
    console_core_never::Never,
  > {
    let Ok(router_lifetime) = Duration::from_secs(900);
    let Ok(reachable_time) = Duration::from_millis(900);
    let Ok(retrans_time) = Duration::from_millis(900);

    Ok(
      InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
        NeighborDiscoveryRepresentation::RouterAdvert {
          hop_limit: 64,
          flags: NeighborDiscoveryRouterFlags::MANAGED,
          router_lifetime,
          reachable_time,
          retrans_time,
          lladdr: Some(<crate::wire::RawHardwareAddress as ::core::convert::From<
            crate::wire::ethernet::EthernetAddress,
          >>::from(EthernetAddress([
            0x52, 0x54, 0x00, 0x12, 0x34, 0x56,
          ]))),
          mtu: None,
          prefix_info: None,
        },
      ),
    )
  }

  #[test]
  fn test_router_advert_deconstruct() {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&ROUTER_ADVERT_BYTES),
    );
    let Ok(msg_type) = packet.msg_type();
    assert_eq!(
      msg_type,
      InternetControlMessageProtocolVersion6Message::RouterAdvert
    );
    let Ok(msg_code) = packet.msg_code();
    assert_eq!(msg_code, 0);
    let Ok(current_hop_limit) = packet.current_hop_limit();
    assert_eq!(current_hop_limit, 64);
    let Ok(router_flags) = packet.router_flags();
    assert_eq!(router_flags, NeighborDiscoveryRouterFlags::MANAGED);
    let Ok(router_lifetime) = packet.router_lifetime();
    let Ok(duration) = Duration::from_secs(900);
    assert_eq!(router_lifetime, duration);
    let Ok(reachable_time) = packet.reachable_time();
    assert_eq!(reachable_time, {
      let Ok(explicit_value) = Duration::from_millis(900);
      explicit_value
    });
    let Ok(retrans_time) = packet.retrans_time();
    assert_eq!(retrans_time, {
      let Ok(explicit_value) = Duration::from_millis(900);
      explicit_value
    });
    let Ok(payload) = packet.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&SOURCE_LINK_LAYER_OPT)
    );
  }

  #[test]
  fn test_router_advert_construct() {
    let mut bytes = vec![0x0; 24];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_msg_type(InternetControlMessageProtocolVersion6Message::RouterAdvert);
    let Ok(()) = packet.set_msg_code(0);
    let Ok(()) = packet.set_current_hop_limit(64);
    let Ok(()) = packet.set_router_flags(NeighborDiscoveryRouterFlags::MANAGED);
    let Ok(duration) = Duration::from_secs(900);
    let Ok(()) = packet.set_router_lifetime(duration);
    let Ok(()) = packet.set_reachable_time({
      let Ok(explicit_value) = Duration::from_millis(900);
      explicit_value
    });
    let Ok(()) = packet.set_retrans_time({
      let Ok(explicit_value) = Duration::from_millis(900);
      explicit_value
    });
    let Ok(payload_mut) = packet.payload_mut();

    {
      let Ok(()) = crate::slice_storage::copy(
        payload_mut,
        ::core::convert::AsRef::<[_]>::as_ref(&SOURCE_LINK_LAYER_OPT),
      );
    };

    let Ok(()) = packet.fill_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&ROUTER_ADVERT_BYTES)
    );
  }

  #[test]
  fn test_router_advert_repr_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&ROUTER_ADVERT_BYTES),
    );
    let actual = InternetControlMessageProtocolVersion6Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &packet,
      &ChecksumCapabilities::default(),
    )?;
    let Ok(expected) = create_repr();
    assert_eq!(actual, expected);
    Ok(())
  }

  #[test]
  fn test_router_advert_repr_emit() {
    let mut bytes = [0x2a; 24];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = {
      let Ok(explicit_value) = create_repr();
      explicit_value
    }
    .emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&ROUTER_ADVERT_BYTES)
    );
  }

  #[test]
  fn test_redirect_lladdr_roundtrip() -> ::core::result::Result<(), crate::wire::Error> {
    let lladdr = <crate::wire::RawHardwareAddress as ::core::convert::From<
      crate::wire::ethernet::EthernetAddress,
    >>::from(EthernetAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]));
    let repr = InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
      NeighborDiscoveryRepresentation::Redirect {
        target_addr: MOCK_IP_ADDR_1,
        dest_addr: MOCK_IP_ADDR_2,
        lladdr: Some(lladdr),
        redirected_hdr: None,
      },
    );

    let mut bytes = vec![
      0u8;
      {
        let Ok(native) = console_core_number_conversion::index({
          let Ok(explicit_value) = repr.buffer_len();
          explicit_value
        });
        native
      }
      .min(65535)
    ];

    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsMut::<[_]>::as_mut(&mut bytes),
    );
    let Ok(()) = repr.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );

    let Ok(packet_2) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&bytes),
    );
    let parsed = InternetControlMessageProtocolVersion6Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &packet_2,
      &ChecksumCapabilities::default(),
    )?;
    assert_eq!(parsed, repr);
    Ok(())
  }
}
