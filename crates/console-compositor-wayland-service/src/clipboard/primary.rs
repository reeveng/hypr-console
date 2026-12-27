//! Primary selection is independent of the clipboard. Each focused device gets
//! a fresh offer, invalidated on focus loss even if the owner stays the same.

use console_core_iteration::reject::*;
use super::*;
use crate::protocol::{HandleRequest, RequestContext};
use console_operating_system::wayland::protocols::wp::primary_selection::zv1::server::{
  zwp_primary_selection_device_manager_v1::{self, ZwpPrimarySelectionDeviceManagerV1},
  zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
  zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
  zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};
use std::os::fd::AsFd;

#[derive(Default)]
pub(super) struct Primary {
  selected: Option<ZwpPrimarySelectionSourceV1>,
  devices: Vec<Recipient>,
}

struct Recipient {
  wire: ZwpPrimarySelectionDeviceV1,
  delivered: Delivery<ObjectId>,
  offer: Option<ObjectId>,
}

impl Primary {
  pub(super) fn recipients(&self) -> Result<u64, Never> {
    console_core_number_conversion::fixed_index(self.devices.len())
  }

  pub(super) fn refresh(
    &mut self,
    display: &DisplayHandle,
    focus: Option<&ClientId>,
    sources: &HashMap<ObjectId, Source>,
  ) -> Result<(), Never> {
    for recipient in &mut self.devices {
      let wire = &recipient.wire;
      let focused = wire.client().reject(|client| Some(&client.id()) != focus);
      let (client, source) = match (focused, &self.selected) {
        (Some(recipient_client), Some(selected)) => (recipient_client, selected),
        (None, _) | (_, None) => {
          match recipient.delivered {
            Delivery::Current(_) => wire.selection(None),
            Delivery::Pending => {}
          }

          recipient.offer = None;
          recipient.delivered = Delivery::Pending;
          continue;
        }
      };

      let Ok(change) = Delivery::handle(
        std::mem::take(&mut recipient.delivered),
        DeliveryRequest::Refresh(Some(source.id())),
      );
      recipient.delivered = change.state;
      let id = match change.effect {
        Some(SendSelection(id)) => id,
        None => continue,
      };

      let contents = match sources.get(&id) {
        Some(contents) => contents,
        None => continue,
      };

      match client.create_resource::<ZwpPrimarySelectionOfferV1, _, Desktop>(display, 1, id) {
        Ok(offer) => {
          wire.data_offer(&offer);

          for format in &contents.formats {
            offer.offer(format.clone());
          }

          recipient.offer = Some(offer.id());
          wire.selection(Some(&offer));
        }
        Err(fault) => {
          console_core_logging::debug!("primary selection device disconnected: {fault}")
        }
      }
    }

    Ok(())
  }
}

pub(super) fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, ZwpPrimarySelectionDeviceManagerV1, ()>(1, ());
  Ok(())
}

impl crate::protocol::SimpleGlobal for ZwpPrimarySelectionDeviceManagerV1 {}

impl HandleRequest<ZwpPrimarySelectionDeviceManagerV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ZwpPrimarySelectionDeviceManagerV1,
    request: zwp_primary_selection_device_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_primary_selection_device_manager_v1::{
      REQ_CREATE_SOURCE_SINCE, REQ_DESTROY_SINCE, REQ_GET_DEVICE_SINCE, Request,
    };
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_CREATE_SOURCE_SINCE.., Request::CreateSource { id }) => {
        let source = data.init(id, ());
        let _previous = state
          .clipboard
          .sources
          .insert(source.id(), Source::default());
      }
      (REQ_GET_DEVICE_SINCE.., Request::GetDevice { id, seat: _ }) => {
        state.clipboard.primary.devices.push(Recipient {
          wire: data.init(id, ()),
          delivered: Delivery::Pending,
          offer: None,
        });
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<ZwpPrimarySelectionSourceV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ZwpPrimarySelectionSourceV1,
    request: zwp_primary_selection_source_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_primary_selection_source_v1::{REQ_DESTROY_SINCE, REQ_OFFER_SINCE, Request};
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_OFFER_SINCE.., Request::Offer { mime_type }) => {
        match state.clipboard.sources.get_mut(&wire.id()) {
          Some(source) => {
            let Ok(()) = source.add_format(mime_type);
          }
          None => {}
        }
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ZwpPrimarySelectionSourceV1,
    _: &(),
  ) -> Result<(), Never> {
    let _removed = state.clipboard.sources.remove(&wire.id());
    let _selected = state
      .clipboard
      .primary
      .selected
      .take_if(|selected| selected == wire);

    Ok(())
  }
}

impl HandleRequest<ZwpPrimarySelectionDeviceV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ZwpPrimarySelectionDeviceV1,
    request: zwp_primary_selection_device_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_primary_selection_device_v1::{REQ_DESTROY_SINCE, REQ_SET_SELECTION_SINCE, Request};
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_SET_SELECTION_SINCE.., Request::SetSelection { source, serial }) => {
        let Ok(access) = state.selection_access(wire.id(), serial);

        match access {
          SelectionAccess::Denied => return Ok(()),
          SelectionAccess::Granted => {}
        }

        match &source {
          Some(selected) => match state
            .clipboard
            .sources
            .get_mut(&selected.id())
            .map(Source::claim_selection)
          {
            Some(Ok(SelectionClaim::Granted)) => {}
            Some(Ok(SelectionClaim::AlreadyUsed | SelectionClaim::ConfiguredForDrag)) | None => {
              return Ok(());
            }
          },
          None => {}
        }

        match std::mem::replace(&mut state.clipboard.primary.selected, source) {
          Some(previous) => previous.cancelled(),
          None => {}
        }
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ZwpPrimarySelectionDeviceV1,
    _: &(),
  ) -> Result<(), Never> {
    state
      .clipboard
      .primary
      .devices
      .retain(|recipient| recipient.wire != *wire);

    Ok(())
  }
}

impl HandleRequest<ZwpPrimarySelectionOfferV1, ObjectId> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ZwpPrimarySelectionOfferV1,
    request: zwp_primary_selection_offer_v1::Request,
    owner: &ObjectId,
    RequestContext { client, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_primary_selection_offer_v1::{REQ_DESTROY_SINCE, REQ_RECEIVE_SINCE, Request};
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_RECEIVE_SINCE.., Request::Receive { mime_type, fd }) => {
        let Ok(focused) = state.clipboard_client();
        let primary = &state.clipboard.primary;
        let allowed = primary.selected.as_ref().reject(|source| {
          focused != Some(client.id())
            || source.id() != *owner
            || !primary
              .devices
              .iter()
              .any(|device| device.offer.as_ref() == Some(&wire.id()))
            || !state
              .clipboard
              .sources
              .get(owner)
              .is_some_and(|contents| contents.formats.contains(&mime_type))
        });

        match allowed {
          Some(source) => source.send(mime_type, fd.as_fd()),
          None => {}
        }
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }
}
