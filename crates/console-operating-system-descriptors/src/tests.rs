use super::*;
use console_core_time::Duration;
use std::io;
#[cfg(all(target_os = "linux", feature = "packets"))]
use std::os::fd::{AsFd, BorrowedFd};

#[test]
fn retry_conditions_preserve_the_original_io_result() {
  let success = classify_io(Ok(42));
  assert!(matches!(success, Ok(42)));

  for (kind, expected) in [
    (io::ErrorKind::Interrupted, IoCondition::Interrupted),
    (io::ErrorKind::WouldBlock, IoCondition::WouldBlock),
    (io::ErrorKind::BrokenPipe, IoCondition::Other),
    (io::ErrorKind::InvalidInput, IoCondition::Other),
  ] {
    let attempt = classify_io::<()>(Err(io::Error::new(kind, "context")));
    let actual = match attempt {
      Ok(()) => None,
      Err((condition, error)) => Some((condition, error.kind(), error.to_string())),
    };
    assert_eq!(actual, Some((expected, kind, String::from("context"))));
  }
}

fn write_byte(writer: &impl std::os::fd::AsFd) -> io::Result<()> {
  let written = write_available(writer, b"x")?;
  assert_eq!(written, 1);
  Ok(())
}

fn read_byte(reader: &io::PipeReader) -> io::Result<()> {
  let mut byte = [0];
  let length = read_available(reader, &mut byte)?;
  assert_eq!(length, 1);
  assert_eq!(byte, *b"x");
  Ok(())
}

#[test]
fn readiness_is_replaced_on_timeout_even_for_large_sets() -> io::Result<()> {
  let (reader, writer) = notification_pipe()?;
  let mut sources = vec![WatchSource::from((&reader, Conditions::READABLE)); 17];
  write_byte(&writer)?;
  let ready = wait_sources(&mut sources, Some(&Duration::ZERO))?;
  assert_eq!(ready, 17);
  for source in &sources {
    assert_eq!(source.observed & Conditions::READABLE, Conditions::READABLE);
  }
  read_byte(&reader)?;
  let timeout = wait_sources(&mut sources, Some(&Duration::ZERO))?;
  assert_eq!(timeout, 0);
  for source in &sources {
    assert_eq!(source.observed, Conditions::EMPTY);
  }
  Ok(())
}

#[test]
fn transfer_uses_standard_pipe_ends_and_reports_writer_close() -> io::Result<()> {
  use std::io::{Read, Write};

  let (mut reader, mut writer): (io::PipeReader, io::PipeWriter) = transfer_pipe()?;
  let input = inheritance(&reader)?;
  let output = inheritance(&writer)?;
  assert_eq!(input, Inheritance::CloseOnExec);
  assert_eq!(output, Inheritance::CloseOnExec);
  writer.write_all(b"a")?;
  drop(writer);
  let mut byte = [0];
  reader.read_exact(&mut byte)?;
  assert_eq!(byte, *b"a");
  let end = reader.read(&mut byte)?;
  assert_eq!(end, 0);
  Ok(())
}

#[test]
fn pipe_ends_close_on_exec() -> io::Result<()> {
  let (reader, writer) = notification_pipe()?;
  let input = inheritance(&reader)?;
  let output = inheritance(&writer)?;
  assert_eq!(input, Inheritance::CloseOnExec);
  assert_eq!(output, Inheritance::CloseOnExec);
  Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
  use super::*;

  #[test]
  fn closing_the_writer_preserves_the_final_message() -> io::Result<()> {
    let (reader, writer) = notification_pipe()?;
    write_byte(&writer)?;
    drop(writer);
    let mut sources = [WatchSource::from((&reader, Conditions::READABLE))];
    let count = wait_sources(&mut sources, Some(&Duration::ZERO))?;
    assert_eq!(count, 1);
    let [source] = sources;
    let expected = Conditions::READABLE | Conditions::CLOSED;
    assert_eq!(source.observed & expected, expected);
    read_byte(&reader)
  }

  fn verify_one_shot(events: &registrations::Registrations, ticket: u64) -> io::Result<()> {
    let first = events.pending().map(|mut tickets| tickets.next())?;
    let next = events.pending().map(|mut tickets| tickets.next())?;
    assert_eq!(first, Some(ticket));
    assert_eq!(next, None);
    Ok(())
  }

  fn replace_subscription(
    events: &registrations::Registrations,
    reader: &io::PipeReader,
  ) -> io::Result<()> {
    events.remove(reader)?;
    events.subscribe(reader, 43, registrations::Direction::Read)?;
    verify_one_shot(events, 43)
  }

  #[test]
  fn a_registration_fires_only_once_until_replaced() -> io::Result<()> {
    use registrations::{Direction, Registrations};
    let (reader, writer) = notification_pipe()?;
    let events = Registrations::new()?;
    events.subscribe(&reader, 42, Direction::Read)?;
    write_byte(&writer)?;
    verify_one_shot(&events, 42)?;
    replace_subscription(&events, &reader)
  }

  #[test]
  fn fixing_the_extent_and_freezing_the_content_are_distinct() -> io::Result<()> {
    let file = memory::fixed_size("test", 4)?;
    let before = memory::protection(&file)?;
    assert_eq!(before, memory::Protection::WritableFixedSize);
    write_byte(&file)?;
    memory::freeze(&file)?;
    let after = memory::protection(&file)?;
    assert_eq!(after, memory::Protection::Immutable);
    assert!(matches!(write_available(&file, b"b"), Err(_denied)));
    Ok(())
  }

  #[cfg(feature = "packets")]
  fn verify_copy(receiver: BorrowedFd<'_>, reader: &io::PipeReader) -> io::Result<()> {
    let mut byte = [0];
    let (length, received) = packets::receive(receiver, &mut byte)?;
    assert_eq!(length, 1);
    assert_eq!(byte, *b"a");
    let copy = received.ok_or(io::ErrorKind::InvalidData)?;
    let mode = inheritance(&copy)?;
    assert_eq!(mode, Inheritance::CloseOnExec);
    write_byte(&copy)?;
    read_byte(reader)
  }

  #[cfg(feature = "packets")]
  #[test]
  fn packet_endpoints_close_on_exec() -> io::Result<()> {
    let (sender, receiver) = packets::pair()?;
    let outgoing = inheritance(&sender)?;
    let incoming = inheritance(&receiver)?;
    assert_eq!(outgoing, Inheritance::CloseOnExec);
    assert_eq!(incoming, Inheritance::CloseOnExec);
    Ok(())
  }

  #[cfg(feature = "packets")]
  #[test]
  fn packets_preserve_descriptor_ownership_and_reject_truncation() -> io::Result<()> {
    let (sender, receiver) = packets::pair()?;
    let (reader, writer) = notification_pipe()?;
    let handle = std::os::fd::OwnedFd::from(writer);
    packets::send(sender.as_fd(), b"a", Some(&handle))?;
    drop(handle);
    verify_copy(receiver.as_fd(), &reader)?;
    packets::send(sender.as_fd(), b"too long", None)?;
    let rejected = packets::receive(receiver.as_fd(), &mut [0])
      .map(|_| ())
      .map_err(|error| error.kind());
    assert!(matches!(rejected, Err(io::ErrorKind::InvalidData)));
    Ok(())
  }
}

#[test]
fn the_last_read_and_the_close_can_be_observed_independently() {
  let final_read = Conditions::READABLE | Conditions::CLOSED;
  assert_eq!(Readiness::from(final_read), Readiness::Ready(final_read));
  assert_eq!(
    Readiness::from(final_read & Conditions::READABLE),
    Readiness::Ready(Conditions::READABLE)
  );
  assert_eq!(
    Readiness::from(final_read & Conditions::WRITABLE),
    Readiness::Idle
  );
}
