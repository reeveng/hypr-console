//! Supply a power-controller observation or the battery-free virtual machine profile.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_operating_system_battery::{Battery, Charge, Mains, PowerSource};

#[derive(Default)]
pub struct Power {
  pub charge: Charge,
  pub mains: Mains,
}

impl Battery for Power {
  fn charge(&mut self) -> Result<Charge, Never> {
    Ok(self.charge)
  }

  fn mains(&mut self) -> Result<Mains, Never> {
    Ok(self.mains)
  }

  fn power_source(&mut self) -> Result<PowerSource, Never> {
    Ok(match (self.charge.percent, self.mains) {
      (None, _) => PowerSource::WithoutBattery,
      (Some(_), Mains::On) => PowerSource::PluggedIn,
      (Some(_), Mains::Off | Mains::NothingToAsk) => PowerSource::OnBattery,
    })
  }
}
