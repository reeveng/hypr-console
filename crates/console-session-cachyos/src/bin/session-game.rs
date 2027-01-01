//! Leave the desktop and go to Steam. Bound to the left Legion button.
//!
//! What the radio was doing is written down on the way past, because Steam
//! powers the adapter down when its session comes up and nothing here would
//! otherwise know it had ever been on. `console_session::radio` is the rest.

use console_device_external_programs::Effect;
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_session::{LocalSessionCommands, Session, current, radio, run};

use console_session_cachyos::CachyOs;

fn main() {
  let Ok(here) = current().run(&mut CachyOs);

  match here {
    Session::Game => {}
    Session::Desktop => {
      let Ok(()) = remember_session();
      let Ok(()) = LocalSessionCommands::run(run(Session::Desktop, Session::Game, &CachyOs));
    }
  }
}

fn remember_session() -> Result<(), Never> {
  let Ok(runtime) = LocalPlaces::run(console_device_locations::application_runtime());

  let runtime_3 = match runtime {
    Some(runtime_2) => runtime_2,
    None => return Ok(()),
  };

  let asked = match radio::query_radio().run(&mut radio::LocalBus) {
    Ok(asked) => asked,
    Err(fault) => {
      eprintln!("session-game: {fault}");

      return Ok(());
    }
  };

  remember_session_with_asked(&runtime_3, asked)
}

fn remember_session_with_asked(
  runtime_3: &std::path::PathBuf,
  asked: console_session::radio::Radio,
) -> Result<(), Never> {
  match radio::LocalFiles::run(radio::remember(runtime_3, asked)) {
    Ok(()) => {}
    Err(fault) => eprintln!("session-game: {fault}"),
  }

  Ok(())
}
