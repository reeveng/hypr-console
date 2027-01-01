//! Two makers at once both land in the store.
//!
//! Every list that wants a picture starts `panel-pictures` for it, and each
//! one writes the whole store: the books asking for their covers and the menu
//! asking for its icons are two makers that know nothing about each other. A
//! maker that read the store before it decoded wrote back what was there when
//! it began, and the other's pictures were gone -- for good, because a list asks
//! for a picture once. The library sat on blank covers until it was closed.

use console_operating_system_atomic_writes::LocalFiles;
use console_device_external_programs::command_for;
use console_core_geometry::Size;
use console_device_locations::APPLICATION;
use console_operating_system::program_lifetime::alongside;
use console_panel_user_interface::pictures::{self, Side};
use console_program_lifetime::Effect;
use console_operating_system_waiting::clock::LiveClock;
use std::path::Path;

type Failure = Box<dyn std::error::Error>;

const MAKER: &str = env!("CARGO_BIN_EXE_panel-pictures");

const SIDE: Side = Side(16);

const GREY: [u8; 72] = [200; 72];

fn a_picture(at: &Path) -> Result<(), Failure> {
  let size = Size {
    width: 4,
    height: 6,
  };
  let Ok(pixmap) = console_media_pictures::portable_pixmap(size, &GREY);

  LocalFiles::run(console_operating_system_atomic_writes::whole(at, &pixmap))?;

  Ok(())
}

#[test]
fn two_makers_at_once_keep_each_others_pictures() -> Result<(), Failure> {
  let room = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("picture-store"),
  )?;
  let cache = room.join("cache");
  let one = room.join("one.ppm");
  let other = room.join("other.ppm");

  a_picture(&one)?;
  let bytes = check_a_picture(&cache, &one, &other)?;
  check_entries(&one, &other, &bytes)?;

  LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
    &room,
  ))?;

  Ok(())
}

#[cfg(test)]
fn check_a_picture(
  cache: &std::path::PathBuf,
  one: &std::path::PathBuf,
  other: &std::path::PathBuf,
) -> Result<Vec<u8>, Failure> {
  a_picture(other)?;

  let side = SIDE.0.to_string();
  let started: Vec<_> = [one, other]
    .into_iter()
    .map(|of| {
      let Ok(mut command) = command_for(MAKER);
      command
        .args([pictures::SIDE.spelling, &side])
        .arg(of)
        .env("XDG_CACHE_HOME", cache);

      alongside().run(&mut command)
    })
    .collect::<Result<_, _>>()?;

  for mut maker in started {
    let ended = LiveClock::run(maker.wait())?;

    assert!(ended.success(), "a maker failed");
  }

  let bytes = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(cache.join(APPLICATION).join("pictures")),
  )?;
  Ok(bytes)
}

#[cfg(test)]
fn check_entries(
  one: &std::path::PathBuf,
  other: &std::path::PathBuf,
  bytes: &[u8],
) -> Result<(), Failure> {
  let Ok(held) = pictures::read(bytes);
  let entries = held.ok_or("the store does not read")?;

  for of in [one, other] {
    let Ok(named) = pictures::key(&of.display().to_string(), SIDE);

    assert!(
      entries.contains_key(&named),
      "{} was written over by the other maker",
      of.display()
    );
  }

  Ok(())
}
