//! Folder and viewport state for each place in the Files window.

use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use console_core_arguments::{Command, Flag, Operands, Takes};
use console_operating_system_file_uniform_resource_locators::{path, url};
use console_core_never::Never;
use console_panel_user_interface::page::PagePosition;

pub(crate) const RESUME: Flag = Flag {
  spelling: "--resume-view",
  takes: Takes::Value("STATE"),
  about: "reopen the folders and positions kept in a desktop session",
};

pub const COMMAND: Command = Command {
  name: env!("CARGO_PKG_NAME"),
  about: "the files, as an app",
  flags: &[RESUME],
  operands: Operands::Optional("FOLDER"),
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tab {
  pub folder: PathBuf,
  pub position: PagePosition,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
  pub active: Option<PathBuf>,
  pub tabs: BTreeMap<PathBuf, Tab>,
}

fn folder(value: &str) -> Result<Option<PathBuf>, Never> {
  let Ok(parsed) = path(value);
  Ok(parsed.reject(|path| !path.is_absolute()).reject(|path| {
    path
      .components()
      .any(|part| matches!(part, std::path::Component::ParentDir))
  }))
}

impl View {
  pub fn encode(&self) -> Result<Option<String>, Never> {
    let active = match self.active.as_deref() {
      Some(active) => active,
      None => return Ok(None),
    };
    let Ok(mut text) = url(active);

    for (place, tab) in &self.tabs {
      let selected = tab
        .position
        .key
        .as_deref()
        .reject(|name| Path::new(name).parent() != Some(tab.folder.as_path()));
      let key = match selected {
        Some(file) => {
          let Ok(encoded) = url(Path::new(file));
          encoded
        }
        None => String::new(),
      };
      let Ok(place_url) = url(place);
      let Ok(folder_url) = url(&tab.folder);
      use std::fmt::Write;
      let _written = write!(
        text,
        "\n{place_url}\t{folder_url}\t{}\t{key}",
        tab.position.scroll
      );
    }

    Ok(Some(text))
  }

  pub fn decode(text: &str) -> Result<Option<Self>, Never> {
    let mut lines = text.lines();
    let active = match lines.next() {
      Some(line) => {
        let Ok(active) = folder(line);
        active
      }
      None => None,
    };
    let active_path = match active {
      Some(active_path) => active_path,
      None => return Ok(None),
    };
    let tabs = lines
      .flat_map(|line| {
        let Ok(parsed) = parsed_tab(line);

        parsed
      })
      .collect();

    Ok(Some(Self {
      active: Some(active_path),
      tabs,
    }))
  }
}

fn parsed_tab(line: &str) -> Result<Option<(PathBuf, Tab)>, Never> {
  let mut words = line.split('\t');
  let Ok(roots) = place_and_root(&mut words);
  let (place, root) = match roots {
    Some(pair) => pair,
    None => return Ok(None),
  };
  let Ok(rest) = scroll_and_key(&mut words, &root);

  assemble(place, root, rest)
}

fn place_and_root<'a>(
  words: &mut impl Iterator<Item = &'a str>,
) -> Result<Option<(PathBuf, PathBuf)>, Never> {
  let Ok(place) = placed(words.next());
  let place_3 = match place {
    Some(place_2) => place_2,
    None => return Ok(None),
  };
  let Ok(root) = placed(words.next());
  let root_3 = match root {
    Some(root_2) => root_2,
    None => return Ok(None),
  };

  Ok(Some((place_3, root_3)))
}

fn placed(field: Option<&str>) -> Result<Option<PathBuf>, Never> {
  let field_3 = match field {
    Some(field_2) => field_2,
    None => return Ok(None),
  };

  folder(field_3)
}

fn scroll_and_key<'a>(
  words: &mut impl Iterator<Item = &'a str>,
  root: &Path,
) -> Result<Option<(i32, Option<String>)>, Never> {
  let Ok(scroll) = scrolled(words.next());
  let scroll_3 = match scroll {
    Some(scroll_2) => scroll_2,
    None => return Ok(None),
  };
  let field = match words.next() {
    Some(field) => field,
    None => return Ok(None),
  };
  let Ok(key) = keyed(field, root);

  Ok(Some((scroll_3, key)))
}

fn scrolled(field: Option<&str>) -> Result<Option<i32>, Never> {
  let field_3 = match field {
    Some(field_2) => field_2,
    None => return Ok(None),
  };

  Ok(match field_3.parse::<i32>() {
    Ok(number) => Some(number.max(0)),
    Err(_invalid_scroll) => None,
  })
}

fn keyed(field: &str, root: &Path) -> Result<Option<String>, Never> {
  let Ok(key_path) = folder(field);

  match key_path {
    Some(selected) => named_key(selected, root),
    None => Ok(None),
  }
}

enum ChildOf {
  Yes,
  No,
}

impl From<bool> for ChildOf {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn named_key(selected: PathBuf, root: &Path) -> Result<Option<String>, Never> {
  let fits = ChildOf::from(selected.parent() == Some(root));

  Ok(match fits {
    ChildOf::Yes => selected.to_str().map(str::to_owned),
    ChildOf::No => None,
  })
}

enum Under {
  Yes,
  No,
}

impl From<bool> for Under {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn assemble(
  place: PathBuf,
  root: PathBuf,
  rest: Option<(i32, Option<String>)>,
) -> Result<Option<(PathBuf, Tab)>, Never> {
  let (scroll, key) = match rest {
    Some(pair) => pair,
    None => return Ok(None),
  };

  Ok(match Under::from(root.starts_with(&place)) {
    Under::Yes => Some((
      place,
      Tab {
        folder: root,
        position: PagePosition { key, scroll },
      },
    )),
    Under::No => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_saved_folder_cannot_escape_its_place_through_parent_components() {
    let Ok(decoded) =
      View::decode("file:///home/ada\nfile:///home/ada\tfile:///home/ada/../someone\t120\t");
    assert!(matches!(decoded, Some(view) if view.tabs.is_empty()));
  }

  #[test]
  fn each_tab_keeps_its_folder_and_highlight() {
    let home = PathBuf::from("/home/ada");
    let Ok(folder) = console_device_locations::Folder::Downloads.usual();
    let downloads = home.join(folder);
    let view = View {
      active: Some(downloads.clone()),
      tabs: BTreeMap::from([
        (
          home.clone(),
          Tab {
            folder: home.join("A project"),
            position: PagePosition {
              key: None,
              scroll: 0,
            },
          },
        ),
        (
          downloads.clone(),
          Tab {
            folder: downloads.clone(),
            position: PagePosition {
              key: Some("/home/ada/Downloads/a\nfile.txt".to_owned()),
              scroll: 240,
            },
          },
        ),
      ]),
    };

    let Ok(encoded) = view.encode();
    let decoded = match encoded {
      Some(text) => View::decode(&text),
      None => Ok(None),
    };
    assert_eq!(decoded, Ok(Some(view)));
  }
}
