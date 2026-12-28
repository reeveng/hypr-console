//! Seat inactivity notifications and inhibitors attached to visible surfaces.

use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext};
use console_core_never::Never;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system::wayland::protocols::ext::idle_notify::v1::server::{
  ext_idle_notification_v1, ext_idle_notifier_v1,
};
use console_operating_system::wayland::protocols::wp::idle_inhibit::zv1::server::{
  zwp_idle_inhibit_manager_v1, zwp_idle_inhibitor_v1,
};
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::{DisplayHandle, Resource};
use ext_idle_notification_v1::ExtIdleNotificationV1;
use ext_idle_notifier_v1::ExtIdleNotifierV1;
use zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
use zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1;

#[derive(Default)]
pub struct Idle {
  notifications: Vec<Notification>,
  inhibitors: Vec<Inhibitor>,
  activity: Activity,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Activity {
  #[default]
  None,
  Observed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Policy {
  RespectInhibitors,
  InputOnly,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Inhibition {
  Inhibited,
  Clear,
}

impl From<bool> for Inhibition {
  fn from(inhibited: bool) -> Self {
    match inhibited {
      true => Self::Inhibited,
      false => Self::Clear,
    }
  }
}

enum Phase {
  Starting,
  Waiting(Duration),
  Idle,
}

struct Notification {
  wire: ExtIdleNotificationV1,
  timeout: Duration,
  policy: Policy,
  phase: Phase,
}

struct Inhibitor {
  wire: ZwpIdleInhibitorV1,
  surface: ObjectId,
}

impl Idle {
  pub fn activity(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      self.activity = Activity::Observed;
    };

    Ok(())
  }

  #[must_use]
  pub fn inhibition_for(
    &self,
    surface: &ObjectId,
  ) -> Result<Inhibition, console_core_never::Never> {
    Ok(Inhibition::from(
      self
        .inhibitors
        .iter()
        .any(|inhibitor| inhibitor.surface == *surface),
    ))
  }

  #[must_use]
  pub fn registered_inhibition(&self) -> Result<Inhibition, console_core_never::Never> {
    Ok(Inhibition::from(!self.inhibitors.is_empty()))
  }

  pub fn advance(
    &mut self,
    now: Duration,
    inhibition: Inhibition,
  ) -> core::result::Result<Option<Duration>, console_core_never::Never> {
    let activity = core::mem::take(&mut self.activity);

    Ok(
      self
        .notifications
        .iter_mut()
        .flat_map(|notification| {
          let blocked = match notification.policy {
            Policy::RespectInhibitors => inhibition,
            Policy::InputOnly => Inhibition::Clear,
          };
          let Ok(advance) = notification.advance(now, activity, blocked);

          advance
        })
        .min(),
    )
  }

  pub fn forget_surface(
    &mut self,
    id: &ObjectId,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.inhibitors.retain(|inhibitor| inhibitor.surface != *id);
    };

    Ok(())
  }
}

impl Notification {
  fn advance(
    &mut self,
    now: Duration,
    activity: Activity,
    inhibition: Inhibition,
  ) -> core::result::Result<Option<Duration>, console_core_never::Never> {
    match (&self.phase, activity, inhibition) {
      (Phase::Idle, Activity::Observed, _) | (Phase::Idle, _, Inhibition::Inhibited) => {
        self.wire.resumed();
      }
      _ => {}
    }

    match inhibition {
      Inhibition::Inhibited => {
        self.phase = Phase::Starting;
        return Ok(None);
      }
      Inhibition::Clear => {}
    }

    self.advance_deadline(now, activity)
  }

  fn advance_deadline(
    &mut self,
    now: Duration,
    activity: Activity,
  ) -> core::result::Result<Option<Duration>, console_core_never::Never> {
    let deadline = match (&self.phase, activity) {
      (Phase::Starting, _) | (_, Activity::Observed) => now.within_limits_add(self.timeout),
      (Phase::Waiting(deadline), Activity::None) => *deadline,
      (Phase::Idle, Activity::None) => return Ok(None),
    };

    match deadline.cmp(&now) {
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {
        self.wire.idled();
        self.phase = Phase::Idle;
        return Ok(None);
      }
      core::cmp::Ordering::Greater => {}
    }

    self.phase = Phase::Waiting(deadline);

    Ok(Some(deadline.within_limits_subtract(now)))
  }
}

pub fn register(display: &DisplayHandle) -> core::result::Result<(), console_core_never::Never> {
  {
    let _notifier = display.create_global::<Desktop, ExtIdleNotifierV1, ()>(2, ());
    let _inhibitor = display.create_global::<Desktop, ZwpIdleInhibitManagerV1, ()>(1, ());
  };

  Ok(())
}

impl crate::protocol::SimpleGlobal for ExtIdleNotifierV1 {}

impl HandleRequest<ExtIdleNotifierV1, ()> for Desktop {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive wire enum can include future requests that do not create an idle notification"
    )
  )]
  fn request(
    state: &mut Self,
    _: &ExtIdleNotifierV1,
    request: ext_idle_notifier_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    let (id, timeout, policy) = match request {
      ext_idle_notifier_v1::Request::GetIdleNotification {
        id,
        timeout,
        seat: _,
      } => (id, timeout, Policy::RespectInhibitors),
      ext_idle_notifier_v1::Request::GetInputIdleNotification {
        id,
        timeout,
        seat: _,
      } => (id, timeout, Policy::InputOnly),
      ext_idle_notifier_v1::Request::Destroy => return Ok(()),
      _ => return Ok(()),
    };
    state.idle.notifications.push(Notification {
      wire: data.init(id, ()),
      timeout: Duration::from_millis(u64::from(timeout)),
      policy,
      phase: Phase::Starting,
    });

    Ok(())
  }
}

impl HandleRequest<ExtIdleNotificationV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &ExtIdleNotificationV1,
    _: ext_idle_notification_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ExtIdleNotificationV1,
    _: &(),
  ) -> Result<(), Never> {
    state.idle.notifications.retain(|note| note.wire != *wire);

    Ok(())
  }
}

impl crate::protocol::SimpleGlobal for ZwpIdleInhibitManagerV1 {}

impl HandleRequest<ZwpIdleInhibitManagerV1, ()> for Desktop {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive wire enum can include future requests that do not register an inhibitor"
    )
  )]
  fn request(
    state: &mut Self,
    _: &ZwpIdleInhibitManagerV1,
    request: zwp_idle_inhibit_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    match request {
      zwp_idle_inhibit_manager_v1::Request::CreateInhibitor { id, surface } => {
        let wire = data.init(id, ());
        state.idle.inhibitors.push(Inhibitor {
          wire,
          surface: surface.id(),
        });
      }
      zwp_idle_inhibit_manager_v1::Request::Destroy => {}
      _ => {}
    }

    Ok(())
  }
}

impl HandleRequest<ZwpIdleInhibitorV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &ZwpIdleInhibitorV1,
    _: zwp_idle_inhibitor_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ZwpIdleInhibitorV1,
    _: &(),
  ) -> Result<(), Never> {
    state
      .idle
      .inhibitors
      .retain(|inhibitor| inhibitor.wire != *wire);

    Ok(())
  }
}
