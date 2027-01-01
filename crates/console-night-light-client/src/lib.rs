//! Read and update the Night Light preference.

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, Reader, Stored, Unwritten, Writer};
use console_core_never::Never;
use console_device_locations::Locations;
use console_core_schema::{Choices, WithDefault};
use console_core_words::Words;
use std::path::{Path, PathBuf};

pub const NAMED: &str = "warm";

mod schedule;
pub use schedule::{Field, InvalidSchedule, SCHEDULE, Schedule, ScheduleSchema, clock};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
#[schema(written)]
pub enum NightShift {
  #[words(written = "clock\n")]
  Scheduled,
  #[words(written = "always\n")]
  On,
  #[words(written = "ordinary\n")]
  Off,
}

pub const NIGHT_LIGHT: WithDefault<Choices<NightShift>> = WithDefault {
  schema: NightShift::SCHEMA,
  fallback: NightShift::Scheduled,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switched {
  On,
  Off,
}

impl NightShift {
  pub fn read(held: &str) -> Result<Self, Never> {
    Ok(match NIGHT_LIGHT.schema.decode_trimmed(held) {
      Ok(shift) => shift,
      Err(_unknown) => NIGHT_LIGHT.fallback,
    })
  }

  pub fn other(self) -> Result<Self, Never> {
    Ok(match self {
      NightShift::Scheduled | NightShift::On => NightShift::Off,
      NightShift::Off => NightShift::Scheduled,
    })
  }

  pub fn switched(self) -> Result<Switched, Never> {
    Ok(match self {
      NightShift::Scheduled | NightShift::On => Switched::On,
      NightShift::Off => Switched::Off,
    })
  }
}

pub fn at(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_device_locations::Base::Configuration.application_under(home);

  Ok(ours.join(NAMED))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
  Loaded(NightShift),
  Invalid(String),
}

#[must_use = "this effect does nothing until it is run"]
pub fn load<Files: Reader>(home: &Path) -> impl Effect<Standing, Never, Files> {
  move |files: &mut Files| {
    let Ok(at) = at(home);
    let Ok(held) = console_operating_system_atomic_writes::read(&at).run(files);

    Ok(match held {
      Stored::Text(said) => {
        let Ok(warmth) = NightShift::read(&said);

        Standing::Loaded(warmth)
      }
      Stored::Absent => Standing::Loaded(NIGHT_LIGHT.fallback),
      Stored::Failed(fault) => Standing::Invalid(fault),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn load_for_user<Places: Locations, Files: Reader>()
-> impl Effect<Option<(PathBuf, Standing)>, Never, (Places, Files)> {
  |(places, files): &mut (Places, Files)| {
    let Ok(configured) = console_device_locations::home().run(places);

    match configured {
      Some(home) => {
        let Ok(standing) = load(&home).run(files);

        Ok(Some((home, standing)))
      }
      None => Ok(None),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn save<Files: FileSystem + Writer>(
  home: &Path,
  warmth: NightShift,
) -> impl Effect<(), Unwritten, Files> {
  move |files: &mut Files| {
    let Ok(path) = at(home);
    let folder = match path.parent() {
      Some(folder) => folder,
      None => return Ok(()),
    };

    filesystem::create_folders(folder)
      .run(files)
      .map_err(|fault| Unwritten::Making(folder.to_path_buf(), fault))?;
    let Ok(written) = warmth.written();

    console_operating_system_atomic_writes::whole(&path, written.as_bytes()).run(files)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn loading_uses_the_supplied_reader_for_the_night_light_preference() {
    struct Preference(Result<&'static [u8], std::io::ErrorKind>);

    impl Reader for Preference {
      fn bytes_up_to(&mut self, path: &Path, _limit: u64) -> std::io::Result<Vec<u8>> {
        assert_eq!(path, Path::new("/fake-home/.config/console/warm"));

        self.0.map(<[u8]>::to_vec).map_err(std::io::Error::from)
      }
    }

    let home = Path::new("/fake-home");
    let denied = std::io::ErrorKind::PermissionDenied;

    assert_eq!(
      load(home).run(&mut Preference(Ok(b"always\n"))),
      Ok(Standing::Loaded(NightShift::On))
    );
    assert_eq!(
      load(home).run(&mut Preference(Err(std::io::ErrorKind::NotFound))),
      Ok(Standing::Loaded(NightShift::Scheduled))
    );
    assert_eq!(
      load(home).run(&mut Preference(Err(denied))),
      Ok(Standing::Invalid(std::io::Error::from(denied).to_string()))
    );
  }

  #[test]
  fn a_device_that_was_never_asked_follows_the_clock() {
    let Ok(unasked) = NightShift::read("");

    assert_eq!(unasked, NightShift::Scheduled);
    assert_eq!(NightShift::read("what?\n"), Ok(NightShift::Scheduled));
    assert_eq!(unasked.switched(), Ok(Switched::On));
  }

  #[test]
  fn only_the_refusal_is_remembered() {
    assert_eq!(NightShift::read("ordinary\n"), Ok(NightShift::Off));
    assert_eq!(NightShift::Off.switched(), Ok(Switched::Off));
  }

  #[test]
  fn what_was_written_is_what_is_read_back() {
    for &way in NightShift::VARIANTS {
      assert_eq!(
        console_core_schema::laws::round_trip(&NIGHT_LIGHT, &way),
        Ok(())
      );
      let Ok(written) = way.written();

      assert_eq!(NightShift::read(written), Ok(way));
      assert_eq!(NightShift::read(written.trim()), Ok(way));
    }
  }

  #[test]
  fn the_switch_has_two_sides_and_they_are_each_other() {
    assert_eq!(NightShift::Scheduled.other(), Ok(NightShift::Off));
    assert_eq!(NightShift::Off.other(), Ok(NightShift::Scheduled));
  }

  #[test]
  fn the_answer_is_kept_under_the_home_it_belongs_to() {
    let Ok(at) = at(Path::new("/home/someone"));

    assert_eq!(at, PathBuf::from("/home/someone/.config/console/warm"));
  }

  #[test]
  fn a_home_with_nothing_written_in_it_follows_the_clock() -> Result<(), Failure> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("warm-never-asked"),
    )?;

    let Ok(standing) = LocalFiles::run(load(&home));

    assert_eq!(standing, Standing::Loaded(NightShift::Scheduled));

    Ok(())
  }

  #[test]
  fn an_answer_that_will_not_be_read_is_not_an_answer() -> Result<(), Failure> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("warm-unreadable"),
    )?;
    let Ok(at) = at(&home);

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(&at))?;

    let Ok(standing) = LocalFiles::run(load(&home));

    assert!(
      matches!(standing, Standing::Invalid(_)),
      "a setting that would not be read came back as {standing:?}"
    );

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &home,
    ))?;

    Ok(())
  }

  #[test]
  fn a_refusal_that_was_written_down_is_read_back() -> Result<(), Failure> {
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("warm-ordinary"),
    )?;

    LocalFiles::run(save(&home, NightShift::Off))?;

    let Ok(standing) = LocalFiles::run(load(&home));

    assert_eq!(standing, Standing::Loaded(NightShift::Off));

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &home,
    ))?;

    Ok(())
  }
}
