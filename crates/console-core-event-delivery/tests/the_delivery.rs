use console_core_effect::{
  portable::Effect,
  pull::{Pull, Take},
  queue::Refused,
};
use console_core_event_delivery::{
  event_log::{self, Entry, Feed, Item, Mode, Notice, Reader, Sequence, Watch},
  subscription_reference::Subscription,
};

#[test]
fn a_gap_survives_reattachment_until_rescan() -> Result<(), event_log::Fault> {
  let Ok(mut feed) = Feed::<u8, 1, 1, 1>::new();
  let id = feed.subscribe(Watch::Durable { after: Sequence(0) })?;
  let Ok(_) = event_log::publish(Notice::Durable(1)).run(&mut feed);
  let Ok(_) = event_log::publish(Notice::Durable(2)).run(&mut feed);
  let gap = Err(event_log::Failure::Gap(Sequence(2)));
  assert_eq!(Mode::Replay.read(id).run(&mut feed), gap);

  {
    let Ok(mut reader) = Reader::attach(&mut feed, id, Mode::Replay);
    assert_eq!(reader.pull().run(&mut ()), gap);
  }

  let restart = feed.rescan(id)?;
  assert_eq!(restart, Sequence(1));
  assert_eq!(
    Mode::Replay.read(id).run(&mut feed),
    Ok(Take::Item(Item::Committed(Entry {
      sequence: Sequence(2),
      body: 2
    })))
  );
  assert_eq!(Mode::Replay.read(id).run(&mut feed), Ok(Take::Pending));
  feed.close(id)?;
  assert_eq!(Mode::Replay.read(id).run(&mut feed), Ok(Take::End));
  Ok(())
}

#[test]
fn replay_omits_fragments_and_live_pulls_do_not_advance_the_cursor()
-> Result<(), event_log::Fault> {
  let Ok(mut feed) = Feed::<u8, 2, 1, 2>::new();
  let id = feed.subscribe(Watch::Live {
    after: Sequence(0),
    limit: 2,
  })?;
  let Ok(_) = event_log::publish(Notice::Fragment(4)).run(&mut feed);
  let Ok(_) = event_log::publish(Notice::Durable(5)).run(&mut feed);
  assert_eq!(
    Mode::Live.read(id).run(&mut feed),
    Ok(Take::Item(Item::Fragment(4)))
  );
  let durable = Ok(Take::Item(Item::Committed(Entry {
    sequence: Sequence(1),
    body: 5,
  })));
  assert_eq!(Mode::Live.read(id).run(&mut feed), durable);
  assert_eq!(Mode::Replay.read(id).run(&mut feed), durable);
  assert_eq!(Mode::Replay.read(id).run(&mut feed), Ok(Take::Pending));
  Ok(())
}

#[test]
fn a_slow_subscriber_preserves_the_previous_value_and_all_cursors() -> Result<(), Refused<u8>> {
  type Current = Subscription<u8, 2, 1>;
  let mut state = Current::new(1)?;
  let read = |subscription: &mut Current, reader| {
    let Ok(receive) = subscription.receive(reader);
    receive.map(|work| {
      let Ok(take) = work.run(&mut ());
      take
    })
  };
  assert_eq!(read(&mut state, 0), Some(Take::Item(1)));
  assert_eq!(Current::set(2).run(&mut state), Err(Refused::Full(2)));
  assert_eq!(Current::get().run(&mut state), Ok(1));
  assert_eq!(read(&mut state, 0), Some(Take::Pending));
  assert_eq!(read(&mut state, 1), Some(Take::Item(1)));
  assert_eq!(Current::set(2).run(&mut state), Ok(()));
  assert_eq!(read(&mut state, 0), Some(Take::Item(2)));
  assert_eq!(read(&mut state, 1), Some(Take::Item(2)));
  assert_eq!(read(&mut state, 2), None);
  Ok(())
}
