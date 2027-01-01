//! Only the native compositor consumes these persistent preferences.
//! Keep the live layout controls available if the saved file cannot be read.

use super::{Choice, Selection, display_task, named_picker};
use crate::display::hardware::{self, ADAPTIVE_SYNC, HDR, Hardware};
use console_compositor::setup::Output;
use console_compositor::socket::Connection;
use console_core_display_modes::{DynamicRange, SyncMode};
use console_core_never::Never;
use console_core_schema::{Choices, Schema};
use console_device_internal_programs::InternalProgram;
use console_operating_system_atomic_writes::LocalFiles;
use console_panel_user_interface::page::{Aside, Row};
use console_program_contract::Command;

pub(super) fn append(
  rows: &mut Vec<Row>,
  display: &Output,
  outputs: &[Output],
) -> Result<(), Never> {
  let Ok(control) = console_compositor::LocalCompositor::run(Connection::native_control);
  let Some(_native) = control else {
    return Ok(());
  };
  let saved = hardware::directory().and_then(|folder| LocalFiles::run(hardware::read(&folder)));
  match saved {
    Ok(settings) => preferences(rows, display, outputs, &settings),
    Err(fault) => {
      console_core_logging::warn!("cannot read compositor hardware preferences: {fault}");
      let Ok(row) = Row::text("Saved display settings", Aside("Check compositor.json"));
      rows.push(row);
      Ok(())
    }
  }
}

fn option(label: &str, current: Selection, args: &[&str]) -> Result<Choice, Never> {
  let command = match current {
    Selection::Current => None,
    Selection::Available => {
      let Ok(runs) = Command::internal(InternalProgram::Display, args);
      let Ok(task) = display_task(runs);
      Some(task)
    }
  };
  Ok(Choice {
    label: label.to_owned(),
    command,
  })
}

fn signal<T: Copy + PartialEq>(
  display: &Output,
  name: &str,
  operation: &str,
  schema: Choices<T>,
  current: T,
  label: impl Fn(T) -> &'static str,
) -> Result<Row, Never> {
  let Ok(variants) = schema.describe();
  let offered = variants
    .iter()
    .map(|variant| {
      let Ok(choice) = option(
        label(variant.value),
        Selection::from(current == variant.value),
        &[operation, &display.connector, variant.encoded],
      );
      choice
    })
    .collect();
  named_picker(name, offered)
}

fn preferences(
  rows: &mut Vec<Row>,
  display: &Output,
  outputs: &[Output],
  saved: &Hardware,
) -> Result<(), Never> {
  let Ok(heading) = Row::naming("Saved compositor settings", Aside(""));
  rows.push(heading);
  let Ok(current) = saved.signal(&display.connector);
  let Ok(sync) = signal(
    display,
    "Adaptive sync",
    "adaptive-sync",
    ADAPTIVE_SYNC,
    current.adaptive_sync,
    |value| match value {
      SyncMode::Default => "Automatic",
      SyncMode::On => "On",
      SyncMode::Off => "Off",
    },
  );
  let Ok(range) = signal(
    display,
    "Dynamic range",
    "hdr",
    HDR,
    current.hdr,
    |value| match value {
      DynamicRange::Sdr => "SDR",
      DynamicRange::Hdr10 => "HDR10",
    },
  );
  rows.extend([sync, range]);
  let Ok(mirror) = mirrors(display, outputs, saved);
  rows.extend(mirror);
  let Ok(()) = routes(rows, outputs, saved);
  for card in &saved.additional_drm_cards {
    let Ok(row) = Row::text("Additional graphics card", Aside(&format!("card{card}")));
    rows.push(row);
  }
  for size in &saved.virtual_outputs {
    let Ok(row) = Row::text(
      "Headless display",
      Aside(&format!("{} × {}", size.width, size.height)),
    );
    rows.push(row);
  }
  Ok(())
}

fn mirrors(display: &Output, outputs: &[Output], saved: &Hardware) -> Result<Option<Row>, Never> {
  let Ok(current) = saved.mirror(&display.connector);
  let Ok(extend) = option(
    "Independent",
    Selection::from(current.is_none()),
    &["extend", &display.connector],
  );
  let mut offered = vec![extend];
  let Ok(sources) = crate::display::mirror_sources(display, outputs);
  for source in sources {
    let mut candidate = saved.clone();
    let Ok(()) = candidate.set_mirror(display.connector.clone(), Some(source.connector.clone()));
    match hardware::HARDWARE.check(&candidate) {
      Err(_chain) => continue,
      Ok(()) => {}
    }
    let Ok(choice) = option(
      &source.connector,
      Selection::from(current == Some(&source.connector)),
      &["mirror", &display.connector, &source.connector],
    );
    offered.push(choice);
  }
  let Ok(()) = keep_missing(&mut offered, current);
  match offered.len() {
    0 | 1 => Ok(None),
    _ => named_picker("Saved mirror source", offered).map(Some),
  }
}

fn keep_missing(offered: &mut Vec<Choice>, current: Option<&str>) -> Result<(), Never> {
  match (
    current,
    offered.iter().any(|choice| choice.command.is_none()),
  ) {
    (Some(connector), false) => {
      let Ok(choice) = option(
        &format!("{connector} (disconnected)"),
        Selection::Current,
        &[],
      );
      offered.push(choice);
    }
    (None, _) | (Some(_), true) => {}
  }
  Ok(())
}

fn routes(rows: &mut Vec<Row>, outputs: &[Output], saved: &Hardware) -> Result<(), Never> {
  for (device, target) in &saved.touchscreens {
    let Ok(auto) = option(
      "Automatic",
      Selection::Available,
      &["automatic-touch", device],
    );
    let Ok(disabled) = option(
      "Disabled",
      Selection::from(target.is_none()),
      &["disable-touch", device],
    );
    let mut offered = vec![auto, disabled];
    for output in outputs {
      let Ok(choice) = option(
        &output.connector,
        Selection::from(target.as_ref() == Some(&output.connector)),
        &["touch", device, &output.connector],
      );
      offered.push(choice);
    }
    let Ok(()) = keep_missing(&mut offered, target.as_deref());
    let Ok(row) = named_picker(&format!("Touch · {device}"), offered);
    rows.push(row);
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_compositor::setup::Outputs;
  use console_core_schema::Codec;

  #[test]
  fn choices_preserve_disconnected_routes_and_exclude_saved_mirror_chains()
  -> Result<(), Box<dyn std::error::Error>> {
    let displays = console_compositor::read(
      Outputs,
      r#"[
      {"id":0,"name":"A","width":1280,"height":800,"refreshRate":60,"x":0,"y":0,"scale":1,"transform":0},
      {"id":1,"name":"B","width":1280,"height":800,"refreshRate":60,"x":1280,"y":0,"scale":1,"transform":0}
    ]"#,
    )?;
    let saved = hardware::HARDWARE.decode(r#"{
      "version":1,"outputs":{"A":{"signal":{"adaptive_sync":"on","hdr":"hdr10"}},"B":{"mirror":"C"}},
      "touchscreens":{"Pen":"C"},"additional_drm_cards":[2]
    }"#)?;
    let mut rows = Vec::new();
    let Ok(()) = preferences(
      &mut rows,
      displays.first().ok_or("no display")?,
      &displays,
      &saved,
    );
    let choice = |name| {
      rows
        .iter()
        .find(|row| row.says == name)
        .and_then(|row| row.choices.as_ref())
    };
    assert_eq!(choice("Adaptive sync").ok_or("adaptive sync")?.chosen, 2);
    assert_eq!(choice("Dynamic range").ok_or("dynamic range")?.chosen, 1);
    assert!(choice("Saved mirror source").is_none());
    let pen = choice("Touch · Pen").ok_or("touch route")?;
    assert_eq!(
      pen.said,
      ["Automatic", "Disabled", "A", "B", "C (disconnected)"]
    );
    assert_eq!(pen.chosen, 4);
    Ok(())
  }
}
