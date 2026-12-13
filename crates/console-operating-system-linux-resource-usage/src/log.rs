//! Read the Linux log with a fixed limit per record.

use std::io;
use std::path::Path;

use console_core_atomic_writes::{
  Effect,
  filesystem::{self, FileSystem},
};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_resource_usage::{MAX_RECORD_BYTES, Moment, of};

#[must_use]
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

fn read_moments(bytes: &[u8]) -> Result<Vec<Moment>, Never> {
  let mut moments = Vec::new();

  for record in bytes.split_inclusive(|byte| *byte == b'\n') {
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
    moments.extend(moment);
  }

  for boot in moments.chunk_by_mut(|before, after| {
    before.power.boot.is_some()
      && before.power.boot == after.power.boot
      && before.power.monotonic_ns.is_some()
      && after.power.monotonic_ns.is_some()
  }) {
    boot.sort_by_key(|moment| moment.power.monotonic_ns);
  }

  Ok(moments)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_atomic_writes::LocalFiles;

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
