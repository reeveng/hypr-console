use console_program_contract::services::feed::{
  self, Entry, Fault, Feed, Notice, Sequence, Watch,
};
use console_program_contract::services::{Delivery, deliver};

#[test]
fn a_fragment_is_not_a_durable_change_and_one_full_subscriber_retires() -> Result<(), Fault> {
  let Ok(mut feed) = Feed::<u8, 2, 2, 2>::new();
  let reader = feed.subscribe(Watch::Durable { after: Sequence(0) })?;
  let slow = feed.subscribe(Watch::Live {
    after: Sequence(0),
    limit: 1,
  })?;
  let Ok(fragment) = feed.publish(Notice::Fragment(9));
  let Ok(published) = feed.publish(Notice::Durable(3));
  assert_eq!(
    fragment.followers.first().copied(),
    Some(feed::ReportFor::Unchanged)
  );
  assert_eq!(
    published.followers.first().copied(),
    Some(feed::ReportFor::Coalesced)
  );
  assert_eq!(
    published.followers.get(1).copied(),
    Some(feed::ReportFor::Retired)
  );
  let Ok(read) = feed.pull(slow);
  assert_eq!(deliver(read), Ok(Some(Delivery::Fragment(9))));
  let Ok(closed) = feed.pull(slow);
  assert_eq!(deliver(closed), Ok(Some(Delivery::Closed)));
  let Ok(durable) = feed.replay(reader);
  assert_eq!(deliver(durable), Ok(Some(Delivery::Changed(3))));
  assert_eq!(
    durable,
    feed::Read::Durable(Entry {
      sequence: Sequence(1),
      body: 3
    })
  );
  let Ok(caught) = feed.replay(reader);
  assert_eq!(deliver(caught), Ok(Some(Delivery::CaughtUp)));
  Ok(())
}
