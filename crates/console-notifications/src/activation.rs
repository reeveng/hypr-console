//! Resolve a notification's source against the windows open when it is clicked.

use console_bus::connection::{BUS, BUS_PATH, Bus, ConnectionError, Connector};
use console_bus::messages::{Kind, Message, Value, Whom};
use console_compositor::socket::Connection;
use console_compositor::{Clients, DispatchResult, HyprctlError, Window};
use console_core_never::Never;

use crate::saying::Effect;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
  sender: Option<String>,
  desktop_id: String,
  application: String,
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
      sender: None,
      desktop_id: desktop_id.to_owned(),
      application: application.trim().to_owned(),
    })
  }

  pub(super) fn record_sender(&mut self, sender: Option<&str>) -> Result<(), Never> {
    self.sender = sender
      .filter(|name| name.starts_with(':'))
      .map(str::to_owned);

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn open<SessionBus: Connector, Compositor: Connection>(
    &self,
  ) -> impl Effect<Opened, HyprctlError, (SessionBus, Compositor)> {
    move |(bus, compositor): &mut (SessionBus, Compositor)| {
      let pid = match self.sender.as_deref() {
        Some(sender) => match sender_pid(sender, bus) {
          Ok(pid) => pid,
          Err(fault) => {
            console_core_logging::debug!("Looking up the notification sender: {fault}");
            None
          }
        },
        None => None,
      };
      let windows = console_compositor::ask(Clients).run(compositor)?;
      let Ok(matched) = self.window(&windows, pid);

      match matched {
        Some(window) => {
          let Ok(result) = console_compositor::reveal_window(&window.address).run(compositor);
          Ok(Opened::Dispatched(result))
        }
        None => Ok(Opened::NoWindow),
      }
    }
  }

  fn window<'a>(
    &self,
    windows: &'a [Window],
    pid: Option<u32>,
  ) -> Result<Option<&'a Window>, Never> {
    let window = windows
      .iter()
      .filter(|window| !window.address.is_empty() && !window.workspace_named.is_empty())
      .filter_map(|window| {
        let class = window.first_class.as_str();
        let rank = match (
          (pid.map(i64::from) == Some(window.pid)).then_some(()),
          (!class.is_empty() && class.eq_ignore_ascii_case(&self.desktop_id)).then_some(()),
          (!class.is_empty() && class.eq_ignore_ascii_case(&self.application)).then_some(()),
        ) {
          (Some(()), _, _) => Match::Sender,
          (None, Some(()), _) => Match::DesktopEntry,
          (None, None, Some(())) => Match::Application,
          (None, None, None) => return None,
        };

        Some((rank, window))
      })
      .min_by_key(|(rank, _)| *rank)
      .map(|(_, window)| window);

    Ok(window)
  }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
  Sender,
  DesktopEntry,
  Application,
}

pub enum Opened {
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
