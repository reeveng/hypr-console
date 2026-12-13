//! The real host must not acknowledge a frame when no compositor can draw it.

use console_core_time::Duration;
use std::error::Error;
use std::io::{self, BufReader, Write};

use console_operating_system_process_supervision_local::alongside;
use console_panel_user_interface::handoff::{self, Request};
use console_waiting::clock::LiveClock;
use console_waiting::{Schedule, until_some_handed_result};

#[test]
fn an_accepted_request_that_cannot_draw_reports_failure_instead_of_drawn()
-> Result<(), Box<dyn Error>> {
  let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("panel-cannot-draw"),
  )?;
  let runtime = here.join("runtime");

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(runtime.join("console")),
  )?;

  let Ok(mut starting) =
    console_core_external_programs::command_for(env!("CARGO_BIN_EXE_console-panels"));
  starting
    .env("XDG_RUNTIME_DIR", &runtime)
    .env("HOME", &here)
    .env("XDG_STATE_HOME", here.join("state"))
    .env("WAYLAND_DISPLAY", here.join("missing-compositor"));

  let _host = console_operating_system_linux::Effect::run(alongside(), &mut starting)?;
  let mut socket = runtime.join("console").join(handoff::SOCKET);
  let Ok(patience) = Schedule::of(Duration::from_secs(5));
  let Ok(mut clock) = LiveClock::started();
  let connected = console_waiting::Effect::run(
    until_some_handed_result(patience, &mut socket, |at| {
      match console_operating_system_linux::unix_stream::LocalSocket::run(
        console_operating_system_linux::unix_stream::connect((at).as_ref()),
      ) {
        Ok(stream) => Ok(Some(stream)),
        Err(fault) => match Membership::from(
          [io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused].contains(&fault.kind()),
        ) {
          Membership::Included => Ok(None),
          Membership::Excluded => Err(fault),
        },
      }
    }),
    &mut clock,
  )?;

  let mut stream = connected.ok_or("the panel listener did not become ready")?;
  stream.set_read_timeout(Some(Duration::from_secs(5)))?;

  let request = Request {
    who: "calculator".to_string(),
    from: "test".to_string(),
    pressed: None,
    exec: Duration::ZERO,
    tells: None,
    arguments: Vec::new(),
  };
  let Ok(said) = handoff::serialize(&request);

  writeln!(stream, "{said}")?;

  let mut reading = BufReader::new(stream);
  let Ok(mut frame) = console_core_bounded_reads::Line::new(
    handoff::REQUEST_BYTES,
    console_core_bounded_reads::LineEnding::Required,
  );

  for expected in [handoff::ACCEPTED, handoff::FAILED] {
    let arrived = console_core_bounded_reads::Effect::run(frame.read(), &mut reading)?;
    assert_eq!(arrived, Some(expected.as_bytes()));
    let Ok(()) = frame.clear();
  }

  Ok(())
}

enum Membership {
  Included,
  Excluded,
}

impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}
