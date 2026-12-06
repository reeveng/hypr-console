//! The Display settings tab, including the home screen grid.

use console_compositor::HyprctlError;
use console_compositor::setup::{Output, Outputs};
use console_compositor::socket::Connection;
use console_core_atomic_writes::LocalFiles;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_places::LocalPlaces;
use console_home_screen::shape::{self, Shape};
use console_night_light::NightShift;
use console_panel_user_interface::before::{self, LocalObservations, ObservationServices, last};
use console_panel_user_interface::page::{Level, Page};
use console_program_contract::{Effect, Event};

use console_application_settings_controls::rows::{adjustment, computed};
use console_application_settings_navigation::Navigation;
use console_application_settings_navigation::choosing::{SettingsEffect, SettingsEvent};
use console_application_settings_navigation::press;

use crate::learned::{self, Following};
use crate::rows::{ScreenScale, screen_rows};
use crate::{display, light, screen, size, turning};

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

fn dim() -> Result<Level, Never> {
  adjustment(|step| {
    let way = match ::core::primitive::bool::then_some(step > 0, ()) {
      ::core::option::Option::Some(()) => screen::Way::Up,
      ::core::option::Option::None => screen::Way::Down,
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
  })
}

fn warmth() -> Result<NightShift, Never> {
  let Ok(said) = LocalPlaces::run(console_core_places::home());

  let home = match said {
    Some(home) => home,
    None => return Ok(NightShift::Scheduled),
  };

  let Ok(standing) = console_night_light::load(&home);

  match standing {
    console_night_light::Standing::Loaded(warmth) => Ok(warmth),
    console_night_light::Standing::Invalid(fault) => {
      let Ok(at) = console_night_light::at(&home);

      console_core_logging::warn!(
        "settings-panel: {} says whether the screen follows the clock, and it will not \
                 be read: {fault}. The row is drawn as though it were following, which is what a \
                 machine no one has told does.",
        at.display()
      );

      Ok(NightShift::Scheduled)
    }
  }
}

const SCREENS: &str = "screens";

#[must_use]
pub fn read_outputs<Compositor: Connection, Observations: ObservationServices>()
-> impl console_compositor::Effect<Vec<Output>, HyprctlError, (Compositor, Observations)> {
  |(compositor, observations): &mut (Compositor, Observations)| {
    let response = console_compositor::ask_recorded(Outputs, move |answer| {
      let save = before::keep(SCREENS, answer.as_bytes());
      let Ok(()) = console_compositor::Effect::run(save, observations);
    });
    console_compositor::Effect::run(response, compositor)
  }
}

fn refreshed_outputs(
  read: impl FnOnce() -> Result<Vec<Output>, HyprctlError>,
) -> Result<Vec<Output>, Never> {
  Ok(match read() {
    Ok(monitors) => monitors,
    Err(fault) => {
      console_core_logging::warn!("settings-panel: reading screens: {fault}");

      Vec::new()
    }
  })
}

fn screen_orientation(
  screen: Option<&console_screen::Screen>,
) -> Result<(Option<turning::Turn>, console_screen::Shape), Never> {
  Ok(match screen {
    Some(screen_2) => {
      let Ok(turn) = turning::current_turn(screen_2);
      let Ok(shape) = screen_2.shape();

      (turn, shape)
    }
    None => (None, console_screen::Shape::Wider),
  })
}

fn room() -> Result<Option<Following>, Never> {
  let Ok(found) = light::here();

  match found {
    Some(_a_machine_with_eyes) => {}
    None => return Ok(None),
  }

  let Ok(home) = LocalPlaces::run(console_core_places::home());

  let home_3 = match home {
    Some(home_2) => home_2,
    None => return Ok(None),
  };

  let Ok(following) = learned::following(&home_3);

  Ok(Some(following))
}

fn primary_screen(outputs: &[Output]) -> Result<Option<console_screen::Screen>, Never> {
  let Ok(primary) = display::selected(outputs, None);

  match primary {
    Some(output) => display::screen(output),
    None => Ok(None),
  }
}

fn display_rows(
  held: &Navigation,
  outputs: &[Output],
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(brightness) = brightness();
  let Ok(warmth) = warmth();
  let Ok(primary) = primary_screen(outputs);
  let Ok((_, shape)) = screen_orientation(primary.as_ref());
  let Ok(home) = home_rows(held, shape);
  let Ok(dim) = dim();
  let Ok(room) = room();

  let selected = match held.address.get() {
    Ok(state) => state.display,
    Err(_stopped) => None,
  };

  let output = {
    let Ok(chosen) = display::selected(outputs, selected.as_deref());
    let optional_output = chosen.or_else(|| {
      let Ok(fallback) = display::selected(outputs, None);
      fallback
    });

    match optional_output {
      Some(matched_output) => matched_output,
      ::core::option::Option::None => {
        return screen_rows(brightness, dim, room, warmth, None, home);
      }
    }
  };

  let address = held.clone();
  let Ok(selector) = display::rows::selector(outputs, output, move |showing, connector| {
    let Ok(()) = press(&address, SettingsEvent::SelectDisplay(connector), showing);
  });
  let mut rows = vec![selector];
  let Ok(settings) = display::rows::settings(output, outputs);
  rows.extend(settings);

  let Ok(screen) = display::screen(output);
  let scale = screen.map(|current| {
    let Ok(zoom) = size::for_screen(&current);
    let Ok(turn) = turning::current_turn(&current);
    ScreenScale {
      connector: Some(&output.connector),
      zoom,
      turn,
    }
  });
  let Ok(controls) = screen_rows(brightness, dim, room, warmth, scale, home);
  rows.extend(controls);

  Ok(rows)
}

fn home_standing() -> Result<console_screen::Shape, Never> {
  Ok(match console_home_screen::standing() {
    Ok(standing) => standing,
    Err(fault) => {
      console_core_logging::warn!("settings-panel: which way up the screen stands: {fault}");

      console_screen::Shape::Wider
    }
  })
}

fn home_at(standing: console_screen::Shape) -> Result<Option<std::path::PathBuf>, Never> {
  let Ok(said) = LocalPlaces::run(console_core_places::home());

  Ok(match said {
    Some(home) => {
      let Ok(at) = shape::at(&home, standing);

      Some(at)
    }
    None => None,
  })
}

fn home_shape() -> Result<Shape, Never> {
  let Ok(standing) = home_standing();

  home_shape_at(standing)
}

fn home_shape_at(standing: console_screen::Shape) -> Result<Shape, Never> {
  let Ok(usual) = Shape::usual(standing);
  let Ok(home) = home_at(standing);

  let at = match home {
    Some(at) => at,
    None => return Ok(usual),
  };

  let Ok(held) = LocalFiles::run(console_core_atomic_writes::read(&at));

  Ok(match held {
    console_core_atomic_writes::Stored::Text(said) => {
      let Ok(shape) = Shape::read(&said, standing);

      shape
    }
    console_core_atomic_writes::Stored::Absent => usual,
    console_core_atomic_writes::Stored::Failed(fault) => {
      console_core_logging::warn!("settings-panel: {}: {fault}", at.display());

      usual
    }
  })
}

pub fn home_set(shape: Shape) -> Result<(), Never> {
  let Ok(standing) = home_standing();
  let Ok(home) = home_at(standing);

  let at = match home {
    Some(at) => at,
    None => {
      console_core_logging::warn!(
        "settings-panel: this machine will not say whose home to write the grid in"
      );

      return Ok(());
    }
  };

  match at.parent().map(std::fs::create_dir_all) {
    Some(Err(fault)) => {
      console_core_logging::warn!("settings-panel: {}: {fault}", at.display());

      return Ok(());
    }
    Some(Ok(())) | None => {}
  }

  let Ok(written) = shape.serialize();

  match LocalFiles::run(console_core_atomic_writes::whole(&at, written.as_bytes())) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("settings-panel: {}: {fault}", at.display());

      return Ok(());
    }
  }

  match console_panel_user_interface::door::send_to_home(
    console_panel_user_interface::door::PadInput::Again,
  ) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("settings-panel: the home screen was not told: {fault}")
    }
  }

  Ok(())
}

fn home_rows(
  held: &Navigation,
  standing: console_screen::Shape,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let across = held.clone();
  let down = held.clone();
  let Ok(shape) = home_shape_at(standing);

  let Ok(cross) = adjustment(move |step| {
    let Ok(shape_2) = home_shape();
    let Ok(()) = grid(
      &across,
      SettingsEvent::Across {
        shape: shape_2,
        step,
      },
    );
  });
  let Ok(descend) = adjustment(move |step| {
    let Ok(shape_3) = home_shape();
    let Ok(()) = grid(
      &down,
      SettingsEvent::Down {
        shape: shape_3,
        step,
      },
    );
  });

  crate::rows::home_rows(shape, cross, descend)
}

fn grid(held: &Navigation, heard: SettingsEvent) -> Result<(), Never> {
  let effects = match held.address.send(Event::Custom(heard)) {
    Ok(effects) => effects,
    Err(_the_actor_has_gone) => {
      console_core_logging::warn!(
        "settings-panel: the panel's own state is missing, so the grid did not move"
      );

      Vec::new()
    }
  };

  for shape in effects.iter().filter_map(|effect| {
    let Ok(shape) = shaped(effect);

    shape
  }) {
    let Ok(()) = home_set(*shape);
  }

  Ok(())
}

fn shaped(effect: &Effect<SettingsEffect>) -> Result<Option<&shape::Shape>, Never> {
  Ok(match effect {
    Effect::Custom(SettingsEffect::HomeScreen(shape)) => Some(shape),

    Effect::Custom(
      SettingsEffect::Replace(_)
      | SettingsEffect::DisplaySelected
      | SettingsEffect::NetworkShown
      | SettingsEffect::NetworkHidden
      | SettingsEffect::SaveWorkspaceApp(_),
    )
    | Effect::Run(_)
    | Effect::Stream(_)
    | Effect::Fork(_)
    | Effect::Interrupt(_)
    | Effect::Prompt(_)
    | Effect::Spawn(_)
    | Effect::Subscribe(_)
    | Effect::Unsubscribe(_)
    | Effect::Write(_)
    | Effect::Notify(_)
    | Effect::Print(_)
    | Effect::Stop(_) => None,
  })
}

pub fn page(
  title: &str,
  looking: &Navigation,
  read_outputs: impl Fn() -> Result<Vec<Output>, HyprctlError> + Send + Sync + 'static,
) -> Result<Page, Never> {
  let sizing = looking.clone();
  let drawing = looking.clone();

  let Ok(asked) = computed(move || {
    let Ok(outputs) = refreshed_outputs(&read_outputs);

    display_rows(&drawing, &outputs)
  });
  let Ok(page) = Page::new(title, asked);

  let Ok(page_2) = page.meanwhile(move || {
    let Ok(screens) = LocalObservations::run(last(SCREENS));
    let outputs = match console_compositor::read(Outputs, &screens) {
      Ok(outputs) => outputs,
      Err(_missing_or_invalid_cache) => Vec::new(),
    };
    let Ok(rows) = display_rows(&sizing, &outputs);

    rows
  });
  page_2.with_subscription(console_program_contract::EventGroup::Compositor, |line| {
    use console_compositor::events::OutputChange;
    use console_events::again::Worth;
    let Ok(event) = console_compositor::events::read(line);
    let Ok(outputs) = console_compositor::events::outputs_changed(line);
    Ok(
      match {
        ::core::primitive::bool::then_some(
          outputs == OutputChange::Changed
            || event == console_compositor::events::CompositorEvent::ConfigurationReloaded,
          (),
        )
      } {
        ::core::option::Option::Some(()) => Worth::Querying,
        ::core::option::Option::None => Worth::Ignoring,
      },
    )
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_compositor::{Query, socket};

  #[test]
  fn refreshed_outputs_use_the_supplied_reading() -> Result<(), Never> {
    let outputs = refreshed_outputs(|| {
      console_compositor::read(
        Outputs,
        r#"[{
      "id": 0, "name": "eDP-1", "width": 1920, "height": 1200,
      "scale": 1.171875, "refreshRate": 60.0, "transform": 1, "x": 0, "y": 0
    }]"#,
      )
    })?;
    let Ok(screen) = primary_screen(&outputs);

    assert_eq!(
      screen.and_then(|screen_2| {
        let Ok(size) = size::for_screen(&screen_2);
        size
      }),
      Some(size::Size::Normal)
    );
    assert_eq!(
      screen_orientation(screen.as_ref()),
      Ok((Some(turning::Turn::Left), console_screen::Shape::Taller))
    );

    Ok(())
  }

  #[test]
  fn an_unavailable_compositor_leaves_live_size_and_turn_unknown() -> Result<(), Never> {
    let outputs = refreshed_outputs(|| {
      Err(HyprctlError::Socket(
        Query::EveryMonitor,
        socket::SocketError::Unplaced(socket::Unplaced::Compositorless),
      ))
    })?;

    let Ok(screen) = primary_screen(&outputs);
    assert_eq!(screen, None);
    assert_eq!(
      screen_orientation(screen.as_ref()),
      Ok((None, console_screen::Shape::Wider))
    );

    Ok(())
  }
}
