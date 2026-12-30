//! Decode a DevTools envelope before deciding which tab owns it.

use std::io;

use console_browser_downloads::{Id, InvalidId, Name};
use console_browser_renderer::{invalid, tracking::TITLE_BINDING};
use console_core_never::Never;
use serde_json::{Map, Value};

use super::{
  DownloadEnd, Message, PendingDownload, Reply, ReplyBody, ScreencastFrame, TargetInfo, recovery,
};

type Fields = Map<String, Value>;

pub(super) enum DevtoolsEvent {
  Page(PageEvent),
  Target(TargetEvent),
  Download(DownloadEvent),
}

pub(super) enum PageEvent {
  Screencast(ScreencastFrame),
  LoadEventFired,
  TitleChanged(String),
  FileChooser(u64),
}

pub(super) enum TargetEvent {
  Crashed(String),
  Changed(TargetInfo),
  Created(TargetInfo),
  Closed(String),
}

pub(super) enum DownloadEvent {
  Started(Id, PendingDownload),
  Progress(Id),
  Ended(Id, DownloadEnd),
}

pub(super) fn decode_message(mut envelope: Fields) -> io::Result<Message> {
  let Ok(session) = take_string(&mut envelope, "sessionId");

  match envelope.get("id").and_then(Value::as_u64) {
    Some(id) => Ok(Message::Reply(Reply {
      id,
      session,
      body: match (envelope.remove("result"), envelope.remove("error")) {
        (Some(value), None) => ReplyBody::Result(value),
        (_, Some(error)) => ReplyBody::Error(error),
        (None, None) => ReplyBody::Missing,
      },
    })),
    None => {
      let Ok(method) = take_string(&mut envelope, "method");
      let Ok(params) = take_object(&mut envelope, "params");
      let event = decode_event(method.as_deref(), params)?;
      Ok(event.map_or(Message::Ignored, |notification| {
        Message::Event(session, notification)
      }))
    }
  }
}

fn decode_event(
  method: Option<&str>,
  params: Option<Fields>,
) -> io::Result<Option<DevtoolsEvent>> {
  let event = match (method, params) {
    (Some("Page.screencastFrame"), fields) => {
      return decode_frame(fields)
        .map(|frame| Some(DevtoolsEvent::Page(PageEvent::Screencast(frame))));
    }
    (Some("Page.loadEventFired"), _) => Some(PageEvent::LoadEventFired),
    (Some("Page.fileChooserOpened"), Some(fields)) => fields
      .get("backendNodeId")
      .and_then(Value::as_u64)
      .map(PageEvent::FileChooser),
    (Some("Runtime.bindingCalled"), Some(fields)) => {
      let Ok(title) = title_change(fields);
      title.map(PageEvent::TitleChanged)
    }
    (name, fields) => {
      let Ok(other) = browser_event(name, fields);
      return Ok(other);
    }
  };

  Ok(event.map(DevtoolsEvent::Page))
}

fn decode_frame(params: Option<Fields>) -> io::Result<ScreencastFrame> {
  let mut fields = params.ok_or_else(|| invalid("Chromium sent a frame without parameters"))?;
  let session = fields
    .get("sessionId")
    .and_then(Value::as_u64)
    .ok_or_else(|| invalid("Chromium sent a frame without a session"))?;
  let Ok(data) = take_string(&mut fields, "data");
  let image = data.ok_or_else(|| invalid("Chromium sent a frame without pixels"))?;
  Ok(ScreencastFrame { session, image })
}

fn title_change(mut fields: Fields) -> Result<Option<String>, Never> {
  match fields.get("name").and_then(Value::as_str) {
    Some(TITLE_BINDING) => take_string(&mut fields, "payload"),
    Some(_) | None => Ok(None),
  }
}

fn browser_event(
  method: Option<&str>,
  params: Option<Fields>,
) -> Result<Option<DevtoolsEvent>, Never> {
  let (name, fields) = match method.zip(params) {
    Some(pair) => pair,
    None => return Ok(None),
  };

  match name {
    "Page.downloadWillBegin"
    | "Browser.downloadWillBegin"
    | "Page.downloadProgress"
    | "Browser.downloadProgress" => {
      let Ok(event) = download_event(name, fields);
      Ok(event.map(DevtoolsEvent::Download))
    }
    _ => {
      let Ok(event) = target_event(name, fields);
      Ok(event.map(DevtoolsEvent::Target))
    }
  }
}

fn download_event(method: &str, fields: Fields) -> Result<Option<DownloadEvent>, Never> {
  let guid = fields.get("guid").and_then(Value::as_str);
  let id = match guid.map(Id::parse) {
    Some(Ok(id)) => id,
    Some(Err(InvalidId)) | None => return Ok(None),
  };

  match method {
    "Page.downloadWillBegin" | "Browser.downloadWillBegin" => {
      let Ok(download) = start_download(fields);
      Ok(download.map(|pending| DownloadEvent::Started(id, pending)))
    }
    _ => download_progress(id, fields.get("state").and_then(Value::as_str)),
  }
}

fn start_download(fields: Fields) -> Result<Option<PendingDownload>, Never> {
  let filename = match fields.get("suggestedFilename").and_then(Value::as_str) {
    Some(name) => name,
    None => return Ok(None),
  };
  let Ok(name) = Name::suggested(filename);
  let url = fields.get("url").and_then(Value::as_str);
  let site = url.and_then(|source| {
    let Ok(host) = console_browser_downloads::source_site(source);
    host.map(str::to_owned)
  });
  let address = url.and_then(|source| {
    let Ok(link) = recovery::address(source);
    link.map(str::to_owned)
  });

  Ok(Some(PendingDownload {
    transfer: None,
    address,
    name,
    site,
  }))
}

fn download_progress(id: Id, state: Option<&str>) -> Result<Option<DownloadEvent>, Never> {
  Ok(match state {
    Some("inProgress") => Some(DownloadEvent::Progress(id)),
    Some("completed") => Some(DownloadEvent::Ended(id, DownloadEnd::Completed)),
    Some("canceled") => Some(DownloadEvent::Ended(id, DownloadEnd::Canceled)),
    Some(_) | None => None,
  })
}

fn target_event(method: &str, mut fields: Fields) -> Result<Option<TargetEvent>, Never> {
  Ok(match method {
    "Target.targetCrashed" => {
      let Ok(id) = take_string(&mut fields, "targetId");
      id.map(TargetEvent::Crashed)
    }
    "Target.targetDestroyed" => {
      let Ok(id) = take_string(&mut fields, "targetId");
      id.map(TargetEvent::Closed)
    }
    "Target.targetCreated" => {
      let Ok(info) = target_info(fields);
      info.map(TargetEvent::Created)
    }
    "Target.targetInfoChanged" => {
      let Ok(info) = target_info(fields);
      info.map(TargetEvent::Changed)
    }
    _ => None,
  })
}

fn target_info(mut params: Fields) -> Result<Option<TargetInfo>, Never> {
  let Ok(target) = take_object(&mut params, "targetInfo");
  let mut fields = match target {
    Some(info) => info,
    None => return Ok(None),
  };
  let Ok(identifier) = take_string(&mut fields, "targetId");
  let id = match (fields.get("type").and_then(Value::as_str), identifier) {
    (Some("page"), Some(id)) => id,
    _ => return Ok(None),
  };
  let Ok(url) = take_string(&mut fields, "url");
  let Ok(title) = take_string(&mut fields, "title");
  let Ok(context) = take_string(&mut fields, "browserContextId");
  let Ok(opener) = take_string(&mut fields, "openerId");

  Ok(Some(TargetInfo {
    id,
    context,
    opener,
    url,
    title,
  }))
}

fn take_string(fields: &mut Fields, name: &str) -> Result<Option<String>, Never> {
  Ok(match fields.remove(name) {
    Some(Value::String(word)) => Some(word),
    Some(
      Value::Object(_) | Value::Array(_) | Value::Number(_) | Value::Bool(_) | Value::Null,
    )
    | None => None,
  })
}

fn take_object(fields: &mut Fields, name: &str) -> Result<Option<Fields>, Never> {
  Ok(match fields.remove(name) {
    Some(Value::Object(fields_2)) => Some(fields_2),
    Some(
      Value::String(_) | Value::Array(_) | Value::Number(_) | Value::Bool(_) | Value::Null,
    )
    | None => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_protocol_error_takes_precedence_over_a_result_and_missing_data_fails() {
    let both = Fields::from_iter([
      ("id".to_owned(), Value::from(9)),
      ("result".to_owned(), Value::Null),
      ("error".to_owned(), Value::from("refused")),
    ]);
    let missing = Fields::from_iter([("id".to_owned(), Value::from(10))]);

    assert!(matches!(
      decode_message(both),
      Ok(Message::Reply(Reply { id: 9, body: ReplyBody::Error(_), .. }))
    ));
    assert!(matches!(
      decode_message(missing),
      Ok(Message::Reply(Reply { id: 10, body: ReplyBody::Missing, .. }))
    ));
  }

  #[test]
  fn progress_keeps_its_page_session_and_browser_progress_has_none() -> io::Result<()> {
    let page = serde_json::from_slice(
      br#"{"sessionId":"tab","method":"Page.downloadProgress","params":{"guid":"12345678-9abc-4def-8901-23456789abcd","state":"inProgress"}}"#,
    )?;
    let scoped = decode_message(page)?;
    assert!(
      matches!(scoped, Message::Event(Some(session), DevtoolsEvent::Download(DownloadEvent::Progress(_))) if session == "tab")
    );

    let global = serde_json::from_slice(
      br#"{"method":"Browser.downloadProgress","params":{"guid":"12345678-9abc-4def-8901-23456789abcd","state":"completed"}}"#,
    )?;
    let finished = decode_message(global)?;
    assert!(matches!(
      finished,
      Message::Event(
        None,
        DevtoolsEvent::Download(DownloadEvent::Ended(_, DownloadEnd::Completed))
      )
    ));
    Ok(())
  }
}
