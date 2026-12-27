//! Event delegates for queues whose handlers need only the proxy and queue handle.
//! Interfaces creating child objects override the initializer with event_created_child!.

pub use wayland_client::*;

use console_core_never::Never;
use globals::GlobalListContents;
use protocol::wl_registry::WlRegistry;

pub type EventResult = Result<(), Never>;

pub trait HandleEvent<Wire: Proxy, Data>: Sized {
  fn event(
    state: &mut Self,
    proxy: &Wire,
    event: Wire::Event,
    data: &Data,
    queue: &QueueHandle<Self>,
  ) -> EventResult;

  event_created_child!(Self, Wire, []);
}

pub struct QueueEvents;

impl<Wire: Proxy, Data, State> Dispatch<Wire, Data, State> for QueueEvents
where
  State: Dispatch<Wire, Data> + HandleEvent<Wire, Data>,
{
  fn event(
    state: &mut State,
    proxy: &Wire,
    event: Wire::Event,
    data: &Data,
    _: &Connection,
    queue: &QueueHandle<State>,
  ) {
    let Ok(()) = HandleEvent::event(state, proxy, event, data, queue);
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "Wayland Dispatch requires the child proxy data as an Arc and this delegate forwards the handle without cloning it"
    )
  )]
  fn event_created_child(
    opcode: u16,
    queue: &QueueHandle<State>,
  ) -> std::sync::Arc<dyn backend::ObjectData> {
    <State as HandleEvent<Wire, Data>>::event_created_child(opcode, queue)
  }
}

pub struct RegistryEvents;

impl<State: Dispatch<WlRegistry, GlobalListContents>>
  Dispatch<WlRegistry, GlobalListContents, State> for RegistryEvents
{
  fn event(
    _: &mut State,
    _: &WlRegistry,
    _: <WlRegistry as Proxy>::Event,
    _: &GlobalListContents,
    _: &Connection,
    _: &QueueHandle<State>,
  ) {
  }
}
