//! Roaming policy. Select one row for the current link, then apply its signal
//! requirement to every saved alternative. A previous departure raises the
//! minimum to the last observed signal plus CLOSER.
//!
//! | Current link | Destination | Minimum signal | Reason |
//! | --- | --- | --- | --- |
//! | Slowest rate | Any | Lower of WEAK and current + CLEARLY | Slow |
//! | Other rate, weak signal | Any | Current + CLEARLY | Weak |
//! | Other rate, healthy 2.4 GHz | 5 GHz | NEAR | Near |
//! | Other healthy links | None | | Stay |
//!
//! When recovering from 5 GHz to 2.4 GHz, equal signal also suffices.
//! Among qualifying networks, the strongest wins.
//!
//! Only a successful move away from a slow link raises its return threshold.

use std::cmp::Ordering::{Equal, Greater, Less};

use super::{
  Association, Band, CLEARLY, CLOSER, Known, Move, NEAR, Network, Never, Receiving, WEAK, Why,
};
use console_core_arithmetic::WithinLimitsAdd;

impl Move {
  pub fn departure(&self) -> Result<Option<(String, i32)>, Never> {
    Ok(match self.why {
      Why::Slow => Some((self.from.name.clone(), self.from.signal)),
      Why::Weak | Why::Near => None,
    })
  }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Plan {
  Stay,
  PreferFive,
  Recover {
    why: Why,
    minimum: i32,
    two_point_four: i32,
  },
}

impl Plan {
  pub(super) fn for_link(here: &Network, link: Receiving) -> Result<Self, Never> {
    use Band::{FiveGigahertz, TwoPointFourGigahertz, Unknown};
    use Receiving::{Faster, Slowest};

    let stronger = here.signal.within_limits_add(CLEARLY);
    let (why, minimum) = match (link, here.signal.cmp(&WEAK), here.band) {
      (Slowest, _, _) => (Why::Slow, stronger.min(WEAK)),
      (Faster | Receiving::Unknown, Less, _) => (Why::Weak, stronger),
      (Faster | Receiving::Unknown, Equal | Greater, TwoPointFourGigahertz) => {
        return Ok(Self::PreferFive);
      }
      (Faster | Receiving::Unknown, Equal | Greater, FiveGigahertz | Unknown) => {
        return Ok(Self::Stay);
      }
    };
    Self::recover(here, why, minimum)
  }

  fn recover(here: &Network, why: Why, minimum: i32) -> Result<Self, Never> {
    use Band::{FiveGigahertz, TwoPointFourGigahertz, Unknown};

    let two_point_four = match here.band {
      FiveGigahertz => minimum.min(here.signal),
      TwoPointFourGigahertz | Unknown => minimum,
    };

    Ok(Self::Recover {
      why,
      minimum,
      two_point_four,
    })
  }

  pub(super) fn candidate(
    self,
    other: &Network,
    known: Known,
    left_at: Option<i32>,
  ) -> Result<Option<Why>, Never> {
    match (other.association, known) {
      (Association::Connected, _) | (Association::Available, Known::No) => Ok(None),
      (Association::Available, Known::Yes) => self.evaluate(other, left_at),
    }
  }

  fn evaluate(self, other: &Network, left_at: Option<i32>) -> Result<Option<Why>, Never> {
    use Band::{FiveGigahertz, TwoPointFourGigahertz, Unknown};

    let (why, minimum) = match (self, other.band) {
      (Self::Stay, _) | (Self::PreferFive, TwoPointFourGigahertz | Unknown) => return Ok(None),
      (Self::PreferFive, FiveGigahertz) => (Why::Near, NEAR),
      (
        Self::Recover {
          why,
          two_point_four,
          ..
        },
        TwoPointFourGigahertz,
      ) => (why, two_point_four),
      (Self::Recover { why, minimum, .. }, FiveGigahertz | Unknown) => (why, minimum),
    };
    let required = left_at.map_or(minimum, |last| minimum.max(last.within_limits_add(CLOSER)));

    Ok((other.signal >= required).then_some(why))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::wifi::Security;

  const BANDS: [Band; 3] = [
    Band::TwoPointFourGigahertz,
    Band::FiveGigahertz,
    Band::Unknown,
  ];

  use console_core_arithmetic::WithinLimitsSubtract;

  fn improvement(here: &Network, other: &Network) -> Result<Option<Why>, Never> {
    let stronger = other.signal.within_limits_subtract(here.signal) >= CLEARLY;
    let more_reach = here.band == Band::FiveGigahertz
      && other.band == Band::TwoPointFourGigahertz
      && other.signal >= here.signal;
    let weak = here.signal < WEAK;

    Ok((weak && (stronger || more_reach)).then_some(Why::Weak))
  }

  fn nearer(here: &Network, other: &Network) -> Result<Option<Why>, Never> {
    let change = here.signal >= WEAK
      && here.band == Band::TwoPointFourGigahertz
      && other.band == Band::FiveGigahertz
      && other.signal >= NEAR;
    Ok(change.then_some(Why::Near))
  }

  fn allowed(here: &Network, link: Receiving, other: &Network) -> Result<Option<Why>, Never> {
    let Ok(improved) = improvement(here, other);
    let Ok(near) = nearer(here, other);
    let slow = link == Receiving::Slowest;
    let rules = [
      (
        slow && (improved == Some(Why::Weak) || other.signal >= WEAK),
        Why::Slow,
      ),
      (!slow && improved == Some(Why::Weak), Why::Weak),
      (!slow && near == Some(Why::Near), Why::Near),
    ];

    let mut matching = rules
      .into_iter()
      .flat_map(|(applies, why)| applies.then_some(why));
    let reason = matching.next();
    assert_eq!(matching.next(), None, "{here:?} {link:?} {other:?}");
    Ok(reason)
  }

  fn network(association: Association) -> Result<Network, Never> {
    Ok(Network {
      name: String::new(),
      security: Security::Open,
      association,
      band: Band::Unknown,
      signal: 0,
    })
  }

  #[test]
  fn every_band_rate_and_signal_pair_agrees_with_the_roaming_rules() {
    let Ok(mut here) = network(Association::Connected);
    let Ok(mut other) = network(Association::Available);

    for link in [Receiving::Slowest, Receiving::Faster, Receiving::Unknown] {
      for band in BANDS {
        here.band = band;

        for signal in 0..=100 {
          here.signal = signal;
          let Ok(plan) = Plan::for_link(&here, link);
          assert_eq!(plan.candidate(&here, Known::Yes, None), Ok(None));

          for target in BANDS {
            other.band = target;

            for strength in 0..=100 {
              other.signal = strength;
              let Ok(expected) = allowed(&here, link, &other);
              assert_eq!(
                plan.candidate(&other, Known::Yes, None),
                Ok(expected),
                "{here:?} {link:?} {other:?}"
              );
              assert_eq!(plan.candidate(&other, Known::No, None), Ok(None));
              let boundary = strength.within_limits_subtract(CLOSER);
              assert_eq!(
                plan.candidate(&other, Known::Yes, Some(boundary)),
                Ok(expected)
              );
              assert_eq!(
                plan.candidate(&other, Known::Yes, Some(boundary.within_limits_add(1))),
                Ok(None)
              );
            }
          }
        }
      }
    }
  }
}
