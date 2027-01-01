//! The program that holds every panel.
//!
//!     console-panels                     the host, which is how the unit runs it
//!     console-panels launcher            that panel, drawn here, and then gone
//!     console-panels settings-panel Sound
//!
//! With nothing after it, it stays: it opens the display, waits on the socket
//! and draws whatever is asked for. With a panel named, it is the same drawing
//! done the old way, in a process that ends when the card does -- which is what
//! a stand-in falls back to when this is not up, and what a check runs when it
//! wants an opening that owes nothing to a daemon.

use console_operating_system_atomic_writes::LocalFiles;
use console_device_locations::LocalPlaces;
use console_operating_system::Effect;
use console_operating_system::unix_stream::LocalSocket;
use console_panel_service::host::LocalHost;

fn main() -> std::process::ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  let services = |_: &mut ()| Ok((LocalSocket, LocalPlaces, LocalFiles, LocalHost::default()));
  let Ok(code) = console_panel_service::asked_for(&asked)
    .provide_with(services)
    .run(&mut ());

  code
}
