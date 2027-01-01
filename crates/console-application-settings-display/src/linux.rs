use crate::DisplaySettings;
use crate::{learned, light, page::SCREENS, screen};
use crate::{learned::Following, size::Size, turning::Turn};
use console_application_settings_controls::Linux;
use console_compositor::setup::Output;
use console_compositor::setup::Outputs;
use console_operating_system_atomic_writes::LocalFiles;
use console_core_controls::Slider;
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_device_events_client::again::Worth;
use console_application_home_screen::shape::Shape;
use console_night_light_client::NightShift;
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

  fn brightness() -> Result<Option<crate::Shown>, Never> {
    brightness()
  }

  fn adjust(step: i32) -> Result<(), Never> {
    dim(step)
  }

  fn brightness_limits() -> Result<screen::Limits, Never> {
    let Ok(profile) =
      console_device_preferences::LocalDefaults::run(console_device_preferences::snapshot());
    screen::Limits::resolve(&profile)
  }

  fn adjust_limit(control: screen::Control, by: i32) -> Result<(), Never> {
    use console_core_arithmetic::WithinLimitsAdd;
    use console_core_schema::Schema;
    use console_device_preferences::LocalDefaults;

    let Ok(field) = control.preference();
    let Ok(current) = LocalDefaults::run(field.current());
    let Ok(range) = field.schema.describe();
    let next = current
      .within_limits_add(by)
      .clamp(*range.start(), *range.end());
    LocalDefaults::run(field.choose(next))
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

  fn night_schedule() -> Result<console_night_light_client::Schedule, Never> {
    console_device_preferences::LocalDefaults::run(console_night_light_client::SCHEDULE.current())
  }

  fn edit_night_schedule(
    field: console_night_light_client::Field,
    next: console_night_light_client::Schedule,
  ) -> Result<Command, Never> {
    let Ok(key) = field.key();
    let Ok(value) = field.formatted(next);
    Command::internal(InternalProgram::NightShift, &["--set", &format!("{key}={value}")])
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

  fn grid(standing: Option<console_device_screen::Shape>) -> Result<Shape, Never> {
    match standing {
      Some(shape) => home_shape_at(shape),
      None => home_shape(),
    }
  }

  fn set_grid(shape: Shape) -> Result<(), Never> {
    let mut services = (
      console_compositor::LocalCompositor::default(),
      console_operating_system_atomic_writes::LocalFiles,
      console_input_home_screen::send_to_home,
    );

    match console_compositor::Effect::run(crate::home_set(shape), &mut services) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("settings-panel: {fault}"),
    }

    Ok(())
  }
}

fn brightness() -> Result<Option<crate::Shown>, Never> {
  let Ok(panel) = screen::LocalFiles::run(screen::here());

  let detected = match panel {
    Some(matched_panel) => matched_panel,
    ::core::option::Option::None => return Ok(None),
  };

  let Ok(limits) = Linux::brightness_limits();
  let Ok(panel_2) = detected.configured(limits);
  let Ok(now) = screen::LocalFiles::run(panel_2.now());

  Ok(match now {
    Some(now_2) => {
      let Ok(points) = panel_2.as_points(now_2);
      let Ok(percent) = points.get();
      let Ok(at) = panel_2.standing(now_2);
      let Ok(most) = panel_2.steps();
      let Ok(standing) = Slider::new(at, most);

      Some(crate::Shown {
        points: i32::from(percent),
        standing,
      })
    }
    None => None,
  })
}

fn move_brightness(panel: Option<screen::Panel>, step: i32) -> Result<(), Never> {
  match panel {
    Some(detected) => {
      let Ok(limits) = Linux::brightness_limits();
      let Ok(panel_2) = detected.configured(limits);
      let Ok(now) = screen::LocalFiles::run(panel_2.now());

      match now {
        Some(now_2) => {
          let Ok(going) = panel_2.shifted(now_2, step);

          let ::core::result::Result::Ok(_) = screen::LocalFiles::run(panel_2.set(going));

          Ok(())
        }
        None => Ok(()),
      }
    }
    None => Ok(()),
  }
}

fn dim(step: i32) -> Result<(), Never> {
  match step.cmp(&0) {
    Ordering::Equal => return Ok(()),
    Ordering::Less | Ordering::Greater => {}
  }

  let Ok(panel) = screen::LocalFiles::run(screen::here());

  move_brightness(panel, step)
}

fn warmth() -> Result<NightShift, Never> {
  use console_operating_system_atomic_writes::Effect;
  use console_night_light_client::Standing;

  let Ok(preference) =
    console_night_light_client::load_for_user().run(&mut (LocalPlaces, LocalFiles));

  match preference {
    Some((_home, Standing::Loaded(warmth))) => Ok(warmth),
    Some((home, Standing::Invalid(fault))) => {
      let Ok(at) = console_night_light_client::at(&home);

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

  let Ok(home) = LocalPlaces::run(console_device_locations::home());
  let Ok(folder) = LocalPlaces::run(console_device_locations::Base::Configuration.ours());

  Ok(home.zip(folder).map(|(home_path, settings)| {
    let Ok(following) = LocalFiles::run(learned::following(&home_path, &settings));
    following
  }))
}

fn home_shape() -> Result<Shape, Never> {
  let Ok(standing) = crate::page::home_standing(&mut console_device_screen::LocalCompositor::default());

  home_shape_at(standing)
}

fn home_shape_at(standing: console_device_screen::Shape) -> Result<Shape, Never> {
  let Ok(hers) = LocalPlaces::run(console_device_locations::home());

  let home = match hers {
    Some(home) => home,
    None => return Shape::usual(standing),
  };

  match LocalFiles::run(console_application_home_screen::grid(&home, standing)) {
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
