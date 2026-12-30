use console_core_effect::{
  filesystem::{self, File, FileNaming, Opened, Version},
  platform_error::{ArgumentError, Classify, PlatformError, SystemError},
  portable::{Effect, Never},
};
use console_core_state_machine::identity::Grant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
  StaleRevision,
  GrantRevoked,
}

impl Classify for Refusal {
  fn classify(&self) -> Result<SystemError, Never> {
    Ok(match self {
      Self::StaleRevision => SystemError::Stale,
      Self::GrantRevoked => SystemError::PermissionDenied,
    })
  }
}

struct Directory {
  current: Opened,
  calls: Vec<String>,
}

impl FileNaming for Directory {
  type Error = Refusal;

  fn rename(&mut self, document: Opened, name: &str) -> Result<(), Refusal> {
    self.calls.push(name.to_owned());

    match (
      document.grant == self.current.grant,
      document.version == self.current.version,
    ) {
      (false, _) => Err(Refusal::GrantRevoked),
      (true, false) => Err(Refusal::StaleRevision),
      (true, true) => Ok(()),
    }
  }
}

const OPENED: Opened = Opened {
  grant: Grant(7),
  version: Version {
    file: File {
      namespace: 4,
      identity: [2; 16],
    },
    revision: [9; 32],
  },
};

#[test]
fn refusal_before_dispatch_and_refusal_by_the_provider_are_distinct() {
  let mut files = Directory {
    current: OPENED,
    calls: Vec::new(),
  };
  assert_eq!(
    filesystem::rename(OPENED, "../other").run(&mut files),
    Err(PlatformError::BadArgument {
      module: "FileSystem",
      method: "rename",
      reason: ArgumentError::InvalidComponent,
    })
  );
  assert!(files.calls.is_empty());

  let pending = filesystem::rename(OPENED, "first");
  files.current.grant = Grant(8);
  assert_eq!(
    pending.run(&mut files),
    Err(PlatformError::SystemError {
      module: "FileSystem",
      method: "rename",
      kind: SystemError::PermissionDenied,
      source: Refusal::GrantRevoked,
    })
  );
  files.current = OPENED;
  files.current.version.revision = [10; 32];
  assert_eq!(
    filesystem::rename(OPENED, "second").run(&mut files),
    Err(PlatformError::SystemError {
      module: "FileSystem",
      method: "rename",
      kind: SystemError::Stale,
      source: Refusal::StaleRevision,
    })
  );
  assert_eq!(files.calls, ["first", "second"]);
}

#[cfg(feature = "host")]
mod native {
  use super::*;
  use filesystem::{LinkResolution, NonblockingFiles, ReadError};
  use std::{io, path::Path};

  struct Refusing(io::ErrorKind);

  impl NonblockingFiles for Refusing {
    fn open_nonblocking_read(
      &mut self,
      _: &Path,
      _: LinkResolution,
    ) -> io::Result<std::fs::File> {
      Err(io::Error::new(self.0, "private provider message"))
    }
  }

  #[test]
  fn native_failures_retain_the_cause_and_display_only_the_category() -> Result<(), &'static str>
  {
    for (native, expected) in [
      (
        io::ErrorKind::PermissionDenied,
        SystemError::PermissionDenied,
      ),
      (io::ErrorKind::NotFound, SystemError::NotFound),
      (io::ErrorKind::ResourceBusy, SystemError::Busy),
      (io::ErrorKind::Interrupted, SystemError::Interrupted),
      (io::ErrorKind::WouldBlock, SystemError::WouldBlock),
      (io::ErrorKind::StorageFull, SystemError::StorageFull),
    ] {
      let open = filesystem::open_nonblocking_read(
        Path::new("private-file"),
        LinkResolution::RefuseFinalLink,
      );
      let error = match open.run(&mut Refusing(native)) {
        Err(rejected) => rejected,
        Ok(_) => return Err("unexpected success"),
      };
      assert_eq!(
        error.to_string(),
        format!("FileSystem.open_nonblocking_read: {expected}")
      );

      match error {
        PlatformError::BadArgument { .. } => return Err("the request reached the provider"),
        PlatformError::SystemError { kind, source, .. } => {
          assert_eq!(kind, expected);
          assert_eq!(source.kind(), native);
          assert_eq!(source.to_string(), "private provider message");
        }
      }
    }

    Ok(())
  }

  #[test]
  fn bounded_reads_preserve_size_and_encoding_failures() {
    assert!(matches!(
      filesystem::read_bytes(2).run(&mut b"abc".as_slice()),
      Err(PlatformError::SystemError {
        kind: SystemError::TooLong,
        source: ReadError::TooLong { limit: 2 },
        ..
      })
    ));
    assert!(
      matches!(filesystem::read_text(2).run(&mut b"a\xff".as_slice()),
      Err(PlatformError::SystemError { kind: SystemError::InvalidEncoding, source: ReadError::NotUtf8(fault), .. })
        if fault.utf8_error().valid_up_to() == 1)
    );
    assert!(
      matches!(filesystem::read_text(2).run(&mut b"ok".as_slice()), Ok(text) if text == "ok")
    );
  }
}
