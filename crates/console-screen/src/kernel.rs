//! What the panel is, asked before there is a compositor to ask.
//!
//! A Lua config's monitor block is read as the compositor starts, which is the
//! one moment nothing can be asked of it -- so the block this desktop ships was
//! one machine's numbers, and a machine with another panel wore them. The kernel
//! is there the whole time: `/sys/class/drm` holds a directory per connector,
//! `status` says whether anything is on the end of it, and the first line of
//! `modes` is the mode the panel says it prefers.
//!
//! That is everything the block needs. The resolution goes in without a rate,
//! because `modes` does not carry one and a compositor handed a resolution alone
//! picks the fastest rate the panel has at it -- so the 144 that used to be
//! written down is the compositor's to find. The other two are what it cannot
//! work out at all: the quarter turn, which is [`Mounted`] off the panel's own
//! mode, and the scale, which is this desktop's canvas over the pixels along the
//! edge the desktop runs across.
//!
//! `console apply` writes it, because an apply is the one thing that happens on
//! a machine before anyone logs into it. The file is not in the manifest for
//! the same reason the controller's router profile is not: what it holds is read
//! off the machine it is on, so a tree that carried a copy would be carrying one
//! machine's answer for all of them again.

use std::path::{Path, PathBuf};

use console_compositor::lua::MonitorRule;
pub use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::{Effect, filesystem};
use console_core_geometry::Size;
use console_core_never::Never;

use crate::{Canvas, INTERNAL, Mounted};

pub const DRM: &str = "/sys/class/drm";

pub const UNDER: &str = "hypr";

pub const NAMED: &str = "monitor.lua";

pub const MODES: &str = "modes";

pub const STATUS: &str = "status";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plugged {
  Into,
  None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panel {
  pub named: String,
  pub mode: Size<u32>,
}

impl Panel {
  pub fn mounted(&self) -> Result<Mounted, Never> {
    Mounted::of(self.mode)
  }

  pub fn width(&self) -> Result<u32, Never> {
    let Ok(mounted) = self.mounted();
    let Ok(transform) = mounted.transform();
    let Ok(picture) = transform.picture_size(self.mode);

    Ok(picture.width)
  }

  pub fn scale(&self, canvas: Canvas) -> Result<f64, Never> {
    let Ok(across) = self.width();

    Ok(f64::from(across) / f64::from(canvas.0.max(1)))
  }

  pub fn block(&self, canvas: Canvas) -> Result<String, Never> {
    let Ok(mounted) = self.mounted();
    let Ok(turned) = mounted.transform();
    let Ok(across) = self.width();
    let Ok(scale) = self.scale(canvas);
    let Ok(how) = how_it_is_mounted(mounted);

    let rule = MonitorRule {
      output: &self.named,
      size: self.mode,
      refresh: None,
      scale: console_compositor::setup::OutputScale(scale),
      transform: turned,
    };
    let Ok(monitor) = rule.lua();
    let Ok(touch) = rule.touch();
    let (wide, tall) = (self.mode.width, self.mode.height);
    let points = canvas.0;

    Ok(format!(
      "\
-- This machine's panel, written by `console apply` out of what the kernel says
-- it is. It is read after the block in hyprland.lua, which is one machine's
-- numbers, so this is the one that stands.
--
-- It prefers {wide}x{tall}, {how}.
--
-- The desktop is drawn {points} points across and the panel has {across} pixels
-- along that edge, which is the scale.
--
-- The mode names no rate, which is deliberate rather than missing: `modes` does
-- not carry one, and a compositor handed a resolution with no rate picks the
-- fastest the panel has at it. The rate was written here once, as 144, by the
-- one machine that has it.
--
-- The touchscreen reports in the panel's own orientation, so it wears the same
-- quarter as the picture does or a finger lands turned. It is said here rather
-- than in hyprland.lua for the same reason the monitor is: a transform written
-- down is one machine's, and this one is read off the panel it is about.
--
-- Editing this is editing a report. The next apply writes it again.
{monitor}
{touch}
"
    ))
  }
}

fn how_it_is_mounted(mounted: Mounted) -> Result<&'static str, Never> {
  Ok(match mounted {
    Mounted::Sideways => "taller than it is wide, so it is turned a quarter",
    Mounted::Upright => "wider than it is tall, so it is not turned",
  })
}

pub fn at(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_core_places::Base::Configuration.application_under(home);

  Ok(ours.join(UNDER).join(NAMED))
}

pub fn connector_name(of: &Path) -> Result<Option<String>, Never> {
  let called = match of.file_name().and_then(std::ffi::OsStr::to_str) {
    Some(called) => called,
    None => return Ok(None),
  };

  Ok(
    called
      .split_once('-')
      .map(|(_card, connector)| connector.to_string()),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn plugged<Dependency: FileSystem>(at: &Path) -> impl Effect<Plugged, Never, Dependency> {
  move |files: &mut Dependency| read_status(at, files)
}

fn read_status(at: &Path, files: &mut impl FileSystem) -> Result<Plugged, Never> {
  let said = match filesystem::read_text(at.join(STATUS)).run(files) {
    Ok(said) => said,
    Err(_nothing_says_so) => return Ok(Plugged::None),
  };

  Ok(match said.trim() {
    "connected" => Plugged::Into,
    _status => Plugged::None,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn mode<Dependency: FileSystem>(
  at: &Path,
) -> impl Effect<Option<Size<u32>>, Never, Dependency> {
  move |files: &mut Dependency| read_mode(at, files)
}

fn read_mode(at: &Path, files: &mut impl FileSystem) -> Result<Option<Size<u32>>, Never> {
  let said = match filesystem::read_text(at.join(MODES)).run(files) {
    Ok(said) => said,
    Err(_no_modes_to_read) => return Ok(None),
  };

  let first = match said.lines().next() {
    Some(first) => first.trim().to_string(),
    None => return Ok(None),
  };

  read_split_once(&first)
}

fn read_split_once(first: &str) -> Result<Option<Size<u32>>, Never> {
  let (wide, tall) = match first.split_once('x') {
    Some(both) => both,
    None => return Ok(None),
  };

  Ok(match (wide.parse(), tall.parse()) {
    (Ok(wide_2), Ok(tall_2)) => Some(Size {
      width: wide_2,
      height: tall_2,
    }),
    (_wide, _tall) => None,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn find_panels<Dependency: FileSystem>(
  under: &Path,
) -> impl Effect<Vec<Panel>, Never, Dependency> {
  move |files: &mut Dependency| read_panels(under, files)
}

fn read_panels(under: &Path, files: &mut impl FileSystem) -> Result<Vec<Panel>, Never> {
  let entries = match filesystem::read_directory(under).run(files) {
    Ok(entries) => entries,
    Err(_no_drm_here) => return Ok(Vec::new()),
  };

  let mut every: Vec<Panel> = Vec::new();

  for at in entries.flatten().map(|entry| entry.path()) {
    let Ok(plugged) = plugged(&at).run(files);

    match plugged {
      Plugged::None => continue,
      Plugged::Into => {}
    }

    let Ok(named) = connector_name(&at);
    let Ok(mode) = mode(&at).run(files);

    match (named, mode) {
      (Some(named_2), Some(mode_2)) => every.push(Panel {
        named: named_2,
        mode: mode_2,
      }),
      (_named, _mode) => {}
    }
  }

  every.sort_by(|one, other| one.named.cmp(&other.named));

  Ok(every)
}

#[must_use = "this effect does nothing until it is run"]
pub fn panel<Dependency: FileSystem>(
  under: &Path,
) -> impl Effect<Option<Panel>, Never, Dependency> {
  move |files: &mut Dependency| {
    let Ok(every) = find_panels(under).run(files);
    let built_in = every.iter().find(|panel| panel.named.starts_with(INTERNAL));
    Ok(built_in.or_else(|| every.first()).cloned())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn here<Dependency: FileSystem>() -> impl Effect<Option<Panel>, Never, Dependency> {
  panel(Path::new(DRM))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn drm(whose: &str, said: &[(&str, &str, &str)]) -> Result<PathBuf, Box<dyn Error>> {
    let at = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(&format!("drm-{whose}")),
    )?;

    for (connector, status, modes) in said {
      #[cfg_attr(
        dylint_lib = "explicit086_no_climbing_join",
        expect(
          explicit086_no_climbing_join,
          reason = "the test fixture supplies literal connector names such as card1-eDP-1"
        )
      )]
      let under = at.join(connector);

      console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::create_folders(&under),
      )?;
      console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
        &under.join(STATUS),
        format!("{status}\n").as_bytes(),
      ))?;
      console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
        &under.join(MODES),
        modes.as_bytes(),
      ))?;
    }

    Ok(at)
  }

  const HANDHELD: &str = "1600x2560\n1600x2560\n";

  const LAPTOP: &str = "1920x1200\n1920x1080\n";

  #[test]
  fn a_connector_is_named_without_the_card_it_is_on() {
    let Ok(named) = connector_name(Path::new("/sys/class/drm/card1-eDP-1"));

    assert_eq!(named, Some("eDP-1".to_string()));
  }

  #[test]
  fn the_mode_a_panel_prefers_is_the_first_one_it_lists() -> Result<(), Box<dyn Error>> {
    let at = drm("preferred", &[("card1-eDP-1", "connected", LAPTOP)])?;
    let Ok(mode) = LocalFiles::run(mode(&at.join("card1-eDP-1")));

    assert_eq!(
      mode,
      Some(Size {
        width: 1920,
        height: 1200
      })
    );

    Ok(())
  }

  #[test]
  fn nothing_is_plugged_into_a_connector_that_says_disconnected() -> Result<(), Box<dyn Error>> {
    let at = drm("unplugged", &[("card1-DP-1", "disconnected", "")])?;
    let Ok(plugged) = LocalFiles::run(plugged(&at.join("card1-DP-1")));

    assert_eq!(plugged, Plugged::None);

    Ok(())
  }

  #[test]
  fn the_panel_is_the_built_in_one_whatever_else_is_plugged_in() -> Result<(), Box<dyn Error>> {
    let at = drm(
      "both",
      &[
        ("card1-DP-1", "connected", "3840x2160\n"),
        ("card1-eDP-1", "connected", HANDHELD),
      ],
    )?;
    let Ok(panel) = LocalFiles::run(panel(&at));

    assert_eq!(
      panel,
      Some(Panel {
        named: "eDP-1".to_string(),
        mode: Size {
          width: 1600,
          height: 2560
        }
      })
    );

    Ok(())
  }

  #[test]
  fn with_no_panel_built_in_it_is_whatever_is_plugged_in() -> Result<(), Box<dyn Error>> {
    let at = drm("external", &[("card1-DP-2", "connected", "1920x1080\n")])?;
    let Ok(panel) = LocalFiles::run(panel(&at));

    assert_eq!(
      panel,
      Some(Panel {
        named: "DP-2".to_string(),
        mode: Size {
          width: 1920,
          height: 1080
        }
      })
    );

    Ok(())
  }

  #[test]
  fn a_machine_with_nothing_connected_says_nothing() -> Result<(), Box<dyn Error>> {
    let at = drm("nothing", &[("card1-HDMI-A-1", "disconnected", "")])?;
    let Ok(panel) = LocalFiles::run(panel(&at));

    assert_eq!(panel, None);

    Ok(())
  }

  #[test]
  fn a_panel_taller_than_it_is_wide_is_turned_and_scaled_on_its_long_edge() {
    let panel = Panel {
      named: "eDP-1".to_string(),
      mode: Size {
        width: 1600,
        height: 2560,
      },
    };
    let Ok(mounted) = panel.mounted();
    let Ok(across) = panel.width();
    let Ok(scale) = panel.scale(crate::DRAWN_AT);

    assert_eq!(mounted, Mounted::Sideways);
    assert_eq!(across, 2560);
    assert!((scale - 2.5).abs() < f64::EPSILON);
  }

  #[test]
  fn a_laptop_panel_is_not_turned_and_is_scaled_on_its_width() {
    let panel = Panel {
      named: "eDP-1".to_string(),
      mode: Size {
        width: 1920,
        height: 1200,
      },
    };
    let Ok(mounted) = panel.mounted();
    let Ok(scale) = panel.scale(crate::DRAWN_AT);

    assert_eq!(mounted, Mounted::Upright);
    assert!((scale - 1.875).abs() < f64::EPSILON);
  }

  #[test]
  fn the_block_names_the_connector_the_turn_and_the_scale_and_no_mode() {
    let panel = Panel {
      named: "eDP-1".to_string(),
      mode: Size {
        width: 1600,
        height: 2560,
      },
    };
    let Ok(block) = panel.block(crate::DRAWN_AT);

    assert!(block.contains(
            r#"hl.monitor({ output = "eDP-1", mode = "1600x2560", position = "auto", scale = 2.5, transform = 1 })"#
        ));
    assert!(!block.contains("1600x2560@"));
  }

  #[test]
  fn the_finger_is_read_through_the_same_quarter_the_picture_is_drawn_at() {
    for (mode, transform) in [
      (
        Size {
          width: 1600,
          height: 2560,
        },
        1,
      ),
      (
        Size {
          width: 1920,
          height: 1200,
        },
        0,
      ),
    ] {
      let panel = Panel {
        named: "eDP-1".to_string(),
        mode,
      };
      let Ok(block) = panel.block(crate::DRAWN_AT);

      assert!(
                block.contains(&format!(
                    r#"hl.config({{ input = {{ touchdevice = {{ output = "eDP-1", transform = {transform} }} }} }})"#
                )),
                "{block}"
            );
    }
  }

  #[test]
  fn the_file_is_beside_the_compositors_own_in_this_desktops_directory() {
    let Ok(at) = at(Path::new("/home/ada"));

    assert_eq!(
      at,
      PathBuf::from("/home/ada/.config/console/hypr/monitor.lua")
    );
  }
}
