//! A local selection is a path, not permission to follow links. Revalidate
//! on open and use exclusive creation for a new name.
use super::{Effect, Entry, Failure, ItemKind, Mode, Picker, Refused, Request, Visibility};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_color::Oklch;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Font, Shape, Text, Weight};

#[must_use]
fn check_folder<P: FileSystem>(folder: &Path) -> impl Effect<(), io::Error, P> {
  move |files: &mut P| {
    let resolved = filesystem::canonicalize(folder).run(files)?;
    let Ok(visibility) = Visibility::of(folder.as_os_str().as_encoded_bytes());

    match (resolved.as_path().cmp(folder), visibility) {
      (core::cmp::Ordering::Equal, Visibility::Visible) => Ok(()),
      _ => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
    }
  }
}

#[must_use]
fn visible_child<P: FileSystem>(path: &Path) -> impl Effect<Option<ItemKind>, io::Error, P> {
  move |files: &mut P| {
    let Ok(visibility) = Visibility::of(path.as_os_str().as_encoded_bytes());

    match visibility {
      Visibility::Hidden => return Ok(None),
      Visibility::Visible => {}
    }

    let info = filesystem::link_metadata(path).run(files)?;

    Ok(match (info.is_dir(), info.is_file(), info.nlink()) {
      (true, _, _) => Some(ItemKind::Directory),
      (false, true, 1) => Some(ItemKind::File),
      _ => None,
    })
  }
}

#[must_use]
pub fn browse<P: FileSystem>(
  request: Request<'_>,
  folder: PathBuf,
) -> impl Effect<Picker<'_, PathBuf>, Failure<io::Error>, P> {
  move |files: &mut P| {
    request.validate().map_err(Failure::Refused)?;
    check_folder(&folder).run(files).map_err(Failure::Listing)?;
    let directory = filesystem::read_directory(&folder)
      .run(files)
      .map_err(Failure::Listing)?;
    let mut entries = Vec::new();

    for (number, item) in (0_u32..).zip(directory) {
      match (number, request.mode) {
        (0..=4095, _) => {}
        (_, Mode::Open | Mode::Multiple) => break,
        (_, Mode::Save) => return Err(Failure::Refused(Refused::Capacity)),
      }

      let listed = item.and_then(|entry| read_entry(entry, request.mode, files));
      match (listed, request.mode) {
        (Ok(entry), _) => entries.extend(entry),
        (Err(_unreadable), Mode::Open | Mode::Multiple) => continue,
        (Err(error), Mode::Save) => return Err(Failure::Listing(error)),
      }
    }

    Picker::new(request, folder, entries).map_err(Failure::Refused)
  }
}

fn read_entry(
  entry: filesystem::DirectoryEntry,
  mode: Mode,
  files: &mut impl FileSystem,
) -> io::Result<Option<Entry<PathBuf>>> {
  let id = entry.path();
  let kind = match visible_child(&id).run(files)? {
    Some(visible) => visible,
    None => return Ok(None),
  };
  let name = match entry.file_name().into_string() {
    Ok(text) => text,
    Err(_) if mode == Mode::Save => return Ok(None),
    Err(raw) => format!("{raw:?}"),
  };

  Ok(Some(Entry { name, id, kind }))
}

/// The heading occupies one row. Draw the rest in the host panel's clipped
/// content area. A pointer and keyboard focus use the same scroll offset.
pub struct View {
  pub at: Point<i32>,
  pub size: Size<u32>,
  pub first: u32,
  pub font: Font,
}

impl View {
  fn height(&self) -> u32 {
    self.font.height.within_limits_add(10)
  }

  pub fn hit(&self, at: Point<i32>) -> Option<u32> {
    let x = u32::try_from(at.x.checked_sub(self.at.x)?).ok()?;
    let y = u32::try_from(at.y.checked_sub(self.at.y)?).ok()?;
    let height = self.height();
    match (x < self.size.width, y / height < self.size.height / height) {
      (true, true) => self.first.checked_add((y / height).checked_sub(1)?),
      _ => None,
    }
  }

  pub fn paint(
    &self,
    picker: &Picker<'_, PathBuf>,
    ink: Oklch,
    shapes: &mut Vec<Shape>,
  ) -> Result<(), Never> {
    let height = self.height();
    let Ok(count) = fitted::<_, u16>(self.size.height / height);
    let count = match count.checked_sub(1) {
      Some(count) => count,
      None => return Ok(()),
    };
    let Ok(lines) = picker.lines(self.first, count);
    for (row, said) in (0_u32..).zip(lines) {
      let Ok(offset) = fitted::<_, i32>(row.within_limits_multiply(height));
      let weight = match row {
        0 => Weight::Bold,
        _ => Weight::Plain,
      };
      shapes.push(Shape::Text(Text {
        at: Point {
          x: self.at.x,
          y: self.at.y.within_limits_add(offset),
        },
        width: self.size.width,
        said,
        weight,
        font: self.font.clone(),
        ink,
      }));
    }
    Ok(())
  }
}
