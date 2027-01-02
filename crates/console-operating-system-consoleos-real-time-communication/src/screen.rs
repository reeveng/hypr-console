//! The trusted desktop supplies one decision for each sharing request.
//! Only the selected grant travels with the call. The display owner keeps
//! the mapping and can revoke it between frames.

use console_core_state_machine::portable::Effect;
pub use console_network_real_time_communication::screen::{
  ChooseScreen, Decode, Fragments, HEIGHT, Resulting, WIDTH,
};
use console_operating_system_consoleos_screen_capture::Surface;
use console_program_contract::services::{Grant, kernel::Fault};

pub enum Selection {
  Cancelled,
  Approved(Grant),
  Consumed,
}

pub struct Capture {
  grant: Grant,
}

impl Effect<Option<Capture>, Fault, Selection> for ChooseScreen {
  fn run(self, choice: &mut Selection) -> Result<Option<Capture>, Fault> {
    let decision = core::mem::replace(choice, Selection::Consumed);

    match decision {
      Selection::Cancelled => Ok(None),
      Selection::Approved(grant) => Ok(Some(Capture { grant })),
      Selection::Consumed => Err(Fault::Stale),
    }
  }
}

impl Capture {
  #[doc = "Recheck authority before copying the current visible rows."]
  pub fn next_frame(&self, surface: &Surface<'_>, pixels: &mut [u8]) -> Result<(), Fault> {
    surface.capture(self.grant, pixels)
  }
}
