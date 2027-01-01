use std::ffi::OsStr;
use std::path::Path;
use std::process::ExitCode;

use console_compositor::{
  Action, DispatchResult, DisplayPower, TileChange, TileColumn, TileEdge, quick_workspace,
  session, theme_borders,
};
use console_core_never::Never;

#[path = "console-compositor/cursor_effect.rs"]
mod cursor_effect;
#[path = "console-compositor/session_input.rs"]
mod session_input;

fn main() -> ExitCode {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  let command = arguments
    .split_first()
    .and_then(|(action, words)| action.to_str().map(|name| (name, words)));

  let Ok(status) = match command {
    Some(("start", [config])) => started(config),
    Some(("cursor-effect", [])) => cursor_status(),
    Some(("quick-workspace", [])) => toggled(),
    Some((quick_workspace::TOGGLE_NAMED, [name])) => named_toggle(name),
    Some(_) | None => later_commands(command),
  };

  status
}

fn started(config: &std::ffi::OsStr) -> Result<ExitCode, Never> {
  let Ok(mut start) = session::start_command(Path::new(config));

  match cursor_effect::prepare(&mut start) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("console-cursor: preparing the plugin: {fault}")
    }
  }

  let Err(fault) = console_device_external_programs::Effect::run(
    console_device_external_programs::replace_process(),
    &mut start,
  );
  console_core_logging::warn!("console-compositor: {fault}");

  Ok(ExitCode::FAILURE)
}

fn cursor_status() -> Result<ExitCode, Never> {
  Ok(match cursor_effect::run(std::io::stdin()) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("console-cursor: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn toggled() -> Result<ExitCode, Never> {
  let Ok(outcome) = quick_workspace::LocalWorkspace::run(quick_workspace::toggle());
  let Ok(status) = report(outcome);

  Ok(status)
}

fn named_toggle(name: &std::ffi::OsStr) -> Result<ExitCode, Never> {
  let target = match name.to_str() {
    Some(target) => target,
    None => {
      console_core_logging::warn!("console-compositor: the workspace name must be UTF-8");
      return Ok(ExitCode::from(2));
    }
  };
  let Ok(outcome) = quick_workspace::LocalWorkspace::run(quick_workspace::toggle_named(target));
  let Ok(status) = report(outcome);

  Ok(status)
}

fn later_commands(command: Option<(&str, &[std::ffi::OsString])>) -> Result<ExitCode, Never> {
  match command {
    Some(("quick-workspace-rules", [])) => printed_rules(),
    Some(("reload", [])) => reloaded(),
    Some(("theme-borders", [])) => print_theme_borders(),
    Some(("session-input", [])) => printed_session_input(),
    Some(_) | None => last_commands(command),
  }
}

fn printed_rules() -> Result<ExitCode, Never> {
  let rules = quick_workspace::LocalWorkspace::run(quick_workspace::rules());

  Ok(match rules {
    Ok(script) => {
      print!("{script}");
      ExitCode::SUCCESS
    }
    Err(fault) => {
      console_core_logging::warn!("console-compositor: reading Quick Workspace apps: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn reloaded() -> Result<ExitCode, Never> {
  let Ok(outcome) =
    console_compositor::LocalCompositor::run(console_compositor::reload_configuration());
  let Ok(status) = report(outcome);

  Ok(status)
}

fn printed_session_input() -> Result<ExitCode, Never> {
  let Ok(script) = session_input::script();
  println!("{script}");

  Ok(ExitCode::SUCCESS)
}

fn last_commands(command: Option<(&str, &[std::ffi::OsString])>) -> Result<ExitCode, Never> {
  match command {
    Some(("tile-place", [column, edge])) => tile_place(column, edge),
    Some(("quick-music", [library, panel])) => music(library, panel),
    Some(("display-on", [])) => powered(DisplayPower::On),
    Some(("display-off", [])) => powered(DisplayPower::Off),
    Some(_) | None => Ok({
      console_core_logging::warn!(
        "usage: console-compositor start CONFIG | display-on | display-off | reload | theme-borders | session-input | tile-place (left|right) (beside|above|below) | quick-workspace | special-workspace NAME | quick-workspace-rules | quick-music LIBRARY PANEL"
      );

      ExitCode::from(2)
    }),
  }
}

fn powered(power: DisplayPower) -> Result<ExitCode, Never> {
  let Ok(outcome) = console_compositor::LocalCompositor::run(power.set());
  let Ok(status) = report(outcome);

  Ok(status)
}

fn tile_place(column: &OsStr, edge: &OsStr) -> Result<ExitCode, Never> {
  let Ok(tile_column) = named_column(column);
  let Ok(tile_edge) = named_edge(edge);

  match (tile_column, tile_edge) {
    (Some(tile_column_2), Some(tile_edge_2)) => placed(tile_column_2, tile_edge_2),
    (None, _) | (_, None) => Ok(ExitCode::from(2)),
  }
}

fn named_column(column: &OsStr) -> Result<Option<TileColumn>, Never> {
  Ok(match column.to_str() {
    Some("left") => Some(TileColumn::Left),
    Some("right") => Some(TileColumn::Right),
    Some(_) | None => {
      console_core_logging::warn!("tile-place expects left or right");
      None
    }
  })
}

fn named_edge(edge: &OsStr) -> Result<Option<TileEdge>, Never> {
  Ok(match edge.to_str() {
    Some("beside") => Some(TileEdge::Beside),
    Some("above") => Some(TileEdge::Above),
    Some("below") => Some(TileEdge::Below),
    Some(_) | None => {
      console_core_logging::warn!("tile-place expects beside, above or below");
      None
    }
  })
}

fn placed(column: TileColumn, edge: TileEdge) -> Result<ExitCode, Never> {
  let Ok(outcome) = console_compositor::LocalCompositor::run(
    Action::Tile(TileChange::Place { column, edge }).dispatch(),
  );
  let Ok(status) = report(outcome);

  Ok(status)
}

#[must_use]
fn print_theme_borders() -> Result<ExitCode, Never> {
  Ok(match theme_borders::Colors::current() {
    Ok(colors) => {
      let Ok(pair) = colors.hex_pair();
      println!("{pair}");
      ExitCode::SUCCESS
    }
    Err(fault) => {
      console_core_logging::warn!("console-compositor: reading theme borders: {fault}");
      ExitCode::FAILURE
    }
  })
}

#[must_use]
fn report(outcome: DispatchResult) -> Result<ExitCode, Never> {
  Ok(match outcome {
    DispatchResult::Success => ExitCode::SUCCESS,
    DispatchResult::Failure(why) => {
      console_core_logging::warn!("console-compositor: {why}");
      ExitCode::FAILURE
    }
  })
}

#[must_use]
fn music(library: &OsStr, panel: &OsStr) -> Result<ExitCode, Never> {
  let Ok(path) = quick_workspace::LocalPlaces::run(quick_workspace::path());
  let Ok(opened) = music_library(path, library);

  match opened {
    Some(status) => Ok(status),
    None => music_panel(panel),
  }
}

fn music_library(
  path: Option<std::path::PathBuf>,
  library: &OsStr,
) -> Result<Option<ExitCode>, Never> {
  Ok(match (path, library.to_str()) {
    (Some(path_2), Some(command)) => {
      let Ok(opened) = loaded_music(&path_2, command);

      opened
    }
    (::core::option::Option::None, _) | (_, ::core::option::Option::None) => None,
  })
}

fn loaded_music(path: &std::path::Path, command: &str) -> Result<Option<ExitCode>, Never> {
  match quick_workspace::LocalFiles::run(quick_workspace::load(path)) {
    Ok(apps) => {
      let Ok(opened) = configured_music(&apps, command);

      Ok(opened)
    }
    Err(fault) => {
      console_core_logging::warn!("could not read Quick Workspace settings: {fault}");

      Ok(None)
    }
  }
}

fn configured_music(
  apps: &quick_workspace::Applications,
  command: &str,
) -> Result<Option<ExitCode>, Never> {
  Ok(
    match console_core_computer_concepts::Equality::from(
      apps.contains_key(quick_workspace::MUSIC),
    ) {
      console_core_computer_concepts::Equality::Equal => {
        let Ok(outcome) =
          console_compositor::LocalCompositor::run(quick_workspace::music(command));
        let Ok(status) = report(outcome);

        Some(status)
      }
      console_core_computer_concepts::Equality::Unequal => None,
    },
  )
}

fn music_panel(panel: &OsStr) -> Result<ExitCode, Never> {
  let Ok(mut command) = console_device_external_programs::command_for(panel);
  let Err(fault) = console_device_external_programs::Effect::run(
    console_device_external_programs::replace_process(),
    &mut command,
  );
  console_core_logging::warn!("could not open the Music panel: {fault}");
  Ok(ExitCode::FAILURE)
}
