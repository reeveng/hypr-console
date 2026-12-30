use console_core_number_conversion::FromBytes;
use core::net::{IpAddr, SocketAddr};
use core::result;
use core::str::FromStr;

use crate::wire::EthernetAddress;
use crate::wire::InternetProtocolVersion4Subnet;
use crate::wire::InternetProtocolVersion6Subnet;
use crate::wire::{InternetAddress, InternetEndpoint, InternetSubnet};

type Result<T> = result::Result<T, ()>;

fn decimal(text: &str) -> Result<u16> {
  match text.as_bytes() {
    [] => Err(()),
    digits => digits.iter().try_fold(0_u16, |n, digit| {
      let value = match digit {
        b'0'..=b'9' => digit.wrapping_sub(b'0'),
        _invalid => return Err(()),
      };
      n.checked_mul(10)
        .and_then(|base| base.checked_add(u16::from(value)))
        .ok_or(())
    }),
  }
}

impl FromStr for EthernetAddress {
  type Err = ();

  fn from_str(s: &str) -> Result<Self> {
    let separator = match crate::explicit_answers::Flag::from(s.contains('-')) {
      crate::explicit_answers::Flag::Set => '-',
      crate::explicit_answers::Flag::Clear => ':',
    };
    let mut parts = s.split(separator);
    let mut octets = [0; 6];

    for octet in &mut octets {
      let part = parts.next().ok_or(())?;

      match part.as_bytes() {
        digits @ ([_] | [_, _]) => {
          let number = u32::from_bytes_hex(digits).ok_or(())?;
          *octet = u8::try_from(number).map_err(|_out_of_range| ())?;
        }
        _bad_width => return Err(()),
      }
    }

    match parts.next() {
      None => Ok(Self(octets)),
      Some(_extra) => Err(()),
    }
  }
}

impl FromStr for InternetAddress {
  type Err = ();

  fn from_str(s: &str) -> Result<Self> {
    s.parse::<IpAddr>().map(Self::from).map_err(|_invalid| ())
  }
}

impl FromStr for InternetProtocolVersion4Subnet {
  type Err = ();

  fn from_str(s: &str) -> Result<Self> {
    let (address, prefix) = s.split_once('/').ok_or(())?;
    let addr = address.parse().map_err(|_invalid| ())?;
    let bits = decimal(prefix)?;

    match (prefix.len(), bits) {
      (1..=2, 0..=32) => {
        let width = u8::try_from(bits).map_err(|_overflow| ())?;
        let Ok(subnet) = Self::new(addr, width);
        Ok(subnet)
      }
      _invalid => Err(()),
    }
  }
}

impl FromStr for InternetProtocolVersion6Subnet {
  type Err = ();

  fn from_str(s: &str) -> Result<Self> {
    let (address, prefix) = s.split_once('/').ok_or(())?;
    let addr = address.parse().map_err(|_invalid| ())?;
    let bits = decimal(prefix)?;

    match (prefix.len(), bits) {
      (1..=3, 0..=128) => {
        let width = u8::try_from(bits).map_err(|_overflow| ())?;
        let Ok(subnet) = Self::new(addr, width);
        Ok(subnet)
      }
      _invalid => Err(()),
    }
  }
}

impl FromStr for InternetSubnet {
  type Err = ();

  fn from_str(s: &str) -> Result<Self> {
    match s.split_once(':') {
      Some(_segments) => s.parse().map(Self::InternetProtocolVersion6),
      None => s.parse().map(Self::InternetProtocolVersion4),
    }
  }
}

impl FromStr for InternetEndpoint {
  type Err = ();

  fn from_str(s: &str) -> Result<Self> {
    match s.parse::<IpAddr>() {
      Ok(ip) => Ok(Self::from((ip, 0))),
      Err(_not_bare) => match s.split_once('%') {
        Some(_unsupported_scope) => Err(()),
        None => s
          .parse::<SocketAddr>()
          .map(Self::from)
          .map_err(|_invalid| ()),
      },
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::wire::{InternetProtocolVersion4Address, InternetProtocolVersion6Address};

  #[cfg_attr(
    dylint_lib = "explicit080_macro_budget",
    allow(
      explicit080_macro_budget,
      reason = "Each table exercises both the family parser and its InternetSubnet variant including the display round trip."
    )
  )]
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
    assert_eq!(EthernetAddress::from_str("+F:00:00:00:00:00"), Err(()));
    assert_eq!(
      EthernetAddress::from_str("a:1:0:2B:ff:0"),
      Ok(EthernetAddress([10, 1, 0, 0x2b, 0xff, 0]))
    );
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
    let Ok(internet_protocol_version4subnet) = InternetProtocolVersion4Subnet::new(
      InternetProtocolVersion4Address::new(127, 0, 0, 1),
      8u8,
    );
    let tests = [
      ("127.0.0.1/8", Ok(internet_protocol_version4subnet)),
      (
        "192.168.1.1/24",
        Ok({
          let Ok(explicit_value) = InternetProtocolVersion4Subnet::new(
            InternetProtocolVersion4Address::new(192, 168, 1, 1),
            24u8,
          );
          explicit_value
        }),
      ),
      (
        "8.8.8.8/32",
        Ok({
          let Ok(explicit_value) = InternetProtocolVersion4Subnet::new(
            InternetProtocolVersion4Address::new(8, 8, 8, 8),
            32u8,
          );
          explicit_value
        }),
      ),
      (
        "8.8.8.8/0",
        Ok({
          let Ok(explicit_value) = InternetProtocolVersion4Subnet::new(
            InternetProtocolVersion4Address::new(8, 8, 8, 8),
            0u8,
          );
          explicit_value
        }),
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
    let Ok(internet_protocol_version6subnet) = InternetProtocolVersion6Subnet::new(
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
      64u8,
    );
    let tests = [
      ("fe80::1/64", Ok(internet_protocol_version6subnet)),
      (
        "fe80::/64",
        Ok({
          let Ok(explicit_value) = InternetProtocolVersion6Subnet::new(
            InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 0),
            64u8,
          );
          explicit_value
        }),
      ),
      (
        "::1/128",
        Ok({
          let Ok(explicit_value) = InternetProtocolVersion6Subnet::new(
            InternetProtocolVersion6Address::LOCALHOST,
            128u8,
          );
          explicit_value
        }),
      ),
      (
        "::/128",
        Ok({
          let Ok(explicit_value) = InternetProtocolVersion6Subnet::new(
            InternetProtocolVersion6Address::UNSPECIFIED,
            128u8,
          );
          explicit_value
        }),
      ),
      (
        "fe80:0:0:0:0:0:0:1/64",
        Ok({
          let Ok(explicit_value) = InternetProtocolVersion6Subnet::new(
            InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
            64u8,
          );
          explicit_value
        }),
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
  fn endpoints_round_trip_through_standard_socket_addresses() -> Result<()> {
    for text in [
      "192.0.2.1:65535",
      "[2001:db8::1]:443",
      "[::ffff:192.0.2.1]:0",
    ] {
      let endpoint = InternetEndpoint::from_str(text)?;
      let socket = SocketAddr::from(endpoint);
      assert_eq!(socket.to_string(), text);
      assert_eq!(endpoint.to_string(), text);
      assert_eq!(
        crate::wire::InternetListenEndpoint::from(endpoint).to_string(),
        text
      );
      assert_eq!(
        InternetEndpoint::from_str(&endpoint.to_string()),
        Ok(endpoint)
      );
    }

    Ok(())
  }

  #[test]
  fn invalid_addresses_and_unsupported_scopes_are_rejected() {
    for text in ["192.0.2.256", "192.0.02.1", "2001::db8::1"] {
      assert_eq!(InternetAddress::from_str(text), Err(()));
      assert_eq!(InternetEndpoint::from_str(text), Err(()));
    }

    for endpoint in ["192.0.2.1:65536", "[::1]:65536", "[fe80::1%4]:80"] {
      assert_eq!(InternetEndpoint::from_str(endpoint), Err(()));
    }

    assert_eq!(InternetSubnet::from_str("192.0.02.1/24"), Err(()));
  }

  #[test]
  fn test_endpoint_ipv4() {
    assert_eq!(InternetEndpoint::from_str(""), Err(()));
    assert_eq!(InternetEndpoint::from_str("x"), Err(()));
    assert_eq!(
      InternetEndpoint::from_str("127.0.0.1"),
      Ok(InternetEndpoint {
        addr: {
          let Ok(explicit_value) = InternetAddress::v4([127, 0, 0, 1]);
          explicit_value
        },
        port: 0
      })
    );
    assert_eq!(
      InternetEndpoint::from_str("127.0.0.1:12345"),
      Ok(InternetEndpoint {
        addr: {
          let Ok(explicit_value) = InternetAddress::v4([127, 0, 0, 1]);
          explicit_value
        },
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
        addr: {
          let Ok(explicit_value) = InternetAddress::v6([0xfe80, 0, 0, 0, 0, 0, 0, 1]);
          explicit_value
        },
        port: 0
      })
    );
    assert_eq!(
      InternetEndpoint::from_str("[fe80::1]:12345"),
      Ok(InternetEndpoint {
        addr: {
          let Ok(explicit_value) = InternetAddress::v6([0xfe80, 0, 0, 0, 0, 0, 0, 1]);
          explicit_value
        },
        port: 12345
      })
    );
    assert_eq!(
      InternetEndpoint::from_str("[::]:12345"),
      Ok(InternetEndpoint {
        addr: {
          let Ok(explicit_value) = InternetAddress::v6([0, 0, 0, 0, 0, 0, 0, 0]);
          explicit_value
        },
        port: 12345
      })
    );
  }
}
