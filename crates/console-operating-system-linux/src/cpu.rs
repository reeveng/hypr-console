//! Discover the Linux CPU budget and provide it to programs at startup.

use std::collections::BTreeSet;
use std::fs;
use std::num::NonZeroU32;
use std::path::Path;

use console_concurrency::{Cores, HostWorkers, for_each};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_parallel_execution::Workers;
use console_program_lifetime::layer::Layer;
use console_program_lifetime::threads::Exit;

const CPUS: &str = "/sys/devices/system/cpu";

pub fn cores() -> Result<Cores, Never> {
  let Ok(available) = HostWorkers.parallelism();
  let Ok(budget) = Cores::limited(available);
  let Ok(physical) = counted_cores(Path::new(CPUS), budget);
  let limit = match NonZeroU32::new(physical) {
    Some(detected) => available.min(detected),
    None => available,
  };

  Cores::limited(limit)
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the layer returns the caller's complete program exit, including failure and interruption"
  )
)]
pub fn provide<A, E>(run: impl FnOnce(Cores) -> Exit<A, E>) -> Exit<A, E> {
  let Ok(layer) = Layer::scoped(
    |_: &mut ()| {
      let Ok(workers) = cores();

      Ok(workers)
    },
    |_: Cores, _: &Exit<A, E>| Ok(()),
  );

  layer.provide(&mut (), |_, context| {
    let Ok(workers) = context.service();

    run(*workers)
  })
}

fn counted_cores(cpus: &Path, workers: Cores) -> Result<u32, Never> {
  let listed = match fs::read_dir(cpus) {
    Ok(listed) => listed,
    Err(_no_topology_here) => return Ok(0),
  };
  let topology: Vec<_> = listed
    .flatten()
    .filter_map(|cpu| {
      let entry = cpu.file_name();
      let numbered = entry
        .as_encoded_bytes()
        .strip_prefix(b"cpu")
        .is_some_and(|suffix| !suffix.is_empty() && suffix.iter().all(u8::is_ascii_digit));

      numbered.then(|| cpu.path().join("topology").join("core_cpus_list"))
    })
    .collect();
  let readings = match for_each(workers, &topology, |at| fs::read_to_string(at)) {
    Ok(readings) => readings,
    Err(_worker_failed) => return Ok(0),
  };

  let mut cores = BTreeSet::new();

  for reading in readings {
    match reading {
      Ok(threads) => {
        let _ = cores.insert(threads);
      }
      Err(fault) => match (fault.kind() == std::io::ErrorKind::NotFound).then_some(()) {
        Some(()) => continue,
        None => return Ok(0),
      },
    }
  }

  fitted::<_, u32>(cores.len())
}

#[cfg(test)]
mod tests {
  use super::*;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit040_no_torn_write",
    allow(
      explicit040_no_torn_write,
      reason = "a topology made up in a directory of this test's own, which nothing reads while it is written"
    )
  )]
  fn a_core_that_runs_two_threads_is_counted_once() -> Result<(), Failure> {
    let cpus = console_core_temporary_directories::fresh("concurrency-cores")?;

    for (cpu, siblings) in [
      ("cpu0", "0-1"),
      ("cpu1", "0-1"),
      ("cpu2", "2-3"),
      ("cpu3", "2-3"),
      ("cpu4", "4"),
    ] {
      #[cfg_attr(
        dylint_lib = "explicit086_no_climbing_join",
        expect(
          explicit086_no_climbing_join,
          reason = "the fixture supplies literal CPU directory names"
        )
      )]
      let topology = cpus.join(cpu).join("topology");

      fs::create_dir_all(&topology)?;
      fs::write(topology.join("core_cpus_list"), siblings)?;
    }

    fs::create_dir_all(cpus.join("cpufreq"))?;

    let Ok(workers) = Cores::limited(NonZeroU32::MIN.saturating_add(2));
    assert_eq!(counted_cores(&cpus, workers), Ok(3));
    assert_eq!(counted_cores(&cpus.join("not-there"), workers), Ok(0));

    Ok(())
  }
}
