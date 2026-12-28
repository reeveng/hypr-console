//! The line protocol shared by the window and the three renderer workers.

use super::{
  DownloadState, Event, FindDirection, LoadEvent, MAX_READER_BYTES, MAX_TITLE_BYTES, PageCommand,
  PageInput, PageUpdate, Request, TabCommand, TextRequest,
};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use console_core_geometry::{Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::index;
use core::str::FromStr;

pub fn encoded_request(request: &Request) -> Result<String, Never> {
  match request {
    Request::Open(address) => address_line(address).map(|cleaned| format!("open {cleaned}")),
    Request::Resize(size) => Ok(format!("resize {} {}", size.width, size.height)),
    Request::Reload => Ok("reload".to_string()),
    Request::Input(input) => input.encode(),
    Request::Command(command) => command.encode(),
  }
}

impl PageInput {
  fn encode(&self) -> Result<String, Never> {
    match self {
      Self::Click(at) => Ok(format!("press {} {}", at.x, at.y)),
      Self::Scroll(by) => Ok(format!("scroll {} {}", by.x, by.y)),
      Self::Text(text) => address_line(text).map(|printable| format!("text {printable}")),
      Self::Paste(text) => bounded_text(text).map(|bounded| format!("paste {bounded}")),
      Self::Key(key) => address_line(key).map(|name| format!("key {name}")),
    }
  }
}

impl PageCommand {
  fn encode(&self) -> Result<String, Never> {
    match self {
      Self::Tab(command) => command.encode(),
      Self::Extract(request) => request.encode(),
      Self::Find { text, direction } => {
        let Ok(verb) = direction.verb();
        address_line(text).map(|term| format!("{verb} {term}"))
      }
      Self::Zoom(percent) => Ok(format!("zoom {percent}")),
      Self::Upload { chooser, location } => {
        address_line(location).map(|path| format!("upload {chooser} {path}"))
      }
    }
  }
}

impl FindDirection {
  fn verb(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Next => "find",
      Self::Previous => "find-back",
    })
  }
}

impl TextRequest {
  fn encode(self) -> Result<String, Never> {
    Ok(match self {
      Self::Article(id) => format!("read {id}"),
      Self::Selection(id) => format!("copy-selection {id}"),
    })
  }
}

impl TabCommand {
  fn encode(self) -> Result<String, Never> {
    Ok(match self {
      Self::Back => "back".to_string(),
      Self::Forward => "forward".to_string(),
      Self::Stop => "stop".to_string(),
      Self::ClosePopup => "close-popup".to_string(),
      Self::Visible(visible) => format!("visible {visible}"),
    })
  }
}

struct Line<'a> {
  verb: &'a str,
  payload: &'a str,
}

impl<'a> Line<'a> {
  fn read(line: &'a str) -> Result<Self, Never> {
    let (verb, payload) = match line.split_once(' ') {
      Some(parts) => parts,
      None => (line, ""),
    };

    Ok(Self { verb, payload })
  }

  fn value<T: FromStr, Message>(
    &self,
    make: impl FnOnce(T) -> Message,
  ) -> Result<Option<Message>, Never> {
    parsed(self.payload).map(|value| value.map(make))
  }

  fn input(&self) -> Result<Option<PageInput>, Never> {
    Ok(match self.verb {
      "press" => {
        let Ok(at) = point_of(self.payload);
        at.map(PageInput::Click)
      }
      "scroll" => {
        let Ok(by) = point_of(self.payload);
        by.map(PageInput::Scroll)
      }
      "text" | "key" => return self.printable(),
      "paste" => {
        let Ok(text) = bounded_text(self.payload);
        Some(PageInput::Paste(text))
      }
      _ => None,
    })
  }

  fn printable(&self) -> Result<Option<PageInput>, Never> {
    Ok(match (self.verb, self.payload) {
      (_, "") => None,
      ("text", text) => Some(PageInput::Text(text.to_string())),
      ("key", key) => Some(PageInput::Key(key.to_string())),
      _ => None,
    })
  }

  fn command(&self) -> Result<Option<Request>, Never> {
    match self.verb {
      "find" | "find-back" => self.find(),
      "read" => self.value(|id| Request::from(TextRequest::Article(id))),
      "copy-selection" => self.value(|id| Request::from(TextRequest::Selection(id))),
      "upload" => self.upload(),
      _ => self.tab(),
    }
  }

  fn find(&self) -> Result<Option<Request>, Never> {
    let direction = match self.verb {
      "find" => FindDirection::Next,
      _ => FindDirection::Previous,
    };

    Ok((!self.payload.is_empty()).then(|| {
      Request::Command(PageCommand::Find {
        text: self.payload.to_string(),
        direction,
      })
    }))
  }

  fn upload(&self) -> Result<Option<Request>, Never> {
    let Ok(fields) = identified(self.payload);

    Ok(fields.map(|(chooser, location)| {
      Request::Command(PageCommand::Upload {
        chooser,
        location: location.to_string(),
      })
    }))
  }

  fn tab(&self) -> Result<Option<Request>, Never> {
    match (self.verb, self.payload) {
      ("zoom", _) => self.value(|percent| Request::Command(PageCommand::Zoom(percent))),
      ("visible", _) => self.value(|visible| Request::from(TabCommand::Visible(visible))),
      (verb, "") => navigation(verb),
      _ => Ok(None),
    }
  }
}

fn navigation(verb: &str) -> Result<Option<Request>, Never> {
  Ok(match verb {
    "back" => Some(Request::from(TabCommand::Back)),
    "forward" => Some(Request::from(TabCommand::Forward)),
    "stop" => Some(Request::from(TabCommand::Stop)),
    "close-popup" => Some(Request::from(TabCommand::ClosePopup)),
    _ => None,
  })
}

fn parsed<T: FromStr>(text: &str) -> Result<Option<T>, Never> {
  Ok(match text.parse() {
    Ok(value) => Some(value),
    Err(_invalid_field) => None,
  })
}

fn identified(payload: &str) -> Result<Option<(u64, &str)>, Never> {
  let (spelling, text) = match payload.split_once(' ') {
    Some(fields) => fields,
    None => return Ok(None),
  };
  let Ok(id) = parsed(spelling);

  Ok(id.map(|value| (value, text)))
}

pub fn decoded_request(line: &str) -> Result<Option<Request>, Never> {
  let Ok(message) = Line::read(line);

  match (message.verb, message.payload) {
    ("open", address) => Ok((!address.is_empty()).then(|| Request::Open(address.to_string()))),
    ("resize", size) => size_of(size).map(|value| value.map(Request::Resize)),
    ("reload", "") => Ok(Some(Request::Reload)),
    ("press" | "scroll" | "text" | "key" | "paste", _) => {
      message.input().map(|value| value.map(Request::Input))
    }
    _ => message.command(),
  }
}

pub fn encoded_event(event: &Event) -> Result<String, Never> {
  match event {
    Event::Address(address) => address_line(address).map(|cleaned| format!("address {cleaned}")),
    Event::Title(title) => page_title(title).map(|collapsed| format!("title {collapsed}")),
    Event::Load(load) => load.encode(),
    Event::Frame(size) => Ok(format!("frame {} {}", size.width, size.height)),
    Event::Update(update) => update.encode(),
  }
}

impl LoadEvent {
  fn encode(self) -> Result<String, Never> {
    Ok(match self {
      Self::Started => "started".to_string(),
      Self::Finished => "finished".to_string(),
    })
  }
}

impl PageUpdate {
  fn encode(&self) -> Result<String, Never> {
    match self {
      Self::FileChooser(id) => Ok(format!("file-chooser {id}")),
      Self::Popup(open) => Ok(format!("popup {open}")),
      Self::FindResult(found) => Ok(format!("find-result {found}")),
      Self::Download(state, name) => {
        let Ok(verb) = state.verb();
        address_line(name).map(|clean| format!("{verb} {clean}"))
      }
      Self::Text(request, text) => request.encode_reply(text),
    }
  }
}

impl TextRequest {
  fn encode_reply(self, text: &str) -> Result<String, Never> {
    let Ok(bounded) = bounded_text(text);

    Ok(match self {
      Self::Article(id) => {
        let plain: String = bounded
          .chars()
          .reject(|ch| *ch != '\n' && ch.is_control())
          .collect();
        format!("reader {id} {plain}")
      }
      Self::Selection(id) => format!("selection {id} {bounded}"),
    })
  }
}

impl DownloadState {
  fn verb(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Started => "downloading",
      Self::Saved => "downloaded",
      Self::Failed => "download-failed",
    })
  }
}

pub fn decoded_event(line: &str) -> Result<Option<Event>, Never> {
  let Ok(message) = Line::read(line);

  match (message.verb, message.payload) {
    ("address", address) => {
      Ok((!address.is_empty()).then(|| Event::Address(address.to_string())))
    }
    ("frame", size) => size_of(size).map(|value| value.map(Event::Frame)),
    ("started", "") => Ok(Some(Event::Load(LoadEvent::Started))),
    ("finished", "") => Ok(Some(Event::Load(LoadEvent::Finished))),
    _ => message.page_event(),
  }
}

impl Line<'_> {
  fn page_event(&self) -> Result<Option<Event>, Never> {
    match (self.verb, self.payload) {
      ("title", title) => page_title(title).map(|text| Some(Event::Title(text))),
      ("reader" | "selection", _) => self.text_reply(),
      _ => self.update().map(|value| value.map(Event::Update)),
    }
  }

  fn update(&self) -> Result<Option<PageUpdate>, Never> {
    match self.verb {
      "file-chooser" => self.value(PageUpdate::FileChooser),
      "popup" => self.value(PageUpdate::Popup),
      "find-result" => self.value(PageUpdate::FindResult),
      _ => self.download(),
    }
  }

  fn download(&self) -> Result<Option<PageUpdate>, Never> {
    let state = match self.verb {
      "downloading" => DownloadState::Started,
      "downloaded" => DownloadState::Saved,
      "download-failed" => DownloadState::Failed,
      _ => return Ok(None),
    };

    Ok(Some(PageUpdate::Download(state, self.payload.to_string())))
  }

  fn text_reply(&self) -> Result<Option<Event>, Never> {
    let Ok(limit) = index(MAX_READER_BYTES);
    let Ok(fields) = identified(self.payload);
    let (id, text) = match fields.reject(|(_, text)| text.len() > limit) {
      Some(identified) => identified,
      None => return Ok(None),
    };
    let request = match self.verb {
      "reader" => TextRequest::Article(id),
      _ => TextRequest::Selection(id),
    };
    let Ok(bounded) = bounded_text(text);

    request.reply(bounded).map(Some)
  }
}

fn page_title(text: &str) -> Result<String, Never> {
  let Ok(limit) = index(MAX_TITLE_BYTES);
  let title = match text.get(..text.floor_char_boundary(limit)) {
    Some(prefix) => prefix,
    None => "",
  };
  let Ok(plain) = bounded_text(title);
  Ok(plain.split_whitespace().collect::<Vec<&str>>().join(" "))
}

fn bounded_text(text: &str) -> Result<String, Never> {
  let Ok(limit) = index(MAX_READER_BYTES);
  let bounded = match text.get(..text.floor_char_boundary(limit)) {
    Some(prefix) => prefix,
    None => "",
  };

  Ok(
    bounded
      .chars()
      .reject(|character| !matches!(character, '\n' | '\r' | '\t') && character.is_control())
      .collect(),
  )
}

fn address_line(address: &str) -> Result<String, Never> {
  Ok(
    address
      .chars()
      .reject(|letter| matches!(letter, '\t' | '\n' | '\r'))
      .collect(),
  )
}

fn pair_of<T: FromStr>(text: &str) -> Result<Option<(T, T)>, Never> {
  Ok(match text.split_once(' ') {
    Some((first, second)) => match (first.parse::<T>(), second.parse::<T>()) {
      (Ok(first_2), Ok(second_2)) => Some((first_2, second_2)),
      (Err(_not_a_number), _) | (_, Err(_not_a_number)) => None,
    },
    None => None,
  })
}

fn size_of(text: &str) -> Result<Option<Size<u32>>, Never> {
  let Ok(pair) = pair_of::<u32>(text);

  Ok(pair.map(|(width, height)| Size { width, height }))
}

fn point_of(text: &str) -> Result<Option<Point<f64>>, Never> {
  let Ok(pair) = pair_of::<f64>(text);

  Ok(
    pair
      .reject(|(x, y)| {
        [&x, &y]
          .into_iter()
          .any(|coordinate| !coordinate.is_finite())
      })
      .map(|(x, y)| Point { x, y }),
  )
}
