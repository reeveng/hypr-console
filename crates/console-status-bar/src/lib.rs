//! What the bar says about the machine, and which menu you are in.
//!
//! The desktop bar can move to any screen edge. Its preferences select the
//! built-in readings and applets shown on that edge.
//!
//! waybar has modules of its own for the sound, the network, the bluetooth and
//! the battery, and they read the machine perfectly well. What they cannot do
//! is wear a class that something outside them decides, and every one of these
//! icons opens a tab of the settings panel. So the icon could not say whether
//! the thing it opens is already on the screen, which the two doors on the left
//! have said since the day they were written.
//!
//! These are those four readings, said by us, so that the icon lights while its
//! own tab is in front.
//!
//! Every `bar-*` program is built here, which it was not: `bar-door` came out
//! of `console-panel-user-interface` and `bar-updating` out of `console-notifications`, each
//! beside the thing it asks about rather than beside the thing it feeds. The
//! question either one asks is someone else's -- what is on the screen, how
//! far an apply has got -- and the library it asks it with is still theirs.
//! What is this crate's is the answer: a line of waybar's JSON, with a class
//! the stylesheet paints. So they are here for what they produce, and the
//! prefix names one crate again.

pub mod applets;
pub mod arrangement;
pub mod clock;
pub mod dwindling;
pub mod lock_screen;
pub mod measuring;
pub mod notifications;
pub mod panels;
pub mod preferences;
pub mod reading;
pub mod resources;
pub mod retained;
pub mod settings;
pub mod showing;
pub mod state;
pub mod watch;

use console_core_effect::filesystem::{
  LinkResolution, PlatformError, SystemError, open_nonblocking_read, read_text,
};
use console_core_effect::portable::Effect;
use console_operating_system::files::LocalFileDescriptors;
use std::io;
use std::path::Path;

fn read_optional(at: &Path, limit: u32) -> io::Result<Option<String>> {
  let file = match LocalFileDescriptors::run(open_nonblocking_read(at, LinkResolution::Follow)) {
    Ok(file) => file,
    Err(PlatformError::SystemError {
      kind: SystemError::NotFound,
      ..
    }) => return Ok(None),
    Err(error) => return Err(io::Error::from(error)),
  };

  read_regular(file, limit)
}

fn read_regular(mut file: std::fs::File, limit: u32) -> io::Result<Option<String>> {
  read_run_shared(&file)?;

  let contents = read_text(limit).run(&mut file)?;
  Ok(Some(contents))
}

fn read_run_shared(file: &std::fs::File) -> io::Result<()> {
  let metadata = console_core_atomic_writes::run_shared(
    console_core_atomic_writes::filesystem::file_metadata(),
    file,
  )?;

  match RegularFile::from(metadata.is_file()) {
    RegularFile::Regular => {}
    RegularFile::Other => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "expected a regular file",
      ));
    }
  }

  Ok(())
}

enum RegularFile {
  Regular,
  Other,
}

impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}
