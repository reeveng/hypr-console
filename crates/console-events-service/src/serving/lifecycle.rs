use super::{
  BTreeMap, Change, Door, Duration, EventGroup, Pool, Publication, REQUEST_TIME, Rejected, Who,
};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};
use console_core_time::DurationArithmetic;

pub(super) struct Relay {
  pub door: Door,
  pub publishing: Publication,
  pub pool: Pool,
  held: Vec<EventGroup>,
  deadlines: BTreeMap<Who, Duration>,
}

impl Default for Relay {
  fn default() -> Self {
    Self {
      door: Door::Open,
      publishing: Publication::Idle,
      pool: Pool::default(),
      held: Vec::new(),
      deadlines: BTreeMap::new(),
    }
  }
}

pub(super) enum Input {
  Woke(Duration),
  Admission(Admission),
  Client(ClientEvent),
  Subscription(Subscription),
  Delivery(Delivery),
}

pub(super) enum Admission {
  Rejected(Rejected, std::io::Error),
  AcceptedBatch,
}

pub(super) enum ClientEvent {
  Partial(Who, Duration),
  Complete(Who),
  Gone(Who),
}

pub(super) enum Subscription {
  Subscribe(Who, EventGroup),
  Unsubscribe(Who, EventGroup),
  Started(EventGroup),
}

pub(super) enum Delivery {
  Queued,
  Drain,
  Published(Publication),
}

#[derive(Debug)]
pub(super) enum Work {
  Close(Who),
  Hold(EventGroup),
  Replay(Who, Change),
  Publish,
  Warn(std::io::Error),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Warn(_) => &[Service::Console],
      Self::Close(_) | Self::Hold(_) | Self::Replay(..) | Self::Publish => &[Service::Events],
    })
  }
}

#[doc = "Owner = event relay"]
#[doc = "Lifetime = 1 second per incomplete request"]
#[doc = "Cost = 256 client deadlines per wake"]
#[doc = "Failure = Close expired clients and pause failed admission"]
#[doc = "Recovery = Retry admission on wake"]
#[doc = "Late events = Remove client deadlines and subscriptions on disconnect"]
#[doc = "Authorize Initialize by relay driver -> none"]
#[doc = "Authorize Admission by listener -> Warn"]
#[doc = "Authorize Client by client transport -> none"]
#[doc = "Authorize Delivery by publication queue -> Publish"]
#[doc = "Authorize Subscription by subscriber -> Hold, Replay"]
#[doc = "Authorize Woke by driver timer -> Close"]
impl MultiEffectMachine for Relay {
  type State = Self;
  type Input = ();
  type Request = Input;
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
    request: Input,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    let Ok(()) = match request {
      Input::Woke(now) => state.woke(now, effects),
      Input::Admission(event) => state.admit(event, effects),
      Input::Client(event) => state.client(event),
      Input::Subscription(event) => state.subscription(event, effects),
      Input::Delivery(event) => state.delivery(event, effects),
    };

    Ok(state)
  }
}

impl Relay {
  fn woke(
    &mut self,
    now: Duration,
    effects: &mut impl EffectCollector<Work>,
  ) -> Result<(), Never> {
    self.door = match self.door {
      Door::Resting => Door::Retrying,
      Door::Open | Door::Retrying => self.door,
    };

    for (&who, &due) in &self.deadlines {
      match due.cmp(&now) {
        std::cmp::Ordering::Greater => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
          let Ok(()) = effects.offer(Work::Close(who));
        }
      }
    }

    Ok(())
  }

  fn admit(
    &mut self,
    event: Admission,
    effects: &mut impl EffectCollector<Work>,
  ) -> Result<(), Never> {
    self.door = match (self.door, event) {
      (_, Admission::AcceptedBatch) => Door::Open,
      (Door::Open, Admission::Rejected(Rejected::Gone, fault)) => {
        let Ok(()) = effects.offer(Work::Warn(fault));
        Door::Resting
      }
      (_, Admission::Rejected(Rejected::Gone, _)) => Door::Resting,
      (Door::Retrying, Admission::Rejected(Rejected::NotYet, _)) => Door::Open,
      (_, Admission::Rejected(Rejected::NotYet | Rejected::Interrupted, _)) => self.door,
    };
    Ok(())
  }

  fn client(&mut self, event: ClientEvent) -> Result<(), Never> {
    match event {
      ClientEvent::Partial(who, now) => {
        self
          .deadlines
          .entry(who)
          .or_insert_with(|| now.within_limits_add(REQUEST_TIME));
      }
      ClientEvent::Complete(who) => {
        self.deadlines.remove(&who);
      }
      ClientEvent::Gone(who) => {
        self.deadlines.remove(&who);
        let Ok(()) = self.pool.remove(who);
      }
    }

    Ok(())
  }

  fn subscription(
    &mut self,
    event: Subscription,
    effects: &mut impl EffectCollector<Work>,
  ) -> Result<(), Never> {
    match event {
      Subscription::Subscribe(who, group) => {
        let Ok(replay) = self.pool.subscribe(who, group.clone());
        let held = self.held.iter().any(|source| match (source, &group) {
          (EventGroup::Default(_), EventGroup::Default(_)) => true,
          (active, requested) => active == requested,
        });
        let Ok(()) = effects.offer_all((!held).then_some(Work::Hold(group)));
        effects.offer_all(replay.map(|change| Work::Replay(who, change)))
      }
      Subscription::Unsubscribe(who, group) => self.pool.unsubscribe(who, &group),
      Subscription::Started(group) => {
        self.held.push(group);
        Ok(())
      }
    }
  }

  fn delivery(
    &mut self,
    event: Delivery,
    effects: &mut impl EffectCollector<Work>,
  ) -> Result<(), Never> {
    match event {
      Delivery::Queued => self.publishing = Publication::Queued,
      Delivery::Published(status) => self.publishing = status,
      Delivery::Drain => match self.publishing {
        Publication::Queued => return effects.offer(Work::Publish),
        Publication::Idle => {}
      },
    }

    Ok(())
  }

  pub fn next_deadline(&self) -> Result<Option<Duration>, Never> {
    Ok(self.deadlines.values().copied().min())
  }

  pub fn update(&mut self, request: Input) -> Result<Vec<Work>, Never> {
    let Ok(turn) = Self::transition(std::mem::take(self), request);
    *self = turn.state;
    Ok(turn.effects)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn keys_share_a_watcher_and_keep_separate_subscriptions() {
    let mut relay = Relay::default();
    let Ok(who) = relay.pool.joined();
    let first = EventGroup::Default("clock".to_owned());
    let second = EventGroup::Default("pointer-speed".to_owned());
    let Ok(_) = relay.update(Input::Subscription(Subscription::Started(first)));
    let Ok(actions) = relay.update(Input::Subscription(Subscription::Subscribe(
      who,
      second.clone(),
    )));
    assert!(actions.is_empty());
    let Ok(groups) = relay.pool.event_groups();
    assert!(groups.contains(&second));
  }

  #[test]
  fn draining_keeps_requesting_publication_until_the_queue_is_empty() {
    let mut relay = Relay::default();
    let Ok(idle) = relay.update(Input::Delivery(Delivery::Drain));
    assert!(idle.is_empty());
    let Ok(_) = relay.update(Input::Delivery(Delivery::Queued));
    let Ok(first) = relay.update(Input::Delivery(Delivery::Drain));
    assert!(matches!(first.as_slice(), [Work::Publish]));
    let Ok(_) = relay.update(Input::Delivery(Delivery::Published(Publication::Queued)));
    let Ok(again) = relay.update(Input::Delivery(Delivery::Drain));
    assert!(matches!(again.as_slice(), [Work::Publish]));
    let Ok(_) = relay.update(Input::Delivery(Delivery::Published(Publication::Idle)));
    let Ok(done) = relay.update(Input::Delivery(Delivery::Drain));
    assert!(done.is_empty());
  }

  #[test]
  fn a_subscription_requests_the_source_before_replay_until_startup_succeeds() {
    let mut relay = Relay::default();
    let Ok(who) = relay.pool.joined();
    let change = Change {
      event_group: EventGroup::Sound,
      text: "ready".to_owned(),
    };
    let Ok(_) = relay.pool.publish(&change);
    let subscribe = || Input::Subscription(Subscription::Subscribe(who, EventGroup::Sound));
    let Ok(first) = relay.update(subscribe());
    assert!(matches!(
      first.as_slice(),
      [Work::Hold(EventGroup::Sound), Work::Replay(_, _)]
    ));
    let Ok(retry) = relay.update(subscribe());
    assert!(matches!(
      retry.as_slice(),
      [Work::Hold(EventGroup::Sound), Work::Replay(_, _)]
    ));
    let Ok(_) = relay.update(Input::Subscription(Subscription::Started(
      EventGroup::Sound,
    )));
    let Ok(held) = relay.update(subscribe());
    assert!(matches!(held.as_slice(), [Work::Replay(_, replay)] if replay == &change));
  }

  #[test]
  fn a_trickle_does_not_renew_a_request_and_disconnect_clears_the_deadline() {
    let mut relay = Relay::default();
    let Ok(_) = relay.update(Input::Client(ClientEvent::Partial(3, Duration::ZERO)));
    let Ok(_) = relay.update(Input::Client(ClientEvent::Partial(3, REQUEST_TIME)));
    let Ok(work) = relay.update(Input::Woke(REQUEST_TIME));
    assert!(matches!(work.as_slice(), [Work::Close(3)]));
    let Ok(_) = relay.update(Input::Client(ClientEvent::Gone(3)));
    assert_eq!(relay.next_deadline(), Ok(None));
  }

  #[test]
  fn a_failed_retry_rests_without_another_warning() {
    let mut relay = Relay::default();
    let Ok(first) = relay.update(Input::Admission(Admission::Rejected(
      Rejected::Gone,
      std::io::Error::other("closed"),
    )));
    assert!(matches!(first.as_slice(), [Work::Warn(_)]));
    let Ok(_) = relay.update(Input::Woke(Duration::ZERO));
    assert_eq!(relay.door, Door::Retrying);
    let Ok(second) = relay.update(Input::Admission(Admission::Rejected(
      Rejected::Gone,
      std::io::Error::other("closed"),
    )));
    assert!(second.is_empty());
    assert_eq!(relay.door, Door::Resting);
  }
}
