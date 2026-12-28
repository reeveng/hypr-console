//! A page can receive a file only after the user selects one in this view.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_file_names::privacy::Visibility;
use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use console_browser_downloads::DownloadServices;
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_color::palette::Wearing;
use console_core_fonts::Font;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_input_key_symbols::Keysym;
use console_panel_user_interface::ui::painting::{self, Frame};
use console_panel_user_interface::ui::shapes::Edge;

use crate::settings::{Alignment, label_at};
use crate::toolbar::panel;

const ROW: u32 = 32;
const HEADER: u32 = 64;

struct Entry {
  path: PathBuf,
  label: String,
  kind: EntryKind,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EntryKind {
  File,
  Folder,
}

impl EntryKind {
  #[must_use]
  fn from_metadata(
    metadata: &Metadata,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    Ok(
      match (metadata.is_dir(), metadata.is_file(), metadata.nlink()) {
        (true, _, _) => Some(Self::Folder),
        (false, true, 1) => Some(Self::File),
        (false, _, _) => None,
      },
    )
  }
}

pub(crate) enum Choice {
  Waiting,
  Cancelled,
  PathEntry,
  Selected(PathBuf),
}

pub(crate) struct PickRequest {
  pub tab: u32,
  pub chooser: u64,
}

pub(crate) struct Picker {
  request: PickRequest,
  folder: PathBuf,
  entries: Vec<Entry>,
  selected: u32,
  offset: u32,
}

pub(crate) struct VerticalOffset(pub u32);

fn displayed_name(name: &std::ffi::OsStr) -> Result<String, Never> {
  Ok(match name.to_str() {
    Some(text) => text.to_owned(),
    None => format!("{name:?}"),
  })
}

impl Entry {
  fn read(
    read: io::Result<filesystem::DirectoryEntry>,
    files: &mut impl FileSystem,
  ) -> io::Result<Option<Self>> {
    let item = read?;
    let path = item.path();
    let Ok(visibility) = Visibility::of(path.as_os_str().as_encoded_bytes());

    match visibility {
      Visibility::Hidden => return Ok(None),
      Visibility::Visible => {}
    }

    let metadata = filesystem::link_metadata(&path).run(files)?;
    let Ok(entry_kind) = EntryKind::from_metadata(&metadata);
    let Ok(name) = displayed_name(&item.file_name());

    Ok(entry_kind.map(|resolved| {
      let Ok(entry) = Self::named(path, name, resolved);
      entry
    }))
  }

  fn named(path: PathBuf, mut label: String, kind: EntryKind) -> Result<Self, Never> {
    match kind {
      EntryKind::Folder => label.push('/'),
      EntryKind::File => {}
    }

    Ok(Self { path, label, kind })
  }
}

fn check_folder(folder: &Path, files: &mut impl FileSystem) -> io::Result<()> {
  let resolved = filesystem::canonicalize(folder).run(files)?;
  let Ok(visibility) = Visibility::of(folder.as_os_str().as_encoded_bytes());

  match (resolved == folder, visibility) {
    (true, Visibility::Visible) => Ok(()),
    (false, _) | (_, Visibility::Hidden) => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
  }
}

fn list(folder: &Path, files: &mut impl FileSystem) -> io::Result<Vec<Entry>> {
  check_folder(folder, files)?;
  let directory = filesystem::read_directory(folder).run(files)?;
  let mut entries = Vec::new();

  for read in directory.take(4096) {
    match Entry::read(read, files) {
      Ok(entry) => entries.extend(entry),
      Err(_unreadable_entry) => continue,
    }
  }

  let Ok(()) = order_entries(&mut entries, folder);
  Ok(entries)
}

fn order_entries(entries: &mut Vec<Entry>, folder: &Path) -> Result<(), Never> {
  entries.sort_by(|left, right| {
    right
      .kind
      .cmp(&left.kind)
      .then(left.label.cmp(&right.label))
  });

  match folder.parent() {
    Some(parent) => {
      entries.insert(
        0,
        Entry {
          path: parent.to_owned(),
          label: String::from("Up one folder"),
          kind: EntryKind::Folder,
        },
      );
    }
    None => {}
  }

  Ok(())
}

fn open_downloads(
  folder: PathBuf,
  files: &mut impl FileSystem,
) -> io::Result<Option<(PathBuf, Vec<Entry>)>> {
  match list(&folder, files) {
    Ok(entries) => Ok(Some((folder, entries))),
    Err(fault) => match FolderRead::from(matches!(
      fault.kind(),
      io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )) {
      FolderRead::Absent => Ok(None),
      FolderRead::Failed => Err(fault),
    },
  }
}

impl Picker {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn new<Dependency: DownloadServices>(
    tab: u32,
    chooser: u64,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |services: &mut Dependency| Self::open(tab, chooser, services)
  }

  fn open_home(services: &mut impl DownloadServices) -> io::Result<(PathBuf, Vec<Entry>)> {
    let Ok(home) = console_core_places::home().run(services.places());
    let folder = home.ok_or_else(|| io::Error::other("no folder for the upload chooser"))?;
    let entries = list(&folder, services.files())?;
    Ok((folder, entries))
  }

  fn downloads(
    services: &mut impl DownloadServices,
  ) -> io::Result<Option<(PathBuf, Vec<Entry>)>> {
    let Ok(downloads) = console_core_places::Folder::Downloads
      .user()
      .run(services.places());

    match downloads {
      Some(folder) => open_downloads(folder, services.files()),
      None => Ok(None),
    }
  }

  fn open(tab: u32, chooser: u64, services: &mut impl DownloadServices) -> io::Result<Self> {
    let download_folder = Self::downloads(services)?;
    let (folder, entries) = match download_folder {
      Some(opened) => opened,
      None => Self::open_home(services)?,
    };
    Ok(Self {
      request: PickRequest { tab, chooser },
      folder,
      entries,
      selected: 0,
      offset: 0,
    })
  }

  pub(crate) fn request(&self) -> Result<&PickRequest, Never> {
    Ok(&self.request)
  }

  fn rows(height: u32) -> Result<u32, Never> {
    Ok(height.within_limits_subtract(HEADER).div_euclid(ROW).max(1))
  }

  fn show_selected(&mut self, height: u32) -> Result<(), Never> {
    let Ok(rows) = Self::rows(height);
    let earliest = self
      .selected
      .within_limits_add(1)
      .within_limits_subtract(rows);
    self.offset = self.offset.clamp(earliest, self.selected);
    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn key<Dependency: FileSystem>(
    &mut self,
    key: Keysym,
    height: u32,
  ) -> impl Effect<Choice, io::Error, Dependency> {
    move |files: &mut Dependency| self.handle_key(key, height, files)
  }

  fn handle_key(
    &mut self,
    key: Keysym,
    height: u32,
    files: &mut impl FileSystem,
  ) -> io::Result<Choice> {
    match key {
      Keysym::Escape => return Ok(Choice::Cancelled),
      Keysym::Return | Keysym::KP_Enter => return self.enter(files),
      _ => {
        let Ok(next) = self.next_selection(key, height);
        self.selected = next;
      }
    }

    let Ok(()) = self.show_selected(height);
    Ok(Choice::Waiting)
  }

  fn next_selection(&self, key: Keysym, height: u32) -> Result<u32, Never> {
    let Ok(count) = console_core_number_conversion::fitted::<_, u32>(self.entries.len());
    let last = count.within_limits_subtract(1);
    let Ok(page) = Self::rows(height);

    Ok(match key {
      Keysym::Up => self.selected.within_limits_subtract(1),
      Keysym::Down => self.selected.within_limits_add(1).min(last),
      Keysym::Page_Up => self.selected.within_limits_subtract(page),
      Keysym::Page_Down => self.selected.within_limits_add(page).min(last),
      _ => self.selected,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn click<Dependency: FileSystem>(
    &mut self,
    offset: VerticalOffset,
    height: u32,
  ) -> impl Effect<Choice, io::Error, Dependency> {
    move |files: &mut Dependency| self.handle_click(offset, height, files)
  }

  fn handle_click(
    &mut self,
    VerticalOffset(y): VerticalOffset,
    height: u32,
    files: &mut impl FileSystem,
  ) -> io::Result<Choice> {
    match y.cmp(&HEADER) {
      std::cmp::Ordering::Less => return Ok(Choice::PathEntry),
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {}
    }

    let row = self
      .offset
      .within_limits_add(y.within_limits_subtract(HEADER).div_euclid(ROW));
    let Ok(index) = console_core_number_conversion::index(row);

    match self.entries.get(index) {
      Some(_entry) => {
        self.selected = row;
        let Ok(()) = self.show_selected(height);
        self.enter(files)
      }
      None => Ok(Choice::Waiting),
    }
  }

  fn enter(&mut self, files: &mut impl FileSystem) -> io::Result<Choice> {
    let Ok(index) = console_core_number_conversion::index(self.selected);
    let entry = match self.entries.get(index) {
      Some(entry) => entry,
      None => return Ok(Choice::Waiting),
    };

    match entry.kind {
      EntryKind::File => return Ok(Choice::Selected(entry.path.clone())),
      EntryKind::Folder => {}
    }

    let entries = list(&entry.path, files)?;
    self.folder = entry.path.clone();
    self.entries = entries;
    self.selected = 0;
    self.offset = 0;
    Ok(Choice::Waiting)
  }

  pub(crate) fn paint(
    &self,
    pixels: &mut [u8],
    frame: Frame,
    palette: &Wearing,
    font: &Font,
  ) -> Result<(), painting::Cannot> {
    let Ok(width) = console_core_number_conversion::fitted::<_, i32>(frame.points.width);
    let Ok(height) = console_core_number_conversion::fitted::<_, i32>(frame.points.height);
    let area = |y, height_2| Rectangle {
      origin: Point { x: 0, y },
      size: Size {
        width,
        height: height_2,
      },
    };
    let Ok(background) = panel(area(0, height), 0, palette.night, Edge::None);
    let Ok(heading) = panel(area(0, 64), 0, palette.panel, Edge::None);
    let mut shapes = vec![background, heading];
    let Ok(folder) = displayed_name(self.folder.as_os_str());
    let Ok(()) = label_at(
      &mut shapes,
      area(0, 32),
      &format!("Upload file from {folder}"),
      (font, palette.text),
      Alignment::Start,
    );
    let Ok(()) = label_at(
      &mut shapes,
      area(32, 32),
      "Enter path (Ctrl+L)    Cancel (Esc)",
      (font, palette.soft),
      Alignment::Start,
    );

    let Ok(start) = console_core_number_conversion::index(self.offset);
    let Ok(rows) = Self::rows(frame.points.height);
    let Ok(count) = console_core_number_conversion::index(rows);
    let visible = self.entries.iter().skip(start).take(count);

    for (index, entry) in (self.offset..).zip(visible) {
      let row = index
        .within_limits_subtract(self.offset)
        .within_limits_multiply(ROW)
        .within_limits_add(HEADER);
      let Ok(y) = console_core_number_conversion::fitted::<_, i32>(row);
      let bounds = area(y, 32);

      match index.cmp(&self.selected) {
        std::cmp::Ordering::Equal => {
          let Ok(selected) = panel(bounds, 0, palette.ground, Edge::None);
          shapes.push(selected);
        }
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
      }

      let Ok(()) = label_at(
        &mut shapes,
        bounds,
        &entry.label,
        (font, palette.text),
        Alignment::Start,
      );
    }

    painting::onto(pixels, frame, &shapes)
  }
}

enum FolderRead {
  Absent,
  Failed,
}

impl From<bool> for FolderRead {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Absent,
      false => Self::Failed,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::downloads::Staging;
  use console_core_atomic_writes::LocalFiles;

  fn add_link_targets(parent: &Path, folder: &Path) -> io::Result<()> {
    let directory = parent.join("directory");
    LocalFiles::run(filesystem::create_directory(&directory))?;
    let file = parent.join("file");
    LocalFiles::run(console_core_atomic_writes::whole(&file, b""))
      .map_err(|fault| io::Error::other(fault.to_string()))?;
    LocalFiles::run(filesystem::symbolic_link(
      &directory,
      folder.join("z-directory"),
    ))?;
    LocalFiles::run(filesystem::symbolic_link(&file, folder.join("a-file")))?;
    LocalFiles::run(filesystem::symbolic_link(
      parent.join("missing"),
      folder.join("dangling"),
    ))
  }

  fn add_sample_files(folder: &Path) -> io::Result<()> {
    for path in [
      folder.join(".env"),
      folder.join("client.env"),
      folder.join("vault.key"),
      folder.join("a-file.txt"),
    ] {
      LocalFiles::run(console_core_atomic_writes::whole(&path, b"")).map_err(io::Error::other)?;
    }

    LocalFiles::run(filesystem::hard_link(
      folder.join(".env"),
      folder.join("alias"),
    ))?;
    LocalFiles::run(filesystem::create_directory(folder.join("z-folder")))
  }

  #[test]
  fn the_picker_hides_secrets_and_links_before_displaying_names() -> io::Result<()> {
    let fixture = console_core_temporary_directories::LocalTemporaryDirectories::run(
      Staging::temporary("browser-file-picker"),
    )?;
    let parent = fixture.as_ref();
    let folder = parent.join("picker");
    LocalFiles::run(filesystem::create_directory(&folder))?;
    add_link_targets(parent, &folder)?;

    add_sample_files(&folder)?;
    let entries = list(&folder, &mut console_core_atomic_writes::LocalFiles)?;
    let labels: Vec<_> = entries.iter().map(|entry| entry.label.as_str()).collect();
    assert_eq!(labels, ["Up one folder", "z-folder/", "a-file.txt"]);
    assert!(matches!(
      entries.as_slice(),
      [
        _,
        Entry {
          kind: EntryKind::Folder,
          ..
        },
        Entry {
          kind: EntryKind::File,
          ..
        }
      ]
    ));
    Ok(())
  }
}
