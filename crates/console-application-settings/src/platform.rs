//! Select a provider for each tab independently. A platform may share an
//! implementation across tabs or replace individual services.

pub use console_application_settings_battery::{BatteryStatus, PowerSettings};
pub use console_application_settings_books::Books;
pub use console_application_settings_controls::{Linux, Reading};
pub use console_application_settings_display::DisplaySettings;
pub use console_application_settings_general::General;
pub use console_application_settings_language::LanguageSettings;
pub use console_application_settings_language::keyboard_layouts::LayoutFault;
pub use console_application_settings_network::{BluetoothSettings, WifiSettings};
pub use console_application_settings_network::{Devices, Networks};
pub use console_application_settings_notifications::Notifications;
pub use console_application_settings_security::{LockTiming, Security};
pub use console_application_settings_sound::{
  Band, Playback, microphone_contract, rows::SoundControls,
};
pub use console_application_settings_sound::{MicrophoneSettings, Sound};
pub use console_application_settings_status_bar::StatusBar;
pub use console_application_settings_theme::Themes;
pub use console_application_settings_wallpaper::Wallpaper;

pub trait Platform {
  type Sound: Sound;
  type Microphone: MicrophoneSettings;
  type Wifi: WifiSettings;
  type Bluetooth: BluetoothSettings;
  type Battery: PowerSettings;
  type Notifications: Notifications;
  type Display: DisplaySettings;
  type StatusBar: StatusBar;
  type Theme: Themes;
  type Wallpaper: Wallpaper;
  type Language: LanguageSettings;
  type General: General;
  type Books: Books;
  type Security: Security;
}

impl Platform for Linux {
  type Sound = Linux;
  type Microphone = Linux;
  type Wifi = Linux;
  type Bluetooth = Linux;
  type Battery = Linux;
  type Notifications = Linux;
  type Display = Linux;
  type StatusBar = Linux;
  type Theme = Linux;
  type Wallpaper = Linux;
  type Language = Linux;
  type General = Linux;
  type Books = Linux;
  type Security = Linux;
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_never::Never;
  use console_panel_user_interface::page::{Handler, Nowhere, Page, Row};
  use microphone_contract::{Change, Input, Inputs, Microphones, Mute};

  struct Desktop;

  struct Audio(Reading);

  impl Platform for Desktop {
    type Sound = Linux;
    type Microphone = Desktop;
    type Wifi = Linux;
    type Bluetooth = Linux;
    type Battery = Linux;
    type Notifications = Linux;
    type Display = Linux;
    type StatusBar = Linux;
    type Theme = Linux;
    type Wallpaper = Linux;
    type Language = Linux;
    type General = Linux;
    type Books = Linux;
    type Security = Linux;
  }

  impl MicrophoneSettings for Desktop {
    type Inputs = Audio;

    fn microphones(reading: Reading) -> Result<Audio, Never> {
      Ok(Audio(reading))
    }
  }

  impl Microphones for Audio {
    type Error = std::io::Error;

    fn inputs(&mut self) -> std::io::Result<Inputs> {
      assert_eq!(self.0, Reading::Cached);
      Ok(Inputs {
        devices: vec![
          Input {
            id: "built-in".to_string(),
            label: "Array".to_string(),
            percent: 40,
            mute: Mute::Live,
          },
          Input {
            id: "headset".to_string(),
            label: "USB".to_string(),
            percent: 25,
            mute: Mute::Muted,
          },
        ],
        selected: Some("headset".to_string()),
      })
    }

    fn level(&mut self, device: &str) -> std::io::Result<i32> {
      assert_eq!(self.0, Reading::Fresh);
      assert_eq!(device, "headset");
      Ok(35)
    }

    fn change(&mut self, device: &str, change: Change) -> std::io::Result<()> {
      assert_eq!(self.0, Reading::Fresh);
      assert!(matches!(
        (device, change),
        ("built-in", Change::Select)
          | ("headset", Change::SetMute(Mute::Live))
          | ("headset", Change::SetVolume { from: 35, to: 40 })
      ));
      Ok(())
    }
  }

  #[test]
  fn hardware_tabs_listen_for_refreshes_while_open() -> Result<(), &'static str> {
    use console_program_contract::EventGroup;

    let Ok(card) = crate::card_with::<Desktop>(&[]);
    let pages = (card.build)();
    let Ok(()) = (card.done)();
    let Ok([sound, bluetooth, wifi, battery, ..]) = crate::rows::tabs();

    for (title, group) in [
      (&sound, EventGroup::Sound),
      (&bluetooth, EventGroup::Bluetooth),
      (&wifi, EventGroup::Wifi),
      (&wifi, EventGroup::Network),
      (&battery, EventGroup::Battery),
    ] {
      let interest = pages
        .iter()
        .find(|page| &page.title == title)
        .and_then(|page| page.listens.get(&group))
        .ok_or("missing hardware subscription")?;
      assert_eq!(
        interest("refresh-hardware"),
        Ok(console_events_client::again::Worth::Querying)
      );
    }

    Ok(())
  }

  #[derive(Clone, Copy)]
  enum Missing {
    SoundTab,
    SoundPreview,
    Inputs,
    Volume,
    Adjustment,
    MuteAction,
  }

  #[test]
  fn a_desktop_can_replace_only_microphone_controls() -> Result<(), &'static str> {
    match replaced() {
      Ok(()) => Ok(()),
      Err(missing) => {
        let Ok(sentence) = missing_sentence(missing);

        Err(sentence)
      }
    }
  }

  fn replaced() -> Result<(), Missing> {
    let Ok(pages) = desktop_pages();
    let Ok(expected) = crate::rows::tabs();
    assert!(pages.iter().map(|page| &page.title).eq(expected.iter()));
    let rows = microphone_rows(&pages)?;
    check_inputs(&rows)?;
    check_volume(&rows)?;

    press_mute(&rows)
  }

  fn desktop_pages() -> Result<Vec<Page>, Never> {
    let Ok(card) = crate::card_with::<Desktop>(&[]);
    let pages = (card.build)();
    let Ok(()) = (card.done)();

    Ok(pages)
  }

  fn microphone_rows(pages: &[Page]) -> Result<Vec<Row>, Missing> {
    let sound = match pages.first() {
      Some(sound) => sound,
      None => return Err(Missing::SoundTab),
    };
    let preview = match sound.meanwhile.as_ref() {
      Some(preview) => preview,
      None => return Err(Missing::SoundPreview),
    };

    Ok(preview())
  }

  fn check_inputs(rows: &[Row]) -> Result<(), Missing> {
    let picker = match rows
      .iter()
      .find(|row| row.says == "Input")
      .and_then(|row| row.choices.as_ref())
    {
      Some(picker) => picker,
      None => return Err(Missing::Inputs),
    };
    assert_eq!(picker.said, ["Array", "USB"]);
    assert_eq!(picker.chosen, 1);
    (picker.choose)(&Nowhere, 0);

    Ok(())
  }

  fn check_volume(rows: &[Row]) -> Result<(), Missing> {
    let volume = match rows.iter().find(|row| row.says == "Microphone Volume") {
      Some(volume) => volume,
      None => return Err(Missing::Volume),
    };
    assert_eq!(volume.aside, "25%");
    let adjust = match volume.level.as_ref() {
      Some(adjust) => adjust,
      None => return Err(Missing::Adjustment),
    };
    adjust(1);

    Ok(())
  }

  fn press_mute(rows: &[Row]) -> Result<(), Missing> {
    match rows
      .iter()
      .find(|row| row.says == "Mute Microphone")
      .and_then(|row| row.does.as_ref())
    {
      Some(Handler::Call(press)) => {
        let _ = press(&Nowhere);

        Ok(())
      }
      Some(Handler::Run(_) | Handler::AfterClose(_)) | None => Err(Missing::MuteAction),
    }
  }

  fn missing_sentence(missing: Missing) -> Result<&'static str, Never> {
    match missing {
      Missing::SoundTab => Ok("missing Sound tab"),
      Missing::SoundPreview => Ok("missing Sound preview"),
      Missing::Inputs => Ok("missing inputs"),
      Missing::Volume => Ok("missing volume"),
      Missing::Adjustment => Ok("missing adjustment"),
      Missing::MuteAction => Ok("missing mute action"),
    }
  }
}
