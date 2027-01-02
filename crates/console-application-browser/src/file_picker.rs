//! A page can receive a file only after the user selects one in this view.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use std::io;
use std::path::PathBuf;

use crate::chooser::Ticket;
use console_browser_downloads::DownloadServices;
use console_core_color::palette::Wearing;
use console_core_effect::portable::Effect;
use console_core_fonts::Font;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_schema::{Identity, Schema};
use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_panel_user_interface::file_picker::{
  self, Action, Failure, ItemKind, Mode, Refused, Request, linux,
};
use console_panel_user_interface::ui::browsing::{Movement, PickerAction};
use console_panel_user_interface::ui::painting::{self, Frame};
use console_panel_user_interface::ui::shapes::Edge;

use crate::settings::{Alignment, label_at};
use crate::toolbar::panel;

const ROW: u32 = 32;
const HEADER: u32 = 64;

type Upload = file_picker::Picker<'static, PathBuf>;

#[doc = "The tab also supports a typed path. Only a single selected file can enter preparation."]
pub(crate) enum Choice {
  Waiting,
  Cancelled,
  PathEntry,
  Selected(PathBuf),
}

pub(crate) struct Picker {
  ticket: Ticket,
  dialog: Upload,
  offset: u32,
}

pub(crate) struct VerticalOffset(pub u32);

fn displayed_name(name: &std::ffi::OsStr) -> Result<String, Never> {
  Ok(match name.to_str() {
    Some(text) => text.to_owned(),
    None => format!("{name:?}"),
  })
}

fn list(folder: PathBuf, files: &mut impl FileSystem) -> io::Result<Upload> {
  let request = Request {
    mode: Mode::Open,
    extensions: &[],
  };
  let parent = folder.parent().map(std::path::Path::to_owned);
  let dialog = linux::browse(request, folder)
    .run(files)
    .map_err(|failure| match failure {
      Failure::Listing(error) => error,
      Failure::Refused(_) => io::Error::other("Cannot list this upload folder"),
    })?;

  Ok(match parent {
    Some(directory) => dialog.with_parent(directory),
    None => dialog,
  })
}

fn open_downloads(folder: PathBuf, files: &mut impl FileSystem) -> io::Result<Option<Upload>> {
  match list(folder, files) {
    Ok(dialog) => Ok(Some(dialog)),
    Err(fault) => {
      let missing = [io::ErrorKind::NotFound, io::ErrorKind::NotADirectory];
      let Ok(absent) = Identity::SCHEMA
        .first_in(&missing, &fault.kind())
        .run(&mut ());

      match absent {
        Some(_) => Ok(None),
        None => Err(fault),
      }
    }
  }
}

impl Picker {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn new<Dependency: DownloadServices>(
    ticket: Ticket,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |services: &mut Dependency| Self::open(ticket, services)
  }

  fn open_home(services: &mut impl DownloadServices) -> io::Result<Upload> {
    let Ok(home) = console_device_locations::home().run(services.places());
    let folder = home.ok_or_else(|| io::Error::other("no folder for the upload chooser"))?;
    list(folder, services.files())
  }

  fn downloads(services: &mut impl DownloadServices) -> io::Result<Option<Upload>> {
    let Ok(downloads) = console_device_locations::Folder::Downloads
      .user()
      .run(services.places());

    match downloads {
      Some(folder) => open_downloads(folder, services.files()),
      None => Ok(None),
    }
  }

  fn open(ticket: Ticket, services: &mut impl DownloadServices) -> io::Result<Self> {
    let download_folder = Self::downloads(services)?;
    let dialog = match download_folder {
      Some(opened) => opened,
      None => Self::open_home(services)?,
    };
    Ok(Self {
      ticket,
      dialog,
      offset: 0,
    })
  }

  pub(crate) fn ticket(&self) -> Result<Ticket, Never> {
    Ok(self.ticket)
  }

  fn rows(height: u32) -> Result<u32, Never> {
    Ok(height.within_limits_subtract(HEADER).div_euclid(ROW))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn apply<Dependency: FileSystem>(
    &mut self,
    action: PickerAction,
    height: u32,
  ) -> impl Effect<Choice, io::Error, Dependency> {
    move |files: &mut Dependency| match action {
      PickerAction::Location => Ok(Choice::PathEntry),
      PickerAction::Cancel => self.interact(Action::Cancel, files),
      PickerAction::Open => self.interact(Action::Activate, files),
      PickerAction::Move(step) => {
        let Ok(()) = self.move_selection(step, height);
        Ok(Choice::Waiting)
      }
    }
  }

  pub(crate) fn move_selection(&mut self, step: Movement, height: u32) -> Result<(), Never> {
    let Ok(page) = Self::rows(height);

    match self.dialog.move_focus(step, self.offset, page) {
      Ok(first) => self.offset = first,
      Err(_no_movement) => {}
    }

    Ok(())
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

    let visible = y.within_limits_subtract(HEADER).div_euclid(ROW);
    let Ok(rows) = Self::rows(height);
    match visible.cmp(&rows) {
      std::cmp::Ordering::Less => {
        let row = self.offset.within_limits_add(visible);
        self.interact(Action::Select(row), files)
      }
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ok(Choice::Waiting),
    }
  }

  fn interact(&mut self, action: Action<'_>, files: &mut impl FileSystem) -> io::Result<Choice> {
    match self.dialog.apply(action) {
      Ok(file_picker::Choice::Waiting) | Err(Refused::UnknownRow) => Ok(Choice::Waiting),
      Ok(file_picker::Choice::Cancelled) => Ok(Choice::Cancelled),
      Ok(file_picker::Choice::Browse(folder)) => {
        self.dialog = list(folder, files)?;
        self.offset = 0;
        Ok(Choice::Waiting)
      }
      Ok(file_picker::Choice::Open(paths)) => match paths.as_slice() {
        [one] => Ok(Choice::Selected(one.clone())),
        _ => Err(io::Error::other("An upload requires one file")),
      },
      Ok(
        file_picker::Choice::Create { .. }
        | file_picker::Choice::ConfirmReplacement(_)
        | file_picker::Choice::Replace(_),
      )
      | Err(_) => Err(io::Error::other("Invalid upload selection")),
    }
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
    let Ok(folder) = displayed_name(self.dialog.folder().as_os_str());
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
    let visible = self.dialog.rows().skip(start).take(count);

    for (index, name, kind, _) in visible {
      let row = index
        .within_limits_subtract(self.offset)
        .within_limits_multiply(ROW)
        .within_limits_add(HEADER);
      let Ok(y) = console_core_number_conversion::fitted::<_, i32>(row);
      let bounds = area(y, 32);

      match Some(index).cmp(&self.dialog.focused()) {
        std::cmp::Ordering::Equal => {
          let Ok(selected) = panel(bounds, 0, palette.ground, Edge::None);
          shapes.push(selected);
        }
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
      }

      let label = match (kind, name) {
        (ItemKind::Directory, "..") => String::from("Up one folder"),
        (ItemKind::Directory, _) => format!("{name}/"),
        (ItemKind::File, _) => name.to_owned(),
      };
      let Ok(()) = label_at(
        &mut shapes,
        bounds,
        &label,
        (font, palette.text),
        Alignment::Start,
      );
    }

    painting::onto(pixels, frame, &shapes)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::downloads::Staging;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  use std::path::Path;

  fn add_link_targets(parent: &Path, folder: &Path) -> io::Result<()> {
    let directory = parent.join("directory");
    LocalFiles::run(filesystem::create_directory(&directory))?;
    let file = parent.join("file");
    LocalFiles::run(console_operating_system_atomic_writes::whole(&file, b""))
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
      LocalFiles::run(console_operating_system_atomic_writes::whole(&path, b""))
        .map_err(io::Error::other)?;
    }

    LocalFiles::run(filesystem::hard_link(
      folder.join(".env"),
      folder.join("alias"),
    ))?;
    LocalFiles::run(filesystem::create_directory(folder.join("z-folder")))
  }

  #[test]
  fn the_picker_hides_secrets_and_links_before_displaying_names() -> io::Result<()> {
    let fixture = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      Staging::temporary("browser-file-picker"),
    )?;
    let parent = fixture.as_ref();
    let folder = parent.join("picker");
    LocalFiles::run(filesystem::create_directory(&folder))?;
    add_link_targets(parent, &folder)?;

    add_sample_files(&folder)?;
    let mut dialog = list(folder.clone(), &mut LocalFiles)?;
    let labels: Vec<_> = dialog
      .rows()
      .map(|(_, name, kind, _)| (name, kind))
      .collect();
    assert_eq!(
      labels,
      [
        ("..", ItemKind::Directory),
        ("z-folder", ItemKind::Directory),
        ("a-file.txt", ItemKind::File)
      ]
    );
    assert_eq!(
      dialog.apply(Action::Activate),
      Ok(file_picker::Choice::Browse(parent.to_owned()))
    );
    assert_eq!(
      dialog.apply(Action::Select(2)),
      Ok(file_picker::Choice::Open(vec![folder.join("a-file.txt")]))
    );
    assert_eq!(dialog.apply(Action::Cancel), Err(Refused::Closed));
    Ok(())
  }
}
