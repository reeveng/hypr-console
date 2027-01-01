use console_operating_system_font_configuration::{Bases, Error, FontConfig, parse_config_parts};
use console_core_time::Duration;

const RUNS: u32 = 100;
const CONFIGURATION: &str = "test-conf/fonts.conf";

fn main() -> Result<(), Error> {
  let Ok(began) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();

  for _run in 0..RUNS {
    let text = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(CONFIGURATION),
    )?;
    let parts = parse_config_parts(&text)?;
    let _measured = std::hint::black_box(parts);
  }

  let Ok(parsing) = console_operating_system_waiting::clock::SystemMonotonicClock::elapsed_since(began);
  let Ok(began_2) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();

  for _run in 0..RUNS {
    let mut config = FontConfig::default();
    console_operating_system_atomic_writes::LocalFiles::run(
      config.merge_config(CONFIGURATION, &Bases::default()),
    )?;
    let _measured = std::hint::black_box(config);
  }

  let Ok(merging) = console_operating_system_waiting::clock::SystemMonotonicClock::elapsed_since(began_2);

  let each_parse = match parsing.checked_div(RUNS) {
    Some(each) => each,
    None => Duration::ZERO,
  };

  let each_merge = match merging.checked_div(RUNS) {
    Some(each) => each,
    None => Duration::ZERO,
  };

  println!("parse_full: {each_parse:?} a run, over {RUNS} runs");
  println!("merge_full: {each_merge:?} a run, over {RUNS} runs");

  Ok(())
}
