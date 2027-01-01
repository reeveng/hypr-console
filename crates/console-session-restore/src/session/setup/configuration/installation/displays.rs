use super::super::Profile;
use super::{Checked, Configuration, Identity, Panel, Refine, Schema, bounded_sequence, invalid};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_schema::Effect;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MonitorIdentity {
  Anonymous,
  Include,
}

impl MonitorIdentity {
  pub(super) fn project(self, document: &mut Configuration) -> Result<(), Never> {
    match self {
      Self::Anonymous => document.displays.clear(),
      Self::Include => {
        for profile in &mut document.displays {
          profile.workspaces.clear();

          for screen in &mut profile.screens.0 {
            screen.active = None;
          }
        }
      }
    }
    Ok(())
  }

  pub(super) fn check(self, document: &Configuration) -> io::Result<()> {
    match (self, document.displays.as_slice()) {
      (Self::Anonymous, [_, ..]) => {
        return Err(invalid("monitor identifiers require explicit selection"));
      }
      (_, []) => return Ok(()),
      (Self::Include, [_, ..]) => {}
    }

    for profile in &document.displays {
      profile
        .workspaces
        .is_empty()
        .then_some(())
        .ok_or_else(|| invalid("workspace names are local"))?;

      for screen in profile.screens.iter() {
        screen
          .active
          .is_none()
          .then_some(())
          .ok_or_else(|| invalid("active workspaces are local"))?;
        let id = &screen.display;

        for text in [&id.make, &id.model, &id.serial] {
          identifier(text)?;
        }

        match id.connector.as_deref() {
          Some(name) => connector(name)?,
          None => {}
        }
      }
    }

    Ok(())
  }
}

fn bounded_identifier(text: &str) -> io::Result<()> {
  (text.len() <= 128)
    .then_some(())
    .ok_or_else(|| invalid("long monitor identifier"))
}

fn connector(name: &str) -> io::Result<()> {
  match name.find(':') {
    None => identifier(name),
    Some(_) => {
      bounded_identifier(name)?;
      console_compositor::setup::check_connector(name)
        .map_err(|_| invalid("invalid monitor connector"))
    }
  }
}

fn identifier(text: &str) -> io::Result<()> {
  bounded_identifier(text)?;

  for character in text.chars() {
    (character.is_alphanumeric() || " ._+()-".contains(character))
      .then_some(())
      .ok_or_else(|| invalid("invalid monitor identifier"))?;
  }

  Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
  #[serde(deserialize_with = "bounded_sequence::<_, _, 16>")]
  pub outputs: Vec<Output>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
  pub built_in: Panel,
  pub mode: (i64, i64),
  pub refresh: f64,
  pub position: (i64, i64),
  pub scale: f64,
  pub transform: i64,
  #[doc = "Zero-based index in this layout. A mirror must refer directly to a source."]
  #[serde(skip_serializing_if = "Option::is_none")]
  pub mirror: Option<u16>,
}

pub const LAYOUT: Checked<Layout> = Refine {
  schema: Identity::SCHEMA,
  rule: |layout| {
    (1..=16)
      .contains(&layout.outputs.len())
      .then_some(())
      .ok_or_else(|| invalid("invalid output count"))?;

    for output in &layout.outputs {
      match (
        output.mode,
        output.position,
        output.scale,
        output.refresh,
        output.transform,
      ) {
        (
          (1..=65535, 1..=65535),
          (-1048576..=1048576, -1048576..=1048576),
          0.25..=16.0,
          1.0..=2000.0,
          0..=7,
        ) => {}
        _ => return Err(invalid("invalid portable display geometry")),
      }

      let slot = match output.mirror {
        Some(source) => source,
        None => continue,
      };
      let Ok(position) = index(slot);
      let target = layout
        .outputs
        .get(position)
        .ok_or_else(|| invalid("missing mirror source"))?;
      target
        .mirror
        .is_none()
        .then_some(())
        .ok_or_else(|| invalid("cannot mirror a mirror"))?;
    }

    Ok(())
  },
};

pub(super) fn capture(profiles: &[Profile]) -> io::Result<Vec<Layout>> {
  let mut layouts = Vec::new();

  for profile in profiles {
    (profile.screens.len() <= 16)
      .then_some(())
      .ok_or_else(|| invalid("too many displays"))?;
    let mut outputs = Vec::new();

    for screen in profile.screens.iter() {
      let geometry = &screen.geometry;
      let mirror = match &geometry.mirror {
        Some(id) => {
          let Ok(slot) = Identity::SCHEMA
            .position_by_key(&profile.screens, id, |s| &s.display)
            .run(&mut ());
          let position = slot.ok_or_else(|| invalid("missing mirror source"))?;
          let slot = u16::try_from(position).map_err(|_| invalid("invalid mirror source"))?;
          Some(slot)
        }
        None => None,
      };
      let Ok(built_in) = screen
        .specifications
        .panel(screen.display.connector.as_deref());
      outputs.push(Output {
        built_in,
        mode: geometry.mode,
        refresh: f64::from(geometry.refresh),
        position: geometry.position,
        scale: f64::from(geometry.scale),
        transform: geometry.transform,
        mirror,
      });
    }

    let layout = Layout { outputs };
    let Ok(found) = Identity::SCHEMA.first_in(&layouts, &layout).run(&mut ());

    match found {
      Some(_) => {}
      None => {
        (layouts.len() < 64)
          .then_some(())
          .ok_or_else(|| invalid("too many layouts"))?;
        layouts.push(layout);
      }
    }
  }

  Ok(layouts)
}
