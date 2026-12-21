//! Clipboard history observes the same selection as the focused client.
//! Offers expire on replacement and cannot be read while locked.

use super::*;
use console_wayland::protocols::ext::data_control::v1::server::{
  ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
  ext_data_control_manager_v1::{self, ExtDataControlManagerV1},
  ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
  ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use std::os::fd::{AsFd, BorrowedFd};

#[derive(Clone, PartialEq, Eq)]
pub enum Selection {
  Client(wl_data_source::WlDataSource),
  History(ExtDataControlSourceV1),
}

impl Selection {
  pub(super) fn id(&self) -> Result<ObjectId, Never> {
    Ok(match self {
      Self::Client(source) => source.id(),
      Self::History(source) => source.id(),
    })
  }

  pub(super) fn send(&self, mime: String, fd: BorrowedFd<'_>) -> Result<(), Never> {
    match self {
      Self::Client(source) => source.send(mime, fd),
      Self::History(source) => source.send(mime, fd),
    }

    Ok(())
  }

  pub(super) fn cancelled(&self) -> Result<(), Never> {
    match self {
      Self::Client(source) => source.cancelled(),
      Self::History(source) => source.cancelled(),
    }

    Ok(())
  }
}

pub(super) struct Watcher {
  device: ExtDataControlDeviceV1,
  delivered: Delivery<ObjectId>,
}

impl Clipboard {
  fn select_history(
    &mut self,
    offered: Option<ExtDataControlSourceV1>,
    wire: &ExtDataControlDeviceV1,
  ) -> Result<(), Never> {
    let selected = match offered {
      Some(source) => {
        let contents = match self.sources.get_mut(&source.id()) {
          Some(contents) => contents,
          None => return Ok(()),
        };
        let Ok(claim) = contents.claim_selection();

        match claim {
          SelectionClaim::Granted => Some(Selection::History(source)),
          SelectionClaim::AlreadyUsed | SelectionClaim::ConfiguredForDrag => {
            wire.post_error(
              ext_data_control_device_v1::Error::UsedSource,
              "selection source already used",
            );

            return Ok(());
          }
        }
      }
      None => None,
    };

    self.replace_selection(selected)
  }

  pub(crate) fn refresh_watchers(
    &mut self,
    display: &DisplayHandle,
    lock: LockStatus,
  ) -> Result<(), Never> {
    let current = match lock {
      LockStatus::Locked => None,
      LockStatus::Unlocked => self.selected.as_ref(),
    };

    for watcher in &mut self.watchers {
      let device = &watcher.device;
      let client = match device.client() {
        Some(client) => client,
        None => continue,
      };
      let source = match current {
        None => {
          match watcher.delivered {
            Delivery::Current(_) => device.selection(None),
            Delivery::Pending => {}
          }

          watcher.delivered = Delivery::Pending;
          continue;
        }
        Some(source) => source,
      };
      let Ok(source_id) = source.id();
      let Ok(change) = Delivery::handle(
        std::mem::take(&mut watcher.delivered),
        DeliveryRequest::Refresh(Some(source_id.clone())),
      );
      watcher.delivered = change.state;

      match change.effect {
        None => continue,
        Some(SendSelection(_)) => {}
      }

      let contents = match self.sources.get(&source_id) {
        Some(contents) => contents,
        None => continue,
      };

      match client.create_resource::<ExtDataControlOfferV1, _, Desktop>(
        display,
        1,
        source.clone(),
      ) {
        Ok(offer) => {
          device.data_offer(&offer);

          for format in &contents.formats {
            offer.offer(format.clone());
          }

          device.selection(Some(&offer));
        }
        Err(why) => console_core_logging::debug!("clipboard watcher disconnected: {why}"),
      }
    }

    Ok(())
  }
}

pub(super) fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, ExtDataControlManagerV1, ()>(1, ());
  Ok(())
}

impl GlobalDispatch<ExtDataControlManagerV1, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<ExtDataControlManagerV1>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let _bound = data.init(resource, ());
  }
}

impl Dispatch<ExtDataControlManagerV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    _: &Client,
    wire: &ExtDataControlManagerV1,
    request: ext_data_control_manager_v1::Request,
    _: &(),
    _: &DisplayHandle,
    data: &mut DataInit<'_, Self>,
  ) {
    use ext_data_control_manager_v1::{
      REQ_CREATE_DATA_SOURCE_SINCE, REQ_DESTROY_SINCE, REQ_GET_DATA_DEVICE_SINCE, Request,
    };
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_GET_DATA_DEVICE_SINCE.., Request::GetDataDevice { id, .. }) => {
        let device = data.init(id, ());
        device.selection(None);
        state.clipboard.watchers.push(Watcher {
          device,
          delivered: Delivery::Pending,
        });
      }
      (REQ_CREATE_DATA_SOURCE_SINCE.., Request::CreateDataSource { id }) => {
        let bound = data.init(id, ());
        let _old = state
          .clipboard
          .sources
          .insert(bound.id(), Source::default());
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }
  }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    _: &Client,
    wire: &ExtDataControlDeviceV1,
    request: ext_data_control_device_v1::Request,
    _: &(),
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use ext_data_control_device_v1::{
      REQ_DESTROY_SINCE, REQ_SET_PRIMARY_SELECTION_SINCE, REQ_SET_SELECTION_SINCE, Request,
    };

    match state.lock_status() {
      Ok(LockStatus::Locked) => return,
      Ok(LockStatus::Unlocked) => {}
    }

    match (wire.version(), request) {
      (REQ_SET_SELECTION_SINCE.., Request::SetSelection { source }) => {
        let Ok(()) = state.clipboard.select_history(source, wire);
      }
      (REQ_SET_PRIMARY_SELECTION_SINCE.., Request::SetPrimarySelection { .. })
      | (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {}
    }
  }

  fn destroyed(state: &mut Self, _: ClientId, device: &ExtDataControlDeviceV1, _: &()) {
    state
      .clipboard
      .watchers
      .retain(|watcher| watcher.device != *device);
  }
}

impl Dispatch<ExtDataControlSourceV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    _: &Client,
    wire: &ExtDataControlSourceV1,
    request: ext_data_control_source_v1::Request,
    _: &(),
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use ext_data_control_source_v1::{REQ_OFFER_SINCE, Request};

    match (wire.version(), request) {
      (REQ_OFFER_SINCE.., Request::Offer { mime_type }) => {
        match state.clipboard.sources.get_mut(&wire.id()) {
          Some(source) => {
            let Ok(()) = source.add_format(mime_type);
          }
          None => {}
        }
      }
      (_, _) => {}
    }
  }

  fn destroyed(state: &mut Self, _: ClientId, wire: &ExtDataControlSourceV1, _: &()) {
    let clipboard = &mut state.clipboard;
    let _removed = clipboard.sources.remove(&wire.id());

    match clipboard.selected.take_if(|selected| {
      let Ok(id) = selected.id();

      id == wire.id()
    }) {
      Some(source) => {
        drop(source);
        let Ok(()) = clipboard.changed();
      }
      None => {}
    }
  }
}

impl Dispatch<ExtDataControlOfferV1, Selection> for Desktop {
  fn request(
    state: &mut Self,
    _: &Client,
    wire: &ExtDataControlOfferV1,
    request: ext_data_control_offer_v1::Request,
    source: &Selection,
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use ext_data_control_offer_v1::{REQ_RECEIVE_SINCE, Request};

    match (wire.version(), request, state.lock_status()) {
      (REQ_RECEIVE_SINCE.., Request::Receive { mime_type, fd }, Ok(LockStatus::Unlocked)) => {
        let Ok(source_id) = source.id();
        let permitted = state.clipboard.selected.as_ref() == Some(source)
          && state
            .clipboard
            .sources
            .get(&source_id)
            .is_some_and(|contents| contents.formats.contains(&mime_type));

        match console_core_computer_concepts::Equality::from(permitted) {
          console_core_computer_concepts::Equality::Equal => {
            let Ok(()) = source.send(mime_type, fd.as_fd());
          }
          console_core_computer_concepts::Equality::Unequal => {}
        }
      }
      (_, _, _) => {}
    }
  }
}
