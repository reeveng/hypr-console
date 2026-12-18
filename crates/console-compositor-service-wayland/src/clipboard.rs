//! Wayland clipboard selection and drag-and-drop. Payloads travel directly between
//! clients over a file descriptor, while the seat controls access.

use crate::desktop::session_lock::LockStatus;
use crate::protocol::unsupported_request;
use crate::{desktop::Desktop, seat::SelectionAccess};
use console_compositor_core::transfer::Actions;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_wayland::server::backend::{ClientId, ObjectId};
use console_wayland::server::protocol::{
  wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source,
};
use console_wayland::server::{
  Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use std::collections::HashMap;

mod control;
mod drag;
mod primary;
use control::Selection;
pub use drag::{DragProgress, DragStart};

#[derive(Default)]
struct Source {
  formats: Vec<String>,
  phase: SourcePhase,
}

#[derive(Default)]
enum SourcePhase {
  #[default]
  Offered,
  DragActions(Actions),
  DragUsed,
  Selection,
}

enum SelectionClaim {
  Granted,
  AlreadyUsed,
  ConfiguredForDrag,
}

impl Source {
  fn add_format(&mut self, mime_type: String) -> Result<(), Never> {
    match self.phase {
      SourcePhase::Offered | SourcePhase::DragActions(_) => {
        self.formats.extend(
          (self.formats.len() < 64
            && mime_type.len() <= 256
            && !self.formats.contains(&mime_type))
          .then_some(mime_type),
        );
      }
      SourcePhase::Selection | SourcePhase::DragUsed => {}
    }

    Ok(())
  }

  fn claim_selection(&mut self) -> Result<SelectionClaim, Never> {
    Ok(match self.phase {
      SourcePhase::Offered => {
        self.phase = SourcePhase::Selection;
        SelectionClaim::Granted
      }
      SourcePhase::Selection => SelectionClaim::AlreadyUsed,
      SourcePhase::DragActions(_) | SourcePhase::DragUsed => SelectionClaim::ConfiguredForDrag,
    })
  }

  fn configure_drag(&mut self, actions: Actions) -> Result<(), wl_data_source::Error> {
    match self.phase {
      SourcePhase::Offered => {
        self.phase = SourcePhase::DragActions(actions);
        Ok(())
      }
      SourcePhase::DragActions(_) | SourcePhase::DragUsed | SourcePhase::Selection => {
        Err(wl_data_source::Error::InvalidSource)
      }
    }
  }

  fn claim_drag(&mut self) -> Result<Actions, wl_data_device::Error> {
    let actions = match self.phase {
      SourcePhase::Offered => Actions::COPY,
      SourcePhase::DragActions(actions) => actions,
      SourcePhase::DragUsed | SourcePhase::Selection => {
        return Err(wl_data_device::Error::UsedSource);
      }
    };
    self.phase = SourcePhase::DragUsed;

    Ok(actions)
  }
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Delivery<Client> {
  #[default]
  Pending,
  Current(Client),
}

enum DeliveryRequest<Client> {
  Changed,
  Refresh(Option<Client>),
}

#[derive(Debug, PartialEq, Eq)]
struct SendSelection<Client>(Client);

impl<Client> EffectDependencies for SendSelection<Client> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

impl<Client: Clone + Eq> SingleEffectMachine for Delivery<Client> {
  type Input = ();
  type State = Self;
  type Request = DeliveryRequest<Client>;
  type Effect = SendSelection<Client>;

  fn initialize(
    _: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(state) => state,
        None => Self::Pending,
      },
      effect: None,
    })
  }

  fn handle(
    state: Self,
    request: Self::Request,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    let (next, effect) = match request {
      DeliveryRequest::Changed | DeliveryRequest::Refresh(None) => (Self::Pending, None),
      DeliveryRequest::Refresh(Some(client)) => {
        let changed = match state {
          Self::Current(previous) => previous != client,
          Self::Pending => true,
        };
        let effect = changed.then(|| SendSelection(client.clone()));
        (Self::Current(client), effect)
      }
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

pub enum Offer {
  Selection(Selection),
  Drag,
}

#[derive(Default)]
pub struct Clipboard {
  primary: primary::Primary,
  devices: Vec<wl_data_device::WlDataDevice>,
  sources: HashMap<ObjectId, Source>,
  selected: Option<Selection>,
  watchers: Vec<control::Watcher>,
  delivery: Delivery<ClientId>,
  dragging: Option<drag::Active>,
  drops: HashMap<ObjectId, drag::Dropped>,
}

impl Clipboard {
  pub fn recipients(&self) -> Result<u64, Never> {
    let Ok(primary) = self.primary.recipients();
    let Ok(clipboard) = console_core_number_conversion::fixed_index(self.devices.len());
    Ok(primary.saturating_add(clipboard))
  }

  fn advance(
    &mut self,
    request: DeliveryRequest<ClientId>,
  ) -> Result<Option<SendSelection<ClientId>>, Never> {
    let Ok(SingleTransition { state, effect }) =
      Delivery::handle(core::mem::take(&mut self.delivery), request);
    self.delivery = state;
    Ok(effect)
  }

  fn changed(&mut self) -> Result<(), Never> {
    let Ok(_no_delivery_until_refresh) = self.advance(DeliveryRequest::Changed);

    Ok(())
  }

  pub fn refresh(
    &mut self,
    display: &DisplayHandle,
    focus: Option<ClientId>,
  ) -> Result<(), Never> {
    let Ok(()) = self.primary.refresh(display, focus.as_ref(), &self.sources);
    let Ok(delivery) = self.advance(DeliveryRequest::Refresh(focus));
    let focused = match delivery {
      Some(SendSelection(focused)) => focused,
      None => return Ok(()),
    };

    let selected = self.selected.as_ref().and_then(|source| {
      let Ok(source_id) = source.id();
      self
        .sources
        .get(&source_id)
        .map(|contents| (source, contents))
    });

    for (device, client) in self.devices.iter().filter_map(|device| {
      device
        .client()
        .filter(|client| client.id() == focused)
        .map(|client| (device, client))
    }) {
      match selected {
        Some((source, contents)) => {
          let Ok(()) = send_offer(display, &client, device, source, contents);
        }
        None => device.selection(None),
      }
    }

    Ok(())
  }

  fn select(&mut self, source: Option<wl_data_source::WlDataSource>) -> Result<(), Never> {
    match source.as_ref() {
      Some(selected) => {
        let details = {
          let optional_details = self.sources.get_mut(&selected.id());

          match optional_details {
            Some(matched_details) => matched_details,
            ::core::option::Option::None => return Ok(()),
          }
        };

        let Ok(claim) = details.claim_selection();

        match claim {
          SelectionClaim::Granted => {}
          SelectionClaim::ConfiguredForDrag => {
            selected.post_error(
              wl_data_source::Error::InvalidSource,
              "a drag source cannot own the clipboard",
            );
            return Ok(());
          }
          SelectionClaim::AlreadyUsed => return Ok(()),
        }
      }
      ::core::option::Option::None => {}
    }

    self.replace_selection(source.map(Selection::Client))
  }

  fn replace_selection(&mut self, source: Option<Selection>) -> Result<(), Never> {
    match core::mem::replace(&mut self.selected, source) {
      Some(previous) => {
        let Ok(()) = previous.cancelled();
      }
      ::core::option::Option::None => {}
    }

    self.changed()
  }
}

fn send_offer(
  display: &DisplayHandle,
  client: &Client,
  device: &wl_data_device::WlDataDevice,
  source: &Selection,
  contents: &Source,
) -> Result<(), Never> {
  let Ok(offered) = create_offer(
    display,
    client,
    device,
    contents,
    Offer::Selection(source.clone()),
  );

  match offered {
    Some(offer) => device.selection(Some(&offer)),
    None => {}
  }

  Ok(())
}

fn create_offer(
  display: &DisplayHandle,
  client: &Client,
  device: &wl_data_device::WlDataDevice,
  contents: &Source,
  usage: Offer,
) -> Result<Option<wl_data_offer::WlDataOffer>, Never> {
  let offered = client.create_resource::<wl_data_offer::WlDataOffer, _, Desktop>(
    display,
    device.version(),
    usage,
  );

  match offered {
    Ok(offer) => {
      device.data_offer(&offer);

      for format in &contents.formats {
        offer.offer(format.clone());
      }

      Ok(Some(offer))
    }
    Err(fault) => {
      console_core_logging::debug!("could not create data offer: {fault}");
      Ok(None)
    }
  }
}

pub fn register(display: &DisplayHandle) -> Result<(), Never> {
  let Ok(()) = control::register(display);
  let Ok(()) = primary::register(display);
  let _global =
    display.create_global::<Desktop, wl_data_device_manager::WlDataDeviceManager, ()>(3, ());

  Ok(())
}

impl GlobalDispatch<wl_data_device_manager::WlDataDeviceManager, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<wl_data_device_manager::WlDataDeviceManager>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let _bound = data.init(resource, ());
  }
}

impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for Desktop {
  fn request(
    state: &mut Self,
    _: &Client,
    manager: &wl_data_device_manager::WlDataDeviceManager,
    request: wl_data_device_manager::Request,
    _: &(),
    _: &DisplayHandle,
    data: &mut DataInit<'_, Self>,
  ) {
    use wl_data_device_manager::{
      REQ_CREATE_DATA_SOURCE_SINCE, REQ_GET_DATA_DEVICE_SINCE, Request,
    };
    let opcode = request.opcode();

    match (manager.version(), request) {
      (REQ_CREATE_DATA_SOURCE_SINCE.., Request::CreateDataSource { id }) => {
        let bound = data.init(id, ());
        let _previous = state
          .clipboard
          .sources
          .insert(bound.id(), Source::default());
      }
      (REQ_GET_DATA_DEVICE_SINCE.., Request::GetDataDevice { id, seat: _ }) => {
        let bound = data.init(id, ());
        state.clipboard.devices.push(bound);
        let Ok(()) = state.clipboard.changed();
      }
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
      }
    }
  }
}

impl Dispatch<wl_data_source::WlDataSource, ()> for Desktop {
  fn request(
    state: &mut Self,
    _: &Client,
    resource: &wl_data_source::WlDataSource,
    request: wl_data_source::Request,
    _: &(),
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use wl_data_source::{REQ_DESTROY_SINCE, REQ_OFFER_SINCE, REQ_SET_ACTIONS_SINCE, Request};
    let source = match state.clipboard.sources.get_mut(&resource.id()) {
      Some(source) => source,
      None => return,
    };
    let opcode = request.opcode();

    match (resource.version(), request) {
      (REQ_OFFER_SINCE.., Request::Offer { mime_type }) => {
        let Ok(()) = source.add_format(mime_type);
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (
        REQ_SET_ACTIONS_SINCE..,
        Request::SetActions {
          dnd_actions: WEnum::Value(mask),
        },
      ) => {
        let Ok(actions) = drag::actions(mask);

        match source.configure_drag(actions) {
          Ok(()) => {}
          Err(fault) => resource.post_error(fault, "data source was already configured"),
        }
      }
      (
        REQ_SET_ACTIONS_SINCE..,
        Request::SetActions {
          dnd_actions: WEnum::Unknown(_),
        },
      ) => {
        resource.post_error(
          wl_data_source::Error::InvalidActionMask,
          "unknown drag action",
        );
      }
      (_, _) => {
        let Ok(()) = unsupported_request(resource, opcode);
      }
    }
  }

  fn destroyed(state: &mut Self, _: ClientId, resource: &wl_data_source::WlDataSource, _: &()) {
    let _removed = state.clipboard.sources.remove(&resource.id());
    let Ok(progress) = state.clipboard.source_destroyed(resource);
    let Ok(()) = state.data_drag_changed(progress);

    let destroyed = state
      .clipboard
      .selected
      .take_if(|selected| {
        let Ok(id) = selected.id();

        id == resource.id()
      });

    match destroyed {
      Some(source) => {
        drop(source);
        let Ok(()) = state.clipboard.changed();
      }
      None => {}
    }
  }
}

impl Desktop {
  fn selection_access(&self, device: ObjectId, serial: u32) -> Result<SelectionAccess, Never> {
    match (&self.seat, self.lock_status()) {
      (Some(seat), Ok(LockStatus::Unlocked)) => seat.selection_access(device, serial),
      (None, _) | (_, Ok(LockStatus::Locked)) => Ok(SelectionAccess::Denied),
    }
  }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for Desktop {
  fn request(
    state: &mut Self,
    _: &Client,
    resource: &wl_data_device::WlDataDevice,
    request: wl_data_device::Request,
    _: &(),
    display: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use wl_data_device::{
      REQ_RELEASE_SINCE, REQ_SET_SELECTION_SINCE, REQ_START_DRAG_SINCE, Request,
    };
    let opcode = request.opcode();

    match (resource.version(), request) {
      (REQ_SET_SELECTION_SINCE.., Request::SetSelection { source, serial }) => {
        let Ok(access) = state.selection_access(resource.id(), serial);

        match access {
          SelectionAccess::Granted => {
            let Ok(()) = state.clipboard.select(source);
          }
          SelectionAccess::Denied => {}
        }
      }
      (
        REQ_START_DRAG_SINCE..,
        Request::StartDrag {
          source,
          origin,
          icon,
          serial,
        },
      ) => {
        let Ok(()) = state.start_data_drag(display, resource, source, origin, icon, serial);
      }
      (REQ_RELEASE_SINCE.., Request::Release) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(resource, opcode);
      }
    }
  }

  fn destroyed(state: &mut Self, _: ClientId, resource: &wl_data_device::WlDataDevice, _: &()) {
    state.clipboard.devices.retain(|device| device != resource);
    let Ok(()) = state.clipboard.device_destroyed(resource);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn selection_changes_coalesce_until_the_next_focused_delivery() {
    let Ok(initial) = Delivery::<u32>::initialize(&(), None);
    let Ok(first) = Delivery::handle(initial.state, DeliveryRequest::Refresh(Some(1)));
    assert_eq!(first.effect, Some(SendSelection(1)));

    let Ok(changed) = Delivery::handle(first.state, DeliveryRequest::Changed);
    assert_eq!(changed.effect, None);
    let Ok(changed_again) = Delivery::handle(changed.state, DeliveryRequest::Changed);
    assert_eq!(changed_again.effect, None);
    let Ok(sent) = Delivery::handle(changed_again.state, DeliveryRequest::Refresh(Some(1)));
    assert_eq!(sent.effect, Some(SendSelection(1)));
    let Ok(current) = Delivery::handle(sent.state, DeliveryRequest::Refresh(Some(1)));
    assert_eq!(current.effect, None);

    let Ok(last_change) = Delivery::handle(current.state, DeliveryRequest::Changed);
    let Ok(unfocused) = Delivery::handle(last_change.state, DeliveryRequest::Refresh(None));
    assert_eq!(unfocused.effect, None);
    let Ok(next_client) = Delivery::handle(unfocused.state, DeliveryRequest::Refresh(Some(2)));
    assert_eq!(next_client.effect, Some(SendSelection(2)));
  }
}

impl Dispatch<wl_data_offer::WlDataOffer, Offer> for Desktop {
  fn request(
    state: &mut Self,
    client: &Client,
    resource: &wl_data_offer::WlDataOffer,
    request: wl_data_offer::Request,
    offer: &Offer,
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use wl_data_offer::{
      REQ_ACCEPT_SINCE, REQ_DESTROY_SINCE, REQ_FINISH_SINCE, REQ_RECEIVE_SINCE,
      REQ_SET_ACTIONS_SINCE, Request,
    };
    let source_offered = match offer {
      Offer::Selection(source) => source,
      Offer::Drag => {
        match state.lock_status() {
          Ok(LockStatus::Unlocked) => {
            let Ok(()) = state.clipboard.drag_request(resource, request);
          }
          Ok(LockStatus::Locked) => {}
        }

        return;
      }
    };

    let opcode = request.opcode();

    match (resource.version(), request) {
      (REQ_RECEIVE_SINCE.., Request::Receive { mime_type, fd }) => {
        let Ok(focused) = state.clipboard_client();
        let clipboard = &state.clipboard;
        let receiving = clipboard.selected.as_ref().filter(|source| {
          let Ok(source_id) = source.id();
          focused == Some(client.id())
            && *source == source_offered
            && clipboard
              .sources
              .get(&source_id)
              .is_some_and(|contents| contents.formats.contains(&mime_type))
        });

        match receiving {
          Some(source) => {
            let Ok(()) = source.send(mime_type, std::os::fd::AsFd::as_fd(&fd));
          }
          None => {}
        }
      }
      (REQ_ACCEPT_SINCE.., Request::Accept { .. }) | (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (REQ_FINISH_SINCE.., Request::Finish) => resource.post_error(
        wl_data_offer::Error::InvalidFinish,
        "clipboard offers have no drag to finish",
      ),
      (REQ_SET_ACTIONS_SINCE.., Request::SetActions { .. }) => resource.post_error(
        wl_data_offer::Error::InvalidOffer,
        "clipboard offers have no drag actions",
      ),
      (_, _) => {
        let Ok(()) = unsupported_request(resource, opcode);
      }
    }
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    resource: &wl_data_offer::WlDataOffer,
    offer: &Offer,
  ) {
    match offer {
      Offer::Selection(_) => {}
      Offer::Drag => {
        let Ok(()) = state.clipboard.drag_offer_destroyed(&resource.id());
      }
    }
  }
}
