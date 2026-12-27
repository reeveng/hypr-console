//! Deliver queued diagnostics to the configured Orbit space.

use std::io;
use std::process::ExitCode;

use console_bus::connection::{Bus, ConnectionError, Connector, Effect, LocalBus};
use console_bus::messages::{Kind, Message, Value, Whom};
use console_core_never::Never;
use console_operating_system_error_upload::Upload;

const NETWORK: &str = "org.freedesktop.NetworkManager";
const NETWORK_PATH: &str = "/org/freedesktop/NetworkManager";
const STATE_CHANGED: &str = "StateChanged";
const CONNECTED_SITE: u32 = 60;
const CONNECTED_GLOBAL: u32 = 70;
const SYSTEMD: &str = "org.freedesktop.systemd1";

fn main() -> ExitCode {
  let Ok(code) = match std::env::args_os()
    .nth(1)
    .as_deref()
    .and_then(std::ffi::OsStr::to_str)
  {
    Some("--watch-network") => watch_exit(),
    Some(_) | None => upload_exit(),
  };

  code
}

fn watch_exit() -> Result<ExitCode, Never> {
  match watch_network().provide_service(LocalBus).run(&mut ()) {
    Ok(()) => Ok(ExitCode::SUCCESS),
    Err(fault) => {
      console_core_logging::warn!("Orbit network subscription: {fault}");

      Ok(ExitCode::FAILURE)
    }
  }
}

fn upload_exit() -> Result<ExitCode, Never> {
  let Ok(delivery) = console_operating_system_error_upload::local();

  let deliver = match delivery {
    Some(deliver) => deliver,
    None => return Ok(ExitCode::SUCCESS),
  };
  let Ok(()) = upload().provide_service(deliver).run(&mut ());

  Ok(ExitCode::SUCCESS)
}

#[must_use = "this effect does nothing until it is run"]
fn watch_network<Connection: Connector>() -> impl Effect<(), ConnectionError, Connection> {
  |connections: &mut Connection| watch(connections)
}

fn watch(connections: &mut impl Connector) -> Result<(), ConnectionError> {
  let mut bus = Bus::system().run(connections)?;
  let rule = format!(
    "type='signal',sender='{NETWORK}',path='{NETWORK_PATH}',interface='{NETWORK}',member='{STATE_CHANGED}'"
  );
  Bus::subscribe(&rule).run(&mut bus)?;
  let Ok(state) = Message::call(&Whom {
    to: NETWORK,
    at: NETWORK_PATH,
    on: NETWORK,
    calling: "state",
  });
  let current = Bus::call(&state).run(&mut bus)?;
  let Ok(()) = request_upload(&current.values, connections);

  receive_states(&mut bus, connections)
}

fn receive_states(
  bus: &mut Bus,
  connections: &mut impl Connector,
) -> Result<(), ConnectionError> {
  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "systemd owns the blocking subscription process, and closing the bus ends the receive"
    )
  )]
  loop {
    let message = Bus::receive().run(bus)?;
    let Ok(()) = note_state(&message, connections);
  }
}

fn note_state(message: &Message, connections: &mut impl Connector) -> Result<(), Never> {
  match (message.kind, message.member.as_deref()) {
    (Kind::Signal, Some(STATE_CHANGED)) => request_upload(&message.values, connections),
    _ => Ok(()),
  }
}

fn request_upload(state: &[Value], connections: &mut impl Connector) -> Result<(), Never> {
  let Ok(network) = reachable(state);

  match network {
    Network::Reachable => match start_upload().run(connections) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("Orbit: scheduling a retry: {fault}"),
    },
    Network::Unavailable => {}
  }

  Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum Network {
  Reachable,
  Unavailable,
}

fn reachable(state: &[Value]) -> Result<Network, Never> {
  Ok(match state {
    [Value::Unsigned32(CONNECTED_SITE | CONNECTED_GLOBAL)] => Network::Reachable,
    _ => Network::Unavailable,
  })
}

#[must_use = "this effect does nothing until it is run"]
fn start_upload<Connection: Connector>() -> impl Effect<(), ConnectionError, Connection> {
  |connections: &mut Connection| {
    let mut bus = Bus::session().run(connections)?;
    let Ok(start) = Message::call(&Whom {
      to: SYSTEMD,
      at: "/org/freedesktop/systemd1",
      on: "org.freedesktop.systemd1.Manager",
      calling: "StartUnit",
    });
    let Ok(request) = start.carrying(
      "ss",
      vec![
        Value::Word("console-upload-errors.service".to_owned()),
        Value::Word("fail".to_owned()),
      ],
    );
    let _job = Bus::call(&request).run(&mut bus)?;

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
fn upload() -> impl Effect<(), Never, Upload> {
  |deliver: &mut Upload| {
    match deliver() {
      Ok(()) => {}
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotConnected) {
        ::core::cmp::Ordering::Equal => {}
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          console_core_logging::warn!("Orbit reports are still queued: {fault}")
        }
      },
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn orbit_waits_for_a_connection_beyond_the_local_link() {
    assert_eq!(
      reachable(&[Value::Unsigned32(50)]),
      Ok(Network::Unavailable)
    );
    assert_eq!(reachable(&[Value::Unsigned32(60)]), Ok(Network::Reachable));
    assert_eq!(reachable(&[Value::Unsigned32(70)]), Ok(Network::Reachable));
  }
}
