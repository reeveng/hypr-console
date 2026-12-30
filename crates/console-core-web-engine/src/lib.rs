//! What the browser's window and the engine drawing its pages say to each other.
//!
//! The window is this desktop's: the tabs, the address line, the pad. The
//! engine is somebody else's -- WebKit, Servo, Chromium -- running as a process
//! of its own and drawing into a buffer the window shows. Ladybird draws the
//! same line between its browser and its WebContent process, and it is the
//! line that lets an engine be swapped under an open page: the window stops one
//! process, starts another on the same address, and nothing it holds has to
//! know which engine it was speaking to.
//! The tab owns the settings in [`Page`]. A replacement engine opens the
//! current address at the current viewport size with fresh document state.
//!
//! Lines, for the reason `console-events` gives: both ends are built from the
//! same commit, and a person can hold `socat` against the socket and read what
//! is going past. A frame's pixels do not travel here. The line says a frame
//! is ready and how big it is, and the buffer goes beside it.
//!
//! Nothing is escaped, because the web already forbids what would need it. A
//! URL parser strips every tab and newline out of an address, and a document's
//! title has its whitespace collapsed by the HTML standard before anybody reads
//! it. Encoding does the same and loses nothing an engine could have said.
//! Text input sends printable text. Control keys travel as named keys.
//! Reader responses carry bounded plain text and may contain paragraph breaks.
//! Display the reader script's plain text in browser chrome.
//! [`FrameLayout`] describes packed RGBA8 memory accompanying a frame event.

#![no_std]

extern crate alloc;

use alloc::string::String;

use console_core_geometry::{Point, Size};
use console_core_never::Never;

#[cfg(kani)]
#[path = "../proofs/frames.rs"]
mod proofs;

pub mod page_tools;

mod protocol;
pub use page_tools::TextRequest;
pub use protocol::{decoded_event, decoded_request, encoded_event, encoded_request};

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
  Open(String),
  Resize(Size<u32>),
  Reload,
  Input(PageInput),
  Command(PageCommand),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PageInput {
  Click(Point<f64>),
  Scroll(Point<f64>),
  Text(String),
  Paste(String),
  Key(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageCommand {
  Tab(TabCommand),
  Extract(TextRequest),
  Find {
    text: String,
    direction: FindDirection,
  },
  Zoom(u16),
  Upload {
    chooser: u64,
    location: String,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabCommand {
  Back,
  Forward,
  Stop,
  ClosePopup,
  Visible(bool),
}

impl From<TabCommand> for Request {
  fn from(command: TabCommand) -> Self {
    Self::Command(PageCommand::Tab(command))
  }
}

impl From<TextRequest> for Request {
  fn from(text: TextRequest) -> Self {
    Self::Command(PageCommand::Extract(text))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, console_core_words::Words)]
pub enum FindDirection {
  #[words(verb = "find")]
  Next,
  #[words(verb = "find-back")]
  Previous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
  Address(String),
  Title(String),
  Frame(Size<u32>),
  Load(LoadEvent),
  Update(PageUpdate),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
  dylint_lib = "explicit116_no_unscoped_completion",
  expect(
    explicit116_no_unscoped_completion,
    reason = "the renderer reports the current page loading indicator on its ordered session, with no pending request to consume"
  )
)]
pub enum LoadEvent {
  Started,
  Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageUpdate {
  Text(TextRequest, String),
  Download(DownloadState, String),
  FileChooser(u64),
  Popup(bool),
  FindResult(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, console_core_words::Words)]
pub enum DownloadState {
  #[words(verb = "downloading")]
  Started,
  #[words(verb = "downloaded")]
  Saved,
  #[words(verb = "download-failed")]
  Failed,
}

const MAX_READER_BYTES: u16 = 48 * 1024;
const MAX_TITLE_BYTES: u16 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameLayout {
  pub size: Size<u32>,
  pub stride: u64,
  pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameLayoutError {
  Empty,
  Overflow,
  WrongBufferLength,
}

impl FrameLayout {
  pub fn rgba(size: Size<u32>) -> Result<Self, FrameLayoutError> {
    match (size.width, size.height) {
      (0, _) | (_, 0) => return Err(FrameLayoutError::Empty),
      (_, _) => {}
    }

    let stride = ::core::primitive::u64::wrapping_mul(u64::from(size.width), 4);

    let pixels =
      ::core::primitive::u64::wrapping_mul(u64::from(size.width), u64::from(size.height));
    let bytes = pixels.checked_mul(4).ok_or(FrameLayoutError::Overflow)?;

    Ok(Self {
      size,
      stride,
      bytes,
    })
  }

  pub fn pixels(self, bytes: &[u8]) -> Result<&[[u8; 4]], FrameLayoutError> {
    (u64::try_from(bytes.len()) == Ok(self.bytes))
      .then_some(bytes.as_chunks().0)
      .ok_or(FrameLayoutError::WrongBufferLength)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
  pub address: String,
  pub viewport: Size<u32>,
}

impl Page {
  pub fn opening_requests(&self) -> Result<[Request; 2], Never> {
    Ok([
      Request::Resize(self.viewport),
      Request::Open(self.address.clone()),
    ])
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::string::ToString;
  use console_core_arithmetic::WithinLimitsSubtract;
  use console_core_number_conversion::index;

  #[test]
  fn a_frame_must_hold_exactly_its_packed_rgba_pixels() -> Result<(), FrameLayoutError> {
    let size = Size {
      width: 2,
      height: 1,
    };

    let layout = FrameLayout::rgba(size)?;

    assert_eq!(layout.stride, 8);
    assert_eq!(layout.pixels(&[0; 8]), Ok([[0; 4]; 2].as_slice()));
    assert_eq!(
      layout.pixels(&[0; 7]),
      Err(FrameLayoutError::WrongBufferLength)
    );
    assert_eq!(
      layout.pixels(&[0; 9]),
      Err(FrameLayoutError::WrongBufferLength)
    );
    assert_eq!(
      FrameLayout::rgba(Size {
        width: 0,
        height: 1
      }),
      Err(FrameLayoutError::Empty)
    );
    assert_eq!(
      FrameLayout::rgba(Size {
        width: u32::MAX,
        height: u32::MAX
      }),
      Err(FrameLayoutError::Overflow)
    );

    Ok(())
  }

  fn request_round(request: &Request) -> Result<Option<Request>, Never> {
    let Ok(spelled) = encoded_request(request);

    decoded_request(&spelled)
  }

  fn event_round(event: &Event) -> Result<Option<Event>, Never> {
    let Ok(spelled) = encoded_event(event);

    decoded_event(&spelled)
  }

  #[test]
  fn every_request_survives_the_journey() {
    for request in [
      Request::Open("https://example.org/a page?q=1".to_string()),
      Request::Resize(Size {
        width: 1280,
        height: 800,
      }),
      Request::Input(PageInput::Click(Point { x: 12.5, y: 300.0 })),
      Request::Input(PageInput::Scroll(Point { x: 0.0, y: -120.25 })),
      Request::Input(PageInput::Text("é ".to_string())),
      Request::Input(PageInput::Paste("one\ntwo".to_string())),
      Request::from(TextRequest::Selection(11)),
      Request::Input(PageInput::Key("Backspace".to_string())),
      Request::from(TabCommand::Back),
      Request::from(TabCommand::Forward),
      Request::Reload,
      Request::from(TabCommand::Stop),
      Request::from(TextRequest::Article(3)),
      Request::Command(PageCommand::Find {
        text: "some words".to_string(),
        direction: FindDirection::Next,
      }),
      Request::Command(PageCommand::Find {
        text: "other words".to_string(),
        direction: FindDirection::Previous,
      }),
      Request::Command(PageCommand::Zoom(90)),
      Request::Command(PageCommand::Upload {
        chooser: 4,
        location: "file:///home/user/a%20file".to_string(),
      }),
      Request::from(TabCommand::ClosePopup),
      Request::from(TabCommand::Visible(false)),
    ] {
      assert_eq!(request_round(&request), Ok(Some(request)));
    }
  }

  #[test]
  fn search_and_download_verbs_keep_their_wire_spellings() {
    for (verb, direction) in [
      ("find", FindDirection::Next),
      ("find-back", FindDirection::Previous),
    ] {
      assert_eq!(direction.verb(), Ok(verb));
      assert_eq!(decoded_request(verb), Ok(None));
    }

    for (verb, state) in [
      ("downloading", DownloadState::Started),
      ("downloaded", DownloadState::Saved),
      ("download-failed", DownloadState::Failed),
    ] {
      assert_eq!(state.verb(), Ok(verb));
    }

    assert_eq!(decoded_request("find-next word"), Ok(None));
    assert_eq!(decoded_event("download file"), Ok(None));
  }

  #[test]
  fn every_event_survives_the_journey() {
    for event in [
      Event::Address("https://example.org/".to_string()),
      Event::Title("A page, with a title".to_string()),
      Event::Title(String::new()),
      Event::Load(LoadEvent::Started),
      Event::Load(LoadEvent::Finished),
      Event::Update(PageUpdate::FileChooser(4)),
      Event::Update(PageUpdate::Text(
        TextRequest::Selection(11),
        "one\ntwo".to_string(),
      )),
      Event::Update(PageUpdate::Text(TextRequest::Selection(12), String::new())),
      Event::Update(PageUpdate::Popup(true)),
      Event::Update(PageUpdate::FindResult(false)),
      Event::Update(PageUpdate::Text(
        TextRequest::Article(3),
        "Heading\n\nCafé, résumé".to_string(),
      )),
      Event::Update(PageUpdate::Text(TextRequest::Article(4), String::new())),
      Event::Update(PageUpdate::Download(
        DownloadState::Started,
        "my report.txt".to_string(),
      )),
      Event::Update(PageUpdate::Download(
        DownloadState::Saved,
        "my report.txt".to_string(),
      )),
      Event::Update(PageUpdate::Download(
        DownloadState::Failed,
        "my report.txt".to_string(),
      )),
      Event::Frame(Size {
        width: 1920,
        height: 1200,
      }),
    ] {
      assert_eq!(event_round(&event), Ok(Some(event)));
    }
  }

  #[test]
  fn reader_text_is_bounded_at_a_unicode_boundary() {
    let Ok(length) = index(MAX_READER_BYTES.within_limits_subtract(1));
    let mut text = "a".repeat(length);
    text.push('€');
    assert_eq!(
      event_round(&Event::Update(PageUpdate::Text(
        TextRequest::Article(3),
        text
      ))),
      Ok(Some(Event::Update(PageUpdate::Text(
        TextRequest::Article(3),
        "a".repeat(length)
      ))))
    );
  }

  #[test]
  fn a_newline_in_an_address_goes_the_way_a_url_parser_sends_it() {
    let open = Request::Open("https://exam\nple.org/\t".to_string());

    assert_eq!(
      request_round(&open),
      Ok(Some(Request::Open("https://example.org/".to_string())))
    );
  }

  #[test]
  fn a_title_is_collapsed_the_way_a_document_collapses_it() {
    let title = Event::Title("  Two\nlines\t here ".to_string());

    assert_eq!(
      event_round(&title),
      Ok(Some(Event::Title("Two lines here".to_string())))
    );
  }

  #[test]
  fn untrusted_titles_fit_in_a_packet_and_selections_need_an_id() {
    let Ok(length) = index(MAX_TITLE_BYTES.within_limits_subtract(1));
    let mut title = "a".repeat(length);
    title.push_str("€\0");
    title.push_str(&"b".repeat(90_000));
    assert_eq!(
      event_round(&Event::Title(title)),
      Ok(Some(Event::Title("a".repeat(length))))
    );
    assert_eq!(decoded_event("selection stale text"), Ok(None));
    assert_eq!(decoded_request("copy-selection"), Ok(None));
  }

  #[test]
  fn nonsense_from_an_engine_is_refused_rather_than_guessed_at() {
    let Ok(nothing) = decoded_event("");
    let Ok(an_unknown_verb) = decoded_event("explode now");
    let Ok(a_frame_with_one_side) = decoded_event("frame 1920");
    let Ok(a_frame_of_words) = decoded_event("frame wide tall");
    let Ok(finished_with_more) = decoded_event("finished early");

    assert_eq!(nothing, None);
    assert_eq!(an_unknown_verb, None);
    assert_eq!(a_frame_with_one_side, None);
    assert_eq!(a_frame_of_words, None);
    assert_eq!(finished_with_more, None);
  }

  #[test]
  fn a_request_with_nothing_to_open_is_not_a_request() {
    let Ok(open_nothing) = decoded_request("open");
    let Ok(press_nowhere) = decoded_request("press 3");

    assert_eq!(open_nothing, None);
    assert_eq!(press_nowhere, None);
  }
}
