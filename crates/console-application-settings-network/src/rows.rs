use crate::{bluetooth, wifi};
use console_application_settings_controls::level::{CELLS, Muted, bar};
use console_application_settings_controls::rows::{Chosen, answer, turned_by};
use console_bluetooth_client::adapter::{Discovery, Power};
use console_bluetooth_client::agent::{self, LONGEST_PIN, PinCode, PinEntry};
use console_bluetooth_client::cards;
use console_bluetooth_client::command::{Action, Once};
use console_bluetooth_client::device::{Connection, Device, Pairing};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide};
use console_core_controls::Switch;
#[cfg(test)]
use console_device_external_programs::Program;
use console_core_never::Never;
use console_panel_user_interface::page::{
  ActionOutcome, AnswerError, Aside, Handler, NOW, Row, Showing, Subject, YET, validated_answer,
};
use console_panel_user_interface::tasks::Task;
#[cfg(test)]
use console_program_contract::Command;

pub fn strength(signal: i32) -> Result<String, Never> {
  bar(signal, Muted::No, CELLS.within_limits_divide(2))
}

pub fn wifi_rows<Share: Chosen>(
  on: wifi::Radio,
  networks: Vec<wifi::Network>,
  known: &[String],
  join: impl Fn(wifi::Network, wifi::Known) -> Result<Handler, Never>,
  share: impl Fn(wifi::Network) -> Result<Share, Never>,
) -> Result<Vec<Row>, Never> {
  wifi_rows_with::<console_application_settings_controls::Linux, _>(
    on, networks, known, join, share,
  )
}

pub fn wifi_rows_with<P: crate::WifiSettings, Share: Chosen>(
  on: wifi::Radio,
  networks: Vec<wifi::Network>,
  known: &[String],
  join: impl Fn(wifi::Network, wifi::Known) -> Result<Handler, Never>,
  share: impl Fn(wifi::Network) -> Result<Share, Never>,
) -> Result<Vec<Row>, Never> {
  match on {
    wifi::Radio::Off => radio_off::<P>(),
    wifi::Radio::On => radio_on::<P, Share>(networks, known, join, share),
  }
}

fn radio_off<P: crate::WifiSettings>() -> Result<Vec<Row>, Never> {
  let Ok(turning_on) = P::radio(wifi::Radio::On);
  let Ok(row) = turned_by(WIFI, Switch::Off, turning_on.clone());
  let Ok(row_4) = row.while_running(&turning_on, TURNING_ON.0);

  Ok(vec![row_4])
}

fn radio_on<P: crate::WifiSettings, Share: Chosen>(
  networks: Vec<wifi::Network>,
  known: &[String],
  join: impl Fn(wifi::Network, wifi::Known) -> Result<Handler, Never>,
  share: impl Fn(wifi::Network) -> Result<Share, Never>,
) -> Result<Vec<Row>, Never> {
  let Ok(turning_off) = P::radio(wifi::Radio::Off);
  let Ok(off) = turned_by(WIFI, Switch::On, turning_off.clone());
  let Ok(off_2) = off.while_running(&turning_off, TURNING_OFF.0);
  let mut rows = vec![off_2];
  let Ok(saved) = wifi::SavedNetworks::index(known);

  for network in networks {
    let row = one_row::<P, Share>(&saved, network, &join, &share)?;

    rows.push(row);
  }

  Ok(rows)
}

fn one_row<P: crate::WifiSettings, Share: Chosen>(
  known: &wifi::SavedNetworks<'_>,
  network: wifi::Network,
  join: &impl Fn(wifi::Network, wifi::Known) -> Result<Handler, Never>,
  share: &impl Fn(wifi::Network) -> Result<Share, Never>,
) -> Result<Row, Never> {
  match network.association {
    wifi::Association::Connected => connected_row(network, share),
    wifi::Association::Available => available_row::<P>(known, network, join),
  }
}

fn connected_row<Share: Chosen>(
  network: wifi::Network,
  share: &impl Fn(wifi::Network) -> Result<Share, Never>,
) -> Result<Row, Never> {
  let name = network.name.clone();
  let Ok(shares) = share(network);
  let Ok(row) = Row::text(&name, Aside(NOW));
  let Ok(row_2) = row.offering(move |showing| {
    let shares_2 = shares.clone();

    showing.sure(
      &name,
      Subject(""),
      &[SHOW_CODE],
      Box::new(move |showing_2, _only_one| shares_2(showing_2)),
    );

    ActionOutcome::Stay
  });

  Ok(row_2)
}

fn available_row<P: crate::WifiSettings>(
  known: &wifi::SavedNetworks<'_>,
  network: wifi::Network,
  join: &impl Fn(wifi::Network, wifi::Known) -> Result<Handler, Never>,
) -> Result<Row, Never> {
  let Ok(aside) = strength(network.signal);
  let says = network.name.clone();
  let Ok(already) = known.knows(&network);
  let Ok(plain) = P::connect(&network.name, already);
  let Ok(joins) = join(network, already);
  let Ok(row) = Row::new(&says, Aside(&aside), joins);
  let Ok(row_3) = row.while_running(&plain, &format!("{} {says}", JOINING.0));

  Ok(row_3)
}

pub trait Opens: Fn(&Device, u32, &dyn Showing) + Clone + Send + Sync + 'static {}

impl<F> Opens for F where F: Fn(&Device, u32, &dyn Showing) + Clone + Send + Sync + 'static {}

const RADIO: u32 = 1;

const WIFI: &str = "Wi-Fi";

pub const SHOW_CODE: &str = "Show Network QR Code";

const BLUETOOTH: &str = "Bluetooth";

const PAIR: &str = "Pair";

const FORGET: &str = "Forget This Device";

const FORGET_SURE: &str = "Forget This Device?";

const FORGET_YES: &str = "Forget";

const JOIN: &str = "Connect";

const LEAVE: &str = "Disconnect";

pub const LOOK: &str = "Search for Devices";

pub const LOOKING: &str = "Searching for Devices";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Underway<'a>(&'a str);

const PAIRING: Underway<'static> = Underway("Pairing");

const CONNECTING: Underway<'static> = Underway("Connecting");

const DISCONNECTING: Underway<'static> = Underway("Disconnecting");

const TURNING_ON: Underway<'static> = Underway("Turning On");

const JOINING: Underway<'static> = Underway("Joining");

const TURNING_OFF: Underway<'static> = Underway("Turning Off");

fn bluetooth_task<P: crate::BluetoothSettings>(action: &Action) -> Result<Task, Never> {
  let Ok(command) = P::bluetooth_action(action);
  let Ok(task) = Task::of(command);
  let Ok(attributed) =
    task.from_application(console_notifications_client::Application("Settings"));
  let Ok(answered) = attributed.then(cards::told);

  match action {
    Action::Introduce { .. } => answered.out_loud(),
    Action::Search | Action::Once(_) => Ok(answered),
  }
}

fn bluetooth_switch<P: crate::BluetoothSettings>(
  says: &str,
  state: Aside<'_>,
  action: &Action,
  underway: Underway<'_>,
) -> Result<Row, Never> {
  let Ok(command) = P::bluetooth_action(action);
  let Ok(task) = bluetooth_task::<P>(action);
  let Ok(runs) = Handler::and_stay(move |showing| showing.run(task.clone()));
  let Ok(row) = Row::new(says, state, runs);

  row.while_running(&command, underway.0)
}

struct ConnectionChange {
  action: Action,
  offered: &'static str,
  underway: Underway<'static>,
  listed: String,
}

fn connection_change(device: &Device) -> Result<ConnectionChange, Never> {
  Ok(match device.connection {
    Connection::Connected => ConnectionChange {
      action: Action::Once(Once::Disconnect(device.address)),
      offered: LEAVE,
      underway: DISCONNECTING,
      listed: format!("{} {}", DISCONNECTING.0, device.alias),
    },
    Connection::NotConnected => ConnectionChange {
      action: Action::Once(Once::Connect(device.address)),
      offered: JOIN,
      underway: CONNECTING,
      listed: format!("{} to {}", CONNECTING.0, device.alias),
    },
  })
}

pub fn bluetooth_rows(
  power: Power,
  discovery: Discovery,
  shown: Vec<Device>,
  open: impl Opens,
) -> Result<Vec<Row>, Never> {
  bluetooth_rows_with::<console_application_settings_controls::Linux>(
    power, discovery, shown, open,
  )
}

pub fn bluetooth_rows_with<P: crate::BluetoothSettings>(
  power: Power,
  discovery: Discovery,
  shown: Vec<Device>,
  open: impl Opens,
) -> Result<Vec<Row>, Never> {
  match power {
    Power::Off => {
      let Ok(row) = bluetooth_switch::<P>(
        BLUETOOTH,
        Aside(""),
        &Action::Once(Once::Power(Power::On)),
        TURNING_ON,
      );
      let Ok(row_2) = row.switched(Switch::Off);

      return Ok(vec![row_2]);
    }
    Power::On => {}
  }

  let Ok(off) = bluetooth_switch::<P>(
    BLUETOOTH,
    Aside(""),
    &Action::Once(Once::Power(Power::Off)),
    TURNING_OFF,
  );
  let Ok(off_2) = off.switched(Switch::On);
  let mut rows = vec![off_2];
  let Ok(ordered) = bluetooth::in_order(shown);

  for (from, device) in ordered.into_iter().enumerate() {
    let Ok(from_2) = console_core_number_conversion::fitted::<_, u32>(from);
    let at = from_2.within_limits_add(RADIO);
    let Ok(row) = device_row::<P>(device, at, &open);

    rows.push(row);
  }

  let Ok(last) = match discovery {
    Discovery::Searching => Row::text(LOOKING, Aside(YET)),
    Discovery::NotSearching => {
      bluetooth_switch::<P>(LOOK, Aside(""), &Action::Search, Underway(LOOKING))
    }
  };

  rows.push(last);

  Ok(rows)
}

fn heard_aside(device: &Device) -> Result<String, Never> {
  let heard = match device.signal {
    Some(heard) => heard,
    None => return Ok(YET.to_string()),
  };
  let Ok(share) = bluetooth::share(heard);

  strength(share)
}

fn device_row<P: crate::BluetoothSettings>(
  device: Device,
  at: u32,
  open: &impl Opens,
) -> Result<Row, Never> {
  match device.pairing {
    Pairing::NotPaired => {
      let opening = open.clone();
      let opened = device.clone();
      let Ok(opens) = Handler::and_stay(move |showing| opening(&opened, at, showing));
      let Ok(aside) = heard_aside(&device);

      Row::new(&device.alias, Aside(&aside), opens)
    }
    Pairing::Paired => {
      let aside = match device.connection {
        Connection::Connected => NOW,
        Connection::NotConnected => "",
      };
      let Ok(change) = connection_change(&device);
      let Ok(mut row) = bluetooth_switch::<P>(
        &device.alias,
        Aside(""),
        &change.action,
        Underway(&change.listed),
      );

      row.aside = aside.to_string();

      let opening = open.clone();
      let opened = device.clone();

      row.offering(move |showing| {
        opening(&opened, at, showing);

        ActionOutcome::Stay
      })
    }
  }
}

pub fn meeting_rows(device: &Device, back: impl Chosen) -> Result<Vec<Row>, Never> {
  meeting_rows_with::<console_application_settings_controls::Linux>(device, back)
}

pub fn meeting_rows_with<P: crate::BluetoothSettings>(
  device: &Device,
  back: impl Chosen,
) -> Result<Vec<Row>, Never> {
  let leaving = back.clone();
  let Ok(way_back) = Row::back(&device.alias, move |showing| leaving(showing));
  let mut rows = vec![way_back];

  match device.pairing {
    Pairing::NotPaired => {
      let Ok(row) = pair_row::<P>(device);

      rows.push(row);
    }
    Pairing::Paired => {
      let Ok(change) = connection_change(device);
      let Ok(row) =
        bluetooth_switch::<P>(change.offered, Aside(""), &change.action, change.underway);

      rows.push(row);

      let Ok(forget) = forget_row::<P>(device, back);

      rows.push(forget);
    }
  }

  Ok(rows)
}

const PAIRING_PROMPT: &str = "Bluetooth PIN";

fn pair_row<P: crate::BluetoothSettings>(device: &Device) -> Result<Row, Never> {
  let Ok(entry) = agent::pin_entry(device);
  let address = device.address;
  let introducing = Action::Introduce { address, pin: None };

  match entry {
    PinEntry::NotTyped => bluetooth_switch::<P>(PAIR, Aside(""), &introducing, PAIRING),
    PinEntry::Typed => {
      let Ok(plain) = P::bluetooth_action(&introducing);
      let Ok(asks) = Handler::and_stay(move |showing| {
        let Ok(respond) = validated_answer(move |answered, written| {
          let Ok(read) = PinCode::read(written);
          let pin = match read {
            Some(pin) => pin,
            None => {
              return Err(AnswerError(format!(
                "Enter a Bluetooth PIN of 1 to {LONGEST_PIN} bytes"
              )));
            }
          };
          let Ok(task) = bluetooth_task::<P>(&Action::Introduce {
            address,
            pin: Some(pin),
          });

          answered.run(task);

          Ok(())
        });
        showing.ask_with_validation(PAIRING_PROMPT, respond);
      });

      let Ok(row) = Row::new(PAIR, Aside(""), asks);

      row.while_running(&plain, PAIRING.0)
    }
  }
}

fn forget_row<P: crate::BluetoothSettings>(
  device: &Device,
  back: impl Chosen,
) -> Result<Row, Never> {
  let Ok(task) = bluetooth_task::<P>(&Action::Once(Once::Forget(device.address)));
  let name = device.alias.clone();

  let Ok(forgets) = Handler::and_stay(move |showing| {
    let removing = task.clone();
    let going_back = back.clone();

    showing.sure(
      FORGET_SURE,
      Subject(&name),
      &[FORGET_YES],
      Box::new(move |sure, _| {
        sure.run(removing);
        going_back(sure);
      }),
    );
  });

  Row::new(FORGET, Aside(""), forgets)
}

pub fn join(network: wifi::Network, known: wifi::Known) -> Result<Handler, Never> {
  join_with::<console_application_settings_controls::Linux>(network, known)
}

pub fn join_with<P: crate::WifiSettings>(
  network: wifi::Network,
  known: wifi::Known,
) -> Result<Handler, Never> {
  Handler::and_stay(move |showing| {
    let name = network.name.clone();

    match (known, network.security) {
      (wifi::Known::Yes, _) | (wifi::Known::No, wifi::Security::Open) => {
        let Ok(plain) = P::connect(&name, known);
        let Ok(joins) = joining(&name, plain);

        showing.run(joins);
      }
      (wifi::Known::No, wifi::Security::Secured) => {
        let asking = name.clone();

        let Ok(respond) = answer(move |showing_2, word| {
          let Ok(typed) = P::connect_with_password(&asking);
          let Ok(joins) = joining(&asking, typed);

          let Ok(private) = joins.with_private_line(word);
          showing_2.run(private);
        });
        showing.ask(&format!("Password for {name}"), respond);
      }
    }
  })
}

fn joining(name: &str, command: console_program_contract::Command) -> Result<Task, Never> {
  let name_2 = name.to_string();
  let Ok(task) = Task::of(command);

  let Ok(attributed) =
    task.from_application(console_notifications_client::Application("Settings"));
  attributed.then(move |answer| {
    let Ok(said) = wifi::joined(&name_2, answer);

    Ok(Some(said))
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::bluetooth::room::{FRIEND, JOINED, STRANGER, device, named, quiet};
  use console_bluetooth_client::command;
  use console_bluetooth_client::device::PairingMethod;
  use console_core_iteration::reject::*;
  use console_core_number_conversion::fitted;
  use console_panel_user_interface::page::{Active, Control, Nowhere};
  use console_panel_user_interface::tasks::{self, Running, Speaks, Started};
  use std::collections::BTreeSet;

  type Failure = Box<dyn std::error::Error>;

  fn nowhere() -> Result<impl Chosen, Never> {
    Ok(|_: &dyn Showing| ())
  }

  fn silence(_: i64, _: &'static str) -> Result<Handler, Never> {
    Handler::and_stay(|_| ())
  }

  fn says(rows: &[Row]) -> Result<Vec<&str>, Never> {
    Ok(rows.iter().map(|row| row.says.as_str()).collect())
  }

  fn row<'a>(rows: &'a [Row], said: &str) -> Result<&'a Row, Failure> {
    let found = rows
      .iter()
      .find(|row| row.says == said)
      .ok_or(format!("no row says {said:?}"))?;

    Ok(found)
  }

  fn wifi_of(on: wifi::Radio, networks: Vec<wifi::Network>) -> Result<Vec<Row>, Never> {
    wifi_rows(on, networks, &[], |_, _| silence(0, ""), |_| nowhere())
  }

  fn bluetooth_of(on: Power, shown: Vec<Device>) -> Result<Vec<Row>, Never> {
    bluetooth_rows(
      on,
      Discovery::NotSearching,
      shown,
      |_: &Device, _, _: &dyn Showing| (),
    )
  }

  fn while_looking(shown: Vec<Device>) -> Result<Vec<Row>, Never> {
    bluetooth_rows(
      Power::On,
      Discovery::Searching,
      shown,
      |_: &Device, _, _: &dyn Showing| (),
    )
  }

  fn heard(said: &[&str], loudness: &[i16]) -> Result<Vec<Device>, Never> {
    Ok(
      said
        .iter()
        .zip(loudness)
        .zip(0_u8..)
        .map(|((alias, heard), last)| {
          let Ok(one) = device(
            last,
            alias,
            (Pairing::NotPaired, Connection::NotConnected, Some(*heard)),
          );

          one
        })
        .collect(),
    )
  }

  fn meeting(device: &Device) -> Result<Vec<String>, Never> {
    let Ok(nowhere) = nowhere();
    let Ok(rows) = meeting_rows(device, nowhere);

    Ok(rows.into_iter().map(|row| row.says).collect())
  }

  struct Pressed {
    typed: &'static str,
    asked: std::cell::Cell<Vec<String>>,
    answered: std::cell::Cell<Result<(), AnswerError>>,
    ran: std::cell::Cell<Vec<console_program_contract::Command>>,
    speaking: std::cell::Cell<Vec<Speaks>>,
  }

  fn written<T>(into: &std::cell::Cell<Vec<T>>, one: T) -> Result<(), Never> {
    let mut records = into.take();
    records.push(one);
    into.set(records);

    Ok(())
  }

  fn read_back<T>(from: &std::cell::Cell<Vec<T>>) -> Result<Vec<T>, Never> {
    Ok(from.take())
  }

  impl Showing for Pressed {
    fn refresh(&self) {}

    fn replace(&self, _standing_on: u32) {}

    fn forget_typing(&self) {}

    fn ask(&self, question: &str, then: console_panel_user_interface::page::Answer) {
      let Ok(()) = written(&self.asked, question.to_string());

      then(self, self.typed);
    }

    fn ask_with_validation(
      &self,
      question: &str,
      then: console_panel_user_interface::page::ValidatedAnswer,
    ) {
      let Ok(()) = written(&self.asked, question.to_string());
      self.answered.set(then(self, self.typed));
    }

    fn sure(
      &self,
      question: &str,
      _about: Subject<'_>,
      _does: &[&str],
      _then: console_panel_user_interface::page::Confirmation,
    ) {
      let Ok(()) = written(&self.asked, question.to_string());
    }

    fn ask_aloud(
      &self,
      _question: &str,
      _initial: console_panel_user_interface::page::Initial<'_>,
      _then: console_panel_user_interface::page::Answer,
    ) {
    }

    fn open_out(&self) {}

    fn toggle_full_screen(&self) {}

    fn zoom_by(&self, _factor: f64) {}

    fn select(&self, _keys: Vec<String>) {}

    fn turn_to(&self, _tab: u32) {}

    fn run(&self, task: Task) {
      let Ok(()) = written(&self.speaking, task.speaks);
      let Ok(()) = written(&self.ran, task.command);
    }

    fn interrupt(&self, _command: &console_program_contract::Command) {}

    fn leave_running(&self, _arguments: Vec<String>) {}
  }

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  struct Typing(&'static str);

  fn pressed(rows: &[Row], says: &str, typing: Typing) -> Result<Pressed, Failure> {
    let found = row(rows, says)?;
    let pressing = Pressed {
      typed: typing.0,
      asked: std::cell::Cell::new(Vec::new()),
      answered: std::cell::Cell::new(Ok(())),
      ran: std::cell::Cell::new(Vec::new()),
      speaking: std::cell::Cell::new(Vec::new()),
    };

    match &found.does {
      Some(Handler::Call(act)) => {
        let _stays = act(&pressing);
      }
      Some(Handler::Run(_) | Handler::AfterClose(_)) | None => {
        return Err(Failure::from(format!("{says:?} has nothing to press")));
      }
    }

    Ok(pressing)
  }

  fn line(action: &command::Action) -> Result<console_program_contract::Command, Never> {
    command::of(action)
  }

  fn back_to(says: &str) -> Result<String, Never> {
    let Ok(row) = Row::back(says, |_| ());

    Ok(row.says)
  }

  #[test]
  fn a_radio_that_is_looking_says_so_where_the_press_that_starts_it_was() -> Result<(), Failure> {
    let Ok(looking) = while_looking(Vec::new());
    let last = looking.last().ok_or("a last row")?;

    assert_eq!(last.says, LOOKING);
    assert!(
      last.does.is_none(),
      "a row saying it is looking is not a row to press"
    );

    let Ok(idle) = bluetooth_of(Power::On, Vec::new());
    let last_2 = idle.last().ok_or("a last row")?;

    assert_eq!(last_2.says, LOOK);

    Ok(())
  }

  #[test]
  fn the_loudest_stranger_is_the_nearest_row_to_the_thumb() {
    let Ok(heard) = heard(&["Far", "Near", "Middling"], &[-95, -40, -70]);
    let Ok(rows) = while_looking(heard);

    assert_eq!(
      says(&rows),
      Ok(vec![BLUETOOTH, "Near", "Middling", "Far", LOOKING])
    );
  }

  #[test]
  fn a_device_that_only_said_its_address_is_drawn_under_the_ones_that_said_a_name() {
    let Ok(silent) = quiet(
      0xFF,
      (Pairing::NotPaired, Connection::NotConnected, Some(-40)),
    );
    let Ok(keys) = device(
      0x66,
      "Blue Keys",
      (Pairing::NotPaired, Connection::NotConnected, Some(-95)),
    );
    let Ok(rows) = while_looking(vec![silent, keys]);

    assert_eq!(
      says(&rows),
      Ok(vec![BLUETOOTH, "Blue Keys", "E0-C1-02-00-B0-FF", LOOKING])
    );
  }

  #[test]
  fn what_a_stranger_says_beside_it_is_how_loud_it_is() -> Result<(), Failure> {
    let Ok(near) = device(
      0,
      "Near",
      (Pairing::NotPaired, Connection::NotConnected, Some(-50)),
    );
    let Ok(silent) = device(1, "Quiet", STRANGER);
    let Ok(rows) = while_looking(vec![near, silent]);
    let Ok(loud) = strength(100);

    let near_2 = row(&rows, "Near")?;
    assert_eq!(near_2.aside, loud);
    let quiet = row(&rows, "Quiet")?;
    assert_eq!(
      quiet.aside, YET,
      "a device the radio has heard nothing from says nothing"
    );

    Ok(())
  }

  #[test]
  fn a_radio_that_is_off_says_so_beside_its_own_name_rather_than_in_it() {
    let Ok(off) = wifi_of(wifi::Radio::Off, Vec::new());
    let Ok(on) = wifi_of(wifi::Radio::On, Vec::new());
    let Ok(on_says) = says(&on);

    assert_eq!(says(&off), Ok(vec![WIFI]));
    assert_eq!(on_says.first().copied(), Some(WIFI));
    assert_eq!(
      off.first().and_then(|row| row.control),
      Some(Control::Switch(Switch::Off))
    );
    assert_eq!(
      on.first().and_then(|row| row.control),
      Some(Control::Switch(Switch::On))
    );

    let Ok(dark) = bluetooth_of(Power::Off, Vec::new());

    assert_eq!(says(&dark), Ok(vec![BLUETOOTH]));
    assert_eq!(
      dark.first().and_then(|row| row.control),
      Some(Control::Switch(Switch::Off))
    );
    assert!(
      dark.first().is_some_and(|row| row.does.is_some()),
      "a row that says Off is still the row that turns it on"
    );
  }

  #[test]
  fn the_one_we_are_on_is_marked_rather_than_offered() -> Result<(), Failure> {
    let Ok(networks) = wifi::networks("yes:Home:71:2437 MHz:WPA2\nno:Cafe:50:2437 MHz:");
    let Ok(rows) = wifi_of(wifi::Radio::On, networks);
    let home = row(&rows, "Home")?;
    let cafe = row(&rows, "Cafe")?;

    assert_eq!(home.now(), Ok(Active::Yes));
    assert!(
      home.does.is_none(),
      "there is nothing to do about being where you are"
    );
    assert!(cafe.does.is_some());

    Ok(())
  }

  fn joined_by_the_card(said: &str, saved: &[String]) -> Result<Vec<Row>, Never> {
    let Ok(networks) = wifi::networks(said);

    wifi_rows(wifi::Radio::On, networks, saved, join, |_| nowhere())
  }

  const HOME_CAFE_AND_LOCKED: &str =
    "no:Home:71:2437 MHz:WPA2\nno:Cafe:50:2437 MHz:\nno:Locked:40:2437 MHz:WPA2";

  #[test]
  fn a_network_is_joined_by_a_press_and_a_locked_one_with_the_password_typed_for_it()
  -> Result<(), Failure> {
    let saved = vec!["Home".to_string()];
    let Ok(rows) = joined_by_the_card(HOME_CAFE_AND_LOCKED, &saved);
    let home = pressed(&rows, "Home", Typing(""))?;
    let cafe = pressed(&rows, "Cafe", Typing(""))?;
    let locked = pressed(&rows, "Locked", Typing("hunter2"))?;
    let Ok(bringing_up) = wifi::joining("Home", wifi::Known::Yes);
    let Ok(connecting) = wifi::joining("Cafe", wifi::Known::No);
    let Ok(with_its_password) = wifi::joining_with_password("Locked");

    assert_eq!(
      read_back(&home.ran),
      Ok(vec![bringing_up]),
      "a saved network is brought up without a password"
    );
    assert_eq!(read_back(&cafe.ran), Ok(vec![connecting]));
    assert_eq!(
      read_back(&locked.asked),
      Ok(vec!["Password for Locked".to_string()])
    );
    assert_eq!(read_back(&locked.ran), Ok(vec![with_its_password]));

    Ok(())
  }

  #[test]
  fn a_network_being_joined_says_so_and_a_second_press_starts_nothing() -> Result<(), Failure> {
    let saved = vec!["Home".to_string()];
    let Ok(rows) = joined_by_the_card(HOME_CAFE_AND_LOCKED, &saved);
    let Ok(bringing_up) = wifi::joining("Home", wifi::Known::Yes);
    let Ok(asked_for) = wifi::joining("Locked", wifi::Known::No);
    let Ok(typed) = wifi::joining_with_password("Locked");

    let Ok(home) = while_running(rows.clone(), &bringing_up, &bringing_up);
    let Ok(locked) = while_running(rows, &typed, &asked_for);
    let joining_home = row(&home, "Joining Home")?;
    let joining_locked = row(&locked, "Joining Locked")?;
    let cafe = row(&home, "Cafe")?;

    assert_eq!(joining_home.aside, YET);
    assert!(
      joining_home.does.is_none(),
      "a second press of a network being joined starts nothing"
    );
    assert!(
      joining_locked.does.is_none(),
      "the network a password was typed for is the one being joined"
    );
    assert!(
      cafe.does.is_some(),
      "joining one network leaves the others to be pressed"
    );

    Ok(())
  }

  #[test]
  fn the_wifi_radio_is_turned_by_a_press_and_says_which_way_while_it_turns() -> Result<(), Failure>
  {
    let Ok(dark) = wifi_of(wifi::Radio::Off, Vec::new());
    let Ok(lit) = wifi_of(wifi::Radio::On, Vec::new());
    let Ok(on) = Command::external(Program::Nmcli, &["radio", "wifi", "on"]);
    let Ok(off) = Command::external(Program::Nmcli, &["radio", "wifi", "off"]);
    let switched_on = pressed(&dark, WIFI, Typing(""))?;
    let switched_off = pressed(&lit, WIFI, Typing(""))?;

    assert_eq!(read_back(&switched_on.ran), Ok(vec![on.clone()]));
    assert_eq!(read_back(&switched_off.ran), Ok(vec![off.clone()]));

    let Ok(turning_on) = while_running(dark, &on, &on);
    let Ok(turning_off) = while_running(lit, &off, &off);
    let turning_on_row = row(&turning_on, TURNING_ON.0)?;
    let turning_off_row = row(&turning_off, TURNING_OFF.0)?;

    assert!(turning_on_row.does.is_none());
    assert!(turning_off_row.does.is_none());

    Ok(())
  }

  #[test]
  fn the_network_we_are_on_offers_its_code_on_y_and_no_other_does() {
    let Ok(networks) = wifi::networks("yes:Home:71:2437 MHz:WPA2\nno:Cafe:50:2437 MHz:WPA2");
    let Ok(rows) = wifi_of(wifi::Radio::On, networks);
    let offered: Vec<&str> = rows
      .iter()
      .reject(|row| row.more.is_none())
      .map(|row| row.says.as_str())
      .collect();

    assert_eq!(offered, ["Home"]);
    assert_eq!(
      says(&rows),
      Ok(vec![WIFI, "Home", "Cafe"]),
      "the code is a choice on Y rather than a row of its own"
    );
  }

  #[test]
  fn a_joined_device_is_marked_and_offers_the_way_out_of_it() -> Result<(), Failure> {
    let Ok(pads) = device(0, "Pads", JOINED);
    let Ok(speaker) = device(1, "Speaker", FRIEND);
    let Ok(rows) = bluetooth_of(Power::On, vec![pads, speaker]);

    let pads_2 = row(&rows, "Pads")?;
    assert_eq!(pads_2.now(), Ok(Active::Yes));
    let speaker_2 = row(&rows, "Speaker")?;
    assert_eq!(speaker_2.now(), Ok(Active::No));

    Ok(())
  }

  #[test]
  fn a_device_no_one_has_been_introduced_to_is_not_offered_a_word_bluez_would_refuse()
  -> Result<(), Failure> {
    let Ok(devices) = named(&["Blue Keys"], STRANGER);
    let Ok(rows) = bluetooth_of(Power::On, devices);
    let stranger = row(&rows, "Blue Keys")?;

    assert!(
      stranger.does.is_some(),
      "a stranger has to be pressable to become known"
    );
    assert_eq!(
      stranger.aside, YET,
      "and has to read as somewhere still to go"
    );

    Ok(())
  }

  #[test]
  fn a_stranger_is_offered_the_pairing_and_a_friend_the_road_and_the_way_out() {
    let Ok(back) = back_to("Blue Keys");
    let Ok(stranger) = device(0, "Blue Keys", STRANGER);
    let Ok(friend) = device(0, "Blue Keys", FRIEND);
    let Ok(joined) = device(0, "Blue Keys", JOINED);

    let Ok(stranger_rows) = meeting(&stranger);
    assert_eq!(stranger_rows, [back.as_str(), PAIR]);
    let Ok(friend_rows) = meeting(&friend);
    assert_eq!(friend_rows, [back.as_str(), JOIN, FORGET]);
    let Ok(joined_rows) = meeting(&joined);
    assert_eq!(joined_rows, [back.as_str(), LEAVE, FORGET]);
  }

  #[test]
  fn a_row_that_acts_on_the_device_the_page_names_does_not_name_it_again() {
    for standing in [STRANGER, FRIEND] {
      let Ok(keyboard) = device(0, "Blue Keys", standing);
      let Ok(said) = meeting(&keyboard);

      for row in said.iter().skip(1) {
        assert!(
          !row.contains("Blue Keys"),
          "{row:?} says the name the page it is on is already titled with"
        );
      }
    }
  }

  #[test]
  fn the_word_for_going_ahead_is_short_and_stands_for_nothing() {
    for word in [FORGET_YES, JOIN, LEAVE, PAIR] {
      let words: BTreeSet<String> = word.split_whitespace().map(str::to_lowercase).collect();

      assert!(
        words.len() <= 2,
        "{word:?} is a sentence where a verb was wanted"
      );

      for standing in ["it", "them", "this", "that", "these", "those"] {
        assert!(
          !words.contains(standing),
          "{word:?} says {standing:?} where the question already said the thing"
        );
      }
    }
  }

  #[test]
  fn every_device_row_is_the_row_its_own_page_comes_back_to() {
    let Ok(devices) = named(&["One", "Two", "Three"], STRANGER);
    let (telling, seen) = std::sync::mpsc::sync_channel(3);
    let Ok(rows) = bluetooth_rows(
      Power::On,
      Discovery::NotSearching,
      devices.clone(),
      move |_: &Device, at, _: &dyn Showing| {
        assert_eq!(telling.try_send(at), Ok(()));
      },
    );

    for row in &rows {
      match &row.does {
        Some(Handler::Call(act)) => {
          let _ = act(&Nowhere);
        }
        Some(Handler::Run(_) | Handler::AfterClose(_)) | None => {}
      }
    }

    let recorded: Vec<_> = seen.try_iter().collect();
    let names: BTreeSet<&str> = devices.iter().map(|device| device.alias.as_str()).collect();
    let standing: Vec<u32> = rows
      .iter()
      .enumerate()
      .reject(|(_, row)| !names.contains(row.says.as_str()))
      .map(|(place, _)| {
        let Ok(place_2) = fitted(place);

        place_2
      })
      .collect();

    assert_eq!(recorded, standing);
  }

  #[test]
  fn every_bluetooth_row_tells_console_bluetooth_about_the_device_it_is_on() -> Result<(), Failure>
  {
    let Ok(pads) = device(0, "Pads", JOINED);
    let Ok(speaker) = device(1, "Speaker", FRIEND);
    let Ok(rows) = bluetooth_of(Power::On, vec![pads.clone(), speaker.clone()]);
    let Ok(dark) = bluetooth_of(Power::Off, Vec::new());

    let Ok(off) = line(&command::Action::Once(Once::Power(Power::Off)));
    let Ok(on) = line(&command::Action::Once(Once::Power(Power::On)));
    let Ok(leaving) = line(&command::Action::Once(Once::Disconnect(pads.address)));
    let Ok(joining) = line(&command::Action::Once(Once::Connect(speaker.address)));
    let Ok(searching) = line(&command::Action::Search);

    let switched = pressed(&rows, BLUETOOTH, Typing(""))?;
    let lit = pressed(&dark, BLUETOOTH, Typing(""))?;
    let left = pressed(&rows, "Pads", Typing(""))?;
    let joined = pressed(&rows, "Speaker", Typing(""))?;
    let looked = pressed(&rows, LOOK, Typing(""))?;

    assert_eq!(read_back(&switched.ran), Ok(vec![off]));
    assert_eq!(read_back(&lit.ran), Ok(vec![on]));
    assert_eq!(read_back(&left.ran), Ok(vec![leaving]));
    assert_eq!(read_back(&joined.ran), Ok(vec![joining]));
    assert_eq!(read_back(&looked.ran), Ok(vec![searching]));

    Ok(())
  }

  #[test]
  fn a_device_that_pairs_without_a_typed_pin_pairs_at_the_press() -> Result<(), Failure> {
    let Ok(keyboard) = device(0xC3, "Blue Keys", STRANGER);
    let Ok(nowhere) = nowhere();
    let Ok(rows) = meeting_rows(&keyboard, nowhere);
    let pairing = pressed(&rows, PAIR, Typing(""))?;

    let Ok(introducing) = line(&command::Action::Introduce {
      address: keyboard.address,
      pin: None,
    });

    assert_eq!(
      read_back(&pairing.asked),
      Ok(Vec::new()),
      "nothing is asked of somebody bluez will not need a PIN from"
    );
    assert_eq!(read_back(&pairing.ran), Ok(vec![introducing]));

    Ok(())
  }

  #[test]
  fn a_device_that_pairs_only_by_a_pin_from_its_box_asks_for_it_before_pairing_starts()
  -> Result<(), Failure> {
    let Ok(plain) = device(0xC3, "Old Thing", STRANGER);
    let old = Device {
      pairs_with: PairingMethod::Pin,
      ..plain
    };
    let Ok(nowhere) = nowhere();
    let Ok(rows) = meeting_rows(&old, nowhere);
    let pairing = pressed(&rows, PAIR, Typing("1234"))?;

    let Ok(pin) = PinCode::read("1234");
    let Ok(introducing) = line(&command::Action::Introduce {
      address: old.address,
      pin,
    });

    assert_eq!(
      read_back(&pairing.asked),
      Ok(vec![PAIRING_PROMPT.to_string()])
    );
    assert_eq!(pairing.answered.into_inner(), Ok(()));
    assert_eq!(
      read_back(&pairing.ran),
      Ok(vec![introducing]),
      "the PIN rides on the pairing it was asked for"
    );

    Ok(())
  }

  #[test]
  fn an_empty_or_oversized_pin_is_rejected_by_the_prompt() -> Result<(), Failure> {
    let Ok(plain) = device(0xC3, "Old Thing", STRANGER);
    let old = Device {
      pairs_with: PairingMethod::Pin,
      ..plain
    };
    let Ok(nowhere) = nowhere();
    let Ok(rows) = meeting_rows(&old, nowhere);

    for typed in ["", "0123456789abcdefg", "ééééééééé"] {
      let pairing = pressed(&rows, PAIR, Typing(typed))?;

      assert_eq!(
        pairing.answered.into_inner(),
        Err(AnswerError(
          "Enter a Bluetooth PIN of 1 to 16 bytes".to_string()
        ))
      );
      assert_eq!(read_back(&pairing.ran), Ok(Vec::new()));
    }

    Ok(())
  }

  #[test]
  fn a_pairing_says_its_code_while_it_runs_and_the_rest_only_when_they_end() -> Result<(), Failure>
  {
    let Ok(keyboard) = device(0xC3, "Blue Keys", STRANGER);
    let Ok(speaker) = device(1, "Speaker", FRIEND);
    let Ok(nowhere) = nowhere();
    let Ok(stranger_page) = meeting_rows(&keyboard, nowhere);
    let Ok(list) = bluetooth_of(Power::On, vec![speaker]);

    let pairing = pressed(&stranger_page, PAIR, Typing(""))?;
    let joining = pressed(&list, "Speaker", Typing(""))?;

    assert_eq!(
      read_back(&pairing.speaking),
      Ok(vec![Speaks::OutLoud]),
      "a keyboard's code is said while the pairing waits on it"
    );
    assert_eq!(read_back(&joining.speaking), Ok(vec![Speaks::AtTheEnd]));

    Ok(())
  }

  fn while_running(
    rows: Vec<Row>,
    command: &console_program_contract::Command,
    row: &console_program_contract::Command,
  ) -> Result<Vec<Row>, Never> {
    let Ok(started) = Started::of(command.clone(), row.clone());
    let running = Running {
      started: vec![started],
    };

    tasks::shown(rows, &running)
  }

  #[test]
  fn a_pairing_that_is_running_says_so_and_a_second_press_starts_nothing() -> Result<(), Failure>
  {
    let Ok(keyboard) = device(0xC3, "Blue Keys", STRANGER);
    let Ok(nowhere) = nowhere();
    let Ok(rows) = meeting_rows(&keyboard, nowhere);
    let Ok(introducing) = line(&command::Action::Introduce {
      address: keyboard.address,
      pin: None,
    });

    let Ok(drawn) = while_running(rows, &introducing, &introducing);
    let pairing = row(&drawn, PAIRING.0)?;

    assert_eq!(pairing.aside, YET);
    assert!(
      pairing.does.is_none(),
      "a second press of a pairing that is running starts nothing"
    );
    assert!(
      drawn.iter().all(|offered| offered.says != PAIR),
      "nothing on the page offers to pair again"
    );

    Ok(())
  }

  #[test]
  fn a_pairing_a_pin_was_typed_for_is_the_pairing_its_row_is_waiting_on() -> Result<(), Failure> {
    let Ok(plain) = device(0xC3, "Old Thing", STRANGER);
    let old = Device {
      pairs_with: PairingMethod::Pin,
      ..plain
    };
    let Ok(nowhere) = nowhere();
    let Ok(rows) = meeting_rows(&old, nowhere);
    let Ok(pin) = PinCode::read("1234");
    let Ok(asked_for) = line(&command::Action::Introduce {
      address: old.address,
      pin: None,
    });
    let Ok(typed) = line(&command::Action::Introduce {
      address: old.address,
      pin,
    });

    let Ok(drawn) = while_running(rows, &typed, &asked_for);
    let pairing = row(&drawn, PAIRING.0)?;

    assert!(pairing.does.is_none());

    Ok(())
  }

  #[test]
  fn a_device_on_the_list_that_is_connecting_says_which_one_and_offers_only_to_stop()
  -> Result<(), Failure> {
    let Ok(speaker) = device(1, "Speaker", FRIEND);
    let Ok(rows) = bluetooth_of(Power::On, vec![speaker.clone()]);
    let Ok(joining) = line(&command::Action::Once(Once::Connect(speaker.address)));

    let Ok(drawn) = while_running(rows, &joining, &joining);
    let connecting = row(&drawn, "Connecting to Speaker")?;
    let stopping = Pressed {
      typed: "",
      asked: std::cell::Cell::new(Vec::new()),
      answered: std::cell::Cell::new(Ok(())),
      ran: std::cell::Cell::new(Vec::new()),
      speaking: std::cell::Cell::new(Vec::new()),
    };

    match &connecting.more {
      Some(more) => {
        let _stays = more(&stopping);
      }
      None => {
        return Err(Failure::from(
          "a connection in progress offers nothing to do with it".to_string(),
        ));
      }
    }

    assert!(connecting.does.is_none());
    assert_eq!(
      read_back(&stopping.asked),
      Ok(vec![format!(
        "{} Connecting to Speaker?",
        console_panel_user_interface::tasks::STOP
      )]),
      "what a connection in progress offers is to stop it, and never its page"
    );

    Ok(())
  }

  #[test]
  fn the_radio_says_which_way_it_is_turning() -> Result<(), Failure> {
    let Ok(dark) = bluetooth_of(Power::Off, Vec::new());
    let Ok(lit) = bluetooth_of(Power::On, Vec::new());
    let Ok(on) = line(&command::Action::Once(Once::Power(Power::On)));
    let Ok(off) = line(&command::Action::Once(Once::Power(Power::Off)));

    let Ok(turning_on) = while_running(dark, &on, &on);
    let Ok(turning_off) = while_running(lit, &off, &off);

    let turning_on_row = row(&turning_on, TURNING_ON.0)?;
    let turning_off_row = row(&turning_off, TURNING_OFF.0)?;

    assert!(turning_on_row.does.is_none());
    assert!(turning_off_row.does.is_none());

    Ok(())
  }
}
