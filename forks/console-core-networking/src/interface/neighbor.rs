use console_core_fixed_capacity_vectors::FixedVec;

use crate::capacity::NEIGHBOR_CACHE_CAPACITY;
use crate::time::{Duration, Instant};
use crate::wire::{HardwareAddress, InternetAddress};

/// A cached neighbor.
///
/// A neighbor mapping translates from a protocol address to a hardware address,
/// and contains the timestamp past which the mapping should be discarded.
#[derive(Debug, Clone, Copy)]
pub struct Neighbor {
  hardware_address: HardwareAddress,
  expires_at: Instant,
}

/// An answer to a neighbor cache lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
  /// The neighbor address is in the cache and not expired.
  Found(HardwareAddress),
  /// The neighbor address is not in the cache, or has expired.
  NotFound,
  /// The neighbor address is not in the cache, or has expired,
  /// and a lookup has been made recently.
  RateLimited,
}

impl Answer {
  /// Returns whether a valid address was found.
  #[must_use]
  pub(crate) fn found(&self) -> bool {
    match self {
      Answer::Found(_) => true,
      Answer::NotFound | Answer::RateLimited => false,
    }
  }
}

/// A neighbor cache backed by a map.
#[derive(Debug)]
pub struct Cache {
  storage: FixedVec<(InternetAddress, Neighbor), NEIGHBOR_CACHE_CAPACITY>,
  silent_until: Instant,
}

impl Cache {
  /// Minimum delay between discovery requests, in milliseconds.
  pub(crate) const SILENT_TIME: Duration = Duration::from_millis(1_000);

  /// Neighbor entry lifetime, in milliseconds.
  pub(crate) const ENTRY_LIFETIME: Duration = Duration::from_millis(60_000);

  /// Create a cache.
  #[must_use]
  pub fn new() -> Self {
    Self {
      storage: FixedVec::new(),
      silent_until: Instant::from_millis(0),
    }
  }

  pub fn reset_expiry_if_existing(
    &mut self,
    protocol_addr: InternetAddress,
    source_hardware_addr: HardwareAddress,
    timestamp: Instant,
  ) {
    if let Some(Neighbor {
      expires_at,
      hardware_address,
    }) = self
      .storage
      .iter_mut()
      .find(|(address, _)| *address == protocol_addr)
      .map(|(_, neighbor)| neighbor)
      && source_hardware_addr == *hardware_address
    {
      *expires_at = timestamp + Self::ENTRY_LIFETIME;
    }
  }

  pub fn fill(
    &mut self,
    protocol_addr: InternetAddress,
    hardware_address: HardwareAddress,
    timestamp: Instant,
  ) {
    debug_assert!(protocol_addr.is_unicast());
    debug_assert!(hardware_address.is_unicast());

    let expires_at = timestamp + Self::ENTRY_LIFETIME;
    self.fill_with_expiration(protocol_addr, hardware_address, expires_at);
  }

  pub fn fill_with_expiration(
    &mut self,
    protocol_addr: InternetAddress,
    hardware_address: HardwareAddress,
    expires_at: Instant,
  ) {
    debug_assert!(protocol_addr.is_unicast());
    debug_assert!(hardware_address.is_unicast());

    let neighbor = Neighbor {
      expires_at,
      hardware_address,
    };
    let existing = self
      .storage
      .iter_mut()
      .find(|(address, _)| *address == protocol_addr);

    match existing {
      Some((_, entry)) => *entry = neighbor,
      None => match self.storage.try_push((protocol_addr, neighbor)) {
        Ok(()) => {}
        Err(entry) => match self
          .storage
          .iter_mut()
          .min_by_key(|(_, cached)| cached.expires_at)
        {
          Some(oldest) => *oldest = entry,
          None => {}
        },
      },
    }
  }

  #[must_use]
  pub(crate) fn lookup(&self, protocol_addr: &InternetAddress, timestamp: Instant) -> Answer {
    assert!(protocol_addr.is_unicast());

    if let Some(&Neighbor {
      expires_at,
      hardware_address,
    }) = self
      .storage
      .iter()
      .find(|(address, _)| address == protocol_addr)
      .map(|(_, neighbor)| neighbor)
      && timestamp < expires_at
    {
      return Answer::Found(hardware_address);
    }

    match { ::core::primitive::bool::then_some(timestamp < self.silent_until, ()) } {
      ::core::option::Option::Some(()) => Answer::RateLimited,
      ::core::option::Option::None => Answer::NotFound,
    }
  }

  pub(crate) fn limit_rate(&mut self, timestamp: Instant) {
    self.silent_until = timestamp + Self::SILENT_TIME;
  }

  pub(crate) fn flush(&mut self) {
    self.storage.clear()
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::wire::internet_protocol_version_6::test::{
    MOCK_IP_ADDR_1, MOCK_IP_ADDR_2, MOCK_IP_ADDR_3, MOCK_IP_ADDR_4,
  };

  use crate::wire::EthernetAddress;

  const HADDR_A: HardwareAddress = HardwareAddress::Ethernet(EthernetAddress([0, 0, 0, 0, 0, 1]));
  const HADDR_B: HardwareAddress = HardwareAddress::Ethernet(EthernetAddress([0, 0, 0, 0, 0, 2]));
  const HADDR_C: HardwareAddress = HardwareAddress::Ethernet(EthernetAddress([0, 0, 0, 0, 0, 3]));
  const HADDR_D: HardwareAddress = HardwareAddress::Ethernet(EthernetAddress([0, 0, 0, 0, 0, 4]));

  #[test]
  fn test_fill() {
    let mut cache = Cache::new();

    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0))
        .found()
    );
    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_2.into(), Instant::from_millis(0))
        .found()
    );

    cache.fill(MOCK_IP_ADDR_1.into(), HADDR_A, Instant::from_millis(0));
    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0)),
      Answer::Found(HADDR_A)
    );
    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_2.into(), Instant::from_millis(0))
        .found()
    );
    assert!(
      !cache
        .lookup(
          &MOCK_IP_ADDR_1.into(),
          Instant::from_millis(0) + Cache::ENTRY_LIFETIME * 2
        )
        .found(),
    );

    cache.fill(MOCK_IP_ADDR_1.into(), HADDR_A, Instant::from_millis(0));
    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_2.into(), Instant::from_millis(0))
        .found()
    );
  }

  #[test]
  fn test_expire() {
    let mut cache = Cache::new();

    cache.fill(MOCK_IP_ADDR_1.into(), HADDR_A, Instant::from_millis(0));
    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0)),
      Answer::Found(HADDR_A)
    );
    assert!(
      !cache
        .lookup(
          &MOCK_IP_ADDR_1.into(),
          Instant::from_millis(0) + Cache::ENTRY_LIFETIME * 2
        )
        .found(),
    );
  }

  #[test]
  fn test_replace() {
    let mut cache = Cache::new();

    cache.fill(MOCK_IP_ADDR_1.into(), HADDR_A, Instant::from_millis(0));
    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0)),
      Answer::Found(HADDR_A)
    );
    cache.fill(MOCK_IP_ADDR_1.into(), HADDR_B, Instant::from_millis(0));
    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0)),
      Answer::Found(HADDR_B)
    );
  }

  #[test]
  fn test_evict() {
    let mut cache = Cache::new();

    cache.fill(MOCK_IP_ADDR_1.into(), HADDR_A, Instant::from_millis(100));
    cache.fill(MOCK_IP_ADDR_2.into(), HADDR_B, Instant::from_millis(50));
    cache.fill(MOCK_IP_ADDR_3.into(), HADDR_C, Instant::from_millis(200));

    for entry in 3..NEIGHBOR_CACHE_CAPACITY {
      let segment = u16::try_from(entry).unwrap();
      let address =
        crate::wire::InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0xace0, segment);
      cache.fill(
        <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(address),
        HADDR_C,
        Instant::from_millis(200),
      );
    }

    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_2.into(), Instant::from_millis(1000)),
      Answer::Found(HADDR_B)
    );
    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_4.into(), Instant::from_millis(1000))
        .found()
    );

    cache.fill(MOCK_IP_ADDR_4.into(), HADDR_D, Instant::from_millis(300));
    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_2.into(), Instant::from_millis(1000))
        .found()
    );
    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_4.into(), Instant::from_millis(1000)),
      Answer::Found(HADDR_D)
    );
  }

  #[test]
  fn test_hush() {
    let mut cache = Cache::new();

    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0)),
      Answer::NotFound
    );

    cache.limit_rate(Instant::from_millis(0));
    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(100)),
      Answer::RateLimited
    );
    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(2000)),
      Answer::NotFound
    );
  }

  #[test]
  fn test_flush() {
    let mut cache = Cache::new();

    cache.fill(MOCK_IP_ADDR_1.into(), HADDR_A, Instant::from_millis(0));
    assert_eq!(
      cache.lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0)),
      Answer::Found(HADDR_A)
    );
    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_2.into(), Instant::from_millis(0))
        .found()
    );

    cache.flush();
    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0))
        .found()
    );
    assert!(
      !cache
        .lookup(&MOCK_IP_ADDR_1.into(), Instant::from_millis(0))
        .found()
    );
  }
}
