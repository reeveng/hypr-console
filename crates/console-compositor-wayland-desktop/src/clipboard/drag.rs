//! Wayland data offers for the portable drag gesture. Payloads stay between
//! clients, while the adapter owns their wire objects and offer lifetimes.

use super::*;
use crate::protocol::unsupported_request;
use console_compositor_core::transfer::{
  Action, Actions, DropPermission, Gesture, Motion, Release,
};
use console_compositor_wayland_seat::{EventStamp, PointerTarget};
use console_core_computer_concepts::Equality;
use console_core_geometry::Point;
use console_operating_system::wayland::server::protocol::wl_data_device_manager::DndAction;
use console_operating_system::wayland::server::protocol::wl_surface::WlSurface;
use std::collections::hash_map::Entry;
use std::os::fd::AsFd;

pub struct DragStart {
  pub display: DisplayHandle,
  pub origin: WlSurface,
  pub icon: Option<WlSurface>,
  pub source: Option<wl_data_source::WlDataSource>,
  pub button: u16,
}

pub enum DragProgress {
  Continuing,
  Ended,
}

pub(super) struct Active {
  drag: DragStart,
  actions: Actions,
  gesture: Gesture<u16, Destination>,
}

struct Destination {
  device: wl_data_device::WlDataDevice,
  surface: ObjectId,
  local: Point<i32>,
  offer: DestinationOffer,
}

enum DestinationOffer {
  Local,
  Offered(DragOffer),
  Declined,
}

struct DragOffer {
  resource: wl_data_offer::WlDataOffer,
  action: Option<Action>,
  accepted: Option<String>,
}

pub(super) struct Dropped {
  resource: wl_data_offer::WlDataOffer,
  source: wl_data_source::WlDataSource,
  accepted: Option<String>,
  action: DroppedAction,
}

enum DroppedAction {
  Negotiated,
  Query {
    offered: Actions,
    choice: Option<FinalAction>,
  },
}

#[derive(Clone, Copy)]
enum FinalAction {
  Copy,
  Move,
}

enum Completion {
  Negotiated,
  Ask(FinalAction),
}

enum CanceledBy {
  Release,
  Interruption,
}

const WIRE_ACTIONS: [(Action, DndAction); 3] = [
  (Action::Copy, DndAction::Copy),
  (Action::Move, DndAction::Move),
  (Action::Ask, DndAction::Ask),
];

pub(super) fn actions(mask: DndAction) -> Result<Actions, Never> {
  Actions::from_actions(
    WIRE_ACTIONS
      .into_iter()
      .flat_map(|(action, wire)| mask.contains(wire).then_some(action)),
  )
}

fn wire_actions(actions: Actions) -> Result<DndAction, Never> {
  let mask = WIRE_ACTIONS
    .into_iter()
    .fold(DndAction::empty(), |mask, (action, wire)| {
      match actions.matching(action) {
        Ok(Some(_)) => mask | wire,
        Ok(None) => mask,
      }
    });

  Ok(mask)
}

fn wire_action(action: Option<Action>) -> Result<DndAction, Never> {
  Ok(match action {
    Some(Action::Copy) => DndAction::Copy,
    Some(Action::Move) => DndAction::Move,
    Some(Action::Ask) => DndAction::Ask,
    None => DndAction::empty(),
  })
}

impl Clipboard {
  pub fn dragging(&self) -> Result<Option<&WlSurface>, Never> {
    Ok(self.dragging.as_ref().map(|active| &active.drag.origin))
  }

  pub fn drag_icon(&self) -> Result<Option<&WlSurface>, Never> {
    Ok(
      self
        .dragging
        .as_ref()
        .and_then(|active| active.drag.icon.as_ref()),
    )
  }

  pub fn start_drag(&mut self, drag: DragStart) -> Result<(), wl_data_device::Error> {
    let actions = match drag.source.as_ref() {
      Some(source) => {
        let contents = self
          .sources
          .get_mut(&source.id())
          .ok_or(wl_data_device::Error::UsedSource)?;
        contents.claim_drag()?
      }
      None => Actions::COPY,
    };
    let Ok(gesture) = Gesture::start(drag.button);
    self.dragging = Some(Active {
      drag,
      actions,
      gesture,
    });

    Ok(())
  }

  pub fn drag_motion(
    &mut self,
    hit: Option<PointerTarget>,
    EventStamp { time, serial }: EventStamp,
  ) -> Result<(), Never> {
    let active = match self.dragging.as_mut() {
      Some(active) => active,
      None => return Ok(()),
    };
    let destination = hit.and_then(|pointer| {
      let destination_id = pointer.surface.id();
      let local = active.drag.origin.id().same_client_as(&destination_id);

      match (active.drag.source.as_ref(), local) {
        (None, false) => None,
        _ => self
          .devices
          .iter()
          .rev()
          .reject(|device| !device.is_alive())
          .find(|device| device.id().same_client_as(&destination_id))
          .map(|device| (device, pointer)),
      }
    });
    let focus = destination
      .as_ref()
      .map(|(device, pointer)| (pointer.surface.id(), device.id()));
    let Ok(motion) = active
      .gesture
      .aim(focus, |target| (target.surface.clone(), target.device.id()));

    match (motion, destination) {
      (Motion::Crossing, next) => {
        let Ok(()) = active.leave();

        match next {
          Some((device, pointer)) => {
            let Ok(()) = active.enter(device, pointer, serial, &self.sources);
          }
          None => {}
        }
      }
      (Motion::Inside, Some((_device, pointer))) => {
        let Ok(()) = active.motion(pointer, time);
      }
      (Motion::Inside, None) | (Motion::Outside, _) => {}
    }

    Ok(())
  }

  pub fn release_drag(&mut self, button: u16) -> Result<DragProgress, Never> {
    let active = match self.dragging.take() {
      Some(active) => active,
      None => return Ok(DragProgress::Continuing),
    };
    self.release_drag_with_active(button, active)
  }

  fn release_drag_with_active(
    &mut self,
    button: u16,
    active: Active,
  ) -> Result<DragProgress, Never> {
    let Ok(permission) = active.permission();
    let Ok(release) = active.gesture.release(button, permission);

    Ok(match release {
      Release::Continue => {
        self.dragging = Some(active);
        DragProgress::Continuing
      }
      Release::Drop => {
        let Ok(dropped) = active.drop_data();

        match dropped {
          Some(transfer) => {
            let _earlier = self.drops.insert(transfer.resource.id(), transfer);
          }
          None => {}
        }

        DragProgress::Ended
      }
      Release::Cancel => {
        let Ok(()) = active.cancel(CanceledBy::Release);
        DragProgress::Ended
      }
    })
  }

  pub fn cancel_drag(&mut self) -> Result<(), Never> {
    match self.dragging.take() {
      Some(active) => active.cancel(CanceledBy::Interruption),
      None => Ok(()),
    }
  }

  pub fn cancel_transfers(&mut self) -> Result<(), Never> {
    let Ok(()) = self.cancel_drag();

    #[allow(
      clippy::iter_over_hash_type,
      reason = "cancelling one pending drop does not observe or modify any other transfer"
    )]
    for (_, transfer) in self.drops.drain() {
      let Ok(()) = transfer.cancel();
    }

    Ok(())
  }

  pub fn drag_surface_unmapped(&mut self, id: &ObjectId) -> Result<(), Never> {
    let active = match self.dragging.as_mut() {
      Some(active) => active,
      None => return Ok(()),
    };

    match Equality::from(active.drag.origin.id() == *id) {
      Equality::Equal => self.cancel_drag(),
      Equality::Unequal => active.leave_when(|target| Equality::from(target.surface == *id)),
    }
  }

  pub fn drag_surface_destroyed(&mut self, id: &ObjectId) -> Result<(), Never> {
    match self.dragging.as_mut() {
      Some(active) => {
        let _removed = active.drag.icon.take_if(|icon| icon.id() == *id);
      }
      None => {}
    }

    self.drag_surface_unmapped(id)
  }

  pub(super) fn source_destroyed(
    &mut self,
    source: &wl_data_source::WlDataSource,
  ) -> Result<DragProgress, Never> {
    let active = self
      .dragging
      .as_ref()
      .and_then(|active| active.drag.source.as_ref());

    self.drops.retain(|_, drop| drop.source != *source);

    Ok(match Equality::from(active == Some(source)) {
      Equality::Equal => {
        let Ok(()) = self.cancel_drag();

        DragProgress::Ended
      }
      Equality::Unequal => DragProgress::Continuing,
    })
  }

  pub(super) fn device_destroyed(
    &mut self,
    device: &wl_data_device::WlDataDevice,
  ) -> Result<(), Never> {
    match self.dragging.as_mut() {
      Some(active) => active.leave_when(|target| Equality::from(target.device == *device)),
      None => Ok(()),
    }
  }

  fn active_offer<'drag>(
    dragging: &'drag mut Option<Active>,
    id: &ObjectId,
  ) -> Result<
    Option<(
      &'drag wl_data_source::WlDataSource,
      Actions,
      &'drag mut DragOffer,
    )>,
    Never,
  > {
    Ok(dragging.as_mut().and_then(|active| {
      let source = active.drag.source.as_ref()?;
      let Ok(entered) = active.gesture.target_mut();
      let target = entered?;
      let offer = match &mut target.offer {
        DestinationOffer::Offered(offer) => offer,
        DestinationOffer::Local | DestinationOffer::Declined => return None,
      };

      (offer.resource.id() == *id).then_some((source, active.actions, offer))
    }))
  }

  pub(super) fn drag_request(
    &mut self,
    resource: &wl_data_offer::WlDataOffer,
    request: wl_data_offer::Request,
  ) -> Result<(), Never> {
    let opcode = request.opcode();

    match (resource.version(), request) {
      (wl_data_offer::REQ_ACCEPT_SINCE.., wl_data_offer::Request::Accept { mime_type, .. }) => {
        self.accept_drag(&resource.id(), mime_type)
      }
      (wl_data_offer::REQ_RECEIVE_SINCE.., wl_data_offer::Request::Receive { mime_type, fd }) => {
        self.receive_drag(&resource.id(), mime_type, fd.as_fd())
      }
      (
        wl_data_offer::REQ_SET_ACTIONS_SINCE..,
        wl_data_offer::Request::SetActions {
          dnd_actions,
          preferred_action,
        },
      ) => self.drag_request_for_set_actions(resource, dnd_actions, preferred_action),
      (wl_data_offer::REQ_FINISH_SINCE.., wl_data_offer::Request::Finish) => {
        self.finish_drag(resource)
      }
      (wl_data_offer::REQ_DESTROY_SINCE.., wl_data_offer::Request::Destroy) => Ok(()),
      (_, _) => unsupported_request(resource, opcode),
    }
  }

  fn drag_request_for_set_actions(
    &mut self,
    resource: &wl_data_offer::WlDataOffer,
    dnd_actions: WEnum<DndAction>,
    preferred_action: WEnum<DndAction>,
  ) -> Result<(), Never> {
    let permission = destination_actions(dnd_actions, preferred_action);

    match permission {
      Ok((actions, preferred)) => self.negotiate_drag(&resource.id(), actions, preferred),
      Err(error) => {
        resource.post_error(error, "invalid destination drag actions");
        Ok(())
      }
    }
  }

  pub(super) fn drag_offer_destroyed(&mut self, id: &ObjectId) -> Result<(), Never> {
    let entered = self.dragging.as_mut().and_then(|active| {
      let Ok(target) = active.gesture.target_mut();

      target
    });

    match entered {
      Some(target) => {
        let Ok(offered) = Self::drag_offer_destroyed_offered(target);

        match Equality::from(offered.as_ref() == Some(id)) {
          Equality::Equal => target.offer = DestinationOffer::Declined,
          Equality::Unequal => {}
        }
      }
      None => {}
    }

    self.drag_offer_destroyed_drops(id)
  }

  fn drag_offer_destroyed_offered(target: &mut Destination) -> Result<Option<ObjectId>, Never> {
    Ok(match &target.offer {
      DestinationOffer::Offered(offer) => Some(offer.resource.id()),
      DestinationOffer::Local | DestinationOffer::Declined => None,
    })
  }

  fn drag_offer_destroyed_drops(&mut self, id: &ObjectId) -> Result<(), Never> {
    match self.drops.remove(id) {
      Some(transfer) => match transfer.resource.version() {
        wl_data_offer::REQ_FINISH_SINCE.. => transfer.cancel(),
        _ => transfer.finish(Completion::Negotiated),
      },
      None => Ok(()),
    }
  }

  fn accept_drag(&mut self, id: &ObjectId, format: Option<String>) -> Result<(), Never> {
    let Ok(active) = Self::active_offer(&mut self.dragging, id);

    match active {
      Some((source, _, offer)) => {
        accept_format(source, &mut offer.accepted, format, &self.sources)
      }
      None => match self.drops.get_mut(id) {
        Some(transfer) => transfer.accept(format, &self.sources),
        None => Ok(()),
      },
    }
  }

  fn receive_drag(
    &mut self,
    id: &ObjectId,
    format: String,
    destination: std::os::fd::BorrowedFd<'_>,
  ) -> Result<(), Never> {
    let Ok(active) = Self::active_offer(&mut self.dragging, id);
    let source = active
      .map(|(source, _, _)| source.clone())
      .or_else(|| self.drops.get(id).map(|dropped| dropped.source.clone()));
    let available = source.reject(|source_2| {
      !self
        .sources
        .get(&source_2.id())
        .is_some_and(|contents| contents.formats.contains(&format))
    });

    match available {
      Some(source_3) => source_3.send(format, destination),
      None => {}
    }

    Ok(())
  }

  fn negotiate_drag(
    &mut self,
    id: &ObjectId,
    actions: Actions,
    preferred: Option<Action>,
  ) -> Result<(), Never> {
    let Ok(active) = Self::active_offer(&mut self.dragging, id);

    match active {
      Some((source, offered, offer)) => offer.negotiate(source, offered, actions, preferred),
      None => match self.drops.get_mut(id) {
        Some(transfer) => transfer.resolve_ask(preferred),
        None => Ok(()),
      },
    }
  }

  fn finish_drag(&mut self, resource: &wl_data_offer::WlDataOffer) -> Result<(), Never> {
    match self.drops.entry(resource.id()) {
      Entry::Occupied(transfer) => {
        let Ok(completion) = transfer.get().completion();

        match completion {
          Some(action) => return transfer.remove().finish(action),
          None => {}
        }
      }
      Entry::Vacant(_) => {}
    }

    resource.post_error(
      wl_data_offer::Error::InvalidFinish,
      "drop has no accepted format and final action",
    );

    Ok(())
  }
}

fn destination_actions(
  mask: WEnum<DndAction>,
  preferred: WEnum<DndAction>,
) -> Result<(Actions, Option<Action>), wl_data_offer::Error> {
  let supported = match mask {
    WEnum::Value(value) => value,
    WEnum::Unknown(_) => return Err(wl_data_offer::Error::InvalidActionMask),
  };
  let preferred_2 = match preferred {
    WEnum::Value(DndAction::Copy) => Some(Action::Copy),
    WEnum::Value(DndAction::Move) => Some(Action::Move),
    WEnum::Value(DndAction::Ask) => Some(Action::Ask),
    WEnum::Value(value) => match Equality::from(value == DndAction::empty()) {
      Equality::Equal => None,
      Equality::Unequal => return Err(wl_data_offer::Error::InvalidAction),
    },
    WEnum::Unknown(_) => return Err(wl_data_offer::Error::InvalidAction),
  };
  let Ok(parsed) = actions(supported);
  let Ok(valid) = wire_action(preferred_2);
  supported
    .contains(valid)
    .then_some((parsed, preferred_2))
    .ok_or(wl_data_offer::Error::InvalidAction)
}

impl Active {
  fn enter(
    &mut self,
    device: &wl_data_device::WlDataDevice,
    pointer: PointerTarget,
    serial: u32,
    sources: &HashMap<ObjectId, Source>,
  ) -> Result<(), Never> {
    let offer = match self.drag.source.as_ref() {
      Some(source) => {
        let Ok(created) = self.offer(source, device, sources);

        match created {
          Some(negotiation) => DestinationOffer::Offered(negotiation),
          None => return Ok(()),
        }
      }
      None => DestinationOffer::Local,
    };
    let resource = match &offer {
      DestinationOffer::Offered(negotiation) => Some(&negotiation.resource),
      DestinationOffer::Local | DestinationOffer::Declined => None,
    };
    device.enter(
      serial,
      &pointer.surface,
      f64::from(pointer.local.x),
      f64::from(pointer.local.y),
      resource,
    );
    self.gesture.enter(Destination {
      device: device.clone(),
      surface: pointer.surface.id(),
      local: pointer.local,
      offer,
    })
  }

  fn offer(
    &self,
    source: &wl_data_source::WlDataSource,
    device: &wl_data_device::WlDataDevice,
    sources: &HashMap<ObjectId, Source>,
  ) -> Result<Option<DragOffer>, Never> {
    let (client, contents) = match (device.client(), sources.get(&source.id())) {
      (Some(client), Some(contents)) => (client, contents),
      (_, _) => return Ok(None),
    };
    let Ok(offered) = create_offer(&self.drag.display, &client, device, contents, Offer::Drag);
    Ok(offered.map(|resource| {
      let action = match resource.version() {
        wl_data_offer::EVT_SOURCE_ACTIONS_SINCE.. => {
          let Ok(actions) = wire_actions(self.actions);
          resource.source_actions(actions);
          None
        }
        _ => {
          let Ok(chosen) = self.actions.matching(Action::Copy);
          let Ok(()) = send_source_action(source, chosen);

          chosen
        }
      };

      DragOffer {
        resource,
        action,
        accepted: None,
      }
    }))
  }

  fn motion(&mut self, pointer: PointerTarget, time: u32) -> Result<(), Never> {
    let Ok(entered) = self.gesture.target_mut();
    let moved = entered.reject(|target| target.local == pointer.local);

    match moved {
      Some(target) => {
        target.local = pointer.local;
        target
          .device
          .motion(time, f64::from(pointer.local.x), f64::from(pointer.local.y));
      }
      None => {}
    }

    Ok(())
  }

  fn leave(&mut self) -> Result<(), Never> {
    let Ok(entered) = self.gesture.leave();
    let destination = match entered {
      Some(target) => target,
      None => return Ok(()),
    };
    let Ok(()) = destination.leave();

    match self
      .drag
      .source
      .as_ref()
      .reject(|source| !source.is_alive())
    {
      Some(source) => {
        source.target(None);
        send_source_action(source, None)
      }
      None => Ok(()),
    }
  }

  fn leave_when(&mut self, matches: impl FnOnce(&Destination) -> Equality) -> Result<(), Never> {
    let Ok(entered) = self.gesture.target();

    match entered {
      Some(target) => match matches(target) {
        Equality::Equal => self.leave(),
        Equality::Unequal => Ok(()),
      },
      None => Ok(()),
    }
  }

  fn permission(&self) -> Result<DropPermission, Never> {
    let Ok(entered) = self.gesture.target();
    let destination = match entered.reject(|target| !target.device.is_alive()) {
      Some(target) => target,
      None => return Ok(DropPermission::Rejected),
    };

    match (&destination.offer, &self.drag.source) {
      (DestinationOffer::Local, None) => Ok(DropPermission::Accepted),
      (DestinationOffer::Offered(offer), Some(source)) => offer.permission(source),
      (_, _) => Ok(DropPermission::Rejected),
    }
  }

  fn performed(&self) -> Result<(), Never> {
    match self
      .drag
      .source
      .as_ref()
      .reject(|source| !source.is_alive())
      .reject(|source| source.version() < wl_data_source::EVT_DND_DROP_PERFORMED_SINCE)
    {
      Some(source) => source.dnd_drop_performed(),
      None => {}
    }

    Ok(())
  }

  fn drop_data(mut self) -> Result<Option<Dropped>, Never> {
    let Ok(()) = self.performed();
    let Ok(entered) = self.gesture.leave();
    let destination = match entered {
      Some(target) => target,
      None => return Ok(None),
    };
    destination.device.drop();

    match (self.drag.source, destination.offer) {
      (Some(source), DestinationOffer::Offered(offer)) => offer.drop_data(source, self.actions),
      (_, _) => Ok(None),
    }
  }

  fn cancel(mut self, cause: CanceledBy) -> Result<(), Never> {
    let Ok(()) = self.leave();

    match cause {
      CanceledBy::Release => {
        let Ok(()) = self.performed();
      }
      CanceledBy::Interruption => {}
    }

    cancel_source(self.drag.source)
  }
}

impl Destination {
  fn leave(self) -> Result<(), Never> {
    match self.device.is_alive().then_some(self.device) {
      Some(device) => device.leave(),
      None => {}
    }

    Ok(())
  }
}

fn accept_format(
  source: &wl_data_source::WlDataSource,
  accepted: &mut Option<String>,
  format: Option<String>,
  sources: &HashMap<ObjectId, Source>,
) -> Result<(), Never> {
  let valid = format.reject(|name| {
    !sources
      .get(&source.id())
      .is_some_and(|contents| contents.formats.contains(name))
  });
  source.target(valid.clone());
  *accepted = valid;

  Ok(())
}

impl DragOffer {
  fn permission(&self, source: &wl_data_source::WlDataSource) -> Result<DropPermission, Never> {
    let live_action = self
      .action
      .reject(|_| !source.is_alive())
      .reject(|_| !self.resource.is_alive());

    Ok(
      match (self.resource.version(), live_action, &self.accepted) {
        (wl_data_offer::REQ_FINISH_SINCE.., Some(_), Some(_)) => DropPermission::Accepted,
        (wl_data_offer::REQ_FINISH_SINCE.., _, _) | (_, None, _) => DropPermission::Rejected,
        (_, Some(_), _) => DropPermission::Accepted,
      },
    )
  }

  fn drop_data(
    self,
    source: wl_data_source::WlDataSource,
    offered: Actions,
  ) -> Result<Option<Dropped>, Never> {
    let action = match self.action {
      Some(Action::Copy | Action::Move) => DroppedAction::Negotiated,
      Some(Action::Ask) => DroppedAction::Query {
        offered,
        choice: None,
      },
      None => return Ok(None),
    };

    Ok(Some(Dropped {
      resource: self.resource,
      source,
      accepted: self.accepted,
      action,
    }))
  }

  fn negotiate(
    &mut self,
    source: &wl_data_source::WlDataSource,
    offered: Actions,
    accepted: Actions,
    preferred: Option<Action>,
  ) -> Result<(), Never> {
    let Ok(action) = offered.choose(accepted, preferred);
    let changed = (action != self.action).then_some(action);

    match changed {
      Some(selected) => {
        self.action = selected;
        let Ok(wire) = wire_action(selected);
        self.resource.action(wire);

        send_source_action(source, selected)
      }
      None => Ok(()),
    }
  }
}

impl Dropped {
  fn accept(
    &mut self,
    format: Option<String>,
    sources: &HashMap<ObjectId, Source>,
  ) -> Result<(), Never> {
    match self.action {
      DroppedAction::Negotiated => Ok(()),
      DroppedAction::Query { .. } => {
        accept_format(&self.source, &mut self.accepted, format, sources)
      }
    }
  }

  fn resolve_ask(&mut self, preferred: Option<Action>) -> Result<(), Never> {
    let (offered, choice) = match &mut self.action {
      DroppedAction::Query { offered, choice } => (offered, choice),
      DroppedAction::Negotiated => return Ok(()),
    };
    let supported = preferred.and_then(|action| {
      let Ok(matched) = offered.matching(action);

      matched
    });

    match supported {
      Some(Action::Copy) => *choice = Some(FinalAction::Copy),
      Some(Action::Move) => *choice = Some(FinalAction::Move),
      Some(Action::Ask) | None => self.resource.post_error(
        wl_data_offer::Error::InvalidAction,
        "ask requires a final action offered by the source",
      ),
    }

    Ok(())
  }

  fn completion(&self) -> Result<Option<Completion>, Never> {
    Ok(match (self.accepted.as_ref(), &self.action) {
      (Some(_), DroppedAction::Negotiated) => Some(Completion::Negotiated),
      (
        Some(_),
        DroppedAction::Query {
          choice: Some(action),
          ..
        },
      ) => Some(Completion::Ask(*action)),
      (None, _) | (Some(_), DroppedAction::Query { choice: None, .. }) => None,
    })
  }

  fn finish(self, completion: Completion) -> Result<(), Never> {
    let eligible = Some(self.source)
      .reject(|source| !source.is_alive())
      .reject(|source| source.version() < wl_data_source::EVT_DND_FINISHED_SINCE);

    match eligible {
      Some(source) => {
        match completion {
          Completion::Negotiated => {}
          Completion::Ask(FinalAction::Copy) => source.action(DndAction::Copy),
          Completion::Ask(FinalAction::Move) => source.action(DndAction::Move),
        }

        source.dnd_finished();
      }
      None => {}
    }

    Ok(())
  }

  fn cancel(self) -> Result<(), Never> {
    cancel_source(Some(self.source))
  }
}

fn send_source_action(
  source: &wl_data_source::WlDataSource,
  action: Option<Action>,
) -> Result<(), Never> {
  match source.version() {
    wl_data_source::EVT_ACTION_SINCE.. => {
      let Ok(wire) = wire_action(action);
      source.action(wire);
    }
    _ => {}
  }

  Ok(())
}

fn cancel_source(source: Option<wl_data_source::WlDataSource>) -> Result<(), Never> {
  let versioned = source
    .reject(|origin| !origin.is_alive())
    .reject(|origin| origin.version() < wl_data_source::EVT_DND_DROP_PERFORMED_SINCE);

  match versioned {
    Some(origin) => origin.cancelled(),
    None => {}
  }

  Ok(())
}
