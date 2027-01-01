//! Open a file or URL and read or change the desktop's file associations.

use console_core_time::Duration;
use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::Command;
use console_operating_system_waiting::clock::Instant;

use console_bus_freedesktop::connection::{Bus, Connector};
pub use console_bus_freedesktop::connection::{Effect, LocalBus};
use console_bus_freedesktop::messages::{Kind, Message, Value, Whom};
use console_core_content_types::MimeType;
use console_device_external_programs::ExternalCommand as _;
pub use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{Program, Programs, Unprinted, capture_output};
use console_core_never::Never;
use console_core_time::MonotonicClock;

pub fn command(target: &OsStr) -> Result<Command, Never> {
  let Ok(mut opening) = Program::XdgOpen.command();

  opening.arg(target);

  Ok(opening)
}

pub fn arguments(target: &str) -> Result<Vec<String>, Never> {
  Program::XdgOpen.arguments(&[target])
}

fn show_item_call(path: &Path) -> ::core::result::Result<Message, ::console_core_never::Never> {
  const FILE_MANAGER: &str = "org.freedesktop.FileManager1";
  let Ok(uri) = console_operating_system_file_uniform_resource_locators::url(path);
  let Ok(call) = Message::call(&Whom {
    to: FILE_MANAGER,
    at: "/org/freedesktop/FileManager1",
    on: FILE_MANAGER,
    calling: "ShowItems",
  });
  let Ok(call_2) = call.carrying(
    "ass",
    vec![
      Value::List(vec![Value::Word(uri)]),
      Value::Word(String::new()),
    ],
  );
  ::core::result::Result::Ok(call_2)
}

#[must_use = "this effect does nothing until it is run"]
pub fn show_item<Dependency: Connector>(
  path: &Path,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> impl Effect<(), io::Error, Dependency> {
  move |connector: &mut Dependency| show_item_with(path, clock, connector)
}

fn show_item_with(
  path: &Path,
  clock: &impl MonotonicClock<Instant = Instant>,
  connector: &mut impl Connector,
) -> io::Result<()> {
  let ::core::result::Result::Ok(call) = show_item_call(path);
  let mut bus = Bus::session().run(connector).map_err(io::Error::other)?;
  let Ok(now) = clock.now();
  let deadline = now
    .checked_add(Duration::from_secs(3))
    .ok_or_else(|| io::Error::other("invalid file manager deadline"))?;
  let reply = Bus::call_before(&call, deadline)
    .run(&mut bus)
    .map_err(io::Error::other)?;

  file_manager_reply(reply)
}

fn file_manager_reply(reply: Message) -> io::Result<()> {
  match reply.kind {
    Kind::Answer => Ok(()),
    Kind::Call | Kind::ErrorReply | Kind::Signal => Err(io::Error::other(match reply.fault {
      Some(present) => present,
      None => "invalid file manager reply".to_owned(),
    })),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn default_for<Dependency: Programs>(
  mime: &MimeType,
) -> impl Effect<String, Unprinted, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(arguments) = Program::XdgMime.arguments(&["query", "default", mime.as_ref()]);

    capture_output(&arguments)
      .run(programs)
      .map(|said| said.trim().to_owned())
  }
}

pub struct Association<'a> {
  pub mime: &'a MimeType,
  pub desktop: &'a str,
}

#[must_use = "this effect does nothing until it is run"]
pub fn set_default<Dependency: Programs>(
  Association { mime, desktop }: Association<'_>,
) -> impl Effect<(), Unprinted, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(arguments) = Program::XdgMime.arguments(&["default", desktop, mime.as_ref()]);

    capture_output(&arguments).run(programs).map(|_| ())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reveal_sends_one_file_uri_to_the_desktop_file_manager() {
    let ::core::result::Result::Ok(request) =
      show_item_call(Path::new("/Downloads/first copy#1.pdf"));
    assert_eq!(
      request.destination.as_deref(),
      Some("org.freedesktop.FileManager1")
    );
    assert_eq!(request.member.as_deref(), Some("ShowItems"));
    assert_eq!(request.shape, "ass");
    assert_eq!(
      request.values,
      [
        Value::List(vec![Value::Word(
          "file:///Downloads/first%20copy%231.pdf".to_owned()
        )]),
        Value::Word(String::new()),
      ]
    );
  }
}
