use console_core_never::Never;

use crate::pci::Function;

use super::{Completion, Error, Wake, start, timestamp};

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "this fixed trial count is an array length"
  )
)]
const TRIALS: usize = 21;

pub(super) struct Summary {
  pub(super) median: u64,
  pub(super) p95: u64,
  pub(super) outside_wait: u64,
  pub(super) wait_calls: u64,
}

#[derive(Clone, Copy, Default)]
struct Trial {
  elapsed: u64,
  during_wait: u64,
  wait_calls: u64,
}

pub(super) fn compare(function: Function, base: u64) -> Result<(Summary, Summary), Error> {
  let mut polling = [Trial::default(); TRIALS];
  let mut interrupts = [Trial::default(); TRIALS];

  for (index, (poll, irq)) in polling.iter_mut().zip(&mut interrupts).enumerate() {
    match index.rem_euclid(2) {
      0 => {
        let polling_sample = sample(function, base, Completion::Polling)?;
        let interrupt_sample = sample(function, base, Completion::Interrupt)?;
        *poll = polling_sample;
        *irq = interrupt_sample;
      }
      _ => {
        let interrupt_sample = sample(function, base, Completion::Interrupt)?;
        let polling_sample = sample(function, base, Completion::Polling)?;
        *irq = interrupt_sample;
        *poll = polling_sample;
      }
    }
  }

  let Ok(polling_summary) = summarize(polling);
  let Ok(interrupt_summary) = summarize(interrupts);
  Ok((polling_summary, interrupt_summary))
}

fn sample(function: Function, base: u64, mode: Completion) -> Result<Trial, Error> {
  let Ok(mut wake) = Wake::arm();
  let mut pending = start(function, base, mode)?;
  let (during_wait, wait_calls) = match mode {
    Completion::Polling => {
      let polls = pending.finish_polling()?;
      (0, u64::from(polls))
    }
    Completion::Interrupt => {
      let waiting = pending.finish_parked(&mut wake, &mut (), |_, ()| Ok(()))?;
      waiting
    }
  };
  let Ok(ended) = timestamp();
  let elapsed = ended.wrapping_sub(pending.submitted);
  let () = pending.device.close()?;
  Ok(Trial {
    elapsed,
    during_wait,
    wait_calls,
  })
}

fn summarize(trials: [Trial; TRIALS]) -> Result<Summary, Never> {
  let mut by_latency = trials.map(|trial| trial.elapsed);
  by_latency.sort_unstable();
  let [_, _, _, _, _, _, _, _, _, _, median, .., p95, _maximum] = by_latency;
  let (outside_wait, wait_calls) =
    trials
      .iter()
      .fold((0_u64, 0_u64), |(cycles, calls), trial| {
        let active = trial.elapsed.saturating_sub(trial.during_wait);
        (
          cycles.saturating_add(active),
          calls.saturating_add(trial.wait_calls),
        )
      });
  Ok(Summary {
    median,
    p95,
    outside_wait,
    wait_calls,
  })
}
