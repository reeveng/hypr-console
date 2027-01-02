//! Deliver bus and popup requests in order. Only the driver contacts other
//! services. A timer starts after the reply, even if sending the reply failed.

use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::{Reject, RejectSome};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service, SingleEffectMachine,
  portable::Effect,
};
use console_core_time::{Duration, ElapsedTime};

use super::countdown::{self, Expired};
use super::{
  Armed, Closed, Expiry, Holding, Message, Modified, Origin, Target, Turn, Why, closed_signals,
  handle_message,
};
use crate::showing;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Delivery {
  holding: Holding,
  hover: Option<Hover>,
}

#[derive(Debug, PartialEq, Eq)]
struct Hover {
  application: String,
  offset: u32,
}

pub enum Event {
  Bus(Message),
  Posted(super::posted::Posted),
  Started(Armed, Instant),
  Activate(Target),
  Pointer(Pointer),
  Tick(Instant),
}

pub enum Pointer {
  Hover(Option<Target>),
  Leave,
  Scroll(Option<Ordering>),
}

#[derive(Debug, PartialEq)]
pub enum Work {
  Send(Message),
  Start(Armed),
  Open(Origin),
  Publish,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Send(_) => &[Service::Session],
      Self::Start(_) => &[Service::Clock],
      Self::Open(_) => &[Service::WorkQueue],
      Self::Publish => &[
        Service::Configuration,
        Service::FileSystem,
        Service::Session,
      ],
    })
  }
}

#[doc = "Owner = delivery owns active notifications and hover state"]
#[doc = "Lifetime = 1 turn per delivery event"]
#[doc = "Cost = 1 countdown per timed notification"]
#[doc = "Failure = leave unknown activation targets untouched"]
#[doc = "Recovery = reload saved notifications on startup"]
#[doc = "Late events = compare the raised identity before changing a notice"]
#[doc = "Authorize Initialize by service -> none"]
#[doc = "Authorize Activate by banner controller -> Send, Open, Publish"]
#[doc = "Authorize Bus by session bus -> Send, Start, Open, Publish"]
#[doc = "Authorize Posted by session bus ownership check -> Send, Start, Publish"]
#[doc = "Authorize Pointer by banner controller -> none"]
#[doc = "Authorize Started by clock driver -> none"]
#[doc = "Authorize Tick by clock driver -> Send, Publish"]
impl MultiEffectMachine for Delivery {
  type State = Self;
  type Input = ();
  type Request = Event;
  type Effect = Work;

  fn initialize(
    _: &(),
    _: Option<Self>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    Ok(Self::default())
  }

  fn handle(
    mut state: Self,
    event: Event,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    let Ok(()) = match event {
      Event::Posted(posted) => {
        let Ok(turn) = posted.receive(&mut state.holding);
        offer(turn, effects)
      }
      Event::Bus(message) => {
        let Ok(turn) = handle_message(&mut state.holding, &message);
        offer(turn, effects)
      }
      Event::Activate(target) => {
        let Ok(turn) = state.holding.activated(target);
        offer(turn, effects)
      }
      Event::Started(armed, now) => state.start(armed, now),
      Event::Tick(now) => state.tick(now, effects),
      Event::Pointer(pointer) => state.pointer(pointer),
    };
    Ok(state)
  }
}

fn offer(turn: Turn, effects: &mut impl EffectCollector<Work>) -> Result<(), Never> {
  let Ok(()) = effects.offer_all(turn.signals.into_iter().chain(turn.say).map(Work::Send));

  match turn.arm {
    Some(
      armed @ Armed {
        expiry: Expiry::Milliseconds(_),
        ..
      },
    ) => {
      let Ok(()) = effects.offer(Work::Start(armed));
    }
    Some(Armed {
      expiry: Expiry::Stays,
      ..
    })
    | None => {}
  }

  let Ok(()) = effects.offer_all(turn.open.map(Work::Open));

  match turn.changed {
    Modified::No => Ok(()),
    Modified::Yes => effects.offer(Work::Publish),
  }
}

impl Delivery {
  pub fn holding(&self) -> Result<&Holding, Never> {
    Ok(&self.holding)
  }

  pub fn banners(&self) -> Result<Vec<showing::Banner<'_>>, Never> {
    let Ok(visible) = self.holding.newest_first();
    let (application, offset) = match &self.hover {
      Some(group) => (Some(group.application.as_str()), group.offset),
      None => (None, 0),
    };
    showing::banners_from(visible, application, offset)
  }

  fn pointer(&mut self, pointer: Pointer) -> Result<(), Never> {
    match pointer {
      Pointer::Hover(Some(target)) => self.hover(target),
      Pointer::Hover(None) => Ok(()),
      Pointer::Scroll(direction) => self.scroll(direction),
      Pointer::Leave => {
        self.hover = None;
        Ok(())
      }
    }
  }

  fn hover(&mut self, target: Target) -> Result<(), Never> {
    let Ok(active) = self.holding.current(target.id, target.raised);
    let notice = match active {
      Some(notice) => notice,
      None => return Ok(()),
    };
    let Ok(application) = showing::application(notice);
    let previous = self.hover.as_ref().map(|hover| hover.application.as_str());

    match previous.cmp(&application) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => {
        self.hover = application.map(|name| Hover {
          application: name.to_owned(),
          offset: 0,
        });
      }
    }

    Ok(())
  }

  fn scroll(&mut self, direction: Option<Ordering>) -> Result<(), Never> {
    let hover = match &mut self.hover {
      Some(hover) => hover,
      None => return Ok(()),
    };
    let Ok(limit) = hover.limit(&self.holding);
    hover.offset = match direction {
      Some(Ordering::Greater) => hover.offset.within_limits_add(1).min(limit),
      Some(Ordering::Less) => hover.offset.within_limits_subtract(1),
      Some(Ordering::Equal) | None => hover.offset.min(limit),
    };
    Ok(())
  }

  fn start(&mut self, armed: Armed, now: Instant) -> Result<(), Never> {
    let Ok(active) = Holding::replacement(&mut self.holding.waiting, armed.id);

    match active.reject(|notice| notice.raised != armed.raised) {
      Some(notice) => {
        let Ok(_) = notice.countdown.observe(countdown::Request::Start(now));
      }
      None => {}
    }

    Ok(())
  }

  pub fn timeout(&self, now: Instant) -> Result<Option<Duration>, Never> {
    let soonest = self
      .holding
      .waiting
      .iter()
      .flat_map(|notice| {
        let Ok(at) = notice.countdown.due();
        at
      })
      .min();
    Ok(soonest.map(|until| until.time_since_or_zero(now).max(Duration::from_millis(1))))
  }

  fn tick(
    &mut self,
    now: Instant,
    effects: &mut impl EffectCollector<Work>,
  ) -> Result<(), Never> {
    self.hover = self.hover.take().reject(|group| {
      let Ok(mut visible) = self.holding.newest_first();
      !visible.any(|notice| {
        let Ok(application) = showing::application(notice);
        application == Some(group.application.as_str())
      })
    });
    let mut expired = Vec::new();

    for notice in &mut self.holding.waiting {
      let Ok(request) = match &self.hover {
        Some(hover) => hover.request(notice, now),
        None => Ok(countdown::Request::Run(now)),
      };
      let Ok(outcome) = notice.countdown.observe(request);

      match outcome {
        Some(Expired) => expired.push(Armed {
          id: notice.notification.id,
          raised: notice.raised,
          expiry: notice.expiry,
        }),
        None => {}
      }
    }

    self.expire(expired, effects)
  }

  #[doc = "Replacements retain their display slot. Send close signals in raise order."]
  fn expire(
    &mut self,
    mut expired: Vec<Armed>,
    effects: &mut impl EffectCollector<Work>,
  ) -> Result<(), Never> {
    expired.sort_unstable_by_key(|armed| armed.raised);
    let mut closed = Vec::new();

    for armed in expired {
      let Ok(outcome) = self.holding.ran_out(&armed);

      match outcome {
        Closed::Yes => closed.push(armed.id),
        Closed::No => {}
      }
    }

    match closed.as_slice() {
      [] => Ok(()),
      [_, ..] => {
        let Ok(signals) = closed_signals(&closed, Why::RanOut);
        let Ok(()) = effects.offer_all(signals.into_iter().map(Work::Send));
        effects.offer(Work::Publish)
      }
    }
  }
}

impl Hover {
  fn limit(&self, holding: &Holding) -> Result<u32, Never> {
    let Ok(total) = console_core_number_conversion::fitted::<_, u32>(
      holding
        .waiting
        .iter()
        .reject(|active| {
          let Ok(application) = showing::application(active);
          application != Some(self.application.as_str())
        })
        .count(),
    );
    Ok(total.within_limits_subtract(showing::MOST))
  }

  fn request(
    &self,
    notice: &super::ActiveNotification,
    now: Instant,
  ) -> Result<countdown::Request, Never> {
    let Ok(application) = showing::application(notice);
    Ok(match application.cmp(&Some(self.application.as_str())) {
      Ordering::Equal => countdown::Request::Pause(now),
      Ordering::Less | Ordering::Greater => countdown::Request::Run(now),
    })
  }
}

#[doc = "Providers report delivery failures locally and continue with the remaining work."]
pub trait Host {
  fn send(&mut self, message: &Message) -> Result<(), Never>;

  fn now(&mut self) -> Result<Instant, Never>;

  fn open(&mut self, origin: Origin) -> Result<(), Never>;

  fn publish(&mut self, holding: &Holding) -> Result<(), Never>;
}

impl Delivery {
  fn update(&mut self, event: Event) -> Result<Vec<Work>, Never> {
    let Ok(turn) = Self::transition(std::mem::take(self), event);
    *self = turn.state;
    Ok(turn.effects)
  }

  #[must_use]
  pub fn dispatch<H: Host>(&mut self, event: Event) -> impl Effect<(), Never, H> {
    move |host: &mut H| {
      let Ok(effects) = self.update(event);

      for work in effects {
        let Ok(()) = match work {
          Work::Send(message) => host.send(&message),
          Work::Start(armed) => {
            let Ok(now) = host.now();
            let Ok(_) = self.update(Event::Started(armed, now));
            Ok(())
          }
          Work::Open(origin) => host.open(origin),
          Work::Publish => host.publish(&self.holding),
        };
      }

      Ok(())
    }
  }
}

#[cfg(test)]
mod tests;
