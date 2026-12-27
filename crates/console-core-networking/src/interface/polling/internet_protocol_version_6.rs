use console_core_iteration::reject::*;
use super::*;

enum HopByHopResponse<'frame> {
  Continue((InternetProtocol, &'frame [u8])),
  Discard(Option<Packet<'frame>>),
}

impl Default for HopByHopResponse<'_> {
  fn default() -> Self {
    Self::Discard(None)
  }
}

fn is_candidate_source_address(
  dst_addr: &InternetProtocolVersion6Address,
  src_addr: &InternetProtocolVersion6Address,
) -> core::result::Result<crate::explicit_answers::Candidate, console_core_never::Never> {
  {
    let match_value = {
      let Ok(dst_link_local) = dst_addr.is_link_local();
      let Ok(src_link_local) = src_addr.is_link_local();
      crate::explicit_answers::Flag::from(
        matches!(
          dst_link_local,
          crate::explicit_answers::LinkLocal::LinkLocal
        ) && !matches!(
          src_link_local,
          crate::explicit_answers::LinkLocal::LinkLocal
        ),
      )
    };

    match match_value {
      crate::explicit_answers::Flag::Set => {
        return Ok(crate::explicit_answers::Candidate::Rejected);
      }
      crate::explicit_answers::Flag::Clear => {}
    }
  }

  match crate::explicit_answers::Flag::from(
    dst_addr.is_multicast()
      && matches!(
        dst_addr.x_multicast_scope(),
        InternetProtocolVersion6MulticastScope::LinkLocal
      )
      && src_addr.is_multicast()
      && !matches!(
        src_addr.x_multicast_scope(),
        InternetProtocolVersion6MulticastScope::LinkLocal
      ),
  ) {
    crate::explicit_answers::Flag::Set => {
      return Ok(crate::explicit_answers::Candidate::Rejected);
    }
    crate::explicit_answers::Flag::Clear => {}
  }

  match crate::explicit_answers::Flag::from(src_addr.is_unspecified() || src_addr.is_multicast())
  {
    crate::explicit_answers::Flag::Set => {
      return Ok(crate::explicit_answers::Candidate::Rejected);
    }
    crate::explicit_answers::Flag::Clear => {}
  }

  Ok(crate::explicit_answers::Candidate::Accepted)
}

fn common_prefix_length(
  subnet: &InternetProtocolVersion6Subnet,
  destination: &InternetProtocolVersion6Address,
) -> core::result::Result<u32, console_core_never::Never> {
  let Ok(address) = subnet.address();
  let Ok(prefix) = subnet.prefix_len();
  Ok(
    (address.to_bits() ^ destination.to_bits())
      .leading_zeros()
      .min(u32::from(prefix)),
  )
}

impl Context {
  pub(crate) fn get_version_6_source_address(
    &self,
    dst_addr: &InternetProtocolVersion6Address,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let mut candidate = match self
      .internet_addresses
      .iter()
      .find_map(|subnet| match subnet {
        InternetSubnet::InternetProtocolVersion4(_) => None,
        InternetSubnet::InternetProtocolVersion6(local) => Some(local),
      })
      .reject(|_local| dst_addr.is_loopback())
    {
      Some(local) => local,
      None => return Ok(InternetProtocolVersion6Address::LOCALHOST),
    };

    for addr in self.internet_addresses.iter().flat_map(|a| match a {
      InternetSubnet::InternetProtocolVersion4(_) => None,
      InternetSubnet::InternetProtocolVersion6(a_3) => Some(a_3),
    }) {
      {
        let match_value = {
          let Ok(address) = addr.address();

          {
            let Ok(explicit_value) = is_candidate_source_address(dst_addr, &address);
            explicit_value
          }
        };

        match match_value {
          crate::explicit_answers::Candidate::Rejected => {
            continue;
          }
          crate::explicit_answers::Candidate::Accepted => {}
        }
      }

      {
        let match_value = {
          let Ok(address) = candidate.address();

          crate::explicit_answers::Flag::from(
            address != *dst_addr && {
              let Ok(explicit_value) = addr.address();
              explicit_value
            } == *dst_addr,
          )
        };

        match match_value {
          crate::explicit_answers::Flag::Set => {
            candidate = addr;
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }

      let match_value = {
        let Ok(address) = candidate.address();
        let Ok(alternative) = addr.address();
        u8::from(address.x_multicast_scope()).cmp(&u8::from(alternative.x_multicast_scope()))
      };

      match match_value {
        core::cmp::Ordering::Less => {
          let match_value_2 = {
            let Ok(address) = candidate.address();

            (u8::from(address.x_multicast_scope())).cmp(&(u8::from(dst_addr.x_multicast_scope())))
          };

          match match_value_2 {
            core::cmp::Ordering::Less => {
              candidate = addr;
            }
            core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
          }
        }
        core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
          let match_value_3 = {
            let Ok(address) = addr.address();

            (u8::from(address.x_multicast_scope())).cmp(&(u8::from(dst_addr.x_multicast_scope())))
          };

          match match_value_3 {
            core::cmp::Ordering::Greater => {
              candidate = addr;
            }
            core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
          }
        }
      }

      match {
        crate::explicit_answers::Flag::from(
          ({ common_prefix_length(candidate, dst_addr)? })
            < ({ common_prefix_length(addr, dst_addr)? }),
        )
      } {
        crate::explicit_answers::Flag::Set => {
          candidate = addr;
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(address) = candidate.address();

    Ok(address)
  }

  pub fn has_solicited_node(
    &self,
    addr: InternetProtocolVersion6Address,
  ) -> core::result::Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from(
      self.internet_addresses.iter().any(|cidr| match *cidr {
        InternetSubnet::InternetProtocolVersion6(cidr_2) => {
          let Ok(address) = cidr_2.address();
          address != InternetProtocolVersion6Address::LOCALHOST
            && addr.to_bits() & 0xffffff == address.to_bits() & 0xffffff
        }
        InternetSubnet::InternetProtocolVersion4(_) => false,
      }),
    ))
  }

  pub fn version_6_address(
    &self,
  ) -> core::result::Result<Option<InternetProtocolVersion6Address>, console_core_never::Never>
  {
    Ok(self.internet_addresses.iter().find_map(|addr| match *addr {
      InternetSubnet::InternetProtocolVersion6(cidr) => {
        let Ok(address) = cidr.address();

        Some(address)
      }
      InternetSubnet::InternetProtocolVersion4(_) => None,
    }))
  }

  pub(super) fn process_ipv6<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    source_hardware_addr: HardwareAddress,
    ipv6_packet: &InternetProtocolVersion6Packet<&'frame [u8]>,
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let ipv6_repr = check!(InternetProtocolVersion6Representation::parse(ipv6_packet));

    let Ok(source_unicast) = ipv6_repr.src_addr.x_is_unicast();

    match source_unicast {
      crate::explicit_answers::Unicast::Other => {
        net_debug!("non-unicast source address");
        return Ok(None);
      }
      crate::explicit_answers::Unicast::Unicast => {}
    }

    let (next_header, ip_payload) = match crate::explicit_answers::Flag::from(
      ipv6_repr.next_header == InternetProtocol::HopByHop,
    ) {
      crate::explicit_answers::Flag::Set => {
        let Ok(payload) = ipv6_packet.payload();
        let Ok(process_hopbyhop) = self.process_hopbyhop(ipv6_repr, payload);

        match process_hopbyhop {
          HopByHopResponse::Discard(e) => return Ok(e),
          HopByHopResponse::Continue(next) => next,
        }
      }
      crate::explicit_answers::Flag::Clear => {
        let Ok(payload) = ipv6_packet.payload();

        (ipv6_repr.next_header, payload)
      }
    };

    {
      let match_value = {
        let Ok(has_internet_address) = self.has_internet_address(ipv6_repr.dst_addr);

        crate::explicit_answers::Flag::from(
          !matches!(
            has_internet_address,
            crate::explicit_answers::Presence::Present
          ) && !matches!(
            {
              let Ok(explicit_value) = self.has_multicast_group(ipv6_repr.dst_addr);
              explicit_value
            },
            crate::explicit_answers::Presence::Present
          ) && !ipv6_repr.dst_addr.is_loopback(),
        )
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          let Ok(unicast) = ipv6_repr.dst_addr.x_is_unicast();

          match unicast {
            crate::explicit_answers::Unicast::Other => {
              net_trace!(
                "Rejecting IPv6 packet; {} is not a unicast address",
                ipv6_repr.dst_addr
              );
              return Ok(None);
            }
            crate::explicit_answers::Unicast::Unicast => {}
          }

          let match_value_2 = {
            let Ok(lookup) = self.routes.lookup(
              &InternetAddress::InternetProtocolVersion6(ipv6_repr.dst_addr),
              self.now,
            );

            crate::explicit_answers::Flag::from(lookup.is_none_or(|router_addr| {
              let Ok(has_internet_address) = self.has_internet_address(router_addr);

              !matches!(
                has_internet_address,
                crate::explicit_answers::Presence::Present
              )
            }))
          };

          match match_value_2 {
            crate::explicit_answers::Flag::Set => {
              net_trace!("Rejecting IPv6 packet; no matching routes");

              return Ok(None);
            }
            crate::explicit_answers::Flag::Clear => {}
          }

          net_trace!("Rejecting IPv6 packet; no assigned address");
          return Ok(None);
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let handled_by_raw_socket = crate::explicit_answers::RawSocket::Unhandled;

    {
      let Ok(unicast) = ipv6_repr.dst_addr.x_is_unicast();

      match unicast {
        crate::explicit_answers::Unicast::Unicast => {
          let Ok(()) = self.neighbor_cache.reset_expiry_if_existing(
            InternetAddress::InternetProtocolVersion6(ipv6_repr.src_addr),
            source_hardware_addr,
            self.now,
          );
        }
        crate::explicit_answers::Unicast::Other => {}
      }
    }

    let Ok(process_nxt_hdr) = self.process_nxt_hdr(
      sockets,
      meta,
      ipv6_repr,
      next_header,
      handled_by_raw_socket,
      ip_payload,
    );

    Ok(process_nxt_hdr)
  }

  fn hop_by_hop_problem<'frame>(
    &self,
    ipv6_repr: InternetProtocolVersion6Representation,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let Ok(payload_len) =
      icmp_reply_payload_len(ip_payload, InternetVersion::InternetProtocolVersion6);

    self.icmpv6_reply(
      ipv6_repr,
      InternetControlMessageProtocolVersion6Representation::ParamProblem {
        reason: InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedOption,

        pointer: ::core::convert::identity::<u32>({
          let Ok(explicit_value) = ipv6_repr.buffer_len();
          explicit_value
        }),

        header: ipv6_repr,
        data: {
          let Ok(part) = crate::slice_storage::region(ip_payload, 0..payload_len);
          part
        },
      },
    )
  }

  fn hop_by_hop_unknown<'frame>(
    &mut self,
    ipv6_repr: InternetProtocolVersion6Representation,
    ip_payload: &'frame [u8],
    type_: InternetProtocolVersion6OptionType,
  ) -> core::result::Result<Option<HopByHopResponse<'frame>>, console_core_never::Never> {
    match InternetProtocolVersion6OptionFailureType::from(type_) {
      InternetProtocolVersion6OptionFailureType::Skip => Ok(None),
      InternetProtocolVersion6OptionFailureType::Discard => {
        Ok(Some(HopByHopResponse::Discard(None)))
      }
      InternetProtocolVersion6OptionFailureType::DiscardSendAll => {
        let Ok(problem) = self.hop_by_hop_problem(ipv6_repr, ip_payload);
        Ok(Some(HopByHopResponse::Discard(problem)))
      }
      InternetProtocolVersion6OptionFailureType::DiscardSendUnicast => {
        match crate::explicit_answers::Flag::from(ipv6_repr.dst_addr.is_multicast()) {
          crate::explicit_answers::Flag::Set => Ok(Some(HopByHopResponse::Discard(None))),
          crate::explicit_answers::Flag::Clear => {
            let Ok(problem) = self.hop_by_hop_problem(ipv6_repr, ip_payload);
            Ok(Some(HopByHopResponse::Discard(problem)))
          }
        }
      }
    }
  }

  fn process_hopbyhop<'frame>(
    &mut self,
    ipv6_repr: InternetProtocolVersion6Representation,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<HopByHopResponse<'frame>, console_core_never::Never> {
    let ext_hdr = check!(InternetProtocolVersion6ExtHeader::new_checked(ip_payload));
    let ext_repr = check!(InternetProtocolVersion6ExtHeaderRepresentation::parse(
      &ext_hdr
    ));
    let hbh_hdr = check!(InternetProtocolVersion6HopByHopHeader::new_checked(
      ext_repr.data
    ));
    let hbh_repr = check!(InternetProtocolVersion6HopByHopRepresentation::parse(
      &hbh_hdr
    ));

    for opt_repr in &hbh_repr.options {
      match opt_repr {
        InternetProtocolVersion6OptionRepresentation::Pad1
        | InternetProtocolVersion6OptionRepresentation::PadN(_)
        | InternetProtocolVersion6OptionRepresentation::RouterAlert(_) => {}

        InternetProtocolVersion6OptionRepresentation::Unknown { type_, .. } => {
          let Ok(stop) = self.hop_by_hop_unknown(ipv6_repr, ip_payload, *type_);

          match stop {
            Some(response) => return Ok(response),
            None => {}
          }
        }
      }
    }

    Ok(HopByHopResponse::Continue((ext_repr.next_header, {
      let Ok(part) = crate::slice_storage::region(
        ip_payload,
        ({ ext_repr.header_len()? }).wrapping_add({
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(ext_repr.data.len());
          length
        })..,
      );
      part
    })))
  }

  fn process_nxt_hdr<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    ipv6_repr: InternetProtocolVersion6Representation,
    nxt_hdr: InternetProtocol,
    handled_by_raw_socket: crate::explicit_answers::RawSocket,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    Ok(match nxt_hdr {
      InternetProtocol::InternetControlMessageProtocolVersion6 => {
        let Ok(process_icmpv6) = self.process_icmpv6(sockets, ipv6_repr, ip_payload);

        process_icmpv6
      }

      InternetProtocol::UserDatagramProtocol => {
        let Ok(process_udp) = self.process_udp(
          sockets,
          meta,
          handled_by_raw_socket,
          <crate::wire::InternetRepresentation as ::core::convert::From<
            crate::wire::internet_protocol_version_6::InternetProtocolVersion6Representation,
          >>::from(ipv6_repr),
          ip_payload,
        );

        process_udp
      }

      InternetProtocol::TransmissionControlProtocol => {
        let Ok(process_tcp) = self.process_tcp(
          sockets,
          handled_by_raw_socket,
          <crate::wire::InternetRepresentation as ::core::convert::From<
            crate::wire::internet_protocol_version_6::InternetProtocolVersion6Representation,
          >>::from(ipv6_repr),
          ip_payload,
        );

        process_tcp
      }

      InternetProtocol::HopByHop
      | InternetProtocol::InternetControlMessageProtocol
      | InternetProtocol::InternetGroupManagementProtocol
      | InternetProtocol::InternetProtocolVersion6Route
      | InternetProtocol::InternetProtocolVersion6Frag
      | InternetProtocol::InternetSecEsp
      | InternetProtocol::InternetSecAh
      | InternetProtocol::InternetProtocolVersion6NoNxt
      | InternetProtocol::InternetProtocolVersion6Opts
      | InternetProtocol::Unknown(_) => {
        let Ok(payload_len) =
          icmp_reply_payload_len(ip_payload, InternetVersion::InternetProtocolVersion6);
        let Ok(buffer_len) = ipv6_repr.buffer_len();
        let icmp_reply_repr =
          InternetControlMessageProtocolVersion6Representation::ParamProblem {
            reason: InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedNxtHdr,

            pointer: buffer_len,
            header: ipv6_repr,
            data: {
              let Ok(part) = crate::slice_storage::region(ip_payload, 0..payload_len);
              part
            },
          };
        let Ok(icmpv6_reply) = self.icmpv6_reply(ipv6_repr, icmp_reply_repr);

        icmpv6_reply
      }
    })
  }

  pub(super) fn process_icmpv6<'frame>(
    &mut self,
    _sockets: &mut SocketSet,
    ip_repr: InternetProtocolVersion6Representation,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let icmp_packet = check!(InternetControlMessageProtocolVersion6Packet::new_checked(
      ip_payload
    ));
    let icmp_repr = check!(InternetControlMessageProtocolVersion6Representation::parse(
      &ip_repr.src_addr,
      &ip_repr.dst_addr,
      &icmp_packet,
      &self.caps.checksum,
    ));

    Ok(match icmp_repr {
      InternetControlMessageProtocolVersion6Representation::EchoRequest {
        ident,
        seq_no,
        data,
      } => {
        let icmp_reply_repr = InternetControlMessageProtocolVersion6Representation::EchoReply {
          ident,
          seq_no,
          data,
        };
        let Ok(icmpv6_reply) = self.icmpv6_reply(ip_repr, icmp_reply_repr);

        icmpv6_reply
      }

      InternetControlMessageProtocolVersion6Representation::EchoReply { .. } => None,

      InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(repr) => {
        match ip_repr.hop_limit {
          255 => {}
          0..=254 => return Ok(None),
        }

        match self.caps.medium {
          Medium::Ethernet => {
            let Ok(process_ndisc) = self.process_ndisc(ip_repr, repr);

            process_ndisc
          }
          Medium::Internet => None,
        }
      }

      InternetControlMessageProtocolVersion6Representation::DstUnreachable { .. }
      | InternetControlMessageProtocolVersion6Representation::PktTooBig { .. }
      | InternetControlMessageProtocolVersion6Representation::TimeExceeded { .. }
      | InternetControlMessageProtocolVersion6Representation::ParamProblem { .. }
      | InternetControlMessageProtocolVersion6Representation::MulticastListenerDiscovery(_) => {
        None
      }
    })
  }

  fn neighbor_hardware(
    &self,
    raw_address: crate::wire::RawHardwareAddress,
    target_addr: InternetProtocolVersion6Address,
  ) -> crate::wire::Result<HardwareAddress> {
    use crate::explicit_answers::Unicast;

    let hardware = raw_address.parse(self.caps.medium)?;
    let Ok(link) = hardware.is_unicast();
    let Ok(target) = target_addr.x_is_unicast();

    match (link, target) {
      (Unicast::Unicast, Unicast::Unicast) => Ok(hardware),
      (Unicast::Other, _) | (_, Unicast::Other) => Err(crate::wire::Error),
    }
  }

  fn accept_neighbor_advert<'frame>(
    &mut self,
    ip_repr: InternetProtocolVersion6Representation,
    lladdr: Option<crate::wire::RawHardwareAddress>,
    target_addr: InternetProtocolVersion6Address,
    flags: NeighborDiscoveryNeighborFlags,
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let ip_addr = Into::<crate::wire::InternetAddress>::into(ip_repr.src_addr);

    match lladdr {
      Some(raw_address) => {
        let hardware = check!(self.neighbor_hardware(raw_address, target_addr));

        let Ok(membership) = flags.contains(NeighborDiscoveryNeighborFlags::OVERRIDE);
        let Ok(neighbor) = self.neighbor_cache.lookup(&ip_addr, self.now);
        let Ok(found) = neighbor.found();

        match crate::explicit_answers::Flag::from(
          matches!(membership, crate::explicit_answers::Membership::Contained)
            || !matches!(found, crate::explicit_answers::NeighborPresence::Found),
        ) {
          crate::explicit_answers::Flag::Set => {
            let Ok(fill) = self.neighbor_cache.fill(ip_addr, hardware, self.now);

            fill
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
      None => {}
    }

    Ok(None)
  }

  pub(super) fn process_ndisc<'frame>(
    &mut self,
    ip_repr: InternetProtocolVersion6Representation,
    repr: NeighborDiscoveryRepresentation<'frame>,
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let response = match repr {
      NeighborDiscoveryRepresentation::NeighborAdvert {
        lladdr,
        target_addr,
        flags,
      } => {
        return self.accept_neighbor_advert(ip_repr, lladdr, target_addr, flags);
      }
      NeighborDiscoveryRepresentation::NeighborSolicit {
        target_addr,
        lladdr,
        ..
      } => {
        match lladdr {
          Some(raw_address) => {
            let hardware = check!(self.neighbor_hardware(raw_address, target_addr));

            let Ok(()) = self.neighbor_cache.fill(
              Into::<crate::wire::InternetAddress>::into(ip_repr.src_addr),
              hardware,
              self.now,
            );
          }
          None => {}
        }

        {
          let match_value = {
            let Ok(has_solicited_node) = self.has_solicited_node(ip_repr.dst_addr);

            crate::explicit_answers::Flag::from(
              matches!(
                has_solicited_node,
                crate::explicit_answers::Presence::Present
              ) && matches!(
                {
                  let Ok(explicit_value) = self.has_internet_address(target_addr);
                  explicit_value
                },
                crate::explicit_answers::Presence::Present
              ),
            )
          };

          match match_value {
            crate::explicit_answers::Flag::Set => {
              let advert =
                InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
                  NeighborDiscoveryRepresentation::NeighborAdvert {
                    flags: NeighborDiscoveryNeighborFlags::SOLICITED,
                    target_addr,
                    lladdr: Some(<crate::wire::RawHardwareAddress as ::core::convert::From<
                      crate::wire::HardwareAddress,
                    >>::from(self.hardware_address)),
                  },
                );
              let Ok(payload_len) = advert.buffer_len();
              let ip_repr_2 = InternetProtocolVersion6Representation {
                src_addr: target_addr,
                dst_addr: ip_repr.src_addr,
                next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
                hop_limit: 0xff,
                payload_len,
              };
              let Ok(packet) = Packet::new_ipv6(
                ip_repr_2,
                InternetPayload::InternetControlMessageProtocolVersion6(advert),
              );

              Some(packet)
            }
            crate::explicit_answers::Flag::Clear => None,
          }
        }
      }
      NeighborDiscoveryRepresentation::RouterSolicit { .. }
      | NeighborDiscoveryRepresentation::RouterAdvert { .. }
      | NeighborDiscoveryRepresentation::Redirect { .. } => None,
    };
    Ok(response)
  }

  pub(super) fn icmpv6_reply<'frame, 'internet_control_message_protocol: 'frame>(
    &self,
    ipv6_repr: InternetProtocolVersion6Representation,
    icmp_repr: InternetControlMessageProtocolVersion6Representation<
      'internet_control_message_protocol,
    >,
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let src_addr = ipv6_repr.dst_addr;
    let dst_addr = ipv6_repr.src_addr;

    let src_addr_2 = {
      let Ok(unicast) = src_addr.x_is_unicast();

      match unicast {
        crate::explicit_answers::Unicast::Unicast => src_addr,
        crate::explicit_answers::Unicast::Other => {
          let Ok(version_6_source_address) = self.get_version_6_source_address(&dst_addr);

          version_6_source_address
        }
      }
    };

    let Ok(payload_len) = icmp_repr.buffer_len();
    let ipv6_reply_repr = InternetProtocolVersion6Representation {
      src_addr: src_addr_2,
      dst_addr,
      next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
      payload_len,
      hop_limit: 64,
    };
    let Ok(packet) = Packet::new_ipv6(
      ipv6_reply_repr,
      InternetPayload::InternetControlMessageProtocolVersion6(icmp_repr),
    );

    Ok(Some(packet))
  }
}
