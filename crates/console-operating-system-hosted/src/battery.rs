//! No power controller is available to query on this host.

use crate::Effect;
use console_core_state_machine::Never;
use console_operating_system_battery::charge_limit::{ChargeLimits, Limit};
use console_operating_system_battery::{Battery, Charge, Mains, PowerSource};
use std::io;

pub struct LocalBattery;

impl LocalBattery {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self)
  }
}

impl Battery for LocalBattery {
  fn charge(&mut self) -> Result<Charge, Never> {
    Ok(Charge::default())
  }

  fn mains(&mut self) -> Result<Mains, Never> {
    Ok(Mains::NothingToAsk)
  }

  fn power_source(&mut self) -> Result<PowerSource, Never> {
    Ok(PowerSource::WithoutBattery)
  }
}

impl ChargeLimits for LocalBattery {
  type Error = io::Error;

  fn adjustable_limits(&mut self) -> Result<Vec<Limit>, Never> {
    Ok(Vec::new())
  }

  fn set_limit(&mut self, _battery: &str, _value: u8) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_battery::charge_limit::{available, set};
  use console_operating_system_battery::{charge, mains, power_source};

  #[test]
  fn an_absent_controller_offers_no_charge_controls() {
    let Ok(limits) = LocalBattery::run(available());
    assert!(limits.is_empty());
    assert_eq!(
      LocalBattery::run(set("unknown", 80)).map_err(|error| error.kind()),
      Err(io::ErrorKind::Unsupported)
    );
  }

  #[test]
  fn no_controller_reports_no_reading() {
    assert_eq!(LocalBattery::run(mains()), Ok(Mains::NothingToAsk));
    assert_eq!(LocalBattery::run(charge()), Ok(Charge::default()));
    assert_eq!(
      LocalBattery::run(power_source()),
      Ok(PowerSource::WithoutBattery)
    );
  }
}
