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

use console_operating_system_atomic_writes::{LocalFiles, Stored};
use console_core_computer_concepts::Equality;
use console_operating_system_directory_listing::Descend;
use console_device_external_programs::LocalPrograms;
use console_core_geometry::Size;
use console_device_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_core_never::Never;
use console_core_number_conversion::toward_zero_u32;
use console_device_locations::{Base, LocalPlaces};
use console_manifest_records::manifest::{Manifest, Section};
use console_manifest_records::modes;
use console_manifest_migrations::USER;
use console_operating_system_relative_paths::RelativePath;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::nested::Wallpaper;
use crate::{Unnested, nested, root, screen, session, stage};

pub const ROOM: f64 = 0.9;

pub fn walk(root: &Path) -> Result<Vec<PathBuf>, Never> {
  console_operating_system_directory_listing::LocalDirectories::run(console_operating_system_directory_listing::files(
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

fn clone_file(from: &Path, to: &Path) -> std::io::Result<Shared> {
  let (source, metadata) = crate::open_regular(from)?;
  let mut target = LocalFiles::run(console_operating_system_atomic_writes::filesystem::open_staged_copy(to))?;

  match console_operating_system::files::transactions::clone_extents(&target, &source) {
    Ok(()) => Ok(Shared::Extents),
    Err(_sharing) => copy_bytes(&source, &mut target, &metadata),
  }
}

fn copy_bytes(
  source: &std::fs::File,
  target: &mut std::fs::File,
  metadata: &std::fs::Metadata,
) -> std::io::Result<Shared> {
  let length = metadata.len();

  match length.cmp(&MAX_COPY_BYTES) {
    std::cmp::Ordering::Greater => Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge)),
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
      write_snapshot(source, target, metadata, length)
    }
  }
}

fn write_snapshot(
  source: &std::fs::File,
  target: &mut std::fs::File,
  metadata: &std::fs::Metadata,
  length: u64,
) -> std::io::Result<Shared> {
  let mut snapshot = std::io::Read::take(source, length.min(MAX_COPY_BYTES));
  let copied = std::io::copy(&mut snapshot, target)?;
  let after = console_operating_system_atomic_writes::run_shared(
    console_operating_system_atomic_writes::filesystem::file_metadata(),
    source,
  )?;

  kept_copy(target, metadata, copied, &after)
}

fn kept_copy(
  target: &std::fs::File,
  metadata: &std::fs::Metadata,
  copied: u64,
  after: &std::fs::Metadata,
) -> std::io::Result<Shared> {
  let length = metadata.len();

  match (copied.cmp(&length), after.len().cmp(&length)) {
    (std::cmp::Ordering::Equal, std::cmp::Ordering::Equal) => {
      let () = console_operating_system_atomic_writes::run_shared(
        console_operating_system_atomic_writes::filesystem::set_file_permissions(metadata.permissions()),
        target,
      )?;

      Ok(Shared::Bytes)
    }
    (_, _) => Err(std::io::Error::new(
      std::io::ErrorKind::InvalidData,
      "the staging source changed length while being copied",
    )),
  }
}

fn head_of(at: &Path) -> std::io::Result<Vec<u8>> {
  LocalFiles::run(console_operating_system_atomic_writes::read_prefix(at, HEAD))
}

fn copy_tree(root: &Path, into: &Path) -> std::io::Result<()> {
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(into))?;

  let Ok(mut listing) = console_operating_system_directory_listing::LocalDirectories::run(
    console_operating_system_directory_listing::recursive(root, |_| Descend::Into),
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
  let metadata = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(source),
  )?;

  place(source, target, metadata.file_type())
}

fn place(source: &Path, target: &Path, kind: std::fs::FileType) -> std::io::Result<()> {
  match (kind.is_symlink(), kind.is_dir(), kind.is_file()) {
    (true, _, _) => link_over(source, target),
    (false, true, _) => LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
      target,
    )),
    (false, false, true) => cloned_file(source, target),
    (false, false, false) => Err(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      format!(
        "{} is not a regular file, directory, or symbolic link",
        source.display()
      ),
    )),
  }
}

fn link_over(source: &Path, target: &Path) -> std::io::Result<()> {
  let at = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_link(source),
  )?;
  let removed = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_file(target),
  )
  .or_else(absent);
  let () = removed?;

  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::symbolic_link(at, target),
  )
}

fn absent(fault: std::io::Error) -> std::io::Result<()> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    ::core::cmp::Ordering::Equal => Ok(()),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
  }
}

fn cloned_file(source: &Path, target: &Path) -> std::io::Result<()> {
  let _shared = clone_file(source, target)?;

  Ok(())
}

fn copy_theme(home: &Path) -> Result<(), Unnested> {
  let Ok(live) = LocalPlaces::run(Base::Configuration.ours());
  let from = match live {
    Some(directory) => directory.join("color-theme"),
    None => return Ok(()),
  };
  let Ok(stored) = LocalFiles::run(console_operating_system_atomic_writes::read(&from));

  match stored {
    Stored::Text(written) => {
      let Ok(ours) = Base::Configuration.application_under(home);
      let into = ours.join("color-theme");

      LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
        &into,
        written.as_bytes(),
      ))
      .map_err(|fault| Unnested::Unwritten("the staged theme", fault))
    }
    Stored::Absent => Ok(()),
    Stored::Failed(fault) => Err(Unnested::Read(from, std::io::Error::other(fault))),
  }
}

fn build_candidates() -> Result<Vec<(String, PathBuf)>, Never> {
  let Ok(beside) = built_beside();

  match beside {
    Some(directory) => candidates_in(directory),
    None => Ok(Vec::new()),
  }
}

fn built_beside() -> Result<Option<PathBuf>, Never> {
  Ok(match LocalInternalPrograms.current_executable() {
    Ok(at) => at.parent().map(Path::to_path_buf),
    Err(cause) => {
      console_core_logging::warn!("console-desktop: where this program is: {cause}");

      None
    }
  })
}

fn candidates_in(beside: PathBuf) -> Result<Vec<(String, PathBuf)>, Never> {
  let Ok(root) = root();
  let at = root.join(console_repository::MARK);
  let held = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(&at),
  ) {
    Ok(held) => held,
    Err(cause) => {
      console_core_logging::warn!("console-desktop: {}: {cause}", at.display());

      String::new()
    }
  };
  let Ok(manifest) = read_manifest(&at, &held);
  let Ok(named) = manifest.of(Section::Build);

  Ok(
    named
      .iter()
      .flat_map(|name| {
        let Ok(candidate) = one_candidate(&beside, name);
        candidate
      })
      .collect(),
  )
}

fn read_manifest(at: &Path, held: &str) -> Result<Manifest, Never> {
  Ok(match Manifest::read(held) {
    Ok(manifest) => manifest,
    Err(cause) => {
      console_core_logging::warn!("console-desktop: {}: {cause}", at.display());

      Manifest::default()
    }
  })
}

#[must_use]
fn one_candidate(beside: &Path, name: &str) -> Result<Option<(String, PathBuf)>, Never> {
  Ok(match RelativePath::new(Path::new(name)) {
    Ok(child) => Some((name.to_owned(), beside.join(child))),
    Err(cause) => {
      console_core_logging::warn!("console-desktop: build name: {cause}");

      None
    }
  })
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

pub fn room_here(go: &console_device_screen::Screen) -> Result<Size<u32>, Never> {
  match console_compositor::LocalCompositor::run(console_compositor::ask(
    console_compositor::Monitors,
  )) {
    Ok(monitors) => largest_room(go, &monitors),
    Err(_no_compositor_here) => {
      let Ok(pixels) = go.pixels();

      Ok(pixels)
    }
  }
}

fn largest_room(
  go: &console_device_screen::Screen,
  monitors: &[console_compositor::Monitor],
) -> Result<Size<u32>, Never> {
  let logical = |monitor: &console_compositor::Monitor| {
    let Ok(logical) = monitor.logical();

    logical
  };
  let largest = monitors
    .iter()
    .flat_map(logical)
    .fold(None, |so_far, room| {
      let Ok(next) = wider(so_far, room);

      next
    });

  match largest {
    Some(room) => scaled(room),
    None => {
      let Ok(pixels) = go.pixels();

      Ok(pixels)
    }
  }
}

fn wider(so_far: Option<Size<u32>>, room: Size<u32>) -> Result<Option<Size<u32>>, Never> {
  Ok(match so_far {
    Some(held) => Some(Size {
      width: held.width.max(room.width),
      height: held.height.max(room.height),
    }),
    None => Some(room),
  })
}

fn scaled(room: Size<u32>) -> Result<Size<u32>, Never> {
  let Ok(wide) = toward_zero_u32(f64::from(room.width) * ROOM);
  let Ok(tall) = toward_zero_u32(f64::from(room.height) * ROOM);

  Ok(Size {
    width: wide,
    height: tall,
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
    let () = rewrite_one(&path, prefix)?;
  }

  Ok(())
}

fn rewrite_one(path: &Path, prefix: Here<'_>) -> Result<(), Unnested> {
  let was = match LocalFiles::run(console_operating_system_atomic_writes::read_text(path)) {
    Ok(text) => text,
    Err(_not_text) => return Ok(()),
  };
  let Ok(now) = rewrite_paths(&was, prefix);

  match Equality::from(now == was) {
    Equality::Equal => Ok(()),
    Equality::Unequal => store_rewritten(path, &now),
  }
}

fn store_rewritten(path: &Path, now: &str) -> Result<(), Unnested> {
  LocalFiles::run(console_operating_system_atomic_writes::whole(path, now.as_bytes()))
    .map_err(|cause| Unnested::Unwritten("a staged file", cause))
}

fn copy_programs(here: &Path) -> Result<(), Unnested> {
  let Ok(programs) = build_candidates();
  let bin = here.join("usr/local/bin");
  let () = LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(&bin))
    .map_err(|cause| Unnested::Staging("the stage's bin directory", cause))?;

  copy_each(&bin, programs)
}

fn copy_each(bin: &Path, programs: Vec<(String, PathBuf)>) -> Result<(), Unnested> {
  for (name, at) in programs {
    let () = copy_program(bin, &name, at)?;
  }

  Ok(())
}

fn copy_program(bin: &Path, name: &str, at: PathBuf) -> Result<(), Unnested> {
  let child = RelativePath::new(Path::new(name))
    .map_err(|cause| Unnested::Read(at.clone(), std::io::Error::other(cause)))?;
  let destination = bin.join(child);

  match clone_file(&at, &destination) {
    Ok(_) => Ok(()),
    Err(cause) => missing_program(at, cause),
  }
}

fn missing_program(at: PathBuf, cause: std::io::Error) -> Result<(), Unnested> {
  match cause.kind().cmp(&std::io::ErrorKind::NotFound) {
    ::core::cmp::Ordering::Equal => Ok(()),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      Err(Unnested::Read(at, cause))
    }
  }
}

fn set_staged_modes(here: &Path) -> Result<(), Unnested> {
  let Ok(staged) = walk(here);

  for path in staged {
    let () = mode_of(here, path)?;
  }

  Ok(())
}

fn mode_of(here: &Path, path: PathBuf) -> Result<(), Unnested> {
  let metadata = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(&path),
  )
  .map_err(|cause| Unnested::Read(path.clone(), cause))?;

  match Equality::from(metadata.file_type().is_symlink()) {
    Equality::Equal => Ok(()),
    Equality::Unequal => set_mode(here, &path),
  }
}

fn set_mode(here: &Path, path: &Path) -> Result<(), Unnested> {
  let head = head_of(path).map_err(|cause| Unnested::Read(path.to_path_buf(), cause))?;
  let live = match path.strip_prefix(here) {
    Ok(under) => under.display().to_string(),
    Err(_outside_the_stage) => path.display().to_string(),
  };
  let Ok(mode) = modes::of(&format!("/{live}"), &head);

  apply_mode(path, mode)
}

fn apply_mode(path: &Path, mode: u32) -> Result<(), Unnested> {
  use console_core_filesystem_contract::{LinkResolution, open_nonblocking_read};
  use console_operating_system::files::LocalFileDescriptors;

  let file =
    LocalFileDescriptors::run(open_nonblocking_read(path, LinkResolution::RefuseFinalLink))
      .map_err(|cause| Unnested::Read(path.to_path_buf(), cause))?;

  console_operating_system_atomic_writes::run_shared(
    console_operating_system_atomic_writes::filesystem::set_file_permissions(
      std::fs::Permissions::from_mode(mode),
    ),
    &file,
  )
  .map_err(|cause| Unnested::Staging("setting the mode of a staged file", cause))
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
  let here = prepare_stage()?;
  let said_here = here.display().to_string();
  let () = fill_stage(&here, &said_here)?;
  let () = wear_and_serve(&here, &said_here, services)?;

  write_nested(&here, told, headless, wallpaper)
}

fn prepare_stage() -> Result<PathBuf, Unnested> {
  let here = stage()?;
  let Ok(()) = session::swept();
  let () = session::remove_tree(&here)
    .map_err(|error| Unnested::Staging("clearing the stage", error))?;
  let () = LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
    &here,
  ))
  .map_err(|error| Unnested::Staging("the stage", error))?;

  Ok(here)
}

fn fill_stage(here: &Path, said_here: &str) -> Result<(), Unnested> {
  let Ok(root) = root();
  let files = root.join("files");
  let () = copy_tree(&files.join("home/@user@"), &here.join("home"))
    .map_err(|error| Unnested::Staging("the home", error))?;
  let () = copy_tree(&files.join("usr"), &here.join("usr"))
    .map_err(|error| Unnested::Staging("the system", error))?;
  let () = copy_theme(&here.join("home"))?;
  let () = rewrite_staged(here, Here(said_here))?;

  copy_programs(here)
}

fn wear_and_serve(here: &Path, said_here: &str, services: Services) -> Result<(), Unnested> {
  let () = wear_stage(here)?;
  let () = stage_services(here, said_here, services)?;
  let () = set_staged_modes(here)?;

  link_start(here)
}

fn wear_stage(here: &Path) -> Result<(), Unnested> {
  match console_operating_system_palette::wear::onto(&here.join("home"), here) {
    Ok(()) => Ok(()),
    Err(wearing) => Err(Unnested::Wearing(wearing)),
  }
}

fn stage_services(here: &Path, said_here: &str, services: Services) -> Result<(), Unnested> {
  match services {
    Services::Desktop => stage_keyboard(here, said_here),
    Services::Panel => Ok(()),
  }
}

fn stage_keyboard(here: &Path, said_here: &str) -> Result<(), Unnested> {
  let Ok(root) = root();
  let unit = root.join(nested::UNIT);
  let held = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(&unit),
  )
  .map_err(|error| Unnested::Staging("the keyboard's unit", error))?;
  let Ok(started_by) = nested::started_by(&held);
  let keyboard = started_by.ok_or_else(|| Unnested::NoExecStart(unit.clone()))?;

  write_keyboard(here, Here(said_here), &keyboard)
}

fn write_keyboard(here: &Path, said_here: Here<'_>, keyboard: &str) -> Result<(), Unnested> {
  let Ok(rewritten) = rewrite_paths(keyboard, said_here);
  let start = here.join("usr/local/bin").join(nested::START);

  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &start.with_file_name(nested::KEYBOARD),
    rewritten.as_bytes(),
  ))
  .map_err(|error| Unnested::Unwritten("the staged keyboard command", error))
}

fn link_start(here: &Path) -> Result<(), Unnested> {
  let start = here.join("usr/local/bin").join(nested::START);
  let () = remove_installed(&start)?;
  let executable = LocalInternalPrograms
    .current_executable()
    .map_err(|error| Unnested::Staging("finding console-desktop", error))?;

  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::symbolic_link(executable, &start),
  )
  .map_err(|error| Unnested::Staging("linking the staged session-start", error))
}

fn remove_installed(start: &Path) -> Result<(), Unnested> {
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_file(start),
  ) {
    Ok(()) => Ok(()),
    Err(error) => missing_start(error),
  }
}

fn missing_start(error: std::io::Error) -> Result<(), Unnested> {
  match error.kind().cmp(&std::io::ErrorKind::NotFound) {
    ::core::cmp::Ordering::Equal => Ok(()),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(Unnested::Staging(
      "removing the installed session-start copy",
      error,
    )),
  }
}

fn write_nested(
  here: &Path,
  told: Verbosity,
  headless: Screen,
  wallpaper: Wallpaper,
) -> Result<PathBuf, Unnested> {
  let go = screen()?;
  let Ok(ours) = console_device_locations::Base::Configuration.application_under(&here.join("home"));
  let Ok(at_scale) = window_scale(told, headless, &go);
  let Ok(said) = screen_line(headless, &go, at_scale);

  store_nested(&ours, &said, wallpaper, told, here)
}

fn window_scale(
  told: Verbosity,
  headless: Screen,
  go: &console_device_screen::Screen,
) -> Result<nested::Scale, Never> {
  match headless {
    Screen::Headless => Ok(nested::Scale(go.scale)),
    Screen::InAWindow => window_cut(told, go),
  }
}

fn window_cut(told: Verbosity, go: &console_device_screen::Screen) -> Result<nested::Scale, Never> {
  let Ok(room) = room_here(go);
  let Ok(cut) = go.cut_to(room);
  let Ok(()) = warn_scale(told, go, nested::Scale(cut));

  Ok(nested::Scale(cut))
}

fn warn_scale(
  told: Verbosity,
  go: &console_device_screen::Screen,
  nested::Scale(cut): nested::Scale,
) -> Result<(), Never> {
  match (told, (cut - go.scale).abs().partial_cmp(&f64::EPSILON)) {
    (Verbosity::Aloud, Some(core::cmp::Ordering::Greater)) => {
      let Ok(pixels) = go.pixels();
      let (wide, tall) = (pixels.width, pixels.height);

      console_core_logging::warn!(
        "this screen cannot hold {wide}x{tall}, so the window is at a scale of \
                         {cut:.2} rather than the device's {}",
        go.scale
      );

      Ok(())
    }
    (
      Verbosity::Aloud,
      Some(core::cmp::Ordering::Less) | Some(core::cmp::Ordering::Equal) | None,
    )
    | (Verbosity::Quietly, _) => Ok(()),
  }
}

fn screen_line(
  headless: Screen,
  go: &console_device_screen::Screen,
  at_scale: nested::Scale,
) -> Result<String, Never> {
  match headless {
    Screen::Headless => nested::headless(go),
    Screen::InAWindow => nested::in_a_window(go, at_scale),
  }
}

fn store_nested(
  ours: &Path,
  said: &str,
  wallpaper: Wallpaper,
  told: Verbosity,
  here: &Path,
) -> Result<PathBuf, Unnested> {
  let device_configuration = ours.join("hypr/hyprland.lua");
  let configuration = ours.join("hypr/nested.lua");
  let Ok(nested) = nested::configuration(
    nested::Names {
      screen: said,
      device: &device_configuration.display().to_string(),
    },
    wallpaper,
  );
  let () = LocalFiles::run(console_operating_system_atomic_writes::whole(
    &configuration,
    nested.as_bytes(),
  ))
  .map_err(|error| Unnested::Unwritten("the nested config", error))?;

  match told {
    Verbosity::Aloud => println!("staged in {}", here.display()),
    Verbosity::Quietly => {}
  }

  Ok(configuration)
}

pub fn environment() -> Result<Vec<(String, String)>, Unnested> {
  let here = stage()?;

  let display = |path: PathBuf| path.display().to_string();
  let Ok(said) = LocalPrograms::run(console_device_external_programs::path());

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
    let held = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(root.join(nested::UNIT)),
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
    let held = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(root.join("desktop.conf")),
    )?;
    let manifest = Manifest::read(&held)?;
    let Ok(built) = manifest.of(Section::Build);

    assert!(built.contains(&"launcher".to_string()));

    Ok(())
  }

  #[test]
  fn a_staged_file_cannot_reach_the_one_it_came_from() -> Result<(), Failure> {
    let (here, from, to, shared) = staged_clone()?;
    let () = changed_only_the_stage(&from, &to)?;
    let () = session::remove_tree(&here)?;

    report_shared(shared)
  }

  fn staged_clone() -> Result<(PathBuf, PathBuf, PathBuf, Shared), Failure> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("cloning"),
    )?;
    let from = here.join("built");
    let to = here.join("staged");
    let () = LocalFiles::run(console_operating_system_atomic_writes::whole(
      &from,
      b"the program as it was built",
    ))?;
    let shared = clone_file(&from, &to)?;
    let staged = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(&to),
    )?;

    assert_eq!(
      staged,
      b"the program as it was built".to_vec(),
      "the staged copy is not what it came from"
    );

    Ok((here, from, to, shared))
  }

  fn changed_only_the_stage(from: &Path, to: &Path) -> Result<(), Failure> {
    let mut copy = LocalFiles::run(console_operating_system_atomic_writes::filesystem::open_staged_copy(to))?;
    let () = std::io::Write::write_all(&mut copy, b"and what the stage did to it")?;
    let built = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(from),
    )?;

    assert_eq!(
      built,
      b"the program as it was built".to_vec(),
      "a write into the stage reached the build it was cloned from"
    );

    Ok(())
  }

  fn report_shared(shared: Shared) -> Result<(), Failure> {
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
    let (here, retained, attempted) = linked_clone()?;
    let () = session::remove_tree(&here)?;

    refused(attempted, retained)
  }

  fn linked_clone() -> Result<(PathBuf, Vec<u8>, std::io::Result<Shared>), Failure> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("clone-symlink"),
    )?;
    let (source, outside, destination) = plant_link(&here)?;
    let attempted = clone_file(&source, &destination);
    let retained = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(&outside),
    )?;

    Ok((here, retained, attempted))
  }

  fn plant_link(here: &Path) -> Result<(PathBuf, PathBuf, PathBuf), Failure> {
    let source = here.join("source");
    let outside = here.join("outside");
    let destination = here.join("destination");
    let () = LocalFiles::run(console_operating_system_atomic_writes::whole(&source, b"new contents"))?;
    let () = LocalFiles::run(console_operating_system_atomic_writes::whole(&outside, b"keep this"))?;
    let () = LocalFiles::run(console_operating_system_atomic_writes::filesystem::symbolic_link(
      &outside,
      &destination,
    ))?;

    Ok((source, outside, destination))
  }

  fn refused(attempted: std::io::Result<Shared>, retained: Vec<u8>) -> Result<(), Failure> {
    match attempted {
      Ok(shared) => Err(Box::from(format!(
        "the clone followed the symlink: {shared:?}"
      ))),
      Err(cause) => {
        use console_operating_system::files::transactions::PathFailure;
        assert!(matches!(
          PathFailure::from(&cause),
          PathFailure::SymlinkLoop
        ));
        assert_eq!(retained, b"keep this");

        Ok(())
      }
    }
  }

  #[test]
  fn a_mode_is_decided_by_four_bytes_and_reads_four_bytes() -> Result<(), Failure> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("head"),
    )?;
    let () = long_head(&here)?;
    let () = short_head(&here)?;
    let () = session::remove_tree(&here)?;

    Ok(())
  }

  fn long_head(here: &Path) -> Result<(), Failure> {
    let at = here.join("script");
    let () = LocalFiles::run(console_operating_system_atomic_writes::whole(
      &at,
      b"#!/bin/sh\nand a great deal more after it\n",
    ))?;
    let head = head_of(&at)?;

    assert_eq!(head, b"#!/b".to_vec());

    Ok(())
  }

  fn short_head(here: &Path) -> Result<(), Failure> {
    let short = here.join("short");
    let () = LocalFiles::run(console_operating_system_atomic_writes::whole(&short, b"ab"))?;
    let head = head_of(&short)?;

    assert_eq!(head, b"ab".to_vec());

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
