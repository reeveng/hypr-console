use console_core_time::Duration;
use std::sync::mpsc::{self, Receiver, SyncSender};

use console_compositor::{ActiveWindow, DispatchResult, Layers};
use console_core_arguments::{Command, Operands};
use console_core_controls::switch::Switch;
use console_device_internal_programs::{
  CLIPBOARD_COPY_PNG, CLIPBOARD_COPY_TEXT, CLIPBOARD_READ_TEXT, CLIPBOARD_WATCH,
};
use console_core_never::Never;
use console_panel_user_interface::card::{Card, Door};
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, Page, Row, Rows, Subject,
};
use console_operating_system_waiting::{Outcome, Ready, Schedule, until};

use console_clipboard_client::{Capture, Preview, Reply, Request};
pub use console_clipboard_client::{ClipboardServices, Effect, LocalClipboard};

pub const WHO: &str = "console-clipboard";
pub const COMMAND: Command = Command {
  name: env!("CARGO_PKG_NAME"),
  about: "choose an item from the system clipboard history",
  flags: &[
    CLIPBOARD_WATCH,
    CLIPBOARD_READ_TEXT,
    CLIPBOARD_COPY_TEXT,
    CLIPBOARD_COPY_PNG,
  ],
  operands: Operands::None,
};

#[must_use = "this effect does nothing until it is run"]
pub fn copy_text<Dependency: ClipboardServices>(
  input: impl std::io::Read,
) -> impl Effect<(), std::io::Error, Dependency> {
  move |services: &mut Dependency| {
    let text = console_core_bounded_reads::run(
      input,
      console_core_bounded_reads::text(console_clipboard_client::MAX_TEXT_BYTES),
    )?;
    let answer = console_clipboard_client::ask(Request::CopyText(text)).run(services)?;

    copied(answer)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn copy_png<Dependency: ClipboardServices>(
  input: impl std::io::Read,
) -> impl Effect<(), std::io::Error, Dependency> {
  move |services: &mut Dependency| {
    let reply = console_clipboard_client::copy_png(input).run(services)?;

    copied(reply)
  }
}

fn copied(reply: Reply) -> std::io::Result<()> {
  match reply {
    Reply::Finished => Ok(()),
    Reply::List { .. } | Reply::Text(_) | Reply::Unavailable => Err(std::io::Error::other(
      "clipboard service refused the selection",
    )),
  }
}

fn panel_reply(request: Request) -> Result<Option<Reply>, Never> {
  Ok(
    match LocalClipboard::run(console_clipboard_client::ask(request)) {
      Ok(reply) => Some(reply),
      Err(fault) => {
        console_core_logging::debug!("clipboard panel request failed: {:?}", fault.kind());
        None
      }
    },
  )
}

fn privacy(capture: Capture) -> Result<Row, Never> {
  let (value, next) = match capture {
    Capture::Paused => (Switch::On, Capture::Recording),
    Capture::Recording => (Switch::Off, Capture::Paused),
  };
  let Ok(change) = Handler::and_stay(move |showing| {
    let Ok(reply) = panel_reply(Request::Pause(next));

    match reply {
      Some(Reply::Finished) => showing.replace(0),
      Some(Reply::List { .. } | Reply::Text(_) | Reply::Unavailable) | None => {
        let Ok(()) = console_notifications_client::LocalNotifications::run(
          console_notifications_client::notify(
            console_notifications_client::Application("Clipboard"),
            "Couldn’t change clipboard privacy",
            None,
          ),
        );
      }
    }
  });
  let Ok(row) = Row::new("Pause history", Aside(""), change);

  row.switched(value)
}

enum ClearHistory {
  Available,
  Unavailable,
}

fn rows(paste: &SyncSender<String>) -> Result<Vec<Row>, Never> {
  let Ok(reply) = panel_reply(Request::List);
  let (capture, entries) = match reply {
    Some(Reply::List { paused, entries }) => (paused, entries),
    Some(Reply::Finished | Reply::Text(_) | Reply::Unavailable) | None => {
      let Ok(unavailable) = Row::placeholder("Clipboard history is unavailable");
      return Ok(vec![unavailable]);
    }
  };

  let Ok(privacy_row) = privacy(capture);
  let mut rows = vec![privacy_row];
  let Ok(clear_history) = rows_clear_history(capture, &entries, &mut rows);

  for entry in entries {
    let Ok(row) = restore_row(entry, paste.clone());
    rows.push(row);
  }

  match clear_history {
    ClearHistory::Available => {
      let Ok(clear) = clear_row();
      let Ok(spaced) = clear.with_space_above();
      rows.push(spaced);
    }
    ClearHistory::Unavailable => {}
  }

  Ok(rows)
}

fn rows_clear_history(
  capture: Capture,
  entries: &Vec<Preview>,
  rows: &mut Vec<Row>,
) -> Result<ClearHistory, Never> {
  Ok(match (entries.as_slice(), capture) {
    ([], Capture::Paused) => {
      let Ok(hidden) = Row::placeholder("History is hidden while paused");
      rows.push(hidden);
      ClearHistory::Available
    }
    ([], Capture::Recording) => {
      let Ok(empty) = Row::placeholder("Nothing copied yet");
      rows.push(empty);
      ClearHistory::Unavailable
    }
    ([_, ..], Capture::Paused | Capture::Recording) => {
      let Ok(heading) = Row::naming("Recent copies", Aside(""));
      rows.push(heading);
      ClearHistory::Available
    }
  })
}

#[must_use]
fn paste_target<Connection: console_compositor::socket::Connection>()
-> impl Effect<Option<String>, Never, Connection> {
  |connection: &mut Connection| match console_compositor::ask(ActiveWindow).run(connection) {
    Ok(window) => Ok(window.map(|active| active.address)),
    Err(fault) => {
      console_core_logging::debug!("clipboard paste target unavailable: {fault}");
      Ok(None)
    }
  }
}

fn restore_row(entry: Preview, paste: SyncSender<String>) -> Result<Row, Never> {
  let Ok(restore) = Handler::call(move |showing| {
    let Ok(target) = console_compositor::LocalCompositor::run(paste_target());
    let Ok(reply) = panel_reply(Request::Restore(entry.id));

    match reply {
      Some(Reply::Finished) => {
        match target {
          Some(address) => {
            let _queued = paste.try_send(address);
          }
          None => {}
        }

        ActionOutcome::Close
      }
      Some(Reply::List { .. } | Reply::Text(_) | Reply::Unavailable) | None => {
        let Ok(()) = console_notifications_client::LocalNotifications::run(
          console_notifications_client::notify(
            console_notifications_client::Application("Clipboard"),
            "That clipboard item is no longer available",
            None,
          ),
        );
        showing.replace(0);
        ActionOutcome::Stay
      }
    }
  });
  let Ok(label) = entry.label.text();

  Row::new(label, Aside(""), restore)
}

fn clear_row() -> Result<Row, Never> {
  let Ok(clear) = Handler::and_stay(|showing| {
    showing.sure(
      "Clear clipboard history?",
      Subject(""),
      &["Clear"],
      Box::new(|confirming, _answer| {
        let Ok(reply) = panel_reply(Request::Clear);

        match reply {
          Some(Reply::Finished) => confirming.replace(0),
          Some(Reply::List { .. } | Reply::Text(_) | Reply::Unavailable) | None => {
            let Ok(()) = console_notifications_client::LocalNotifications::run(
              console_notifications_client::notify(
                console_notifications_client::Application("Clipboard"),
                "Couldn’t clear clipboard history",
                None,
              ),
            );
          }
        }
      }),
    );
  });

  Row::new("Clear history…", Aside(""), clear)
}

pub fn door(_asked: &[String]) -> Result<Door, Never> {
  Door::closing(WHO)
}

pub fn card(_asked: &[String]) -> Result<Card, Never> {
  let (paste, after_close) = mpsc::sync_channel(1);
  let Ok(card) = Card::new(move || {
    let Ok(computed) = Rows::computed(move || {
      let Ok(rows) = rows(&paste);
      rows
    });
    let Ok(page) = Page::new("Clipboard History", computed);
    vec![page]
  });

  card.shutting(Box::new(move || paste_after_close(&after_close)))
}

fn paste_after_close(queued: &Receiver<String>) -> Result<(), Never> {
  let address = match queued.try_recv() {
    Ok(address) => address,
    Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => return Ok(()),
  };
  let Ok(closed) = paste_after_close_closed();

  match closed {
    Outcome::Happened => {}
    Outcome::RanOut => return Ok(()),
  }

  let Ok(pasted) =
    console_compositor::LocalCompositor::run(console_compositor::paste_into(&address));

  paste_after_close_with_pasted(pasted)
}

fn paste_after_close_closed() -> Result<Outcome, Never> {
  let Ok(patience) =
    Schedule::asking_every(Duration::from_millis(300), Duration::from_millis(10));
  console_operating_system_waiting::clock::LiveClock::run(until(patience, || {
    let layers = match console_compositor::LocalCompositor::run(console_compositor::ask(Layers)) {
      Ok(layers) => layers,
      Err(_the_compositor_is_unavailable) => return Ok(Ready::NotYet),
    };

    let clipboard = layers.iter().find(|layer| layer.namespace == WHO);

    Ok(match clipboard {
      Some(_surface) => Ready::NotYet,
      None => Ready::Yes,
    })
  }))
}

fn paste_after_close_with_pasted(pasted: DispatchResult) -> Result<(), Never> {
  match pasted {
    DispatchResult::Success => {}
    DispatchResult::Failure(fault) => {
      console_core_logging::debug!("clipboard paste failed: {fault}")
    }
  }

  Ok(())
}
