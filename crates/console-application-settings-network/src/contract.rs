use crate::wifi;
use console_application_settings_controls::Reading;
use console_bluetooth_client::{
  adapter::{Discovery, Power},
  device::Device,
};
use console_bluetooth_pairing_agent::command::Action;
use console_core_never::Never;
use console_panel_user_interface::page::{Row, Watch};
use console_program_contract::Command;

pub trait WifiSettings: 'static {
  fn wifi(reading: Reading) -> Result<Networks, Never>;

  fn radio(next: wifi::Radio) -> Result<Command, Never>;

  fn rescan() -> Result<Command, Never>;

  fn connect(name: &str, known: wifi::Known) -> Result<Command, Never>;

  fn connect_with(name: &str, password: wifi::Password<'_>) -> Result<Command, Never>;

  fn share(network: &wifi::Network) -> Result<Vec<Row>, Never>;

  fn stop_sharing() -> Result<(), Never>;
}

pub trait BluetoothSettings: 'static {
  fn bluetooth(reading: Reading) -> Result<Devices, Never>;

  fn bluetooth_action(action: &Action) -> Result<Command, Never>;

  fn watch() -> Result<Watch, Never>;
}

pub struct Networks {
  pub freshness: console_application_settings_controls::Freshness,
  pub radio: wifi::Radio,
  pub saved: Vec<String>,
  pub available: Vec<wifi::Network>,
}

pub struct Devices {
  pub freshness: console_application_settings_controls::Freshness,
  pub shown: Vec<Device>,
  pub power: Power,
  pub discovery: Discovery,
}
