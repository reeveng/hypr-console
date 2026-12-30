//! Where a person's things are, and where the machine keeps what everyone shares.
//!
//! Three crates each wrote out the directories a `.desktop` file can be in and
//! the three lists had drifted apart. Two of them read `XDG_DATA_DIRS` and the
//! third spelled out three directories, so a machine that set the variable
//! offered a different set of applications on the settings tab than in the
//! menu -- one fault with no argument behind it, because no one had decided
//! twice, they had written the same thing twice and only fixed one.
//!
//! Where a person's home is had gone the same way, and worse: of the crates
//! that worked it out, two answered `/root` when `HOME` was unset. That is the
//! one no one would defend out loud. It does not fail, it succeeds against the
//! wrong person's dotfiles, and on a machine where the desktop belongs to
//! someone who is not root it reads settings no one wrote and writes settings
//! no one will find. So `home` is an `Option` here and absent stays absent:
//! meeting the `None` is the caller saying what it does without a home, which
//! is usually nothing, and nothing is the right amount.
//!
//! ## The four bases, and what a caller may say about one
//!
//! The same drift a third time, in the base directories themselves. Where this
//! desktop keeps a person's settings, what it remembers, what it holds for her
//! and what it can make again was spelled out in a dozen crates, each joining
//! its own filename onto its own guess, and the guesses disagreed about the
//! two questions that matter. An unset `HOME` sent two of them to `/tmp`, which
//! is `/root` again with a different address: a model downloaded there is a
//! download no one will find twice, and a directory there is one anyone can
//! stand in front of. And an `XDG_*_HOME` that is set to nothing was a
//! directory to two of them and no directory to three, so the same empty
//! variable put a panel's notes in the person's home in one program and in
//! whatever directory it happened to be started from in another.
//!
//! [`Base`] is the four of them, each knowing what the environment calls it and
//! what it is when nothing is said. The standard's own rule settles the second
//! question and does it without a case of its own: a value that is not an
//! absolute path is not a directory, so it is ignored and the usual one is
//! used. Empty is not absolute, and neither is the relative path someone meant
//! to make absolute.
//!
//! `ours` is the desktop's own directory under a base, and it is one word --
//! [`OURS`] -- rather than four spellings of `.config/console`. What goes in it
//! is the owning crate's to name: this crate hands back the directory and has
//! never heard of `scale`, `buttons.toml` or `waited.jsonl`.
//!
//! `ours_under` is the same answer for a home that is not this process's -- the
//! device over ssh, a stage tree standing here -- and it reads no variable,
//! because the environment on this side of the wire is not the one that will
//! open the file. Every caller of it names a machine rather than a process.
//!
//! What is here is the standard's own vocabulary and no more than that -- the
//! base directories, and `applications`, because the desktop entry
//! specification is what names that directory rather than this desktop. What a
//! `.desktop` file *means* is `console-applications`, and it is a caller.
//!
//! `XDG_RUNTIME_DIR` was deliberately not one of these, on the grounds that it
//! is not under a home, it is not what a home is missing when `HOME` is unset,
//! and only one crate wanted a socket path. The first of those is still true
//! and the third was never checked. Nine crates read it, and they had five
//! different answers for an unset one: a hard error, `/tmp`,
//! `/run/user/{whoever}`, whatever `TMPDIR` says, and nothing at all. That is
//! the drift the top of this file is about, arrived at a fourth time, and the
//! worst of the five is the one that matches the `/root` story exactly --
//! recordings of someone's voice written to a directory anyone can stand in
//! front of, because a variable was unset.
//!
//! ## The folders a person has, as against the bases the desktop writes in
//!
//! [`Base`] is where programs put things. [`Folder`] is the other half of the
//! same standard: where the person keeps hers, which is a different list, said
//! in a different file, and the one thing in this area that is hers to rename.
//! `~/.config/user-dirs.dirs` is what says so, and until now it was read in one
//! panel while three other crates asked glib the same question -- which is the
//! drift the top of this file is about, arrived at once more and this time with
//! a toolkit absorbing it. What glib answered with a `GUserDirectory` is a
//! variant here with the variable and the usual folder written on it, so a call
//! site names a folder rather than spelling `XDG_VIDEOS_DIR` and `"Videos"` two
//! inches apart and hoping they agree.
//!
//! An absent line and an empty one are both nothing said, and nothing said is
//! the usual folder under the home -- which is what the standard's own tool
//! writes when it has never been asked.
//!
//! [`kept`] is every folder she keeps things in, as one list: the eight the
//! standard names and `Books`, which it does not and which the library, the
//! downloads and the pool all needed spelled the same way. It is what the pool
//! is asked to watch, so a folder that turns out to be the home itself -- a
//! `user-dirs.dirs` that puts the desktop at `$HOME` is the standard's own
//! example -- is left out rather than watched whole: the home holds a game's
//! textures and a browser's cache, and a watch over it would be a watch over
//! everything the machine writes.
//!
//! So [`runtime`] is here now, and it answers the way [`home`] does: absent
//! stays absent, and it is the caller that says what it does without one. The
//! standard's own rule about a base applies to it as well -- a value that is
//! not an absolute path is not a directory -- because an empty one had already
//! been read two different ways. What it does not do is pick a fallback: the
//! five disagreements are still five, they are just all on the screen now,
//! each one written at the site that holds the opinion.

use console_core_iteration::reject::*;

pub mod session;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{Effect, LocalFiles, Stored};
use console_core_never::Never;
use console_core_words::Words;

pub const DATA: &str = "/usr/local/share:/usr/share";

pub const APPLICATIONS: &str = "applications";

pub const APPLICATION: &str = "console";

pub trait Locations {
  fn variable(&mut self, name: &str) -> Result<Option<OsString>, Never>;

  fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never>;

  fn user_id(&mut self) -> Result<u32, Never>;

  fn user_directories(&mut self, at: &Path) -> Result<Stored, Never>;
}

pub struct LocalPlaces;

impl LocalPlaces {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Locations for LocalPlaces {
  fn variable(&mut self, name: &str) -> Result<Option<OsString>, Never> {
    env_os(name)
  }

  fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
    env_var(name)
  }

  fn user_id(&mut self) -> Result<u32, Never> {
    console_operating_system_files_local::transactions::real_user_id()
  }

  fn user_directories(&mut self, at: &Path) -> Result<Stored, Never> {
    LocalFiles::run(console_core_atomic_writes::read(at))
  }
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  allow(
    explicit026_env_read_once,
    reason = "this crate owns the four XDG bases and the runtime directory"
  )
)]
fn env_var(name: &str) -> Result<Option<String>, Never> {
  Ok(match std::env::var(name) {
    Ok(said) => Some(said),
    Err(std::env::VarError::NotPresent | std::env::VarError::NotUnicode(_)) => None,
  })
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "this crate owns filesystem locations and the account hints LOGNAME and SUDO_UID carried as OS strings"
  )
)]
fn env_os(name: &str) -> Result<Option<OsString>, Never> {
  Ok(std::env::var_os(name))
}

#[must_use = "this effect does nothing until it is run"]
pub fn home<LocationService: Locations>() -> impl Effect<Option<PathBuf>, Never, LocationService>
{
  |locations: &mut LocationService| {
    let Ok(configured) = locations.variable(HOME);

    Ok(configured.map(PathBuf::from))
  }
}

pub const HOME: &str = "HOME";

pub fn set_home(command: &mut std::process::Command, directory: &Path) -> Result<(), Never> {
  command.env(HOME, directory);

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub fn login_name<LocationService: Locations>()
-> impl Effect<Option<OsString>, Never, LocationService> {
  |locations: &mut LocationService| locations.variable("LOGNAME")
}

#[must_use = "this effect does nothing until it is run"]
pub fn sudo_invoker<LocationService: Locations>()
-> impl Effect<Option<OsString>, Never, LocationService> {
  |locations: &mut LocationService| locations.variable("SUDO_UID")
}

#[must_use = "this effect does nothing until it is run"]
pub fn wayland_display<LocationService: Locations>()
-> impl Effect<Option<OsString>, Never, LocationService> {
  |locations: &mut LocationService| locations.variable("WAYLAND_DISPLAY")
}

pub struct VideoComputePaths {
  pub worker: PathBuf,
  pub shader: PathBuf,
}

#[must_use = "this effect does nothing until it is run"]
pub fn video_compute<LocationService: Locations>()
-> impl Effect<Option<VideoComputePaths>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(worker) = locations.variable("CONSOLE_VIDEO_VULKAN_WORKER");
    let Ok(shader) = locations.variable("CONSOLE_VIDEO_COLOUR_SPIRV");

    Ok(match (worker, shader) {
      (Some(worker_path), Some(shader_path)) => Some(VideoComputePaths {
        worker: PathBuf::from(worker_path),
        shader: PathBuf::from(shader_path),
      }),
      (None, _) | (_, None) => None,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn runtime<LocationService: Locations>()
-> impl Effect<Option<PathBuf>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(said) = locations.variable_text("XDG_RUNTIME_DIR");

    Ok(said.map(PathBuf::from).reject(|at| !at.is_absolute()))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn runtime_or_user<LocationService: Locations>()
-> impl Effect<PathBuf, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(configured) = runtime().run(locations);

    Ok(match configured {
      Some(directory) => directory,
      None => {
        let Ok(user) = locations.user_id();

        PathBuf::from(format!("/run/user/{user}"))
      }
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn application_runtime<LocationService: Locations>()
-> impl Effect<Option<PathBuf>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(runtime) = runtime().run(locations);

    Ok(runtime.map(|at| at.join(APPLICATION)))
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub enum Base {
  #[words(called = "XDG_CONFIG_HOME", usual = ".config")]
  Configuration,
  #[words(called = "XDG_STATE_HOME", usual = ".local/state")]
  State,
  #[words(called = "XDG_DATA_HOME", usual = ".local/share")]
  Share,
  #[words(called = "XDG_CACHE_HOME", usual = ".cache")]
  Cache,
}

impl Base {
  pub const EVERY: [Base; 4] = [Base::Configuration, Base::State, Base::Share, Base::Cache];

  #[doc = "Reads the configured XDG value as a filesystem path."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn configured<LocationService: Locations>(
    self,
  ) -> impl Effect<Option<PathBuf>, Never, LocationService> {
    move |locations: &mut LocationService| {
      let Ok(name) = self.called();
      let Ok(value) = locations.variable(name);

      Ok(value.map(PathBuf::from))
    }
  }

  pub fn resolve(
    self,
    home: Option<&Path>,
    said: Option<&str>,
  ) -> Result<Option<PathBuf>, Never> {
    self.resolve_path(home, said.map(Path::new))
  }

  #[doc = "Resolve an OS path without requiring the configured directory to be UTF-8."]
  pub fn resolve_path(
    self,
    home: Option<&Path>,
    said: Option<&Path>,
  ) -> Result<Option<PathBuf>, Never> {
    let told = said.reject(|at| !at.is_absolute());

    match told {
      Some(configured) => Ok(Some(configured.to_path_buf())),
      None => home.map(|directory| self.under(directory)).transpose(),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn user<LocationService: Locations>(
    self,
  ) -> impl Effect<Option<PathBuf>, Never, LocationService> {
    move |locations: &mut LocationService| {
      let Ok(home) = home().run(locations);
      let Ok(called) = self.called();
      let Ok(said) = locations.variable_text(called);

      self.resolve(home.as_deref(), said.as_deref())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn ours<LocationService: Locations>(
    self,
  ) -> impl Effect<Option<PathBuf>, Never, LocationService> {
    move |locations: &mut LocationService| {
      let Ok(hers) = self.user().run(locations);

      Ok(hers.map(|at| at.join(APPLICATION)))
    }
  }

  pub fn under(self, home: &Path) -> Result<PathBuf, Never> {
    let Ok(usual) = self.usual();

    #[cfg_attr(
      dylint_lib = "explicit086_no_climbing_join",
      expect(
        explicit086_no_climbing_join,
        reason = "Base::usual returns one of the relative directory literals declared on Base"
      )
    )]
    let directory = home.join(usual);

    Ok(directory)
  }

  pub fn application_under(self, home: &Path) -> Result<PathBuf, Never> {
    let under = self.under(home)?;

    Ok(under.join(APPLICATION))
  }
}

pub const USER_DIRS: &str = "user-dirs.dirs";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub enum Folder {
  #[words(called = "XDG_DESKTOP_DIR", usual = "Desktop")]
  Desktop,
  #[words(called = "XDG_DOCUMENTS_DIR", usual = "Documents")]
  Documents,
  #[words(called = "XDG_DOWNLOAD_DIR", usual = "Downloads")]
  Downloads,
  #[words(called = "XDG_MUSIC_DIR", usual = "Music")]
  Music,
  #[words(called = "XDG_PICTURES_DIR", usual = "Pictures")]
  Pictures,
  #[words(called = "XDG_PUBLICSHARE_DIR", usual = "Public")]
  Public,
  #[words(called = "XDG_TEMPLATES_DIR", usual = "Templates")]
  Templates,
  #[words(called = "XDG_VIDEOS_DIR", usual = "Videos")]
  Videos,
}

impl Folder {
  pub const EVERY: [Folder; 8] = [
    Folder::Desktop,
    Folder::Documents,
    Folder::Downloads,
    Folder::Music,
    Folder::Pictures,
    Folder::Public,
    Folder::Templates,
    Folder::Videos,
  ];

  pub fn from_user_dirs(self, home: &Path, held: &str) -> Result<Option<PathBuf>, Never> {
    let Ok(called) = self.called();

    let wanted = format!("{called}=");

    let configured = held
      .lines()
      .map(str::trim)
      .reject(|line| line.starts_with('#'))
      .find_map(|line| line.strip_prefix(&wanted))
      .map(|value| value.trim().trim_matches('"'))
      .reject(|value| value.is_empty());

    Ok(configured.map(|path| match path.strip_prefix("$HOME/") {
        #[cfg_attr(
          dylint_lib = "explicit086_no_climbing_join",
          expect(
            explicit086_no_climbing_join,
            reason = "user-dirs.dirs selects a user-configured location and may point outside the home directory; trimming extra separators keeps this spelling anchored at the requested home before resolving any parent components"
          )
        )]
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(path),
    }))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn under<LocationService: Locations>(
    self,
    home: &Path,
  ) -> impl Effect<PathBuf, Never, LocationService> {
    move |locations: &mut LocationService| self.resolve_under(home, locations)
  }

  fn resolve_under<L: Locations>(self, home: &Path, locations: &mut L) -> Result<PathBuf, Never> {
    let Ok(configuration) = Base::Configuration.under(home);

    let at = configuration.join(USER_DIRS);

    let Ok(read) = locations.user_directories(&at);

    let held = match read {
      Stored::Text(held) => held,
      Stored::Absent | Stored::Failed(_) => String::new(),
    };

    let told = self.from_user_dirs(home, &held)?;

    let Ok(usual) = self.usual();

    Ok(match told {
      Some(told_2) => told_2,
      #[cfg_attr(
        dylint_lib = "explicit086_no_climbing_join",
        expect(
          explicit086_no_climbing_join,
          reason = "Folder::usual returns one of the relative directory literals declared on Folder"
        )
      )]
      None => home.join(usual),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn user<LocationService: Locations>(
    self,
  ) -> impl Effect<Option<PathBuf>, Never, LocationService> {
    move |locations: &mut LocationService| {
      let Ok(home) = home().run(locations);

      match home {
        Some(home_2) => self.under(&home_2).run(locations).map(Some),
        None => Ok(None),
      }
    }
  }
}

pub const BOOKS: &str = "Books";

pub fn books_under(home: &Path) -> Result<PathBuf, Never> {
  Ok(home.join(BOOKS))
}

#[must_use = "this effect does nothing until it is run"]
pub fn user_folders_under<LocationService: Locations>(
  home: &Path,
) -> impl Effect<Vec<PathBuf>, Never, LocationService> {
  move |locations: &mut LocationService| folders_under(home, locations)
}

fn folders_under<L: Locations>(home: &Path, locations: &mut L) -> Result<Vec<PathBuf>, Never> {
  let mut kept: Vec<PathBuf> = Vec::new();

  for folder in Folder::EVERY {
    let Ok(at) = folder.under(home).run(locations);

    kept.push(at);
  }

  let Ok(books) = books_under(home);

  kept.push(books);
  kept.retain(|at| !home.starts_with(at));
  kept.sort();
  kept.dedup();

  Ok(kept)
}

#[must_use = "this effect does nothing until it is run"]
pub fn user_folders<LocationService: Locations>()
-> impl Effect<Vec<PathBuf>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(home) = home().run(locations);

    match home {
      Some(home_2) => user_folders_under(&home_2).run(locations),
      None => Ok(Vec::new()),
    }
  }
}

pub fn data_under(
  home: Option<&Path>,
  mine: Option<&str>,
  shared: Option<&str>,
) -> Result<Vec<PathBuf>, Never> {
  let mine_2 = Base::Share.resolve(home, mine)?;

  let mut every: Vec<PathBuf> = mine_2.into_iter().collect();

  let Ok(directories) = shared_directories(shared, DATA);
  every.extend(directories);

  Ok(every)
}

fn shared_directories<'a>(
  configured: Option<&'a str>,
  default: &'a str,
) -> Result<impl Iterator<Item = PathBuf> + 'a, Never> {
  let said = match configured.reject(|value| value.is_empty()) {
    Some(said) => said,
    None => default,
  };

  Ok(
    said
      .split(':')
      .reject(|at| at.is_empty())
      .map(PathBuf::from),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn shared_data<LocationService: Locations>()
-> impl Effect<Vec<PathBuf>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(shared) = locations.variable_text("XDG_DATA_DIRS");
    let Ok(directories) = shared_directories(shared.as_deref(), DATA);

    Ok(directories.collect())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn data<LocationService: Locations>() -> impl Effect<Vec<PathBuf>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(user) = Base::Share.user().run(locations);
    let Ok(shared) = shared_data().run(locations);

    Ok(user.into_iter().chain(shared).collect())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn configuration<LocationService: Locations>()
-> impl Effect<Vec<PathBuf>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(user) = Base::Configuration.user().run(locations);
    let Ok(shared) = locations.variable_text("XDG_CONFIG_DIRS");
    let Ok(directories) = shared_directories(shared.as_deref(), "/etc/xdg");

    Ok(user.into_iter().chain(directories).collect())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn current_desktop<LocationService: Locations>()
-> impl Effect<Option<String>, Never, LocationService> {
  |locations: &mut LocationService| locations.variable_text("XDG_CURRENT_DESKTOP")
}

pub fn applications_under(data: &[PathBuf]) -> Result<Vec<PathBuf>, Never> {
  Ok(data.iter().map(|at| at.join(APPLICATIONS)).collect())
}

#[must_use = "this effect does nothing until it is run"]
pub fn applications<LocationService: Locations>()
-> impl Effect<Vec<PathBuf>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(data) = data().run(locations);

    applications_under(&data)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const HOME: &str = "/home/someone";

  #[test]
  fn where_the_home_directory_says_its_pictures_are() {
    assert_eq!(
      Folder::Pictures.from_user_dirs(Path::new(HOME), "XDG_PICTURES_DIR=\"$HOME/Bilder\"\n"),
      Ok(Some(Path::new(HOME).join("Bilder")))
    );
    assert_eq!(
      Folder::Pictures.from_user_dirs(Path::new(HOME), "XDG_PICTURES_DIR=\"$HOME//Bilder\"\n"),
      Ok(Some(Path::new(HOME).join("Bilder")))
    );
  }

  #[test]
  fn a_folder_that_is_not_under_the_home_directory_is_taken_as_it_is() {
    assert_eq!(
      Folder::Pictures.from_user_dirs(Path::new(HOME), "XDG_PICTURES_DIR=\"/data/pictures\"\n"),
      Ok(Some(PathBuf::from("/data/pictures")))
    );
  }

  #[test]
  fn a_folder_the_file_says_nothing_about_is_nothing_said() {
    assert_eq!(
      Folder::Pictures.from_user_dirs(Path::new(HOME), "XDG_MUSIC_DIR=\"$HOME/Music\"\n"),
      Ok(None)
    );
    assert_eq!(
      Folder::Pictures.from_user_dirs(Path::new(HOME), ""),
      Ok(None)
    );
    assert_eq!(
      Folder::Pictures.from_user_dirs(Path::new(HOME), "XDG_PICTURES_DIR=\"\""),
      Ok(None)
    );
  }

  #[test]
  fn what_is_commented_out_is_not_read() {
    let held = "# XDG_PICTURES_DIR=\"$HOME/Error\"\nXDG_PICTURES_DIR=\"$HOME/Right\"\n";

    assert_eq!(
      Folder::Pictures.from_user_dirs(Path::new(HOME), held),
      Ok(Some(Path::new(HOME).join("Right")))
    );
  }

  #[test]
  fn every_folder_names_its_own_variable_and_its_own_usual_name() {
    let mut called: Vec<&str> = Folder::EVERY
      .into_iter()
      .map(|folder| {
        let Ok(called) = folder.called();

        called
      })
      .collect();
    called.sort_unstable();
    let mut once = called.clone();
    once.dedup();

    assert_eq!(once, called, "two folders reading one variable");
  }

  #[test]
  fn a_folder_that_is_the_home_itself_is_not_one_she_keeps_things_in()
  -> Result<(), Box<dyn std::error::Error>> {
    let home = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("places-kept"),
    )?;
    let Ok(told) = Base::Configuration.under(&home);

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_folders(&told),
    )?;
    LocalFiles::run(console_core_atomic_writes::whole(
      &told.join(USER_DIRS),
      b"XDG_DESKTOP_DIR=\"$HOME/\"\n",
    ))?;

    let Ok(kept) = LocalPlaces::run(user_folders_under(&home));

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_folder_tree(&home),
    )?;

    assert!(kept.contains(&home.join("Books")), "{kept:?}");
    assert!(kept.contains(&home.join("Music")), "{kept:?}");
    assert!(
      !kept.iter().any(|at| home.starts_with(at)),
      "the home is watched whole: {kept:?}"
    );

    Ok(())
  }

  #[test]
  fn a_persons_own_share_comes_before_the_machines() {
    let Ok(every) = data_under(Some(Path::new(HOME)), None, Some("/usr/share"));

    assert_eq!(
      every,
      vec![
        PathBuf::from("/home/someone/.local/share"),
        PathBuf::from("/usr/share")
      ],
      "hers is first because hers is the one that wins"
    );
  }

  #[test]
  fn nothing_is_said_and_the_standards_answer_is_used() {
    let Ok(every) = data_under(Some(Path::new(HOME)), None, None);

    assert_eq!(
      every,
      vec![
        PathBuf::from("/home/someone/.local/share"),
        PathBuf::from("/usr/local/share"),
        PathBuf::from("/usr/share"),
      ]
    );
  }

  #[test]
  fn an_empty_saying_is_nothing_said() {
    assert_eq!(
      data_under(None, None, Some("")),
      data_under(None, None, None)
    );
  }

  #[test]
  fn no_home_takes_a_place_away_rather_than_inventing_one() {
    let Ok(every) = data_under(None, None, Some("/usr/share"));

    assert_eq!(every, vec![PathBuf::from("/usr/share")]);
    assert!(
      !every.iter().any(|at| at.starts_with("/root")),
      "an absent home is absent, not root's"
    );
  }

  #[test]
  fn an_empty_directory_in_the_middle_is_not_a_directory() {
    let Ok(every) = data_under(None, None, Some("/usr/local/share::/usr/share"));

    assert_eq!(
      every,
      vec![
        PathBuf::from("/usr/local/share"),
        PathBuf::from("/usr/share")
      ]
    );
  }

  #[test]
  fn where_a_person_keeps_her_own_share_is_hers_to_say() {
    let Ok(every) = data_under(
      Some(Path::new(HOME)),
      Some("/elsewhere/share"),
      Some("/usr/share"),
    );

    assert_eq!(
      every,
      vec![
        PathBuf::from("/elsewhere/share"),
        PathBuf::from("/usr/share")
      ]
    );
  }

  #[test]
  fn every_data_directory_holds_the_applications_in_it() {
    let Ok(data) = data_under(Some(Path::new(HOME)), None, Some("/usr/share"));
    let Ok(every) = applications_under(&data);

    assert_eq!(
      every,
      vec![
        PathBuf::from("/home/someone/.local/share/applications"),
        PathBuf::from("/usr/share/applications"),
      ]
    );
  }

  #[test]
  fn each_base_is_where_the_standard_says_it_is() {
    let every: Vec<PathBuf> = Base::EVERY
      .into_iter()
      .flat_map(|base| {
        let Ok(at) = base.resolve(Some(Path::new(HOME)), None);

        at
      })
      .collect();

    assert_eq!(
      every,
      vec![
        PathBuf::from("/home/someone/.config"),
        PathBuf::from("/home/someone/.local/state"),
        PathBuf::from("/home/someone/.local/share"),
        PathBuf::from("/home/someone/.cache"),
      ]
    );
  }

  #[test]
  fn a_base_that_is_said_is_taken_as_it_is() {
    let Ok(at) = Base::Configuration.resolve(Some(Path::new(HOME)), Some("/elsewhere/config"));

    assert_eq!(at, Some(PathBuf::from("/elsewhere/config")));
  }

  #[test]
  fn a_saying_that_is_not_a_directory_is_not_a_saying() {
    for said in ["", "config", "./config", "~/config"] {
      let Ok(at) = Base::Cache.resolve(Some(Path::new(HOME)), Some(said));

      assert_eq!(
        at,
        Some(PathBuf::from("/home/someone/.cache")),
        "{said:?} is not an absolute path and cannot be a base"
      );
    }
  }

  #[test]
  fn no_home_and_nothing_said_is_no_base_rather_than_a_relative_one() {
    let every: Vec<Option<PathBuf>> = Base::EVERY
      .into_iter()
      .map(|base| {
        let Ok(at) = base.resolve(None, None);

        at
      })
      .collect();

    assert_eq!(
      every,
      vec![None, None, None, None],
      "a base under nothing is nothing"
    );
  }

  #[test]
  fn a_base_can_be_answered_for_a_home_that_is_not_ours() {
    let Ok(at) = Base::State.application_under(Path::new("/home/elsewhere"));

    assert_eq!(at, PathBuf::from("/home/elsewhere/.local/state/console"));
  }

  #[test]
  fn what_this_desktop_keeps_is_one_word_under_each_base() {
    let Ok(every) = Base::EVERY
      .into_iter()
      .map(|base| base.application_under(Path::new(HOME)))
      .collect::<Result<Vec<PathBuf>, Never>>();

    assert!(
      every.iter().all(|at| at.ends_with(APPLICATION)),
      "the desktop's own directory is the same word under every base: {every:?}"
    );
  }

  #[test]
  fn every_base_is_asked_of_the_environment_by_its_own_name() {
    let Ok(every) = Base::EVERY
      .into_iter()
      .map(|base| base.called())
      .collect::<Result<Vec<&str>, Never>>();

    assert_eq!(
      every,
      vec![
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME"
      ]
    );
  }
}
