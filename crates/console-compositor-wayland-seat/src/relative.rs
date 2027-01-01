//! Relative pointers retire with their parent and only see their client's events.
use super::{Seat, wl_pointer, wl_seat};
use console_compositor_core::input::RelativeMotion;
use console_core_computer_concepts::Bit;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_operating_system::wayland::protocols::wp::relative_pointer::zv1::server::zwp_relative_pointer_v1::ZwpRelativePointerV1;
use console_operating_system::wayland::server::Resource;

pub(super) struct RelativePointer {
  parent: wl_pointer::WlPointer,
  wire: ZwpRelativePointerV1,
}

impl Seat {
  pub fn add_relative_pointer(
    &mut self,
    parent: wl_pointer::WlPointer,
    wire: ZwpRelativePointerV1,
  ) -> Result<(), Never> {
    let Ok(known) = self.known_pointer(&parent);
    if let Some(()) = known {
      self
        .relative_pointers
        .push(RelativePointer { parent, wire });
    }
    Ok(())
  }

  pub fn remove_relative_pointer(&mut self, wire: &ZwpRelativePointerV1) -> Result<(), Never> {
    self
      .relative_pointers
      .retain(|pointer| pointer.wire != *wire);
    Ok(())
  }

  pub(super) fn release_relative_pointers(
    &mut self,
    parent: &wl_pointer::WlPointer,
  ) -> Result<(), Never> {
    self
      .relative_pointers
      .retain(|pointer| pointer.parent != *parent);

    Ok(())
  }

  pub fn relative_motion(&self, motion: RelativeMotion) -> Result<(), Never> {
    let Ok(target) = self.pointer_focus.target();
    let available = Bit::from(self.available.contains(wl_seat::Capability::Pointer));
    let living_target = target.reject(|entry| !entry.surface.is_alive());
    let focused = match (available, living_target) {
      (Bit::One, Some(focused_target)) => focused_target.surface.id(),
      (Bit::One, None) | (Bit::Zero, _) => return Ok(()),
    };
    let Ok(high) = fitted::<u64, u32>(motion.microseconds.wrapping_shr(u32::BITS));
    let Ok(low) = fitted::<u64, u32>(motion.microseconds & u64::from(u32::MAX));

    for pointer in self
      .relative_pointers
      .iter()
      .reject(|pointer| !pointer.wire.is_alive())
      .reject(|pointer| !pointer.parent.is_alive())
      .reject(|pointer| !pointer.wire.id().same_client_as(&focused))
    {
      pointer.wire.relative_motion(
        high,
        low,
        motion.delta.x,
        motion.delta.y,
        motion.unaccelerated.x,
        motion.unaccelerated.y,
      );
    }

    Ok(())
  }
}
