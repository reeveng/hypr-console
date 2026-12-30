//! Every program this desktop runs and did write.
//!
//! `console-core-external-programs` is the other half of this and holds the
//! older argument: a program has to be on the machine before it will run, so
//! the list is the thing itself rather than a scan, and an `Origin` says what
//! puts each one there. Our own programs are on the machine for exactly the
//! same kind of reason -- `[build]` in `desktop.conf` names them, the engine
//! compiles them, and a name that is not in that list is a program the device
//! has never heard of. A string at a call site is that claim made where nothing
//! can check it, which is what EXPLICIT036 is for; here the claim is one
//! variant, and `console-manifest-engine/tests/the_programs.rs` crosses every
//! variant with `[build]`.
//!
//! [`InternalProgram::at`] is the second half and is the reason this is not
//! only a list of words. `/usr/local/bin/console-say` is the installed one, and
//! the installed one is not always the one that should answer: a nested
//! desktop runs what was staged for it, and the checks run what was compiled a
//! moment ago. So a program of ours is looked for beside the one that is
//! running, then one directory up -- a test is built into `deps/`, a step below
//! the programs it drives -- and the bare name, which is `PATH`, which is the
//! installed one, is what answers when there is nothing in either. Three crates
//! had written that walk out separately before this crate existed, and the
//! stages had a fourth that knew about `deps/` when this did not, so a check
//! asking for one of these ran the installed copy. [`beside_this_program`] is
//! the walk for a program that is not on this list, which is the checks' own
//! tools.
//!
//! [`InternalProgram::path`] is where the engine installs a program, for the
//! callers that must not be answered by `PATH` -- a key the compositor binds, a
//! step a session runs before its environment is whole. [`EXECUTABLE_DIRECTORY`] is
//! that one directory, and the engine installs into it rather than spelling it
//! again.
//!
//! [`CONFIRM_DOES`] and [`CONFIRM_UNASKED`] are here for the same reason the
//! names are, and so is every other word of a program's own vocabulary that a
//! crate which cannot depend on the program starts it with. `console-confirm`
//! is started by `console-deploy` from a laptop,
//! inside someone else's session, over ssh -- so the two ends of that call are
//! in crates that cannot depend on each other, one of them being a GTK panel
//! and the other a tool that must not pull a toolkit in. The name of the
//! variable was spelled in both for as long as it took to notice, which is the
//! drift this crate exists to stop.
//!
//! `CONFIRM_UNASKED` is the half of that call that was missing. A card exits
//! zero for yes and one for no, and it was exiting one when it could not read
//! how it had been called -- so a program that never reached a person read, to
//! the caller, exactly like a person who said no. They are different answers
//! and the second is not the card's to give.
//!
//! [`LAUNCHER_KEEP`] and [`OVERVIEW_SHOW`] are the same shape for the
//! controller, which starts the menu and the overview on a press and must not
//! pull either one's drawing in to learn how. Each is a declared flag rather
//! than a word, so the program reads it off the same constant the controller
//! starts it with, and its usage draws from it too. [`WALLPAPER_TAKE`] and
//! [`WALLPAPER_DROPPED`] are the same again for the files and the settings,
//! which hand `wallpaper-render` a picture and must not pull its rendering in.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "std")]
extern crate std;

use console_core_arguments::{Flag, Takes};
use console_core_never::Never;

pub const SYSTEM_UPGRADE_HELPER: &str = "/usr/local/lib/console-system-upgrade/console-update";
pub const SYSTEM_UPGRADE_ARGUMENT: &str = "--system-upgrade-with-pattern";
pub const SYSTEM_UPGRADE_REQUEST: &str = "system-upgrade";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateAuthentication {
  Fingerprint,
  Pattern,
  Password,
}

struct AuthenticationWords {
  key: &'static str,
  label: &'static str,
}

impl UpdateAuthentication {
  pub const ALL: [Self; 3] = [Self::Fingerprint, Self::Pattern, Self::Password];

  const fn words(self) -> Result<AuthenticationWords, Never> {
    Ok(match self {
      Self::Fingerprint => AuthenticationWords {
        key: "fingerprint",
        label: "Fingerprint",
      },
      Self::Pattern => AuthenticationWords {
        key: "pattern",
        label: "Pattern",
      },
      Self::Password => AuthenticationWords {
        key: "password",
        label: "Password",
      },
    })
  }

  pub const fn key(self) -> Result<&'static str, Never> {
    let Ok(words) = self.words();
    Ok(words.key)
  }

  pub const fn label(self) -> Result<&'static str, Never> {
    let Ok(words) = self.words();
    Ok(words.label)
  }

  pub fn from_key(key: &str) -> Result<Option<Self>, Never> {
    use core::cmp::Ordering;

    for method in Self::ALL {
      let Ok(expected) = method.key();

      match key.cmp(expected) {
        Ordering::Equal => return Ok(Some(method)),
        Ordering::Less | Ordering::Greater => {}
      }
    }

    Ok(None)
  }
}

#[cfg(test)]
mod tests {
  use super::UpdateAuthentication;

  #[test]
  fn update_keys_round_trip_and_display_labels_are_not_keys() {
    let spellings = [
      ("fingerprint", "Fingerprint"),
      ("pattern", "Pattern"),
      ("password", "Password"),
    ];

    for (method, (key, label)) in UpdateAuthentication::ALL.into_iter().zip(spellings) {
      assert_eq!(method.key(), Ok(key));
      assert_eq!(method.label(), Ok(label));
      assert_eq!(UpdateAuthentication::from_key(key), Ok(Some(method)));
      assert_eq!(UpdateAuthentication::from_key(label), Ok(None));
    }

    assert_eq!(UpdateAuthentication::from_key(""), Ok(None));
  }
}

#[cfg(feature = "std")]
pub use console_core_state_machine::portable::Effect;
#[cfg(feature = "std")]
use std::path::{Component, Path, PathBuf};
#[cfg(feature = "std")]
use std::process::Command;

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "the directory literal is used on its own and in concat! when forming compile-time executable paths"
  )
)]
macro_rules! executable_directory {
  () => {
    "/usr/local/bin"
  };
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "one entry supplies the program variant, its name, and its installed path so callers and the installer share the same register"
  )
)]
macro_rules! ours {
    ($($variant:ident, $name:literal;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum InternalProgram {
            $($variant,)*
        }

        pub const EVERY: &[InternalProgram] = &[$(InternalProgram::$variant,)*];

        impl InternalProgram {
            pub const fn name(self) -> Result<&'static str, Never> {
                Ok(match self {
                    $(InternalProgram::$variant => $name,)*
                })
            }

            pub const fn path(self) -> Result<&'static str, Never> {
                Ok(match self {
                    $(InternalProgram::$variant => concat!(executable_directory!(), "/", $name),)*
                })
            }
        }
    };
}

ours! {
    BackgroundJobOutcome, "console-background-job-outcome";
    Bluetooth, "console-bluetooth";
    Bar, "console-bar";
    Battery, "console-battery";
    Books, "console-application-books";
    BooksCatalogue, "books-catalog";
    Brightness, "console-brightness";
    Browser, "console-browser";
    BrowserChromium, "console-browser-renderer-chromium";
    BrowserWindow, "console-application-browser";
    Calculator, "console-application-calculator";
    CalendarPanel, "calendar-panel";
    Camera, "console-application-camera";
    Clipboard, "console-application-clipboard";
    ClipboardService, "console-clipboard-service";
    Compositor, "console-compositor";
    CompositorService, "console-compositor-service";
    Confirm, "console-confirm";
    Console, "console";
    ControlCenter, "console-control-center";
    Dictate, "console-dictate";
    Downloads, "console-application-downloads";
    DownloadsFind, "downloads-find";
    DownloadsFormat, "downloads-format";
    DownloadsGet, "downloads-get";
    Events, "console-events";
    Files, "console-application-files";
    FilesThumbnails, "files-thumbnails";
    FilesUnzip, "files-unzip";
    ForecastPanel, "forecast-panel";
    Habits, "console-application-habits";
    Hotkey, "console-hotkey";
    InputBindingPrompt, "console-input-binding-prompt";
    KeyboardToggle, "keyboard-toggle";
    LanguageSwitch, "language-switch";
    Launcher, "launcher";
    LoginGreeter, "login-greeter";
    LoginWindow, "login-window";
    LockScreen, "lock-screen";
    MappingPanel, "mapping-panel";
    Music, "console-application-music";
    MusicIndex, "music-index";
    MusicPanel, "music-panel";
    MusicPlayer, "music-player";
    NightShift, "console-warm";
    Notes, "console-application-notes";
    NotificationsPanel, "notifications-panel";
    Notify, "console-notify";
    Open, "console-open";
    Overview, "console-overview";
    PanelPictures, "panel-pictures";
    Panels, "console-panels";
    Point, "console-point";
    PutAway, "console-put-away";
    Scale, "console-scale";
    Screenshot, "console-screenshot";
    SessionDesktop, "session-desktop";
    SessionGame, "session-game";
    SessionStart, "session-start";
    Resume, "console-resume";
    SettingsLoginPattern, "settings-login-pattern";
    Setup, "console-setup";
    SettingsPanel, "settings-panel";
    SoftwareStore, "console-application-software-store";
    SoundEffect, "console-sound-effect";
    Tap, "console-tap";
    TaskManager, "console-application-task-manager";
    Update, "console-update";
    UpdatePattern, "console-update-pattern";
    Viewer, "console-application-media-viewer";
    Volume, "console-volume";
    Web, "console-web";
    Paper, "console-paper";
    Wallpaper, "console-wallpaper";
    WallpaperRender, "wallpaper-render";
    ButtonGuide, "console-buttons";
    Dependencies, "console-dependencies";
    Home, "console-home";
    Keyboard, "console-keyboard";
    Machine, "console-machine";
    MusicLibrary, "console-application-music-library";
    ReportCrash, "console-report-crash";
    ResourceUsage, "console-resource-usage";
    ResponseTimes, "console-response-times";
    Say, "console-say";
    SearchEngine, "console-engine";
    Updating, "console-updating";
    UploadErrors, "console-upload-errors";
    Wifi, "console-wifi";
    DoNotDisturb, "console-do-not-disturb";
    Display, "console-display";
    General, "console-general";
    Language, "console-language";
    Power, "console-power";
    BookAppearance, "console-book-appearance";
    Security, "console-security";
    StatusBar, "console-status-bar";
    Theme, "console-theme";
}

pub const APPS: [InternalProgram; 12] = [
  InternalProgram::Books,
  InternalProgram::BrowserWindow,
  InternalProgram::Calculator,
  InternalProgram::Camera,
  InternalProgram::Clipboard,
  InternalProgram::Downloads,
  InternalProgram::Files,
  InternalProgram::Habits,
  InternalProgram::Music,
  InternalProgram::Notes,
  InternalProgram::TaskManager,
  InternalProgram::Viewer,
];

pub const EXECUTABLE_DIRECTORY: &str = executable_directory!();

pub const CONFIRM_DOES: &str = "CONSOLE_CONFIRM_DOES";

pub const CONFIRM_UNASKED: u8 = 96;

pub const CLIPBOARD_COPY_TEXT: Flag = Flag {
  spelling: "--copy-text",
  takes: Takes::None,
  about: "copy UTF-8 text from standard input to the clipboard",
};

pub const CLIPBOARD_WATCH: Flag = Flag {
  spelling: "--watch",
  takes: Takes::None,
  about: "run the clipboard history service for this session",
};

pub const CLIPBOARD_READ_TEXT: Flag = Flag {
  spelling: "--read-text",
  takes: Takes::None,
  about: "print the active plain-text clipboard selection",
};

pub const KEYBOARD_AUTOMATIC_SHOW: Flag = Flag {
  spelling: "--automatic",
  takes: Takes::None,
  about: "raise the keyboard only when automatic opening is enabled",
};

pub const CLIPBOARD_COPY_PNG: Flag = Flag {
  spelling: "--copy-png",
  takes: Takes::None,
  about: "copy a PNG from standard input to the clipboard",
};

pub const LAUNCHER_KEEP: Flag = Flag {
  spelling: "--keep",
  takes: Takes::None,
  about: "stay open when asked for again, rather than putting the menu away",
};

pub const OVERVIEW_SHOW: Flag = Flag {
  spelling: "--show",
  takes: Takes::None,
  about: "open the overview that is already running, rather than becoming it",
};

pub const LOCK_RECOVER: Flag = Flag {
  spelling: "--recover",
  takes: Takes::None,
  about: "restore the lock screen over a lock the compositor is already holding",
};

pub const SELECT_SCREENSHOT_AREA: Flag = Flag {
  spelling: "--screenshot-area",
  takes: Takes::None,
  about: "open the screenshot area selector in Control Center",
};

pub const WALLPAPER_CONFIGURED: Flag = Flag {
  spelling: "--configured",
  takes: Takes::None,
  about: "render only bundled pictures used by the saved wallpaper selection",
};

pub const WALLPAPER_TAKE: Flag = Flag {
  spelling: "--take",
  takes: Takes::None,
  about: "render the pictures at PATH, whatever and wherever they are",
};

pub const WALLPAPER_DROPPED: Flag = Flag {
  spelling: "--dropped",
  takes: Takes::None,
  about: "render what is in Pictures/Wallpapers",
};

#[cfg(feature = "std")]
impl InternalProgram {
  #[must_use = "this effect does nothing until it is run"]
  pub fn at<Dependency: InternalPrograms>(self) -> impl Effect<PathBuf, Never, Dependency> {
    let Ok(named) = self.name();

    beside_this_program(named)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn command<Dependency: InternalPrograms>(self) -> impl Effect<Command, Never, Dependency> {
    move |programs: &mut Dependency| {
      let Ok(at) = self.at().run(programs);
      Ok(Command::new(at))
    }
  }
}

#[cfg(feature = "std")]
pub trait InternalPrograms {
  fn current_executable(&mut self) -> std::io::Result<PathBuf>;

  fn metadata(&mut self, at: &Path) -> std::io::Result<std::fs::Metadata>;
}

#[cfg(feature = "std")]
pub struct LocalInternalPrograms;

#[cfg(feature = "std")]
impl LocalInternalPrograms {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

#[cfg(feature = "std")]
impl InternalPrograms for LocalInternalPrograms {
  fn current_executable(&mut self) -> std::io::Result<PathBuf> {
    std::env::current_exe()
  }

  fn metadata(&mut self, at: &Path) -> std::io::Result<std::fs::Metadata> {
    console_operating_system_files_local::path_metadata(at)
  }
}

#[cfg(feature = "std")]
#[must_use = "this effect does nothing until it is run"]
pub fn current_command<Dependency: InternalPrograms>()
-> impl Effect<Command, std::io::Error, Dependency> {
  |programs: &mut Dependency| {
    let executable = programs.current_executable()?;

    Ok(Command::new(executable))
  }
}

#[cfg(feature = "std")]
#[must_use = "this effect does nothing until it is run"]
pub fn beside_this_program<Dependency: InternalPrograms>(
  named: &str,
) -> impl Effect<PathBuf, Never, Dependency> {
  move |programs: &mut Dependency| locate(named, programs)
}

#[cfg(feature = "std")]
fn locate(named: &str, programs: &mut impl InternalPrograms) -> Result<PathBuf, Never> {
  let named_path = Path::new(named);

  match Sibling::of(named_path) {
    Ok(Some(sibling)) => beside_running(sibling, named, programs),
    Ok(None) => Ok(named_path.to_path_buf()),
  }
}

#[cfg(feature = "std")]
fn beside_running(
  sibling: Sibling<'_>,
  named: &str,
  programs: &mut impl InternalPrograms,
) -> Result<PathBuf, Never> {
  let running = match programs.current_executable() {
    Ok(running) => running,
    Err(_this_program_cannot_say_where_it_is) => return Ok(PathBuf::from(named)),
  };
  let beside = running.parent();
  let above_that = beside.and_then(Path::parent);
  let candidates = [beside, above_that]
    .into_iter()
    .flatten()
    .map(|at| at.join(sibling));

  match found(candidates, programs) {
    Ok(Some(at)) => Ok(at),
    Ok(None) => Ok(PathBuf::from(named)),
  }
}

#[cfg(feature = "std")]
fn found(
  candidates: impl IntoIterator<Item = PathBuf>,
  programs: &mut impl InternalPrograms,
) -> Result<Option<PathBuf>, Never> {
  for at in candidates {
    match programs.metadata(&at) {
      Ok(entry) => match RegularFile::from(entry.is_file()) {
        RegularFile::Regular => return Ok(Some(at)),
        RegularFile::Other => {}
      },
      Err(_candidate_metadata_unavailable) => continue,
    }
  }

  Ok(None)
}

#[cfg(feature = "std")]
#[derive(Clone, Copy)]
struct Sibling<'a>(&'a Path);

#[cfg(feature = "std")]
impl<'a> Sibling<'a> {
  fn of(path: &'a Path) -> Result<Option<Self>, Never> {
    let stays_beside = path.file_name().is_some_and(|_| {
      path
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    });

    Ok(stays_beside.then_some(Self(path)))
  }
}

#[cfg(feature = "std")]
impl AsRef<Path> for Sibling<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

#[cfg(feature = "std")]
enum RegularFile {
  Regular,
  Other,
}

#[cfg(feature = "std")]
impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}
