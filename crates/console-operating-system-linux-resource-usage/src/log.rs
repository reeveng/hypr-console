//! Read the Linux log with a fixed limit per record.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_never::Never;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use console_operating_system_atomic_writes::{
  Effect,
  filesystem::{self, FileSystem},
};
use console_core_number_conversion::{fitted, index};
use console_core_resource_usage::Moment;
use console_device_resource_log::{MAX_RECORD_BYTES, of};

#[doc = "Bound the work of opening Battery independently of the log lifetime."]
#[must_use = "this effect does nothing until it is run"]
pub fn recent_sleep<Files: FileSystem>(
  at: &Path,
) -> impl Effect<Option<console_core_resource_usage::Sleep>, io::Error, Files> {
  move |files: &mut Files| {
    let mut log = match files.open_read_only(at) {
      Ok(log) => log,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => return Ok(None),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
      },
    };
    sleep_in_tail(&mut log)
  }
}

fn sleep_in_tail(
  log: &mut (impl Read + Seek),
) -> io::Result<Option<console_core_resource_usage::Sleep>> {
  const LIMIT: u64 = 256 * 1024;
  let end = log.seek(SeekFrom::End(0))?;
  let start = end.within_limits_subtract(LIMIT);
  log.seek(SeekFrom::Start(start))?;
  let bound = end.min(LIMIT);
  let Ok(length) = console_core_number_conversion::index(bound);
  let mut bytes = Vec::with_capacity(length.min(262_144));
  let copied = io::copy(&mut log.take(bound), &mut bytes)?;

  match copied.cmp(&bound) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
  }

  sleep_in_tail_read_moments(start, &bytes)
}

fn sleep_in_tail_read_moments(
  start: u64,
  bytes: &Vec<u8>,
) -> io::Result<Option<console_core_resource_usage::Sleep>> {
  let records = match start {
    0 => bytes.as_slice(),
    _ => {
      let mut lines = Lines(bytes);
      let _partial = lines.next();
      lines.0
    }
  };
  let Ok(moments) = read_moments(records);
  let Ok(sleep) = console_core_resource_usage::last_battery_sleep(&moments);
  Ok(sleep)
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn read_log<Files: FileSystem>(
  at: &Path,
) -> impl Effect<Option<Vec<Moment>>, io::Error, Files> {
  move |files: &mut Files| {
    let bytes = match filesystem::read(at).run(files) {
      Ok(bytes) => bytes,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => return Ok(None),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
      },
    };
    let Ok(moments) = read_moments(&bytes);

    Ok(Some(moments))
  }
}

#[doc = "Split bytes before UTF-8 validation so a broken log entry affects only its own line."]
pub(super) struct Lines<'a>(pub(super) &'a [u8]);

impl<'a> Iterator for Lines<'a> {
  type Item = &'a [u8];

  fn next(&mut self) -> Option<Self::Item> {
    self.0.first()?;
    let (line, rest) = match self
      .0
      .iter()
      .enumerate()
      .find_map(|(offset, byte)| match byte {
        b'\n' => offset.checked_add(1),
        _ => None,
      }) {
      Some(end) => self.0.split_at_checked(end)?,
      None => (self.0, <&[u8]>::default()),
    };
    self.0 = rest;
    Some(line)
  }
}

fn read_moments(bytes: &[u8]) -> Result<Vec<Moment>, Never> {
  let mut moments: Vec<Moment> = Vec::new();
  let mut start = 0_u64;

  for record in Lines(bytes) {
    let line = match record.strip_suffix(b"\n") {
      Some(terminated) => terminated,
      None => record,
    };
    let text = match line.strip_suffix(b"\r") {
      Some(windows_line) => windows_line,
      None => line,
    };
    let Ok(length) = fitted::<_, u64>(text.len());

    match length.cmp(&MAX_RECORD_BYTES) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Greater => continue,
    }

    let said = match std::str::from_utf8(text) {
      Ok(said) => said,
      Err(_not_text) => continue,
    };
    let Ok(moment) = of(said);
    let sample = match moment {
      Some(reading) => reading,
      None => continue,
    };

    let Ok(previous) = clock(moments.last());
    let Ok(current) = clock(Some(&sample));

    match previous.zip(current) {
      Some((before, after)) if before == after => {}
      Some(_) | None => {
        let Ok(()) = order_run(&mut moments, start);
        let Ok(boundary) = fitted(moments.len());
        start = boundary;
      }
    }

    moments.push(sample);
  }

  let Ok(()) = order_run(&mut moments, start);
  Ok(moments)
}

fn clock(moment: Option<&Moment>) -> Result<Option<&str>, Never> {
  Ok(moment.and_then(|sample| sample.power.monotonic_ns.and(sample.power.boot.as_deref())))
}

fn order_run(moments: &mut [Moment], start: u64) -> Result<(), Never> {
  let Ok(offset) = index(start);

  if let Some(run) = moments.get_mut(offset..) {
    run.sort_by_key(|sample| sample.power.monotonic_ns);
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;

  #[test]
  fn a_missing_clock_delimits_runs_even_without_a_trailing_newline() {
    let records = br#"{"at":4,"power":{"boot":"a","monotonic_ns":500}}
{"at":3,"power":{"boot":"a"}}
{"at":2,"power":{"boot":"a","monotonic_ns":200}}
{"at":1,"power":{"boot":"a","monotonic_ns":100}}"#;
    let Ok(logged) = read_moments(records);
    let timestamps: Vec<_> = logged.into_iter().map(|moment| moment.at).collect();
    assert_eq!(timestamps, [4, 3, 1, 2]);
  }

  #[test]
  fn reading_recovers_at_the_next_line_after_oversized_or_unknown_records() -> io::Result<()> {
    let mut lines = br#"{"at":1}"#.to_vec();
    lines.resize(1_048_576, b' ');
    lines.extend_from_slice(b"\r\n");

    let mut oversized = br#"{"at":2}"#.to_vec();
    oversized.resize(1_048_580, b' ');
    lines.extend(oversized);
    lines.extend_from_slice(b"\n{\"at\":3,\"unrecognized\":0}\n{\"at\":4}\r\n");

    let Ok(logged) = read_moments(lines.as_slice());
    let timestamps: Vec<_> = logged.into_iter().map(|moment| moment.at).collect();

    assert_eq!(timestamps, [1, 4]);

    Ok(())
  }

  #[test]
  fn sleep_is_read_from_the_tail_in_capture_order() -> io::Result<()> {
    let mut log = vec![b'x'; 300_000];
    log.extend_from_slice(br#"
{"at":3700,"up":3700,"slept":3598,"energy":11,"power":{"sample":"after_sleep","supply":"battery","boot":"a","monotonic_ns":102}}
{"at":100,"up":100,"slept":0,"energy":12,"power":{"sample":"before_sleep","supply":"battery","boot":"a","monotonic_ns":100}}
{"at":3800,"up":3800}
"#);
    let sleep = sleep_in_tail(&mut io::Cursor::new(log))?;
    assert_eq!(
      sleep.map(|s| s.asleep),
      Some(console_core_resource_usage::Seconds(3598.0))
    );
    Ok(())
  }

  #[test]
  fn an_unreadable_log_returns_an_error() {
    assert_eq!(
      LocalFiles::run(read_log(Path::new("."))).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::IsADirectory)
    );
  }

  #[test]
  fn an_edge_written_ahead_of_an_earlier_sample_is_read_in_capture_order() {
    let records = br#"{"at":2,"power":{"boot":"a","sample":"before_sleep","monotonic_ns":200}}
{"at":1,"power":{"boot":"a","monotonic_ns":100}}
{"at":3,"power":{"boot":"b","monotonic_ns":50}}
"#;
    let Ok(logged) = read_moments(records);
    let timestamps: Vec<_> = logged.into_iter().map(|moment| moment.at).collect();

    assert_eq!(timestamps, [1, 2, 3]);
  }
}
