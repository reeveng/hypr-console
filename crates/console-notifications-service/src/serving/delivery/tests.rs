use super::*;
use crate::serving::tests::{calling, notify};
use crate::serving::{CLEAR_ALL, CLOSE_NOTIFICATION, Choice, QUIET_ON};
use console_bus_freedesktop::messages::{Kind, Value};

#[derive(Debug, PartialEq)]
enum Call {
  Reply,
  Closed(Vec<Value>),
  Clock,
  Open,
  Publish(Vec<u32>),
}

struct Recorder {
  now: Instant,
  calls: Vec<Call>,
}

impl Host for Recorder {
  fn send(&mut self, message: &Message) -> Result<(), Never> {
    self.calls.push(match message.kind {
      Kind::Signal => Call::Closed(message.values.clone()),
      Kind::Call | Kind::Answer | Kind::ErrorReply => Call::Reply,
    });
    Ok(())
  }

  fn now(&mut self) -> Result<Instant, Never> {
    self.calls.push(Call::Clock);
    Ok(self.now)
  }

  fn open(&mut self, _: Origin) -> Result<(), Never> {
    self.calls.push(Call::Open);
    Ok(())
  }

  fn publish(&mut self, holding: &Holding) -> Result<(), Never> {
    let Ok(active) = holding.waiting();
    self.calls.push(Call::Publish(
      active.iter().map(|one| one.notification.id).collect(),
    ));
    Ok(())
  }
}

const FIRST: Target = Target {
  id: 1,
  raised: 1,
  choice: Choice::Open,
};

fn recorder() -> Result<Recorder, Never> {
  let Ok(now) =
    console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
  Ok(Recorder {
    now,
    calls: Vec::new(),
  })
}

fn notice(id: u32, length: i32) -> Result<Event, Never> {
  let Ok(message) = notify("Hello", id, Vec::new(), length);
  Ok(Event::Bus(message))
}

#[test]
fn replacing_a_notice_retires_its_wakeup_and_rejects_late_clicks() {
  let Ok(mut host) = recorder();
  let mut service = Delivery::default();
  let Ok(first) = notice(0, 10);
  let deliver = service.dispatch(first);
  assert!(host.calls.is_empty());
  let Ok(()) = deliver.run(&mut host);
  assert_eq!(
    host.calls,
    [Call::Reply, Call::Clock, Call::Publish(vec![1])]
  );
  assert_eq!(
    service.timeout(host.now),
    Ok(Some(Duration::from_millis(10)))
  );

  let Ok(second) = notice(1, 200);
  let Ok(()) = service.dispatch(second).run(&mut host);
  host.calls.clear();
  let Ok(()) = service.dispatch(Event::Activate(FIRST)).run(&mut host);
  assert!(host.calls.is_empty());
  assert_eq!(
    service.timeout(host.now),
    Ok(Some(Duration::from_millis(200)))
  );

  let Ok(stays) = notice(1, 0);
  let Ok(()) = service.dispatch(stays).run(&mut host);
  assert_eq!(host.calls, [Call::Reply, Call::Publish(vec![1])]);
  assert_eq!(service.timeout(host.now), Ok(None));
}

#[test]
fn only_the_current_raise_can_start_a_countdown_once() -> Result<(), &'static str> {
  let Ok(host) = recorder();
  let Ok(first) = notice(0, 10);
  let Ok(turn) = Delivery::transition(Delivery::default(), first);
  let old = match turn.effects.as_slice() {
    [Work::Send(_), Work::Start(armed), Work::Publish] => *armed,
    _other => return Err("missing first timer"),
  };
  let Ok(second) = notice(1, 200);
  let Ok(mut next) = Delivery::transition(turn.state, second);
  let current = match next.effects.as_slice() {
    [Work::Send(_), Work::Start(armed), Work::Publish] => *armed,
    _other => return Err("missing replacement timer"),
  };

  assert_eq!(next.state.update(Event::Started(old, host.now)), Ok(vec![]));
  assert_eq!(next.state.timeout(host.now), Ok(None));
  assert_eq!(
    next.state.update(Event::Started(current, host.now)),
    Ok(vec![])
  );
  let later = host
    .now
    .checked_add(Duration::from_secs(1))
    .ok_or("clock range")?;
  assert_eq!(
    next.state.update(Event::Started(current, later)),
    Ok(vec![])
  );
  assert_eq!(
    next.state.timeout(host.now),
    Ok(Some(Duration::from_millis(200)))
  );
  Ok(())
}

#[test]
fn closing_clearing_and_activating_drop_timers_immediately() {
  let Ok(mut host) = recorder();
  let mut service = Delivery::default();
  let Ok(first) = notice(0, 100);
  let Ok(()) = service.dispatch(first).run(&mut host);
  host.calls.clear();
  let Ok(()) = service.dispatch(Event::Activate(FIRST)).run(&mut host);
  assert_eq!(
    host.calls,
    [
      Call::Closed(vec![Value::Unsigned32(1), Value::Unsigned32(2)]),
      Call::Open,
      Call::Publish(vec![])
    ]
  );
  assert_eq!(service.timeout(host.now), Ok(None));

  let Ok(close) = calling(CLOSE_NOTIFICATION);
  let Ok(close_one) = close.carrying("u", vec![Value::Unsigned32(2)]);
  let Ok(clear) = calling(CLEAR_ALL);

  for message in [close_one, clear] {
    let Ok(next) = notice(0, 100);
    let Ok(()) = service.dispatch(next).run(&mut host);
    host.calls.clear();
    let Ok(()) = service.dispatch(Event::Bus(message)).run(&mut host);
    assert!(matches!(
      host.calls.as_slice(),
      [Call::Closed(_), Call::Reply, Call::Publish(_)]
    ));
    assert_eq!(service.timeout(host.now), Ok(None));
  }
}

#[test]
fn hover_pauses_the_group_until_quiet_mode_hides_it() -> Result<(), &'static str> {
  let Ok(mut host) = recorder();
  let mut service = Delivery::default();
  let Ok(first) = notice(0, 100);
  let Ok(second) = notice(0, 200);
  let pause = host
    .now
    .checked_add(Duration::from_millis(25))
    .ok_or("clock range")?;
  let later = host
    .now
    .checked_add(Duration::from_secs(2))
    .ok_or("clock range")?;

  for event in [
    first,
    second,
    Event::Pointer(Pointer::Hover(Some(FIRST))),
    Event::Tick(pause),
    Event::Tick(later),
  ] {
    let Ok(()) = service.dispatch(event).run(&mut host);
  }

  assert_eq!(service.timeout(later), Ok(None));
  let Ok(quiet) = calling(QUIET_ON);
  let Ok(()) = service.dispatch(Event::Bus(quiet)).run(&mut host);
  let Ok(()) = service.dispatch(Event::Tick(later)).run(&mut host);
  assert_eq!(service.timeout(later), Ok(Some(Duration::from_millis(75))));
  assert!(service.hover.is_none());
  Ok(())
}

#[test]
fn hover_wins_at_the_deadline_and_leaving_expires_in_raise_order_once() -> Result<(), &'static str>
{
  let Ok(mut host) = recorder();
  let mut service = Delivery::default();
  let due = host
    .now
    .checked_add(Duration::from_millis(100))
    .ok_or("clock range")?;

  for id in [0, 0, 1] {
    let Ok(event) = notice(id, 100);
    let Ok(()) = service.dispatch(event).run(&mut host);
  }

  host.calls.clear();
  let hit = Target { raised: 3, ..FIRST };
  let Ok(()) = service
    .dispatch(Event::Pointer(Pointer::Hover(Some(hit))))
    .run(&mut host);
  let Ok(()) = service.dispatch(Event::Tick(due)).run(&mut host);
  assert!(host.calls.is_empty());

  for event in [
    Event::Pointer(Pointer::Leave),
    Event::Tick(due),
    Event::Tick(due),
  ] {
    let Ok(()) = service.dispatch(event).run(&mut host);
  }

  assert_eq!(
    host.calls,
    [
      Call::Closed(vec![Value::Unsigned32(2), Value::Unsigned32(1)]),
      Call::Closed(vec![Value::Unsigned32(1), Value::Unsigned32(1)]),
      Call::Publish(vec![]),
    ]
  );
  assert_eq!(service.timeout(due), Ok(None));
  Ok(())
}

#[test]
fn scrolling_stays_with_one_group_and_other_applications_still_expire() -> Result<(), &'static str>
{
  let Ok(mut host) = recorder();
  let mut service = Delivery::default();

  for _ in 0..4 {
    let Ok(event) = notice(0, 100);
    let Ok(()) = service.dispatch(event).run(&mut host);
  }

  let Ok(mut other) = notify("Elsewhere", 0, Vec::new(), 100);
  let name = other.values.first_mut().ok_or("missing application")?;
  *name = Value::Word("Other".to_owned());
  let now = host.now;
  let due = now
    .checked_add(Duration::from_millis(100))
    .ok_or("clock range")?;

  for event in [
    Event::Bus(other),
    Event::Pointer(Pointer::Hover(Some(FIRST))),
    Event::Pointer(Pointer::Scroll(Some(Ordering::Greater))),
    Event::Pointer(Pointer::Hover(Some(FIRST))),
    Event::Tick(now),
    Event::Tick(due),
  ] {
    let Ok(()) = service.dispatch(event).run(&mut host);
  }

  let Ok(banners) = service.banners();
  let ids: Vec<_> = banners
    .iter()
    .map(|one| one.active.notification.id)
    .collect();
  assert_eq!(ids, [3, 2, 1]);
  assert_eq!(service.timeout(due), Ok(None));
  assert_eq!(host.calls.last(), Some(&Call::Publish(vec![1, 2, 3, 4])));
  Ok(())
}
