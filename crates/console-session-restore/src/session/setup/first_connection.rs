use console_compositor::setup::{
  ConnectorKind, InvalidConnector, Mode, ModeMatch, Output, OutputRule,
};
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{Float, whole_u32};
use console_core_state_machine::SingleEffectMachine;
use console_notifications_client::delivery::Options;
use console_program_lifetime::Detached;
use console_operating_system_waiting::{Effect, Schedule};
use serde::{Deserialize, Serialize};

use super::{
  Agreement, DISPLAY_POLL, DISPLAY_WAIT, Display, DisplayServices, Live, OutputScale, Profile,
  Screen, Topology, apply_mode,
};
use crate::SetupFailure;
use crate::Unresumed;

mod change;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Specifications {
  millimeters: Option<(i64, i64)>,
  maximum_mode: Option<((i64, i64), u32)>,
  built_in: Panel,
}

impl Specifications {
  pub(super) fn panel(self, connector: Option<&str>) -> Result<Panel, Never> {
    match (self.built_in, connector) {
      (Panel::External, Some(name)) => built_in(name),
      (panel, _) => Ok(panel),
    }
  }

  pub(super) fn of(output: &Output) -> Result<Self, Never> {
    let maximum = output.available_modes.iter().max_by(|first, second| {
      let pixels = |mode: &Mode| mode.size.0.within_limits_multiply(mode.size.1);
      pixels(first)
        .cmp(&pixels(second))
        .then_with(|| first.size.cmp(&second.size))
        .then_with(|| first.refresh.0.total_cmp(&second.refresh.0))
    });
    let Ok(panel) = built_in(&output.connector);
    Ok(Self {
      millimeters: output.physical_size_mm,
      maximum_mode: maximum.map(|mode| {
        let Ok(refresh) = whole_u32(mode.refresh.0);
        (mode.size, refresh)
      }),
      built_in: panel,
    })
  }

  fn similar(self, other: Self) -> Result<Agreement, Never> {
    let dimensions = self.millimeters.zip(other.millimeters);
    let modes = self.maximum_mode.zip(other.maximum_mode);
    let ((size, other_size), ((resolution, refresh), (other_resolution, other_refresh))) =
      match dimensions.zip(modes) {
        Some(both) => both,
        None => return Ok(Agreement::Different),
      };
    let Ok(size_match) = similar_size(size, other_size);
    let resembles = matches!(
      (
        resolution == other_resolution,
        refresh.abs_diff(other_refresh).within_limits_multiply(5) <= refresh.min(other_refresh),
        size_match
      ),
      (true, true, Agreement::Same)
    );
    Ok(Agreement::from(resembles))
  }
}

fn similar_size(
  (wide, tall): (i64, i64),
  (other_wide, other_tall): (i64, i64),
) -> Result<Agreement, Never> {
  let near = |first: i64, second: i64| {
    let least = first.min(second);

    matches!(
      (
        least,
        first.abs_diff(second).within_limits_multiply(10) <= least.unsigned_abs()
      ),
      (0.., true)
    )
  };

  Ok(match Agreement::from(near(wide, other_wide)) {
    Agreement::Same => Agreement::from(near(tall, other_tall)),
    Agreement::Different => Agreement::Different,
  })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "bool", into = "bool")]
pub enum Panel {
  BuiltIn,
  #[default]
  External,
}

impl From<bool> for Panel {
  fn from(built_in: bool) -> Self {
    match built_in {
      true => Self::BuiltIn,
      false => Self::External,
    }
  }
}

impl From<Panel> for bool {
  fn from(panel: Panel) -> Self {
    matches!(panel, Panel::BuiltIn)
  }
}

fn built_in(connector: &str) -> Result<Panel, Never> {
  Ok(match ConnectorKind::of(connector) {
    Ok(ConnectorKind::EmbeddedDisplayPort | ConnectorKind::OtherPanel) => Panel::BuiltIn,
    Ok(ConnectorKind::External) | Err(InvalidConnector) => Panel::External,
  })
}

fn preference<'a>(
  profiles: &'a [Profile],
  display: &Display,
  output: &Output,
) -> Result<Option<&'a Screen>, Never> {
  let Ok(specifications) = Specifications::of(output);
  let mut screens = profiles
    .iter()
    .rev()
    .flat_map(|profile| profile.screens.iter())
    .reject(|screen| {
      let Ok(panel) = screen.specifications.panel(screen.display.connector.as_deref());
      matches!(panel, Panel::BuiltIn)
    });
  let same_model = |screen: &&Screen| {
    (
      !display.model.trim().is_empty(),
      &display.make,
      &display.model,
    ) == (true, &screen.display.make, &screen.display.model)
  };
  let known = screens.clone().find(|screen| screen.display == *display);
  let by_model = known.or_else(|| screens.clone().find(same_model));
  let compatible = match by_model {
    Some(saved) => Some(saved),
    None => screens.find(|screen| {
      matches!(
        specifications.similar(screen.specifications),
        Ok(Agreement::Same)
      )
    }),
  };
  Ok(compatible)
}

fn scale_fits(
  (width, height): (i64, i64),
  OutputScale(scale): OutputScale,
) -> Result<Agreement, Never> {
  let Ok(pixel_width) = width.float();
  let Ok(pixel_height) = height.float();
  let fits = match Agreement::from((0.25..f64::INFINITY).contains(&scale)) {
    Agreement::Same => [pixel_width, pixel_height].iter().all(|pixels| {
      let points = *pixels / scale;
      (points - points.round()).abs() < 0.0001
    }),
    Agreement::Different => false,
  };
  Ok(Agreement::from(fits))
}

fn preferred_rule<'a>(
  previous: OutputRule<'a>,
  output: &Output,
  saved: &Screen,
) -> Result<OutputRule<'a>, Never> {
  let requested = Mode {
    size: saved.geometry.mode,
    refresh: saved.geometry.refresh.0,
  };
  let saved_scale = saved.geometry.scale.0;
  let current_scale = previous.scale;
  let supported = output.available_modes.iter().find(|mode| {
    let Ok(agreement) = requested.matches(**mode);

    match agreement {
      ModeMatch::Same => [saved_scale, current_scale]
        .into_iter()
        .any(|scale| matches!(scale_fits(mode.size, scale), Ok(Agreement::Same))),
      ModeMatch::Different => false,
    }
  });
  let (mode, refresh) = supported.map_or((previous.mode, previous.refresh), |mode| {
    (mode.size, mode.refresh)
  });
  let Ok(agreement) = scale_fits(mode, saved_scale);
  let selected = match agreement {
    Agreement::Same => saved_scale,
    Agreement::Different => current_scale,
  };
  Ok(OutputRule {
    mode,
    refresh,
    scale: selected,
    ..previous
  })
}

fn settled(
  rule: OutputRule<'_>,
  topology: &Topology,
  id: i64,
  services: &mut impl DisplayServices,
) -> Result<Option<Live>, Unresumed> {
  let Ok(patience) = Schedule::asking_every(DISPLAY_WAIT, DISPLAY_POLL);
  let Ok(mut clock) = services.waiting_clock();
  console_operating_system_waiting::confirm(patience, services, rule, Live::read, |desired, live| {
    let Ok(observed) = live.topology();

    match Agreement::from(&observed == topology) {
      Agreement::Different => return Err(Unresumed::Setup(SetupFailure::DisplaysChanged)),
      Agreement::Same => {}
    }

    let changed = live.outputs.iter().any(|(_, output)| {
      let Ok(mode) = output.current_mode();
      let Ok(agreement) = desired.matches_mode_and_scale(mode, output.scale);
      (&output.id, &agreement) == (&id, &ModeMatch::Same)
    });
    Ok(console_operating_system_waiting::Ready::from(changed))
  })
  .run(&mut clock)
}

fn apply_preference(
  previous: OutputRule<'_>,
  wanted: OutputRule<'_>,
  topology: &Topology,
  id: i64,
  services: &mut impl DisplayServices,
) -> Result<Option<Live>, Unresumed> {
  let prior = Mode {
    size: previous.mode,
    refresh: previous.refresh,
  };
  let Ok(agreement) = wanted.matches_mode_and_scale(prior, previous.scale);

  match agreement {
    ModeMatch::Same => return Ok(None),
    ModeMatch::Different => {}
  }

  use change::{ModeChange, State};
  let attempt = Preference {
    previous,
    wanted,
    topology,
    id,
  };
  let Ok(first) = ModeChange::initialize(&(), None);
  let outcome = ModeChange::run_effects(first, 4, services, |host, effect| {
    let Ok(reply) = attempt.perform(effect, host);
    reply
  });

  match outcome {
    Ok(State::Finished(result)) => result,
    Ok(State::Applying | State::Verifying | State::Restoring | State::VerifyingRestore)
    | Err(_) => Err(Unresumed::Setup(SetupFailure::ApplyingSetup(
      "display preferences did not settle".to_owned(),
    ))),
  }
}

struct Preference<'a> {
  previous: OutputRule<'a>,
  wanted: OutputRule<'a>,
  topology: &'a Topology,
  id: i64,
}

impl Preference<'_> {
  fn perform(
    &self,
    effect: change::Effect,
    host: &mut impl DisplayServices,
  ) -> Result<change::Reply, Never> {
    use change::{Effect, Reply};

    Ok(match effect {
      Effect::ApplyPreferred => {
        let applied = apply_mode(self.wanted, self.id, host);
        Reply::Applied(applied)
      }
      Effect::VerifyPreferred(scale) => {
        let rule = OutputRule {
          scale,
          ..self.wanted
        };
        let ready = settled(rule, self.topology, self.id, host);
        Reply::Ready(ready)
      }
      Effect::Restore(failure) => {
        let Ok(()) = report_failure(failure);
        let applied = apply_mode(self.previous, self.id, host);
        Reply::Applied(applied)
      }
      Effect::VerifyRestore(scale) => {
        let rule = OutputRule {
          scale,
          ..self.previous
        };
        let ready = settled(rule, self.topology, self.id, host);
        Reply::Ready(ready)
      }
    })
  }
}

fn report_failure(failure: Option<Unresumed>) -> Result<(), Never> {
  match failure {
    Some(fault) => {
      console_core_logging::warn!("console-resume: trying display preferences: {fault}")
    }
    None => {}
  }

  Ok(())
}

pub(super) struct Notice {
  name: String,
  settings: DisplaySettings,
}

enum DisplaySettings {
  Copied,
  Default,
}

struct Connection<'a> {
  topology: &'a Topology,
  outputs: &'a [Output],
  settled: Option<Live>,
  notices: Vec<Notice>,
}

impl Connection<'_> {
  fn configure(
    &mut self,
    display: &Display,
    output: &Output,
    saved: Option<&Screen>,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let settings = match saved {
      Some(screen) => self.copy(output, screen, services)?,
      None => DisplaySettings::Default,
    };

    let Ok(()) = self.notice(display, output, saved, settings);
    Ok(())
  }

  fn notice(
    &mut self,
    display: &Display,
    output: &Output,
    saved: Option<&Screen>,
    settings: DisplaySettings,
  ) -> Result<(), Never> {
    match saved.map(|screen| screen.display.cmp(display)) {
      None | Some(std::cmp::Ordering::Less | std::cmp::Ordering::Greater) => {
        let name = match output.model.trim() {
          "" => &output.connector,
          model => model,
        };
        self.notices.push(Notice {
          name: name.to_owned(),
          settings,
        });
      }
      Some(std::cmp::Ordering::Equal) => {}
    }

    Ok(())
  }

  fn copy(
    &mut self,
    output: &Output,
    saved: &Screen,
    services: &mut impl DisplayServices,
  ) -> Result<DisplaySettings, Unresumed> {
    let Ok(previous) = output.rule(self.outputs);
    let Ok(wanted) = preferred_rule(previous, output, saved);
    let changed = apply_preference(previous, wanted, self.topology, output.id, services)?;

    Ok(match changed {
      Some(current) => {
        self.settled = Some(current);
        DisplaySettings::Copied
      }
      None => DisplaySettings::Default,
    })
  }
}

pub(super) fn prepare(
  profiles: &[Profile],
  live: Live,
  services: &mut impl DisplayServices,
) -> Result<(Live, Vec<Notice>), Unresumed> {
  let Ok(topology) = live.topology();
  let outputs: Vec<_> = live
    .outputs
    .iter()
    .map(|(_, output)| output.clone())
    .collect();
  let mut connection = Connection {
    topology: &topology,
    outputs: &outputs,
    settled: None,
    notices: Vec::new(),
  };

  for (display, output) in &live.outputs {
    let Ok(panel) = built_in(&output.connector);

    match panel {
      Panel::BuiltIn => continue,
      Panel::External => {}
    }

    let Ok(saved) = preference(profiles, display, output);
    connection.configure(display, output, saved, services)?;
  }

  Ok((
    connection.settled.map_or(live, |current| current),
    connection.notices,
  ))
}

pub(super) fn notify(
  notice: Notice,
  services: &mut impl DisplayServices,
) -> Result<Option<Detached>, Never> {
  let summary = format!("Set up {}?", notice.name);
  let question =
    "Open Settings → Display to choose your preferred resolution, refresh rate, and zoom.";
  let body = match notice.settings {
    DisplaySettings::Copied => {
      format!("Started with compatible settings from a similar display. {question}")
    }
    DisplaySettings::Default => question.to_owned(),
  };
  let options = Options {
    app_name: Some("Console"),
    ..Options::default()
  };
  let Ok(mut command) = options.command(&summary, Some(&body));

  Ok(match services.show_notice(&mut command) {
    Ok(child) => Some(child),
    Err(fault) => {
      console_core_logging::warn!("console-resume: showing the display setup prompt: {fault}");
      None
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_compositor::setup::Outputs;

  const DISPLAYS: &str = r#"[
    {"id":1,"name":"DP-1","make":"North","model":"Studio","serial":"1",
     "physicalWidth":600,"physicalHeight":340,"width":2560,"height":1440,
     "refreshRate":144,"x":0,"y":0,"scale":1.25,"transform":0,
     "availableModes":["2560x1440@144.00Hz","2560x1440@60.00Hz"]},
    {"id":2,"name":"DP-2","make":"West","model":"Desk","serial":"2",
     "physicalWidth":610,"physicalHeight":350,"width":2560,"height":1440,
     "refreshRate":60,"x":100,"y":200,"scale":1,"transform":1,
     "availableModes":["2560x1440@165.00Hz","2560x1440@144.00Hz","2560x1440@60.00Hz"]},
    {"id":3,"name":"DP-3","make":"West","model":"Travel","serial":"3",
     "physicalWidth":400,"physicalHeight":230,"width":2560,"height":1440,
     "refreshRate":60,"x":0,"y":0,"scale":1,"transform":0,
     "availableModes":["2560x1440@144.00Hz","2560x1440@60.00Hz"]}
  ]"#;

  #[test]
  fn secondary_card_panels_skip_external_setup_and_keep_their_full_names()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut outputs = console_compositor::read(Outputs, DISPLAYS)?;
    let names = ["card2:eDP-1", "card0:LVDS-1", "card63:DSI-1"];

    for (output, connector) in outputs.iter_mut().zip(names) {
      output.connector = connector.to_owned();
      let Ok(specifications) = Specifications::of(output);
      assert_eq!(specifications.built_in, Panel::BuiltIn);
      assert_eq!(
        Specifications::default().panel(Some(connector)),
        Ok(Panel::BuiltIn)
      );
    }

    assert_eq!(built_in("card2:DP-1"), Ok(Panel::External));
    assert_eq!(built_in("card2:HDMI-A-1"), Ok(Panel::External));
    let Ok(live) = Live::from_outputs(outputs);
    let Ok(before) = live.topology();
    let (current, notices) = prepare(&[], live, &mut crate::session::LocalWatch::default())?;
    assert_eq!(current.topology(), Ok(before));
    assert_eq!(notices.len(), 0);
    Ok(())
  }

  #[test]
  fn a_similar_display_reuses_only_settings_it_can_show() -> Result<(), Box<dyn std::error::Error>>
  {
    let outputs = console_compositor::read(Outputs, DISPLAYS)?;
    let Ok(live) = Live::from_outputs(outputs.clone());

    let [(identity, base), (similar, output), (different, small)] = match live.outputs.as_slice()
    {
      [a, b, c] => [a, b, c],
      _ => {
        return Err(Box::<dyn std::error::Error>::from(
          "expected three displays",
        ));
      }
    };
    let Ok(geometry) = live.geometry(base);
    let Ok(specifications) = Specifications::of(base);
    let saved = Screen {
      display: identity.clone(),
      geometry,
      specifications,
      active: None,
      focused: super::super::Focus::Unfocused,
    };
    let profiles = [Profile {
      screens: super::super::ScreenList(vec![saved]),
      workspaces: Default::default(),
    }];

    let Ok(matched) = preference(&profiles, similar, output);
    let source = matched.ok_or("similar monitor")?;
    assert_eq!(source.display, *identity);
    assert!(matches!(preference(&profiles, different, small), Ok(None)));
    assert!(
      matches!(preference(&profiles, identity, base), Ok(Some(screen)) if screen.display == *identity)
    );

    let Ok(previous) = output.rule(&outputs);
    let Ok(wanted) = preferred_rule(previous, output, source);
    assert_eq!(wanted.refresh.0, 144.0);
    assert_eq!(wanted.scale.0, 1.25);
    assert_eq!(wanted.position, (100, 200));
    assert_eq!(wanted.transform, 1);

    let mut limited = output.clone();
    limited.available_modes.retain(|mode| {
      ::core::primitive::f64::to_bits(mode.refresh.0) == ::core::primitive::f64::to_bits(60.0)
    });
    let Ok(wanted_2) = preferred_rule(previous, &limited, source);
    assert_eq!(wanted_2.refresh.0, 60.0);
    assert_eq!(wanted_2.scale.0, 1.25);

    Ok(())
  }
}
