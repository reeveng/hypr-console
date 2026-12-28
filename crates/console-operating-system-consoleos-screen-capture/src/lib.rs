//! Capture only the visible rows of a granted surface. Revocation ends access to the borrowed mapping.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_operating_system_consoleos_pixel_buffers::LinearLayout;
use console_program_contract::services::{Grant, kernel::Fault};

pub struct Surface<'a> {
  grant: Grant,
  layout: LinearLayout,
  mapping: Option<&'a [u8]>,
}

impl<'a> Surface<'a> {
  pub fn bind(grant: Grant, layout: LinearLayout, mapping: &'a [u8]) -> Result<Self, Never> {
    Ok(Self {
      grant,
      layout,
      mapping: Some(mapping),
    })
  }

  pub fn revoke(&mut self) -> Result<(), Never> {
    self.mapping = None;
    Ok(())
  }

  pub fn capture(&self, grant: Grant, destination: &mut [u8]) -> Result<(), Fault> {
    match (grant == self.grant, self.mapping) {
      (false, _) => Err(Fault::Denied),
      (true, None) => Err(Fault::Stale),
      (true, Some(source)) => self
        .layout
        .transfer(source, destination)
        .map_err(|_| Fault::OutOfRange),
    }
  }
}
