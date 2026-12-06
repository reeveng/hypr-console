use core::result;
use core::str::FromStr;

use crate::wire::EthernetAddress;
use crate::wire::{InternetAddress, InternetEndpoint, InternetSubnet};
use crate::wire::{InternetProtocolVersion4Address, InternetProtocolVersion4Subnet};
use crate::wire::{InternetProtocolVersion6Address, InternetProtocolVersion6Subnet};

type Result<T> = result::Result<T, ()>;

struct Parser<'a> {
  data: &'a [u8],
  pos: usize,
}

impl<'a> Parser<'a> {
  #[must_use]
  fn new(data: &'a str) -> Parser<'a> {
    Parser {
      data: data.as_bytes(),
      pos: 0,
    }
  }

  #[must_use]
  fn lookahead_char(&self, ch: u8) -> bool {
    match { ::core::primitive::bool::then_some(self.pos < self.data.len(), ()) } {
      ::core::option::Option::Some(()) => self.data[self.pos] == ch,
      ::core::option::Option::None => false,
    }
  }

  fn advance(&mut self) -> Result<u8> {
    match self.data.get(self.pos) {
      Some(&chr) => {
        self.pos += 1;
        Ok(chr)
      }
      None => Err(()),
    }
  }

  fn try_do<F, T>(&mut self, f: F) -> Option<T>
  where
    F: FnOnce(&mut Parser<'a>) -> Result<T>,
  {
    let pos = self.pos;

    match f(self) {
      Ok(res) => Some(res),
      Err(()) => {
        self.pos = pos;
        None
      }
    }
  }

  fn accept_eof(&mut self) -> Result<()> {
    match { ::core::primitive::bool::then_some(self.data.len() == self.pos, ()) } {
      ::core::option::Option::Some(()) => Ok(()),
      ::core::option::Option::None => Err(()),
    }
  }

  fn until_eof<F, T>(&mut self, f: F) -> Result<T>
  where
    F: FnOnce(&mut Parser<'a>) -> Result<T>,
  {
    let res = f(self)?;
    self.accept_eof()?;
    Ok(res)
  }

  fn accept_char(&mut self, chr: u8) -> Result<()> {
    let checked_value = self.advance()?;

    match { ::core::primitive::bool::then_some(checked_value == chr, ()) } {
      ::core::option::Option::Some(()) => Ok(()),
      ::core::option::Option::None => Err(()),
    }
  }

  fn accept_str(&mut self, string: &[u8]) -> Result<()> {
    for byte in string.iter() {
      self.accept_char(*byte)?;
    }

    Ok(())
  }

  fn accept_digit(&mut self, hex: bool) -> Result<u8> {
    let digit = self.advance()?;

    match { ::core::primitive::bool::then_some(digit.is_ascii_digit(), ()) } {
      ::core::option::Option::Some(()) => Ok(digit - b'0'),
      ::core::option::Option::None => {
        match { ::core::primitive::bool::then_some(hex && (b'a'..=b'f').contains(&digit), ()) } {
          ::core::option::Option::Some(()) => Ok(digit - b'a' + 10),
          ::core::option::Option::None => match {
            ::core::primitive::bool::then_some(hex && (b'A'..=b'F').contains(&digit), ())
          } {
            ::core::option::Option::Some(()) => Ok(digit - b'A' + 10),
            ::core::option::Option::None => Err(()),
          },
        }
      }
    }
  }

  fn accept_number(&mut self, max_digits: usize, max_value: u32, hex: bool) -> Result<u32> {
    let checked_value = self.accept_digit(hex)?;
    let mut value = <u32 as ::core::convert::From<::core::primitive::u8>>::from(checked_value);

    for _ in 1..max_digits {
      match self.try_do(|p| p.accept_digit(hex)) {
        Some(digit) => {
          value *= match ::core::primitive::bool::then_some(hex, ()) {
            ::core::option::Option::Some(()) => 16,
            ::core::option::Option::None => 10,
          };
          value += <u32 as ::core::convert::From<::core::primitive::u8>>::from(digit);
        }
        None => break,
      }
    }

    match {
      let _explicit_ordering = ::core::cmp::Ord::cmp(
        &::core::convert::identity(value),
        &::core::convert::identity(max_value),
      );
      _explicit_ordering
    } {
      ::core::cmp::Ordering::Less => Ok(value),
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => Err(()),
    }
  }

  fn accept_mac_joined_with(&mut self, separator: u8) -> Result<EthernetAddress> {
    let mut octets = [0u8; 6];

    for (n, octet) in octets.iter_mut().enumerate() {
      let checked_value = self.accept_number(2, 0x100, true)?;

      *octet = checked_value as u8;
      match n {
        5 => {}
        _ => {
          self.accept_char(separator)?;
        }
      }
    }

    Ok(EthernetAddress(octets))
  }

  fn accept_mac(&mut self) -> Result<EthernetAddress> {
    match self.try_do(|p| p.accept_mac_joined_with(b'-')) {
      Some(mac) => {
        return Ok(mac);
      }
      ::core::option::Option::None => {}
    }

    match self.try_do(|p| p.accept_mac_joined_with(b':')) {
      Some(mac) => {
        return Ok(mac);
      }
      ::core::option::Option::None => {}
    }

    Err(())
  }

  fn accept_ipv4_mapped_ipv6_part(&mut self, parts: &mut [u16], idx: &mut usize) -> Result<()> {
    let octets = self.accept_ipv4_octets()?;

    parts[*idx] = ::core::primitive::u16::wrapping_shl(
      <u16 as ::core::convert::From<::core::primitive::u8>>::from(match octets {
        [_explicit_element, ..] => _explicit_element,
      }),
      8_u32,
    ) | <u16 as ::core::convert::From<::core::primitive::u8>>::from(match octets {
      [_, _explicit_element, ..] => _explicit_element,
    });
    *idx += 1;
    parts[*idx] = ::core::primitive::u16::wrapping_shl(
      <u16 as ::core::convert::From<::core::primitive::u8>>::from(match octets {
        [_, _, _explicit_element, ..] => _explicit_element,
      }),
      8_u32,
    ) | <u16 as ::core::convert::From<::core::primitive::u8>>::from(match octets {
      [_, _, _, _explicit_element, ..] => _explicit_element,
    });
    *idx += 1;

    Ok(())
  }

  fn accept_ipv6_part(
    &mut self,
    (head, tail): (&mut [u16; 8], &mut [u16; 6]),
    (head_idx, tail_idx): (&mut usize, &mut usize),
    mut use_tail: bool,
  ) -> Result<()> {
    let double_colon = match self.try_do(|p| p.accept_str(b"::")) {
      Some(_) if !use_tail && *head_idx < 7 => {
        use_tail = true;
        true
      }
      Some(_) => {
        return Err(());
      }
      None => {
        match {
          ::core::primitive::bool::then_some(*head_idx != 0 || use_tail && *tail_idx != 0, ())
        } {
          ::core::option::Option::Some(()) => {
            self.accept_char(b':')?;
          }
          ::core::option::Option::None => {}
        }

        false
      }
    };

    match self.try_do(|p| p.accept_number(4, 0x10000, true)) {
      Some(part) if !use_tail && *head_idx < 8 => {
        head[*head_idx] = part as u16;
        *head_idx += 1;

        match {
          ::core::primitive::bool::then_some(
            *head_idx == 6 && head[0..*head_idx] == [0, 0, 0, 0, 0, 0xffff],
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            self.try_do(|p| {
              p.accept_char(b':')?;
              p.accept_ipv4_mapped_ipv6_part(head, head_idx)
            });
          }
          ::core::option::Option::None => {}
        }

        Ok(())
      }
      Some(part) if *tail_idx < 6 => {
        tail[*tail_idx] = part as u16;
        *tail_idx += 1;

        match {
          ::core::primitive::bool::then_some(
            *tail_idx == 1
              && (match tail {
                &mut [_explicit_element, ..] => _explicit_element,
              }) == 0xffff
              && head[0..8] == [0, 0, 0, 0, 0, 0, 0, 0],
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            self.try_do(|p| {
              p.accept_char(b':')?;
              p.accept_ipv4_mapped_ipv6_part(tail, tail_idx)
            });
          }
          ::core::option::Option::None => {}
        }

        Ok(())
      }
      Some(_) => Err(()),
      None if double_colon => Ok(()),
      None => Err(()),
    }?;

    match { ::core::primitive::bool::then_some(*head_idx + *tail_idx > 8, ()) } {
      ::core::option::Option::Some(()) => Err(()),
      ::core::option::Option::None => {
        match { ::core::primitive::bool::then_some(!self.lookahead_char(b':'), ()) } {
          ::core::option::Option::Some(()) => {
            match { ::core::primitive::bool::then_some(*head_idx < 8 && !use_tail, ()) } {
              ::core::option::Option::Some(()) => {
                return Err(());
              }
              ::core::option::Option::None => {}
            }

            Ok(())
          }
          ::core::option::Option::None => {
            self.accept_ipv6_part((head, tail), (head_idx, tail_idx), use_tail)
          }
        }
      }
    }
  }

  fn accept_ipv6(&mut self) -> Result<InternetProtocolVersion6Address> {
    let (mut addr, mut tail) = ([0u16; 8], [0u16; 6]);
    let (mut head_idx, mut tail_idx) = (0, 0);

    self.accept_ipv6_part(
      (&mut addr, &mut tail),
      (&mut head_idx, &mut tail_idx),
      false,
    )?;

    addr[8 - tail_idx..].copy_from_slice(&tail[..tail_idx]);

    Ok(InternetProtocolVersion6Address::from(addr))
  }

  fn accept_ipv4_octets(&mut self) -> Result<[u8; 4]> {
    let mut octets = [0u8; 4];

    for (n, octet) in octets.iter_mut().enumerate() {
      let checked_value = self.accept_number(3, 0x100, false)?;

      *octet = checked_value as u8;
      match n {
        3 => {}
        _ => {
          self.accept_char(b'.')?;
        }
      }
    }

    Ok(octets)
  }

  fn accept_ipv4(&mut self) -> Result<InternetProtocolVersion4Address> {
    let octets = self.accept_ipv4_octets()?;
    Ok(InternetProtocolVersion4Address::from_octets(octets))
  }

  fn accept_ip(&mut self) -> Result<InternetAddress> {
    #[allow(clippy::single_match)]
    match self.try_do(|p| p.accept_ipv4()) {
      Some(internet_protocol_version_4) => {
        return Ok(InternetAddress::InternetProtocolVersion4(
          internet_protocol_version_4,
        ));
      }
      None => (),
    }

    #[allow(clippy::single_match)]
    match self.try_do(|p| p.accept_ipv6()) {
      Some(internet_protocol_version_6) => {
        return Ok(InternetAddress::InternetProtocolVersion6(
          internet_protocol_version_6,
        ));
      }
      None => (),
    }

    Err(())
  }

  fn accept_ipv4_endpoint(&mut self) -> Result<InternetEndpoint> {
    let internet_protocol = self.accept_ipv4()?;

    let port = match { ::core::primitive::bool::then_some(self.accept_eof().is_ok(), ()) } {
      ::core::option::Option::Some(()) => 0,
      ::core::option::Option::None => {
        self.accept_char(b':')?;
        self.accept_number(5, 65535, false)?
      }
    };

    Ok(InternetEndpoint {
      addr: InternetAddress::InternetProtocolVersion4(internet_protocol),
      port: port as u16,
    })
  }

  fn accept_ipv6_endpoint(&mut self) -> Result<InternetEndpoint> {
    match { ::core::primitive::bool::then_some(self.lookahead_char(b'['), ()) } {
      ::core::option::Option::Some(()) => {
        self.accept_char(b'[')?;
        let internet_protocol = self.accept_ipv6()?;
        self.accept_char(b']')?;
        self.accept_char(b':')?;
        let port = self.accept_number(5, 65535, false)?;

        Ok(InternetEndpoint {
          addr: InternetAddress::InternetProtocolVersion6(internet_protocol),
          port: port as u16,
        })
      }
      ::core::option::Option::None => {
        let internet_protocol = self.accept_ipv6()?;
        Ok(InternetEndpoint {
          addr: InternetAddress::InternetProtocolVersion6(internet_protocol),
          port: 0,
        })
      }
    }
  }

  fn accept_ip_endpoint(&mut self) -> Result<InternetEndpoint> {
    #[allow(clippy::single_match)]
    match self.try_do(|p| p.accept_ipv4_endpoint()) {
      Some(internet_protocol_version_4) => return Ok(internet_protocol_version_4),
      None => (),
    }

    #[allow(clippy::single_match)]
    match self.try_do(|p| p.accept_ipv6_endpoint()) {
      Some(internet_protocol_version_6) => return Ok(internet_protocol_version_6),
      None => (),
    }

    Err(())
  }
}

impl FromStr for EthernetAddress {
  type Err = ();

  /// Parse a string representation of an Ethernet address.
  fn from_str(s: &str) -> Result<EthernetAddress> {
    Parser::new(s).until_eof(|p| p.accept_mac())
  }
}

impl FromStr for InternetAddress {
  type Err = ();

  /// Parse a string representation of an IP address.
  fn from_str(s: &str) -> Result<InternetAddress> {
    Parser::new(s).until_eof(|p| p.accept_ip())
  }
}

impl FromStr for InternetProtocolVersion4Subnet {
  type Err = ();

  /// Parse a string representation of an IPv4 CIDR.
  fn from_str(s: &str) -> Result<InternetProtocolVersion4Subnet> {
    Parser::new(s).until_eof(|p| {
      let internet_protocol = p.accept_ipv4()?;
      p.accept_char(b'/')?;
      let checked_value = p.accept_number(2, 33, false)?;
      let prefix_len = checked_value as u8;
      Ok(InternetProtocolVersion4Subnet::new(
        internet_protocol,
        prefix_len,
      ))
    })
  }
}

impl FromStr for InternetProtocolVersion6Subnet {
  type Err = ();

  /// Parse a string representation of an IPv6 CIDR.
  fn from_str(s: &str) -> Result<InternetProtocolVersion6Subnet> {
    Parser::new(s).until_eof(|p| {
      let internet_protocol = p.accept_ipv6()?;
      p.accept_char(b'/')?;
      let checked_value = p.accept_number(3, 129, false)?;
      let prefix_len = checked_value as u8;
      Ok(InternetProtocolVersion6Subnet::new(
        internet_protocol,
        prefix_len,
      ))
    })
  }
}

impl FromStr for InternetSubnet {
  type Err = ();

  /// Parse a string representation of an IP CIDR.
  fn from_str(s: &str) -> Result<InternetSubnet> {
    #[allow(clippy::single_match)]
    match InternetProtocolVersion4Subnet::from_str(s) {
      Ok(cidr) => return Ok(InternetSubnet::InternetProtocolVersion4(cidr)),
      Err(_) => (),
    }

    #[allow(clippy::single_match)]
    match InternetProtocolVersion6Subnet::from_str(s) {
      Ok(cidr) => return Ok(InternetSubnet::InternetProtocolVersion6(cidr)),
      Err(_) => (),
    }

    Err(())
  }
}

impl FromStr for InternetEndpoint {
  type Err = ();

  fn from_str(s: &str) -> Result<InternetEndpoint> {
    Parser::new(s).until_eof(|p| p.accept_ip_endpoint())
  }
}

#[cfg(test)]
mod test {
  use super::*;

  macro_rules! check_cidr_test_array {
    ($tests:expr, $from_str:path, $variant:path) => {
      for &(s, cidr) in &$tests {
        assert_eq!($from_str(s), cidr);
        assert_eq!(InternetSubnet::from_str(s), cidr.map($variant));

        if let Ok(cidr) = cidr {
          assert_eq!($from_str(&format!("{}", cidr)), Ok(cidr));
          assert_eq!(
            InternetSubnet::from_str(&format!("{}", cidr)),
            Ok($variant(cidr))
          );
        }
      }
    };
  }

  #[test]
  fn test_mac() {
    assert_eq!(EthernetAddress::from_str(""), Err(()));
    assert_eq!(
      EthernetAddress::from_str("02:00:00:00:00:00"),
      Ok(EthernetAddress([0x02, 0x00, 0x00, 0x00, 0x00, 0x00]))
    );
    assert_eq!(
      EthernetAddress::from_str("01:23:45:67:89:ab"),
      Ok(EthernetAddress([0x01, 0x23, 0x45, 0x67, 0x89, 0xab]))
    );
    assert_eq!(
      EthernetAddress::from_str("cd:ef:10:00:00:00"),
      Ok(EthernetAddress([0xcd, 0xef, 0x10, 0x00, 0x00, 0x00]))
    );
    assert_eq!(
      EthernetAddress::from_str("00:00:00:ab:cd:ef"),
      Ok(EthernetAddress([0x00, 0x00, 0x00, 0xab, 0xcd, 0xef]))
    );
    assert_eq!(
      EthernetAddress::from_str("00-00-00-ab-cd-ef"),
      Ok(EthernetAddress([0x00, 0x00, 0x00, 0xab, 0xcd, 0xef]))
    );
    assert_eq!(
      EthernetAddress::from_str("AB-CD-EF-00-00-00"),
      Ok(EthernetAddress([0xab, 0xcd, 0xef, 0x00, 0x00, 0x00]))
    );
    assert_eq!(EthernetAddress::from_str("100:00:00:00:00:00"), Err(()));
    assert_eq!(EthernetAddress::from_str("002:00:00:00:00:00"), Err(()));
    assert_eq!(EthernetAddress::from_str("02:00:00:00:00:000"), Err(()));
    assert_eq!(EthernetAddress::from_str("02:00:00:00:00:0x"), Err(()));
  }

  #[test]
  fn test_ip_ipv4() {
    assert_eq!(InternetAddress::from_str(""), Err(()));
    assert_eq!(
      InternetAddress::from_str("1.2.3.4"),
      Ok(InternetAddress::InternetProtocolVersion4(
        InternetProtocolVersion4Address::new(1, 2, 3, 4)
      ))
    );
    assert_eq!(InternetAddress::from_str("x"), Err(()));
  }

  #[test]
  fn test_ip_ipv6() {
    assert_eq!(InternetAddress::from_str(""), Err(()));
    assert_eq!(
      InternetAddress::from_str("fe80::1"),
      Ok(InternetAddress::InternetProtocolVersion6(
        InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)
      ))
    );
    assert_eq!(InternetAddress::from_str("x"), Err(()));
  }

  #[test]
  fn test_cidr_ipv4() {
    let tests = [
      (
        "127.0.0.1/8",
        Ok(InternetProtocolVersion4Subnet::new(
          InternetProtocolVersion4Address::new(127, 0, 0, 1),
          8u8,
        )),
      ),
      (
        "192.168.1.1/24",
        Ok(InternetProtocolVersion4Subnet::new(
          InternetProtocolVersion4Address::new(192, 168, 1, 1),
          24u8,
        )),
      ),
      (
        "8.8.8.8/32",
        Ok(InternetProtocolVersion4Subnet::new(
          InternetProtocolVersion4Address::new(8, 8, 8, 8),
          32u8,
        )),
      ),
      (
        "8.8.8.8/0",
        Ok(InternetProtocolVersion4Subnet::new(
          InternetProtocolVersion4Address::new(8, 8, 8, 8),
          0u8,
        )),
      ),
      ("", Err(())),
      ("1", Err(())),
      ("127.0.0.1", Err(())),
      ("127.0.0.1/", Err(())),
      ("127.0.0.1/33", Err(())),
      ("127.0.0.1/111", Err(())),
      ("/32", Err(())),
    ];

    check_cidr_test_array!(
      tests,
      InternetProtocolVersion4Subnet::from_str,
      InternetSubnet::InternetProtocolVersion4
    );
  }

  #[test]
  fn test_cidr_ipv6() {
    let tests = [
      (
        "fe80::1/64",
        Ok(InternetProtocolVersion6Subnet::new(
          InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
          64u8,
        )),
      ),
      (
        "fe80::/64",
        Ok(InternetProtocolVersion6Subnet::new(
          InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 0),
          64u8,
        )),
      ),
      (
        "::1/128",
        Ok(InternetProtocolVersion6Subnet::new(
          InternetProtocolVersion6Address::LOCALHOST,
          128u8,
        )),
      ),
      (
        "::/128",
        Ok(InternetProtocolVersion6Subnet::new(
          InternetProtocolVersion6Address::UNSPECIFIED,
          128u8,
        )),
      ),
      (
        "fe80:0:0:0:0:0:0:1/64",
        Ok(InternetProtocolVersion6Subnet::new(
          InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
          64u8,
        )),
      ),
      ("fe80:0:0:0:0:0:0:1|64", Err(())),
      ("fe80::|64", Err(())),
      ("fe80::1::/64", Err(())),
    ];
    check_cidr_test_array!(
      tests,
      InternetProtocolVersion6Subnet::from_str,
      InternetSubnet::InternetProtocolVersion6
    );
  }

  #[test]
  fn test_endpoint_ipv4() {
    assert_eq!(InternetEndpoint::from_str(""), Err(()));
    assert_eq!(InternetEndpoint::from_str("x"), Err(()));
    assert_eq!(
      InternetEndpoint::from_str("127.0.0.1"),
      Ok(InternetEndpoint {
        addr: InternetAddress::v4(127, 0, 0, 1),
        port: 0
      })
    );
    assert_eq!(
      InternetEndpoint::from_str("127.0.0.1:12345"),
      Ok(InternetEndpoint {
        addr: InternetAddress::v4(127, 0, 0, 1),
        port: 12345
      })
    );
  }

  #[test]
  fn test_endpoint_ipv6() {
    assert_eq!(InternetEndpoint::from_str(""), Err(()));
    assert_eq!(InternetEndpoint::from_str("x"), Err(()));
    assert_eq!(
      InternetEndpoint::from_str("fe80::1"),
      Ok(InternetEndpoint {
        addr: InternetAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 1),
        port: 0
      })
    );
    assert_eq!(
      InternetEndpoint::from_str("[fe80::1]:12345"),
      Ok(InternetEndpoint {
        addr: InternetAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 1),
        port: 12345
      })
    );
    assert_eq!(
      InternetEndpoint::from_str("[::]:12345"),
      Ok(InternetEndpoint {
        addr: InternetAddress::v6(0, 0, 0, 0, 0, 0, 0, 0),
        port: 12345
      })
    );
  }
}
