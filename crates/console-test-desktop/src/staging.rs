//! Every file the desktop reads, in one place, pointing at each other.
//!
//! The copy is shared rather than made. A stage is every program `[build]`
//! names, and in a debug build that is gigabytes of unstripped binary; written
//! out with `std::fs::copy` it was gigabytes off the disk and back onto it for
//! every session, and a laptop with a thousand of them left on it had thirty-six
//! gigabytes of stages no one had looked at. `FICLONE` is the same file with the
//! same path and its own inode, sharing the extents it came from until something
//! writes, so a stage costs what its names cost and the writing that follows
//! cannot reach `target/`. A filesystem that cannot share extents says so and
//! the bytes are copied as before.
//!
//! Reading is bounded the same way. What decides a staged file's mode is its
//! first four bytes, and asking for them used to read the whole file into memory
//! first -- every binary in the stage, one at a time, to look at four bytes.

use console_core_atomic_writes::LocalFiles;
use console_core_computer_concepts::Equality;
use console_core_directory_listing::Descend;
use console_core_external_programs::LocalPrograms;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::toward_zero_u32;
use console_manifest_engine::manifest::{Manifest, Section};
use console_manifest_engine::modes;
use console_manifest_migrations::USER;
use console_repository::RelativePath;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::nested::Wallpaper;
use crate::{Unnested, nested, root, screen, session, stage};

pub const ROOM: f64 = 0.9;

pub fn walk(root: &Path) -> Result<Vec<PathBuf>, Never> {
  console_core_directory_listing::LocalDirectories::run(console_core_directory_listing::files(
    root,
  ))
}

const HEAD: u32 = 4;
const MAX_COPY_BYTES: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shared {
  Extents,
  Bytes,
}

#[cfg_attr(
  dylint_lib = "explicit040_no_torn_write",
  allow(
    explicit040_no_torn_write,
    reason = "sharing extents is an ioctl between two descriptors and there is no rename over a name to do it with. What makes that safe is the stage rather than the write: a session directory is built whole and swept whole, and one that stopped halfway is named after a process that is gone, which is what `session::abandoned` removes before the next run stages anything"
  )
)]
fn clone_file(from: &Path, to: &Path) -> std::io::Result<Shared> {
  let (source, metadata) = crate::open_regular(from)?;
  let mut target = LocalFiles::run(console_core_atomic_writes::filesystem::open_staged_copy(to))?;

  match rustix::fs::ioctl_ficlone(&target, &source) {
    Ok(()) => Ok(Shared::Extents),
    Err(_a_filesystem_that_shares_nothing) => {
      let length = metadata.len();

      match length.cmp(&MAX_COPY_BYTES) {
        std::cmp::Ordering::Greater => {
          return Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge));
        }
        std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
      }

      let mut snapshot = std::io::Read::take(&source, length.min(MAX_COPY_BYTES));
      let copied = std::io::copy(&mut snapshot, &mut target)?;

      let after = console_core_atomic_writes::run_shared(
        console_core_atomic_writes::filesystem::file_metadata(),
        &source,
      )?;

      match (copied.cmp(&length), after.len().cmp(&length)) {
        (std::cmp::Ordering::Equal, std::cmp::Ordering::Equal) => {}
        (_, _) => {
          return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the staging source changed length while being copied",
          ));
        }
      }

      console_core_atomic_writes::run_shared(
        console_core_atomic_writes::filesystem::set_file_permissions(metadata.permissions()),
        &target,
      )?;

      Ok(Shared::Bytes)
    }
  }
}

fn head_of(at: &Path) -> std::io::Result<Vec<u8>> {
  LocalFiles::run(console_core_atomic_writes::read_prefix(at, HEAD))
}

fn copy_tree(root: &Path, into: &Path) -> std::io::Result<()> {
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(into))?;

  let Ok(mut listing) = console_core_directory_listing::LocalDirectories::run(
    console_core_directory_listing::recursive(root, |_| Descend::Into),
  );

  listing.try_for_each(|entry| {
    let source = entry.map_err(|unlisted| unlisted.fault)?;
    let inside = source.strip_prefix(root).map_err(std::io::Error::other)?;
    let child = RelativePath::new(inside).map_err(std::io::Error::other)?;
    let target = into.join(child);

    copied(&source, &target)
  })
}

fn copied(source: &Path, target: &Path) -> std::io::Result<()> {
  let metadata = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::link_metadata(source),
  )?;
  let kind = metadata.file_type();

  match (kind.is_symlink(), kind.is_dir(), kind.is_file()) {
    (true, _, _) => {
      let at = console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::read_link(source),
      )?;
      let removed = console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::remove_file(target),
      )
      .or_else(
        |fault| match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
          ::core::cmp::Ordering::Equal => Ok(()),
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
        },
      );
      removed?;

      console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::symbolic_link(at, target),
      )
    }
    (false, true, _) => LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
      target,
    )),
    (false, false, true) => {
      let _shared = clone_file(source, target)?;

      Ok(())
    }
    (false, false, false) => Err(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      format!(
        "{} is not a regular file, directory, or symbolic link",
        source.display()
      ),
    )),
  }
}

fn build_candidates() -> Result<Vec<(String, PathBuf)>, Never> {
  let beside = match std::env::current_exe() {
    Ok(at) => at.parent().map(Path::to_path_buf),
    Err(fault) => {
      console_core_logging::warn!("console-desktop: where this program is: {fault}");

      None
    }
  };

  let beside_3 = match beside {
    Some(beside_2) => beside_2,
    None => return Ok(Vec::new()),
  };

  let Ok(root) = root();

  let at = root.join(console_repository::MARK);
  let held = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(&at),
  ) {
    Ok(held) => held,
    Err(fault) => {
      console_core_logging::warn!("console-desktop: {}: {fault}", at.display());

      String::new()
    }
  };

  let manifest = match Manifest::read(&held) {
    Ok(manifest) => manifest,
    Err(fault) => {
      console_core_logging::warn!("console-desktop: {}: {fault}", at.display());

      Manifest::default()
    }
  };

  let Ok(named) = manifest.of(Section::Build);

  Ok(
    named
      .iter()
      .filter_map(|name| match RelativePath::new(Path::new(name)) {
        Ok(child) => Some((name.clone(), beside_3.join(child))),
        Err(fault) => {
          console_core_logging::warn!("console-desktop: build name: {fault}");

          None
        }
      })
      .collect(),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Here<'a>(&'a str);

fn rewrite_paths(said: &str, here: Here<'_>) -> Result<String, Never> {
  let here_2 = here.0;

  Ok(
    said
      .replace(
        &format!("/home/{USER}"),
        &format!("{here}/home", here = here_2),
      )
      .replace("/usr/local", &format!("{here}/usr/local", here = here_2))
      .replace("/usr/share", &format!("{here}/usr/share", here = here_2)),
  )
}

pub fn room_here(go: &console_screen::Screen) -> Result<Size<u32>, Never> {
  let monitors = match console_compositor::LocalCompositor::run(console_compositor::ask(
    console_compositor::Monitors,
  )) {
    Ok(monitors) => monitors,
    Err(_no_compositor_here) => {
      let Ok(pixels) = go.pixels();

      return Ok(pixels);
    }
  };

  let logical = |monitor: &console_compositor::Monitor| {
    let Ok(logical) = monitor.logical();

    logical
  };

  let largest = monitors.iter().filter_map(logical).fold(
    None,
    |so_far: Option<Size<u32>>, room| match so_far {
      Some(held) => Some(Size {
        width: held.width.max(room.width),
        height: held.height.max(room.height),
      }),
      None => Some(room),
    },
  );

  Ok(match largest {
    Some(room) => {
      let Ok(wide) = toward_zero_u32(f64::from(room.width) * ROOM);
      let Ok(tall) = toward_zero_u32(f64::from(room.height) * ROOM);

      Size {
        width: wide,
        height: tall,
      }
    }
    None => {
      let Ok(pixels) = go.pixels();

      pixels
    }
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
  Aloud,
  Quietly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
  Headless,
  InAWindow,
}

fn rewrite_staged(here: &Path, prefix: Here<'_>) -> Result<(), Unnested> {
  let Ok(staged) = walk(here);

  for path in staged {
    let was = match LocalFiles::run(console_core_atomic_writes::read_text(&path)) {
      Ok(text) => text,
      Err(_not_text) => continue,
    };
    let Ok(now) = rewrite_paths(&was, prefix);

    match Equality::from(now == was) {
      Equality::Equal => {}
      Equality::Unequal => {
        let stored = LocalFiles::run(console_core_atomic_writes::whole(&path, now.as_bytes()));
        stored.map_err(|fault| Unnested::Unwritten("a staged file", fault))?;
      }
    }
  }

  Ok(())
}

fn copy_programs(here: &Path) -> Result<(), Unnested> {
  let Ok(programs) = build_candidates();
  let bin = here.join("usr/local/bin");
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(&bin))
    .map_err(|fault| Unnested::Staging("the stage's bin directory", fault))?;

  for (name, at) in programs {
    let child = RelativePath::new(Path::new(&name))
      .map_err(|fault| Unnested::Read(at.clone(), std::io::Error::other(fault)))?;
    let destination = bin.join(child);

    match clone_file(&at, &destination) {
      Ok(_) => {}
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => continue,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          return Err(Unnested::Read(at, fault));
        }
      },
    }
  }

  Ok(())
}

fn set_staged_modes(here: &Path) -> Result<(), Unnested> {
  use console_core_filesystem_contract::{LinkResolution, open_nonblocking_read};
  use console_operating_system_linux::files::LocalFileDescriptors;

  let Ok(staged) = walk(here);

  for path in staged {
    let metadata = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::link_metadata(&path),
    )
    .map_err(|fault| Unnested::Read(path.clone(), fault))?;

    let head = match rustix::fs::FileType::from_raw_mode(metadata.mode()) {
      rustix::fs::FileType::Symlink => continue,
      rustix::fs::FileType::RegularFile
      | rustix::fs::FileType::Directory
      | rustix::fs::FileType::Fifo
      | rustix::fs::FileType::Socket
      | rustix::fs::FileType::CharacterDevice
      | rustix::fs::FileType::BlockDevice
      | rustix::fs::FileType::Unknown => {
        let contents = head_of(&path).map_err(|fault| Unnested::Read(path.clone(), fault))?;
        contents
      }
    };
    let live = match path.strip_prefix(here) {
      Ok(under) => under.display().to_string(),
      Err(_outside_the_stage) => path.display().to_string(),
    };
    let Ok(mode) = modes::of(&format!("/{live}"), &head);
    let file = LocalFileDescriptors::run(open_nonblocking_read(
      &path,
      LinkResolution::RefuseFinalLink,
    ))
    .map_err(|fault| Unnested::Read(path.clone(), fault))?;
    let changed = console_core_atomic_writes::run_shared(
      console_core_atomic_writes::filesystem::set_file_permissions(
        std::fs::Permissions::from_mode(mode),
      ),
      &file,
    );
    changed.map_err(|fault| Unnested::Staging("setting the mode of a staged file", fault))?;
  }

  Ok(())
}

#[derive(Clone, Copy)]
pub enum Services {
  Desktop,
  Panel,
}

pub fn stage_desktop(
  told: Verbosity,
  headless: Screen,
  wallpaper: Wallpaper,
  services: Services,
) -> Result<PathBuf, Unnested> {
  let here = stage()?;
  let Ok(()) = session::swept();

  let fault = |what: &'static str| move |error: std::io::Error| Unnested::Staging(what, error);
  let unwritten = |what: &'static str| {
    move |error: console_core_atomic_writes::Unwritten| Unnested::Unwritten(what, error)
  };
  session::remove_tree(&here).map_err(fault("clearing the stage"))?;
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    &here,
  ))
  .map_err(fault("the stage"))?;
  let Ok(root) = root();

  let files = root.join("files");
  copy_tree(&files.join("home/@user@"), &here.join("home")).map_err(fault("the home"))?;
  copy_tree(&files.join("usr"), &here.join("usr")).map_err(fault("the system"))?;

  let said_here = here.display().to_string();
  rewrite_staged(&here, Here(&said_here))?;
  copy_programs(&here)?;

  let start = here.join("usr/local/bin").join(nested::START);

  match services {
    Services::Desktop => {
      let unit = root.join(nested::UNIT);
      let held = console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::read_text(&unit),
      )
      .map_err(fault("the keyboard's unit"))?;
      let Ok(started_by) = nested::started_by(&held);
      let keyboard = started_by.ok_or_else(|| Unnested::NoExecStart(unit.clone()))?;
      let Ok(keyboard_2) = rewrite_paths(&keyboard, Here(&said_here));
      LocalFiles::run(console_core_atomic_writes::whole(
        &start.with_file_name(nested::KEYBOARD),
        keyboard_2.as_bytes(),
      ))
      .map_err(unwritten("the staged keyboard command"))?;
    }
    Services::Panel => {}
  }

  set_staged_modes(&here)?;

  match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(&start),
  ) {
    Ok(()) => {}
    Err(error) => match error.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => {}
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(fault("removing the installed session-start copy")(error));
      }
    },
  }

  let executable = std::env::current_exe().map_err(fault("finding console-desktop"))?;
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::symbolic_link(executable, &start),
  )
  .map_err(fault("linking the staged session-start"))?;

  let go = screen()?;
  let Ok(ours) = console_core_places::Base::Configuration.application_under(&here.join("home"));

  let device_configuration = ours.join("hypr/hyprland.lua");
  let at_scale = match headless {
    Screen::Headless => go.scale,
    Screen::InAWindow => {
      let Ok(room) = room_here(&go);
      let Ok(cut) = go.cut_to(room);

      match (told, (cut - go.scale).abs().partial_cmp(&f64::EPSILON)) {
        (Verbosity::Aloud, Some(core::cmp::Ordering::Greater)) => {
          let Ok(pixels) = go.pixels();
          let (wide, tall) = (pixels.width, pixels.height);

          console_core_logging::warn!(
            "this screen cannot hold {wide}x{tall}, so the window is at a scale of \
                         {cut:.2} rather than the device's {}",
            go.scale
          );
        }
        _ => {}
      }

      cut
    }
  };
  let said = match headless {
    Screen::Headless => {
      let Ok(said) = nested::headless(&go);

      said
    }
    Screen::InAWindow => {
      let Ok(said) = nested::in_a_window(&go, nested::Scale(at_scale));

      said
    }
  };
  let configuration = ours.join("hypr/nested.lua");
  let Ok(nested) = nested::configuration(
    nested::Names {
      screen: &said,
      device: &device_configuration.display().to_string(),
    },
    wallpaper,
  );

  LocalFiles::run(console_core_atomic_writes::whole(
    &configuration,
    nested.as_bytes(),
  ))
  .map_err(unwritten("the nested config"))?;

  match told {
    Verbosity::Aloud => println!("staged in {}", here.display()),
    Verbosity::Quietly => {}
  }

  Ok(configuration)
}

pub fn environment() -> Result<Vec<(String, String)>, Unnested> {
  let here = stage()?;

  let display = |path: PathBuf| path.display().to_string();
  let Ok(said) = LocalPrograms::run(console_core_external_programs::path());

  let path = match said {
    Some(path) => path,
    None => String::new(),
  };

  Ok(vec![
    (String::from("HOME"), display(here.join("home"))),
    (
      String::from("PATH"),
      format!("{}:{path}", display(here.join("usr/local/bin"))),
    ),
    (
      String::from("XDG_CACHE_HOME"),
      display(here.join("home/.cache")),
    ),
    (
      String::from("XDG_CONFIG_HOME"),
      display(here.join("home/.config")),
    ),
    (
      String::from("XDG_DATA_DIRS"),
      format!(
        "{}:/usr/local/share:/usr/share",
        display(here.join("usr/share"))
      ),
    ),
    (
      String::from("XDG_DATA_HOME"),
      display(here.join("home/.local/share")),
    ),
    (
      String::from("XDG_STATE_HOME"),
      display(here.join("home/.local/state")),
    ),
  ])
}

#[cfg(test)]
mod tests {
  use super::*;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn the_stage_starts_the_keyboard_the_unit_starts_and_from_inside_the_stage()
  -> Result<(), Failure> {
    let root = root()?;
    let held = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(root.join(nested::UNIT)),
    )?;
    let unit = nested::started_by(&held)?;
    let started = unit.ok_or("the keyboard's unit starts nothing")?;
    let Ok(said) = rewrite_paths(&started, Here("/s"));
    let words: Vec<_> = said.split_whitespace().collect();

    assert_eq!(words.first(), Some(&"/s/usr/local/bin/console-keyboard"));
    assert_eq!(words.len(), started.split_whitespace().count());
    assert!(words.iter().all(|word| !word.starts_with("/usr/local/")));

    Ok(())
  }

  #[test]
  fn a_unit_that_starts_nothing_absolute_is_not_a_keyboard_the_stage_can_raise() {
    assert_eq!(
      nested::started_by("[Service]\nExecStart=console-keyboard\n"),
      Ok(None)
    );
    assert_eq!(
      nested::started_by("[Service]\nExecStart=/usr/local/bin/console-keyboard -l x\n"),
      Ok(Some("/usr/local/bin/console-keyboard -l x".to_string()))
    );
  }

  #[test]
  fn every_absolute_path_points_back_into_the_stage() {
    let said = rewrite_paths(
      "url(/usr/share/backgrounds/console.webp)\n/home/@user@/.cache",
      Here("/s"),
    );

    assert_eq!(
      said,
      Ok("url(/s/usr/share/backgrounds/console.webp)\n/s/home/.cache".to_string())
    );
  }

  #[test]
  fn the_programs_the_device_builds_are_staged_too() -> Result<(), Failure> {
    let root = root()?;
    let held = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(root.join("desktop.conf")),
    )?;
    let manifest = Manifest::read(&held)?;
    let Ok(built) = manifest.of(Section::Build);

    assert!(built.contains(&"launcher".to_string()));

    Ok(())
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit040_no_torn_write",
    allow(
      explicit040_no_torn_write,
      reason = "a write in place is what is being asked about: a rename would give the staged copy a new file and prove nothing about the clone"
    )
  )]
  fn a_staged_file_cannot_reach_the_one_it_came_from() -> Result<(), Failure> {
    let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("cloning"),
    )?;

    let from = here.join("built");
    let to = here.join("staged");
    LocalFiles::run(console_core_atomic_writes::whole(
      &from,
      b"the program as it was built",
    ))?;

    let shared = clone_file(&from, &to)?;
    let staged = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(&to),
    )?;

    assert_eq!(
      staged,
      b"the program as it was built".to_vec(),
      "the staged copy is not what it came from"
    );

    let mut copy = LocalFiles::run(console_core_atomic_writes::filesystem::open_staged_copy(
      &to,
    ))?;
    std::io::Write::write_all(&mut copy, b"and what the stage did to it")?;

    let built = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(&from),
    )?;

    assert_eq!(
      built,
      b"the program as it was built".to_vec(),
      "a write into the stage reached the build it was cloned from"
    );

    session::remove_tree(&here)?;

    match shared {
      Shared::Extents => {}
      Shared::Bytes => eprintln!(
        "the tree is on a filesystem that cannot share extents, so every stage \
                 costs what it copies"
      ),
    }

    Ok(())
  }

  #[test]
  fn a_symlink_at_the_destination_cannot_change_its_target() -> Result<(), Failure> {
    let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("clone-symlink"),
    )?;
    let source = here.join("source");
    let outside = here.join("outside");
    let destination = here.join("destination");

    LocalFiles::run(console_core_atomic_writes::whole(&source, b"new contents"))?;
    LocalFiles::run(console_core_atomic_writes::whole(&outside, b"keep this"))?;
    LocalFiles::run(console_core_atomic_writes::filesystem::symbolic_link(
      &outside,
      &destination,
    ))?;

    let attempted = clone_file(&source, &destination);
    let retained = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(&outside),
    )?;

    session::remove_tree(&here)?;

    match attempted {
      Ok(shared) => {
        return Err(Box::from(format!(
          "the clone followed the symlink: {shared:?}"
        )));
      }
      Err(fault) => assert_eq!(
        fault.raw_os_error(),
        Some(rustix::io::Errno::LOOP.raw_os_error())
      ),
    }

    assert_eq!(retained, b"keep this");

    Ok(())
  }

  #[test]
  fn a_mode_is_decided_by_four_bytes_and_reads_four_bytes() -> Result<(), Failure> {
    let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("head"),
    )?;
    let at = here.join("script");

    LocalFiles::run(console_core_atomic_writes::whole(
      &at,
      b"#!/bin/sh\nand a great deal more after it\n",
    ))?;

    let head = head_of(&at)?;

    assert_eq!(head, b"#!/b".to_vec());

    let short = here.join("short");

    LocalFiles::run(console_core_atomic_writes::whole(&short, b"ab"))?;

    let head_2 = head_of(&short)?;

    assert_eq!(head_2, b"ab".to_vec());

    session::remove_tree(&here)?;

    Ok(())
  }

  #[test]
  fn a_session_is_told_the_stage_is_the_whole_system() -> Result<(), Failure> {
    let environment = environment()?;
    let named: Vec<String> = environment.into_iter().map(|(name, _)| name).collect();
    let mut ordered = named.clone();

    ordered.sort();

    assert_eq!(named, ordered, "the environment is not in order");

    Ok(())
  }
}
