//! Recommend a worker limit from Linux CPU availability and core topology.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::path::Path;

use console_concurrency::{Cores, HostWorkers, Workers, for_each};
use console_core_atomic_writes::read_bounded_text;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_operating_system_processor_budget::{Effect, ProcessorBudget};
use console_operating_system_unix::RegularFiles;

const CPUS: &str = "/sys/devices/system/cpu";
const CORE_LIST_BYTES: u32 = 4096;

pub struct LinuxProcessorBudget;

impl ProcessorBudget for LinuxProcessorBudget {
  fn worker_limit(&self) -> Result<NonZeroU32, Never> {
    let Ok(available) = HostWorkers::default().parallelism();

    budget_at(Path::new(CPUS), available)
  }
}

fn budget_at(cpus: &Path, available: NonZeroU32) -> Result<NonZeroU32, Never> {
  let Ok(workers) = Cores::limited(available);
  let Ok(physical) = counted_cores(cpus, workers);

  Ok(match NonZeroU32::new(physical) {
    Some(detected) => available.min(detected),
    None => available,
  })
}

fn counted_cores(cpus: &Path, workers: Cores) -> Result<u32, Never> {
  let listed = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(cpus),
  ) {
    Ok(listed) => listed,
    Err(_no_topology_here) => return Ok(0),
  };
  let topology: Vec<_> = listed
    .flatten()
    .flat_map(|cpu| {
      let entry = cpu.file_name();
      let numbered = entry
        .as_encoded_bytes()
        .strip_prefix(b"cpu")
        .is_some_and(|suffix| {
          suffix
            .first()
            .is_some_and(|_| suffix.iter().all(u8::is_ascii_digit))
        });

      numbered.then(|| cpu.path().join("topology").join("core_cpus_list"))
    })
    .collect();
  let readings = match for_each(workers, &topology, |at| {
    read_bounded_text(at, CORE_LIST_BYTES).run(&mut RegularFiles)
  }) {
    Ok(readings) => readings,
    Err(_worker_failed) => return Ok(0),
  };

  let mut cores = BTreeSet::new();

  for reading in readings {
    match reading {
      Ok(threads) => {
        let _ = cores.insert(threads);
      }
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        Ordering::Equal => continue,
        Ordering::Less | Ordering::Greater => return Ok(0),
      },
    }
  }

  fitted::<_, u32>(cores.len())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn a_core_that_runs_two_threads_is_counted_once() -> Result<(), Failure> {
    let cpus = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("concurrency-cores"),
    )?;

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

      console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::create_folders(&topology),
      )?;
      console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
        &topology.join("core_cpus_list"),
        siblings.as_bytes(),
      ))?;
    }

    check_cpus(cpus)
  }

  #[cfg(test)]
  fn check_cpus(cpus: std::path::PathBuf) -> Result<(), Failure> {
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_folders(cpus.join("cpufreq")),
    )?;

    let three = NonZeroU32::MIN.within_limits_add(2);
    let eight = NonZeroU32::MIN.within_limits_add(7);
    assert_eq!(budget_at(&cpus, eight), Ok(three));
    assert_eq!(budget_at(&cpus, NonZeroU32::MIN), Ok(NonZeroU32::MIN));
    assert_eq!(budget_at(&cpus.join("not-there"), eight), Ok(eight));

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_folder_tree(cpus),
    )?;

    Ok(())
  }
}
