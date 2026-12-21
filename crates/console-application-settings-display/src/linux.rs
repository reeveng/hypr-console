use crate::DisplaySettings;
use crate::{learned, light, page::SCREENS, screen};
use crate::{learned::Following, size::Size, turning::Turn};
use console_application_settings_controls::Linux;
use console_compositor::setup::Output;
use console_compositor::setup::Outputs;
use console_core_atomic_writes::LocalFiles;
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_places::LocalPlaces;
use console_events::again::Worth;
use console_home_screen::shape::Shape;
use console_night_light::NightShift;
use console_panel_user_interface::before::{LocalObservations, last};
use console_panel_user_interface::page::Row;
use console_program_contract::Command;
use std::cmp::Ordering;

impl DisplaySettings for Linux {
  fn outputs() -> Result<Vec<Output>, Never> {
    crate::page::refreshed_outputs(|| {
      let Ok(observations) = console_panel_user_interface::before::LocalObservations::new();
      console_compositor::Effect::run(
        crate::read_outputs(),
        &mut (console_compositor::LocalCompositor::default(), observations),
      )
    })
  }

  fn cached_outputs() -> Result<Vec<Output>, Never> {
    let Ok(screens) = LocalObservations::run(last(SCREENS));
    let outputs = match console_compositor::read(Outputs, &screens) {
      Ok(outputs) => outputs,
      Err(_missing_or_invalid_cache) => Vec::new(),
    };
    Ok(outputs)
  }

  fn changed(line: &str) -> Result<Worth, Never> {
    use console_compositor::events::{CompositorEvent, OutputChange};

    let Ok(event) = console_compositor::events::read(line);
    let Ok(outputs) = console_compositor::events::outputs_changed(line);
    Ok(match (outputs, event) {
      (OutputChange::Modified, _)
      | (OutputChange::Unchanged, CompositorEvent::ConfigurationReloaded) => Worth::Querying,
      (
        OutputChange::Unchanged,
        CompositorEvent::WindowOpened(_)
        | CompositorEvent::WindowClosed(_)
        | CompositorEvent::WindowRenamed(_)
        | CompositorEvent::WindowMoved
        | CompositorEvent::WindowFloated
        | CompositorEvent::WindowPinned
        | CompositorEvent::WindowFilled
        | CompositorEvent::WindowFocused
        | CompositorEvent::LayerOpened
        | CompositorEvent::LayerClosed
        | CompositorEvent::WorkspaceChanged
        | CompositorEvent::ScreenFocused
        | CompositorEvent::Ignored,
      ) => Worth::Ignoring,
    })
  }

  fn brightness() -> Result<Option<i32>, Never> {
    brightness()
  }

  fn adjust(step: i32) -> Result<(), Never> {
    dim(step)
  }

  fn warmth() -> Result<NightShift, Never> {
    warmth()
  }

  fn following() -> Result<Option<Following>, Never> {
    room()
  }

  fn auto_brightness() -> Result<Command, Never> {
    Command::internal(InternalProgram::Brightness, &["follow-or-not"])
  }

  fn night_shift(next: NightShift) -> Result<Command, Never> {
    let word = match next {
      NightShift::Off => "off",
      NightShift::Scheduled => "scheduled",
      NightShift::On => "on",
    };
    Command::internal(InternalProgram::NightShift, &[word])
  }

  fn zoom(connector: Option<&str>, size: Size) -> Result<Command, Never> {
    let Ok(word) = size.written();
    scale(connector, word)
  }

  fn rotate(connector: Option<&str>, turn: Turn) -> Result<Command, Never> {
    let Ok(word) = turn.written();
    scale(connector, word)
  }

  fn monitor_settings(output: &Output, all: &[Output]) -> Result<Vec<Row>, Never> {
    crate::display::rows::settings(output, all)
  }

  fn grid(standing: Option<console_screen::Shape>) -> Result<Shape, Never> {
    match standing {
      Some(shape) => home_shape_at(shape),
      None => home_shape(),
    }
  }

  fn set_grid(shape: Shape) -> Result<(), Never> {
    let mut services = (
      console_compositor::LocalCompositor::default(),
      console_core_atomic_writes::LocalFiles,
      console_panel_user_interface::door::send_to_home,
    );

    match console_compositor::Effect::run(crate::home_set(shape), &mut services) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("settings-panel: {fault}"),
    }

    Ok(())
  }
}

fn brightness() -> Result<Option<i32>, Never> {
  let Ok(panel) = screen::LocalFiles::run(screen::here());

  let panel_2 = match panel {
    Some(matched_panel) => matched_panel,
    ::core::option::Option::None => return Ok(None),
  };

  let Ok(now) = screen::LocalFiles::run(panel_2.now());

  Ok(now.map(|now_2| {
    let Ok(points) = panel_2.as_points(now_2);
    let Ok(percent) = fitted(points);
    percent
  }))
}

fn dim(step: i32) -> Result<(), Never> {
  let way = match step.cmp(&0) {
    Ordering::Greater => screen::Way::Up,
    Ordering::Less | Ordering::Equal => screen::Way::Down,
  };

  let Ok(panel) = screen::LocalFiles::run(screen::here());

  match panel {
    Some(panel_2) => {
      let Ok(now) = screen::LocalFiles::run(panel_2.now());

      match now {
        Some(now_2) => {
          let Ok(going) = panel_2.step_from(now_2, way);

          let ::core::result::Result::Ok(_) = screen::LocalFiles::run(panel_2.set(going));
        }
        None => {}
      }
    }
    None => {}
  }

  Ok(())
}

fn warmth() -> Result<NightShift, Never> {
  use console_core_atomic_writes::Effect;
  use console_night_light::Standing;

  let Ok(preference) = console_night_light::load_for_user().run(&mut (LocalPlaces, LocalFiles));

  match preference {
    Some((_home, Standing::Loaded(warmth))) => Ok(warmth),
    Some((home, Standing::Invalid(fault))) => {
      let Ok(at) = console_night_light::at(&home);

      console_core_logging::warn!(
        "settings-panel: {} says whether the screen follows the clock, and it will not \
                 be read: {fault}. The row is drawn as though it were following, which is what a \
                 machine no one has told does.",
        at.display()
      );

      Ok(NightShift::Scheduled)
    }
    None => Ok(NightShift::Scheduled),
  }
}

fn room() -> Result<Option<Following>, Never> {
  let Ok(found) = LocalFiles::run(light::here());

  match found {
    Some(_a_machine_with_eyes) => {}
    None => return Ok(None),
  }

  let Ok(home) = LocalPlaces::run(console_core_places::home());

  let home_3 = match home {
    Some(home_2) => home_2,
    None => return Ok(None),
  };

  let Ok(following) = LocalFiles::run(learned::following(&home_3));

  Ok(Some(following))
}

fn home_shape() -> Result<Shape, Never> {
  let Ok(standing) = crate::page::home_standing(&mut console_screen::LocalCompositor::default());

  home_shape_at(standing)
}

fn home_shape_at(standing: console_screen::Shape) -> Result<Shape, Never> {
  let Ok(hers) = LocalPlaces::run(console_core_places::home());

  let home = match hers {
    Some(home) => home,
    None => return Shape::usual(standing),
  };

  match LocalFiles::run(console_home_screen::grid(&home, standing)) {
    Ok(grid) => Ok(grid),
    Err(fault) => {
      console_core_logging::warn!("settings-panel: {fault}");

      Shape::usual(standing)
    }
  }
}

fn scale(connector: Option<&str>, written: &str) -> Result<Command, Never> {
  match connector {
    Some(output) => Command::internal(InternalProgram::Scale, &["--output", output, written]),
    None => Command::internal(InternalProgram::Scale, &[written]),
  }
}
