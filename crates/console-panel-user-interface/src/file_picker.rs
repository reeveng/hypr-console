//! An embedded picker for an authorized directory. Only the owner of the
//! view receives the result. A choice names an object, never grants access.
//! Navigating hands the owner a folder identity for a fresh authorized list.

use alloc::{format, string::String, vec::Vec};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
pub use console_core_effect::filesystem::ItemKind;
use console_core_effect::{
  filesystem::{DirectoryListing, File, Opened},
  portable::Effect,
};
use console_core_file_names::privacy::Visibility;
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_program_contract::services::desktop::DrawingSurface;

#[cfg(all(feature = "desktop", unix))]
pub mod linux;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
  Open,
  Multiple,
  Save,
}

#[derive(Clone, Copy)]
pub struct Request<'a> {
  pub mode: Mode,
  /// Case-insensitive extensions without the dot. Empty accepts all files.
  pub extensions: &'a [&'a str],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Choice<T> {
  Waiting,
  Browse(T),
  Open(Vec<T>),
  Create { folder: T, name: String },
  ConfirmReplacement(T),
  Replace(T),
  Cancelled,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
  Closed,
  UnknownRow,
  InvalidName,
  WrongType,
  Unavailable,
  Capacity,
  Empty,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Movement {
  Up,
  Down,
  PageUp,
  PageDown,
}

impl Movement {
  fn destination(self, current: u32, count: u32, page: u32) -> Result<u32, Never> {
    let last = count.within_limits_subtract(1);
    let next = match self {
      Self::Up => current.within_limits_subtract(1),
      Self::Down => current.within_limits_add(1),
      Self::PageUp => current.within_limits_subtract(page.max(1)),
      Self::PageDown => current.within_limits_add(page.max(1)),
    };

    Ok(next.min(last))
  }
}

fn show_row(first: u32, selected: u32, rows: u32) -> Result<u32, Never> {
  let earliest = selected
    .within_limits_add(1)
    .within_limits_subtract(rows.max(1));
  Ok(first.clamp(earliest, selected))
}

pub enum Action<'a> {
  Activate,
  Select(u32),
  Name(&'a str),
  Accept,
  Confirm,
  Cancel,
}

struct Entry<T> {
  name: String,
  id: T,
  kind: ItemKind,
}

enum State<T> {
  Choosing,
  Confirm(T),
  Closed,
}

pub struct Picker<'a, T> {
  request: Request<'a>,
  folder: T,
  entries: Vec<Entry<T>>,
  focus: Option<u32>,
  selected: Vec<u32>,
  name: String,
  state: State<T>,
}

impl Request<'_> {
  fn validate(&self) -> Result<(), Refused> {
    match self.extensions.len() {
      0..=32 => Ok(()),
      _ => Err(Refused::Capacity),
    }
  }

  fn check(&self, name: &str) -> Result<(), Refused> {
    let Ok(visible) = Visibility::of(name.as_bytes());
    match (
      visible,
      name.len(),
      name.trim() == name,
      name.contains(['/', '\\']),
      name.chars().any(char::is_control),
    ) {
      (Visibility::Visible, 1..=255, true, false, false) => {}
      _ => return Err(Refused::InvalidName),
    }
    self.check_type(name)
  }

  fn check_type(&self, name: &str) -> Result<(), Refused> {
    match (self.extensions, name.rsplit_once('.')) {
      ([], _) => Ok(()),
      (_, Some((_, ext))) => self
        .extensions
        .iter()
        .find(|candidate| ext.eq_ignore_ascii_case(candidate))
        .map(|_| ())
        .ok_or(Refused::WrongType),
      (_, None) => Err(Refused::WrongType),
    }
  }
}

impl<'a, T: Clone> Picker<'a, T> {
  fn new(request: Request<'a>, folder: T, mut entries: Vec<Entry<T>>) -> Result<Self, Refused> {
    entries.retain(|entry| {
      let Ok(class) = Visibility::of(entry.name.as_bytes());
      match (class, entry.kind, entry.name.chars().any(char::is_control)) {
        (Visibility::Visible, ItemKind::Directory, false) => true,
        (Visibility::Visible, ItemKind::File, false) => request.check_type(&entry.name).is_ok(),
        _ => false,
      }
    });
    entries.sort_by(|a, b| {
      (a.kind == ItemKind::File, &a.name).cmp(&(b.kind == ItemKind::File, &b.name))
    });
    Ok(Self {
      request,
      folder,
      entries,
      focus: Some(0),
      selected: Vec::new(),
      name: String::new(),
      state: State::Choosing,
    })
  }

  #[doc = "Move the keyboard or gamepad cursor and return the new first visible row."]
  pub fn move_focus(&mut self, step: Movement, first: u32, rows: u32) -> Result<u32, Refused> {
    match self.state {
      State::Closed => return Err(Refused::Closed),
      State::Confirm(_) => return Err(Refused::Unavailable),
      State::Choosing => {}
    }

    let Ok(count) = fitted::<_, u32>(self.entries.len());
    let current = match (count, self.focus) {
      (0, _) => return Err(Refused::Empty),
      (_, Some(at)) => at,
      (_, None) => first,
    };
    let Ok(next) = step.destination(current, count, rows);
    self.focus = Some(next);
    let Ok(scroll) = show_row(first, next, rows);
    Ok(scroll)
  }

  pub fn folder(&self) -> &T {
    &self.folder
  }

  pub fn focused(&self) -> Option<u32> {
    self.focus.and_then(|row| self.entry(row).ok().map(|_| row))
  }

  #[doc = "The host supplies the permitted parent identity, if any. Listing"]
  #[doc = "a child never implies authority to open its parent."]
  pub fn with_parent(mut self, parent: T) -> Self {
    match self.entries.first_mut() {
      Some(entry) if entry.name == ".." => {
        entry.id = parent;
        return self;
      }
      _ => {}
    }
    for row in &mut self.selected {
      *row = row.within_limits_add(1);
    }
    match (self.focus, self.selected.is_empty()) {
      (Some(row), false) => self.focus = Some(row.within_limits_add(1)),
      _ => {}
    }
    self.entries.insert(
      0,
      Entry {
        id: parent,
        kind: ItemKind::Directory,
        name: String::from(".."),
      },
    );
    self
  }

  pub fn rows(&self) -> impl Iterator<Item = (u32, &str, ItemKind, bool)> {
    (0_u32..).zip(&self.entries).map(|(i, entry)| {
      (
        i,
        entry.name.as_str(),
        entry.kind,
        self.selected.contains(&i),
      )
    })
  }

  /// Draw the visible rows on a native framebuffer.
  pub fn paint(
    &self,
    surface: &mut impl DrawingSurface,
    origin: Point<u64>,
    first: u32,
    count: u16,
    ink: u32,
  ) -> Result<(), Never> {
    let Ok(lines) = self.lines(first, count);
    for (line, row) in lines.into_iter().zip(0_u64..) {
      let y = origin.y.within_limits_add(row.within_limits_multiply(12));
      for (letter, col) in line.chars().zip(0_u64..) {
        let x = origin.x.within_limits_add(col.within_limits_multiply(7));
        let Ok(()) = surface.letter(Point { x, y }, letter, 1, ink);
      }
    }
    Ok(())
  }

  /// The header is followed by the same numbered rows used by Select.
  pub fn lines(&self, first: u32, count: u16) -> Result<Vec<String>, Never> {
    let title = match (&self.state, self.request.mode) {
      (State::Closed, _) => return Ok(Vec::new()),
      (State::Confirm(_), _) => format!("Replace {}?", self.name),
      (_, Mode::Open) => String::from("Open file"),
      (_, Mode::Multiple) => String::from("Open selected files"),
      (_, Mode::Save) => format!("Save as {}", self.name),
    };
    let Ok(start) = index(first);
    let lines =
      self
        .rows()
        .skip(start)
        .take(usize::from(count))
        .map(|(row, name, kind, selected)| {
          let cursor = match self.focus {
            Some(at) if at == row => "> ",
            _ => "",
          };
          match (kind, selected) {
            (ItemKind::Directory, _) => format!("{cursor}    {name}/"),
            (ItemKind::File, true) => format!("{cursor}[x] {name}"),
            (ItemKind::File, false) => format!("{cursor}[ ] {name}"),
          }
        });
    Ok(core::iter::once(title).chain(lines).collect())
  }

  fn entry(&self, row: u32) -> Result<&Entry<T>, Refused> {
    let Ok(offset) = index(row);
    self.entries.get(offset).ok_or(Refused::UnknownRow)
  }

  pub fn apply(&mut self, action: Action<'_>) -> Result<Choice<T>, Refused> {
    let outcome = match (&self.state, action) {
      (State::Closed, _) => return Err(Refused::Closed),
      (_, Action::Cancel) => Choice::Cancelled,
      (State::Confirm(id), Action::Confirm) => Choice::Replace(id.clone()),
      (_, Action::Confirm) => return Err(Refused::Unavailable),
      (State::Confirm(_), Action::Activate) => return Err(Refused::Unavailable),
      (State::Choosing, Action::Activate) => {
        let row = self.focus.ok_or(Refused::UnknownRow)?;
        self.select(row)?
      }
      (_, Action::Select(row)) => {
        let choice = self.select(row)?;
        self.focus = Some(row);
        choice
      }
      (_, Action::Name(name)) => {
        match self.request.mode {
          Mode::Save => {}
          Mode::Open | Mode::Multiple => return Err(Refused::Unavailable),
        }

        self.state = State::Choosing;
        self.focus = None;
        self.name.clear();
        self.selected.clear();
        match (name.len(), name.find(char::is_control)) {
          (0..=255, None) => self.name.push_str(name),
          _ => return Err(Refused::InvalidName),
        }
        Choice::Waiting
      }
      (_, Action::Accept) => self.accept()?,
    };
    self.state = match &outcome {
      Choice::Waiting | Choice::Browse(_) => State::Choosing,
      Choice::ConfirmReplacement(id) => State::Confirm(id.clone()),
      Choice::Cancelled | Choice::Open(_) | Choice::Create { .. } | Choice::Replace(_) => {
        State::Closed
      }
    };
    Ok(outcome)
  }

  fn select(&mut self, row: u32) -> Result<Choice<T>, Refused> {
    let entry = self.entry(row)?;
    match entry.kind {
      ItemKind::Directory => return Ok(Choice::Browse(entry.id.clone())),
      ItemKind::File => {}
    }
    match self.request.mode {
      Mode::Open => return Ok(Choice::Open(alloc::vec![entry.id.clone()])),
      Mode::Save => {
        self.name = entry.name.clone();
        self.selected.clear();
      }
      Mode::Multiple => match self.selected.iter().position(|held| *held == row) {
        Some(i) => {
          self.selected.remove(i);
          return Ok(Choice::Waiting);
        }
        None => match self.selected.len() {
          0..=63 => {}
          _ => return Err(Refused::Capacity),
        },
      },
    }
    self.selected.push(row);
    Ok(Choice::Waiting)
  }

  fn accept(&mut self) -> Result<Choice<T>, Refused> {
    match self.request.mode {
      Mode::Save => {
        self.request.check(&self.name)?;
        match self.entries.iter().find(|entry| entry.name == self.name) {
          Some(entry) => match entry.kind {
            ItemKind::File => Ok(Choice::ConfirmReplacement(entry.id.clone())),
            ItemKind::Directory => Err(Refused::Unavailable),
          },
          None => Ok(Choice::Create {
            folder: self.folder.clone(),
            name: self.name.clone(),
          }),
        }
      }
      Mode::Open => {
        let focused = self.focused().ok_or(Refused::Empty)?;
        self.select(focused)
      }
      Mode::Multiple => match self.selected.as_slice() {
        [] => Err(Refused::Empty),
        rows => rows
          .iter()
          .map(|row| self.entry(*row).map(|item| item.id.clone()))
          .collect::<Result<Vec<_>, _>>()
          .map(Choice::Open),
      },
    }
  }
}

#[derive(Debug)]
pub enum Failure<E> {
  Listing(E),
  Refused(Refused),
}

/// Inspect an already opened native directory. The host resolves selected
/// identities through its live document grants. Create must be exclusive.
#[must_use]
pub fn native<P: DirectoryListing>(
  request: Request<'_>,
  folder: Opened,
) -> impl Effect<Picker<'_, File>, Failure<P::Error>, P> {
  move |provider: &mut P| {
    request.validate().map_err(Failure::Refused)?;
    let mut entries = Vec::new();
    let mut after = None;
    let mut name = [0; 255];
    for _ in 0..=4096 {
      let child = provider
        .next_child(folder, after, &mut name)
        .map_err(Failure::Listing)?;
      match child {
        None => {
          return Picker::new(request, folder.version.file, entries).map_err(Failure::Refused);
        }
        Some(entry) => {
          let file = entry.item.file;
          match (
            file.namespace == folder.version.file.namespace,
            after < Some(file),
          ) {
            (true, true) => after = Some(file),
            _ => return Err(Failure::Refused(Refused::Unavailable)),
          }
          entries.push(Entry {
            name: String::from(entry.name),
            kind: entry.item.kind,
            id: entry.item.file,
          });
        }
      }
    }
    Err(Failure::Refused(Refused::Capacity))
  }
}

#[cfg(test)]
mod tests;
