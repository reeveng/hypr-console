//! The home screen: what is on the wallpaper, and where the thumb is on it.
//!
//! A desktop that opens into nothing is a desktop that has to be asked before
//! it will do anything, and everything else a person holds -- a phone, a
//! console, a laptop -- opens into something. This is that something: a few
//! panes of applications drawn on the wallpaper, walked with the d-pad,
//! opened with A, and rearranged with Y.
//!
//! It is not a menu. The menu is every application this machine has, in the
//! order they are used, found by typing; this is the handful someone put
//! where they want them, in the place they put them. The two are the same list
//! read two ways, which is why `console_device_applications::found` answers both -- and it is
//! why which applications are on the home screen at all is decided in the
//! menu, where the list already is, rather than on a card that was that list
//! with a word beside some of the rows.
//!
//! Everything here is about the grid and the file, and none of it draws. What
//! does: `console-home` is the surface, `home-square` is the card behind Y on
//! one of its squares, and `launcher` both puts things on the home screen and
//! answers the empty square that asks for one. All three are held to what this
//! says.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
use console_core_schema::{Equivalence, Identity, Schema};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use console_compositor::socket::Connection;
use console_operating_system_atomic_writes::{Effect, Reader, Stored, Writer};
use console_core_geometry::Point;

use console_core_geometry::Vector2;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_pointer::{Swipe, SwipeThreshold, swipe};
use console_core_walking::Ring;

const ONE_EMPTY_PANE: u32 = 1;

pub mod shape;

pub use shape::{Shape, Square, square};

pub const NAMED: &str = "home";

pub const NAMED_TALLER: &str = "home-taller";

pub fn file(home: &Path, standing: console_device_screen::Shape) -> Result<PathBuf, Never> {
  let Ok(ours) = console_device_locations::Base::State.application_under(home);

  Ok(match standing {
    console_device_screen::Shape::Wider => ours.join(NAMED),
    console_device_screen::Shape::Taller => ours.join(NAMED_TALLER),
  })
}

#[must_use = "run this effect to read the saved home screen"]
pub fn kept<Files: Reader>(
  home: &Path,
  standing: console_device_screen::Shape,
) -> impl Effect<Stored, Never, Files> {
  move |files: &mut Files| {
    let Ok(at) = file(home, standing);
    let Ok(held) = console_operating_system_atomic_writes::read(&at).run(files);

    match held {
      Stored::Absent => {
        let Ok(other) = standing.other();
        let Ok(there) = file(home, other);

        console_operating_system_atomic_writes::read(&there).run(files)
      }
      Stored::Text(_) | Stored::Failed(_) => Ok(held),
    }
  }
}

#[derive(Debug)]
pub enum Unkept {
  Unread(PathBuf, String),
  Unwritten(PathBuf, console_operating_system_atomic_writes::Unwritten),
}

impl std::fmt::Display for Unkept {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unkept::Unread(at, fault) => write!(f, "{}: {fault}", at.display()),
      Unkept::Unwritten(at, fault) => write!(f, "{}: {fault}", at.display()),
    }
  }
}

impl std::error::Error for Unkept {}

#[must_use = "run this effect to save the home screen layout"]
pub fn keep<'layout, Files: Reader + Writer>(
  home: &'layout Path,
  standing: console_device_screen::Shape,
  layout: &'layout HomeScreen,
) -> impl Effect<(), Unkept, Files> + 'layout {
  move |files: &mut Files| save_layout(home, standing, layout, files)
}

fn save_layout(
  home: &Path,
  standing: console_device_screen::Shape,
  layout: &HomeScreen,
  files: &mut (impl Reader + Writer),
) -> Result<(), Unkept> {
  let Ok(at) = file(home, standing);

  written(&at, layout, files)?;

  let Ok(other) = standing.other();
  let Ok(there) = file(home, other);
  let Ok(held) = console_operating_system_atomic_writes::read(&there).run(files);

  let saving = Saving {
    home,
    other,
    there: &there,
    layout,
  };
  follow_other(saving, held, files)
}

struct Saving<'a> {
  home: &'a Path,
  other: console_device_screen::Shape,
  there: &'a Path,
  layout: &'a HomeScreen,
}

fn follow_other(
  saving: Saving<'_>,
  held: Stored,
  files: &mut (impl Reader + Writer),
) -> Result<(), Unkept> {
  let theirs = match held {
    Stored::Text(said) => {
      let Ok(theirs) = HomeScreen::read(&said);

      theirs
    }
    Stored::Absent => return Ok(()),
    Stored::Failed(fault) => return Err(Unkept::Unread(saving.there.to_path_buf(), fault)),
  };

  write_followed(saving, theirs, files)
}

fn write_followed(
  saving: Saving<'_>,
  theirs: HomeScreen,
  files: &mut (impl Reader + Writer),
) -> Result<(), Unkept> {
  let home = saving.home;
  let other = saving.other;
  let there = saving.there;
  let layout = saving.layout;
  let mut current = theirs.clone();
  let Ok(()) = current.update_application_names(|name| {
    let Ok(placement) = layout.where_(name);
    placement
  });
  let grid = grid(home, other).run(files)?;
  let Ok(followed) = current.followed(layout, grid);

  let Ok(relation) = Identity::SCHEMA.equivalent(&&followed, &&theirs);

  match relation {
    Equivalence::Equal => Ok(()),
    Equivalence::Different => written(there, &followed, files),
  }
}

fn written(
  at: &Path,
  layout: &HomeScreen,
  files: &mut (impl Reader + Writer),
) -> Result<(), Unkept> {
  let Ok(said) = layout.serialize();
  let Ok(before) = console_operating_system_atomic_writes::read(at).run(files);

  match before {
    Stored::Text(text) => {
      let Ok(relation) = Identity::SCHEMA.equivalent(&text, &said);

      match relation {
        Equivalence::Equal => return Ok(()),
        Equivalence::Different => {}
      }
    }
    Stored::Absent | Stored::Failed(_) => {}
  }

  console_operating_system_atomic_writes::whole_with_folders(at, said.as_bytes())
    .run(files)
    .map_err(|fault| Unkept::Unwritten(at.to_path_buf(), fault))
}

#[must_use = "run this effect to read the saved home screen grid"]
pub fn grid<Files: Reader>(
  home: &Path,
  standing: console_device_screen::Shape,
) -> impl Effect<Shape, Unkept, Files> {
  move |files: &mut Files| read_grid(home, standing, files)
}

fn read_grid(
  home: &Path,
  standing: console_device_screen::Shape,
  files: &mut impl Reader,
) -> Result<Shape, Unkept> {
  let Ok(at) = shape::at(home, standing);
  let Ok(held) = console_operating_system_atomic_writes::read(&at).run(files);

  match held {
    Stored::Text(said) => {
      let Ok(grid) = Shape::read(&said, standing);

      Ok(grid)
    }
    Stored::Absent => {
      let Ok(grid) = Shape::usual(standing);

      Ok(grid)
    }
    Stored::Failed(fault) => Err(Unkept::Unread(at, fault)),
  }
}

#[must_use = "run this effect to save the home screen grid"]
pub fn set_grid<Files: Writer>(
  home: &Path,
  standing: console_device_screen::Shape,
  grid: Shape,
) -> impl Effect<(), Unkept, Files> {
  move |files: &mut Files| {
    let Ok(at) = shape::at(home, standing);
    let Ok(written) = grid.serialize();

    console_operating_system_atomic_writes::whole_with_folders(&at, written.as_bytes())
      .run(files)
      .map_err(|fault| Unkept::Unwritten(at, fault))
  }
}

#[must_use = "run this effect to read the screen orientation"]
pub fn standing<Compositor: Connection>()
-> impl Effect<console_device_screen::Shape, console_compositor::HyprctlError, Compositor> {
  |compositor: &mut Compositor| {
    let found = console_device_screen::here().run(compositor)?;

    match found {
      Some(screen) => {
        let Ok(shape) = screen.shape();

        Ok(shape)
      }
      None => Ok(console_device_screen::Shape::Wider),
    }
  }
}

pub const APPLICATION: [&str; 5] = [
  "Console Files",
  "Console Music",
  "Console Downloads",
  "Notifications",
  "Buttons",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
  pub pane: u32,
  pub row: u32,
  pub column: u32,
}

impl Spot {
  pub const FIRST: Spot = Spot {
    pane: 0,
    row: 0,
    column: 0,
  };

  pub fn on_the_grid(self, shape: Shape) -> Result<On, Never> {
    On::within((self.row, 0..shape.rows), (self.column, 0..shape.columns))
  }

  pub fn serialize(self) -> Result<String, Never> {
    Ok(format!("{}.{}.{}", self.pane, self.row, self.column))
  }

  pub fn read(said: &str) -> Result<Option<Spot>, Never> {
    let mut fields = said.trim().split('.');

    let (pane, row, column) = match (fields.next(), fields.next(), fields.next(), fields.next()) {
      (Some(pane), Some(row), Some(column), None) => (pane, row, column),
      (None, _, _, _) | (_, None, _, _) | (_, _, None, _) | (_, _, _, Some(_)) => {
        return Ok(None);
      }
    };

    let (pane_3, row_3, column_3) = match (
      pane.parse::<u32>(),
      row.parse::<u32>(),
      column.parse::<u32>(),
    ) {
      (Ok(pane_2), Ok(row_2), Ok(column_2)) => (pane_2, row_2, column_2),
      (Err(_not_a_number), _, _) | (_, Err(_not_a_number), _) | (_, _, Err(_not_a_number)) => {
        return Ok(None);
      }
    };

    let spot = Spot {
      pane: pane_3,
      row: row_3,
      column: column_3,
    };

    Ok(Some(spot))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
  TheGrid,
  OutsideGrid,
}

impl On {
  fn within<T: Copy + PartialOrd>(
    (row, rows): (T, std::ops::Range<T>),
    (column, columns): (T, std::ops::Range<T>),
  ) -> Result<Self, Never> {
    use console_core_arithmetic::{OutsideRange, checked_in};
    Ok(match (checked_in(row, rows), checked_in(column, columns)) {
      (Ok(_), Ok(_)) => Self::TheGrid,
      (Err(OutsideRange(_)), _) | (_, Err(OutsideRange(_))) => Self::OutsideGrid,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
  Up,
  Down,
  Left,
  Right,
}

pub fn moved(spot: Spot, way: Way, panes: u32, shape: Shape) -> Result<Spot, Never> {
  let (columns, rows) = (shape.columns.max(1), shape.rows.max(1));

  Ok(match way {
    Way::Up => Spot {
      row: spot.row.within_limits_subtract(1),
      ..spot
    },
    Way::Down => Spot {
      row: spot
        .row
        .within_limits_add(1)
        .min(rows.within_limits_subtract(1)),
      ..spot
    },
    Way::Left => {
      let Ok(moved) = moved_left(spot, columns);

      moved
    }
    Way::Right => {
      let Ok(moved) = moved_right(spot, self::MovedRightArguments { columns, panes });

      moved
    }
  })
}

fn moved_left(spot: Spot, columns: u32) -> Result<Spot, Never> {
  Ok(match (spot.column, spot.pane) {
    (0, 0) => spot,
    (0, pane) => Spot {
      pane: pane.within_limits_subtract(1),
      column: columns.within_limits_subtract(1),
      ..spot
    },
    (column, _) => Spot {
      column: column.within_limits_subtract(1),
      ..spot
    },
  })
}

fn moved_right(
  spot: Spot,
  MovedRightArguments { columns, panes }: MovedRightArguments,
) -> Result<Spot, Never> {
  let at = spot.column.within_limits_add(1);
  let after = spot.pane.within_limits_add(1);

  Ok(match (at >= columns, after >= panes) {
    (true, true) => spot,
    (true, false) => Spot {
      pane: after,
      column: 0,
      ..spot
    },
    (false, true) | (false, false) => Spot { column: at, ..spot },
  })
}

struct MovedRightArguments {
  columns: u32,
  panes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Along {
  Before,
  After,
}

pub fn paned(spot: Spot, along: Along, panes: u32) -> Result<Spot, Never> {
  let pane = match along {
    Along::Before => spot.pane.within_limits_subtract(1),
    Along::After => spot
      .pane
      .within_limits_add(1)
      .min(panes.within_limits_subtract(1)),
  };

  Ok(Spot { pane, ..spot })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
  ByButton,
  ByTouch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bare {
  Chooses,
  Waits,
}

pub fn on_a_bare_square(reached: Reached) -> Result<Bare, Never> {
  Ok(match reached {
    Reached::ByButton => Bare::Chooses,
    Reached::ByTouch => Bare::Waits,
  })
}

const FLICK: SwipeThreshold = SwipeThreshold::MoreThan(60.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flick {
  Across(Along),
  Upward,
  Nowhere,
}

pub fn flicked(from: (f64, f64), to: (f64, f64)) -> Result<Flick, Never> {
  let Ok(direction) = swipe(from, to, FLICK);

  Ok(match direction {
    Some(Swipe::Left) => Flick::Across(Along::After),
    Some(Swipe::Right) => Flick::Across(Along::Before),
    Some(Swipe::Up) => Flick::Upward,
    Some(Swipe::Down) | None => Flick::Nowhere,
  })
}

const A_HAIR: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
  Somewhere,
  NotAtAll,
}

pub fn nudged(from: (f64, f64), to: (f64, f64)) -> Result<Moved, Never> {
  let Ok(shift) = Vector2::<f64>::between([Point::from(from), Point::from(to)]);
  let Ok(distance) = shift.length();
  Ok(match distance.partial_cmp(&A_HAIR) {
    Some(Ordering::Less) => Moved::NotAtAll,
    Some(Ordering::Equal | Ordering::Greater) | None => Moved::Somewhere,
  })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HomeScreen {
  placed: BTreeMap<Spot, String>,
}

impl HomeScreen {
  pub fn read(said: &str) -> Result<HomeScreen, Never> {
    let mut placed = BTreeMap::new();

    for line in said.lines() {
      let Ok(()) = read_line(&mut placed, line);
    }

    Ok(HomeScreen { placed })
  }
}

fn read_line(placed: &mut BTreeMap<Spot, String>, line: &str) -> Result<(), Never> {
  let mut fields = line.split('\t');
  let Ok(fields_2) = four_fields(&mut fields);

  match fields_2 {
    Some(values) => read_numbers(placed, values),
    None => Ok(()),
  }
}

fn four_fields<'a>(
  fields: &mut impl Iterator<Item = &'a str>,
) -> Result<Option<(&'a str, &'a str, &'a str, &'a str)>, Never> {
  Ok(
    match (fields.next(), fields.next(), fields.next(), fields.next()) {
      (Some(pane), Some(row), Some(column), Some(name)) => Some((pane, row, column, name)),
      (None, _, _, _) | (_, None, _, _) | (_, _, None, _) | (_, _, _, None) => None,
    },
  )
}

fn read_numbers(
  placed: &mut BTreeMap<Spot, String>,
  (pane, row, column, name): (&str, &str, &str, &str),
) -> Result<(), Never> {
  match (
    pane.trim().parse::<u32>(),
    row.trim().parse::<u32>(),
    column.trim().parse::<u32>(),
  ) {
    (Ok(pane_2), Ok(row_2), Ok(column_2)) => {
      let spot = Spot {
        pane: pane_2,
        row: row_2,
        column: column_2,
      };
      let name_2 = name.trim();

      match name_2.len() {
        0 => {}
        1.. => {
          placed.insert(spot, name_2.to_string());
        }
      }

      Ok(())
    }
    (Err(_not_a_number), _, _) | (_, Err(_not_a_number), _) | (_, _, Err(_not_a_number)) => {
      Ok(())
    }
  }
}

impl HomeScreen {
  pub fn serialize(&self) -> Result<String, Never> {
    Ok(
      self
        .placed
        .iter()
        .map(|(spot, name)| format!("{}\t{}\t{}\t{name}\n", spot.pane, spot.row, spot.column))
        .collect(),
    )
  }

  pub fn at(&self, spot: Spot) -> Result<Option<&str>, Never> {
    Ok(self.placed.get(&spot).map(String::as_str))
  }

  #[doc = "Rename only when the old application is absent and its replacement is available."]
  pub fn update_application_names<T>(
    &mut self,
    installed: impl Fn(&str) -> Option<T>,
  ) -> Result<(), Never> {
    let renamed: BTreeMap<&str, &str> = console_device_applications::counts::RENAMED
      .into_iter()
      .flat_map(|(old, new)| match installed(old) {
        Some(_) => None,
        None => installed(new).map(|_| (old, new)),
      })
      .collect();

    for name in self.placed.values_mut() {
      {
        match renamed.get(name.as_str()) {
          Some(new) => {
            *name = (*new).to_owned();
          }
          ::core::option::Option::None => {}
        };
      }
    }

    Ok(())
  }

  pub fn place(&mut self, spot: Spot, name: &str) -> Result<(), Never> {
    self.placed.insert(spot, name.to_string());

    Ok(())
  }

  pub fn fitted(&self, shape: Shape) -> Result<HomeScreen, Never> {
    let mut kept: Vec<(Spot, String)> = Vec::new();
    let mut adrift: Vec<String> = Vec::new();

    for (spot, name) in &self.placed {
      let Ok(()) = sort_spot(&mut kept, &mut adrift, *spot, name, shape);
    }

    match adrift.len() {
      0 => Ok(HomeScreen {
        placed: self.placed.clone(),
      }),
      1.. => place_adrift(kept, adrift, shape),
    }
  }

  pub fn remove(&mut self, spot: Spot) -> Result<(), Never> {
    self.placed.remove(&spot);

    Ok(())
  }
}

fn sort_spot(
  kept: &mut Vec<(Spot, String)>,
  adrift: &mut Vec<String>,
  spot: Spot,
  name: &str,
  shape: Shape,
) -> Result<(), Never> {
  let on = spot.on_the_grid(shape)?;

  match on {
    On::TheGrid => kept.push((spot, name.to_string())),
    On::OutsideGrid => adrift.push(name.to_string()),
  }

  Ok(())
}

fn place_adrift(
  kept: Vec<(Spot, String)>,
  adrift: Vec<String>,
  shape: Shape,
) -> Result<HomeScreen, Never> {
  let mut home = HomeScreen {
    placed: kept.into_iter().collect(),
  };

  for name in adrift {
    let spot = home.first_free(shape)?;

    home.place(spot, &name)?;
  }

  Ok(home)
}

impl HomeScreen {
  pub fn every(&self) -> Result<impl Iterator<Item = (Spot, &str)>, Never> {
    Ok(
      self
        .placed
        .iter()
        .map(|(spot, name)| (*spot, name.as_str())),
    )
  }

  pub fn first(order: &[String], shape: Shape) -> Result<HomeScreen, Never> {
    let mut home = HomeScreen::default();
    let ordered: BTreeSet<&str> = order.iter().map(String::as_str).collect();
    let ours = APPLICATION
      .into_iter()
      .flat_map(|name| ordered.get(name).copied());
    let rest = order.iter().flat_map(|name| {
      let Ok(preferred) = Identity::<&str>::SCHEMA
        .first_by_key(&APPLICATION, &name.as_str(), |known| *known)
        .run(&mut ());

      match preferred {
        Some(_) => None,
        None => Some(name.as_str()),
      }
    });
    let names = ours.chain(rest);
    let Ok(round) = Ring::round(shape.columns);

    let ring = match round {
      Some(ring) => ring,
      None => return Ok(home),
    };

    let Ok(columns) = ring.many();
    let squares = shape.squares()?;
    let Ok(square_count) = index(squares);

    for (offset, name) in names.take(square_count).enumerate() {
      let Ok(at) = fitted::<_, u32>(offset);
      let Ok(column) = ring.at(at);

      let spot = Spot {
        pane: 0,
        row: at.within_limits_divide(columns),
        column,
      };

      home.place(spot, name)?;
    }

    Ok(home)
  }

  pub fn panes(&self) -> Result<u32, Never> {
    Ok(
      match self
        .placed
        .keys()
        .map(|spot| spot.pane.within_limits_add(1))
        .max()
      {
        Some(panes) => panes,
        None => ONE_EMPTY_PANE,
      },
    )
  }

  pub fn first_free(&self, shape: Shape) -> Result<Spot, Never> {
    let panes = self.panes()?;

    for pane in 0..panes {
      let Ok(found) = self.free_on_pane(pane, shape);

      match found {
        Some(spot) => return Ok(spot),
        None => {}
      }
    }

    Ok(Spot {
      pane: panes,
      row: 0,
      column: 0,
    })
  }

  fn free_on_pane(&self, pane: u32, shape: Shape) -> Result<Option<Spot>, Never> {
    let mut spots = (0..shape.rows)
      .flat_map(|row| (0..shape.columns).map(move |column| Spot { pane, row, column }));

    Ok(spots.find_map(|spot| match self.placed.get(&spot) {
      Some(_) => None,
      None => Some(spot),
    }))
  }

  fn matching<'a>(&'a self, name: &'a str) -> Result<impl Iterator<Item = Spot> + 'a, Never> {
    Ok(self.placed.iter().flat_map(move |(spot, placed)| {
      let Ok(found) = Identity::<&str>::SCHEMA.when_equivalent(&placed.as_str(), &name, || *spot);
      found
    }))
  }

  pub fn where_(&self, name: &str) -> Result<Option<Spot>, Never> {
    let Ok(mut matches) = self.matching(name);
    Ok(matches.next())
  }

  pub fn forget(&mut self, name: &str) -> Result<(), Never> {
    let Ok(matches) = self.matching(name);
    let removed: Vec<_> = matches.collect();

    for spot in removed {
      self.placed.remove(&spot);
    }

    Ok(())
  }

  pub fn followed(&self, leading: &HomeScreen, shape: Shape) -> Result<HomeScreen, Never> {
    let wanted: BTreeSet<&str> = leading.placed.values().map(String::as_str).collect();
    let mut home = HomeScreen {
      placed: self
        .placed
        .iter()
        .flat_map(|(spot, name)| wanted.get(name.as_str()).map(|_| (*spot, name.clone())))
        .collect(),
    };
    let held: BTreeSet<String> = home.placed.values().cloned().collect();

    for name in leading.placed.values() {
      match held.get(name.as_str()) {
        Some(_) => continue,
        None => {}
      }

      let spot = home.first_free(shape)?;

      home.place(spot, name)?;
    }

    Ok(home)
  }

  pub fn occupancy(&self) -> Result<Holding, Never> {
    Ok(match self.placed.first_key_value() {
      Some(_) => Holding::Occupied,
      None => Holding::Empty,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holding {
  Occupied,
  Empty,
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsMultiply, WithinLimitsSubtract};
  use std::io;

  #[derive(Default)]
  struct LayoutFiles {
    entries: BTreeMap<PathBuf, io::Result<Vec<u8>>>,
    reads: Vec<PathBuf>,
  }

  impl Reader for LayoutFiles {
    fn bytes_up_to(&mut self, at: &Path, _limit: u64) -> io::Result<Vec<u8>> {
      self.reads.push(at.to_path_buf());

      match self.entries.get(at) {
        Some(Ok(bytes)) => Ok(bytes.clone()),
        Some(Err(fault)) => Err(io::Error::from(fault.kind())),
        None => Err(io::Error::from(io::ErrorKind::NotFound)),
      }
    }
  }

  #[test]
  fn an_absent_layout_uses_the_other_orientation_but_a_failed_read_does_not() {
    let home = Path::new("/home/someone");
    let Ok(wide) = file(home, console_device_screen::Shape::Wider);
    let Ok(tall) = file(home, console_device_screen::Shape::Taller);
    let saved = "0\t0\t0\tFiles\n";
    let mut files = LayoutFiles::default();
    let _ = files
      .entries
      .insert(tall.clone(), Ok(saved.as_bytes().to_vec()));

    assert_eq!(
      kept(home, console_device_screen::Shape::Wider).run(&mut files),
      Ok(Stored::Text(saved.to_owned())),
    );
    assert_eq!(files.reads.as_slice(), &[wide.clone(), tall]);
    files.reads.clear();

    let denied = io::ErrorKind::PermissionDenied;
    let _ = files
      .entries
      .insert(wide.clone(), Err(io::Error::from(denied)));

    assert_eq!(
      kept(home, console_device_screen::Shape::Wider).run(&mut files),
      Ok(Stored::Failed(io::Error::from(denied).to_string())),
    );
    assert_eq!(files.reads.as_slice(), &[wide]);
  }

  fn count(home: &HomeScreen) -> Result<u32, std::num::TryFromIntError> {
    let Ok(every) = home.every();

    u32::try_from(every.count())
  }

  fn all_on(home: &HomeScreen, shape: Shape) -> Result<On, Never> {
    let Ok(every) = home.every();

    for (spot, _) in every {
      let Ok(position) = spot.on_the_grid(shape);

      match position {
        On::OutsideGrid => return Ok(On::OutsideGrid),
        On::TheGrid => {}
      }
    }

    Ok(On::TheGrid)
  }

  const GRID: Shape = Shape::USUAL;

  #[test]
  fn a_bare_square_is_only_offered_the_picker_by_a_button() {
    assert_eq!(on_a_bare_square(Reached::ByButton), Ok(Bare::Chooses));
    assert_eq!(on_a_bare_square(Reached::ByTouch), Ok(Bare::Waits));
  }

  #[test]
  fn a_square_survives_being_handed_to_another_program() {
    let squares = [
      Spot::FIRST,
      Spot {
        pane: 2,
        row: 1,
        column: 4,
      },
      Spot {
        pane: 0,
        row: 0,
        column: 11,
      },
    ];

    for spot in squares {
      let Ok(said) = spot.serialize();

      assert_eq!(Spot::read(&said), Ok(Some(spot)), "{spot:?}");
    }

    assert_eq!(Spot::read("0.1"), Ok(None), "three numbers or nothing");
    assert_eq!(Spot::read("0.1.2.3"), Ok(None), "three numbers or nothing");
    assert_eq!(Spot::read("zero.one.two"), Ok(None), "numbers, not words");
    assert_eq!(Spot::read(""), Ok(None), "nothing is not a square");
  }

  const COLUMNS: u32 = GRID.columns;
  const ROWS: u32 = GRID.rows;

  #[test]
  fn the_dpad_walks_the_squares_and_falls_off_neither_end() {
    let middle = Spot {
      pane: 1,
      row: 1,
      column: 2,
    };
    assert_eq!(
      moved(middle, Way::Up, 3, GRID),
      Ok(Spot {
        pane: 1,
        row: 0,
        column: 2
      })
    );
    assert_eq!(
      moved(middle, Way::Down, 3, GRID),
      Ok(Spot {
        pane: 1,
        row: 2,
        column: 2
      })
    );
    assert_eq!(
      moved(middle, Way::Left, 3, GRID),
      Ok(Spot {
        pane: 1,
        row: 1,
        column: 1
      })
    );
    assert_eq!(
      moved(middle, Way::Right, 3, GRID),
      Ok(Spot {
        pane: 1,
        row: 1,
        column: 3
      })
    );

    let top = Spot {
      pane: 0,
      row: 0,
      column: 0,
    };
    assert_eq!(
      moved(top, Way::Up, 3, GRID),
      Ok(top),
      "there is nothing above the first row"
    );
    assert_eq!(
      moved(top, Way::Left, 3, GRID),
      Ok(top),
      "nor before the first pane"
    );

    let last = Spot {
      pane: 2,
      row: ROWS.within_limits_subtract(1),
      column: COLUMNS.within_limits_subtract(1),
    };
    assert_eq!(moved(last, Way::Down, 3, GRID), Ok(last));
    assert_eq!(
      moved(last, Way::Right, 3, GRID),
      Ok(last),
      "the panes end where the caller said"
    );
  }

  #[test]
  fn walking_off_the_side_of_a_pane_is_how_the_next_one_is_reached() {
    let last = Spot {
      pane: 0,
      row: 1,
      column: COLUMNS.within_limits_subtract(1),
    };
    let first = Spot {
      pane: 1,
      row: 1,
      column: 0,
    };

    assert_eq!(moved(last, Way::Right, 2, GRID), Ok(first));
    assert_eq!(moved(first, Way::Left, 2, GRID), Ok(last));
  }

  #[test]
  fn a_full_hand_is_offered_the_pane_past_the_end_and_an_empty_one_is_not() {
    let edge = Spot {
      pane: 1,
      row: 0,
      column: COLUMNS.within_limits_subtract(1),
    };
    assert_eq!(moved(edge, Way::Right, 2, GRID), Ok(edge));
    assert_eq!(
      moved(edge, Way::Right, 3, GRID),
      Ok(Spot {
        pane: 2,
        row: 0,
        column: 0
      })
    );
  }

  #[test]
  fn a_swipe_moves_a_whole_pane_and_stops_at_the_ends() {
    let third = Spot {
      pane: 0,
      row: 2,
      column: 3,
    };
    let last = Spot {
      pane: 1,
      row: 0,
      column: 0,
    };

    assert_eq!(
      paned(third, Along::After, 2),
      Ok(Spot {
        pane: 1,
        row: 2,
        column: 3
      })
    );
    assert_eq!(paned(third, Along::Before, 2), Ok(third));
    assert_eq!(paned(last, Along::After, 2), Ok(last));
  }

  #[test]
  fn a_finger_drawn_across_the_squares_turns_the_pane_it_was_drawn_away_from() {
    assert_eq!(
      flicked((400.0, 300.0), (200.0, 310.0)),
      Ok(Flick::Across(Along::After))
    );
    assert_eq!(
      flicked((200.0, 300.0), (400.0, 290.0)),
      Ok(Flick::Across(Along::Before))
    );
  }

  #[test]
  fn a_finger_drawn_up_the_screen_is_not_a_pane_and_a_short_one_is_neither() {
    assert_eq!(flicked((400.0, 500.0), (410.0, 300.0)), Ok(Flick::Upward));
    assert_eq!(flicked((400.0, 500.0), (430.0, 480.0)), Ok(Flick::Nowhere));
    assert_eq!(
      flicked((400.0, 300.0), (410.0, 500.0)),
      Ok(Flick::Nowhere),
      "downward"
    );
  }

  #[test]
  fn a_square_arriving_under_a_still_pointer_is_not_the_pointer_moving() {
    assert_eq!(
      nudged((100.0, 100.0), (100.0, 100.0)),
      Ok(Moved::NotAtAll),
      "the same place"
    );
    assert_eq!(
      nudged((100.0, 100.0), (100.2, 100.2)),
      Ok(Moved::NotAtAll),
      "a rounding"
    );
    assert_eq!(
      nudged((100.0, 100.0), (101.0, 100.0)),
      Ok(Moved::Somewhere),
      "a pixel across"
    );
    assert_eq!(
      nudged((100.0, 100.0), (100.0, 99.0)),
      Ok(Moved::Somewhere),
      "a pixel up"
    );
  }

  #[test]
  fn what_is_placed_is_what_is_written_down_and_read_back() {
    let mut home = HomeScreen::default();
    let Ok(()) = home.place(
      Spot {
        pane: 0,
        row: 0,
        column: 0,
      },
      "Files",
    );
    let Ok(()) = home.place(
      Spot {
        pane: 2,
        row: 1,
        column: 4,
      },
      "Steam",
    );

    assert_eq!(
      home.serialize(),
      Ok("0\t0\t0\tFiles\n2\t1\t4\tSteam\n".to_string())
    );

    let Ok(written) = home.serialize();

    assert_eq!(HomeScreen::read(&written), Ok(home.clone()));
    assert_eq!(
      home.at(Spot {
        pane: 2,
        row: 1,
        column: 4
      }),
      Ok(Some("Steam"))
    );
    assert_eq!(
      home.at(Spot {
        pane: 2,
        row: 1,
        column: 3
      }),
      Ok(None)
    );
  }

  #[test]
  fn a_name_with_spaces_in_it_survives_the_writing_down() {
    let Ok(home) = HomeScreen::read("1\t0\t2\tText Editor\n");
    assert_eq!(
      home.at(Spot {
        pane: 1,
        row: 0,
        column: 2
      }),
      Ok(Some("Text Editor"))
    );
  }

  #[test]
  fn a_line_that_is_not_a_placement_is_not_a_placement() {
    let Ok(home) =
      HomeScreen::read("\nnonsense\n0\t0\n0\t0\t0\t\nx\ty\tz\tFiles\n0\t0\t0\tFiles\n");
    assert_eq!(count(&home), Ok(1));
    assert_eq!(home.at(Spot::FIRST), Ok(Some("Files")));
  }

  #[test]
  fn a_square_this_grid_does_not_have_is_moved_onto_it_rather_than_dropped() {
    let Ok(home) = HomeScreen::read(&format!("0\t0\t{COLUMNS}\tFiles\n0\t{ROWS}\t0\tSteam\n"));

    assert_eq!(
      home.occupancy(),
      Ok(Holding::Occupied),
      "nothing is thrown away by reading"
    );

    let Ok(fitted) = home.fitted(GRID);
    let Ok(every) = fitted.every();
    let names: Vec<&str> = every.map(|(_, name)| name).collect();

    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"Files"), "{names:?}");
    assert!(names.contains(&"Steam"), "{names:?}");
    assert_eq!(
      all_on(&fitted, GRID),
      Ok(On::TheGrid),
      "something is still off the grid"
    );
  }

  #[test]
  fn narrowing_the_grid_folds_what_was_off_it_round_rather_than_over_anything() {
    let mut home = HomeScreen::default();

    for row in 0..GRID.rows {
      for column in 0..GRID.columns {
        let Ok(()) = home.place(
          Spot {
            pane: 0,
            row,
            column,
          },
          &format!("{row}-{column}"),
        );
      }
    }

    let Ok(narrow) = GRID.with_columns(3);
    let Ok(fitted) = home.fitted(narrow);

    let Ok(panes) = fitted.panes();

    assert_eq!(count(&fitted), count(&home), "something was folded over");
    assert_eq!(all_on(&fitted, narrow), Ok(On::TheGrid));
    assert!(panes > 1, "fifteen things do not fit on nine squares");
  }

  #[test]
  fn a_grid_nothing_is_off_leaves_every_square_where_it_was() {
    let mut home = HomeScreen::default();
    let Ok(()) = home.place(
      Spot {
        pane: 0,
        row: 0,
        column: 0,
      },
      "Files",
    );
    let Ok(()) = home.place(
      Spot {
        pane: 1,
        row: 2,
        column: 4,
      },
      "Steam",
    );

    assert_eq!(home.fitted(GRID), Ok(home));
  }

  #[test]
  fn a_far_pane_in_the_file_is_a_home_screen_with_that_many_panes() {
    let Ok(home) = HomeScreen::read("7\t0\t0\tSteam\n");
    assert_eq!(
      home.at(Spot {
        pane: 7,
        row: 0,
        column: 0
      }),
      Ok(Some("Steam"))
    );
    assert_eq!(home.panes(), Ok(8));
  }

  #[test]
  fn there_are_as_many_panes_as_what_is_placed_reaches() {
    let mut home = HomeScreen::default();
    assert_eq!(
      home.panes(),
      Ok(1),
      "an empty home screen is one pane of room"
    );

    let Ok(()) = home.place(
      Spot {
        pane: 2,
        row: 1,
        column: 1,
      },
      "Steam",
    );
    let Ok(()) = home.place(
      Spot {
        pane: 0,
        row: 0,
        column: 0,
      },
      "Files",
    );
    assert_eq!(home.panes(), Ok(3));

    let Ok(()) = home.forget("Files");
    assert_eq!(
      home.panes(),
      Ok(3),
      "an emptied middle pane is still a place"
    );

    let Ok(()) = home.forget("Steam");
    assert_eq!(
      home.panes(),
      Ok(1),
      "the far panes go when the last thing on them does"
    );
  }

  #[test]
  fn a_machine_that_has_never_had_one_opens_on_what_it_uses_most() {
    let order: Vec<String> = ["Aether", "Console Files", "Console Music", "Steam"]
      .iter()
      .map(|said| said.to_string())
      .collect();
    let Ok(home) = HomeScreen::first(&order, GRID);

    assert_eq!(
      home.at(Spot::FIRST),
      Ok(Some("Console Files")),
      "the desktop's own come first"
    );
    assert_eq!(
      home.at(Spot {
        pane: 0,
        row: 0,
        column: 1
      }),
      Ok(Some("Console Music"))
    );

    let third = Spot {
      pane: 0,
      row: 0,
      column: 2,
    };

    assert_eq!(
      home.at(third),
      Ok(Some("Aether")),
      "and the rest in their own order"
    );
    assert_eq!(
      home.at(Spot {
        pane: 0,
        row: 0,
        column: 3
      }),
      Ok(Some("Steam"))
    );
    assert_eq!(count(&home), Ok(4));
  }

  #[test]
  fn one_of_ours_that_is_not_installed_leaves_no_hole() {
    let order: Vec<String> = vec!["Console Music".to_string(), "Steam".to_string()];
    let Ok(home) = HomeScreen::first(&order, GRID);

    assert_eq!(home.at(Spot::FIRST), Ok(Some("Console Music")));
    assert_eq!(
      home.at(Spot {
        pane: 0,
        row: 0,
        column: 1
      }),
      Ok(Some("Steam"))
    );
    assert_eq!(count(&home), Ok(2));
  }

  #[test]
  fn an_application_that_changed_its_name_keeps_its_home_screen_square() {
    let Ok(mut home) = HomeScreen::read("0\t0\t0\tFiles\n0\t0\t1\tNotes\n");
    let Ok(()) = home.update_application_names(|name| match name {
      "Console Files" | "Notes" | "Console Notes" => Some(()),
      _ => None,
    });

    assert_eq!(home.at(Spot::FIRST), Ok(Some("Console Files")));
    assert_eq!(
      home.at(Spot {
        pane: 0,
        row: 0,
        column: 1
      }),
      Ok(Some("Notes"))
    );
  }

  #[test]
  fn the_first_pane_is_as_full_as_it_gets_and_no_fuller() {
    let order: Vec<String> = (0..100).map(|at| format!("App {at}")).collect();
    let Ok(home) = HomeScreen::first(&order, GRID);

    let Ok(every) = home.every();
    let panes: Vec<u32> = every.map(|(spot, _)| spot.pane).collect();

    assert_eq!(
      u32::try_from(panes.len()),
      Ok(ROWS.within_limits_multiply(COLUMNS))
    );
    assert_eq!(panes.as_slice(), vec![0; panes.len()]);
  }

  #[test]
  fn what_is_on_the_home_screen_is_kept_where_state_is_kept() {
    assert_eq!(
      file(
        std::path::Path::new("/home/someone"),
        console_device_screen::Shape::Wider
      ),
      Ok(std::path::PathBuf::from(
        "/home/someone/.local/state/console/home"
      ))
    );
    assert_eq!(
      file(
        std::path::Path::new("/home/someone"),
        console_device_screen::Shape::Taller
      ),
      Ok(std::path::PathBuf::from(
        "/home/someone/.local/state/console/home-taller"
      ))
    );
  }

  #[test]
  fn the_first_free_square_is_the_first_one_reading_across() {
    let mut home = HomeScreen::default();
    assert_eq!(home.first_free(GRID), Ok(Spot::FIRST));

    let Ok(()) = home.place(Spot::FIRST, "Files");
    assert_eq!(
      home.first_free(GRID),
      Ok(Spot {
        pane: 0,
        row: 0,
        column: 1
      })
    );

    let pane_of = ROWS.within_limits_multiply(COLUMNS);

    for (at, name) in (0..pane_of.within_limits_multiply(2)).map(|at| (at, format!("App {at}"))) {
      let pane = at.div_euclid(pane_of);
      let left = at.rem_euclid(pane_of);
      let Ok(()) = home.place(
        Spot {
          pane,
          row: left.div_euclid(COLUMNS),
          column: left.rem_euclid(COLUMNS),
        },
        &name,
      );
    }

    assert_eq!(
      home.first_free(GRID),
      Ok(Spot {
        pane: 2,
        row: 0,
        column: 0
      }),
      "every pane full is answered with a fresh one"
    );
  }

  #[test]
  fn forgetting_a_repeated_name_clears_all_its_spots_and_preserves_other_names() {
    let mut home = HomeScreen::default();
    let second = Spot {
      column: 1,
      ..Spot::FIRST
    };
    let next_pane = Spot {
      pane: 1,
      ..Spot::FIRST
    };
    let Ok(()) = home.place(next_pane, "Files");
    let Ok(()) = home.place(second, "Notes");
    let Ok(()) = home.place(Spot::FIRST, "Files");

    assert_eq!(home.where_("Files"), Ok(Some(Spot::FIRST)));
    let Ok(()) = home.forget("Files");
    assert_eq!(home.at(Spot::FIRST), Ok(None));
    assert_eq!(home.at(next_pane), Ok(None));
    assert_eq!(home.at(second), Ok(Some("Notes")));
  }

  #[test]
  fn an_application_is_found_by_name_and_taken_off_by_name() {
    let mut home = HomeScreen::default();
    let Ok(()) = home.place(
      Spot {
        pane: 1,
        row: 2,
        column: 3,
      },
      "Steam",
    );

    assert_eq!(
      home.where_("Steam"),
      Ok(Some(Spot {
        pane: 1,
        row: 2,
        column: 3
      }))
    );
    assert_eq!(home.where_("Files"), Ok(None));

    let Ok(()) = home.forget("Steam");
    assert_eq!(home.where_("Steam"), Ok(None));
    assert_eq!(home.occupancy(), Ok(Holding::Empty));
  }

  #[test]
  fn what_is_taken_off_is_off() {
    let Ok(mut home) = HomeScreen::first(&["Files".to_string()], GRID);
    let Ok(()) = home.remove(Spot::FIRST);

    assert_eq!(home.occupancy(), Ok(Holding::Empty));
    assert_eq!(home.serialize(), Ok("".to_string()));
  }
}
