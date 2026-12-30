//! Commit a whole report and its ordered edges together. Each edge carries
//! the modifiers from its own report, even if delivery falls behind polling.

use super::{BootReport, KeyEdge};
use crate::events::{Backpressure, EffectCredits, Sequence, Transitions};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyChange {
  pub id: Sequence,
  pub code: u16,
  pub edge: KeyEdge,
  pub report: BootReport,
}

impl EffectDependencies for KeyChange {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Events])
  }
}

#[derive(Clone, Copy)]
struct Reports {
  last: Sequence,
  held: BootReport,
}

impl Reports {
  const EMPTY: Self = Self {
    last: Sequence(0),
    held: BootReport::EMPTY,
  };
}

#[doc = "Owner = Each keyboard queue owns its last report and the credits for queued edges."]
#[doc = "Lifetime = 1 report per atomic proposal"]
#[doc = "Cost = 20 candidates from two six-key reports and eight modifiers, with at most one edge per code"]
#[doc = "Failure = Insufficient queue space or sequence credits rejects the entire report."]
#[doc = "Recovery = Drain before retry and submit the empty report on disconnect."]
#[doc = "Late events = Edges keep their source report and sequence while later polls are pending."]
#[doc = "Authorize Initialize by keyboard driver -> none"]
#[doc = "Authorize BootReport by keyboard driver for this queue -> KeyChange"]
impl MultiEffectMachine for Reports {
  type Input = ();
  type State = Self;
  type Request = BootReport;
  type Effect = KeyChange;

  fn initialize(
    _: &(),
    previous: Option<Self>,
    _: &mut impl EffectCollector<KeyChange>,
  ) -> Result<Self, Never> {
    Ok(match previous {
      Some(saved) => saved,
      None => Self::EMPTY,
    })
  }

  fn handle(
    mut state: Self,
    report: BootReport,
    effects: &mut impl EffectCollector<KeyChange>,
  ) -> Result<Self, Never> {
    let Ok(edges) = state.held.edges(report);

    for (usage, edge) in edges {
      state.last.0 = state.last.0.within_limits_add(1);
      let Ok(()) = effects.offer(KeyChange {
        id: state.last,
        code: u16::from(usage),
        edge,
        report,
      });
    }

    state.held = report;
    Ok(state)
  }
}

pub struct KeyQueue<const N: usize>(Transitions<Reports, KeyChange, N>);

impl<const N: usize> KeyQueue<N> {
  pub fn new() -> Result<Self, Never> {
    let Ok(turns) = Transitions::starting_with(Reports::EMPTY);
    Ok(Self(turns))
  }

  #[doc = "Pass the empty report on disconnect. A rejected report can be retried after draining the queue. Credits run out only when sequence numbers are exhausted."]
  pub fn offer(&mut self, report: BootReport) -> Result<(), Backpressure> {
    let Ok(state) = self.0.state();
    let remaining = u64::MAX.within_limits_subtract(state.last.0);
    let Ok(credits) = console_core_number_conversion::fitted(remaining);
    self
      .0
      .dispatch_multi::<Reports>(report, &mut EffectCredits(credits))
  }

  pub fn take(&mut self) -> Result<Option<KeyChange>, Never> {
    self.0.next_effect()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn retry_preserves_earlier_edges_and_uses_the_last_accepted_report() -> Result<(), Backpressure>
  {
    let Ok(mut queue) = KeyQueue::<2>::new();
    let first = BootReport {
      modifiers: 0,
      keys: [4, 0, 0, 0, 0, 0],
    };
    let shifted = BootReport {
      modifiers: 2,
      keys: [0; 6],
    };
    queue.offer(first)?;
    assert_eq!(queue.offer(shifted), Err(Backpressure::Queue));
    assert_eq!(
      queue.take(),
      Ok(Some(KeyChange {
        id: Sequence(1),
        code: 4,
        edge: KeyEdge::Press,
        report: first,
      }))
    );
    assert_eq!(queue.take(), Ok(None));
    queue.offer(shifted)?;
    queue.offer(shifted)?;
    assert_eq!(
      queue.take(),
      Ok(Some(KeyChange {
        id: Sequence(2),
        code: 4,
        edge: KeyEdge::Release,
        report: shifted,
      }))
    );
    queue.offer(BootReport::EMPTY)?;
    queue.offer(BootReport::EMPTY)?;
    assert_eq!(
      queue.take(),
      Ok(Some(KeyChange {
        id: Sequence(3),
        code: 0xe1,
        edge: KeyEdge::Press,
        report: shifted,
      }))
    );
    assert_eq!(
      queue.take(),
      Ok(Some(KeyChange {
        id: Sequence(4),
        code: 0xe1,
        edge: KeyEdge::Release,
        report: BootReport::EMPTY,
      }))
    );
    assert_eq!(queue.take(), Ok(None));
    Ok(())
  }

  #[test]
  fn the_last_sequence_cannot_be_spent_on_half_a_report() -> Result<(), Backpressure> {
    let Ok(turns) = Transitions::starting_with(Reports {
      last: Sequence(u64::MAX.within_limits_subtract(1)),
      held: BootReport::EMPTY,
    });
    let mut queue = KeyQueue::<2>(turns);
    let key = BootReport {
      modifiers: 0,
      keys: [4, 0, 0, 0, 0, 0],
    };
    assert_eq!(
      queue.offer(BootReport {
        modifiers: 2,
        ..key
      }),
      Err(Backpressure::Credits)
    );
    assert_eq!(queue.take(), Ok(None));
    queue.offer(key)?;
    queue.offer(key)?;
    assert_eq!(queue.offer(BootReport::EMPTY), Err(Backpressure::Credits));
    let Ok(last) = queue.take();
    assert_eq!(last.map(|change| change.id), Some(Sequence(u64::MAX)));
    assert_eq!(queue.take(), Ok(None));
    Ok(())
  }
}
