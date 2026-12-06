use super::*;

/// Enum used for the process_hopbyhop function. In some cases, when discarding a packet, an ICMP
/// parameter problem message needs to be transmitted to the source of the address. In other cases,
/// the processing of the IP packet can continue.
#[allow(clippy::large_enum_variant)]
enum HopByHopResponse<'frame> {
  /// Continue processing the IPv6 packet.
  Continue((InternetProtocol, &'frame [u8])),
  /// Discard the packet and maybe send back an ICMPv6 packet.
  Discard(Option<Packet<'frame>>),
}

impl Default for HopByHopResponse<'_> {
  fn default() -> Self {
    Self::Discard(None)
  }
}

impl InterfaceInner {
  /// Return the IPv6 address that is a candidate source address for the given destination
  /// address, based on RFC 6724.
  ///
  /// # Panics
  /// This function panics if the destination address is unspecified.
  #[allow(unused)]
  #[must_use]
  pub(crate) fn get_version_6_source_address(
    &self,
    dst_addr: &InternetProtocolVersion6Address,
  ) -> InternetProtocolVersion6Address {
    assert!(!dst_addr.is_unspecified());

    #[must_use]
    fn is_candidate_source_address(
      dst_addr: &InternetProtocolVersion6Address,
      src_addr: &InternetProtocolVersion6Address,
    ) -> bool {
      match {
        ::core::primitive::bool::then_some(
          dst_addr.is_link_local() && !src_addr.is_link_local(),
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          return false;
        }
        ::core::option::Option::None => {}
      }

      match {
        ::core::primitive::bool::then_some(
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
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          return false;
        }
        ::core::option::Option::None => {}
      }

      match {
        ::core::primitive::bool::then_some(
          src_addr.is_unspecified() || src_addr.is_multicast(),
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          return false;
        }
        ::core::option::Option::None => {}
      }

      true
    }

    #[must_use]
    fn common_prefix_length(
      dst_addr: &InternetProtocolVersion6Subnet,
      src_addr: &InternetProtocolVersion6Address,
    ) -> usize {
      let addr = dst_addr.address();
      let mut bits = 0;

      for (l, r) in addr.octets().iter().zip(src_addr.octets().iter()) {
        match { ::core::primitive::bool::then_some(l == r, ()) } {
          ::core::option::Option::Some(()) => {
            bits += 8;
          }
          ::core::option::Option::None => {
            bits += (l ^ r).leading_zeros();
            break;
          }
        }
      }

      bits = bits.min(<u32 as ::core::convert::From<::core::primitive::u8>>::from(
        dst_addr.prefix_len(),
      ));

      bits as usize
    }

    match {
      ::core::primitive::bool::then_some(
        dst_addr.is_loopback()
          || self
            .internet_addresses
            .iter()
            .filter(|a| matches!(a, InternetSubnet::InternetProtocolVersion6(_)))
            .count()
            == 0,
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return InternetProtocolVersion6Address::LOCALHOST;
      }
      ::core::option::Option::None => {}
    }

    let mut candidate = self
      .internet_addresses
      .iter()
      .find_map(|a| match a {
        InternetSubnet::InternetProtocolVersion4(_) => None,
        InternetSubnet::InternetProtocolVersion6(a_2) => Some(a_2),
      })
      .unwrap();

    for addr in self.internet_addresses.iter().filter_map(|a| match a {
      InternetSubnet::InternetProtocolVersion4(_) => None,
      InternetSubnet::InternetProtocolVersion6(a_3) => Some(a_3),
    }) {
      match {
        ::core::primitive::bool::then_some(
          !is_candidate_source_address(dst_addr, &addr.address()),
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          continue;
        }
        ::core::option::Option::None => {}
      }

      match {
        ::core::primitive::bool::then_some(
          candidate.address() != *dst_addr && addr.address() == *dst_addr,
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          candidate = addr;
        }
        ::core::option::Option::None => {}
      }

      match {
        let _explicit_ordering = ::core::cmp::Ord::cmp(
          &::core::convert::identity((candidate.address().x_multicast_scope() as u8)),
          &::core::convert::identity((addr.address().x_multicast_scope() as u8)),
        );
        _explicit_ordering
      } {
        ::core::cmp::Ordering::Less => {
          match {
            ::core::primitive::bool::then_some(
              (candidate.address().x_multicast_scope() as u8)
                < (dst_addr.x_multicast_scope() as u8),
              (),
            )
          } {
            ::core::option::Option::Some(()) => {
              candidate = addr;
            }
            ::core::option::Option::None => {}
          }
        }
        ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => match {
          ::core::primitive::bool::then_some(
            (addr.address().x_multicast_scope() as u8) > (dst_addr.x_multicast_scope() as u8),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            candidate = addr;
          }
          ::core::option::Option::None => {}
        },
      }

      match {
        ::core::primitive::bool::then_some(
          common_prefix_length(candidate, dst_addr) < common_prefix_length(addr, dst_addr),
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          candidate = addr;
        }
        ::core::option::Option::None => {}
      }
    }

    candidate.address()
  }

  /// Determine if the given `InternetProtocolVersion6Address` is the solicited node
  /// multicast address for a IPv6 addresses assigned to the interface.
  /// See [RFC 4291 § 2.7.1] for more details.
  ///
  /// [RFC 4291 § 2.7.1]: https://tools.ietf.org/html/rfc4291#section-2.7.1
  #[must_use]
  pub fn has_solicited_node(&self, addr: InternetProtocolVersion6Address) -> bool {
    self.internet_addresses.iter().any(|cidr| match *cidr {
      InternetSubnet::InternetProtocolVersion6(cidr_2)
        if cidr_2.address() != InternetProtocolVersion6Address::LOCALHOST =>
      {
        addr.octets()[14..] == cidr_2.address().octets()[14..]
      }
      InternetSubnet::InternetProtocolVersion4(_)
      | InternetSubnet::InternetProtocolVersion6(_) => false,
    })
  }

  /// Get the first IPv6 address if present.
  #[must_use]
  pub fn version_6_address(&self) -> Option<InternetProtocolVersion6Address> {
    self.internet_addresses.iter().find_map(|addr| match *addr {
      InternetSubnet::InternetProtocolVersion6(cidr) => Some(cidr.address()),
      #[allow(unreachable_patterns)]
      _ => None,
    })
  }

  pub(super) fn process_ipv6<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    source_hardware_addr: HardwareAddress,
    ipv6_packet: &InternetProtocolVersion6Packet<&'frame [u8]>,
  ) -> Option<Packet<'frame>> {
    let ipv6_repr = check!(InternetProtocolVersion6Representation::parse(ipv6_packet));

    match { ::core::primitive::bool::then_some(!ipv6_repr.src_addr.x_is_unicast(), ()) } {
      ::core::option::Option::Some(()) => {
        net_debug!("non-unicast source address");
        return None;
      }
      ::core::option::Option::None => {}
    }

    let (next_header, ip_payload) = match {
      ::core::primitive::bool::then_some(ipv6_repr.next_header == InternetProtocol::HopByHop, ())
    } {
      ::core::option::Option::Some(()) => {
        match self.process_hopbyhop(ipv6_repr, ipv6_packet.payload()) {
          HopByHopResponse::Discard(e) => return e,
          HopByHopResponse::Continue(next) => next,
        }
      }
      ::core::option::Option::None => (ipv6_repr.next_header, ipv6_packet.payload()),
    };

    match {
      ::core::primitive::bool::then_some(
        !self.has_internet_address(ipv6_repr.dst_addr)
          && !self.has_multicast_group(ipv6_repr.dst_addr)
          && !ipv6_repr.dst_addr.is_loopback(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        match { ::core::primitive::bool::then_some(!ipv6_repr.dst_addr.x_is_unicast(), ()) } {
          ::core::option::Option::Some(()) => {
            net_trace!(
              "Rejecting IPv6 packet; {} is not a unicast address",
              ipv6_repr.dst_addr
            );
            return None;
          }
          ::core::option::Option::None => {}
        }

        match {
          ::core::primitive::bool::then_some(
            self
              .routes
              .lookup(
                &InternetAddress::InternetProtocolVersion6(ipv6_repr.dst_addr),
                self.now,
              )
              .is_none_or(|router_addr| !self.has_internet_address(router_addr)),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            net_trace!("Rejecting IPv6 packet; no matching routes");

            return None;
          }
          ::core::option::Option::None => {}
        }

        net_trace!("Rejecting IPv6 packet; no assigned address");
        return None;
      }
      ::core::option::Option::None => {}
    }

    let handled_by_raw_socket = false;

    match { ::core::primitive::bool::then_some(ipv6_repr.dst_addr.x_is_unicast(), ()) } {
      ::core::option::Option::Some(()) => {
        self.neighbor_cache.reset_expiry_if_existing(
          InternetAddress::InternetProtocolVersion6(ipv6_repr.src_addr),
          source_hardware_addr,
          self.now,
        );
      }
      ::core::option::Option::None => {}
    }

    self.process_nxt_hdr(
      sockets,
      meta,
      ipv6_repr,
      next_header,
      handled_by_raw_socket,
      ip_payload,
    )
  }

  fn process_hopbyhop<'frame>(
    &mut self,
    ipv6_repr: InternetProtocolVersion6Representation,
    ip_payload: &'frame [u8],
  ) -> HopByHopResponse<'frame> {
    let param_problem = || {
      let payload_len =
        icmp_reply_payload_len(ip_payload.len(), IPV6_MIN_MTU, ipv6_repr.buffer_len());
      self.icmpv6_reply(
        ipv6_repr,
        InternetControlMessageProtocolVersion6Representation::ParamProblem {
          reason: InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedOption,
          pointer: ipv6_repr.buffer_len() as u32,
          header: ipv6_repr,
          data: &ip_payload[0..payload_len],
        },
      )
    };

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
          match InternetProtocolVersion6OptionFailureType::from(*type_) {
            InternetProtocolVersion6OptionFailureType::Skip => (),
            InternetProtocolVersion6OptionFailureType::Discard => {
              return HopByHopResponse::Discard(None);
            }
            InternetProtocolVersion6OptionFailureType::DiscardSendAll => {
              return HopByHopResponse::Discard(param_problem());
            }
            InternetProtocolVersion6OptionFailureType::DiscardSendUnicast => {
              match { ::core::primitive::bool::then_some(!ipv6_repr.dst_addr.is_multicast(), ()) }
              {
                ::core::option::Option::Some(()) => {
                  return HopByHopResponse::Discard(param_problem());
                }
                ::core::option::Option::None => {
                  return HopByHopResponse::Discard(None);
                }
              }
            }
          }
        }
      }
    }

    HopByHopResponse::Continue((
      ext_repr.next_header,
      &ip_payload[ext_repr.header_len() + ext_repr.data.len()..],
    ))
  }

  /// Given the next header value forward the payload onto the correct process
  /// function.
  fn process_nxt_hdr<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    ipv6_repr: InternetProtocolVersion6Representation,
    nxt_hdr: InternetProtocol,
    handled_by_raw_socket: bool,
    ip_payload: &'frame [u8],
  ) -> Option<Packet<'frame>> {
    match nxt_hdr {
      InternetProtocol::InternetControlMessageProtocolVersion6 => {
        self.process_icmpv6(sockets, ipv6_repr, ip_payload)
      }

      InternetProtocol::UserDatagramProtocol => self.process_udp(
        sockets,
        meta,
        handled_by_raw_socket,
        <crate::wire::internet_protocol::Representation as ::core::convert::From<
          crate::wire::internet_protocol_version_6::Representation,
        >>::from(ipv6_repr),
        ip_payload,
      ),

      InternetProtocol::TransmissionControlProtocol => self.process_tcp(
        sockets,
        handled_by_raw_socket,
        <crate::wire::internet_protocol::Representation as ::core::convert::From<
          crate::wire::internet_protocol_version_6::Representation,
        >>::from(ipv6_repr),
        ip_payload,
      ),

      _ => {
        let payload_len =
          icmp_reply_payload_len(ip_payload.len(), IPV6_MIN_MTU, ipv6_repr.buffer_len());
        let icmp_reply_repr =
          InternetControlMessageProtocolVersion6Representation::ParamProblem {
            reason: InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedNxtHdr,

            pointer: ipv6_repr.buffer_len() as u32,
            header: ipv6_repr,
            data: &ip_payload[0..payload_len],
          };
        self.icmpv6_reply(ipv6_repr, icmp_reply_repr)
      }
    }
  }

  pub(super) fn process_icmpv6<'frame>(
    &mut self,
    _sockets: &mut SocketSet,
    ip_repr: InternetProtocolVersion6Representation,
    ip_payload: &'frame [u8],
  ) -> Option<Packet<'frame>> {
    let icmp_packet = check!(InternetControlMessageProtocolVersion6Packet::new_checked(
      ip_payload
    ));
    let icmp_repr = check!(InternetControlMessageProtocolVersion6Representation::parse(
      &ip_repr.src_addr,
      &ip_repr.dst_addr,
      &icmp_packet,
      &self.caps.checksum,
    ));

    match icmp_repr {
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
        self.icmpv6_reply(ip_repr, icmp_reply_repr)
      }

      InternetControlMessageProtocolVersion6Representation::EchoReply { .. } => None,

      InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(repr)
        if ip_repr.hop_limit == 0xff =>
      {
        match self.caps.medium {
          Medium::Ethernet => self.process_ndisc(ip_repr, repr),
          Medium::Internet => None,
        }
      }

      InternetControlMessageProtocolVersion6Representation::DstUnreachable { .. }
      | InternetControlMessageProtocolVersion6Representation::PktTooBig { .. }
      | InternetControlMessageProtocolVersion6Representation::TimeExceeded { .. }
      | InternetControlMessageProtocolVersion6Representation::ParamProblem { .. }
      | InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(_)
      | InternetControlMessageProtocolVersion6Representation::MulticastListenerDiscovery(_) => {
        None
      }
    }
  }

  pub(super) fn process_ndisc<'frame>(
    &mut self,
    ip_repr: InternetProtocolVersion6Representation,
    repr: NeighborDiscoveryRepresentation<'frame>,
  ) -> Option<Packet<'frame>> {
    match repr {
      NeighborDiscoveryRepresentation::NeighborAdvert {
        lladdr,
        target_addr,
        flags,
      } => {
        let ip_addr = ip_repr.src_addr.into();

        if let Some(lladdr) = lladdr {
          let lladdr = check!(lladdr.parse(self.caps.medium));

          match {
            ::core::primitive::bool::then_some(
              !lladdr.is_unicast() || !target_addr.x_is_unicast(),
              (),
            )
          } {
            ::core::option::Option::Some(()) => {
              return None;
            }
            ::core::option::Option::None => {}
          }

          match {
            ::core::primitive::bool::then_some(
              flags.contains(NeighborDiscoveryNeighborFlags::OVERRIDE)
                || !self.neighbor_cache.lookup(&ip_addr, self.now).found(),
              (),
            )
          } {
            ::core::option::Option::Some(()) => {
              self.neighbor_cache.fill(ip_addr, lladdr, self.now)
            }
            ::core::option::Option::None => {}
          }
        }

        None
      }
      NeighborDiscoveryRepresentation::NeighborSolicit {
        target_addr,
        lladdr,
        ..
      } => {
        if let Some(lladdr) = lladdr {
          let lladdr = check!(lladdr.parse(self.caps.medium));

          match {
            ::core::primitive::bool::then_some(
              !lladdr.is_unicast() || !target_addr.x_is_unicast(),
              (),
            )
          } {
            ::core::option::Option::Some(()) => {
              return None;
            }
            ::core::option::Option::None => {}
          }

          self
            .neighbor_cache
            .fill(ip_repr.src_addr.into(), lladdr, self.now);
        }

        match {
          ::core::primitive::bool::then_some(
            self.has_solicited_node(ip_repr.dst_addr) && self.has_internet_address(target_addr),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            let advert = InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
              NeighborDiscoveryRepresentation::NeighborAdvert {
                flags: NeighborDiscoveryNeighborFlags::SOLICITED,
                target_addr,
                lladdr: Some(<crate::wire::RawHardwareAddress as ::core::convert::From<
                  crate::wire::HardwareAddress,
                >>::from(self.hardware_address)),
              },
            );
            let ip_repr_2 = InternetProtocolVersion6Representation {
              src_addr: target_addr,
              dst_addr: ip_repr.src_addr,
              next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
              hop_limit: 0xff,
              payload_len: advert.buffer_len(),
            };
            Some(Packet::new_ipv6(
              ip_repr_2,
              InternetPayload::InternetControlMessageProtocolVersion6(advert),
            ))
          }
          ::core::option::Option::None => None,
        }
      }
      NeighborDiscoveryRepresentation::RouterSolicit { .. }
      | NeighborDiscoveryRepresentation::RouterAdvert { .. }
      | NeighborDiscoveryRepresentation::Redirect { .. } => None,
    }
  }

  #[must_use]
  pub(super) fn icmpv6_reply<'frame, 'internet_control_message_protocol: 'frame>(
    &self,
    ipv6_repr: InternetProtocolVersion6Representation,
    icmp_repr: InternetControlMessageProtocolVersion6Representation<
      'internet_control_message_protocol,
    >,
  ) -> Option<Packet<'frame>> {
    let src_addr = ipv6_repr.dst_addr;
    let dst_addr = ipv6_repr.src_addr;

    let src_addr_2 = match { ::core::primitive::bool::then_some(src_addr.x_is_unicast(), ()) } {
      ::core::option::Option::Some(()) => src_addr,
      ::core::option::Option::None => self.get_version_6_source_address(&dst_addr),
    };

    let ipv6_reply_repr = InternetProtocolVersion6Representation {
      src_addr: src_addr_2,
      dst_addr,
      next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
      payload_len: icmp_repr.buffer_len(),
      hop_limit: 64,
    };
    Some(Packet::new_ipv6(
      ipv6_reply_repr,
      InternetPayload::InternetControlMessageProtocolVersion6(icmp_repr),
    ))
  }
}
