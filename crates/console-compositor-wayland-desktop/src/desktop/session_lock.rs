use super::*;
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_core::session::Protection;
use console_core_computer_concepts::Equality;
use console_core_state_machine::{EffectDependencies, Service, SingleTransition};
use console_operating_system::wayland::protocols::ext::session_lock::v1::server::{
  ext_session_lock_manager_v1, ext_session_lock_surface_v1, ext_session_lock_v1,
};
use console_operating_system::wayland::server::backend::ClientData;
use console_operating_system::wayland::server::{Client, DataInit, DisplayHandle, New};
use ext_session_lock_manager_v1::ExtSessionLockManagerV1;
use ext_session_lock_surface_v1::ExtSessionLockSurfaceV1;
use ext_session_lock_v1::ExtSessionLockV1;

pub enum Need {
  Unneeded,
  Replacement,
  OwnedBy(ClientId),
}

pub struct RecoveryClient;

impl ClientData for RecoveryClient {}

#[derive(Default)]
pub(super) enum Session<Owner = ActiveLock> {
  #[default]
  Unlocked,
  Blanking(Owner),
  Locked(Owner),
  Abandoned(Abandoned),
  Recovering {
    active: Owner,
    abandoned: Abandoned,
  },
}

#[derive(Clone, Copy)]
pub(super) enum Abandoned {
  BeforePresentation,
  AfterPresentation,
}

impl<Owner> Session<Owner> {
  #[must_use]
  fn confirm<Identity: Eq>(
    self,
    frame: Option<Identity>,
    identify: impl FnOnce(&Owner) -> Identity,
  ) -> Result<(Self, Option<Identity>), Never> {
    let presented = match frame {
      Some(identity) => identity,
      None => return Ok((self, None)),
    };
    let (owner, recovery) = match self {
      Self::Blanking(owner) => (owner, None),
      Self::Recovering { active, abandoned } => (active, Some(abandoned)),
      unchanged @ (Self::Unlocked | Self::Locked(_) | Self::Abandoned(_)) => {
        return Ok((unchanged, None));
      }
    };

    Ok(
      match (Equality::from(presented == identify(&owner)), recovery) {
        (Equality::Equal, _) => (Self::Locked(owner), Some(presented)),
        (Equality::Unequal, None) => (Self::Blanking(owner), None),
        (Equality::Unequal, Some(abandoned)) => (
          Self::Recovering {
            active: owner,
            abandoned,
          },
          None,
        ),
      },
    )
  }

  #[must_use]
  fn disconnect(self, ownership: Equality) -> Result<(Self, Option<LockEffect>), Never> {
    Ok(match (self, ownership) {
      (Self::Blanking(_), Equality::Equal) => (
        Self::Abandoned(Abandoned::BeforePresentation),
        Some(LockEffect::RefreshFocus),
      ),
      (Self::Locked(_), Equality::Equal) => (
        Self::Abandoned(Abandoned::AfterPresentation),
        Some(LockEffect::RefreshFocus),
      ),
      (Self::Recovering { abandoned, .. }, Equality::Equal) => {
        (Self::Abandoned(abandoned), Some(LockEffect::RefreshFocus))
      }
      (unchanged, _) => (unchanged, None),
    })
  }

  fn protection(&self) -> Result<Protection, Never> {
    Ok(match self {
      Self::Unlocked => Protection::Unlocked,
      Self::Blanking(_)
      | Self::Abandoned(Abandoned::BeforePresentation)
      | Self::Recovering {
        abandoned: Abandoned::BeforePresentation,
        ..
      } => Protection::Securing,
      Self::Locked(_)
      | Self::Abandoned(Abandoned::AfterPresentation)
      | Self::Recovering {
        abandoned: Abandoned::AfterPresentation,
        ..
      } => Protection::Locked,
    })
  }
}

#[cfg(kani)]
#[path = "../../proofs/session_lock.rs"]
mod laws;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockStatus {
  Unlocked,
  Locked,
}

struct LockSurface {
  wire: ExtSessionLockSurfaceV1,
  surface: wl_surface::WlSurface,
  configure: Option<u32>,
}

pub(super) struct ActiveLock {
  wire: ExtSessionLockV1,
  surfaces: HashMap<OutputId, LockSurface>,
}

enum LockRequest {
  Start {
    wire: ExtSessionLockV1,
    supported: Presence,
    requester: LockClient,
  },
  Presented(Option<ObjectId>),
  End(End),
}

enum LockClient {
  Ordinary,
  AuthorizedRecovery,
  SpentRecovery,
}

enum End {
  Unlock(ExtSessionLockV1),
  Destroy(ExtSessionLockV1),
  Disconnected(ObjectId),
}

enum LockEffect {
  RefreshFocus,
  Confirm(ExtSessionLockV1),
  Refuse(ExtSessionLockV1),
  InvalidUnlock(ExtSessionLockV1),
  InvalidDestroy(ExtSessionLockV1),
}

impl EffectDependencies for LockEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::RefreshFocus => &[Service::Display, Service::Input, Service::Clipboard],
      Self::Confirm(_) | Self::Refuse(_) | Self::InvalidUnlock(_) | Self::InvalidDestroy(_) => {
        &[Service::Display]
      }
    })
  }
}

struct Lock;

type LockTurn = SingleTransition<Session, LockEffect>;

#[doc = "Owner = compositor session lock"]
#[doc = "Lifetime = 1 claim through unlock or abandonment"]
#[doc = "Cost = 1 focus or protocol action per turn"]
#[doc = "Failure = Refuse competing claims and invalid teardown"]
#[doc = "Recovery = Retain protection until a replacement is presented"]
#[doc = "Late events = Confirm only the active lock frame"]
#[doc = "Authorize Initialize by compositor -> none"]
#[doc = "Authorize End by lock client -> InvalidUnlock, InvalidDestroy, RefreshFocus"]
#[doc = "Authorize Presented by output owner -> Confirm"]
#[doc = "Authorize Start by lock client -> RefreshFocus, Refuse"]
impl SingleEffectMachine for Lock {
  type Input = ();
  type State = Session;
  type Request = LockRequest;
  type Effect = LockEffect;

  fn initialize(_: &(), previous: Option<Session>) -> Result<LockTurn, Never> {
    let state = match previous {
      Some(session) => session,
      None => Session::Unlocked,
    };

    Ok(LockTurn {
      state,
      effect: None,
    })
  }

  fn handle(state: Session, request: LockRequest) -> Result<LockTurn, Never> {
    match request {
      LockRequest::Start {
        wire,
        supported,
        requester,
      } => state.start(wire, supported, requester),
      LockRequest::Presented(frame) => state.presented(frame),
      LockRequest::End(end) => state.end(end),
    }
  }
}

impl Session {
  fn start(
    self,
    wire: ExtSessionLockV1,
    supported: Presence,
    requester: LockClient,
  ) -> Result<LockTurn, Never> {
    let (state, effect) = match (self, supported, requester) {
      (Self::Unlocked, Presence::Present, LockClient::Ordinary) => (
        Self::Blanking(ActiveLock {
          wire,
          surfaces: HashMap::new(),
        }),
        LockEffect::RefreshFocus,
      ),
      (Self::Abandoned(abandoned), Presence::Present, LockClient::AuthorizedRecovery) => (
        Self::Recovering {
          active: ActiveLock {
            wire,
            surfaces: HashMap::new(),
          },
          abandoned,
        },
        LockEffect::RefreshFocus,
      ),
      (unavailable, _, _) => (unavailable, LockEffect::Refuse(wire)),
    };

    Ok(LockTurn {
      state,
      effect: Some(effect),
    })
  }

  fn presented(self, frame: Option<ObjectId>) -> Result<LockTurn, Never> {
    let Ok((state, confirmation)) = self.confirm(frame, |active| active.wire.id());
    let effect = match (&state, confirmation) {
      (Self::Locked(active), Some(_)) => Some(LockEffect::Confirm(active.wire.clone())),
      (_, None)
      | (
        Self::Unlocked | Self::Blanking(_) | Self::Abandoned(_) | Self::Recovering { .. },
        Some(_),
      ) => None,
    };

    Ok(LockTurn { state, effect })
  }

  fn end(self, request: End) -> Result<LockTurn, Never> {
    let Ok(ownership) = self.end_ownership(&request);
    let (state, effect) = match (self, request, ownership) {
      (Self::Locked(_), End::Unlock(_), Equality::Equal)
      | (Self::Blanking(_), End::Destroy(_), Equality::Equal) => {
        (Self::Unlocked, Some(LockEffect::RefreshFocus))
      }
      (Self::Recovering { abandoned, .. }, End::Destroy(_), Equality::Equal) => {
        (Self::Abandoned(abandoned), Some(LockEffect::RefreshFocus))
      }
      (session, End::Disconnected(_), owner_match) => {
        let Ok(next) = session.disconnect(owner_match);

        next
      }
      (locked @ Self::Locked(_), End::Destroy(wire), Equality::Equal) => {
        (locked, Some(LockEffect::InvalidDestroy(wire)))
      }
      (unchanged, End::Unlock(wire), _) => (unchanged, Some(LockEffect::InvalidUnlock(wire))),
      (unchanged, End::Destroy(_), _) => (unchanged, None),
    };

    Ok(LockTurn { state, effect })
  }

  fn end_ownership(&self, request: &End) -> Result<Equality, Never> {
    let id = match request {
      End::Unlock(wire) | End::Destroy(wire) => wire.id(),
      End::Disconnected(id) => id.clone(),
    };
    let Ok(owner) = self.owner();
    Ok(Equality::from(owner.is_some_and(|wire| wire.id() == id)))
  }

  #[must_use]
  fn owner(&self) -> Result<Option<&ExtSessionLockV1>, Never> {
    Ok(match self {
      Self::Blanking(active) | Self::Locked(active) | Self::Recovering { active, .. } => {
        Some(&active.wire)
      }
      Self::Unlocked | Self::Abandoned(_) => None,
    })
  }

  fn active(&self) -> Result<Option<&ActiveLock>, Never> {
    Ok(match self {
      Self::Blanking(active) | Self::Locked(active) | Self::Recovering { active, .. } => {
        Some(active)
      }
      Self::Unlocked | Self::Abandoned(_) => None,
    })
  }

  fn active_mut(&mut self) -> Result<Option<&mut ActiveLock>, Never> {
    Ok(match self {
      Self::Blanking(active) | Self::Locked(active) | Self::Recovering { active, .. } => {
        Some(active)
      }
      Self::Unlocked | Self::Abandoned(_) => None,
    })
  }
}

impl LockSurface {
  fn acknowledge(&mut self, serial: u32) -> Result<(), Never> {
    match Equality::from(self.configure == Some(serial)) {
      Equality::Equal => self.configure = None,
      Equality::Unequal => self.wire.post_error(
        ext_session_lock_surface_v1::Error::InvalidSerial,
        "configure has no matching serial",
      ),
    }

    Ok(())
  }

  fn attachment(
    &self,
    attachment: &Attachment,
    settings: ViewportCommit,
    expected: Size<i32>,
    existing: Option<&Frame>,
    conversion: &color::Conversion,
  ) -> Result<Option<Frame>, Never> {
    use ext_session_lock_surface_v1::Error;

    match (self.configure, attachment, existing) {
      (Some(_), _, _) => {
        self.wire.post_error(
          Error::CommitBeforeFirstAck,
          "acknowledge the lock configure before committing",
        );

        Ok(None)
      }
      (None, Attachment::Detach, _) | (None, Attachment::Unchanged, None) => {
        self
          .wire
          .post_error(Error::NullBuffer, "a lock surface needs a buffer");

        Ok(None)
      }
      (None, Attachment::Unchanged, Some(frame)) => {
        let Ok(_size) = self.check_dimensions(frame, settings, expected);

        Ok(None)
      }
      (None, Attachment::Buffer(buffer), _) => {
        let Ok(pixels) = copy_surface_buffer(&self.surface, buffer, conversion);

        Ok(pixels.reject(|frame| {
          let Ok(dimensions) = self.check_dimensions(frame, settings, expected);

          dimensions != Equality::Equal
        }))
      }
    }
  }

  fn check_dimensions(
    &self,
    frame: &Frame,
    settings: ViewportCommit,
    expected: Size<i32>,
  ) -> Result<Equality, Never> {
    let Ok(size) = settings.size(frame);
    let dimensions = Equality::from(size == expected);

    match dimensions {
      Equality::Equal => {}
      Equality::Unequal => self.wire.post_error(
        ext_session_lock_surface_v1::Error::DimensionsMismatch,
        "lock buffer must match the configured output size",
      ),
    }

    Ok(dimensions)
  }
}

pub fn register(display: &DisplayHandle) -> core::result::Result<(), console_core_never::Never> {
  {
    let _manager = display.create_global::<Desktop, ExtSessionLockManagerV1, ()>(1, ());
  };

  Ok(())
}

impl Desktop {
  pub fn disable_locking(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      self.lock_supported = Presence::Absent;
    };

    Ok(())
  }

  pub fn lock_status(&self) -> Result<LockStatus, Never> {
    Ok(match self.session {
      Session::Unlocked => LockStatus::Unlocked,
      Session::Blanking(_)
      | Session::Locked(_)
      | Session::Abandoned(_)
      | Session::Recovering { .. } => LockStatus::Locked,
    })
  }

  pub fn session_protection(&self) -> Result<Protection, Never> {
    self.session.protection()
  }

  pub fn lock_recovery(&self) -> Result<Need, Never> {
    Ok(match &self.session {
      Session::Abandoned(_) => Need::Replacement,
      Session::Unlocked => Need::Unneeded,
      Session::Blanking(active)
      | Session::Locked(active)
      | Session::Recovering { active, .. } => match active.wire.client() {
        Some(client) => Need::OwnedBy(client.id()),
        None => Need::Unneeded,
      },
    })
  }

  pub fn allow_lock_recovery(&mut self, client: ClientId) -> Result<(), Never> {
    self.recovery_client = Some(client);

    Ok(())
  }

  pub fn cancel_lock_recovery(&mut self, client: &ClientId) -> Result<(), Never> {
    let _permission = self
      .recovery_client
      .take_if(|registered| registered == client);

    Ok(())
  }

  fn lock_client(&mut self, client: &Client) -> Result<LockClient, Never> {
    let marker = client.get_data::<RecoveryClient>();
    let authorized = Equality::from(self.recovery_client.as_ref() == Some(&client.id()));

    Ok(match (marker, authorized) {
      (Some(_), Equality::Equal) => {
        self.recovery_client = None;
        LockClient::AuthorizedRecovery
      }
      (Some(_), Equality::Unequal) => LockClient::SpentRecovery,
      (None, _) => LockClient::Ordinary,
    })
  }

  #[must_use]
  pub fn lock_frame(&self) -> core::result::Result<Option<ObjectId>, console_core_never::Never> {
    Ok(match &self.session {
      Session::Blanking(active) | Session::Recovering { active, .. } => Some(active.wire.id()),
      Session::Unlocked | Session::Locked(_) | Session::Abandoned(_) => None,
    })
  }

  pub fn lock_presented(
    &mut self,
    frame: Option<ObjectId>,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.lock_request(LockRequest::Presented(frame))
  }

  fn lock_request(&mut self, request: LockRequest) -> Result<(), Never> {
    let previous = std::mem::take(&mut self.session);
    let Ok(LockTurn { state, effect }) = Lock::handle(previous, request);
    self.session = state;

    match effect {
      Some(LockEffect::RefreshFocus) => return self.lock_focus_changed(),
      Some(LockEffect::Confirm(wire)) => {
        wire.locked();
        let Ok(()) = self.request_repaint();
      }
      Some(LockEffect::Refuse(wire)) => wire.finished(),
      Some(LockEffect::InvalidUnlock(wire)) => wire.post_error(
        ext_session_lock_v1::Error::InvalidUnlock,
        "lock has not been confirmed",
      ),
      Some(LockEffect::InvalidDestroy(wire)) => wire.post_error(
        ext_session_lock_v1::Error::InvalidDestroy,
        "use unlock_and_destroy after confirmation",
      ),
      None => {}
    }

    Ok(())
  }

  fn lock_focus_changed(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      self.magnification = super::cursor::Magnification::default();
      let Ok(()) = self.cancel_touch(console_compositor_wayland_seat::Cancel::All);
      let Ok(()) = self.clipboard.cancel_transfers();
      let Ok(()) = self.dismiss_grabs();
      let Ok(_release) = self.floating_drag.handle(floating::Request::Cancel);
      let Ok(()) = self.shortcuts.reset();
      let Ok(()) = self.controller.reset();
      let Ok(()) = self.refresh_bindings();
      let Ok(serial) = self.next_serial();

      match self.seat.as_mut() {
        Some(seat) => {
          let Ok(cancel_pointer_grab) = seat.cancel_pointer_grab();
          self.dismissed_buttons.extend(cancel_pointer_grab);
          let Ok(()) = seat.host_keyboard_left(serial);
        }
        ::core::option::Option::None => {}
      }

      let Ok(()) = self.request_repaint();
      self.arrangement = Arrangement::Pending;
      let Ok(()) = self.refresh_focus(0);
    };

    Ok(())
  }

  fn prepare_lock_surface(
    &self,
    surface: &wl_surface::WlSurface,
    output: OutputId,
  ) -> Result<(), ext_session_lock_v1::Error> {
    use ext_session_lock_v1::Error;

    let Ok(active) = self.session.active();
    let lock = active.ok_or(Error::Role)?;

    match Equality::from(lock.surfaces.contains_key(&output)) {
      Equality::Equal => return Err(Error::DuplicateOutput),
      Equality::Unequal => {}
    }

    self
      .validate_shell_surface(surface)
      .map_err(|error| match error {
        Rejected::Constructed => Error::AlreadyConstructed,
        Rejected::SurfaceLimit
        | Rejected::UnknownSurface
        | Rejected::UnknownWindow
        | Rejected::Role
        | Rejected::Parent
        | Rejected::Sibling
        | Rejected::CallbackLimit => Error::Role,
      })
  }

  fn add_lock_surface(
    &mut self,
    wire: ExtSessionLockSurfaceV1,
    surface: wl_surface::WlSurface,
    output: output::Display,
  ) -> Result<(), Rejected> {
    let slot = self.surface(surface.id())?;
    slot.role = Role::Lock;
    let Ok(serial) = self.next_serial();
    let Ok(()) = self.prefer_surface_output(&surface.id(), output.id);
    let Ok(active) = self.session.active_mut();
    let lock = active.ok_or(Rejected::Role)?;
    wire.configure(
      serial,
      output.geometry.logical.width,
      output.geometry.logical.height,
    );
    let _previous = lock.surfaces.insert(
      output.id,
      LockSurface {
        wire,
        surface,
        configure: Some(serial),
      },
    );

    Ok(())
  }

  pub(super) fn lock_surface_output(
    &self,
    surface: &ObjectId,
  ) -> Result<Option<OutputId>, Never> {
    let Ok(active) = self.session.active();

    Ok(active.and_then(|lock| {
      lock
        .surfaces
        .iter()
        .find_map(|(&output, entry)| (entry.surface.id() == *surface).then_some(output))
    }))
  }

  pub(super) fn commit_lock_surface(
    &mut self,
    surface: &wl_surface::WlSurface,
    attachment: Attachment,
  ) -> Result<(), Never> {
    let Ok(()) = self.apply_lock_attachment(surface, &attachment);

    release(attachment)
  }

  fn apply_lock_attachment(
    &mut self,
    surface: &wl_surface::WlSurface,
    attachment: &Attachment,
  ) -> Result<(), Never> {
    let Ok(active) = self.session.active();
    let lock = match active.and_then(|owner| {
      owner
        .surfaces
        .iter()
        .find(|(_, lock)| lock.surface == *surface)
    }) {
      Some(entry) => entry,
      None => return Ok(()),
    };
    let (output_id, slot_lock) = lock;
    let Ok(display) = self.display(*output_id);
    let output = match display {
      Some(output) => output,
      None => return Ok(()),
    };
    let Ok(area) = output.area();
    let Ok(slot) = self.surface_ref(&surface.id());
    let settings = match slot.and_then(|entry| entry.cached_view) {
      Some(cached) => cached,
      None => ViewportCommit::default(),
    };
    let existing = slot.and_then(|entry| entry.frame.as_ref());
    let Ok(content) = slot_lock.attachment(
      attachment,
      settings,
      area.size,
      existing,
      &self.pixel_conversion,
    );

    let Ok(found) = self.surface_mut(&surface.id());

    match (content, found) {
      (Some(pixels), Some(entry)) => entry.cached = Content::Pixels(pixels, None),
      (None, _) | (Some(_), None) => {}
    }

    Ok(())
  }

  pub(super) fn forget_lock_surface(
    &mut self,
    id: &ObjectId,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(active) = self.session.active_mut();
    let lock = match active {
      Some(lock) => lock,
      None => return Ok(()),
    };
    let output = lock.surfaces.iter().find_map(|(output, entry)| {
      [entry.surface.id(), entry.wire.id()]
        .contains(id)
        .then_some(*output)
    });
    let removed = match output {
      Some(output_id) => lock.surfaces.remove(&output_id),
      None => return Ok(()),
    };

    self.unmap_lock_surface(removed)
  }

  pub(super) fn forget_output_lock(&mut self, output: OutputId) -> Result<(), Never> {
    let Ok(active) = self.session.active_mut();
    let removed = match active {
      Some(lock) => lock.surfaces.remove(&output),
      None => return Ok(()),
    };

    self.unmap_lock_surface(removed)
  }

  fn unmap_lock_surface(&mut self, removed: Option<LockSurface>) -> Result<(), Never> {
    match removed {
      Some(entry) => {
        let Ok(found) = self.surface_mut(&entry.surface.id());

        match found {
          Some(slot) => {
            slot.frame = None;
            slot.cached = Content::Unmap;
          }
          None => {}
        }

        let Ok(()) = self.request_repaint();
      }
      None => {}
    }

    Ok(())
  }

  #[must_use]
  pub(super) fn lock_picture(
    &self,
  ) -> core::result::Result<Option<Picture<'_>>, console_core_never::Never> {
    let Ok(cursor) = self.cursor();
    let output = cursor.and_then(|at| {
      let Ok(display) = self.display_at(at);
      display.map(|under_cursor| under_cursor.id)
    });
    let target = match output {
      Some(under_cursor) => under_cursor,
      None => {
        let Ok(selected) = self.selected_display();

        selected.id
      }
    };

    self.lock_picture_on(target)
  }

  pub(super) fn lock_picture_on(&self, output: OutputId) -> Result<Option<Picture<'_>>, Never> {
    let active = match &self.session {
      Session::Locked(active) => active,
      Session::Unlocked
      | Session::Blanking(_)
      | Session::Abandoned(_)
      | Session::Recovering { .. } => return Ok(None),
    };
    Ok(active.surfaces.get(&output).and_then(|lock| {
      let Ok(surface_ref) = self.surface_ref(&lock.surface.id());
      let slot = surface_ref?;
      let frame = slot.frame.as_ref()?;
      let Ok(display) = self.display(output);
      let target = display?;
      let Ok(area) = target.area();

      Some(Picture {
        area,
        frame,
        transform: slot.view.transform,
        source: None,
        border: None,
        surface: &lock.surface,
        revision: slot.revision,
        root: PictureRoot::Surface(&lock.surface),
      })
    }))
  }
}

impl crate::protocol::SimpleGlobal for ExtSessionLockManagerV1 {}

impl HandleRequest<ExtSessionLockManagerV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    manager: &ExtSessionLockManagerV1,
    request: ext_session_lock_manager_v1::Request,
    _: &(),
    RequestContext {
      client, init: data, ..
    }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_session_lock_manager_v1::{REQ_DESTROY_SINCE, REQ_LOCK_SINCE, Request};

    let opcode = request.opcode();

    match (manager.version(), request) {
      (REQ_LOCK_SINCE.., Request::Lock { id }) => {
        let Ok(requester) = state.lock_client(client);
        let Ok(()) = state.lock_request(LockRequest::Start {
          wire: data.init(id, ()),
          supported: state.lock_supported,
          requester,
        });
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
      }
    }

    Ok(())
  }
}

impl Desktop {
  fn request_lock_surface(
    &mut self,
    wire: &ExtSessionLockV1,
    id: New<ExtSessionLockSurfaceV1>,
    surface: wl_surface::WlSurface,
    output: console_operating_system::wayland::server::protocol::wl_output::WlOutput,
    data: &mut DataInit<'_, Self>,
  ) -> Result<(), Never> {
    let Ok(owner) = self.session.owner();
    let Ok(binding) = self.output_binding(&output);
    let display = binding.reject(|_| owner != Some(wire)).and_then(|bound| {
      let Ok(found) = self.bound_display(bound);

      found
    });
    let target = match display {
      Some(bound_display) => bound_display,
      None => {
        let _inert = data.init(id, ());

        return Ok(());
      }
    };

    match self.prepare_lock_surface(&surface, target.id) {
      Ok(()) => {
        let resource = data.init(id, ());
        let _added = self.add_lock_surface(resource, surface, target);
      }
      Err(error) => wire.post_error(error, format!("invalid lock surface: {error:?}")),
    }

    Ok(())
  }
}

impl HandleRequest<ExtSessionLockV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ExtSessionLockV1,
    request: ext_session_lock_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_session_lock_v1::{
      REQ_DESTROY_SINCE, REQ_GET_LOCK_SURFACE_SINCE, REQ_UNLOCK_AND_DESTROY_SINCE, Request,
    };

    let opcode = request.opcode();

    match (wire.version(), request) {
      (
        REQ_GET_LOCK_SURFACE_SINCE..,
        Request::GetLockSurface {
          id,
          surface,
          output,
        },
      ) => {
        let Ok(()) = state.request_lock_surface(wire, id, surface, output, data);
      }
      (REQ_UNLOCK_AND_DESTROY_SINCE.., Request::UnlockAndDestroy) => {
        let Ok(()) = state.lock_request(LockRequest::End(End::Unlock(wire.clone())));
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {
        let Ok(()) = state.lock_request(LockRequest::End(End::Destroy(wire.clone())));
      }
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ExtSessionLockV1,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = state.lock_request(LockRequest::End(End::Disconnected(wire.id())));

    Ok(())
  }
}

impl HandleRequest<ExtSessionLockSurfaceV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ExtSessionLockSurfaceV1,
    request: ext_session_lock_surface_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_session_lock_surface_v1::{REQ_ACK_CONFIGURE_SINCE, REQ_DESTROY_SINCE, Request};

    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_ACK_CONFIGURE_SINCE.., Request::AckConfigure { serial }) => {
        let Ok(active) = state.session.active_mut();
        let surface =
          active.and_then(|lock| lock.surfaces.values_mut().find(|entry| entry.wire == *wire));

        match surface {
          Some(entry) => {
            let Ok(()) = entry.acknowledge(serial);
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
    wire: &ExtSessionLockSurfaceV1,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = state.forget_lock_surface(&wire.id());

    Ok(())
  }
}
