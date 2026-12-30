//! Exercise the file sink through the portable effect facade.

use console_core_effect::{
  filesystem::{File, FileAppending, Opened, Version},
  platform_error::{PlatformError, SystemError},
  platform_logger::{FileFailure, FileLogger, FileOutcome, Record, Severity},
  portable::Effect,
};
use console_core_state_machine::identity::Grant;

const INITIAL: Opened = Opened {
  grant: Grant(10),
  version: Version {
    file: File {
      namespace: 1,
      identity: [2; 16],
    },
    revision: [0; 32],
  },
};
const SECOND: Version = Version {
  revision: [1; 32],
  ..INITIAL.version
};
const THIRD: Version = Version {
  revision: [2; 32],
  ..INITIAL.version
};

#[derive(Default)]
struct Files {
  next: Option<Version>,
  attempts: Vec<(Opened, Vec<u8>)>,
}

impl FileAppending for Files {
  type Error = SystemError;

  fn append(&mut self, document: Opened, contents: &[u8]) -> Result<Version, Self::Error> {
    self.attempts.push((document, contents.to_vec()));

    self.next.take().ok_or(SystemError::PermissionDenied)
  }
}

const READY: Record<'static> = Record {
  severity: Severity::Info,
  module: "worker",
  message: format_args!("ready"),
};

#[test]
fn one_append_per_line_retains_the_grant_and_advances_the_revision() {
  let Ok(mut logger) = FileLogger::<64>::new(INITIAL, Severity::Info);
  let mut files = Files::default();

  {
    let _pending = logger.record::<Files>(READY);
  }

  assert!(files.attempts.is_empty());

  files.next = Some(SECOND);
  assert_eq!(
    logger.record(READY).run(&mut files),
    Ok(FileOutcome::Appended(SECOND))
  );
  files.next = Some(THIRD);
  let answer = logger
    .record(Record {
      severity: Severity::Warning,
      module: "worker",
      message: format_args!("item {}\nnext\r\0", 3),
    })
    .run(&mut files);
  assert_eq!(answer, Ok(FileOutcome::Appended(THIRD)));
  assert_eq!(logger.version(), Ok(THIRD));
  assert_eq!(
    files.attempts,
    [
      (INITIAL, b"info worker: ready\n".to_vec()),
      (
        Opened {
          version: SECOND,
          ..INITIAL
        },
        b"warning worker: item 3\\nnext\\r\\0\n".to_vec()
      ),
    ]
  );
}

#[test]
fn filtering_and_capacity_checks_happen_before_io() {
  let Ok(mut exact) = FileLogger::<19>::new(INITIAL, Severity::Info);
  let Ok(mut short) = FileLogger::<18>::new(INITIAL, Severity::Info);
  let Ok(mut empty) = FileLogger::<0>::new(INITIAL, Severity::Error);
  let mut files = Files::default();
  assert_eq!(
    empty.record(READY).run(&mut files),
    Ok(FileOutcome::Filtered)
  );
  assert_eq!(
    short.record(READY).run(&mut files),
    Err(FileFailure::RecordTooLong)
  );
  assert_eq!(short.version(), Ok(INITIAL.version));
  assert!(files.attempts.is_empty());
  files.next = Some(SECOND);
  assert_eq!(
    exact.record(READY).run(&mut files),
    Ok(FileOutcome::Appended(SECOND))
  );
}

#[test]
fn formatter_failure_discards_the_partial_record() {
  struct Broken;

  impl core::fmt::Display for Broken {
    fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
      out.write_str("partial")?;
      Err(core::fmt::Error)
    }
  }

  let Ok(mut logger) = FileLogger::<64>::new(INITIAL, Severity::Info);
  let mut files = Files::default();
  let result = logger
    .record(Record {
      message: format_args!("{Broken}"),
      ..READY
    })
    .run(&mut files);
  assert_eq!(result, Err(FileFailure::Formatting));
  assert!(files.attempts.is_empty());
  assert_eq!(logger.version(), Ok(INITIAL.version));
}

#[test]
fn a_refusal_or_invalid_receipt_never_changes_the_cursor_or_retries() {
  let Ok(mut logger) = FileLogger::<32>::new(INITIAL, Severity::Trace);
  let mut files = Files::default();
  assert!(matches!(
    logger.record(READY).run(&mut files),
    Err(FileFailure::Append(PlatformError::SystemError {
      source: SystemError::PermissionDenied,
      ..
    }))
  ));
  files.next = Some(INITIAL.version);
  assert_eq!(
    logger.record(READY).run(&mut files),
    Err(FileFailure::UnchangedVersion)
  );
  files.next = Some(Version {
    file: File {
      namespace: 2,
      ..INITIAL.version.file
    },
    ..SECOND
  });
  assert_eq!(
    logger.record(READY).run(&mut files),
    Err(FileFailure::WrongFile)
  );
  assert_eq!(logger.version(), Ok(INITIAL.version));
  assert_eq!(files.attempts.len(), 3);
  assert!(
    files
      .attempts
      .iter()
      .all(|(document, _)| *document == INITIAL)
  );
}
