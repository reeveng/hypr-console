use super::*;

#[test]
fn readiness_is_replaced_on_timeout_even_for_large_sets() -> io::Result<()> {
  let (reader, writer) = notification_pipe()?;
  let mut sources = vec![WatchSource::new(&reader, Conditions::READABLE); 17];
  assert_eq!(write_available(&writer, b"x")?, 1);
  assert_eq!(wait_sources(&mut sources, Some(&Duration::ZERO))?, 17);
  assert!(
    sources
      .iter()
      .all(|source| source.observed().contains(Conditions::READABLE))
  );
  assert_eq!(read_available(&reader, &mut [0])?, 1);
  assert_eq!(wait_sources(&mut sources, Some(&Duration::ZERO))?, 0);
  assert!(sources.iter().all(|source| source.observed().is_empty()));
  Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn closing_the_writer_preserves_the_final_message() -> io::Result<()> {
  let (reader, writer) = notification_pipe()?;
  assert!(closes_on_exec(&reader)? && closes_on_exec(&writer)?);
  assert_eq!(write_available(&writer, b"x")?, 1);
  drop(writer);
  let mut sources = [WatchSource::new(&reader, Conditions::READABLE)];
  assert_eq!(wait_sources(&mut sources, Some(&Duration::ZERO))?, 1);
  let [source] = sources;
  assert!(
    source
      .observed()
      .contains(Conditions::READABLE | Conditions::CLOSED)
  );
  let mut byte = [0];
  assert_eq!(read_available(&reader, &mut byte)?, 1);
  assert_eq!(byte, *b"x");
  Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn a_registration_fires_only_once_until_replaced() -> io::Result<()> {
  use registrations::{Direction, Registrations};
  let (reader, writer) = notification_pipe()?;
  let events = Registrations::new()?;
  events.subscribe(&reader, 42, Direction::Read)?;
  assert_eq!(write_available(&writer, b"x")?, 1);
  assert_eq!(events.pending()?.next(), Some(42));
  assert_eq!(events.pending()?.next(), None);
  events.remove(&reader)?;
  events.subscribe(&reader, 43, Direction::Read)?;
  assert_eq!(events.pending()?.next(), Some(43));
  Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn fixing_the_extent_and_freezing_the_content_are_distinct() -> io::Result<()> {
  let file = memory::fixed_size("test", 4)?;
  assert!(memory::writable_fixed_size(&file)?);
  assert!(!memory::immutable(&file)?);
  assert_eq!(write_available(&file, b"a")?, 1);
  memory::freeze(&file)?;
  assert!(memory::immutable(&file)?);
  assert!(!memory::writable_fixed_size(&file)?);
  assert!(write_available(&file, b"b").is_err());
  Ok(())
}

#[cfg(all(target_os = "linux", feature = "packets"))]
#[test]
fn packets_preserve_descriptor_ownership_and_reject_truncation() -> io::Result<()> {
  let (sender, receiver) = std::os::unix::net::UnixDatagram::pair()?;
  let (reader, writer) = notification_pipe()?;
  packets::send(sender.as_fd(), b"a", Some(&writer))?;
  drop(writer);
  let mut byte = [0];
  let (length, received) = packets::receive(receiver.as_fd(), &mut byte)?;
  assert_eq!(length, 1);
  assert_eq!(byte, *b"a");
  let copy = received.ok_or(io::ErrorKind::InvalidData)?;
  assert!(closes_on_exec(&copy)?);
  assert_eq!(write_available(&copy, b"b")?, 1);
  assert_eq!(read_available(&reader, &mut byte)?, 1);
  assert_eq!(byte, *b"b");

  packets::send(sender.as_fd(), b"too long", None)?;
  assert!(
    matches!(packets::receive(receiver.as_fd(), &mut byte), Err(fault) if fault.kind() == io::ErrorKind::InvalidData)
  );
  Ok(())
}

#[test]
fn the_last_read_and_the_close_can_be_observed_independently() {
  let final_read = Conditions::READABLE | Conditions::CLOSED;
  assert_eq!(final_read.readiness(), Readiness::Ready(final_read));
  assert_eq!(final_read.ready_for(Conditions::READABLE), Readiness::Ready(Conditions::READABLE));
  assert_eq!(final_read.ready_for(Conditions::WRITABLE), Readiness::Idle);
}
