//! The pattern, kept apart from the account's password.
//!
//! The dots used to spell the account's password, and PAM checked them. That
//! made the pattern something a person had to know before they had ever drawn
//! one, and it left a machine whose password had been forgotten one fallen
//! desktop away from a greeter nobody could get past. So the pattern is its own
//! secret, chosen on the device, and a person who never chose one is never
//! asked for one.
//!
//! It is kept as a crypt(3) hash in yescrypt, the function and the format
//! `/etc/shadow` keeps, from the libxcrypt PAM already loads -- nothing about
//! it is invented here. The file is in the person's own configuration, because
//! choosing it is theirs; it is read by root, so a link there is refused rather
//! than followed.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::Duration;
use console_operating_system_waiting::clock::Instant;
use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};
use std::fs::Permissions;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{
  Effect, Reader, Ungone, Unwritten, Writer, gone, read_prefix,
  whole_with_folders_and_permissions,
};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_device_locations::Base;
use console_device_lock_configuration::{PatternState, Preferences};

use crate::foreign;
use crate::protocol::ToGreeter;

pub const FILE_NAME: &str = "login-pattern";

pub const NOT_THE_PATTERN: &str = "Incorrect pattern";

const YESCRYPT: &CStr = c"$y$";

const THEIRS_ALONE: u32 = 0o600;
const MAX_HASH_FILE: u32 = 384;
const ATTEMPTS_BEFORE_DELAY: u8 = 5;
const RETRY_DELAY: Duration = Duration::from_secs(30);

#[link(name = "crypt")]
unsafe extern "C" {
  fn crypt_rn(
    phrase: *const c_char,
    setting: *const c_char,
    data: *mut c_void,
    size: c_int,
  ) -> *mut c_char;

  fn crypt_gensalt_rn(
    prefix: *const c_char,
    count: c_ulong,
    random: *const c_char,
    bytes: c_int,
    output: *mut c_char,
    size: c_int,
  ) -> *mut c_char;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredPattern {
  Absent,
  Hash(Hash),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hash(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matched {
  Yes,
  No,
}

#[derive(Clone, Copy)]
pub struct PatternAttempts(PatternAttemptState);

#[derive(Clone, Copy)]
enum PatternAttemptState {
  Ready { failures: u8 },
  CoolingDown { retry_at: Instant },
  ClockLimit,
}

impl Default for PatternAttempts {
  fn default() -> Self {
    Self(PatternAttemptState::Ready { failures: 0 })
  }
}

#[derive(console_core_words::Words)]
enum PatternRefusal {
  #[words(message = "wait 30 seconds after too many pattern attempts")]
  CoolingDown,
  #[words(message = "the pattern retry time could not be set")]
  ClockLimit,
}

impl PatternAttempts {
  pub fn check(&mut self, letters: &str, hash: &Hash, now: Instant) -> Result<ToGreeter, Never> {
    let failures = match self.0.permitted_at(now) {
      Ok(failures) => failures,
      Err(reason) => {
        let Ok(message) = reason.message();

        return Ok(ToGreeter::Failed(message.to_owned()));
      }
    };
    let Ok(matched) = matches(letters, hash);

    match matched {
      Matched::Yes => {
        *self = Self::default();
        Ok(ToGreeter::Welcome)
      }
      Matched::No => {
        let Ok(next) = PatternAttemptState::failed(failures, now);
        self.0 = next;
        Ok(ToGreeter::Failed(NOT_THE_PATTERN.to_owned()))
      }
    }
  }
}

impl PatternAttemptState {
  fn permitted_at(self, now: Instant) -> Result<u8, PatternRefusal> {
    match self {
      Self::Ready { failures } => Ok(failures),
      Self::CoolingDown { retry_at } => match now.cmp(&retry_at) {
        std::cmp::Ordering::Less => Err(PatternRefusal::CoolingDown),
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ok(0),
      },
      Self::ClockLimit => Err(PatternRefusal::ClockLimit),
    }
  }

  fn failed(failures: u8, now: Instant) -> Result<Self, Never> {
    let attempted = failures.within_limits_add(1);

    Ok(match attempted.cmp(&ATTEMPTS_BEFORE_DELAY) {
      std::cmp::Ordering::Less => Self::Ready {
        failures: attempted,
      },
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
        match now.checked_add(RETRY_DELAY) {
          Some(retry_at) => Self::CoolingDown { retry_at },
          None => Self::ClockLimit,
        }
      }
    })
  }
}

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum PatternStoreError {
    Reading(path: PathBuf, why: io::Error) => ("cannot read {}: {why}", path.display()),
    NotAFile(path: PathBuf) => ("{} is not a plain file", path.display()),
    InvalidHash(path: PathBuf) =>
      ("{} does not contain a valid pattern hash", path.display()),
    Hashing => "libcrypt would not hash the pattern",
    Writing(why: Unwritten) => "{why}",
    Closing(path: PathBuf, why: io::Error) =>
      ("cannot keep {} to its owner: {why}", path.display()),
    Removing(path: PathBuf, why: io::Error) => ("cannot remove {}: {why}", path.display()),
  }
}

impl std::error::Error for PatternStoreError {}

pub fn at(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = Base::Configuration.application_under(home);

  Ok(ours.join(FILE_NAME))
}

#[must_use = "this effect does nothing until it is run"]
pub fn session_pattern<Dependency: Preferences>()
-> impl Effect<Result<StoredPattern, PatternStoreError>, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(home) = console_device_locations::home().run(services.places());

    Ok(match home {
      Some(directory) => stored(&directory).run(services.files()),
      None => Ok(StoredPattern::Absent),
    })
  }
}

#[must_use = "read the session pattern when the effect runs"]
pub fn session_state<Dependency: Preferences>() -> impl Effect<PatternState, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(pattern) = session_pattern().run(services);
    state(&pattern)
  }
}

pub fn state(pattern: &Result<StoredPattern, PatternStoreError>) -> Result<PatternState, Never> {
  Ok(match pattern {
    Ok(StoredPattern::Hash(_)) => PatternState::Present,
    Ok(StoredPattern::Absent) => PatternState::Absent,
    Err(_) => PatternState::Invalid,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn stored<Dependency: Reader>(
  home: &Path,
) -> impl Effect<StoredPattern, PatternStoreError, Dependency> {
  move |files: &mut Dependency| read(home, files)
}

fn read(home: &Path, files: &mut impl Reader) -> Result<StoredPattern, PatternStoreError> {
  let Ok(path) = at(home);

  use console_operating_system::files::transactions::PathFailure;

  let bytes = match read_prefix(&path, MAX_HASH_FILE.within_limits_add(1)).run(files) {
    Ok(bytes) => bytes,
    Err(why) => match PathFailure::from(&why) {
      PathFailure::Missing => return Ok(StoredPattern::Absent),
      PathFailure::NotAFile | PathFailure::SymlinkLoop => {
        return Err(PatternStoreError::NotAFile(path));
      }
      PathFailure::Other => return Err(PatternStoreError::Reading(path, why)),
    },
  };
  read_path(path, &bytes)
}

fn read_path(
  path: PathBuf,
  bytes: &std::vec::Vec<u8>,
) -> Result<StoredPattern, PatternStoreError> {
  let Ok(length) = fitted::<_, u32>(bytes.len());
  let hash = match std::str::from_utf8(bytes) {
    Ok(text) => text.trim(),
    Err(_invalid_utf8) => return Err(PatternStoreError::InvalidHash(path)),
  };

  match length {
    0..=MAX_HASH_FILE => {}
    _ => return Err(PatternStoreError::InvalidHash(path)),
  }

  validate_hash(hash).map_err(|InvalidHash| PatternStoreError::InvalidHash(path))?;

  Ok(StoredPattern::Hash(Hash(hash.to_owned())))
}

struct InvalidHash;

fn validate_hash(hash: &str) -> Result<(), InvalidHash> {
  let mut fields = hash.split('$');
  let (parameters, salt, digest) = match (
    fields.next(),
    fields.next(),
    fields.next(),
    fields.next(),
    fields.next(),
    fields.next(),
  ) {
    (Some(""), Some("y"), Some(parameters), Some(salt), Some(digest), None) => {
      (parameters, salt, digest)
    }
    (_, _, _, _, _, _) => return Err(InvalidHash),
  };

  validate_fields([parameters, salt, digest])
}

fn validate_fields([parameters, salt, digest]: [&str; 3]) -> Result<(), InvalidHash> {
  let valid = match (parameters.len(), salt.len(), digest.len()) {
    (1.., 1.., 43) => [parameters, salt, digest].into_iter().all(|field| {
      field
        .bytes()
        .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'/'))
    }),
    _ => false,
  };

  match HashSyntax::from(valid) {
    HashSyntax::Valid => Ok(()),
    HashSyntax::Invalid => Err(InvalidHash),
  }
}

enum HashSyntax {
  Valid,
  Invalid,
}

impl From<bool> for HashSyntax {
  fn from(valid: bool) -> Self {
    match valid {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn store<'pattern, Dependency: Writer>(
  home: &'pattern Path,
  hash: &'pattern Hash,
) -> impl Effect<(), PatternStoreError, Dependency> {
  move |files: &mut Dependency| {
    let Ok(path) = at(home);

    let line = format!("{}\n", hash.0);

    whole_with_folders_and_permissions(
      &path,
      line.as_bytes(),
      Permissions::from_mode(THEIRS_ALONE),
    )
    .run(files)
    .map_err(PatternStoreError::Writing)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn remove<Dependency: Writer>(home: &Path) -> impl Effect<(), PatternStoreError, Dependency> {
  move |files: &mut Dependency| {
    let Ok(path) = at(home);

    gone(&path)
      .run(files)
      .map_err(|Ungone(path_2, why)| PatternStoreError::Removing(path_2, why))
  }
}

pub fn matches(letters: &str, hash: &Hash) -> Result<Matched, Never> {
  let setting = match CString::new(hash.0.as_str()) {
    Ok(setting) => setting,
    Err(_holds_a_nul) => return Ok(Matched::No),
  };
  let again = match crypted(letters, &setting) {
    Ok(again) => again,
    Err(_hash_rejected) => return Ok(Matched::No),
  };
  let (ours, theirs) = (again.as_bytes(), hash.0.as_bytes());
  matches_with_theirs(ours, theirs)
}

fn matches_with_theirs(ours: &[u8], theirs: &[u8]) -> Result<Matched, Never> {
  let apart = ours
    .iter()
    .zip(theirs)
    .fold(0_u8, |apart, (one, other)| apart | (one ^ other));

  Ok(match (ours.len() == theirs.len(), apart) {
    (true, 0) => Matched::Yes,
    (true | false, _) => Matched::No,
  })
}

pub fn hashed(letters: &str) -> Result<Hash, PatternStoreError> {
  let mut setting = [0_u8; 192];
  let Ok(size) = fitted::<_, c_int>(setting.len());

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "libxcrypt generates a yescrypt salt using system entropy through its C ABI"
    )
  )]
  // SAFETY: the output is this frame's buffer and the size handed in is its
  // own; a null `random` asks libcrypt to gather the salt itself.
  let made = unsafe {
    crypt_gensalt_rn(
      YESCRYPT.as_ptr(),
      0,
      std::ptr::null(),
      0,
      setting.as_mut_ptr().cast::<c_char>(),
      size,
    )
  };

  let salt = foreign::text_at(&setting, made).map_err(|_invalid| PatternStoreError::Hashing)?;
  crypted(letters, salt).map(Hash)
}

fn crypted(letters: &str, setting: &CStr) -> Result<String, PatternStoreError> {
  let phrase = CString::new(letters).map_err(|_holds_a_nul| PatternStoreError::Hashing)?;
  let mut data = vec![0_u8; 32_768];
  let Ok(size) = fitted::<_, c_int>(data.len());

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the stored crypt(3) format is implemented by libxcrypt, which takes borrowed C strings and caller-owned storage"
    )
  )]
  // SAFETY: both strings are NUL-ended and live for the call, and the data
  // area is this frame's, as large as `struct crypt_data`, with its size.
  let made = unsafe {
    crypt_rn(
      phrase.as_ptr(),
      setting.as_ptr(),
      data.as_mut_ptr().cast::<c_void>(),
      size,
    )
  };

  let encoded = foreign::text_at(&data, made).map_err(|_invalid| PatternStoreError::Hashing)?;
  let hash = encoded
    .to_str()
    .map_err(|_invalid_text| PatternStoreError::Hashing)?;

  Ok(hash.to_owned())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;
  use std::error::Error;

  #[test]
  fn the_pattern_that_was_kept_is_the_one_that_opens() -> Result<(), Box<dyn Error>> {
    let kept = hashed("gbn")?;

    assert!(kept.0.starts_with("$y$"));
    assert_eq!(matches("gbn", &kept), Ok(Matched::Yes));

    Ok(())
  }

  #[test]
  fn another_pattern_does_not_open() -> Result<(), Box<dyn Error>> {
    let kept = hashed("gbn")?;

    assert_eq!(matches("gb", &kept), Ok(Matched::No));
    assert_eq!(matches("gbnm", &kept), Ok(Matched::No));

    Ok(())
  }

  #[test]
  fn a_hash_libcrypt_cannot_read_opens_nothing() {
    assert_eq!(
      matches("gbn", &Hash("not a hash".to_string())),
      Ok(Matched::No)
    );
  }

  #[test]
  fn two_keepings_of_one_pattern_are_salted_apart() -> Result<(), Box<dyn Error>> {
    let first = hashed("gbn")?;
    let second = hashed("gbn")?;

    assert_ne!(first, second);

    Ok(())
  }

  #[test]
  fn a_home_with_no_pattern_in_it_asks_for_none() -> Result<(), Box<dyn Error>> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("login-stored-nobody"),
    )?;

    let result = LocalFiles::run(stored(&home));
    assert_eq!(state(&result), Ok(PatternState::Absent));
    assert!(matches!(result, Ok(StoredPattern::Absent)));

    Ok(())
  }

  #[test]
  fn an_empty_pattern_file_is_a_storage_error() -> Result<(), Box<dyn Error>> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("login-stored-empty"),
    )?;
    LocalFiles::run(store(&home, &Hash(String::new())))?;

    let result = LocalFiles::run(stored(&home));
    assert_eq!(state(&result), Ok(PatternState::Invalid));
    assert!(matches!(result, Err(PatternStoreError::InvalidHash(_))));
    Ok(())
  }

  #[test]
  fn a_pattern_is_refused_during_the_cooldown_even_when_it_matches() -> Result<(), Box<dyn Error>>
  {
    let hash = hashed("abcd")?;
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let mut attempts = PatternAttempts::default();

    for _ in 0..ATTEMPTS_BEFORE_DELAY {
      assert!(matches!(
        attempts.check("abce", &hash, now),
        Ok(ToGreeter::Failed(_))
      ));
    }

    assert!(matches!(
      attempts.check("abcd", &hash, now),
      Ok(ToGreeter::Failed(_))
    ));
    let retry_at = now
      .checked_add(RETRY_DELAY)
      .ok_or("test retry time overflowed")?;
    assert_eq!(
      attempts.check("abcd", &hash, retry_at),
      Ok(ToGreeter::Welcome)
    );
    Ok(())
  }

  #[test]
  fn a_kept_pattern_is_read_back_and_forgotten() -> Result<(), Box<dyn Error>> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("login-stored-round"),
    )?;
    let kept_one = hashed("gbn")?;

    LocalFiles::run(store(&home, &kept_one))?;

    let result = LocalFiles::run(stored(&home));
    assert_eq!(state(&result), Ok(PatternState::Present));
    assert!(matches!(result, Ok(StoredPattern::Hash(read)) if read == kept_one));

    LocalFiles::run(remove(&home))?;

    assert!(matches!(
      LocalFiles::run(stored(&home)),
      Ok(StoredPattern::Absent)
    ));

    Ok(())
  }

  #[test]
  fn a_link_where_the_pattern_goes_is_not_followed() -> Result<(), Box<dyn Error>> {
    use console_operating_system_atomic_writes::filesystem::{create_private_folders, symbolic_link};

    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("login-stored-linked"),
    )?;
    let Ok(path) = at(&home);
    let folder = path.parent().ok_or("the pattern's path has no folder")?;
    LocalFiles::run(create_private_folders(folder))?;
    LocalFiles::run(symbolic_link("/etc/hostname", &path))?;

    assert!(matches!(
      LocalFiles::run(stored(&home)),
      Err(PatternStoreError::NotAFile(_))
    ));

    Ok(())
  }
}
