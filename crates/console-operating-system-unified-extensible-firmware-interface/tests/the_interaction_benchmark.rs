extern crate alloc;

#[path = "../src/interaction.rs"]
mod interaction;

use console_operating_system_waiting::clock::SystemMonotonicClock;
use interaction::{Failure, Mode, benchmark};

#[test]
#[ignore = "release comparison with the native offscreen fixture"]
fn offscreen_interactions() -> Result<(), Failure> {
  for mode in Mode::BOTH {
    let Ok(start) = SystemMonotonicClock::observe();
    let rows = benchmark(mode, || {
      let Ok(now) = SystemMonotonicClock::observe();
      now.checked_duration_since(start).ok_or(Failure::Clock)
    })?;

    for row in rows {
      println!("offscreen[{mode:?}] {row}");
    }
  }

  Ok(())
}
