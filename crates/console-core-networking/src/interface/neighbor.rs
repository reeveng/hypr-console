use console_core_fixed_capacity_vectors::FixedVec;

use crate::capacity::NEIGHBOR_CACHE_CAPACITY;
use crate::time::{Duration, Instant};
use crate::wire::{HardwareAddress, InternetAddress};

#[derive(Debug, Clone, Copy)]
pub struct Neighbor {
  hardware_address: HardwareAddress,
  expires_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
  Found(HardwareAddress),
  NotFound,
  RateLimited,
}

impl Answer {
  pub(crate) fn found(
    &self,
  ) -> core::result::Result<crate::explicit_answers::NeighborPresence, console_core_never::Never>
  {
    Ok(crate::explicit_answers::NeighborPresence::from({
      match self {
        Answer::Found(_) => true,
        Answer::NotFound | Answer::RateLimited => false,
      }
    }))
  }
}

#[derive(Debug)]
pub struct Cache {
  storage: FixedVec<(InternetAddress, Neighbor), NEIGHBOR_CACHE_CAPACITY>,
  silent_until: Instant,
}

impl Cache {
  pub(crate) const SILENT_TIME: Duration = {
    let Ok(explicit_value) = Duration::from_millis(1_000);
    explicit_value
  };

  pub(crate) const ENTRY_LIFETIME: Duration = {
    let Ok(explicit_value) = Duration::from_millis(60_000);
    explicit_value
  };

  pub fn new() -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      storage: FixedVec::new(),
      silent_until: {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    })
  }

  pub fn reset_expiry_if_existing(
    &mut self,
    protocol_addr: InternetAddress,
    source_hardware_addr: HardwareAddress,
    timestamp: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self
      .storage
      .iter_mut()
      .find(|(address, _)| *address == protocol_addr)
      .map(|(_, neighbor)| neighbor)
    {
      Some(Neighbor {
        expires_at,
        hardware_address,
      }) => {
        match crate::explicit_answers::Flag::from(source_hardware_addr == *hardware_address) {
          crate::explicit_answers::Flag::Set => {
            let Ok(deadline) = timestamp.within_limits_add(Self::ENTRY_LIFETIME);
            *expires_at = deadline;
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
      None => {}
    };

    Ok(())
  }

  pub fn fill(
    &mut self,
    protocol_addr: InternetAddress,
    hardware_address: HardwareAddress,
    timestamp: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let expires_at = {
        let Ok(deadline) = timestamp.within_limits_add(Self::ENTRY_LIFETIME);
        deadline
      };
      let Ok(()) = self.fill_with_expiration(protocol_addr, hardware_address, expires_at);
    };

    Ok(())
  }

  pub fn fill_with_expiration(
    &mut self,
    protocol_addr: InternetAddress,
    hardware_address: HardwareAddress,
    expires_at: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(ip) = protocol_addr.is_unicast();
      let Ok(hardware) = hardware_address.is_unicast();
      use crate::explicit_answers::Unicast;

      match (ip, hardware) {
        (Unicast::Unicast, Unicast::Unicast) => {}
        (Unicast::Other, _) | (_, Unicast::Other) => return Ok(()),
      }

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
    };

    Ok(())
  }

  pub(crate) fn lookup(
    &self,
    protocol_addr: &InternetAddress,
    timestamp: Instant,
  ) -> core::result::Result<Answer, console_core_never::Never> {
    let Ok(is_unicast) = protocol_addr.is_unicast();

    match is_unicast {
      crate::explicit_answers::Unicast::Unicast => {}
      crate::explicit_answers::Unicast::Other => return Ok(Answer::NotFound),
    }

    self.lookup_protocol_addr(protocol_addr, timestamp)
  }

  fn lookup_protocol_addr(
    &self,
    protocol_addr: &InternetAddress,
    timestamp: Instant,
  ) -> core::result::Result<Answer, console_core_never::Never> {
    match self
      .storage
      .iter()
      .find(|(address, _)| address == protocol_addr)
      .map(|(_, neighbor)| neighbor)
    {
      Some(&Neighbor {
        expires_at,
        hardware_address,
      }) => match crate::explicit_answers::Flag::from(timestamp < expires_at) {
        crate::explicit_answers::Flag::Set => {
          return Ok(Answer::Found(hardware_address));
        }
        crate::explicit_answers::Flag::Clear => {}
      },
      None => {}
    }

    self.lookup_timestamp(timestamp)
  }

  fn lookup_timestamp(
    &self,
    timestamp: Instant,
  ) -> core::result::Result<Answer, console_core_never::Never> {
    Ok(match timestamp.cmp(&self.silent_until) {
      core::cmp::Ordering::Less => Answer::RateLimited,
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => Answer::NotFound,
    })
  }

  pub(crate) fn limit_rate(
    &mut self,
    timestamp: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.silent_until = {
        let Ok(deadline) = timestamp.within_limits_add(Self::SILENT_TIME);
        deadline
      };
    };

    Ok(())
  }

  pub(crate) fn flush(&mut self) -> core::result::Result<(), console_core_never::Never> {
    self.storage.clear();

    Ok(())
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
    let Ok(mut cache) = Cache::new();
    let first = InternetAddress::from(MOCK_IP_ADDR_1);
    let second = InternetAddress::from(MOCK_IP_ADDR_2);
    let Ok(expired) = Instant::ZERO.within_limits_add(Cache::ENTRY_LIFETIME * 2);
    assert_eq!(cache.lookup(&first, Instant::ZERO), Ok(Answer::NotFound));
    assert_eq!(cache.lookup(&second, Instant::ZERO), Ok(Answer::NotFound));
    let Ok(()) = cache.fill(first, HADDR_A, Instant::ZERO);
    assert_eq!(
      cache.lookup(&first, Instant::ZERO),
      Ok(Answer::Found(HADDR_A))
    );
    assert_eq!(cache.lookup(&second, Instant::ZERO), Ok(Answer::NotFound));
    assert_eq!(cache.lookup(&first, expired), Ok(Answer::NotFound));
    let Ok(()) = cache.fill(first, HADDR_A, Instant::ZERO);
    assert_eq!(cache.lookup(&second, Instant::ZERO), Ok(Answer::NotFound));
  }

  #[test]
  fn test_expire() {
    let Ok(mut cache) = Cache::new();

    let Ok(()) = cache.fill(
      Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      HADDR_A,
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    let Ok(lookup) = cache.lookup(
      &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    assert_eq!(lookup, Answer::Found(HADDR_A));
    let Ok(cache_lookup) = cache.lookup(
      &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      {
        let Ok(deadline) = Instant::ZERO.within_limits_add(Cache::ENTRY_LIFETIME * 2);
        deadline
      },
    );
    let Ok(found) = cache_lookup.found();
    assert!(!matches!(
      found,
      crate::explicit_answers::NeighborPresence::Found
    ),);
  }

  #[test]
  fn test_replace() {
    let Ok(mut cache) = Cache::new();

    let Ok(()) = cache.fill(
      Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      HADDR_A,
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    let Ok(lookup) = cache.lookup(
      &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    assert_eq!(lookup, Answer::Found(HADDR_A));
    let Ok(()) = cache.fill(
      Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      HADDR_B,
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    let Ok(cache_lookup) = cache.lookup(
      &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    assert_eq!(cache_lookup, Answer::Found(HADDR_B));
  }

  #[test]
  fn test_evict() -> ::core::result::Result<(), impl ::core::fmt::Debug> {
    let Ok(mut cache) = Cache::new();

    let Ok(inserted) = Instant::from_millis(200);
    let Ok(earliest) = Instant::from_millis(50);
    let Ok(first) = Instant::from_millis(100);
    let Ok(last) = Instant::from_millis(300);
    let Ok(now) = Instant::from_millis(1000);
    let second = InternetAddress::from(MOCK_IP_ADDR_2);
    let fourth = InternetAddress::from(MOCK_IP_ADDR_4);
    let Ok(()) = cache.fill(InternetAddress::from(MOCK_IP_ADDR_1), HADDR_A, first);
    let Ok(()) = cache.fill(second, HADDR_B, earliest);
    let Ok(()) = cache.fill(InternetAddress::from(MOCK_IP_ADDR_3), HADDR_C, inserted);

    for entry in 3..NEIGHBOR_CACHE_CAPACITY {
      let segment = u16::try_from(entry)?;
      let address =
        crate::wire::InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0xace0, segment);
      let Ok(()) = cache.fill(
        Into::<crate::wire::InternetAddress>::into(address),
        HADDR_C,
        {
          let Ok(explicit_value) = Instant::from_millis(200);
          explicit_value
        },
      );
    }

    assert_eq!(cache.lookup(&second, now), Ok(Answer::Found(HADDR_B)));
    assert_eq!(cache.lookup(&fourth, now), Ok(Answer::NotFound));
    let Ok(()) = cache.fill(fourth, HADDR_D, last);
    assert_eq!(cache.lookup(&second, now), Ok(Answer::NotFound));
    assert_eq!(cache.lookup(&fourth, now), Ok(Answer::Found(HADDR_D)));
    Ok::<(), core::num::TryFromIntError>(())
  }

  #[test]
  fn test_hush() {
    let Ok(mut cache) = Cache::new();

    let Ok(lookup) = cache.lookup(
      &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    assert_eq!(lookup, Answer::NotFound);

    let Ok(instant) = Instant::from_millis(0);
    let Ok(()) = cache.limit_rate(instant);
    let Ok(cache_lookup) = cache.lookup(
      &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      {
        let Ok(explicit_value) = Instant::from_millis(100);
        explicit_value
      },
    );
    assert_eq!(cache_lookup, Answer::RateLimited);
    assert_eq!(
      ({
        let Ok(explicit_value) = cache.lookup(
          &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
          {
            let Ok(explicit_value) = Instant::from_millis(2000);
            explicit_value
          },
        );
        explicit_value
      }),
      Answer::NotFound
    );
  }

  #[test]
  fn test_flush() {
    let Ok(mut cache) = Cache::new();

    let Ok(()) = cache.fill(
      Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      HADDR_A,
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    let Ok(lookup) = cache.lookup(
      &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    assert_eq!(lookup, Answer::Found(HADDR_A));
    let Ok(cache_lookup) = cache.lookup(
      &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_2),
      {
        let Ok(explicit_value) = Instant::from_millis(0);
        explicit_value
      },
    );
    let Ok(found) = cache_lookup.found();
    assert!(!matches!(
      found,
      crate::explicit_answers::NeighborPresence::Found
    ));

    let Ok(()) = cache.flush();
    let Ok(lookup_found) = ({
      let Ok(explicit_value) = cache.lookup(
        &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
        {
          let Ok(explicit_value) = Instant::from_millis(0);
          explicit_value
        },
      );
      explicit_value
    })
    .found();
    assert!(!matches!(
      lookup_found,
      crate::explicit_answers::NeighborPresence::Found
    ));
    assert!(!matches!(
      {
        let Ok(explicit_value) = ({
          let Ok(explicit_value) = cache.lookup(
            &Into::<crate::wire::InternetAddress>::into(MOCK_IP_ADDR_1),
            {
              let Ok(explicit_value) = Instant::from_millis(0);
              explicit_value
            },
          );
          explicit_value
        })
        .found();
        explicit_value
      },
      crate::explicit_answers::NeighborPresence::Found
    ));
  }
}
