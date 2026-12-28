//! The Wi-Fi and Bluetooth settings tabs.

use console_application_settings_controls::{Freshness, Reading, rows::unavailable};
use console_bluetooth_client::device::Device;
use console_core_never::Never;
use console_events_client::again::always;
use console_panel_user_interface::page::{ActionOutcome, Page, Showing};
use console_panel_user_interface::tasks::Task;
use console_program_contract::{Effect, Event, EventGroup};

use console_application_settings_controls::rows::previewed;
use console_application_settings_navigation::choosing::{
  Destination, Meeting, SettingsEffect, SettingsEvent,
};
use console_application_settings_navigation::{Navigation, back_up, looking_at, press};

use crate::rows::{Opens, bluetooth_rows_with, join_with, meeting_rows_with, wifi_rows_with};
use crate::{Devices, wifi};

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

fn wifi_tab<P: crate::WifiSettings>(
  looking: &Navigation,
  reading: Reading,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(shown) = wifi_view(looking);

  match (shown, reading) {
    (WifiView::Share(network), Reading::Fresh) => return P::share(&network),
    (WifiView::Share(_), Reading::Cached) => return Ok(Vec::new()),
    (WifiView::Networks, _) => {}
  }

  let Ok(networks) = P::wifi(reading);

  match networks.freshness {
    Freshness::Unavailable => {
      return unavailable(
        "Wi-Fi",
        networks.available.into_iter().map(|network| network.name),
      );
    }
    Freshness::Preview | Freshness::Current => {}
  }

  wifi_rows_with::<P, _>(
    networks.radio,
    networks.available,
    &networks.saved,
    join_with::<P>,
    |network| {
      let held = looking.clone();
      Ok(move |showing: &dyn Showing| {
        let Ok(()) = press(&held, SettingsEvent::ShowNetwork(network.clone()), showing);
      })
    },
  )
}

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

fn bluetooth_at<P: crate::BluetoothSettings>(
  looking: &Navigation,
  reading: Reading,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(devices) = P::bluetooth(reading);

  match devices.freshness {
    Freshness::Unavailable => unavailable(
      "Bluetooth",
      devices.shown.into_iter().map(|device| device.alias),
    ),
    Freshness::Preview | Freshness::Current => shown_bluetooth::<P>(looking, devices),
  }
}

fn shown_bluetooth<P: crate::BluetoothSettings>(
  looking: &Navigation,
  devices: Devices,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(onto) = looking_at(looking);
  let Ok(standing) = meeting_device(&onto, &devices.shown);

  match standing {
    Some(device) => {
      let Ok(back) = back_up(looking);

      meeting_rows_with::<P>(&device, back)
    }
    None => {
      let Ok(opens) = meeting(looking);

      bluetooth_rows_with::<P>(devices.power, devices.discovery, devices.shown, opens)
    }
  }
}

fn meeting_device(onto: &Destination, shown: &[Device]) -> Result<Option<Device>, Never> {
  Ok(match onto {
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
  })
}

pub fn bluetooth_page(title: &str, looking: &Navigation) -> Result<Page, Never> {
  bluetooth_page_with::<console_application_settings_controls::Linux>(title, looking)
}

pub fn bluetooth_page_with<P: crate::BluetoothSettings>(
  title: &str,
  looking: &Navigation,
) -> Result<Page, Never> {
  let drawing = looking.clone();
  let backing_bluetooth = looking.clone();
  let Ok(page) = previewed(title, move |reading| bluetooth_at::<P>(&drawing, reading));
  let Ok(watch) = P::watch();
  let Ok(watched) = page.with_watch(watch);
  let Ok(listening) = watched.with_subscription(EventGroup::Bluetooth, always);
  listening.on_back(move |showing| {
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
  wifi_page_with::<console_application_settings_controls::Linux>(title, looking)
}

pub fn wifi_page_with<P: crate::WifiSettings>(
  title: &str,
  looking: &Navigation,
) -> Result<Page, Never> {
  let drawing = looking.clone();
  let sharing = looking.clone();
  let Ok(page) = previewed(title, move |reading| wifi_tab::<P>(&drawing, reading));
  let Ok(sharing_page) = page.on_back(move |showing| {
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
    let Ok(()) = P::stop_sharing();

    match back {
      ActionOutcome::Stay => showing.refresh(),
      ActionOutcome::Close => {}
    }

    back
  });

  let Ok(links) = sharing_page.with_subscription(EventGroup::Network, always);
  let Ok(scans) = links.with_subscription(EventGroup::Wifi, always);
  scans.on_arriving(|showing| {
    let Ok(command) = P::rescan();
    let Ok(task) = Task::of(command);
    showing.run(task);
  })
}
