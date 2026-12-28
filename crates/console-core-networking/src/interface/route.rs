use console_core_fixed_capacity_vectors::FixedVec;
use console_core_iteration::reject::*;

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

#[derive(Debug, Clone, Copy)]
pub struct Route {
  pub cidr: InternetSubnet,
  pub via_router: InternetAddress,
  pub preferred_until: Option<Instant>,
  pub expires_at: Option<Instant>,
}

const IPV4_DEFAULT: InternetSubnet = InternetSubnet::InternetProtocolVersion4({
  let Ok(explicit_value) =
    InternetProtocolVersion4Subnet::new(InternetProtocolVersion4Address::new(0, 0, 0, 0), 0);
  explicit_value
});
const IPV6_DEFAULT: InternetSubnet = InternetSubnet::InternetProtocolVersion6({
  let Ok(explicit_value) = InternetProtocolVersion6Subnet::new(
    InternetProtocolVersion6Address::new(0, 0, 0, 0, 0, 0, 0, 0),
    0,
  );
  explicit_value
});

impl Route {
  pub fn new_ipv4_gateway(
    gateway: InternetProtocolVersion4Address,
  ) -> core::result::Result<Route, console_core_never::Never> {
    Ok(Route {
      cidr: IPV4_DEFAULT,
      via_router: Into::<crate::wire::InternetAddress>::into(gateway),
      preferred_until: None,
      expires_at: None,
    })
  }

  pub fn new_ipv6_gateway(
    gateway: InternetProtocolVersion6Address,
  ) -> core::result::Result<Route, console_core_never::Never> {
    Ok(Route {
      cidr: IPV6_DEFAULT,
      via_router: Into::<crate::wire::InternetAddress>::into(gateway),
      preferred_until: None,
      expires_at: None,
    })
  }

  pub fn is_ipv6_gateway(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Gateway, console_core_never::Never> {
    Ok(crate::explicit_answers::Gateway::from(
      self.cidr == IPV6_DEFAULT,
    ))
  }

  pub fn is_ipv4_gateway(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Gateway, console_core_never::Never> {
    Ok(crate::explicit_answers::Gateway::from(
      self.cidr == IPV4_DEFAULT,
    ))
  }
}

#[derive(Debug)]
pub struct Routes {
  storage: FixedVec<Route, INTERFACE_ROUTE_CAPACITY>,
}

impl Routes {
  pub fn new() -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      storage: FixedVec::new(),
    })
  }

  pub fn update<F: FnOnce(&mut FixedVec<Route, INTERFACE_ROUTE_CAPACITY>)>(
    &mut self,
    f: F,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      f(&mut self.storage);
    };

    Ok(())
  }

  pub fn add_default_ipv4_route(
    &mut self,
    gateway: InternetProtocolVersion4Address,
  ) -> Result<Option<Route>, RouteTableFull> {
    let Ok(old) = self.remove_default_ipv4_route();
    let Ok(route) = Route::new_ipv4_gateway(gateway);
    self.storage.try_push(route).map_err(|_| RouteTableFull)?;
    Ok(old)
  }

  pub fn add_default_ipv6_route(
    &mut self,
    gateway: InternetProtocolVersion6Address,
  ) -> Result<Option<Route>, RouteTableFull> {
    let Ok(old) = self.remove_default_ipv6_route();
    let Ok(route) = Route::new_ipv6_gateway(gateway);
    self.storage.try_push(route).map_err(|_| RouteTableFull)?;
    Ok(old)
  }

  pub fn get_default_ipv4_route(
    &self,
  ) -> core::result::Result<Option<Route>, console_core_never::Never> {
    Ok(
      self
        .storage
        .iter()
        .find(|r| {
          let Ok(is_ipv4_gateway) = r.is_ipv4_gateway();

          matches!(is_ipv4_gateway, crate::explicit_answers::Gateway::Default)
        })
        .copied(),
    )
  }

  pub fn get_default_ipv6_route(
    &self,
  ) -> core::result::Result<Option<Route>, console_core_never::Never> {
    Ok(
      self
        .storage
        .iter()
        .find(|r| {
          let Ok(is_ipv6_gateway) = r.is_ipv6_gateway();

          matches!(is_ipv6_gateway, crate::explicit_answers::Gateway::Default)
        })
        .copied(),
    )
  }

  pub fn remove_default_ipv4_route(
    &mut self,
  ) -> core::result::Result<Option<Route>, console_core_never::Never> {
    Ok(
      match self.storage.iter().enumerate().find(|(_, r)| {
        let Ok(is_ipv4_gateway) = r.is_ipv4_gateway();

        matches!(is_ipv4_gateway, crate::explicit_answers::Gateway::Default)
      }) {
        Some((i, _)) => {
          match self.storage.get_mut(i..) {
            Some(routes) => routes.rotate_left(1),
            None => return Ok(None),
          }

          self.storage.pop()
        }
        None => None,
      },
    )
  }

  pub fn remove_default_ipv6_route(
    &mut self,
  ) -> core::result::Result<Option<Route>, console_core_never::Never> {
    Ok(
      match self.storage.iter().enumerate().find(|(_, r)| {
        let Ok(is_ipv6_gateway) = r.is_ipv6_gateway();

        matches!(is_ipv6_gateway, crate::explicit_answers::Gateway::Default)
      }) {
        Some((i, _)) => {
          match self.storage.get_mut(i..) {
            Some(routes) => routes.rotate_left(1),
            None => return Ok(None),
          }

          self.storage.pop()
        }
        None => None,
      },
    )
  }

  pub(crate) fn lookup(
    &self,
    addr: &InternetAddress,
    timestamp: Instant,
  ) -> core::result::Result<Option<InternetAddress>, console_core_never::Never> {
    let Ok(is_unicast) = addr.is_unicast();

    match is_unicast {
      crate::explicit_answers::Unicast::Unicast => {}
      crate::explicit_answers::Unicast::Other => return Ok(None),
    }

    Ok(
      self
        .storage
        .iter()
        .reject(|route| route.expires_at.is_some_and(|expiry| timestamp > expiry))
        .reject(|route| {
          let Ok(contains_addr) = route.cidr.contains_addr(addr);

          !matches!(
            contains_addr,
            crate::explicit_answers::Membership::Contained
          )
        })
        .max_by_key(|route| {
          let Ok(prefix_len) = route.cidr.prefix_len();

          prefix_len
        })
        .map(|route| route.via_router),
    )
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

    pub fn cidr_1()
    -> core::result::Result<InternetProtocolVersion6Subnet, console_core_never::Never> {
      let Ok(internet_protocol_version6subnet) = InternetProtocolVersion6Subnet::new(
        InternetProtocolVersion6Address::new(0xfe80, 0, 0, 2, 0, 0, 0, 0),
        64,
      );

      Ok(internet_protocol_version6subnet)
    }

    pub const ADDR_2A: InternetProtocolVersion6Address =
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0x3364, 0, 0, 0, 1);
    pub const ADDR_2B: InternetProtocolVersion6Address =
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0x3364, 0, 0, 0, 21);

    pub fn cidr_2()
    -> core::result::Result<InternetProtocolVersion6Subnet, console_core_never::Never> {
      let Ok(internet_protocol_version6subnet) = InternetProtocolVersion6Subnet::new(
        InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0x3364, 0, 0, 0, 0),
        64,
      );

      Ok(internet_protocol_version6subnet)
    }
  }

  use self::mock::*;

  #[test]
  fn test_fill() {
    let Ok(mut routes) = Routes::new();

    let first = InternetAddress::from(ADDR_1A);
    let second = InternetAddress::from(ADDR_2A);
    let Ok(expiration) = Instant::from_millis(10);
    let Ok(network_one) = cidr_1();
    let Ok(network_two) = cidr_2();

    for address in [ADDR_1A, ADDR_1B, ADDR_1C, ADDR_2A, ADDR_2B] {
      assert_eq!(
        routes.lookup(&InternetAddress::from(address), Instant::ZERO),
        Ok(None)
      );
    }

    let route = Route {
      cidr: InternetSubnet::from(network_one),
      via_router: first,
      preferred_until: None,
      expires_at: None,
    };
    let Ok(()) = routes.update(|storage| {
      assert!(matches!(storage.try_push(route), Ok(())));
    });

    for address in [ADDR_1A, ADDR_1B, ADDR_1C] {
      assert_eq!(
        routes.lookup(&InternetAddress::from(address), Instant::ZERO),
        Ok(Some(first))
      );
    }

    for address in [ADDR_2A, ADDR_2B] {
      assert_eq!(
        routes.lookup(&InternetAddress::from(address), Instant::ZERO),
        Ok(None)
      );
    }

    let other = Route {
      cidr: InternetSubnet::from(network_two),
      via_router: second,
      preferred_until: Some(expiration),
      expires_at: Some(expiration),
    };
    let Ok(()) = routes.update(|storage| {
      assert!(matches!(storage.try_push(other), Ok(())));
    });

    for now in [Instant::ZERO, expiration] {
      let Ok(()) = test_now(&routes, first, second, now);
    }

    let Ok(after_expiration) = Instant::from_millis(11);
    assert_eq!(
      routes.lookup(&InternetAddress::from(ADDR_2A), after_expiration),
      Ok(None)
    );
  }

  #[cfg(test)]
  fn test_now(
    routes: &Routes,
    first: InternetAddress,
    second: InternetAddress,
    now: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    for address in [ADDR_1A, ADDR_1B, ADDR_1C] {
      assert_eq!(
        routes.lookup(&InternetAddress::from(address), now),
        Ok(Some(first))
      );
    }

    for address in [ADDR_2A, ADDR_2B] {
      assert_eq!(
        routes.lookup(&InternetAddress::from(address), now),
        Ok(Some(second))
      );
    }

    Ok(())
  }
}
