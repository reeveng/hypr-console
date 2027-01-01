use console_core_arithmetic::WithinLimitsSubtract;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;

use console_core_task_scheduling::{
  Cores, EnergyMode, Frequency, Instant, JobBudget, JobId, Latency, Lavd, Power, RoundRobin,
  SchedulingError, Statistics, Task, TaskId, Wake, Workload, replay,
};

const COMPOSITOR: TaskId = TaskId(1);
const INDEXER: TaskId = TaskId(2);
const DESKTOP: JobId = JobId(1);
const GAME: JobId = JobId(2);
const SECOND: Duration = Duration::from_secs(1);

fn task(
  id: TaskId,
  job: JobId,
  statistics: Statistics,
  latency: Latency,
) -> Result<Task, SchedulingError> {
  Ok(Task {
    id,
    job,
    statistics,
    latency,
  })
}

fn every(period: Duration, work: Duration, task: TaskId) -> Result<Vec<Wake>, SchedulingError> {
  let last = match SECOND
    .as_nanos()
    .within_limits_subtract(1)
    .checked_div(period.as_nanos())
  {
    Some(last) => last,
    None => return Ok(Vec::new()),
  };
  let last_index = match u32::try_from(last) {
    Ok(index) => index,
    Err(_too_many) => return Ok(Vec::new()),
  };

  Ok(
    (0..=last_index)
      .map(|index| Wake {
        at: Instant {
          since_boot: period.within_limits_multiply(index),
        },
        task,
        work,
      })
      .collect(),
  )
}

fn light_interactive() -> Result<Workload, SchedulingError> {
  let frames = Statistics {
    average_runtime: Duration::from_micros(300),
    wakes_others: Frequency { per_second: 120 },
    waits: Frequency { per_second: 120 },
  };
  let indexing = Statistics {
    average_runtime: Duration::from_millis(2),
    wakes_others: Frequency { per_second: 0 },
    waits: Frequency { per_second: 10 },
  };
  let mut wakes = every(
    Duration::from_micros(8333),
    Duration::from_micros(300),
    COMPOSITOR,
  )?;

  let indexer_wakes = every(
    Duration::from_millis(100),
    Duration::from_millis(2),
    INDEXER,
  )?;

  wakes.extend(indexer_wakes);

  let compositor = task(COMPOSITOR, DESKTOP, frames, Latency::Critical)?;
  let indexer = task(INDEXER, DESKTOP, indexing, Latency::Tolerant)?;

  Ok(Workload {
    tasks: vec![compositor, indexer],
    wakes,
    budgets: Vec::new(),
    cores: Cores { count: 8 },
    mode: EnergyMode::Automatic,
    busy_core: Power { milliwatts: 1500 },
    budget_window: SECOND,
    until: Instant { since_boot: SECOND },
  })
}

fn game_under_a_cap() -> Result<Workload, SchedulingError> {
  let render = Statistics {
    average_runtime: Duration::from_millis(6),
    wakes_others: Frequency { per_second: 60 },
    waits: Frequency { per_second: 60 },
  };
  let threads = [TaskId(10), TaskId(11), TaskId(12), TaskId(13)];
  let mut tasks = vec![];
  let mut wakes = vec![];

  for thread in threads {
    let rendering = task(thread, GAME, render, Latency::Tolerant)?;

    tasks.push(rendering);
    wakes.push(Wake {
      at: Instant {
        since_boot: Duration::ZERO,
      },
      task: thread,
      work: SECOND,
    });
  }

  Ok(Workload {
    tasks,
    wakes,
    budgets: vec![JobBudget {
      job: GAME,
      cap: Power { milliwatts: 4500 },
    }],
    cores: Cores { count: 8 },
    mode: EnergyMode::HighPower,
    busy_core: Power { milliwatts: 3000 },
    budget_window: Duration::from_millis(250),
    until: Instant { since_boot: SECOND },
  })
}

#[test]
fn lavd_keeps_fewer_cores_awake_than_round_robin_for_a_light_interactive_load()
-> Result<(), SchedulingError> {
  let workload = light_interactive()?;

  let lavd = replay(&Lavd, &workload)?;
  let round_robin = replay(&RoundRobin, &workload)?;

  assert!(
    lavd.cores_awake.within_limits_multiply(4) < round_robin.cores_awake,
    "{lavd:?} against {round_robin:?}"
  );
  assert!(
    lavd.critical_waiting <= Duration::from_millis(1),
    "{lavd:?}"
  );

  Ok(())
}

#[test]
fn on_one_busy_core_a_frame_waits_less_under_lavd_than_under_round_robin()
-> Result<(), SchedulingError> {
  let mut workload = light_interactive()?;
  let batch = Statistics {
    average_runtime: Duration::from_millis(40),
    wakes_others: Frequency { per_second: 0 },
    waits: Frequency { per_second: 1 },
  };

  workload.cores = Cores { count: 1 };

  for id in [20, 21, 22] {
    let batch_task = task(TaskId(id), DESKTOP, batch, Latency::Tolerant)?;

    workload.tasks.push(batch_task);
    workload.wakes.push(Wake {
      at: Instant {
        since_boot: Duration::ZERO,
      },
      task: TaskId(id),
      work: SECOND,
    });
  }

  let lavd = replay(&Lavd, &workload)?;
  let round_robin = replay(&RoundRobin, &workload)?;

  assert!(
    lavd.critical_waiting < round_robin.critical_waiting,
    "{lavd:?} against {round_robin:?}"
  );

  Ok(())
}

#[test]
fn a_game_under_a_cap_keeps_to_it_under_lavd_and_not_under_round_robin()
-> Result<(), SchedulingError> {
  let workload = game_under_a_cap()?;

  let lavd = replay(&Lavd, &workload)?;
  let round_robin = replay(&RoundRobin, &workload)?;

  assert!(lavd.over_budget.microjoules <= 45_000, "{lavd:?}");
  assert!(
    round_robin.over_budget.microjoules >= 7_000_000,
    "{round_robin:?}"
  );

  Ok(())
}

#[test]
fn the_same_workload_replays_to_the_same_numbers() -> Result<(), SchedulingError> {
  let workload = light_interactive()?;

  let first = replay(&Lavd, &workload)?;
  let second = replay(&Lavd, &workload)?;

  assert_eq!(first, second);

  Ok(())
}

#[test]
fn a_wake_for_a_task_nobody_declared_is_refused() -> Result<(), SchedulingError> {
  let mut workload = light_interactive()?;

  workload.wakes.push(Wake {
    at: Instant {
      since_boot: Duration::ZERO,
    },
    task: TaskId(99),
    work: SECOND,
  });

  assert_eq!(
    replay(&Lavd, &workload),
    Err(SchedulingError::UnknownTask(TaskId(99)))
  );

  Ok(())
}

use console_core_task_scheduling::{Energy, Outcome, Phase, Replay};

#[test]
fn separate_runs_can_pause_with_different_owners_and_finish_independently()
-> Result<(), SchedulingError> {
  let mut workload = light_interactive()?;
  workload.cores = Cores { count: 1 };
  let Ok(mut first) = Replay::new(&workload);
  let Ok(mut second) = Replay::new(&workload);
  let end = Instant {
    since_boot: Duration::from_micros(100),
  };
  assert_eq!(first.step(&RoundRobin), Ok(Some(end)));
  assert_eq!(second.phase(COMPOSITOR), Ok(Phase::Sleeping));
  assert_eq!(
    first.phase(COMPOSITOR),
    Ok(Phase::Running {
      left: Duration::from_micros(200),
      slice: Duration::from_micros(3900),
    })
  );
  assert_eq!(
    first.phase(INDEXER),
    Ok(Phase::Queued {
      since: Instant {
        since_boot: Duration::ZERO
      },
      left: Duration::from_millis(2),
    })
  );
  assert_eq!(second.step(&Lavd), Ok(Some(end)));
  assert_eq!(first.finish(&RoundRobin), replay(&RoundRobin, &workload));
  assert_eq!(second.finish(&Lavd), replay(&Lavd, &workload));
  Ok(())
}

#[test]
fn a_running_wake_keeps_the_slice_and_a_partial_window_is_charged_once()
-> Result<(), SchedulingError> {
  let mut workload = game_under_a_cap()?;
  let start = Instant {
    since_boot: Duration::ZERO,
  };
  let first = Instant {
    since_boot: Duration::from_micros(100),
  };
  let last = Instant {
    since_boot: Duration::from_micros(200),
  };
  let task = TaskId(10);
  let work = Duration::from_micros(200);
  workload.wakes = vec![
    Wake {
      at: first,
      task,
      work,
    },
    Wake {
      at: start,
      task,
      work,
    },
  ];
  workload.until = Instant {
    since_boot: Duration::from_micros(250),
  };
  workload.budgets = vec![JobBudget {
    job: GAME,
    cap: Power { milliwatts: 1000 },
  }];
  let Ok(mut run) = Replay::new(&workload);
  assert_eq!(run.step(&RoundRobin), Ok(Some(first)));
  assert_eq!(run.step(&RoundRobin), Ok(Some(last)));
  assert_eq!(run.step(&RoundRobin), Ok(None));
  assert_eq!(
    run.phase(task),
    Ok(Phase::Running {
      left: work,
      slice: Duration::from_micros(3800)
    })
  );
  assert_eq!(
    run.finish(&RoundRobin),
    Ok(Outcome {
      cores_awake: Duration::from_micros(1600),
      critical_waiting: Duration::ZERO,
      over_budget: Energy { microjoules: 400 },
    })
  );
  Ok(())
}

#[test]
fn energy_overflow_stops_replay_before_any_retry_can_hide_it() -> Result<(), SchedulingError> {
  let mut workload = light_interactive()?;
  workload.busy_core = Power {
    milliwatts: u64::MAX,
  };
  workload.budgets = vec![JobBudget {
    job: DESKTOP,
    cap: Power { milliwatts: 0 },
  }];
  workload.wakes = vec![Wake {
    at: Instant {
      since_boot: Duration::ZERO,
    },
    task: COMPOSITOR,
    work: SECOND,
  }];

  for period in [SECOND, Duration::from_micros(100)] {
    workload.budget_window = period;
    let Ok(mut run) = Replay::new(&workload);

    for _ in 0..10 {
      let advanced = run.step(&RoundRobin)?;
      assert!(advanced.is_some());
    }

    assert_eq!(run.step(&RoundRobin), Err(SchedulingError::EnergyOverflow));
    assert_eq!(run.phase(COMPOSITOR), Err(SchedulingError::EnergyOverflow));
    assert_eq!(run.step(&RoundRobin), Err(SchedulingError::EnergyOverflow));
    assert_eq!(
      run.finish(&RoundRobin),
      Err(SchedulingError::EnergyOverflow)
    );
  }

  Ok(())
}

#[test]
fn a_bad_wake_cannot_partially_advance_a_batch() -> Result<(), SchedulingError> {
  let mut workload = light_interactive()?;
  workload.wakes.push(Wake {
    at: Instant {
      since_boot: Duration::ZERO,
    },
    task: TaskId(99),
    work: SECOND,
  });
  let Ok(mut run) = Replay::new(&workload);

  for _ in 0..2 {
    assert_eq!(
      run.step(&Lavd),
      Err(SchedulingError::UnknownTask(TaskId(99)))
    );
    assert_eq!(run.phase(COMPOSITOR), Ok(Phase::Sleeping));
    assert_eq!(run.phase(INDEXER), Ok(Phase::Sleeping));
  }

  Ok(())
}
