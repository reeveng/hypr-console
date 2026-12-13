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
  let power = match command {
    Some(("start", [config])) => {
      let Ok(mut start) = session::start_command(Path::new(config));

      match cursor_effect::prepare(&mut start) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("console-cursor: preparing the plugin: {fault}")
        }
      }

      let Err(fault) = console_core_external_programs::Effect::run(
        console_core_external_programs::replace_process(),
        &mut start,
      );
      console_core_logging::warn!("console-compositor: {fault}");

      return ExitCode::FAILURE;
    }
    Some(("cursor-effect", [])) => {
      return match cursor_effect::run(std::io::stdin()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          console_core_logging::warn!("console-cursor: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    Some(("quick-workspace", [])) => {
      let Ok(outcome) = quick_workspace::LocalWorkspace::run(quick_workspace::toggle());
      let Ok(status) = report(outcome);

      return status;
    }
    Some((quick_workspace::TOGGLE_NAMED, [name])) => {
      let target = match name.to_str() {
        Some(target) => target,
        None => {
          console_core_logging::warn!("console-compositor: the workspace name must be UTF-8");
          return ExitCode::from(2);
        }
      };
      let Ok(outcome) =
        quick_workspace::LocalWorkspace::run(quick_workspace::toggle_named(target));
      let Ok(status) = report(outcome);

      return status;
    }
    Some(("quick-workspace-rules", [])) => {
      let rules = quick_workspace::LocalWorkspace::run(quick_workspace::rules());

      return match rules {
        Ok(script) => {
          print!("{script}");
          ExitCode::SUCCESS
        }
        Err(fault) => {
          console_core_logging::warn!(
            "console-compositor: reading Quick Workspace apps: {fault}"
          );
          ExitCode::FAILURE
        }
      };
    }
    Some(("reload", [])) => {
      let Ok(outcome) =
        console_compositor::LocalCompositor::run(console_compositor::reload_configuration());
      let Ok(status) = report(outcome);

      return status;
    }
    Some(("theme-borders", [])) => {
      let Ok(status) = print_theme_borders();

      return status;
    }
    Some(("session-input", [])) => {
      let Ok(script) = session_input::script();
      println!("{script}");

      return ExitCode::SUCCESS;
    }
    Some(("tile-place", [column, edge])) => {
      let Ok(status) = tile_place(column, edge);

      return status;
    }
    Some(("quick-music", [library, panel])) => {
      let Ok(status) = music(library, panel);

      return status;
    }
    Some(("display-on", [])) => DisplayPower::On,
    Some(("display-off", [])) => DisplayPower::Off,
    Some(_) | None => {
      console_core_logging::warn!(
        "usage: console-compositor start CONFIG | display-on | display-off | reload | theme-borders | session-input | tile-place (left|right) (above|below) | quick-workspace | special-workspace NAME | quick-workspace-rules | quick-music LIBRARY PANEL"
      );

      return ExitCode::from(2);
    }
  };
  let Ok(outcome) = console_compositor::LocalCompositor::run(power.set());
  let Ok(status) = report(outcome);

  status
}

fn tile_place(column: &OsStr, edge: &OsStr) -> Result<ExitCode, Never> {
  let tile_column = match column.to_str() {
    Some("left") => TileColumn::Left,
    Some("right") => TileColumn::Right,
    Some(_) | None => {
      console_core_logging::warn!("tile-place expects left or right");
      return Ok(ExitCode::from(2));
    }
  };
  let tile_edge = match edge.to_str() {
    Some("above") => TileEdge::Above,
    Some("below") => TileEdge::Below,
    Some(_) | None => {
      console_core_logging::warn!("tile-place expects above or below");
      return Ok(ExitCode::from(2));
    }
  };
  let Ok(outcome) = console_compositor::LocalCompositor::run(
    Action::Tile(TileChange::Place {
      column: tile_column,
      edge: tile_edge,
    })
    .dispatch(),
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

  match (path, library.to_str()) {
    (Some(path_2), Some(command)) => {
      match quick_workspace::LocalFiles::run(quick_workspace::load(&path_2)) {
        Ok(apps) => match apps.contains_key(quick_workspace::MUSIC).then_some(command) {
          Some(library_command) => {
            let Ok(outcome) =
              console_compositor::LocalCompositor::run(quick_workspace::music(library_command));
            return report(outcome);
          }
          None => {}
        },
        Err(fault) => {
          console_core_logging::warn!("could not read Quick Workspace settings: {fault}")
        }
      }
    }
    (::core::option::Option::None, _) | (_, ::core::option::Option::None) => {}
  }

  let Ok(mut command) = console_core_external_programs::command_for(panel);
  let Err(fault) = console_core_external_programs::Effect::run(
    console_core_external_programs::replace_process(),
    &mut command,
  );
  console_core_logging::warn!("could not open the Music panel: {fault}");
  Ok(ExitCode::FAILURE)
}
