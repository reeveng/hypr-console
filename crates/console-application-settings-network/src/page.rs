//! The Wi-Fi and Bluetooth settings tabs.

use console_bluetooth_client::device::Device;
use console_bluetooth_pairing_agent::command;
use console_core_external_programs::Program;
use console_core_never::Never;
use console_panel_user_interface::before::{self, LocalObservations, last, run_and_note};
use console_panel_user_interface::page::{ActionOutcome, Page, Showing};
use console_panel_user_interface::tasks::Task;
use console_program_contract::{Effect, Event};

use console_application_settings_controls::rows::computed;
use console_application_settings_navigation::choosing::{
  Destination, Meeting, SettingsEffect, SettingsEvent,
};
use console_application_settings_navigation::{Navigation, back_up, looking_at, press};

use crate::rows::{Opens, bluetooth_rows, join, meeting_rows, wifi_rows};
use crate::{bluetooth, network_code, wifi};

enum WifiView {
  Networks,
  Share(wifi::Network),
}

fn wifi_view(held: &Navigation) -> Result<WifiView, Never> {
  let shared = match held.address.get() {
    Ok(state) => state.shared_network,
    Err(fault) => {
      console_core_logging::warn!("could not read the active Wi-Fi share: {fault}");
      None
    }
  };

  Ok(shared.map_or(WifiView::Networks, WifiView::Share))
}

const WIFI_RADIO: &str = "wifi radio";
const KNOWN: &str = "wifi known";
const IN_RANGE: &str = "wifi in range";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Wifi<'a> {
  radio: &'a str,
  known: &'a str,
  in_range: &'a str,
}

fn wifi_at(
  said: Wifi<'_>,
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let on = wifi::on(said.radio)?;
  let networks = wifi::networks(said.in_range)?;
  let saved = wifi::saved(said.known)?;

  wifi_rows(on, networks, &saved, join, |network| {
    let held = looking.clone();
    Ok(move |showing: &dyn Showing| {
      let Ok(()) = press(&held, SettingsEvent::ShowNetwork(network.clone()), showing);
    })
  })
}

fn wifi_tab(looking: &Navigation) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(shown) = wifi_view(looking);

  match shown {
    WifiView::Share(network) => return network_code::rows(&network),
    WifiView::Networks => {}
  }

  let Ok(radio) =
    LocalObservations::run(run_and_note(WIFI_RADIO, Program::Nmcli, &["radio", "wifi"]));
  let Ok(known) = LocalObservations::run(run_and_note(KNOWN, Program::Nmcli, &wifi::KNOWN));
  let Ok(in_range) = LocalObservations::run(run_and_note(
    IN_RANGE,
    Program::Nmcli,
    &["-t", "-f", wifi::FIELDS, "device", "wifi", "list"],
  ));

  wifi_at(
    Wifi {
      radio: &radio,
      known: &known,
      in_range: &in_range,
    },
    looking,
  )
}

fn wifi_meanwhile(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(shown) = wifi_view(looking);

  match shown {
    WifiView::Share(_) => return Ok(Vec::new()),
    WifiView::Networks => {}
  }

  let Ok(radio) = LocalObservations::run(last(WIFI_RADIO));
  let Ok(known) = LocalObservations::run(last(KNOWN));
  let Ok(in_range) = LocalObservations::run(last(IN_RANGE));

  wifi_at(
    Wifi {
      radio: &radio,
      known: &known,
      in_range: &in_range,
    },
    looking,
  )
}

fn look_again(showing: &dyn Showing) -> Result<(), Never> {
  let Ok(rescanning) =
    console_program_contract::Command::external(Program::Nmcli, &["device", "wifi", "rescan"]);
  let Ok(rescans) = Task::of(rescanning);

  showing.run(rescans);

  Ok(())
}

const BLUETOOTH: &str = "bluetooth";

fn meeting(looking: &Navigation) -> Result<impl Opens, Never> {
  let held = looking.clone();

  Ok(move |device: &Device, at: u32, showing: &dyn Showing| {
    let meeting = Meeting {
      address: device.address,
      at,
    };
    let Ok(()) = press(
      &held,
      SettingsEvent::Opened(Destination::Meeting(meeting)),
      showing,
    );
  })
}

fn bluetooth_at(
  looking: &Navigation,
  answer: &[u8],
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(objects) = bluetooth::read(answer);
  let Ok(shown) = bluetooth::shown(&objects);
  let Ok(power) = objects.power();
  let Ok(discovery) = objects.discovery();
  let Ok(onto) = looking_at(looking);

  let standing = match onto {
    Destination::Meeting(meeting) => shown
      .iter()
      .find(|device| device.address == meeting.address)
      .cloned(),
    Destination::Settings
    | Destination::Search
    | Destination::Dictation
    | Destination::Kind(_)
    | Destination::Languages
    | Destination::Language(_)
    | Destination::Alphabets(_)
    | Destination::Zones
    | Destination::Zone(_)
    | Destination::Clock
    | Destination::Wallpaper(_)
    | Destination::QuickWorkspace
    | Destination::QuickWorkspaceApps(_) => None,
  };

  match standing {
    Some(device) => {
      let Ok(back) = back_up(looking);

      meeting_rows(&device, back)
    }
    None => {
      let Ok(opens) = meeting(looking);

      bluetooth_rows(power, discovery, shown, opens)
    }
  }
}

fn bluetooth_tab(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(answer) = bluetooth::asked();
  let Ok(()) = LocalObservations::run(before::keep(BLUETOOTH, &answer));

  bluetooth_at(looking, &answer)
}

fn bluetooth_meanwhile(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(kept) = LocalObservations::run(before::kept(BLUETOOTH));

  bluetooth_at(looking, &kept)
}

pub fn bluetooth_page(title: &str, looking: &Navigation) -> Result<Page, Never> {
  let drawing_bluetooth = looking.clone();
  let waiting_bluetooth = looking.clone();
  let backing_bluetooth = looking.clone();

  let Ok(asked) = computed(move || bluetooth_tab(&drawing_bluetooth));
  let Ok(page) = Page::new(title, asked);
  let Ok(page_2) = page.meanwhile(move || {
    let Ok(rows) = bluetooth_meanwhile(&waiting_bluetooth);

    rows
  });
  let Ok(searching) = command::command_line(&command::Action::Search);
  let words: Vec<&str> = searching.iter().map(String::as_str).collect();
  let Ok(watch) = console_panel_user_interface::page::Watch::command(&words);
  let Ok(page_3) = page_2.with_watch(watch);

  page_3.on_back(move |showing| {
    let Ok(was) = looking_at(&backing_bluetooth);

    match was {
      Destination::Meeting(_) => {
        let Ok(()) = press(&backing_bluetooth, SettingsEvent::Back, showing);

        ActionOutcome::Stay
      }
      Destination::Settings
      | Destination::Search
      | Destination::Dictation
      | Destination::Kind(_)
      | Destination::Languages
      | Destination::Language(_)
      | Destination::Alphabets(_)
      | Destination::Zones
      | Destination::Zone(_)
      | Destination::Clock
      | Destination::Wallpaper(_)
      | Destination::QuickWorkspace
      | Destination::QuickWorkspaceApps(_) => ActionOutcome::Close,
    }
  })
}

pub fn wifi_page(title: &str, looking: &Navigation) -> Result<Page, Never> {
  let drawing = looking.clone();
  let waiting = looking.clone();
  let sharing = looking.clone();
  let Ok(asked) = computed(move || wifi_tab(&drawing));
  let Ok(page) = Page::new(title, asked);
  let Ok(page_2) = page.meanwhile(move || {
    let Ok(rows) = wifi_meanwhile(&waiting);

    rows
  });
  let Ok(page_3) = page_2.on_back(move |showing| {
    let back = match sharing
      .address
      .send(Event::Custom(SettingsEvent::HideNetwork))
    {
      Ok(effects) => effects
        .iter()
        .find(|effect| matches!(effect, Effect::Custom(SettingsEffect::NetworkHidden)))
        .map_or(ActionOutcome::Close, |_| ActionOutcome::Stay),
      Err(fault) => {
        console_core_logging::warn!("could not close the active Wi-Fi share: {fault}");
        ActionOutcome::Close
      }
    };
    let Ok(()) = network_code::put_away();

    match back {
      ActionOutcome::Stay => showing.refresh(),
      ActionOutcome::Close => {}
    }

    back
  });

  page_3.on_arriving(|showing| {
    let Ok(()) = look_again(showing);
  })
}
