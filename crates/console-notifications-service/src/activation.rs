//! Resolve a notification's source against the windows open when it is clicked.

use console_bus_freedesktop::connection::{BUS, BUS_PATH, Bus, ConnectionError, Connector};
use console_bus_freedesktop::messages::{Kind, Message, Value, Whom};
use console_compositor::socket::Connection;
use console_compositor::{Clients, DispatchResult, HyprctlError, Window};
use console_core_iteration::reject::*;
use console_core_never::Never;

use console_notifications_client::saying::Effect;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
  pub(super) action: Option<console_notifications_client::activation::Action>,
  sender: Option<String>,
  desktop_id: String,
  application: String,
  pub(super) reveal: Reveal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Reveal {
  #[default]
  HandledByApplication,
  OnDefaultAction,
}

pub(super) struct DesktopId<'a>(pub &'a str);

impl Origin {
  pub(super) fn from_notification(
    application: &str,
    DesktopId(desktop_entry): DesktopId<'_>,
  ) -> Result<Self, Never> {
    let id = desktop_entry.trim();
    let desktop_id = match id.strip_suffix(".desktop") {
      Some(stem) => stem,
      None => id,
    };

    Ok(Self {
      action: None,
      sender: None,
      desktop_id: desktop_id.to_owned(),
      application: application.trim().to_owned(),
      reveal: Reveal::HandledByApplication,
    })
  }

  pub(super) fn record_sender(&mut self, sender: Option<&str>) -> Result<(), Never> {
    self.sender = sender
      .reject(|name| !name.starts_with(':'))
      .map(str::to_owned);

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn open<SessionBus: Connector, Compositor: Connection>(
    &self,
  ) -> impl Effect<Opened, HyprctlError, (SessionBus, Compositor)> {
    move |(bus, compositor): &mut (SessionBus, Compositor)| self.reveal(bus, compositor)
  }

  fn reveal<SessionBus: Connector, Compositor: Connection>(
    &self,
    bus: &mut SessionBus,
    compositor: &mut Compositor,
  ) -> Result<Opened, HyprctlError> {
    match &self.action {
      Some(action) => {
        let Ok(request) = action.invocation();
        let reply = Bus::session().run(bus).and_then(|mut connection| {
          Bus::call_within(&request, console_core_time::Duration::from_secs(5)).run(&mut connection)
        });
        return Ok(match reply {
          Ok(answer) if answer.kind == Kind::Answer => Opened::Activated,
          Ok(_) | Err(_) => Opened::Rejected,
        });
      }
      None => {}
    }
    let Ok(pid) = self.lookup_sender(bus);
    let windows = console_compositor::ask(Clients).run(compositor)?;
    let Ok(matched) = self.window(&windows, pid);

    self.opened(matched, compositor)
  }

  fn lookup_sender<SessionBus: Connector>(
    &self,
    bus: &mut SessionBus,
  ) -> Result<Option<u32>, Never> {
    match self.sender.as_deref() {
      Some(sender) => self.sender_process(sender, bus),
      None => Ok(None),
    }
  }

  fn sender_process<SessionBus: Connector>(
    &self,
    sender: &str,
    bus: &mut SessionBus,
  ) -> Result<Option<u32>, Never> {
    match sender_pid(sender, bus) {
      Ok(pid) => Ok(pid),
      Err(fault) => {
        console_core_logging::debug!("Looking up the notification sender: {fault}");

        Ok(None)
      }
    }
  }

  fn opened<Compositor: Connection>(
    &self,
    matched: Option<&Window>,
    compositor: &mut Compositor,
  ) -> Result<Opened, HyprctlError> {
    match matched {
      Some(window) => {
        let Ok(result) = console_compositor::reveal_window(&window.address).run(compositor);

        Ok(Opened::Dispatched(result))
      }
      None => Ok(Opened::NoWindow),
    }
  }

  fn window<'a>(
    &self,
    windows: &'a [Window],
    pid: Option<u32>,
  ) -> Result<Option<&'a Window>, Never> {
    let mut best: Option<(Match, &'a Window)> = None;

    for window in windows {
      let Ok(candidate) = self.candidate(window, pid);

      best = match (best, candidate) {
        (None, next) => next,
        (Some(held), None) => Some(held),
        (Some(held), Some(next)) => {
          let Ok(kept) = preferred(held, next);

          Some(kept)
        }
      };
    }

    Ok(best.map(|(_, window)| window))
  }

  fn candidate<'a>(
    &self,
    window: &'a Window,
    pid: Option<u32>,
  ) -> Result<Option<(Match, &'a Window)>, Never> {
    let Ok(address) = address_written(window);
    let Ok(workspace) = workspace_written(window);

    match (address, workspace) {
      (Written::Yes, Written::Yes) => self.ranked(window, pid),
      (Written::No, _) | (Written::Yes, Written::No) => Ok(None),
    }
  }

  fn ranked<'a>(
    &self,
    window: &'a Window,
    pid: Option<u32>,
  ) -> Result<Option<(Match, &'a Window)>, Never> {
    let Ok(sender) = sender_hit(pid, window.pid);
    let Ok(desktop) = class_hit(window, &self.desktop_id);
    let Ok(application) = class_hit(window, &self.application);

    match (sender, desktop, application) {
      (Hit::Yes, _, _) => Ok(Some((Match::Sender, window))),
      (Hit::No, Hit::Yes, _) => Ok(Some((Match::DesktopEntry, window))),
      (Hit::No, Hit::No, Hit::Yes) => Ok(Some((Match::Application, window))),
      (Hit::No, Hit::No, Hit::No) => Ok(None),
    }
  }
}

fn preferred<'a>(
  held: (Match, &'a Window),
  next: (Match, &'a Window),
) -> Result<(Match, &'a Window), Never> {
  match (held.0, next.0) {
    (Match::Sender, _) => Ok(held),
    (Match::DesktopEntry, Match::Sender) => Ok(next),
    (Match::DesktopEntry, Match::DesktopEntry | Match::Application) => Ok(held),
    (Match::Application, Match::Application) => Ok(held),
    (Match::Application, Match::Sender | Match::DesktopEntry) => Ok(next),
  }
}

fn address_written(window: &Window) -> Result<Written, Never> {
  Ok(Written::from(window.address.is_empty()))
}

fn workspace_written(window: &Window) -> Result<Written, Never> {
  Ok(Written::from(window.workspace_named.is_empty()))
}

fn sender_hit(pid: Option<u32>, window_pid: i64) -> Result<Hit, Never> {
  Ok(Hit::from(pid.map(i64::from) == Some(window_pid)))
}

fn class_hit(window: &Window, wanted: &str) -> Result<Hit, Never> {
  let class = window.first_class.as_str();
  let Ok(written) = class_written(class);

  match written {
    Written::No => Ok(Hit::No),
    Written::Yes => Ok(Hit::from(class.eq_ignore_ascii_case(wanted))),
  }
}

fn class_written(class: &str) -> Result<Written, Never> {
  Ok(Written::from(class.is_empty()))
}

enum Written {
  Yes,
  No,
}

impl From<bool> for Written {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::No,
      false => Self::Yes,
    }
  }
}

enum Hit {
  Yes,
  No,
}

impl From<bool> for Hit {
  fn from(hit: bool) -> Self {
    match hit {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
  Sender,
  DesktopEntry,
  Application,
}

pub enum Opened {
  Activated,
  Rejected,
  Dispatched(DispatchResult),
  NoWindow,
}

fn sender_pid(
  sender: &str,
  connector: &mut impl Connector,
) -> Result<Option<u32>, ConnectionError> {
  let Ok(call) = Message::call(&Whom {
    to: BUS,
    at: BUS_PATH,
    on: BUS,
    calling: "GetConnectionUnixProcessID",
  });
  let Ok(name) = Value::word(sender);
  let Ok(query) = call.carrying("s", vec![name]);
  let mut bus = Bus::session().run(connector)?;
  let reply = Bus::call(&query).run(&mut bus)?;

  Ok(match (reply.kind, reply.values.as_slice()) {
    (Kind::Answer, [Value::Unsigned32(pid @ 1..)]) => Some(*pid),
    _ => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_bus_sender_takes_precedence_over_the_desktop_entry_and_application_name()
  -> Result<(), HyprctlError> {
    let windows = console_compositor::read(
      Clients,
      r#"[
      {"address":"0x1","initialClass":"Chat","pid":7,"workspace":{"id":2,"name":"2"}},
      {"address":"0x2","initialClass":"org.example.Chat","pid":8,"workspace":{"id":-99,"name":"special:Chat"}},
      {"address":"0x3","initialClass":"Other","pid":9,"workspace":{"id":3,"name":"3"}}
    ]"#,
    )?;
    let Ok(origin) = Origin::from_notification("Chat", DesktopId("org.example.chat.desktop"));
    let Ok(sender) = origin.window(&windows, Some(9));
    let Ok(desktop_entry) = origin.window(&windows, Some(10));
    let Ok(application_only) = Origin::from_notification("Chat", DesktopId(""));
    let Ok(application) = application_only.window(&windows, None);
    let Ok(unknown) = Origin::default().window(&windows, None);

    assert_eq!(sender.map(|window| window.address.as_str()), Some("0x3"));
    assert_eq!(
      desktop_entry.map(|window| window.workspace_named.as_str()),
      Some("special:Chat")
    );
    assert_eq!(
      application.map(|window| window.address.as_str()),
      Some("0x1")
    );
    assert_eq!(unknown, None);

    Ok(())
  }
}
