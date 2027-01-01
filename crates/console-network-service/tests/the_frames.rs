use console_core_networking::device::{Device, ReceiveToken, TransmitToken};
use console_core_networking::time::Instant;
use console_network_service::frames::{Activity, Fault, Frames, Traffic};

#[test]
fn a_link_owns_one_slot_per_direction_until_the_matching_device_release() -> Result<(), Fault> {
  let Ok(mut link) = Frames::new(1);
  let time = Instant::ZERO;
  let mut input = [3; 1514];
  let mut expected = Activity {
    generation: 1,
    ..Activity::default()
  };

  assert_eq!(link.deliver(&[0; 1515]), Err(Fault::InvalidLength));
  assert_eq!(link.deliver(&[0; 13]), Err(Fault::InvalidLength));
  assert_eq!(link.activity(), Ok(expected));
  link.deliver(&input)?;
  expected.delivered = Traffic {
    frames: 1,
    bytes: 1514,
  };
  input.fill(4);
  assert_eq!(link.deliver(&input), Err(Fault::Occupied));

  let send = link.transmit(time).ok_or(Fault::Occupied)?;
  send.consume(1514, |frame| frame.fill(7));
  assert_eq!(link.activity(), Ok(expected));
  assert!(link.receive(time).is_none());
  assert!(link.transmit(time).is_none());
  let initial = link.submit()?;
  let (first, packet) = initial.ok_or(Fault::Occupied)?;
  assert_eq!(packet, [7; 1514]);
  let repeated = link.submit()?;
  assert_eq!(repeated, None);
  expected.submitted = Traffic {
    frames: 1,
    bytes: 1514,
  };
  assert_eq!(link.activity(), Ok(expected));
  assert!(link.transmit(time).is_none());

  link.complete(first)?;
  expected.completed = expected.submitted;
  assert_eq!(link.complete(first), Err(Fault::UnexpectedCompletion));
  assert_eq!(link.activity(), Ok(expected));
  let (received, response) = link.receive(time).ok_or(Fault::Occupied)?;
  received.consume(|frame| assert_eq!(frame, [3; 1514]));
  response.consume(14, |frame| assert_eq!(frame, [0; 14]));
  assert_eq!(link.complete(first), Err(Fault::UnexpectedCompletion));
  let next = link.submit()?;
  let (second, next_packet) = next.ok_or(Fault::Occupied)?;
  assert_eq!(next_packet, [0; 14]);
  assert_eq!(link.complete(first), Err(Fault::UnexpectedCompletion));
  expected.submitted = Traffic {
    frames: 2,
    bytes: 1528,
  };
  assert_eq!(link.activity(), Ok(expected));
  assert!(link.transmit(time).is_none());
  link.complete(second)?;
  expected.completed = expected.submitted;
  assert_eq!(link.activity(), Ok(expected));
  assert!(link.receive(time).is_none());
  Ok(())
}

#[test]
fn the_previous_link_cannot_release_a_replacement_using_the_same_slot() -> Result<(), Fault> {
  let Ok(mut old) = Frames::new(10);
  let Ok(mut replacement) = Frames::new(11);

  for link in [&mut old, &mut replacement] {
    let output = link.transmit(Instant::ZERO).ok_or(Fault::Occupied)?;
    output.consume(14, |frame| frame.fill(5));
  }

  let earlier = old.submit()?;
  let present = replacement.submit()?;
  let (stale, _) = earlier.ok_or(Fault::Occupied)?;
  let (live, _) = present.ok_or(Fault::Occupied)?;
  assert_eq!(
    replacement.complete(stale),
    Err(Fault::UnexpectedCompletion)
  );
  let pending = Activity {
    generation: 11,
    submitted: Traffic {
      frames: 1,
      bytes: 14,
    },
    ..Activity::default()
  };
  assert_eq!(replacement.activity(), Ok(pending));
  assert!(replacement.transmit(Instant::ZERO).is_none());
  replacement.complete(live)?;
  assert_eq!(
    old.activity(),
    Ok(Activity {
      generation: 10,
      ..pending
    })
  );
  assert_eq!(
    replacement.activity(),
    Ok(Activity {
      completed: pending.submitted,
      ..pending
    })
  );
  assert!(replacement.transmit(Instant::ZERO).is_some());
  old.complete(stale)
}

#[test]
fn an_invalid_transmit_never_reaches_the_device_or_leaves_a_reusable_slot() -> Result<(), Fault> {
  for size in [0, 13, 1515, u32::MAX] {
    let Ok(mut link) = Frames::new(1);
    let token = link.transmit(Instant::ZERO).ok_or(Fault::Occupied)?;
    token.consume(size, |frame| assert!(frame.is_empty()));
    assert_eq!(link.submit(), Err(Fault::InvalidLength));
    assert_eq!(
      link.activity(),
      Ok(Activity {
        generation: 1,
        ..Activity::default()
      })
    );
    assert!(link.transmit(Instant::ZERO).is_none());
  }

  Ok(())
}
