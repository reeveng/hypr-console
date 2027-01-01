//! Whether this compositor has already had its windows put back.
//!
//! The unit that runs this carries `Restart=always`, which is right for a thing
//! that should be saving whenever the desktop is up. It is disastrous for a
//! thing whose first act is to close every window: a crash, a `systemctl
//! restart`, a deploy that reloads the units -- each of those swept the screen
//! and rebuilt it out of a file, five seconds later, in front of someone who
//! was using it.
//!
//! Putting back is what a desktop *starting* means, and a restart is not a
//! desktop starting. So it happens once for each compositor, and which
//! compositor is a thing the compositor already says:
//! `HYPRLAND_INSTANCE_SIGNATURE` is different for every one and the same for
//! every program inside it. The mark lives in the runtime directory, which the
//! login session takes away with it, so a machine that has been off overnight
//! has no mark and the desktop comes back.
//!
//! Without the signature there is nothing to key a mark to, and the honest
//! answer is that this cannot tell a first start from a restart. It says so and
//! declines to put anything back, because the failure that matters here is not a
//! desktop that did not come back -- it is one that was taken away.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, Writer};
use console_core_never::Never;
use console_device_locations::Locations;

use crate::FileFailure;
use crate::{LocalName, Unresumed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Already {
  Restore,
  NotYet,
  CannotTell,
}

#[must_use = "this effect does nothing until it is run"]
pub fn mark<Places: Locations>() -> impl Effect<Option<PathBuf>, Never, Places> {
  |places: &mut Places| mark_with(places)
}

fn mark_with(places: &mut impl Locations) -> Result<Option<PathBuf>, Never> {
  let Ok(said) = console_device_locations::runtime().run(places);

  let runtime = match said {
    Some(runtime) => runtime,
    None => return Ok(None),
  };

  let Ok(named) = console_compositor::instance().run(places);

  match named {
    Some(instance) => marker_at(runtime, &instance),
    None => Ok(None),
  }
}

fn marker_at(runtime: PathBuf, instance: &str) -> Result<Option<PathBuf>, Never> {
  let component = match LocalName::read(instance) {
    Ok(component) => component,
    Err(_invalid_compositor_signature) => return Ok(None),
  };

  Ok(Some(runtime.join(crate::APPLICATION).join(component)))
}

#[must_use = "this effect does nothing until it is run"]
pub fn check<Files: FileSystem>(at: &Path) -> impl Effect<Already, Never, Files> {
  move |files: &mut Files| {
    Ok(match filesystem::metadata(at).run(files) {
      Ok(_mark) => Already::Restore,
      Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => Already::NotYet,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Already::CannotTell,
      },
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn mark_resumed<Files: FileSystem + Writer>(at: &Path) -> impl Effect<(), Unresumed, Files> {
  move |files: &mut Files| {
    match at.parent() {
      Some(above) => filesystem::create_folders(above)
        .run(files)
        .map_err(|fault| Unresumed::File(FileFailure::Making(above.to_path_buf(), fault)))?,
      None => {}
    }

    console_operating_system_atomic_writes::whole(at, b"")
      .run(files)
      .map_err(|fault| Unresumed::File(FileFailure::Unwritten(fault)))
  }
}
