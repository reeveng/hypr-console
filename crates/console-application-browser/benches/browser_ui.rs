use console_core_time::Duration;
use std::cell::OnceCell;
use std::error::Error;
use std::process::ExitCode;

use console_application_browser::toolbar_workload::{POINTS, Work, Workload};
use console_core_color::palette::{self, Wearing};
use console_core_geometry::Size;
use criterion::Criterion;

const SCALED: Size<u32> = Size {
  width: POINTS.width.saturating_mul(3).wrapping_div(2),
  height: POINTS.height.saturating_mul(3).wrapping_div(2),
};
const TITLES: [&str; 6] = [
  "Browsing guide",
  "Project notes",
  "Weather forecast",
  "Downloads",
  "Café menu",
  "Getting started",
];

type BenchFault = Box<dyn Error>;

struct Scenario<'a> {
  name: &'a str,
  titles: &'a [&'a str],
  device: Size<u32>,
  work: Work,
}

fn measure(
  scenario: &Scenario<'_>,
  colors: Wearing,
  iterations: u64,
) -> Result<Duration, BenchFault> {
  let mut workload = Workload::new(colors, scenario.titles, scenario.device, scenario.work)?;
  let Ok(start) =
    console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());

  for _ in 0..iterations {
    workload.step()?;
  }

  Ok({
    let Ok(elapsed) = console_waiting::clock::SystemMonotonicClock::elapsed_since(start);
    elapsed
  })
}

fn register(criterion: &mut Criterion) -> Result<(), BenchFault> {
  let Ok(shipped) = palette::read(include_str!(
    "../../../files/usr/local/lib/console/palette.sh"
  ));
  let colors = Wearing::out_of(&shipped)?;
  let [first, ..] = TITLES;
  let single = [first];
  let mut group = criterion.benchmark_group("browser_toolbar");

  for scenario in [
    Scenario {
      name: "paint_one_tab_1x",
      titles: &single,
      device: POINTS,
      work: Work::Paint,
    },
    Scenario {
      name: "paint_six_tabs_1x",
      titles: &TITLES,
      device: POINTS,
      work: Work::Paint,
    },
    Scenario {
      name: "paint_six_tabs_1_5x",
      titles: &TITLES,
      device: SCALED,
      work: Work::Paint,
    },
    Scenario {
      name: "edit_address_and_paint_1_5x",
      titles: &TITLES,
      device: SCALED,
      work: Work::Edit,
    },
  ] {
    let first_fault = OnceCell::new();
    group.bench_function(scenario.name, |bencher| {
      bencher.iter_custom(|iterations| {
        let failed_duration = Duration::from_millis(iterations);

        match first_fault.get() {
          Some(_recorded) => return failed_duration,
          None => {}
        }

        let duration = match measure(&scenario, colors, iterations) {
          Ok(duration) => duration,
          Err(fault) => {
            match first_fault.set(fault) {
              Ok(()) => {}
              Err(additional_fault) => {
                eprintln!("toolbar benchmark also failed: {additional_fault}")
              }
            }

            failed_duration
          }
        };
        duration
      });
    });

    match first_fault.into_inner() {
      Some(fault) => {
        group.finish();
        return Err(fault);
      }
      None => {}
    }
  }

  group.finish();
  Ok(())
}

fn main() -> ExitCode {
  let mut criterion = Criterion::default().configure_from_args();

  match register(&mut criterion) {
    Ok(()) => {
      criterion.final_summary();
      ExitCode::SUCCESS
    }
    Err(fault) => {
      eprintln!("toolbar benchmark failed: {fault}");
      ExitCode::FAILURE
    }
  }
}
