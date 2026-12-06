//! Leave Steam and come back to the desktop.
//!
//! Held on the left Legion button, which is the button the desktop left on. A
//! press stays Steam's, so its menu is where it always was.

use console_session::{Effect, LocalSessionCommands, Session, current, run};

use console_session_cachyos::CachyOs;

fn main() {
  let Ok(here) = current().run(&mut CachyOs);

  match here {
    Session::Desktop => {}
    Session::Game => {
      let Ok(()) = LocalSessionCommands::run(run(Session::Game, Session::Desktop, &CachyOs));
    }
  }
}
