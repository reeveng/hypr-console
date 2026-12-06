use console_core_fixed_capacity_vectors::FixedVec;

use crate::capacity::INTERFACE_ROUTE_CAPACITY;
use crate::time::Instant;
use crate::wire::{InternetAddress, InternetSubnet};
use crate::wire::{InternetProtocolVersion4Address, InternetProtocolVersion4Subnet};
use crate::wire::{InternetProtocolVersion6Address, InternetProtocolVersion6Subnet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteTableFull;

impl core::fmt::Display for RouteTableFull {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(f, "Route table full")
  }
}

impl core::error::Error for RouteTableFull {}

/// A prefix of addresses that should be routed via a router
#[derive(Debug, Clone, Copy)]
pub struct Route {
  pub cidr: InternetSubnet,
  pub via_router: InternetAddress,
  /// `None` means "forever".
  pub preferred_until: Option<Instant>,
  /// `None` means "forever".
  pub expires_at: Option<Instant>,
}

const IPV4_DEFAULT: InternetSubnet = InternetSubnet::InternetProtocolVersion4(
  InternetProtocolVersion4Subnet::new(InternetProtocolVersion4Address::new(0, 0, 0, 0), 0),
);
const IPV6_DEFAULT: InternetSubnet =
  InternetSubnet::InternetProtocolVersion6(InternetProtocolVersion6Subnet::new(
    InternetProtocolVersion6Address::new(0, 0, 0, 0, 0, 0, 0, 0),
    0,
  ));

impl Route {
  /// Returns a route to 0.0.0.0/0 via the `gateway`, with no expiry.
  #[must_use]
  pub fn new_ipv4_gateway(gateway: InternetProtocolVersion4Address) -> Route {
    Route {
      cidr: IPV4_DEFAULT,
      via_router: <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(
        gateway,
      ),
      preferred_until: None,
      expires_at: None,
    }
  }

  /// Returns a route to ::/0 via the `gateway`, with no expiry.
  #[must_use]
  pub fn new_ipv6_gateway(gateway: InternetProtocolVersion6Address) -> Route {
    Route {
      cidr: IPV6_DEFAULT,
      via_router: <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(
        gateway,
      ),
      preferred_until: None,
      expires_at: None,
    }
  }

  /// Returns `true` if the route is a default route for IPv6.
  #[must_use]
  pub fn is_ipv6_gateway(&self) -> bool {
    self.cidr == IPV6_DEFAULT
  }

  /// Returns `true` if the route is a default route for IPv4.
  #[must_use]
  pub fn is_ipv4_gateway(&self) -> bool {
    self.cidr == IPV4_DEFAULT
  }
}

/// A routing table.
#[derive(Debug)]
pub struct Routes {
  storage: FixedVec<Route, INTERFACE_ROUTE_CAPACITY>,
}

impl Routes {
  /// Creates a new empty routing table.
  #[must_use]
  pub fn new() -> Self {
    Self {
      storage: FixedVec::new(),
    }
  }

  /// Update the routes of this node.
  pub fn update<F: FnOnce(&mut FixedVec<Route, INTERFACE_ROUTE_CAPACITY>)>(&mut self, f: F) {
    f(&mut self.storage);
  }

  /// Add a default internet_protocol_version_4 gateway (ie. "internet_protocol route add 0.0.0.0/0 via `gateway`").
  ///
  /// On success, returns the previous default route, if any.
  pub fn add_default_ipv4_route(
    &mut self,
    gateway: InternetProtocolVersion4Address,
  ) -> Result<Option<Route>, RouteTableFull> {
    let old = self.remove_default_ipv4_route();
    self
      .storage
      .try_push(Route::new_ipv4_gateway(gateway))
      .map_err(|_| RouteTableFull)?;
    Ok(old)
  }

  /// Add a default internet_protocol_version_6 gateway (ie. "internet_protocol -6 route add ::/0 via `gateway`").
  ///
  /// On success, returns the previous default route, if any.
  pub fn add_default_ipv6_route(
    &mut self,
    gateway: InternetProtocolVersion6Address,
  ) -> Result<Option<Route>, RouteTableFull> {
    let old = self.remove_default_ipv6_route();
    self
      .storage
      .try_push(Route::new_ipv6_gateway(gateway))
      .map_err(|_| RouteTableFull)?;
    Ok(old)
  }

  /// Returns the internet_protocol_version_4 default route if there is one in the route table.
  #[must_use]
  pub fn get_default_ipv4_route(&self) -> Option<Route> {
    self.storage.iter().find(|r| r.is_ipv4_gateway()).copied()
  }

  /// Returns the internet_protocol_version_6 default route if there is one in the route table.
  #[must_use]
  pub fn get_default_ipv6_route(&self) -> Option<Route> {
    self.storage.iter().find(|r| r.is_ipv6_gateway()).copied()
  }

  /// Remove the default internet_protocol_version_4 gateway
  ///
  /// On success, returns the previous default route, if any.
  pub fn remove_default_ipv4_route(&mut self) -> Option<Route> {
    if let Some((i, _)) = self
      .storage
      .iter()
      .enumerate()
      .find(|(_, r)| r.is_ipv4_gateway())
    {
      {
        self.storage[i..].rotate_left(1);
        self.storage.pop()
      }
    } else {
      None
    }
  }

  /// Remove the default internet_protocol_version_6 gateway
  ///
  /// On success, returns the previous default route, if any.
  pub fn remove_default_ipv6_route(&mut self) -> Option<Route> {
    if let Some((i, _)) = self
      .storage
      .iter()
      .enumerate()
      .find(|(_, r)| r.is_ipv6_gateway())
    {
      {
        self.storage[i..].rotate_left(1);
        self.storage.pop()
      }
    } else {
      None
    }
  }

  #[must_use]
  pub(crate) fn lookup(
    &self,
    addr: &InternetAddress,
    timestamp: Instant,
  ) -> Option<InternetAddress> {
    assert!(addr.is_unicast());

    self
      .storage
      .iter()
      .filter(|route| {
        if let Some(expires_at) = route.expires_at
          && timestamp > expires_at
        {
          return false;
        }

        route.cidr.contains_addr(addr)
      })
      .max_by_key(|route| route.cidr.prefix_len())
      .map(|route| route.via_router)
  }
}

#[cfg(test)]
mod test {
  use super::*;

  mod mock {
    use super::super::*;
    pub const ADDR_1A: InternetProtocolVersion6Address =
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 2, 0, 0, 0, 1);
    pub const ADDR_1B: InternetProtocolVersion6Address =
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 2, 0, 0, 0, 13);
    pub const ADDR_1C: InternetProtocolVersion6Address =
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 2, 0, 0, 0, 42);

    #[must_use]
    pub fn cidr_1() -> InternetProtocolVersion6Subnet {
      InternetProtocolVersion6Subnet::new(
        InternetProtocolVersion6Address::new(0xfe80, 0, 0, 2, 0, 0, 0, 0),
        64,
      )
    }

    pub const ADDR_2A: InternetProtocolVersion6Address =
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0x3364, 0, 0, 0, 1);
    pub const ADDR_2B: InternetProtocolVersion6Address =
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0x3364, 0, 0, 0, 21);

    #[must_use]
    pub fn cidr_2() -> InternetProtocolVersion6Subnet {
      InternetProtocolVersion6Subnet::new(
        InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0x3364, 0, 0, 0, 0),
        64,
      )
    }
  }

  use self::mock::*;

  #[test]
  fn test_fill() {
    let mut routes = Routes::new();

    assert_eq!(
      routes.lookup(&ADDR_1A.into(), Instant::from_millis(0)),
      None
    );
    assert_eq!(
      routes.lookup(&ADDR_1B.into(), Instant::from_millis(0)),
      None
    );
    assert_eq!(
      routes.lookup(&ADDR_1C.into(), Instant::from_millis(0)),
      None
    );
    assert_eq!(
      routes.lookup(&ADDR_2A.into(), Instant::from_millis(0)),
      None
    );
    assert_eq!(
      routes.lookup(&ADDR_2B.into(), Instant::from_millis(0)),
      None
    );

    let route = Route {
      cidr: <crate::wire::internet_protocol::Cidr as ::core::convert::From<
        crate::wire::internet_protocol_version_6::Cidr,
      >>::from(cidr_1()),
      via_router: ADDR_1A.into(),
      preferred_until: None,
      expires_at: None,
    };
    routes.update(|storage| {
      storage.try_push(route).unwrap();
    });

    assert_eq!(
      routes.lookup(&ADDR_1A.into(), Instant::from_millis(0)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_1B.into(), Instant::from_millis(0)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_1C.into(), Instant::from_millis(0)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_2A.into(), Instant::from_millis(0)),
      None
    );
    assert_eq!(
      routes.lookup(&ADDR_2B.into(), Instant::from_millis(0)),
      None
    );

    let route2 = Route {
      cidr: <crate::wire::internet_protocol::Cidr as ::core::convert::From<
        crate::wire::internet_protocol_version_6::Cidr,
      >>::from(cidr_2()),
      via_router: ADDR_2A.into(),
      preferred_until: Some(Instant::from_millis(10)),
      expires_at: Some(Instant::from_millis(10)),
    };
    routes.update(|storage| {
      storage.try_push(route2).unwrap();
    });

    assert_eq!(
      routes.lookup(&ADDR_1A.into(), Instant::from_millis(0)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_1B.into(), Instant::from_millis(0)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_1C.into(), Instant::from_millis(0)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_2A.into(), Instant::from_millis(0)),
      Some(ADDR_2A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_2B.into(), Instant::from_millis(0)),
      Some(ADDR_2A.into())
    );

    assert_eq!(
      routes.lookup(&ADDR_1A.into(), Instant::from_millis(10)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_1B.into(), Instant::from_millis(10)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_1C.into(), Instant::from_millis(10)),
      Some(ADDR_1A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_2A.into(), Instant::from_millis(10)),
      Some(ADDR_2A.into())
    );
    assert_eq!(
      routes.lookup(&ADDR_2B.into(), Instant::from_millis(10)),
      Some(ADDR_2A.into())
    );
  }
}
