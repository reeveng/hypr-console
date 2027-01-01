//! Tear down contacts that were delivered to a destroyed touch resource.
use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext};
use console_core_never::Never;
use console_operating_system::wayland::server::backend::ClientId;
use console_operating_system::wayland::server::protocol::wl_touch::{self, WlTouch};

impl HandleRequest<WlTouch, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &WlTouch,
    _: wl_touch::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(desktop: &mut Self, _: ClientId, wire: &WlTouch, _: &()) -> Result<(), Never> {
    match desktop.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.remove_touch(wire);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}
