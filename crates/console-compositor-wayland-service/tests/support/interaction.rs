//! Dedicated-session workloads for partial updates and input under client load.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use super::*;
use console_core_geometry::Size;
use console_operating_system::wayland::protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1;
use console_operating_system::wayland::protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;
use std::os::unix::fs::FileExt;

pub(super) struct Motion {
  pub backlog: u32,
  pub ordinal: u32,
}

impl WindowBenchmark<'_> {
  pub(super) fn prepare_partial_damage(&mut self) -> Result<()> {
    let (width, height) = Self::prepare_width()?;

    let size = Size { width, height };
    let (_, dark) = desktop_shell::pixels(self.client, size)?;
    let (file, light) = desktop_shell::pixels(self.client, size)?;
    let columns = u64::try_from(width)?;
    let stride = columns.within_limits_multiply(4);

    Self::prepare_row(&file, stride)?;

    self.dark = dark;
    self.light = light;
    let surface = &self.window.surface;
    surface.attach(Some(&self.dark), 0, 0);
    surface.damage(0, 0, width, height);
    let _callback = surface.frame(&self.client.queue.handle(), 0);
    surface.commit();
    wait_for_frame(self.client, 0)
  }

  fn prepare_width() -> Result<(i32, i32)> {
    let [_, _, width, height] = capture_area()?;

    match (width, height) {
      (64..=8192, 64..=8192) => {}
      _ => {
        return Err(Failure::from(
          "partial update needs dimensions from 64 to 8192",
        ));
      }
    }

    Ok((width, height))
  }

  fn prepare_row(file: &std::fs::File, stride: u64) -> Result<()> {
    for row in 0..64 {
      file.write_all_at(&[0xff; 256], stride.within_limits_multiply(row))?;
    }

    Ok(())
  }

  pub(super) fn virtual_pointer(&mut self) -> Result<ZwlrVirtualPointerV1> {
    let handle = self.client.queue.handle();
    let manager: ZwlrVirtualPointerManagerV1 = self.client.globals.bind(&handle, 2..=2, ())?;
    let wire =
      manager.create_virtual_pointer_with_output(Some(&self.client.seat), None, &handle, ());
    self.client.roundtrip()?;
    let _pointer = self.client.seat.get_pointer(&handle, ());
    wire.motion_absolute(1, 40, 50, 100, 100);
    wire.frame();
    wait_for_event(
      self.client,
      Duration::from_secs(3),
      "benchmark pointer focus",
      |events| Receipt::from(events.pointer_focus.as_ref() == Some(&self.window.surface)),
    )?;

    Ok(wire)
  }

  pub(super) fn motion(
    &mut self,
    wire: &ZwlrVirtualPointerV1,
    Motion { backlog, ordinal }: Motion,
  ) -> Result<Duration> {
    for update in 0..backlog {
      let Ok(buffer) = alternating_buffer(update, [&self.dark, &self.light]);
      let Ok(()) = commit(&self.window, buffer);
    }

    let Ok(x) = Self::motion_wrapping_rem(ordinal);
    self.client.events.pointer_at = None;
    let Ok(start) = SystemMonotonicClock::observe();
    wire.motion_absolute(ordinal.within_limits_add(2), x, 50, 100, 100);
    wire.frame();
    wait_for_event(
      self.client,
      Duration::from_secs(3),
      "pointer motion",
      |events| match Receipt::from(events.pointer_at.is_some()) {
        Receipt::Received => {
          Receipt::from(events.pointer_focus.as_ref() == Some(&self.window.surface))
        }
        Receipt::Pending => Receipt::Pending,
      },
    )?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);

    Ok(elapsed)
  }

  fn motion_wrapping_rem(ordinal: u32) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match ordinal.wrapping_rem(2) {
      0 => 60,
      _ => 40,
    })
  }

  pub(super) fn pointer(&mut self) -> Result<()> {
    let wire = self.virtual_pointer()?;

    for backlog in [0, 32] {
      self.pointer_for_backlog(&wire, backlog)?;
    }

    Ok(())
  }

  fn pointer_for_backlog(&mut self, wire: &ZwlrVirtualPointerV1, backlog: u32) -> Result<()> {
    let mut samples = Vec::new();

    for ordinal in 0_u32..272 {
      let elapsed = self.motion(wire, Motion { backlog, ordinal })?;

      match ordinal {
        0..=15 => {}
        16.. => samples.push(elapsed),
      }
    }

    report(&format!("pointer behind {backlog} commits"), &mut samples)?;
    Ok(())
  }
}
