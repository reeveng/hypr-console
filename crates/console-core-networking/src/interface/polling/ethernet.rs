use super::*;

impl Context {
  pub(super) fn process_ethernet<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: crate::device::DevicePacketMetadata,
    frame: &'frame [u8],
  ) -> core::result::Result<Option<EthernetPacket<'frame>>, console_core_never::Never> {
    let eth_frame = check!(EthernetFrame::new_checked(frame));

    {
      let match_value = {
        let Ok(dst_addr) = eth_frame.dst_addr();

        let Ok(is_broadcast) = dst_addr.is_broadcast();

        crate::explicit_answers::Flag::from(
          !matches!(is_broadcast, crate::explicit_answers::Broadcast::Broadcast)
            && !matches!(
              {
                let Ok(explicit_value) = {
                  let Ok(explicit_value) = eth_frame.dst_addr();
                  explicit_value
                }
                .is_multicast();
                explicit_value
              },
              crate::explicit_answers::Multicast::Multicast
            )
            && HardwareAddress::Ethernet({
              let Ok(explicit_value) = eth_frame.dst_addr();
              explicit_value
            }) != self.hardware_address,
        )
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          return Ok(None);
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(ethertype) = eth_frame.ethertype();

    Ok(match ethertype {
      EthernetProtocol::AddressResolutionProtocol => {
        let Ok(process_arp) = self.process_arp(self.now, &eth_frame);

        process_arp
      }
      EthernetProtocol::InternetProtocolVersion4 => {
        let ipv4_packet = check!(InternetProtocolVersion4Packet::new_checked({
          let Ok(explicit_value) = eth_frame.payload();
          explicit_value
        }));

        let Ok(src_addr) = eth_frame.src_addr();
        let Ok(process_ipv4) = self.process_ipv4(
          sockets,
          meta,
          Into::<crate::wire::HardwareAddress>::into(src_addr),
          &ipv4_packet,
        );

        process_ipv4.map(EthernetPacket::Internet)
      }
      EthernetProtocol::InternetProtocolVersion6 => {
        let ipv6_packet = check!(InternetProtocolVersion6Packet::new_checked({
          let Ok(explicit_value) = eth_frame.payload();
          explicit_value
        }));
        let Ok(src_addr) = eth_frame.src_addr();
        let Ok(process_ipv6) = self.process_ipv6(
          sockets,
          meta,
          Into::<crate::wire::HardwareAddress>::into(src_addr),
          &ipv6_packet,
        );

        process_ipv6.map(EthernetPacket::Internet)
      }

      EthernetProtocol::Unknown(_) => None,
    })
  }

  pub(super) fn dispatch_ethernet<Tx, F>(
    &mut self,
    tx_token: Tx,
    buffer_len: u32,
    f: F,
  ) -> Result<(), DispatchError>
  where
    Tx: TransmitToken,
    F: FnOnce(EthernetFrame<&mut [u8]>),
  {
    let Ok(payload_len) = console_core_number_conversion::fitted::<_, u32>(buffer_len);
    let Ok(tx_len) = EthernetFrame::<&[u8]>::buffer_len(payload_len);
    let src_addr = match self.hardware_address {
      HardwareAddress::Ethernet(addr) => addr,
      HardwareAddress::Internet => return Err(DispatchError::NoRoute),
    };
    tx_token.consume(tx_len, move |tx_buffer| {
      let Ok(mut frame) = EthernetFrame::new_unchecked(tx_buffer);

      let Ok(()) = frame.set_src_addr(src_addr);

      f(frame);
    });

    Ok(())
  }
}
