//! One module per language the palette has to be spoken in.
//!
//! A stylesheet, a Lua table, a TOML file, an ini file, a shell script and a
//! browser cannot share a variable with each other, but most of them can
//! import a file written in their own language. So each module here writes one
//! small palette file, and the rest of the desktop imports whichever of them
//! speaks its own.
//!
//! Every function here is the same shape: a palette in, the text of a file
//! out. None of them touches the disk, so all of them can be read and tested
//! without a machine to write to.

pub mod alacritty;
pub mod breeze;
pub mod gtk;
pub mod hyprland;
pub mod icon;
pub mod kde;
pub mod librewolf;
pub mod paper;
pub mod shell;

use console_core_color::Short;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use std::path::{Path, PathBuf};

use crate::palette::Palette;
use crate::terminal::Terminal;

pub const ROLES: [&str; 17] = [
  "night", "ground", "panel", "fill", "edge", "text", "soft", "pink", "rose", "mauve", "lilac",
  "sky", "mint", "leaf", "butter", "peach", "coral",
];

pub fn widest(names: &[&str]) -> Result<u32, Never> {
  Ok(match names.iter().map(|name| name.len()).max() {
    Some(widest) => {
      let Ok(widest_2) = fitted(widest);

      widest_2
    }
    None => NOTHING_TO_LINE_UP,
  })
}

const NOTHING_TO_LINE_UP: u32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
  Whole,
  Region,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
  pub path: PathBuf,
  pub how: How,
  pub body: String,
}

pub fn everywhere(
  files: &Path,
  palette: &Palette,
  terminal: &Terminal,
) -> Result<Vec<Written>, Short> {
  let home = files.join("home/@user@");

  outputs(&home, Target::Repository(files), palette, terminal)
}

pub(crate) enum Target<'a> {
  Repository(&'a Path),
  Installed(&'a Path),
}

pub(crate) fn outputs(
  home: &Path,
  target: Target<'_>,
  palette: &Palette,
  terminal: &Terminal,
) -> Result<Vec<Written>, Short> {
  let Ok(ours) = console_core_places::Base::Configuration.application_under(home);
  let browser = home.join(".librewolf/console");
  let css = gtk::spend(palette)?;
  let stylesheet = librewolf::stylesheet(palette)?;
  let Ok(colors) = alacritty::spend(terminal);
  let whole = |path: PathBuf, body: String| Written {
    path,
    how: How::Whole,
    body,
  };
  let region = |path: PathBuf, body: String| Written {
    path,
    how: How::Region,
    body,
  };

  let mut written = vec![
    whole(ours.join("palette.css"), css),
    whole(ours.join("palette.toml"), colors),
    whole(browser.join("chrome/palette.css"), stylesheet),
  ];

  let (system, user) = match target {
    Target::Repository(files) => {
      let sh = shell::spend(palette)?;
      written.push(whole(files.join("usr/local/lib/console/palette.sh"), sh));

      (files, browser.join("user.ts"))
    }
    Target::Installed(system) => (system, browser.join("user.js")),
  };
  let kdeglobals = kde::spend(palette)?;
  let preferences = librewolf::preferences(palette)?;
  let (hypr, paper, icon) = system_spent(palette)?;

  written.extend([
    whole(ours.join("kdeglobals"), format!("{kdeglobals}\n")),
    region(home.join(".config/kdeglobals"), kdeglobals),
    region(user, preferences),
    region(ours.join("hypr/hyprland.lua"), hypr),
    region(system.join("etc/systemd/user/console-paper.service"), paper),
    whole(system.join("usr/share/icons/console-placeholder.svg"), icon),
  ]);

  Ok(written)
}

fn system_spent(palette: &Palette) -> Result<(String, String, String), Short> {
  let hypr = hyprland::spend(palette)?;
  let paper = paper::spend(palette)?;
  let icon = icon::spend(palette)?;

  Ok((hypr, paper, icon))
}

#[cfg(test)]
pub mod tests {
  use console_core_iteration::reject::*;
  use super::*;
  use crate::configuration::Configuration;
  use std::error::Error;

  const DECLARED: &str = include_str!("../../../../theme/palette.toml");

  pub fn declared_palette() -> Result<Configuration, Box<dyn Error>> {
    let declared = toml::from_str(DECLARED)?;

    Ok(declared)
  }

  pub fn blossom() -> Result<Palette, Box<dyn Error>> {
    let declared = declared_palette()?;
    let palette = crate::palette::resolve(&declared.color)?;

    Ok(palette)
  }

  fn spent() -> Result<Vec<Written>, Box<dyn Error>> {
    let configuration = declared_palette()?;
    let palette = blossom()?;
    let terminal = Terminal::of(&configuration, &palette)?;
    let written = everywhere(Path::new("files"), &palette, &terminal)?;

    Ok(written)
  }

  fn installed() -> Result<Vec<Written>, Box<dyn Error>> {
    let configuration = declared_palette()?;
    let palette = blossom()?;
    let terminal = Terminal::of(&configuration, &palette)?;
    let system = Path::new("files");
    let home = system.join("home/@user@");
    let written = outputs(&home, Target::Installed(system), &palette, &terminal)?;

    Ok(written)
  }

  #[test]
  fn installed_files_keep_the_base_shell_palette_and_use_user_js() -> Result<(), Box<dyn Error>> {
    let mut expected = spent()?;
    let shell = Path::new("files/usr/local/lib/console/palette.sh");
    let user = Path::new("files/home/@user@/.librewolf/console/user.ts");
    assert_eq!(expected.len(), 10);
    expected.retain(|file| file.path != shell);
    let preferences = expected
      .iter_mut()
      .find(|file| file.path == user)
      .ok_or("missing browser preferences")?;
    preferences.path.set_extension("js");
    let live = installed()?;

    assert_eq!(live.len(), 9);
    assert_eq!(live, expected);

    Ok(())
  }

  #[test]
  fn no_file_is_written_twice() -> Result<(), Box<dyn Error>> {
    let written = spent()?;
    let mut paths: Vec<&PathBuf> = written.iter().map(|file| &file.path).collect();
    paths.sort();
    let once = {
      let mut seen = paths.clone();
      seen.dedup();
      seen
    };
    assert_eq!(paths.len(), once.len(), "a file is written twice");

    Ok(())
  }

  #[test]
  fn nothing_written_whole_is_empty() -> Result<(), Box<dyn Error>> {
    let spent = spent()?;

    for written in spent.iter().reject(|file| file.how != How::Whole) {
      assert!(
        !written.body.trim().is_empty(),
        "{:?} is empty",
        written.path
      );
    }

    Ok(())
  }

  #[test]
  fn a_whole_file_ends_in_a_newline_and_a_spliced_block_does_not() -> Result<(), Box<dyn Error>> {
    let spent = spent()?;

    for written in spent {
      match written.how {
        How::Whole => assert!(
          written.body.ends_with('\n'),
          "{:?} is a whole file and does not end in a newline",
          written.path
        ),
        How::Region => assert!(
          !written.body.ends_with('\n'),
          "{:?} is a block to splice and ends in a newline",
          written.path
        ),
      }
    }

    Ok(())
  }

  #[test]
  fn every_language_the_desktop_speaks_gets_a_palette() -> Result<(), Box<dyn Error>> {
    let spent = spent()?;

    let paths: Vec<String> = spent
      .iter()
      .map(|file| file.path.display().to_string())
      .collect();
    let Ok(ours) =
      console_core_places::Base::Configuration.application_under(std::path::Path::new(""));

    for wanted in [
      ours.join("palette.css").display().to_string(),
      ours.join("palette.toml").display().to_string(),
      "chrome/palette.css".to_string(),
      "usr/local/lib/console/palette.sh".to_string(),
    ] {
      assert!(
        paths.iter().any(|path| path.contains(&wanted)),
        "{wanted} is not written"
      );
    }

    Ok(())
  }

  #[test]
  fn nothing_is_written_outside_the_tree_it_was_given() -> Result<(), Box<dyn Error>> {
    let spent = spent()?;

    for written in spent {
      assert!(
        written.path.starts_with("files"),
        "{:?} is written outside files/",
        written.path
      );
    }

    Ok(())
  }
}
