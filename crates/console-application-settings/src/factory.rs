//! Exercise the installed baseline against the schemas the panels use.
//! Each assignment must have exactly one owner and a canonical spelling.

use console_application_settings_language::DICTATION;
use console_core_battery::Thresholds;
use console_core_schema::{Codec, Schema};
use console_device_default_applications::{
  clock::CLOCK, editors::Kind, engines::SEARCH, keyboard::AutomaticAction,
};
use console_device_preferences::{Profile, input::DESKTOP};
use console_panel_user_interface::reading::appearance::{ColorRole, FACE, SIZE};
use console_program_response_times::measuring::MEASURING;
use console_media_sound_effects::SoundEffects;
use std::collections::BTreeSet;

const FACTORY: &str = include_str!("../../../files/home/@user@/.config/console/factory-defaults");

#[derive(Debug)]
enum Defect {
  Duplicate,
  Missing,
  Decode,
  Encode,
  Noncanonical,
  BatteryOrder,
}

type Checked = Result<(), (&'static str, Defect)>;

struct Baseline {
  profile: Profile,
  checked: BTreeSet<&'static str>,
}

impl Baseline {
  fn verify<S: Codec<Encoded = str>>(&mut self, key: &'static str, schema: &S) -> Checked {
    self
      .checked
      .insert(key)
      .then_some(())
      .ok_or((key, Defect::Duplicate))?;
    let Ok(value) = self.profile.value(key);
    let text = value.ok_or((key, Defect::Missing))?;
    let decoded = schema.decode(text).map_err(|_| (key, Defect::Decode))?;
    let encoded = schema.encode(&decoded).map_err(|_| (key, Defect::Encode))?;
    (encoded == text)
      .then_some(())
      .ok_or((key, Defect::Noncanonical))
  }

  fn desktop(&mut self) -> Checked {
    let Ok(fields) = DESKTOP.describe();

    for field in fields {
      let Ok(definition) = field.describe();
      self.verify(definition.key, field)?;
    }

    self.keyboard()
  }

  fn keyboard(&mut self) -> Checked {
    let layout = &console_input_alphabets::LAYOUT;
    self.verify(layout.key, &layout.schema)?;
    let Ok(alphabets) = console_input_alphabets::preference();
    self.verify(alphabets.key, &alphabets.schema)?;

    for action in AutomaticAction::EVERY {
      let Ok(toggle) = action.schema();
      self.verify(toggle.key, &toggle)?;
    }

    Ok(())
  }

  fn device(&mut self) -> Checked {
    use console_device_preferences::{brightness, haptics};
    use console_night_light_client::SCHEDULE;

    for field in [brightness::MINIMUM, brightness::MAXIMUM, brightness::STEP] {
      self.verify(field.key, &field.schema)?;
    }
    self.verify(brightness::FOLLOW.key, &brightness::FOLLOW.schema)?;
    for field in [haptics::ROUTER, haptics::GAME] {
      self.verify(field.key, &field.schema)?;
    }
    self.verify(SCHEDULE.key, &SCHEDULE.schema)
  }

  fn battery(&mut self) -> Checked {
    let levels = Thresholds
      .decode(FACTORY)
      .map_err(|_| ("battery thresholds", Defect::BatteryOrder))?;

    for step in console_core_battery::EVERY {
      let Ok(key) = step.key();
      let Ok(bounds) = levels.bounds(step);
      self.verify(key, &bounds)?;
    }

    Ok(())
  }

  fn books(&mut self) -> Checked {
    self.verify(FACE.key, &FACE.schema)?;
    self.verify(SIZE.key, &SIZE.schema)?;

    for role in ColorRole::VARIANTS {
      let Ok(paint) = role.preference();
      self.verify(paint.key, &paint.schema)?;
    }

    Ok(())
  }

  fn idle(&mut self) -> Checked {
    use console_device_lock_configuration::{METHOD, idle};

    for action in idle::Action::VARIANTS {
      let Ok(setting) = action.preference(idle::Profile::General);
      self.verify(setting.key, &setting.schema)?;
    }

    self.verify(idle::SUSPEND_LOCK.key, &idle::SUSPEND_LOCK.schema)?;
    self.verify(METHOD.key, &METHOD.schema)
  }

  fn editors(&mut self) -> Checked {
    for kind in [Kind::Pictures, Kind::WebPages, Kind::Text] {
      let Ok(editor) = kind.preference();
      self.verify(editor.key, &editor.schema)?;
    }

    self.verify(SEARCH.key, &SEARCH.schema)
  }

  fn applications(&mut self) -> Checked {
    self.editors()?;
    self.verify(MEASURING.key, &MEASURING.schema)?;
    self.verify(CLOCK.key, &CLOCK.schema)?;
    self.verify(DICTATION.key, &DICTATION.schema)?;
    self.verify(SoundEffects::SWITCH.key, &SoundEffects::SWITCH)
  }
}

#[test]
fn every_shipped_setting_has_one_owner_and_round_trips() -> Checked {
  let Ok(profile) = Profile::from_text(FACTORY);
  let mut baseline = Baseline {
    profile,
    checked: BTreeSet::new(),
  };
  baseline.desktop()?;
  baseline.device()?;
  baseline.battery()?;
  baseline.books()?;
  baseline.applications()?;
  baseline.idle()?;
  let Ok(()) = baseline.check_coverage();
  Ok(())
}

impl Baseline {
  fn check_coverage(&self) -> Result<(), console_core_never::Never> {
    let Ok(shipped) = console_device_preferences::read(FACTORY);
    assert_eq!(self.checked.len(), shipped.len());

    for (key, _) in shipped {
      assert!(
        self.checked.contains(key.as_str()),
        "unregistered factory key {key}"
      );
    }

    Ok(())
  }
}
