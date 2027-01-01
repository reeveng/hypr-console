//! Launch arguments published by an open Console app for the session saver.
//! The process start time prevents stale files from following a reused PID.

use console_device_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_core_iteration::reject::*;
use std::io;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{Effect, LocalFiles, Stored, Unwritten};
use console_core_never::Never;

const PROGRAMS: [(&str, &str); 12] = [
  ("books", "console-application-books"),
  ("calculator", "console-application-calculator"),
  ("console-browser-window", "console-application-browser"),
  ("console-camera", "console-application-camera"),
  ("console-clipboard", "console-application-clipboard"),
  ("console-task-manager", "console-application-task-manager"),
  ("downloads", "console-application-downloads"),
  ("files", "console-application-files"),
  ("habits", "console-application-habits"),
  ("music", "console-application-music"),
  ("notes", "console-application-notes"),
  ("viewer", "console-application-media-viewer"),
];

pub fn application(executable: &str) -> Result<Option<&'static str>, Never> {
  Ok(
    PROGRAMS
      .iter()
      .find_map(|&(id, program)| ([&id, &program].contains(&&executable)).then_some(id)),
  )
}

pub fn renamed(executable: &str) -> Result<Option<&'static str>, Never> {
  Ok(
    PROGRAMS
      .iter()
      .find_map(|&(id, program)| (executable == id).then_some(program)),
  )
}

struct ProcessFilename(String);

impl From<u32> for ProcessFilename {
  fn from(pid: u32) -> Self {
    Self(pid.to_string())
  }
}

impl AsRef<Path> for ProcessFilename {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn at(pid: u32) -> Result<Option<PathBuf>, Never> {
  let Ok(runtime) = super::LocalPlaces::run(super::runtime());
  let filename = ProcessFilename::from(pid);

  Ok(runtime.map(|root| root.join("console").join("session-apps").join(&filename)))
}

fn start(pid: u32) -> io::Result<Option<String>> {
  let path = PathBuf::from(format!("/proc/{pid}/stat"));
  let stat = LocalFiles::run(console_operating_system_atomic_writes::read_text(&path))?;

  Ok(
    stat
      .rsplit_once(')')
      .and_then(|(_, fields)| fields.split_whitespace().nth(19))
      .map(str::to_owned),
  )
}

fn process_record(pid: u32) -> Result<Option<(PathBuf, String)>, Never> {
  let Ok(record) = at(pid);

  Ok(match (record, start(pid)) {
    (Some(path), Ok(Some(started))) => Some((path, started)),
    (None, _) | (Some(_), Ok(None)) => None,
    (Some(_), Err(_unreadable_process_stat)) => None,
  })
}

pub trait Sessions {
  fn publish(&mut self, application: &str, arguments: &[&str]) -> Result<(), Unwritten>;

  fn arguments(&mut self, pid: u32, application: &str) -> Result<Option<Vec<String>>, Never>;

  fn forget(&mut self) -> Result<(), Never>;
}

pub struct LocalSessions;

impl LocalSessions {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl Sessions for LocalSessions {
  fn publish(&mut self, application: &str, arguments: &[&str]) -> Result<(), Unwritten> {
    write_launch(application, arguments)
  }

  fn arguments(&mut self, pid: u32, application: &str) -> Result<Option<Vec<String>>, Never> {
    read_launch(pid, application)
  }

  fn forget(&mut self) -> Result<(), Never> {
    clear_launch()
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn publish<SessionService: Sessions>(
  application: &str,
  arguments: &[&str],
) -> impl Effect<(), Unwritten, SessionService> {
  move |sessions: &mut SessionService| sessions.publish(application, arguments)
}

#[doc = "Publish the app's reopen arguments and require a matching record for this live process."]
#[doc = "A missing runtime directory or an ignored best-effort publication cannot prove coverage."]
#[must_use = "this effect does nothing until it is run"]
pub fn publish_verified<SessionService: Sessions>(
  application: &str,
  arguments: &[&str],
) -> impl Effect<(), io::Error, SessionService> {
  move |sessions: &mut SessionService| {
    let canonical = validated(application, arguments)?;
    publish(application, arguments)
      .run(sessions)
      .map_err(io::Error::other)?;
    confirm(sessions, canonical, arguments)
  }
}

#[doc = "Recheck a previously published record without replacing it."]
#[must_use = "this effect does nothing until it is run"]
pub fn verify<SessionService: Sessions>(
  application: &str,
  arguments: &[&str],
) -> impl Effect<(), io::Error, SessionService> {
  move |sessions: &mut SessionService| {
    let canonical = validated(application, arguments)?;
    confirm(sessions, canonical, arguments)
  }
}

fn validated(name: &str, arguments: &[&str]) -> io::Result<&'static str> {
  let Ok(canonical) = application(name);

  match ArgumentEncoding::from(arguments.iter().any(|argument| argument.contains('\0'))) {
    ArgumentEncoding::ContainsNul => Err(io::Error::from(io::ErrorKind::InvalidInput)),
    ArgumentEncoding::Encodable => {
      canonical.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
    }
  }
}

fn confirm(sessions: &mut impl Sessions, canonical: &str, expected: &[&str]) -> io::Result<()> {
  let Ok(stored) = sessions.arguments(std::process::id(), canonical);

  stored
    .is_some_and(|arguments| arguments == expected)
    .then_some(())
    .ok_or_else(|| io::Error::other("could not confirm the session record for this process"))
}

fn write_launch(application: &str, arguments: &[&str]) -> Result<(), Unwritten> {
  let Ok(canonical_application) = self::application(application);
  let canonical_name = match canonical_application {
    Some(known) => known,
    None => return Ok(()),
  };

  let Ok(launched) = launched_application();

  match launched.reject(|candidate| *candidate != canonical_name) {
    Some(name) => write_process_record(arguments, name),
    None => Ok(()),
  }
}

fn launched_application() -> Result<Option<&'static str>, Never> {
  let executable = match LocalInternalPrograms.current_executable() {
    Ok(executable) => executable,
    Err(_unavailable) => return Ok(None),
  };

  match executable.file_name().and_then(|name| name.to_str()) {
    Some(binary) => application(binary),
    None => Ok(None),
  }
}

fn write_process_record(arguments: &[&str], name: &str) -> Result<(), Unwritten> {
  let Ok(active) = process_record(std::process::id());
  let (record, started) = match active {
    Some(active_record) => active_record,
    None => return Ok(()),
  };

  match ArgumentEncoding::from(arguments.iter().any(|argument| argument.contains('\0'))) {
    ArgumentEncoding::ContainsNul => return Ok(()),
    ArgumentEncoding::Encodable => {}
  }

  let contents = std::iter::once(started.as_str())
    .chain(std::iter::once(name))
    .chain(arguments.iter().copied())
    .collect::<Vec<_>>()
    .join("\0");
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    &record,
    contents.as_bytes(),
  ))
}

enum ArgumentEncoding {
  ContainsNul,
  Encodable,
}

impl From<bool> for ArgumentEncoding {
  fn from(contains_nul: bool) -> Self {
    match contains_nul {
      true => Self::ContainsNul,
      false => Self::Encodable,
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn arguments<SessionService: Sessions>(
  pid: u32,
  application: &str,
) -> impl Effect<Option<Vec<String>>, Never, SessionService> {
  move |sessions: &mut SessionService| sessions.arguments(pid, application)
}

fn read_launch(pid: u32, application: &str) -> Result<Option<Vec<String>>, Never> {
  let Ok(active) = process_record(pid);
  let (record, started) = match active {
    Some(active_record) => active_record,
    None => return Ok(None),
  };

  let Ok(stored) = LocalFiles::run(console_operating_system_atomic_writes::read(&record));
  let held = match stored {
    Stored::Text(text) => text,
    Stored::Absent | Stored::Failed(_) => return Ok(None),
  };

  let mut said = held.split('\0');
  let actual = (said.next(), said.next());
  let expected = (Some(started.as_str()), Some(application));

  Ok((actual == expected).then(|| said.map(str::to_owned).collect()))
}

#[must_use = "this effect does nothing until it is run"]
pub fn forget<SessionService: Sessions>() -> impl Effect<(), Never, SessionService> {
  SessionService::forget
}

fn clear_launch() -> Result<(), Never> {
  let Ok(record) = at(std::process::id());

  match record {
    Some(at) => {
      let _gone = console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::remove_file(at),
      );
    }
    ::core::option::Option::None => {}
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Default)]
  struct Records {
    published: Vec<Vec<String>>,
    readback: Option<Vec<String>>,
  }

  impl Sessions for Records {
    fn publish(&mut self, application: &str, arguments: &[&str]) -> Result<(), Unwritten> {
      assert_eq!(application, "console-application-files");
      self
        .published
        .push(arguments.iter().map(|arg| (*arg).to_owned()).collect());
      Ok(())
    }

    fn arguments(&mut self, pid: u32, application: &str) -> Result<Option<Vec<String>>, Never> {
      assert_eq!(pid, std::process::id());
      assert_eq!(application, "files");
      Ok(self.readback.clone())
    }

    fn forget(&mut self) -> Result<(), Never> {
      self.readback = None;
      Ok(())
    }
  }

  #[test]
  fn verifying_a_live_record_requires_exact_arguments_and_never_republishes() -> io::Result<()> {
    let mut store = Records::default();
    let words = ["--open", "/path", ""];
    let application = "console-application-files";
    let ignored = publish_verified(application, &words).run(&mut store);
    assert!(matches!(ignored, Err(fault) if fault.kind() == io::ErrorKind::Other));
    store.readback = Some(vec!["--open".to_owned(), "/path".to_owned()]);
    let stale = verify(application, &words).run(&mut store);
    assert!(matches!(stale, Err(fault) if fault.kind() == io::ErrorKind::Other));
    store.readback = store.published.first().cloned();
    verify("files", &words).run(&mut store)?;
    assert_eq!(store.published.len(), 1);
    publish_verified(application, &words).run(&mut store)?;
    assert_eq!(store.published.len(), 2);
    Ok(())
  }

  #[test]
  fn invalid_launch_arguments_fail_before_publication() {
    let mut store = Records::default();
    let unknown = publish_verified("unknown", &[]).run(&mut store);
    assert!(matches!(unknown, Err(fault) if fault.kind() == io::ErrorKind::InvalidInput));
    let embedded_separator = publish_verified("files", &["a\0b"]).run(&mut store);
    assert!(
      matches!(embedded_separator, Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    );
    assert!(store.published.is_empty());
  }
}
