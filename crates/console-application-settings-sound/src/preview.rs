//! Volume feedback uses the rocker's readback or a successful slider write.
//! Only a confirmed live output warrants reading the effects preference.
//! An unknown mute reply can show a percentage but cannot authorize sound.
//! The worker checks that preference again when it drains the queue.

use crate::rocker::MuteReport;
use crate::sound::{Thing, VolumeTarget};
use console_application_settings_controls::level::Muted;
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_media_sound_effects::SoundEffects;
use console_media_sound_effects::preview::PreviewServices;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VolumeChange {
  Applied,
  Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Preview<'a> {
  Silent,
  CheckSettings { sink: &'a str, level: Option<i64> },
}

impl<'a> Preview<'a> {
  fn rocker(sink: &'a str, mute: MuteReport, level: Option<i64>) -> Result<Self, Never> {
    Ok(match mute {
      MuteReport::Live => Self::CheckSettings { sink, level },
      MuteReport::Muted | MuteReport::Unknown => Self::Silent,
    })
  }

  pub(crate) fn slider(
    change: VolumeChange,
    target: &VolumeTarget,
    item: &'a Thing,
    level: i32,
  ) -> Result<Self, Never> {
    Ok(match (change, target, item.mute) {
      (VolumeChange::Applied, VolumeTarget::Output(_), Muted::No) => Self::CheckSettings {
        sink: &item.name,
        level: Some(i64::from(level)),
      },
      (VolumeChange::Failed, _, _)
      | (VolumeChange::Applied, VolumeTarget::App(_), _)
      | (VolumeChange::Applied, VolumeTarget::Output(_), Muted::Yes) => Self::Silent,
    })
  }

  fn target(self, effects: SoundEffects) -> Result<Option<&'a str>, Never> {
    Ok(match (self, effects) {
      (Self::Silent, _) | (Self::CheckSettings { .. }, SoundEffects::Off) => None,
      (Self::CheckSettings { sink, level }, SoundEffects::On) => match (sink, level) {
        ("", _) | (_, None | Some(..=0)) => None,
        (output, Some(1..)) => Some(output),
      },
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn play<Dependency: PreviewServices>(self) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      match self {
        Self::Silent => return Ok(()),
        Self::CheckSettings { .. } => {}
      }

      let Ok(effects) = SoundEffects::current().run(services.settings());
      let Ok(target) = self.target(effects);
      let output = match target {
        None => return Ok(()),
        Some(output) => output,
      };

      report(console_media_sound_effects::play_volume(output).run(services))
    }
  }
}

fn report(result: Result<(), console_media_sound_effects::PlaybackError>) -> Result<(), Never> {
  match result {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("could not play the volume preview: {fault}"),
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub fn preview<Dependency: PreviewServices>(
  sink: &str,
  mute: MuteReport,
  level: Option<i64>,
) -> impl Effect<(), Never, Dependency> {
  let Ok(plan) = Preview::rocker(sink, mute, level);

  plan.play()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::sound::App;

  const OUTPUTS: [&str; 2] = ["", "headphones"];

  fn verify(plan: Preview<'_>, expected: Option<&str>) -> Result<(), Never> {
    assert_eq!(plan.target(SoundEffects::Off), Ok(None), "{plan:?}");
    assert_eq!(plan.target(SoundEffects::On), Ok(expected), "{plan:?}");

    Ok(())
  }

  #[test]
  fn only_confirmed_rocker_readbacks_can_request_a_preview() {
    let reports = [
      ("Mute: no", true),
      ("  Mute: no\n", true),
      ("Mute: yes", false),
      ("", false),
      ("no", false),
      ("Mute: no extra", false),
    ];

    for (reply, live) in reports {
      let Ok(report) = MuteReport::read(reply);

      for sink in OUTPUTS {
        for level in (-1..=101).map(Some).chain([None, Some(i64::MAX)]) {
          let Ok(plan) = Preview::rocker(sink, report, level);
          assert_eq!(plan != Preview::Silent, live, "{reply:?}");
          let audible = matches!((live, sink.is_empty(), level), (true, false, Some(1..)));
          let Ok(()) = verify(plan, audible.then_some(sink));
        }
      }
    }
  }

  #[test]
  fn only_successful_unmuted_output_writes_can_request_a_preview() {
    use VolumeChange::{Applied, Failed};

    let mut item = Thing::default();
    let output = VolumeTarget::Output(item.index);
    let app = VolumeTarget::App(App::Stream(item.index));
    let writes = [
      (&output, Applied, Muted::No, true),
      (&output, Applied, Muted::Yes, false),
      (&output, Failed, Muted::No, false),
      (&output, Failed, Muted::Yes, false),
      (&app, Applied, Muted::No, false),
      (&app, Applied, Muted::Yes, false),
      (&app, Failed, Muted::No, false),
      (&app, Failed, Muted::Yes, false),
    ];

    for (target, change, mute, live) in writes {
      item.mute = mute;

      for sink in OUTPUTS {
        item.name = sink.to_string();

        for level in 0..=100 {
          let Ok(plan) = Preview::slider(change, target, &item, level);
          assert_eq!(plan != Preview::Silent, live, "{change:?} {mute:?}");
          let audible = matches!((live, sink.is_empty(), level), (true, false, 1..));
          let Ok(()) = verify(plan, audible.then_some(sink));
        }
      }
    }
  }
}
