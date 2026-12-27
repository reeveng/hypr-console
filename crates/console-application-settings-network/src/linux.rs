//! Entering Wi-Fi requests a scan. A refresh only reads its results.

use crate::wifi;
use crate::{BluetoothSettings, WifiSettings};
use crate::{Devices, Networks, bluetooth};
use console_application_settings_controls::Linux;
use console_application_settings_controls::Reading;
use console_bluetooth_client::command;
use console_bluetooth_client::command::Action;
use console_core_external_programs::Program;
use console_core_never::Never;
use console_panel_user_interface::before::{self, LocalObservations, last, query};
use console_panel_user_interface::page::{Row, Watch};
use console_program_contract::Command;

const BLUETOOTH: &str = "bluetooth";

const WIFI_RADIO: &str = "wifi radio";

const KNOWN: &str = "wifi known";

const IN_RANGE: &str = "wifi in range";

fn read_wifi() -> std::io::Result<(String, String, String)> {
  let radio = LocalObservations::run(query(Program::Nmcli, &["radio", "wifi"]))?;

  match radio.as_str() {
    "enabled" => live_wifi(radio),
    "disabled" => disabled_wifi(radio),
    _ => Err(std::io::Error::from(std::io::ErrorKind::InvalidData)),
  }
}

fn disabled_wifi(radio: String) -> std::io::Result<(String, String, String)> {
  let Ok(()) = LocalObservations::run(before::keep(WIFI_RADIO, radio.as_bytes()));

  Ok((radio, String::new(), String::new()))
}

fn live_wifi(radio: String) -> std::io::Result<(String, String, String)> {
  let known = LocalObservations::run(query(Program::Nmcli, &wifi::KNOWN))?;
  let in_range = LocalObservations::run(query(Program::Nmcli, &wifi::IN_RANGE))?;

  for (note, value) in [(WIFI_RADIO, &radio), (KNOWN, &known), (IN_RANGE, &in_range)] {
    let Ok(()) = LocalObservations::run(before::keep(note, value.as_bytes()));
  }

  Ok((radio, known, in_range))
}

fn remembered_wifi() -> Result<(String, String, String), Never> {
  let Ok(radio) = LocalObservations::run(last(WIFI_RADIO));
  let Ok(known) = LocalObservations::run(last(KNOWN));
  let Ok(in_range) = LocalObservations::run(last(IN_RANGE));

  Ok((radio, known, in_range))
}

impl WifiSettings for Linux {
  fn wifi(reading: Reading) -> Result<Networks, Never> {
    let Ok((freshness, (radio, known, in_range))) = reading.snapshot(
      "Wi-Fi",
      read_wifi,
      remembered_wifi,
    );
    let Ok(enabled) = wifi::on(&radio);
    let Ok(saved) = wifi::saved(&known);
    let Ok(available) = wifi::networks(&in_range);
    Ok(Networks {
      freshness,
      radio: enabled,
      saved,
      available,
    })
  }

  fn radio(next: wifi::Radio) -> Result<Command, Never> {
    let word = match next {
      wifi::Radio::On => "on",
      wifi::Radio::Off => "off",
    };
    Command::external(Program::Nmcli, &["radio", "wifi", word])
  }

  fn rescan() -> Result<Command, Never> {
    Command::external(Program::Nmcli, &["device", "wifi", "rescan"])
  }

  fn connect(name: &str, known: wifi::Known) -> Result<Command, Never> {
    wifi::joining(name, known)
  }

  fn connect_with(name: &str, password: wifi::Password<'_>) -> Result<Command, Never> {
    wifi::joining_with(name, password)
  }

  fn share(network: &wifi::Network) -> Result<Vec<Row>, Never> {
    crate::network_code::rows(network)
  }

  fn stop_sharing() -> Result<(), Never> {
    crate::network_code::put_away()
  }
}

impl BluetoothSettings for Linux {
  fn bluetooth(reading: Reading) -> Result<Devices, Never> {
    let Ok((freshness, answer)) = reading.snapshot(
      "Bluetooth",
      || {
        let answer = bluetooth::asked()?;
        let Ok(()) = LocalObservations::run(before::keep(BLUETOOTH, &answer));
        Ok(answer)
      },
      || LocalObservations::run(before::kept(BLUETOOTH)),
    );
    let Ok(objects) = bluetooth::read(&answer);
    let Ok(shown) = bluetooth::shown(&objects);
    let Ok(power) = objects.power();
    let Ok(discovery) = objects.discovery();
    Ok(Devices {
      freshness,
      shown,
      power,
      discovery,
    })
  }

  fn bluetooth_action(action: &Action) -> Result<Command, Never> {
    command::of(action)
  }

  fn watch() -> Result<Watch, Never> {
    let Ok(searching) = command::command_line(&Action::Search);
    let words: Vec<_> = searching.iter().map(String::as_str).collect();
    Watch::command(&words)
  }
}
