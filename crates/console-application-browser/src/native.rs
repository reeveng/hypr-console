//! A Console toplevel presents frames and sends Console input to the selected renderer.

#![forbid(unsafe_code)]

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_time::Duration;
use console_device_locations::session::LocalSessions;
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_waiting::clock::Instant;
use std::error::Error;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_browser_renderer::privacy::{self, Browsing, Retention};
use console_browser_renderer::{
  Effect, LocalRenderer, MAX_SIDE, Packet, RendererChannel, invalid, validate,
};
use console_core_arguments::{Command, Flag, Operands, Presence, Takes};
use console_core_byte_sources::{ByteSource, resize_read_buffer};
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_operation_slots::{InsertError, OperationSlot, SlotEntry};
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_state_machine::portable::run_shared;
use console_core_state_machine::{MultiEffectMachine, refresh};
use console_core_text_boundaries::{ClusterKind, UnicodeSegmentation};
use console_core_time::MonotonicClock;
use console_core_web_engine::{
  DownloadState, Event, FindDirection, FrameLayout, LoadEvent, PageCommand, PageInput,
  PageUpdate, Request, TabCommand, TextRequest, decoded_event,
};
use console_device_default_applications::engines;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Programs};
use console_device_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_input_key_symbols::Keysym;
use console_operating_system::recovery::{Outcome, Participant};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_panel_user_interface::field::menu;
use console_panel_user_interface::ui::painting::{self, Frame};
use console_panel_user_interface::ui::shapes::{Picture, Pixels};
use console_panel_user_interface::ui::surface::retained::{Area, Patch};
use console_panel_user_interface::ui::surface::{
  Closed, KeyPress, KeyboardFocus, LayerSupport, Part, PhysicalKeyPress, PointerEvent, Surface,
  Visible, Window,
};
use console_panel_user_interface::ui::tabs::Direction;
use console_panel_user_interface::ui::{browsing, tabs};
use console_operating_system_waiting::clock::SystemMonotonicClock;

use crate::chooser::{self, Chooser, Ticket, Work};
use crate::clipboard::LocalClipboard;
use crate::download_catalogue::{self, FileAction, LocalCatalogueWorkers, Scanner, WatchChange};
use crate::download_refresh::{self, DownloadRefresh};
use crate::download_view::{self, FileProgress};
use crate::downloads::{self, LocalDownloadActions, open_in_desktop};
use crate::engine_start::{self, EngineStart};
use crate::file_picker::{self, Picker, VerticalOffset};
use crate::presentation::{self, Backdrop, Presentation, Redraw};
use crate::reader::{Article, Mode, Reader, ReaderText, TextSize};
use crate::renderer::{PrivateChromium, Renderer, RendererProcesses, Staged, Worker};
use crate::settings;
use crate::toolbar::{
  self, Action, ButtonAvailability, DownloadsPanel, Edit, EntryMode, MAX_TABS, Navigation,
  NewTab, PageLoad, PageTool, Status, TAB_ID, TabLabel, TextPrompt, Toolbar, ToolbarChange,
  WindowCommand,
};
use console_operating_system_temporary_directories::LocalTemporaryDirectories;
use console_panel_user_interface::scrolling::LogicalPixels;

#[path = "session_writer.rs"]
mod session_writer;

use session_writer::SessionWriter;

#[path = "smoke.rs"]
mod smoke;

use smoke::{CheckProgress, SmokeCheck, SmokeConfiguration};

const WINDOW: Size<u32> = Size {
  width: 1100,
  height: 750,
};
const BLANK: &str = "about:blank";
const APP_ID: &str = "console-browser-window";
const TITLE: &str = "Console Browser";
const VIEWPORT_BUCKET: Size<u32> = Size {
  width: 200,
  height: 100,
};
const SERVO_WORKER: Flag = Flag {
  spelling: "--servo-worker",
  takes: Takes::Value("PATH"),
  about: "enable the Servo renderer with the given worker",
};
const WEBKIT_WORKER: Flag = Flag {
  spelling: "--webkit-worker",
  takes: Takes::Value("PATH"),
  about: "enable the WebKit renderer with the given worker",
};
const CHROMIUM_WORKER: Flag = Flag {
  spelling: "--chromium-worker",
  takes: Takes::Value("PATH"),
  about: "enable the Chromium renderer with the given worker",
};
const ENGINE: Flag = Flag {
  spelling: "--engine",
  takes: Takes::Value("servo|chromium|webkit"),
  about: "choose the initial engine for new tabs",
};
const SMOKE: Flag = Flag {
  spelling: "--smoke-test",
  takes: Takes::None,
  about: "check Chromium HTML, CSS and JavaScript in the Console window",
};
const SERVO_TEST: Flag = Flag {
  spelling: "--servo-test",
  takes: Takes::None,
  about: "reload a test page in Chromium, Servo, and Chromium again",
};
const WEBKIT_TEST: Flag = Flag {
  spelling: "--webkit-test",
  takes: Takes::None,
  about: "reload a test page in Chromium, WebKit, and Chromium again",
};
const RESUME: Flag = Flag {
  spelling: "--resume-window",
  takes: Takes::Value("STATE"),
  about: "reopen tabs kept by the desktop session",
};
const PRIVATE: Flag = Flag {
  spelling: "--private",
  takes: Takes::None,
  about: "open a private window with no saved tabs or download URLs",
};
const COMMAND: Command = Command {
  name: APP_ID,
  about: "open a page in the Console browser window",
  flags: &[
    CHROMIUM_WORKER,
    SERVO_WORKER,
    WEBKIT_WORKER,
    ENGINE,
    PRIVATE,
    SMOKE,
    SERVO_TEST,
    WEBKIT_TEST,
    RESUME,
  ],
  operands: Operands::Optional("ADDRESS"),
};

struct Browser {
  surface: Surface,
  toolbar: Toolbar,
  shortcuts: browsing::Controls,
  programs: RendererPrograms,
  default_engine: Renderer,
  active: Tab,
  background: Vec<Tab>,
  next_tab: u32,
  viewport: Size<u32>,
  desktop_font: console_core_fonts::Font,
  clipboard: String,
  prompt: Option<Prompt>,
  file_picker: Option<Picker>,
  download_notice: Option<DownloadNotice>,
  download_view: download_view::View,
  download_scanner: Option<Scanner>,
  download_refresh: refresh::State,
  download_ids: refresh::ReadIds,
  bar: ToolbarFrame,
  backdrop: Backdrop,
}

enum Prompt {
  Find,
  Upload(Ticket),
}

struct DownloadNotice {
  tab: u32,
  state: DownloadState,
  name: String,
}

impl DownloadNotice {
  fn interrupt(&mut self, tab: u32) -> Result<(), Never> {
    match (self.tab.cmp(&tab), self.state) {
      (std::cmp::Ordering::Equal, DownloadState::Started) => self.state = DownloadState::Failed,
      (std::cmp::Ordering::Equal, DownloadState::Saved | DownloadState::Failed)
      | (std::cmp::Ordering::Less | std::cmp::Ordering::Greater, _) => {}
    }

    Ok(())
  }
}

fn interrupt_download(notice: &mut Option<DownloadNotice>, tab: u32) -> Result<(), Never> {
  match notice {
    Some(current) => current.interrupt(tab),
    None => Ok(()),
  }
}

#[derive(Clone, Copy)]
enum TextTool {
  Selection,
  Article(Mode),
}

enum FindStatus {
  Unreported,
  Found,
  NoMatches,
}

enum TabUpdate {
  Unchanged,
  Modified,
}

enum PreviousTab {
  Retain,
  Close,
}

struct Tab {
  id: u32,
  mode: Browsing,
  renderer: Renderer,
  opener: Option<String>,
  chooser: Chooser,
  local_selection: Option<PathBuf>,
  #[doc = "An accepted selection waits here for clipboard delivery after the renderer batch."]
  selection: OperationSlot<(), Option<String>>,
  find: String,
  find_status: FindStatus,
  zoom: u16,
  connection: RendererConnection,
  address: String,
  title: String,
  page: PageFrame,
  loading: PageLoad,
  reader_text_size: u32,
}

struct RendererPrograms {
  chromium: Option<PathBuf>,
  servo: Option<PathBuf>,
  webkit: Option<PathBuf>,
  private: PrivateChromium,
}

impl RendererPrograms {
  fn start<Services: RendererProcesses>(
    &mut self,
    renderer: Renderer,
    mode: Browsing,
  ) -> impl Effect<Worker, io::Error, Services> {
    move |services: &mut Services| match renderer {
      Renderer::Chromium => {
        let executable = self
          .chromium
          .as_deref()
          .ok_or_else(|| io::Error::other("Chromium worker is not configured"))?;
        self.private.tab(executable, mode).run(services)
      }
      Renderer::Servo | Renderer::WebKit => {
        let worker = self.for_renderer(renderer)?;

        Worker::start(worker).run(services)
      }
    }
  }

  fn preferred(&self) -> io::Result<Renderer> {
    for renderer in engine_start::PREFERENCE {
      match self.path(renderer) {
        Ok(Some(_path)) => return Ok(renderer),
        Ok(None) => {}
      }
    }

    Err(io::Error::other(
      "No browser engine installed. Choose WebKit, Servo or Chromium in Console Setup.",
    ))
  }

  fn available(&self) -> Result<Vec<Renderer>, Never> {
    Ok(
      Renderer::ALL
        .into_iter()
        .flat_map(|renderer| {
          let Ok(path) = self.path(renderer);
          path.map(|_| renderer)
        })
        .collect(),
    )
  }

  fn for_renderer(&self, renderer: Renderer) -> io::Result<&Path> {
    let Ok(path) = self.path(renderer);
    path.ok_or_else(|| {
      let Ok(worker) = renderer.worker_name();
      let flag = match renderer {
        Renderer::Chromium => CHROMIUM_WORKER,
        Renderer::Servo => SERVO_WORKER,
        Renderer::WebKit => WEBKIT_WORKER,
      };
      io::Error::new(io::ErrorKind::NotFound, format!(
        "Cannot start {renderer}. Install {worker} beside console-application-browser or pass {} PATH", flag.spelling
      ))
    })
  }

  fn path(&self, renderer: Renderer) -> Result<Option<&Path>, Never> {
    Ok(match renderer {
      Renderer::Chromium => self.chromium.as_deref(),
      Renderer::Servo => self.servo.as_deref(),
      Renderer::WebKit => self.webkit.as_deref(),
    })
  }
}

struct PageFrame {
  picture: Option<Pixels>,
  receiving: Vec<u8>,
  redraw: Redraw,
  #[doc = "An outstanding article owns the desired mode. Between requests the slot holds the view."]
  reader: OperationSlot<Mode, Reader>,
}

struct ToolbarFrame {
  visible: Option<PaintedToolbar>,
  spare: Vec<u8>,
  redraw: Redraw,
}

struct PaintedToolbar {
  frame: Frame,
  pixels: Vec<u8>,
  changed: Option<Patch>,
}

fn launch_arguments(mut args: Vec<OsString>) -> Result<Vec<String>, OsString> {
  let operand = match args.as_mut_slice() {
    [one] => Some(one),
    [separator, one] => (separator == "--").then_some(one),
    _ => None,
  };

  match operand {
    Some(argument) => {
      let Ok(()) = launch_path(argument);
    }
    None => {}
  }

  args.into_iter().map(OsString::into_string).collect()
}

fn launch_path(argument: &mut OsString) -> Result<(), Never> {
  let path = Path::new(&*argument);

  match LocalAddress::from(path) {
    LocalAddress::Absolute => {
      let Ok(url) = console_operating_system_file_uniform_resource_locators::url(path);
      *argument = OsString::from(url);
    }
    LocalAddress::Relative => {}
  }

  Ok(())
}

fn resolve(typed: &str) -> Result<Option<String>, Never> {
  let path = Path::new(typed);

  match LocalAddress::from(path) {
    LocalAddress::Absolute => {
      return console_operating_system_file_uniform_resource_locators::url(path).map(Some);
    }
    LocalAddress::Relative => {}
  }

  let address = typed.trim();

  match (address, address.starts_with("data:")) {
    (BLANK, _) | (_, true) => Ok(Some(address.to_owned())),
    (_, false) => resolve_external(address),
  }
}

fn resolve_external(address: &str) -> Result<Option<String>, Never> {
  let Ok(file) = engines::Scheme::File.suffix(address);

  match file {
    Some(rest) => {
      let Ok(local) = crate::session::local_file(rest);
      return Ok(local.map(|_| address.to_owned()));
    }
    None => {}
  }

  resolve_web(address)
}

fn resolve_web(address: &str) -> Result<Option<String>, Never> {
  let Ok(current) = engines::LocalDefaults::run(engines::current());
  let Ok(configured) = engines::one(&current);
  let selected = match configured {
    Some(engine) => engine,
    None => return Ok(None),
  };
  let Ok(destination) = engines::address(address, selected);

  let web = destination.and_then(|url| {
    let Ok(suffix) = engines::Scheme::Web.suffix(&url);
    let rest = suffix?;
    rest.strip_prefix("//")?;
    Some(url)
  });
  web.map(privacy::clean_web_address).transpose()
}

fn available_worker(
  worker: PathBuf,
  files: &impl WorkerLocations,
) -> Result<Option<PathBuf>, Never> {
  Ok(match files.metadata(&worker) {
    Ok(metadata) => metadata.is_file().then_some(worker),
    Err(fault) => {
      console_core_logging::debug!(
        "Browser worker unavailable at {}: {fault}",
        worker.display()
      );

      None
    }
  })
}

#[must_use]
fn page_key(key: Keysym) -> Result<Option<&'static str>, Never> {
  let Ok(name) = key.name();
  Ok(name.and_then(|symbol| {
    let Ok(named) = console_browser_renderer::keys::PageKey::named(symbol);
    named.map(|entry| entry.symbol)
  }))
}

impl NewTab {
  fn mode(self, current: Browsing) -> Result<Browsing, Never> {
    Ok(match self {
      Self::Inherit => current,
      Self::Private => Browsing::Private,
    })
  }
}

impl Tab {
  #[must_use]
  fn new(
    id: u32,
    mode: Browsing,
    renderer: Renderer,
    address: String,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(reader) = OperationSlot::vacant(Reader::Hidden, 0);
    Ok(Self {
      id,
      mode,
      renderer,
      opener: None,
      chooser: Chooser::default(),
      local_selection: None,
      selection: OperationSlot::EMPTY,
      find: String::new(),
      find_status: FindStatus::Unreported,
      zoom: 100,
      connection: RendererConnection::Disconnected,
      address,
      title: TITLE.to_owned(),
      page: PageFrame {
        picture: None,
        receiving: Vec::new(),
        redraw: Redraw::Requested,
        reader,
      },
      loading: PageLoad::Ready,
      reader_text_size: crate::reader::DEFAULT_TEXT_SIZE,
    })
  }

  fn switch<Services: RendererProcesses>(
    &mut self,
    renderer: Renderer,
    programs: &mut RendererPrograms,
    viewport: Size<u32>,
  ) -> impl Effect<(), io::Error, Services> {
    move |services: &mut Services| self.switch_with(renderer, programs, viewport, services)
  }

  fn switch_with(
    &mut self,
    renderer: Renderer,
    programs: &mut RendererPrograms,
    viewport: Size<u32>,
    services: &mut impl RendererProcesses,
  ) -> io::Result<()> {
    let worker = programs.start(renderer, self.mode).run(services)?;
    let address = self.open_in_worker(&worker, viewport, services)?;

    self.local_selection = None;
    self.connection = RendererConnection::Connected(worker);
    self.address = address;
    self.renderer = renderer;
    self.page.picture = None;
    self.opener = None;
    self.find_status = FindStatus::Unreported;
    let Ok(()) = self.leave_page();
    self.loading = PageLoad::Loading;
    self.title = TITLE.to_owned();
    Ok(())
  }

  fn worker_address(&self, worker: &Worker) -> io::Result<String> {
    match &self.local_selection {
      Some(path) => worker.share(path),
      None => Ok(
        self
          .opener
          .as_ref()
          .map_or_else(|| self.address.clone(), String::clone),
      ),
    }
  }

  fn open_in_worker(
    &self,
    worker: &Worker,
    viewport: Size<u32>,
    services: &mut impl RendererChannel,
  ) -> io::Result<String> {
    let Ok(content) = content_viewport(viewport);
    worker.request(&Request::Resize(content)).run(services)?;
    let address = self.worker_address(worker)?;
    worker
      .request(&Request::Open(address.clone()))
      .run(services)?;

    match self.zoom {
      100 => Ok(address),
      _ => worker
        .request(&Request::Command(PageCommand::Zoom(self.zoom)))
        .run(services)
        .map(|()| address),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  fn request<Channel: RendererChannel>(
    &self,
    request: Request,
  ) -> impl Effect<(), io::Error, Channel> {
    move |channel: &mut Channel| match &self.connection {
      RendererConnection::Connected(worker) => worker.request(&request).run(channel),
      RendererConnection::Disconnected => Ok(()),
    }
  }

  #[must_use]
  fn label(&self) -> Result<TabLabel, Never> {
    let prefix = match (self.mode, self.opener.is_some()) {
      (Browsing::Standard, false) => "",
      (Browsing::Standard, true) => "Popup — ",
      (Browsing::Private, false) => "Private — ",
      (Browsing::Private, true) => "Private popup — ",
    };
    let Ok(title) = self.display_title();
    Ok(TabLabel {
      id: self.id,
      title: format!("{prefix}{title}"),
    })
  }

  fn display_title(&self) -> Result<String, Never> {
    let text = match (self.title.as_str(), self.address.as_str()) {
      ("" | TITLE, BLANK) => "New tab",
      ("" | TITLE, address) => address,
      (named, _) => named,
    };
    let Ok(characters) = text.graphemes(ClusterKind::Extended);
    let title: String = characters.take(160).collect();

    Ok(match self.find_status {
      FindStatus::NoMatches => format!("No matches — {title}"),
      FindStatus::Unreported | FindStatus::Found => title,
    })
  }

  fn desktop_title(&self) -> Result<&str, Never> {
    match self.mode {
      Browsing::Private => Ok("Private — Console Browser"),
      Browsing::Standard => {
        let Ok(retention) = privacy::retention(&self.address);
        Ok(match retention {
          Retention::Restore => &self.title,
          Retention::Omit => TITLE,
        })
      }
    }
  }

  fn cancel_chooser(&mut self) -> Result<(), Never> {
    let Ok(_) = self.chooser.advance(chooser::Request::Cancel);
    Ok(())
  }

  fn leave_page(&mut self) -> Result<(), Never> {
    let Ok(()) = self.cancel_chooser();
    let Ok(()) = self.selection.clear(None);
    self.hide_reader()
  }

  fn hide_reader(&mut self) -> Result<(), Never> {
    let Ok(()) = self.page.reader.clear(Reader::Hidden);
    self.page.redraw = Redraw::Requested;
    Ok(())
  }

  fn begin_text(&mut self, tool: TextTool) -> io::Result<TextRequest> {
    let request = match tool {
      TextTool::Selection => self
        .selection
        .replace_with(None, |_| ())
        .map(TextRequest::Selection),
      TextTool::Article(mode) => self
        .page
        .reader
        .replace_with(Reader::Hidden, |_| mode)
        .map(TextRequest::Article),
    };

    request.map_err(|fault| match fault {
      InsertError::Exhausted => io::Error::other("page request numbers exhausted"),
      InsertError::Occupied => io::Error::other("page request is already in progress"),
    })
  }

  fn request_text(&mut self, tool: TextTool) -> io::Result<()> {
    match (&self.connection, tool) {
      (RendererConnection::Disconnected, TextTool::Selection) => {
        let Ok(()) = self.selection.clear(None);
        return Ok(());
      }
      (RendererConnection::Disconnected, TextTool::Article(mode)) => {
        let Ok(()) = self.show_article(mode, String::new());
        return Ok(());
      }
      (RendererConnection::Connected(_), _) => {}
    }

    let request = self.begin_text(tool)?;
    let sent = LocalRenderer::run(self.request(Request::from(request)));
    self.text_submitted(request, sent)
  }

  fn text_submitted(&mut self, request: TextRequest, sent: io::Result<()>) -> io::Result<()> {
    let error = match sent {
      Ok(()) => return Ok(()),
      Err(fault) => fault,
    };

    match request {
      TextRequest::Selection(id) => {
        let Ok(_revoked) = self.selection.remove(id, None);
      }
      TextRequest::Article(id) => {
        let Ok(_revoked) = self.page.reader.remove(id, Reader::Hidden);
      }
    }

    Err(error)
  }

  fn read(&mut self, mode: Mode) -> io::Result<()> {
    let Ok(own_mode) = self.page.reader_mode();

    let Ok(selection) = Mode::SELECTION.equivalent(&own_mode, &Some(mode));

    match selection {
      Equivalence::Equal => {
        let Ok(()) = self.hide_reader();
        return Ok(());
      }
      Equivalence::Different => {}
    }

    let Ok(reader) = self.page.reader.entry_mut();

    match reader {
      SlotEntry::Occupied(current) | SlotEntry::Vacant(Reader::Open { mode: current, .. }) => {
        *current = mode;
      }
      SlotEntry::Vacant(Reader::Hidden) => self.request_text(TextTool::Article(mode))?,
    }

    self.page.redraw = Redraw::Requested;
    Ok(())
  }

  fn show_article(
    &mut self,
    mode: Mode,
    text: String,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let text_2 = match text.trim() {
        "" => "No readable text on this page.".to_owned(),
        _ => text,
      };
      let Ok(article) = Article::new(ReaderText {
        title: self.title.clone(),
        body: text_2,
      });
      let Ok(()) = self.page.reader.clear(Reader::Open { mode, article });
      self.page.redraw = Redraw::Requested;
    };

    Ok(())
  }

  fn stopped(&mut self, fault: io::Error) -> core::result::Result<(), console_core_never::Never> {
    {
      console_core_logging::debug!("{} tab {} stopped: {fault}", self.renderer, self.id);
      let Ok(()) = self.cancel_chooser();
      self.connection = RendererConnection::Disconnected;
      let Ok(()) = self.selection.clear(None);
      self.loading = PageLoad::Ready;
      let Ok(reader) = self.page.reader.entry();

      match reader {
        SlotEntry::Occupied(mode) => {
          let Ok(()) = self.show_article(*mode, String::new());
        }
        SlotEntry::Vacant(_) => {}
      }

      self.title = format!("{} stopped. Reload to reopen the page.", self.renderer);
    };

    Ok(())
  }

  fn receive(&mut self, notice: &mut Option<DownloadNotice>) -> io::Result<TabUpdate> {
    let mut changed = TabUpdate::Unchanged;

    for _ in 0..32 {
      let next = self.next_packet()?;

      match next {
        Some(packet) => {
          let update = self.apply_packet(packet, notice, changed)?;
          changed = update;
        }
        None => break,
      }
    }

    Ok(changed)
  }

  fn next_packet(&self) -> io::Result<Option<Packet>> {
    let Ok(connection) = self.connection.worker();
    let next = connection
      .map(|worker| LocalRenderer::run(worker.receive()))
      .transpose();

    match next {
      Ok(packet) => Ok(packet),
      Err(error) => match error.kind().cmp(&io::ErrorKind::WouldBlock) {
        std::cmp::Ordering::Equal => Ok(None),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(error),
      },
    }
  }

  fn apply_packet(
    &mut self,
    packet: Packet,
    notice: &mut Option<DownloadNotice>,
    changed: TabUpdate,
  ) -> io::Result<TabUpdate> {
    let Ok(event) = decoded_event(&packet.line);

    match (event, packet.frame) {
      (Some(Event::Frame(size)), Some(fd)) => {
        self.receive_frame(size, fd)?;

        Ok(changed)
      }
      (Some(message), None) => self.observe(message, notice, changed),
      _ => Err(invalid("unexpected renderer message")),
    }
  }

  fn receive_frame(
    &mut self,
    size: Size<u32>,
    descriptor: std::os::fd::OwnedFd,
  ) -> io::Result<()> {
    match self.address.as_str() {
      BLANK => {}
      _ => self.page.receive(size, descriptor)?,
    }

    let Ok(connection) = self.connection.worker();
    let worker = connection.ok_or_else(|| invalid("renderer frame without worker"))?;
    LocalRenderer::run(worker.release_frame())
  }

  fn observe(
    &mut self,
    event: Event,
    notice: &mut Option<DownloadNotice>,
    changed: TabUpdate,
  ) -> io::Result<TabUpdate> {
    match event {
      Event::Address(address) => {
        let Ok(()) = self.observe_address(address);
      }
      Event::Title(title) => self.title = title,
      Event::Load(load) => {
        let Ok(()) = self.observe_load(load);
      }
      Event::Update(update) => {
        let Ok(result) = self.page_update(update, notice, changed);
        return Ok(result);
      }
      Event::Frame(_) => return Err(invalid("renderer frame without pixels")),
    }

    Ok(TabUpdate::Modified)
  }

  fn observe_address(&mut self, address: String) -> Result<(), Never> {
    match address.cmp(&self.address) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        let Ok(()) = self.cancel_pending_page_work();
      }
      std::cmp::Ordering::Equal => {}
    }

    let Ok(()) = self.clear_blank_page(&address);
    self.address = address;
    Ok(())
  }

  fn observe_load(&mut self, event: LoadEvent) -> Result<(), Never> {
    self.loading = match event {
      LoadEvent::Started => {
        self.find_status = FindStatus::Unreported;
        let Ok(()) = self.cancel_pending_page_work();
        PageLoad::Loading
      }
      LoadEvent::Finished => PageLoad::Ready,
    };
    Ok(())
  }

  fn page_update(
    &mut self,
    update: PageUpdate,
    notice: &mut Option<DownloadNotice>,
    changed: TabUpdate,
  ) -> Result<TabUpdate, Never> {
    match update {
      PageUpdate::Download(state, name) => {
        *notice = Some(DownloadNotice {
          tab: self.id,
          state,
          name,
        });
      }
      PageUpdate::FileChooser(chooser) => {
        let Ok(_) = self.chooser.advance(chooser::Request::Start {
          tab: self.id,
          chooser,
        });
      }
      PageUpdate::Popup(true) => {
        let Ok(()) = self.popup(PopupGroup::Open);
      }
      PageUpdate::Popup(false) => {
        let Ok(()) = self.popup(PopupGroup::Closed);
      }
      PageUpdate::FindResult(true) => self.find_status = FindStatus::Found,
      PageUpdate::FindResult(false) => self.find_status = FindStatus::NoMatches,
      PageUpdate::Text(request, text) => return self.text_reply(request, text, changed),
    }

    Ok(TabUpdate::Modified)
  }

  fn popup(&mut self, group: PopupGroup) -> Result<(), Never> {
    match group {
      PopupGroup::Open => {
        self.opener.get_or_insert_with(|| self.address.clone());
      }
      PopupGroup::Closed => self.opener = None,
    }

    let Ok(()) = self.leave_page();
    self.page.picture = None;
    Ok(())
  }

  fn text_reply(
    &mut self,
    request: TextRequest,
    text: String,
    changed: TabUpdate,
  ) -> Result<TabUpdate, Never> {
    match request {
      TextRequest::Selection(id) => {
        let selected = match text.as_str() {
          "" => None,
          _ => Some(text),
        };
        let Ok(_completed) = self.selection.remove(id, selected);

        Ok(changed)
      }
      TextRequest::Article(id) => self.article_reply(id, text, changed),
    }
  }

  fn article_reply(
    &mut self,
    id: u64,
    text: String,
    changed: TabUpdate,
  ) -> Result<TabUpdate, Never> {
    let Ok(completed) = self.page.reader.remove(id, Reader::Hidden);

    match completed {
      Some(mode) => {
        let Ok(()) = self.show_article(mode, text);
        Ok(TabUpdate::Modified)
      }
      None => Ok(changed),
    }
  }

  fn cancel_pending_page_work(&mut self) -> Result<(), Never> {
    let Ok(()) = self.cancel_chooser();
    let Ok(()) = self.selection.clear(None);
    let Ok(reader) = self.page.reader.entry();

    match reader {
      SlotEntry::Occupied(_) => self.hide_reader(),
      SlotEntry::Vacant(_) => Ok(()),
    }
  }

  fn clear_blank_page(
    &mut self,
    address: &str,
  ) -> core::result::Result<(), console_core_never::Never> {
    match address {
      BLANK => {
        self.page.picture = None;
        self.page.redraw = Redraw::Requested;
      }
      _ => {}
    };

    Ok(())
  }

  fn selected_text(&mut self) -> Result<Option<String>, Never> {
    let Ok(selection) = self.selection.entry_mut();

    Ok(match selection {
      SlotEntry::Vacant(ready) => ready.take(),
      SlotEntry::Occupied(()) => None,
    })
  }

  fn update(&mut self, notice: &mut Option<DownloadNotice>) -> Result<TabUpdate, Never> {
    match self.receive(notice) {
      Ok(changed) => Ok(changed),
      Err(fault) => {
        let Ok(()) = self.stopped(fault);
        let Ok(()) = interrupt_download(notice, self.id);
        Ok(TabUpdate::Modified)
      }
    }
  }
}

impl Browser {
  fn dirty_toolbar(&mut self) -> Result<(), Never> {
    self.bar.redraw = Redraw::Requested;
    Ok(())
  }

  fn controls(&mut self) -> Result<(), Never> {
    let Ok(()) = self.sync_chooser();
    let workers = std::iter::once(&self.active)
      .chain(&self.background)
      .flat_map(|tab| {
        let Ok(worker) = tab.connection.worker();
        worker
      });
    let Ok(()) = self.programs.private.retain(workers);
    let navigation = match &self.active.connection {
      RendererConnection::Disconnected => ButtonAvailability::Disabled,
      RendererConnection::Connected(_) => ButtonAvailability::Enabled,
    };
    let Ok(status) = self.toolbar.status(Status {
      loading: self.active.loading,
      back: navigation,
      forward: navigation,
      renderer: self.active.renderer,
      progress: 0,
      reader: ({
        let Ok(explicit_value) = self.active.page.reader_mode();
        explicit_value
      }),
    });
    let Ok(address) = self.toolbar.address(&self.active.address);
    let Ok(downloads) = self.toolbar.download_notice(
      self
        .download_notice
        .as_ref()
        .map(|notice| (notice.state, notice.name.as_str())),
    );
    let mut labels: Vec<_> = self
      .background
      .iter()
      .map(|explicit_argument_0| {
        let Ok(label) = Tab::label(explicit_argument_0);

        label
      })
      .collect();
    let Ok(label) = self.active.label();
    labels.push(label);
    labels.sort_unstable_by(|left, right| {
      let Ok(order) = TAB_ID.compare(&left.id, &right.id);
      order
    });
    let Ok(tabs) = self.toolbar.tabs(labels, self.active.id);

    match (status, address, tabs, downloads) {
      (
        ToolbarChange::Unchanged,
        ToolbarChange::Unchanged,
        ToolbarChange::Unchanged,
        ToolbarChange::Unchanged,
      ) => {}
      _ => {
        let Ok(()) = self.dirty_toolbar();
      }
    }

    let Ok(title) = self.active.desktop_title();
    self.surface.set_window_title(title)
  }

  fn switch(&mut self, renderer: Renderer) -> io::Result<()> {
    LocalRenderer::run(
      self
        .active
        .switch(renderer, &mut self.programs, self.viewport),
    )?;
    let Ok(()) = interrupt_download(&mut self.download_notice, self.active.id);
    let Ok(()) = self.controls();
    Ok(())
  }

  fn request<Channel: RendererChannel>(
    &mut self,
    request: Request,
  ) -> impl Effect<(), io::Error, Channel> {
    move |channel: &mut Channel| {
      let result = self.active.request(request).run(channel);
      self.handle_worker_result(result)
    }
  }

  fn handle_worker_result(&mut self, result: io::Result<()>) -> io::Result<()> {
    const DISCONNECTS: &[io::ErrorKind] = &[
      io::ErrorKind::BrokenPipe,
      io::ErrorKind::ConnectionReset,
      io::ErrorKind::UnexpectedEof,
    ];

    let fault = match result {
      Ok(()) => return Ok(()),
      Err(fault) => fault,
    };
    let Ok(disconnected) = Identity::<io::ErrorKind>::SCHEMA
      .first_by_key(DISCONNECTS, &fault.kind(), |kind| kind)
      .run(&mut ());

    match disconnected {
      Some(_) => {
        let Ok(()) = self.active.stopped(fault);
        let Ok(()) = interrupt_download(&mut self.download_notice, self.active.id);
        let Ok(()) = self.controls();
        Ok(())
      }
      None => Err(fault),
    }
  }

  fn receive(&mut self) -> Result<(), Never> {
    let Ok(changed) = self.receive_tabs();
    let Ok(selected) = self.active.selected_text();

    match selected {
      Some(text) => {
        let Ok(()) = self.copy(text);
      }
      None => {}
    }

    let Ok(()) = self.update_picker();

    match changed {
      TabUpdate::Modified => self.controls(),
      TabUpdate::Unchanged => Ok(()),
    }
  }

  fn receive_tabs(&mut self) -> Result<TabUpdate, Never> {
    let Ok(mut changed) = self.active.update(&mut self.download_notice);

    for tab in &mut self.background {
      match tab.update(&mut self.download_notice) {
        Ok(TabUpdate::Modified) => changed = TabUpdate::Modified,
        Ok(TabUpdate::Unchanged) => {}
      }

      let Ok(()) = tab.cancel_chooser();
    }

    Ok(changed)
  }

  #[doc = "Only present the request still active after the whole renderer batch."]
  fn update_picker(&mut self) -> Result<(), Never> {
    let Ok(()) = self.sync_chooser();
    let result = self.drive_chooser(chooser::Request::Present);
    self.report_result(result)
  }

  fn open_picker(&mut self, ticket: Ticket) -> io::Result<()> {
    let Ok(()) = self.close_downloads();
    let Ok(()) = self.toolbar.dismiss_settings();
    let Ok(()) = self.toolbar.blur(&self.active.address);
    self.prompt = None;
    let Ok(()) = self.dirty_toolbar();

    self.active.page.redraw = Redraw::Requested;
    let picker = downloads::LocalDownloads::run(Picker::new(ticket))?;
    self.file_picker = Some(picker);
    Ok(())
  }

  fn sync_chooser(&mut self) -> Result<(), Never> {
    let Ok(view) = self.active.chooser.view();
    let Ok(()) = self.sync_picker(view);
    let ticket = match self.prompt {
      Some(Prompt::Upload(ticket)) => ticket,
      Some(Prompt::Find) | None => return Ok(()),
    };
    let Ok(mode) = self.toolbar.entry_mode();
    let Ok(relation) = Identity::SCHEMA.equivalent(&view, &chooser::View::Prompt(ticket));
    self.sync_upload_prompt(mode, relation)
  }

  fn sync_picker(&mut self, view: chooser::View) -> Result<(), Never> {
    let Ok(current) = match &self.file_picker {
      Some(picker) => picker.ticket(),
      None => return Ok(()),
    };
    let Ok(relation) = Identity::SCHEMA.equivalent(&view, &chooser::View::Picker(current));

    match relation {
      Equivalence::Equal => {}
      Equivalence::Different => {
        self.file_picker = None;
        self.active.page.redraw = Redraw::Requested;
      }
    }

    Ok(())
  }

  fn sync_upload_prompt(&mut self, mode: EntryMode, relation: Equivalence) -> Result<(), Never> {
    match (mode, relation) {
      (EntryMode::Prompt, Equivalence::Equal) => return Ok(()),
      (EntryMode::Prompt, Equivalence::Different) => {
        let Ok(()) = self.toolbar.blur(&self.active.address);
      }
      (EntryMode::Address, Equivalence::Equal) => {
        let Ok(()) = self.active.cancel_chooser();
      }
      (EntryMode::Address, Equivalence::Different) => {}
    }

    self.prompt = None;
    self.dirty_toolbar()
  }

  fn new_tab(&mut self, request: NewTab) -> io::Result<()> {
    let Ok(background) = console_core_number_conversion::fixed_index(self.background.len());

    match background.within_limits_add(1).cmp(&MAX_TABS) {
      std::cmp::Ordering::Less => {}
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => return Ok(()),
    }

    let next = self
      .next_tab
      .checked_add(1)
      .ok_or_else(|| io::Error::other("tab numbers exhausted"))?;
    let Ok(mode) = request.mode(self.active.mode);
    let Ok(mut tab) = Tab::new(self.next_tab, mode, self.default_engine, BLANK.to_owned());
    LocalRenderer::run(tab.switch(self.default_engine, &mut self.programs, self.viewport))?;
    self.next_tab = next;
    let previous = std::mem::replace(&mut self.active, tab);
    let Ok(()) = self.background_tab(previous);
    let Ok(()) = self.tab_changed();
    let Ok(()) = self.toolbar.edit();
    Ok(())
  }

  fn background_tab(
    &mut self,
    mut tab: Tab,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = tab.cancel_chooser();
      let Ok(()) = tab.selection.clear(None);

      match LocalRenderer::run(tab.request(Request::from(TabCommand::Visible(false)))) {
        Err(fault) => {
          let Ok(()) = tab.stopped(fault);
          let Ok(()) = interrupt_download(&mut self.download_notice, tab.id);
        }
        ::core::result::Result::Ok(_) => {}
      }

      self.background.push(tab);
    };

    Ok(())
  }

  fn select_tab(&mut self, id: u32, disposition: PreviousTab) -> Result<(), Never> {
    let Ok(selected) = self.take_tab(id);
    let mut tab = match selected {
      Some(tab) => tab,
      None => return Ok(()),
    };
    let Ok(()) = self.reveal_tab(&mut tab);
    let previous = std::mem::replace(&mut self.active, tab);

    match disposition {
      PreviousTab::Retain => {
        let Ok(()) = self.background_tab(previous);
      }
      PreviousTab::Close => {}
    }

    self.tab_changed()
  }

  fn take_tab(&mut self, id: u32) -> Result<Option<Tab>, Never> {
    let Ok(found) = TAB_ID
      .position_by_key(&self.background, &id, |tab| tab.id)
      .run(&mut ());
    let position = match found {
      Some(position) => position,
      None => return Ok(None),
    };
    let Ok(index) = console_core_number_conversion::index(position);
    let last = match self.background.pop() {
      Some(tab) => tab,
      None => return Ok(None),
    };

    Ok(Some(match self.background.get_mut(index) {
      Some(slot) => std::mem::replace(slot, last),
      None => last,
    }))
  }

  fn reveal_tab(&mut self, tab: &mut Tab) -> Result<(), Never> {
    let ready = match &tab.connection {
      RendererConnection::Connected(_) => {
        let Ok(content) = content_viewport(self.viewport);
        LocalRenderer::run(tab.request(Request::Resize(content))).and_then(|()| {
          LocalRenderer::run(tab.request(Request::from(TabCommand::Visible(true))))
        })
      }
      RendererConnection::Disconnected => {
        LocalRenderer::run(tab.switch(tab.renderer, &mut self.programs, self.viewport))
      }
    };

    match ready {
      Ok(()) => Ok(()),
      Err(fault) => {
        let Ok(()) = tab.stopped(fault);
        interrupt_download(&mut self.download_notice, tab.id)
      }
    }
  }

  #[must_use]
  fn adjacent_tab(
    &self,
    direction: Direction,
  ) -> core::result::Result<Option<u32>, console_core_never::Never> {
    direction.adjacent(
      &TAB_ID,
      &self.active.id,
      self.background.iter().map(|tab| tab.id),
    )
  }

  fn tab_changed(&mut self) -> Result<(), Never> {
    self.prompt = None;
    self.file_picker = None;
    self.active.page.redraw = Redraw::Requested;
    let Ok(()) = self.toolbar.blur(&self.active.address);
    self.controls()
  }

  fn action(&mut self, action: Action) -> io::Result<Closed> {
    let Ok(download) = self.download_command(&action);

    match download {
      Some(command) => return self.download_action(command),
      None => {}
    }

    let closed = self.apply_action(action)?;

    match closed {
      Closed::Yes => {}
      Closed::No => {
        let Ok(()) = self.controls();
        let Ok(()) = self.dirty_toolbar();
      }
    }

    Ok(closed)
  }

  fn download_command(
    &mut self,
    action: &Action,
  ) -> Result<Option<download_view::Action>, Never> {
    let Ok(visible) = self.download_view.visibility();

    match visible {
      download_view::Visibility::Visible => self.download_overlay(action),
      download_view::Visibility::Hidden => Ok(None),
    }
  }

  fn download_overlay(
    &mut self,
    action: &Action,
  ) -> Result<Option<download_view::Action>, Never> {
    Ok(match action {
      Action::Page(Navigation::History(Direction::Previous))
      | Action::View(PageTool::Downloads) => Some(download_view::Action::Dismiss),
      Action::Page(Navigation::Reload) => Some(download_view::Action::Refresh),
      Action::Window(
        WindowCommand::CloseTab
        | WindowCommand::NewTab(_)
        | WindowCommand::SelectTab(_)
        | WindowCommand::CycleTab(_),
      )
      | Action::Page(Navigation::Open(_))
      | Action::View(PageTool::SettingsChanged) => {
        let Ok(()) = self.close_downloads();
        None
      }
      Action::Pass
      | Action::Handled
      | Action::Edit(_)
      | Action::Window(WindowCommand::Close)
      | Action::Page(
        Navigation::History(Direction::Next) | Navigation::Stop | Navigation::Switch(_),
      )
      | Action::View(PageTool::Reader(_) | PageTool::PageView | PageTool::ReaderText(_)) => None,
    })
  }

  fn apply_action(&mut self, action: Action) -> io::Result<Closed> {
    match action {
      Action::Window(command) => self.window_command(command),
      Action::Page(page) => self.navigate(page).map(|()| Closed::No),
      Action::View(tool) => self.view_tool(tool).map(|()| Closed::No),
      Action::Edit(edit) => {
        let Ok(()) = self.edit_action(edit);
        Ok(Closed::No)
      }
      Action::Pass | Action::Handled => Ok(Closed::No),
    }
  }

  fn window_command(&mut self, command: WindowCommand) -> io::Result<Closed> {
    match command {
      WindowCommand::Close => return Ok(Closed::Yes),
      WindowCommand::CloseTab => return self.close_tab(),
      WindowCommand::NewTab(request) => {
        let result = self.new_tab(request);
        let Ok(()) = self.report_result(result);
      }
      WindowCommand::SelectTab(id) => {
        let Ok(()) = self.select_tab(id, PreviousTab::Retain);
      }
      WindowCommand::CycleTab(direction) => {
        let Ok(()) = self.cycle_tab(direction);
      }
    }

    Ok(Closed::No)
  }

  fn cycle_tab(&mut self, direction: Direction) -> Result<(), Never> {
    let Ok(adjacent) = self.adjacent_tab(direction);

    match adjacent {
      Some(id) => self.select_tab(id, PreviousTab::Retain),
      None => Ok(()),
    }
  }

  fn close_tab(&mut self) -> io::Result<Closed> {
    match self.active.opener {
      Some(_) => {
        LocalRenderer::run(self.request(Request::from(TabCommand::ClosePopup)))?;
        return Ok(Closed::No);
      }
      None => {}
    }

    let Ok(()) = interrupt_download(&mut self.download_notice, self.active.id);
    let Ok(adjacent) = self.adjacent_tab(Direction::Next);

    match adjacent {
      Some(id) => {
        let Ok(()) = self.select_tab(id, PreviousTab::Close);
        Ok(Closed::No)
      }
      None => Ok(Closed::Yes),
    }
  }

  fn view_tool(&mut self, tool: PageTool) -> io::Result<()> {
    let Ok(()) = match tool {
      PageTool::Downloads => self.show_downloads(),
      PageTool::Reader(mode) => return self.enter_reader(mode),
      PageTool::PageView => self.active.hide_reader(),
      PageTool::ReaderText(size) => self.resize_reader(size),
      PageTool::SettingsChanged => {
        self.active.page.redraw = Redraw::Requested;
        Ok(())
      }
    };

    Ok(())
  }

  fn enter_reader(&mut self, mode: Mode) -> io::Result<()> {
    match mode {
      Mode::Desktop => {
        let Ok(font) = crate::reader::desktop_font().run(&mut (LocalPlaces, LocalFiles));
        self.desktop_font = font;
      }
      Mode::Dark => {}
    }

    let Ok(()) = self.toolbar.refresh_palette();
    let result = self.active.read(mode);
    self.handle_worker_result(result)?;
    let Ok(()) = self.toolbar.blur(&self.active.address);
    Ok(())
  }

  fn resize_reader(&mut self, size: TextSize) -> Result<(), Never> {
    let height = self.active.reader_text_size;
    self.active.reader_text_size = match size {
      TextSize::Smaller => height.within_limits_subtract(2).max(14),
      TextSize::Larger => height.within_limits_add(2).min(34),
    };
    self.active.page.redraw = Redraw::Requested;
    Ok(())
  }

  fn edit_action(&mut self, edit: Edit) -> Result<(), Never> {
    match edit {
      Edit::Copy(text) => self.copy(text),
      Edit::Paste => self.paste(),
      Edit::FocusPage => Ok(()),
    }
  }

  fn paste(&mut self) -> Result<(), Never> {
    let text = match crate::clipboard::paste().run(&mut LocalClipboard) {
      Ok(Some(text)) => text,
      Ok(None) => String::new(),
      Err(fault) => {
        console_core_logging::debug!("reading the system clipboard: {}", fault.kind());
        self.clipboard.clone()
      }
    };
    let Ok(()) = match self.download_view.visibility() {
      Ok(download_view::Visibility::Visible) => self.download_view.paste(&text),
      Ok(download_view::Visibility::Hidden) => self.toolbar.text(&text),
    };

    Ok(())
  }

  fn navigate(&mut self, navigation: Navigation) -> io::Result<()> {
    match navigation {
      Navigation::History(direction) => self.history(direction),
      Navigation::Reload => self.reload(),
      Navigation::Stop => LocalRenderer::run(self.request(Request::from(TabCommand::Stop))),
      Navigation::Open(text) => self.submit(&text),
      Navigation::Switch(renderer) => {
        let Ok(()) = self.choose_engine(renderer);
        Ok(())
      }
    }
  }

  fn choose_engine(&mut self, renderer: Renderer) -> Result<(), Never> {
    match (self.active.renderer == renderer, &self.active.connection) {
      (true, RendererConnection::Connected(_)) => Ok(()),
      (false, _) | (true, RendererConnection::Disconnected) => {
        let result = self.switch(renderer);
        self.report_result(result)
      }
    }
  }

  fn history(&mut self, direction: Direction) -> io::Result<()> {
    let Ok(()) = self.active.leave_page();
    let command = match direction {
      Direction::Previous => TabCommand::Back,
      Direction::Next => TabCommand::Forward,
    };

    LocalRenderer::run(self.request(Request::from(command)))
  }

  fn reload(&mut self) -> io::Result<()> {
    let Ok(()) = self.active.leave_page();

    match &self.active.connection {
      RendererConnection::Connected(_) => LocalRenderer::run(self.request(Request::Reload)),
      RendererConnection::Disconnected => {
        let result = self.switch(self.active.renderer);
        let Ok(()) = self.report_result(result);
        Ok(())
      }
    }
  }

  fn report_result(&mut self, result: io::Result<()>) -> Result<(), Never> {
    match result {
      Ok(()) => Ok(()),
      Err(fault) => self.report_action(fault),
    }
  }

  fn report_action(&mut self, fault: io::Error) -> Result<(), Never> {
    console_core_logging::warn!("browser action failed: {fault}");
    self.active.title = fault.to_string();

    Ok(())
  }

  fn show_downloads(&mut self) -> Result<(), Never> {
    let Ok(()) = self.toolbar.dismiss_settings();
    let Ok(()) = self.toolbar.blur(&self.active.address);
    let Ok(()) = self.toolbar.downloads_open(DownloadsPanel::Open);
    let Ok(()) = self.download_view.open();
    self.refresh_downloads()
  }

  fn close_downloads(&mut self) -> Result<(), Never> {
    let Ok(()) = self.toolbar.downloads_open(DownloadsPanel::Closed);
    let Ok(()) = self.dirty_toolbar();
    let Ok(()) = self.download_view.close();
    self.active.page.redraw = Redraw::Requested;

    Ok(())
  }

  fn refresh_downloads(&mut self) -> Result<(), Never> {
    let Ok(request) = self.download_ids.request();
    self.advance_download_refresh(request)
  }

  fn advance_download_refresh(
    &mut self,
    request: refresh::Request<io::Result<download_catalogue::Catalogue>>,
  ) -> Result<(), Never> {
    let Ok(turn) = DownloadRefresh::transition(self.download_refresh, request);
    self.download_refresh = turn.state;

    for effect in turn.effects {
      match effect {
        refresh::Effect::Read(id, _) => {
          let Ok(()) = self.start_download_scan(id);
        }
        refresh::Effect::Publish(_, Ok(catalogue)) => {
          let Ok(replace) = self.download_view.replace(catalogue);

          replace
        }
        refresh::Effect::Publish(_, Err(fault)) => {
          console_core_logging::warn!("reading browser download catalogue: {fault}");
          let Ok(()) = self.download_view.report("Couldn’t refresh downloads");
        }
      }
    }

    Ok(())
  }

  fn start_download_scan(&mut self, id: refresh::ReadId) -> Result<(), Never> {
    let result = match &self.download_scanner {
      Some(scanner) => run_shared(Scanner::refresh(id), scanner),
      None => self.install_scanner(id),
    };

    match result {
      Ok(()) => self.download_view.begin(),
      Err(fault) => {
        console_core_logging::warn!("starting download catalogue refresh: {fault}");
        let Ok(recovered) =
          DownloadRefresh::transition(self.download_refresh, refresh::Request::Rejected(id));
        self.download_refresh = recovered.state;
        self.disconnect_download_scanner()
      }
    }
  }

  fn disconnect_download_scanner(&mut self) -> Result<(), Never> {
    self.download_scanner = None;
    match self.download_view.file_busy() {
      Ok(FileProgress::Idle) => {}
      Ok(FileProgress::Working) => {
        let Ok(()) = self.download_view.file_finished(Some("Couldn’t confirm the file action"));
      }
    }
    self.download_view.report("Couldn’t refresh downloads")
  }

  fn install_scanner(&mut self, id: refresh::ReadId) -> io::Result<()> {
    let scanner = started_scanner(id)?;
    self.download_scanner = Some(scanner);
    Ok(())
  }

  fn receive_downloads(&mut self) -> Result<(), Never> {
    let scanner = match self.download_scanner.as_mut() {
      Some(scanner) => scanner,
      None => return Ok(()),
    };
    let Ok(changed) = Scanner::changed().run(scanner);
    let Ok(update) = run_shared(Scanner::result(), scanner);
    let Ok(()) = self.refresh_after_update(changed, update.as_ref());

    match update {
      Some(download_catalogue::Update::Catalogue(id, result)) => {
        self.advance_download_refresh(refresh::Request::Completed(id, result))
      }
      Some(download_catalogue::Update::NotificationFailed(fault)) => {
        console_core_logging::warn!("receiving browser download catalogue: {fault}");
        let Ok(initial) = DownloadRefresh::initial_transition(&download_refresh::POLICY, None);
        self.download_refresh = initial.state;
        self.disconnect_download_scanner()
      }
      Some(download_catalogue::Update::File { id, action, result }) => {
        let Ok(message) = file_action_message(&id, action, result);
        self.download_view.file_finished(message)
      }
      None => Ok(()),
    }
  }

  fn refresh_after_update(
    &mut self,
    changed: WatchChange,
    update: Option<&download_catalogue::Update>,
  ) -> Result<(), Never> {
    let Ok(visible) = self.download_view.visibility();

    match (update, changed, visible) {
      (Some(download_catalogue::Update::NotificationFailed(_)), _, _) => Ok(()),
      (
        Some(download_catalogue::Update::File {
          action: FileAction::Trash,
          result: Ok(()),
          ..
        }),
        _,
        _,
      )
      | (_, WatchChange::Pending, download_view::Visibility::Visible) => self.refresh_downloads(),
      (_, WatchChange::Unchanged, _)
      | (_, WatchChange::Pending, download_view::Visibility::Hidden) => Ok(()),
    }
  }

  fn queue_file_action(&mut self, id: downloads::Id, action: FileAction) -> Result<(), Never> {
    match self.download_view.file_busy() {
      Ok(FileProgress::Working) => return Ok(()),
      Ok(FileProgress::Idle) => {}
    }

    let result = self
      .download_scanner
      .as_ref()
      .ok_or_else(|| io::Error::other("the download catalogue is unavailable"))
      .and_then(|scanner| run_shared(Scanner::file_action(id, action), scanner));

    match result {
      Ok(()) => self.download_view.file_started(action),
      Err(fault) => self.file_start_failed(fault),
    }
  }

  fn file_start_failed(&mut self, fault: io::Error) -> Result<(), Never> {
    let message = match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      std::cmp::Ordering::Equal => "Downloads are busy. Try again.",
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        console_core_logging::warn!("starting download file action: {fault}");
        "Couldn’t start this file action"
      }
    };
    self.download_view.file_finished(Some(message))
  }

  fn download_action(&mut self, action: download_view::Action) -> io::Result<Closed> {
    let Ok(()) = match action {
      download_view::Action::Handled => Ok(()),
      download_view::Action::Dismiss => self.close_downloads(),
      download_view::Action::Refresh => self.refresh_downloads(),
      download_view::Action::File {
        id,
        action: command,
      } => self.queue_file_action(id, command),
      download_view::Action::Open(target) => self.open_download(target),
    };

    Ok(Closed::No)
  }

  fn open_download(&mut self, target: download_view::Target) -> Result<(), Never> {
    let item = match &target {
      download_view::Target::Folder => downloads::LocalDownloads::run(downloads::folder()),
      download_view::Target::File(id) => {
        return self.queue_file_action(id.clone(), FileAction::Reveal);
      }
    };

    match item.and_then(|path| LocalDownloadActions::run(open_in_desktop(path))) {
      Ok(()) => Ok(()),
      Err(fault) => self.download_failed(target, fault),
    }
  }

  fn download_failed(
    &mut self,
    target: download_view::Target,
    fault: io::Error,
  ) -> Result<(), Never> {
    let message = match target {
      download_view::Target::Folder => {
        console_core_logging::warn!("could not open the downloads folder: {fault}");
        "Couldn’t open the downloads folder"
      }
      download_view::Target::File(id) => {
        let Ok(id_text) = id.as_str();
        console_core_logging::warn!("opening download {id_text}: {fault}");
        let Ok(problem) = download_open_error(fault.kind());
        problem
      }
    };
    self.download_view.report(message)
  }

  fn open(&mut self, typed: &str) -> io::Result<()> {
    let Ok(address) = resolve(typed);

    match address {
      Some(destination) => self.open_address(destination),
      None => {
        self.active.title = "Enter a web address or search term".to_owned();
        Ok(())
      }
    }
  }

  fn open_address(&mut self, address: String) -> io::Result<()> {
    let Ok(local) = console_operating_system_file_uniform_resource_locators::path(&address);
    let destination = match (local, &self.active.connection) {
      (Some(path), RendererConnection::Connected(worker)) => worker.share(&path)?,
      (selection, RendererConnection::Disconnected) => {
        self.active.local_selection = selection;
        address
      }
      (None, RendererConnection::Connected(_)) => address,
    };
    let Ok(()) = self.active.leave_page();
    let Ok(()) = self.active.clear_blank_page(&destination);
    let Ok(()) = self.toolbar.blur(&destination);
    self.active.address = destination;
    self.load_address()
  }

  fn load_address(&mut self) -> io::Result<()> {
    match &self.active.connection {
      RendererConnection::Connected(_) => {
        LocalRenderer::run(self.request(Request::Open(self.active.address.clone())))
      }
      RendererConnection::Disconnected => self.reload(),
    }
  }

  fn submit(&mut self, text: &str) -> io::Result<()> {
    let pending = self.prompt.take();
    let Ok(mode) = self.toolbar.entry_mode();

    match (mode, pending) {
      (EntryMode::Address, Some(Prompt::Upload(_))) => {
        let Ok(()) = self.active.cancel_chooser();
        Ok(())
      }
      (EntryMode::Address, Some(Prompt::Find) | None) => self.open(text),
      (EntryMode::Prompt, None) => Ok(()),
      (EntryMode::Prompt, Some(Prompt::Find)) => {
        self.active.find = text.to_owned();
        let Ok(()) = self.toolbar.blur(&self.active.address);
        self.find(Direction::Next)
      }
      (EntryMode::Prompt, Some(Prompt::Upload(ticket))) => {
        let Ok(path) = Self::upload_path(text);
        self.drive_chooser(chooser::Request::Reply(ticket, chooser::Reply::Typed(path)))
      }
    }
  }

  fn upload_path(text: &str) -> Result<Option<PathBuf>, Never> {
    let path = Path::new(text);

    match LocalAddress::from(path) {
      LocalAddress::Absolute => return Ok(Some(path.to_owned())),
      LocalAddress::Relative => {}
    }

    let address = text.trim();
    let Ok(file) = engines::Scheme::File.suffix(address);
    let local = file.and_then(|rest| {
      let Ok(local) = crate::session::local_file(rest);
      local
    });
    let decoded = local.and_then(|_| {
      let Ok(decoded) = console_operating_system_file_uniform_resource_locators::path(address);
      decoded
    });
    Ok(
      decoded.and_then(|candidate| match LocalAddress::from(candidate.as_path()) {
        LocalAddress::Absolute => Some(candidate),
        LocalAddress::Relative => None,
      }),
    )
  }

  fn upload_prompt(&mut self, ticket: Ticket, placeholder: &'static str) -> Result<(), Never> {
    self.prompt = Some(Prompt::Upload(ticket));
    let Ok(()) = self.toolbar.prompt(TextPrompt {
      placeholder,
      value: "",
    });
    self.dirty_toolbar()
  }

  fn choose(
    &mut self,
    ticket: Ticket,
    choice: io::Result<file_picker::Choice>,
  ) -> io::Result<Closed> {
    self.active.page.redraw = Redraw::Requested;

    match choice {
      Err(fault) => {
        let Ok(()) = self.report_action(fault);
      }
      Ok(completed) => {
        self.drive_chooser(chooser::Request::Picked(ticket, completed))?;
        let Ok(()) = self.sync_chooser();
      }
    }

    Ok(Closed::No)
  }

  #[doc = "Open can prompt. Prepare can prompt or send. Each chain takes at most two transitions."]
  fn drive_chooser(&mut self, mut request: chooser::Request) -> io::Result<()> {
    let mut staged = None;

    for _ in 0..2 {
      let Ok(work) = self.active.chooser.advance(request);
      let reply = self.run_chooser_work(work, &mut staged)?;
      request = match reply {
        Some(next) => next,
        None => return Ok(()),
      };
    }

    Err(invalid("unexpected file chooser transition"))
  }

  fn run_chooser_work(
    &mut self,
    work: Option<Work>,
    staged: &mut Option<Staged>,
  ) -> io::Result<Option<chooser::Request>> {
    match work {
      None => Ok(None),
      Some(Work::Open(ticket)) => self.show_picker(ticket),
      Some(Work::Prompt(ticket, placeholder)) => {
        let Ok(()) = self.upload_prompt(ticket, placeholder);
        Ok(None)
      }
      Some(Work::Prepare(ticket, path)) => {
        let Ok(reply) = self.stage_upload(&path, staged);
        Ok(Some(chooser::Request::Reply(ticket, reply)))
      }
      Some(Work::Upload(chooser)) => self.deliver_upload(chooser, staged.take()).map(|()| None),
    }
  }

  fn show_picker(&mut self, ticket: Ticket) -> io::Result<Option<chooser::Request>> {
    Ok(match self.open_picker(ticket) {
      Ok(()) => None,
      Err(fault) => {
        console_core_logging::debug!("opening file chooser: {fault}");
        Some(chooser::Request::Picked(
          ticket,
          file_picker::Choice::PathEntry,
        ))
      }
    })
  }

  fn stage_upload(
    &mut self,
    path: &Path,
    staged: &mut Option<Staged>,
  ) -> Result<chooser::Reply, Never> {
    Ok(match self.prepare_upload(path) {
      Ok(copy) => {
        *staged = Some(copy);
        chooser::Reply::Prepared
      }
      Err(fault) => {
        console_core_logging::debug!("upload selection unavailable: {}", fault.kind());
        chooser::Reply::Failed
      }
    })
  }

  fn prepare_upload(&mut self, path: &Path) -> io::Result<Staged> {
    let Ok(()) = self.toolbar.blur(&self.active.address);
    let Ok(()) = self.dirty_toolbar();
    let Ok(connection) = self.active.connection.worker();
    let worker = match connection {
      Some(worker) => worker,
      None => {
        let Ok(()) = self.active.cancel_chooser();
        return Err(io::Error::from(io::ErrorKind::NotConnected));
      }
    };
    LocalTemporaryDirectories::run(worker.stage(path))
  }

  fn deliver_upload(&mut self, chooser: u64, staged: Option<Staged>) -> io::Result<()> {
    let copy = staged.ok_or_else(|| invalid("upload without a prepared file"))?;
    let Ok(connection) = self.active.connection.worker();
    let worker = connection.ok_or(io::ErrorKind::NotConnected)?;
    let sent = copy.deliver(|location| {
      let command = Request::Command(PageCommand::Upload { chooser, location });
      LocalRenderer::run(worker.request(&command))
    });
    self.handle_worker_result(sent)
  }

  fn find(&mut self, direction: Direction) -> io::Result<()> {
    match self.active.find.as_str() {
      "" => {}
      query => {
        let search = match direction {
          Direction::Next => FindDirection::Next,
          Direction::Previous => FindDirection::Previous,
        };
        LocalRenderer::run(self.request(Request::Command(PageCommand::Find {
          text: query.to_owned(),
          direction: search,
        })))?;
      }
    }

    Ok(())
  }

  fn copy(&mut self, text: String) -> core::result::Result<(), console_core_never::Never> {
    {
      match crate::clipboard::copy(&text).run(&mut LocalClipboard) {
        Err(fault) => {
          console_core_logging::debug!("writing the system clipboard: {}", fault.kind());
        }
        ::core::result::Result::Ok(_) => {}
      }

      self.clipboard = text;
    };

    Ok(())
  }

  fn perform_edit(&mut self, effect: menu::Effect) -> io::Result<Closed> {
    let Ok(()) = self.dirty_toolbar();

    match effect {
      menu::Effect::Redraw => Ok(Closed::No),
      menu::Effect::CopyAll
      | menu::Effect::Cut
      | menu::Effect::Copy
      | menu::Effect::Paste
      | menu::Effect::Edit(_) => {
        let Ok(action) = match self.download_view.visibility() {
          Ok(download_view::Visibility::Visible) => self.download_view.menu_action(effect),
          Ok(download_view::Visibility::Hidden) => self.toolbar.menu_action(effect),
        };
        self.action(action)
      }
    }
  }

  fn edit_menu_place(&self) -> Result<Option<Point<i32>>, Never> {
    match (
      &self.file_picker,
      self.toolbar.settings_visibility(),
      self.download_view.visibility(),
    ) {
      (Some(_), _, _) | (_, Ok(settings::Visibility::Visible), _) => Ok(None),
      (_, _, Ok(download_view::Visibility::Hidden)) => self.toolbar.menu_place(),
      (_, _, Ok(download_view::Visibility::Visible)) => {
        let Ok(place) = self.download_view.menu_place();
        let Ok(top) = console_core_number_conversion::fitted::<_, i32>(toolbar::HEIGHT);
        Ok(place.map(|at| Point {
          x: at.x,
          y: at.y.within_limits_add(top),
        }))
      }
    }
  }

  fn context_press(&mut self, at: Point<i32>, room: Size<u32>) -> Result<(), Never> {
    match (&self.file_picker, self.toolbar.settings_visibility()) {
      (Some(_), _) | (_, Ok(settings::Visibility::Visible)) => return Ok(()),
      (None, Ok(settings::Visibility::Hidden)) => {}
    }

    let Ok(address) = self.toolbar.context_address(at);
    let Ok(target) = match (address, self.download_view.visibility()) {
      (Some(()), Ok(download_view::Visibility::Visible)) => {
        let Ok(()) = self.close_downloads();
        Ok(Some(()))
      }
      (None, Ok(download_view::Visibility::Visible)) => {
        let Ok(top) = console_core_number_conversion::fitted::<_, i32>(toolbar::HEIGHT);
        self.download_view.context_search(Point {
          x: at.x,
          y: at.y.within_limits_subtract(top),
        })
      }
      (_, Ok(download_view::Visibility::Hidden)) => Ok(address),
    };
    let Ok(()) = self.toolbar.edit_menu.context(target.map(|_| (at, room)));
    self.dirty_toolbar()
  }

  fn physical_keyboard(&mut self, press: PhysicalKeyPress) -> io::Result<Closed> {
    let Ok(place) = self.edit_menu_place();
    let Ok(room) = self.surface.logical();
    let Ok(command) = self
      .toolbar
      .edit_menu
      .focused_key(press.translated, place.zip(room));

    match command {
      Some(effect) => self.perform_edit(effect),
      None => self.keyboard(press),
    }
  }

  fn physical_shortcut(&mut self, press: PhysicalKeyPress) -> io::Result<Closed> {
    let Ok(shortcut) = self.toolbar.tab_shortcut(&self.shortcuts.tabs, press);

    match shortcut {
      Some(command) => self.tab_command(command),
      None => self.browsing_shortcut(press),
    }
  }

  fn tab_command(&mut self, command: tabs::Command) -> io::Result<Closed> {
    let Ok(visible) = self.download_view.visibility();

    match (visible, command) {
      (download_view::Visibility::Visible, tabs::Command::Close) => {
        return self.download_action(download_view::Action::Dismiss);
      }
      (download_view::Visibility::Visible, _) => {
        let Ok(()) = self.close_downloads();
      }
      (download_view::Visibility::Hidden, _) => {}
    }

    self.apply_tab_command(command)
  }

  fn apply_tab_command(&mut self, command: tabs::Command) -> io::Result<Closed> {
    let Ok(action) = self.toolbar.tab_command(command);
    let closed = self.action(action)?;

    match command {
      tabs::Command::FocusNext | tabs::Command::FocusPrevious => {
        let Ok(()) = self.toolbar.focus();
      }
      tabs::Command::New
      | tabs::Command::Private
      | tabs::Command::Close
      | tabs::Command::Next
      | tabs::Command::Previous => {}
    }

    Ok(closed)
  }

  fn keyboard(&mut self, physical: PhysicalKeyPress) -> io::Result<Closed> {
    match &mut self.file_picker {
      Some(picker) => {
        let Ok(ticket) = picker.ticket();
        let Ok(action) = self.shortcuts.picker(physical);
        let choice = match action {
          Some(command) => LocalFiles::run(picker.apply(command, self.viewport.height)),
          None => return Ok(Closed::No),
        };

        self.choose(ticket, choice)
      }
      None => self.physical_shortcut(physical),
    }
  }

  fn browsing_context(&self) -> Result<browsing::Context, Never> {
    let Ok(downloads) = self.download_view.visibility();
    let Ok(settings) = self.toolbar.settings_visibility();
    let Ok(entry) = self.toolbar.entry_mode();

    Ok(match (downloads, settings, entry) {
      (download_view::Visibility::Visible, _, _) => browsing::Context::Downloads,
      (_, settings::Visibility::Visible, _) => browsing::Context::Settings,
      (_, _, EntryMode::Prompt) => browsing::Context::Prompt,
      (_, _, EntryMode::Address) => browsing::Context::Page,
    })
  }

  fn browsing_shortcut(&mut self, press: PhysicalKeyPress) -> io::Result<Closed> {
    let Ok(context) = self.browsing_context();
    let Ok(command) = self.shortcuts.command(press, context);

    let Ok(reader) = self.active.page.reader_mode();

    match (command, reader) {
      (Some(browsing::Command::Navigate(action)), _) => self.navigation_command(action),
      (Some(browsing::Command::Find(search)), _) => self.search_command(search),
      (Some(browsing::Command::Scale(zoom)), None) => self.zoom(zoom),
      (Some(browsing::Command::Scale(_)), Some(_)) | (None, _) => self.window_key(press),
    }
  }

  fn navigation_command(&mut self, navigation: browsing::Navigation) -> io::Result<Closed> {
    let Ok(context) = self.browsing_context();

    match (navigation, context) {
      (browsing::Navigation::Location, browsing::Context::Downloads) => {
        let Ok(()) = self.close_downloads();
      }
      (browsing::Navigation::Location, browsing::Context::Prompt) => {
        let Ok(()) = self.toolbar.blur(&self.active.address);
        let Ok(()) = self.active.cancel_chooser();
        self.prompt = None;
      }
      _ => {}
    }

    let Ok(action) = self.toolbar.navigation(navigation);
    self.action(action)
  }

  fn window_key(&mut self, physical: PhysicalKeyPress) -> io::Result<Closed> {
    let Ok(downloads) = self.download_view.visibility();

    match downloads {
      download_view::Visibility::Visible => {
        let Ok(target) = self.download_view.target();
        let Ok(input) = self.shortcuts.window_input(physical, target);
        self.download_input(input)
      }
      download_view::Visibility::Hidden => {
        let Ok(target) = self.toolbar.target();
        let Ok(input) = self.shortcuts.window_input(physical, target);
        let Ok(action) = self.toolbar.input(input, &self.active.address);

        match action {
          Action::Pass => self.page_keyboard(physical),
          handled @ (Action::Handled
          | Action::Window(_)
          | Action::Page(_)
          | Action::View(_)
          | Action::Edit(_)) => self.action(handled),
        }
      }
    }
  }

  fn download_input(&mut self, input: browsing::WindowInput) -> io::Result<Closed> {
    use browsing::WindowInput;
    let Ok(shortcut) = match input {
      WindowInput::Edit(press) => menu::Effect::shortcut(press),
      WindowInput::Tool(_)
      | WindowInput::Control(_)
      | WindowInput::Ignore
      | WindowInput::Pass => Ok(None),
    };

    match shortcut {
      Some(effect) => self.perform_edit(effect),
      None => {
        let Ok(action) = self.download_view.input(input);
        self.download_action(action)
      }
    }
  }

  fn search_command(&mut self, search: browsing::Search) -> io::Result<Closed> {
    match search {
      browsing::Search::Open => {
        let Ok(()) = self.active.hide_reader();
        self.active.find_status = FindStatus::Unreported;
        let Ok(()) = self.active.cancel_chooser();
        self.prompt = Some(Prompt::Find);
        let Ok(()) = self.toolbar.prompt(TextPrompt {
          placeholder: "Find in page",
          value: &self.active.find,
        });
        let Ok(()) = self.dirty_toolbar();
      }
      browsing::Search::Next => self.find(Direction::Next)?,
      browsing::Search::Previous => self.find(Direction::Previous)?,
    }

    Ok(Closed::No)
  }

  fn zoom(&mut self, change: browsing::Zoom) -> io::Result<Closed> {
    self.active.zoom = match change {
      browsing::Zoom::Out => self.active.zoom.within_limits_subtract(10).max(50),
      browsing::Zoom::In => self.active.zoom.within_limits_add(10).min(200),
      browsing::Zoom::Reset => 100,
    };

    LocalRenderer::run(self.request(Request::Command(PageCommand::Zoom(self.active.zoom))))
      .map(|()| Closed::No)
  }

  fn page_keyboard(&mut self, press: PhysicalKeyPress) -> io::Result<Closed> {
    let Ok(reader) = self.active.page.reader.entry_mut();

    match reader {
      SlotEntry::Vacant(Reader::Open { article, .. }) => {
        let Ok(command) = self.shortcuts.reader(press);
        let action = match command {
          Some(navigation) => navigation,
          None => return Ok(Closed::No),
        };
        let Ok(()) = article.navigate(action, self.viewport.height);
        self.active.page.redraw = Redraw::Requested;
      }
      SlotEntry::Occupied(_) => {}
      SlotEntry::Vacant(Reader::Hidden) => {
        return self
          .renderer_keyboard(press.translated)
          .map(|()| Closed::No);
      }
    }

    Ok(Closed::No)
  }

  fn renderer_keyboard(&mut self, press: KeyPress) -> io::Result<()> {
    use browsing::PagePress;
    let Ok(action) = PagePress::from_key(press);
    let input = match action {
      PagePress::Paste => return self.paste_to_page(),
      PagePress::Copy => return self.copy_from_page(),
      PagePress::Ignore => return Ok(()),
      PagePress::Text(text) => PageInput::Text(text.to_string()),
      PagePress::Key(key) => {
        let Ok(symbol) = page_key(key);

        match symbol {
          Some(name) => PageInput::Key(name.to_owned()),
          None => return Ok(()),
        }
      }
    };
    LocalRenderer::run(self.request(Request::Input(input)))
  }

  fn paste_to_page(&mut self) -> io::Result<()> {
    match crate::clipboard::paste().run(&mut LocalClipboard) {
      Ok(Some(text)) => LocalRenderer::run(self.request(Request::Input(PageInput::Paste(text)))),
      Ok(None) => Ok(()),
      Err(fault) => {
        console_core_logging::debug!("reading the system clipboard: {}", fault.kind());
        Ok(())
      }
    }
  }

  fn copy_from_page(&mut self) -> io::Result<()> {
    let sent = self.active.request_text(TextTool::Selection);
    self.handle_worker_result(sent)
  }

  fn pointer(&mut self, pointer: PointerEvent) -> io::Result<Closed> {
    match &mut self.file_picker {
      Some(picker) => {
        let Ok(ticket) = picker.ticket();

        match picker_pointer(picker, self.viewport.height, pointer) {
          Ok(PickerPointer::Interacted(choice)) => self.choose(ticket, Ok(choice)),
          Ok(PickerPointer::Ignored) => Ok(Closed::No),
          Err(fault) => self.choose(ticket, Err(fault)),
        }
      }
      None => self.window_pointer(pointer),
    }
  }

  fn window_pointer(&mut self, pointer: PointerEvent) -> io::Result<Closed> {
    let Ok(edit) = self.toolbar.edit_menu.is_open();

    match (edit, pointer) {
      (Some(()), PointerEvent::Down { at: (x, y) }) => {
        let Ok(at) = toolbar_point(Point { x, y });
        let Ok(input) = self.toolbar.edit_menu.click(at);

        match input {
          Some(action) => self.perform_edit(action),
          None => self.press(Point { x, y }),
        }
      }
      (Some(()), _) => Ok(Closed::No),
      (None, _) => self.content_pointer(pointer),
    }
  }

  fn content_pointer(&mut self, pointer: PointerEvent) -> io::Result<Closed> {
    match pointer {
      PointerEvent::Down { at: (x, y) } => self.press(Point { x, y }),
      PointerEvent::Scrolled { by } => self.scroll(LogicalPixels(by)),
      PointerEvent::Moved { .. }
      | PointerEvent::Cancelled
      | PointerEvent::Left
      | PointerEvent::Pinched { .. }
      | PointerEvent::Up => Ok(Closed::No),
    }
  }

  fn press(&mut self, point: Point<f64>) -> io::Result<Closed> {
    let Ok(downloads) = self.download_view.visibility();
    let Ok(settings) = self.toolbar.settings_visibility();

    match (ClickRegion::from(point), settings, downloads) {
      (ClickRegion::Toolbar, _, _) | (_, settings::Visibility::Visible, _) => {
        self.press_toolbar(point)
      }
      (ClickRegion::Page, settings::Visibility::Hidden, download_view::Visibility::Visible) => {
        let Ok(at) = toolbar_point(Point {
          x: point.x,
          y: point.y - f64::from(toolbar::HEIGHT),
        });
        let Ok(action) = self.download_view.click(at);
        self.download_action(action)
      }
      (ClickRegion::Page, settings::Visibility::Hidden, download_view::Visibility::Hidden) => {
        self.press_page(point)
      }
    }
  }

  fn scroll(&mut self, by: LogicalPixels) -> io::Result<Closed> {
    let Ok(downloads) = self.download_view.visibility();
    let Ok(settings) = self.toolbar.settings_visibility();

    match (downloads, settings) {
      (_, settings::Visibility::Visible) => {}
      (download_view::Visibility::Visible, settings::Visibility::Hidden) => {
        let Ok(()) = self.download_view.scroll(by);
      }
      (download_view::Visibility::Hidden, settings::Visibility::Hidden) => {
        self.scroll_page(by)?
      }
    }

    Ok(Closed::No)
  }

  fn scroll_page(&mut self, by: LogicalPixels) -> io::Result<()> {
    let Ok(reader) = self.active.page.reader.entry_mut();

    match reader {
      SlotEntry::Vacant(Reader::Open { article, .. }) => {
        let Ok(()) = article.scroll(by, self.viewport.height);
        self.active.page.redraw = Redraw::Requested;
        Ok(())
      }
      SlotEntry::Occupied(_) => Ok(()),
      SlotEntry::Vacant(Reader::Hidden) => LocalRenderer::run(
        self.request(Request::Input(PageInput::Scroll(Point { x: 0.0, y: by.0 }))),
      ),
    }
  }

  fn press_page(&mut self, at: Point<f64>) -> io::Result<Closed> {
    let Ok(()) = self.toolbar.blur(&self.active.address);
    let Ok(()) = self.dirty_toolbar();

    let Ok(reader) = self.active.page.reader_mode();

    match reader {
      None => {}
      Some(Mode::Dark | Mode::Desktop) => return Ok(Closed::No),
    }

    let Ok(mapped) = page_position(self.viewport, at);

    match mapped {
      Some(position) => {
        LocalRenderer::run(self.request(Request::Input(PageInput::Click(position))))?;
      }
      None => {}
    }

    Ok(Closed::No)
  }

  fn press_toolbar(&mut self, at: Point<f64>) -> io::Result<Closed> {
    let Ok(point) = toolbar_point(at);
    let Ok(action) = self.toolbar.tap(point, &self.active.address);

    match action {
      Action::Pass => {
        let Ok(()) = self.surface.move_window();

        Ok(Closed::No)
      }
      remaining @ (Action::Handled
      | Action::Page(_)
      | Action::Window(_)
      | Action::View(_)
      | Action::Edit(_)) => self.action(remaining),
    }
  }

  fn hover_toolbar(&mut self, at: Option<Point<i32>>) -> Result<(), Never> {
    let Ok(hover) = self.toolbar.hover(at);

    match hover {
      ToolbarChange::Different => self.dirty_toolbar(),
      ToolbarChange::Unchanged => Ok(()),
    }
  }

  fn toolbar_frame(&self, room: Size<u32>) -> Result<Option<(Frame, FrameLayout)>, Never> {
    let Ok(scale) = self.surface.scale();
    let points = Size {
      width: room.width,
      height: room.height.min(toolbar::HEIGHT),
    };
    let Ok(device) = scale.device(points);
    let frame = Frame { points, device };
    let layout = match FrameLayout::rgba(device) {
      Ok(layout) => layout,
      Err(fault) => {
        console_core_logging::debug!(
          "browser toolbar waiting for a drawable viewport: {fault:?}"
        );

        return Ok(None);
      }
    };
    Ok(Some((frame, layout)))
  }

  fn refresh(&mut self) -> Result<(), Box<dyn Error>> {
    let Ok(logical) = self.surface.logical();
    let window = match logical {
      Some(size) => size,
      None => return Ok(()),
    };
    let Ok(pointer) = self.surface.pointer_pixel();
    let hover = match self.file_picker {
      Some(_) => None,
      None => pointer,
    };
    let Ok(()) = self.hover_toolbar(hover);
    let Ok(layout) = PageLayout::new(window);
    self.resize(layout.viewport)?;
    let Ok(()) = self.prepare_reader();
    self.paint_window(layout)?;
    let Ok(cursor) = self.toolbar.pointer_cursor();
    let Ok(()) = self.surface.set_pointer_cursor(cursor);
    Ok(())
  }

  fn resize(&mut self, viewport: Size<u32>) -> io::Result<()> {
    let Ok(change) = viewport_change(self.viewport, viewport);

    match change {
      ViewportChange::Unchanged => return Ok(()),
      ViewportChange::Refit => {}
      ViewportChange::Resize(content) => {
        LocalRenderer::run(self.request(Request::Resize(content)))?;
      }
    }

    self.viewport = viewport;
    self.active.page.redraw = Redraw::Requested;
    let Ok(()) = self.dirty_toolbar();
    Ok(())
  }

  fn prepare_reader(&mut self) -> Result<(), Never> {
    let Ok(reader) = self.active.page.reader.entry_mut();

    match reader {
      SlotEntry::Vacant(Reader::Open { mode, article }) => {
        let (family, size) = match mode {
          Mode::Dark => (console_core_fonts::SERIF, self.active.reader_text_size),
          Mode::Desktop => (self.desktop_font.family.as_str(), self.desktop_font.height),
        };

        article.prepare(self.viewport, family, size)
      }
      SlotEntry::Vacant(Reader::Hidden) | SlotEntry::Occupied(_) => Ok(()),
    }
  }

  fn paint_window(&mut self, layout: PageLayout) -> Result<(), Box<dyn Error>> {
    let Ok(bar_frame) = self.toolbar_frame(layout.entire);
    let (frame, buffer) = match bar_frame {
      Some(ready) => ready,
      None => return Ok(()),
    };
    self.paint_frame(layout, frame, buffer)
  }

  fn paint_frame(
    &mut self,
    layout: PageLayout,
    frame: Frame,
    buffer: FrameLayout,
  ) -> Result<(), Box<dyn Error>> {
    let Ok(repaint) = self.repaint(layout, frame);

    match (repaint.toolbar, repaint.page) {
      (Redraw::Current, Redraw::Current) => return Ok(()),
      (Redraw::Requested, _) => {
        self.bar.paint(&mut self.toolbar, frame, buffer)?;
        let Ok(()) = self.toolbar_text_input();
      }
      (Redraw::Current, Redraw::Requested) => {}
    }

    self.repaint_window(&repaint, layout)
  }

  fn repaint(&self, layout: PageLayout, frame: Frame) -> Result<presentation::Repaint, Never> {
    let Ok(geometry) = self.bar.geometry(frame);
    let Ok(downloads) = self.download_view.visibility();
    let content = match downloads {
      download_view::Visibility::Visible => {
        let Ok(drawing) = self.download_view.drawing();
        drawing
      }
      download_view::Visibility::Hidden => self.active.page.redraw,
    };
    let Ok(layers) = self.layers(downloads);
    let Ok(toolbar) = self.bar.redraw.including(geometry);
    let Ok(page) = content.including(geometry);
    Ok(presentation::Repaint {
      before: self.backdrop,
      geometry: presentation::Geometry {
        window: layout.entire,
        toolbar: frame,
      },
      layers,
      toolbar,
      page,
    })
  }

  fn layers(&self, downloads: download_view::Visibility) -> Result<presentation::Layers, Never> {
    let Ok(support) = self.surface.layer_support();
    let Ok(menu) = self.toolbar.edit_menu.is_open();
    let Ok(settings) = self.toolbar.settings_visibility();

    Ok(
      match (support, &self.file_picker, menu, downloads, settings) {
        (
          LayerSupport::Available,
          None,
          None,
          download_view::Visibility::Hidden,
          settings::Visibility::Hidden,
        ) => presentation::Layers::Available,
        _ => presentation::Layers::Combined,
      },
    )
  }

  fn repaint_window(
    &mut self,
    repaint: &presentation::Repaint,
    layout: PageLayout,
  ) -> Result<(), Box<dyn Error>> {
    let Ok(colors) = self.toolbar.reader_colors();
    let backdrop = Presentation::paint(repaint, self, |browser, effect| {
      browser.present(effect, layout, colors)
    })?;
    self.backdrop = backdrop;

    match self.download_view.visibility() {
      Ok(download_view::Visibility::Visible) => {}
      Ok(download_view::Visibility::Hidden) => self.active.page.redraw = Redraw::Current,
    }

    Ok(())
  }

  fn present(
    &mut self,
    effect: presentation::Effect,
    layout: PageLayout,
    colors: ReaderColors,
  ) -> Result<Visible, Box<dyn Error>> {
    let bar = self
      .bar
      .visible
      .as_ref()
      .ok_or_else(|| invalid("missing browser toolbar"))?;

    match effect {
      presentation::Effect::DrawPageLayer => {
        draw_page_layer(&mut self.surface, &self.active.page, layout, colors)
      }
      presentation::Effect::PatchToolbar => bar.patch(&mut self.surface),
      presentation::Effect::DrawCombined => {
        let mut frame = CombinedFrame {
          bar,
          layout,
          colors,
          page: &self.active.page,
          toolbar: &mut self.toolbar,
          downloads: &mut self.download_view,
          picker: self.file_picker.as_ref(),
        };

        frame.draw(&mut self.surface)
      }
      presentation::Effect::ClearPageLayer => {
        let Ok(()) = self.surface.perform(Surface::clear_layer());
        Ok(Visible::Yes)
      }
    }
  }
}

type ReaderColors = (console_core_color::Oklch, console_core_color::Oklch);

fn file_action_message(
  id: &downloads::Id,
  action: FileAction,
  result: io::Result<()>,
) -> Result<Option<&'static str>, Never> {
  Ok(match (action, result) {
    (FileAction::Reveal, Ok(())) => None,
    (FileAction::Trash, Ok(())) => Some("Moved to Trash"),
    (FileAction::Reveal, Err(fault)) => {
      let Ok(id_text) = id.as_str();
      console_core_logging::warn!("download {id_text} Reveal: {fault}");
      Some("Couldn’t reveal this download")
    }
    (FileAction::Trash, Err(fault)) => {
      let Ok(id_text) = id.as_str();
      console_core_logging::warn!("download {id_text} Trash: {fault}");
      Some("Couldn’t move this download to Trash")
    }
  })
}

fn started_scanner(id: refresh::ReadId) -> io::Result<Scanner> {
  let folder = downloads::LocalDownloads::run(downloads::folder())?;
  let scanner = Scanner::new(folder).run(&mut LocalCatalogueWorkers)?;
  run_shared(Scanner::refresh(id), &scanner)?;
  Ok(scanner)
}

enum PickerPointer {
  Ignored,
  Interacted(file_picker::Choice),
}

fn picker_pointer(
  picker: &mut Picker,
  viewport_height: u32,
  pointer: PointerEvent,
) -> io::Result<PickerPointer> {
  let origin = f64::from(toolbar::HEIGHT);

  match pointer {
    PointerEvent::Down { at: (_, y) } => match y.partial_cmp(&origin) {
      Some(std::cmp::Ordering::Greater) | Some(std::cmp::Ordering::Equal) => {
        let Ok(row) = console_core_number_conversion::toward_zero_u32(y - origin);
        LocalFiles::run(picker.click(VerticalOffset(row), viewport_height))
          .map(PickerPointer::Interacted)
      }
      Some(std::cmp::Ordering::Less) | None => Ok(PickerPointer::Ignored),
    },
    PointerEvent::Scrolled { by } => picker_scroll(picker, viewport_height, LogicalPixels(by)),
    PointerEvent::Moved { .. }
    | PointerEvent::Pinched { .. }
    | PointerEvent::Up
    | PointerEvent::Cancelled
    | PointerEvent::Left => Ok(PickerPointer::Ignored),
  }
}

fn picker_scroll(
  picker: &mut Picker,
  height: u32,
  LogicalPixels(by): LogicalPixels,
) -> io::Result<PickerPointer> {
  let step = match by.partial_cmp(&0.0) {
    Some(std::cmp::Ordering::Greater) => browsing::Movement::Down,
    Some(std::cmp::Ordering::Less) => browsing::Movement::Up,
    Some(std::cmp::Ordering::Equal) | None => return Ok(PickerPointer::Ignored),
  };

  let Ok(()) = picker.move_selection(step, height);
  Ok(PickerPointer::Interacted(file_picker::Choice::Waiting))
}

fn page_position(viewport: Size<u32>, at: Point<f64>) -> Result<Option<Point<f64>>, Never> {
  let Ok(content) = content_viewport(viewport);
  let Ok(visible) = fitted_page(viewport, content);
  let area = Rectangle {
    origin: Point {
      x: f64::from(visible.at.x),
      y: f64::from(toolbar::HEIGHT) + f64::from(visible.at.y),
    },
    size: Size {
      width: f64::from(visible.size.width),
      height: f64::from(visible.size.height),
    },
  };
  let Ok(hit) = area.contains(at);

  Ok(match hit {
    Containment::Inside => Some(Point {
      x: (at.x - area.origin.x) * f64::from(content.width) / area.size.width,
      y: (at.y - area.origin.y) * f64::from(content.height) / area.size.height,
    }),
    Containment::Outside => None,
  })
}

fn toolbar_point(at: Point<f64>) -> core::result::Result<Point<i32>, console_core_never::Never> {
  let Ok(x) = console_core_number_conversion::toward_zero_i32(at.x.floor());
  let Ok(y) = console_core_number_conversion::toward_zero_i32(at.y.floor());

  Ok(Point { x, y })
}

impl PageFrame {
  fn reader_mode(&self) -> Result<Option<Mode>, Never> {
    let Ok(reader) = self.reader.entry();

    Ok(match reader {
      SlotEntry::Occupied(mode) | SlotEntry::Vacant(Reader::Open { mode, .. }) => Some(*mode),
      SlotEntry::Vacant(Reader::Hidden) => None,
    })
  }

  fn visible_reader(&self) -> Result<&Reader, Never> {
    let Ok(reader) = self.reader.entry();

    Ok(match reader {
      SlotEntry::Occupied(_) => &Reader::Hidden,
      SlotEntry::Vacant(view) => view,
    })
  }

  fn paint(
    &self,
    pixels: &mut [u8],
    frame: Frame,
    desktop_colors: ReaderColors,
  ) -> Result<(), Never> {
    let result = self.paint_content(pixels, frame, desktop_colors);

    match result {
      Ok(()) => {}
      Err(fault) => console_core_logging::error!("could not paint browser page: {fault}"),
    }

    Ok(())
  }

  fn paint_content(
    &self,
    pixels: &mut [u8],
    frame: Frame,
    desktop_colors: ReaderColors,
  ) -> Result<(), painting::Cannot> {
    let Ok(reader) = self.visible_reader();

    match (reader, &self.picture) {
      (Reader::Open { mode, article }, _) => {
        let Ok(colors) = mode.colors(desktop_colors);

        article.paint(pixels, frame, colors)
      }
      (Reader::Hidden, Some(picture)) => paint_page(pixels, frame, picture, desktop_colors.0),
      (Reader::Hidden, None) => {
        let Ok(background) = crate::reader::background(frame.points, desktop_colors.0);
        painting::onto(pixels, frame, &[background])
      }
    }
  }

  fn validated_layout(
    size: Size<u32>,
    descriptor: &std::os::fd::OwnedFd,
  ) -> io::Result<FrameLayout> {
    let () = (size.width.max(size.height) <= MAX_SIDE)
      .then_some(())
      .ok_or_else(|| invalid("oversized viewport frame"))?;
    let layout =
      FrameLayout::rgba(size).map_err(|_invalid_layout| invalid("invalid viewport frame"))?;
    LocalRenderer::run(validate(descriptor, layout))?;
    Ok(layout)
  }

  fn receive(&mut self, size: Size<u32>, descriptor: std::os::fd::OwnedFd) -> io::Result<()> {
    let layout = Self::validated_layout(size, &descriptor)?;
    resize_pixels(&mut self.receiving, layout)?;
    File::from(descriptor).read_at(0, &mut self.receiving)?;
    let bytes = std::mem::take(&mut self.receiving);
    let Ok(picture) = Pixels::packed(size, bytes);

    self.receiving = self
      .picture
      .replace(picture)
      .map_or_else(Vec::new, |previous| previous.bytes);

    let Ok(reader) = self.visible_reader();

    match reader {
      Reader::Open { .. } => {}
      Reader::Hidden => self.redraw = Redraw::Requested,
    }

    Ok(())
  }
}

impl PaintedToolbar {
  fn patch(&self, surface: &mut Surface) -> Result<Visible, Box<dyn Error>> {
    match self.changed.as_ref() {
      Some(patch) => surface
        .perform(Surface::draw_patch(patch))
        .map_err(Into::into),
      None => Ok(Visible::Yes),
    }
  }

  fn changes(&self, pixels: &[u8]) -> Result<Option<Patch>, Box<dyn Error>> {
    let Ok(changed) = Area::between(self.frame.device, &self.pixels, pixels);

    match changed {
      Some(area) => {
        let patch = Patch::extract(self.frame.device, pixels, area)?;
        Ok(Some(patch))
      }
      None => Ok(None),
    }
  }
}

impl ToolbarFrame {
  fn matching(&self, requested: Frame) -> Result<Option<&PaintedToolbar>, Never> {
    Identity::<Frame>::SCHEMA
      .first_by_key(self.visible.as_slice(), &requested, |prior| prior.frame)
      .run(&mut ())
  }

  fn geometry(&self, requested: Frame) -> Result<Redraw, Never> {
    let Ok(prior) = self.matching(requested);
    Ok(match prior {
      Some(_) => Redraw::Current,
      None => Redraw::Requested,
    })
  }

  fn paint(
    &mut self,
    toolbar: &mut Toolbar,
    frame: Frame,
    layout: FrameLayout,
  ) -> Result<(), Box<dyn Error>> {
    let mut pixels = std::mem::take(&mut self.spare);
    resize_pixels(&mut pixels, layout)?;
    toolbar.paint(&mut pixels, frame)?;
    let Ok(matched) = self.matching(frame);
    let area = matched.map(|prior| prior.changes(&pixels)).transpose()?;
    let changed = area.flatten();

    self.spare = self
      .visible
      .replace(PaintedToolbar {
        frame,
        pixels,
        changed,
      })
      .map_or_else(Vec::new, |previous| previous.pixels);
    self.redraw = Redraw::Current;

    Ok(())
  }
}

fn resize_pixels(pixels: &mut Vec<u8>, layout: FrameLayout) -> io::Result<()> {
  const MAX_RGBA_BYTES: u64 = 16_777_216;

  match layout.bytes.cmp(&MAX_RGBA_BYTES) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Greater => {
      return Err(invalid("oversized framebuffer"));
    }
  }

  resize_read_buffer(pixels, layout.bytes).map_err(io::Error::from)
}

fn fill_toolbar<'a>(
  pixels: &'a mut [u8],
  bar: &PaintedToolbar,
) -> Result<Option<&'a mut [u8]>, Never> {
  let (toolbar, page) = match pixels.split_at_mut_checked(bar.pixels.len()) {
    Some(parts) => parts,
    None => return Ok(None),
  };

  for (target, source) in toolbar.iter_mut().zip(&bar.pixels) {
    *target = *source;
  }

  Ok(Some(page))
}

#[derive(Clone, Copy)]
struct PageLayout {
  viewport: Size<u32>,
  entire: Size<u32>,
  bar_height: u32,
}

impl PageLayout {
  fn new(entire: Size<u32>) -> Result<Self, Never> {
    let bar_height = entire.height.min(toolbar::HEIGHT);
    let viewport = Size {
      width: entire.width.max(1),
      height: entire.height.within_limits_subtract(bar_height).max(1),
    };

    Ok(Self {
      viewport,
      entire,
      bar_height,
    })
  }
}

#[derive(Debug, PartialEq, Eq)]
enum ViewportChange {
  Unchanged,
  Refit,
  Resize(Size<u32>),
}

fn viewport_change(previous: Size<u32>, next: Size<u32>) -> Result<ViewportChange, Never> {
  let Ok(before) = content_viewport(previous);
  let Ok(after) = content_viewport(next);

  Ok(match (previous == next, before == after) {
    (true, _) => ViewportChange::Unchanged,
    (false, true) => ViewportChange::Refit,
    (false, false) => ViewportChange::Resize(after),
  })
}

fn draw_page_layer(
  surface: &mut Surface,
  page: &PageFrame,
  layout: PageLayout,
  desktop_colors: ReaderColors,
) -> Result<Visible, Box<dyn Error>> {
  let Ok(reader) = page.visible_reader();

  match (layout.entire.height > layout.bar_height).then_some((&page.picture, reader)) {
    Some((Some(_), _) | (_, Reader::Open { .. })) => {}
    Some((None, Reader::Hidden)) | None => return Ok(Visible::NotYet),
  }

  let y = i32::try_from(layout.bar_height)?;
  let viewport = layout.viewport;
  let shown = surface.perform(Surface::draw_layer(
    Part {
      at: Point { x: 0, y },
      size: viewport,
    },
    |pixels, device, _| {
      page.paint(
        pixels,
        Frame {
          points: viewport,
          device,
        },
        desktop_colors,
      )
    },
  ))?;
  Ok(shown)
}

struct CombinedFrame<'a> {
  bar: &'a PaintedToolbar,
  page: &'a PageFrame,
  layout: PageLayout,
  colors: ReaderColors,
  toolbar: &'a mut Toolbar,
  downloads: &'a mut download_view::View,
  picker: Option<&'a Picker>,
}

impl CombinedFrame<'_> {
  fn draw(&mut self, surface: &mut Surface) -> Result<Visible, Box<dyn Error>> {
    surface.perform(Surface::draw_with(self, |frame, pixels, device, _| {
      frame.paint(pixels, device)
    }))?;
    Ok(Visible::Yes)
  }

  fn paint(&mut self, pixels: &mut [u8], device: Size<u32>) -> Result<(), Never> {
    let Ok(rest) = fill_toolbar(pixels, self.bar);
    let height = device
      .height
      .within_limits_subtract(self.bar.frame.device.height);

    match (rest, height) {
      (Some(page_pixels), 1..) => {
        let frame = Frame {
          points: self.layout.viewport,
          device: Size {
            width: device.width,
            height,
          },
        };
        let Ok(()) = self.paint_content(page_pixels, frame);
      }
      (None, _) | (Some(_), 0) => {}
    }

    self.toolbar.paint_settings(
      pixels,
      Frame {
        points: self.layout.entire,
        device,
      },
    )
  }

  fn paint_content(&mut self, pixels: &mut [u8], frame: Frame) -> Result<(), Never> {
    let Ok(visibility) = self.downloads.visibility();
    let Ok((palette, font)) = self.toolbar.style();
    let result = match (self.picker, visibility) {
      (Some(picker), _) => picker.paint(pixels, frame, palette, font),
      (None, download_view::Visibility::Visible) => {
        self.downloads.paint(pixels, frame, palette, font)
      }
      (None, download_view::Visibility::Hidden) => {
        return self.page.paint(pixels, frame, self.colors);
      }
    };

    match result {
      Ok(()) => {}
      Err(fault) => console_core_logging::error!("could not paint the browser overlay: {fault}"),
    }

    Ok(())
  }
}

fn paint_page(
  pixels: &mut [u8],
  frame: Frame,
  picture: &Pixels,
  background: console_core_color::Oklch,
) -> Result<(), painting::Cannot> {
  let Ok(content) = picture.size();
  let Ok(visible) = fitted_page(frame.points, content);

  let Ok(size) = Identity::SCHEMA.equivalent(&visible.size, &frame.points);

  match size {
    Equivalence::Different => {
      let Ok(backdrop) = crate::reader::background(frame.points, background);
      painting::onto(pixels, frame, &[backdrop])?;
    }
    Equivalence::Equal => {}
  }

  let Ok(image) = Picture::rectangular(visible.at, visible.size, picture);
  painting::over_picture(pixels, frame, image, &[])
}

fn content_viewport(available: Size<u32>) -> Result<Size<u32>, Never> {
  #[must_use]
  fn bucket<const STEP: u32>(dimension: u32) -> Result<u32, Never> {
    let bounded = dimension.min(MAX_SIDE);
    let remainder = match bounded.checked_rem(STEP) {
      ::core::option::Option::Some(option_value) => option_value,
      ::core::option::Option::None => 0,
    };

    Ok(bounded.within_limits_subtract(remainder).max(STEP))
  }

  let Ok(width) = bucket::<{ VIEWPORT_BUCKET.width }>(available.width);
  let Ok(height) = bucket::<{ VIEWPORT_BUCKET.height }>(available.height);

  Ok(Size { width, height })
}

fn fitted_page(available: Size<u32>, content: Size<u32>) -> Result<Part, Never> {
  let scale = (f64::from(available.width) / f64::from(content.width))
    .min(f64::from(available.height) / f64::from(content.height));
  let Ok(width) =
    console_core_number_conversion::toward_zero_u32((f64::from(content.width) * scale).round());
  let Ok(height) =
    console_core_number_conversion::toward_zero_u32((f64::from(content.height) * scale).round());
  let size = Size {
    width: width.clamp(1, available.width.max(1)),
    height: height.clamp(1, available.height.max(1)),
  };
  let Ok(x) = console_core_number_conversion::fitted(::core::primitive::u32::wrapping_div(
    available.width.within_limits_subtract(size.width),
    2,
  ));
  let Ok(y) = console_core_number_conversion::fitted(::core::primitive::u32::wrapping_div(
    available.height.within_limits_subtract(size.height),
    2,
  ));
  Ok(Part {
    at: Point { x, y },
    size,
  })
}

impl Browser {
  fn first_pixel(&self) -> Result<Option<[u8; 4]>, Never> {
    Ok(
      self
        .active
        .page
        .picture
        .as_ref()
        .and_then(|picture| picture.bytes.first_chunk::<4>().copied()),
    )
  }

  fn toolbar_text_input(&mut self) -> Result<(), Never> {
    let Ok(downloads) = self.download_view.visibility();
    let Ok(settings) = self.toolbar.settings_visibility();
    let Ok(state) = match (&self.file_picker, downloads, settings) {
      (None, download_view::Visibility::Hidden, settings::Visibility::Hidden) => {
        self.toolbar.text_input_state()
      }
      _ => Ok(None),
    };
    self.surface.set_text_input(state)
  }

  fn read_input(&mut self) -> io::Result<Closed> {
    let Ok(presses) = self.surface.physical_key_presses();
    let closed = self.dispatch_inputs(presses, Self::physical_keyboard)?;

    match closed {
      Closed::Yes => Ok(Closed::Yes),
      Closed::No => self.read_text_and_pointers(),
    }
  }

  fn dispatch_inputs<Input>(
    &mut self,
    events: Vec<Input>,
    handle: fn(&mut Self, Input) -> io::Result<Closed>,
  ) -> io::Result<Closed> {
    for input in events {
      let closed = handle(self, input)?;
      let Ok(()) = self.sync_chooser();

      match closed {
        Closed::Yes => return Ok(Closed::Yes),
        Closed::No => {}
      }
    }

    Ok(Closed::No)
  }

  fn read_text_and_pointers(&mut self) -> io::Result<Closed> {
    let Ok(changes) = self.surface.text_input_changes();

    for change in changes {
      let Ok(()) = self.toolbar.text_input(change);
      let Ok(()) = self.dirty_toolbar();
    }

    let Ok(pointers) = self.surface.pointer_events();
    let closed = self.dispatch_inputs(pointers, Self::pointer)?;

    match closed {
      Closed::Yes => Ok(Closed::Yes),
      Closed::No => {
        let Ok(()) = self.context_menu();
        Ok(Closed::No)
      }
    }
  }

  fn context_menu(&mut self) -> Result<(), Never> {
    let Ok(context) = self.surface.context_presses();
    let Ok(logical) = self.surface.logical();

    match (context.last(), logical) {
      (Some(&(x, y)), Some(room)) => {
        let Ok(point) = toolbar_point(Point { x, y });
        let Ok(()) = self.context_press(point, room);
      }
      _ => {}
    }

    match (
      self.surface.keyboard_focus(),
      self.toolbar.edit_menu.is_open(),
    ) {
      (Ok(KeyboardFocus::Elsewhere), Ok(Some(()))) => {
        let Ok(()) = self.toolbar.edit_menu.close();
        let Ok(()) = self.dirty_toolbar();
      }
      _ => {}
    }

    Ok(())
  }
}

enum WaitPlan {
  Finished,
  Waiting(Option<Duration>),
}

enum BrowserRun {
  Interactive(Option<SessionWriter>),
  SmokeTest(SmokeCheck),
}

impl BrowserRun {
  fn participant(&self) -> Result<Option<Participant>, Never> {
    Ok(match self {
      Self::SmokeTest(_) => None,
      Self::Interactive(_) => match Participant::register() {
        Ok(participant) => Some(participant),
        Err(fault) => {
          console_core_logging::warn!(
            "console-application-browser: registering for checkpoints: {fault}"
          );
          None
        }
      },
    })
  }

  fn start(
    programs: &RendererPrograms,
    test: Option<Renderer>,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> io::Result<Self> {
    match test {
      Some(engine) => {
        let Ok(now) = clock.now();
        let Ok(configuration) = LocalPlaces::run(SmokeConfiguration::read(engine));
        SmokeCheck::new(engine, now, configuration).map(Self::SmokeTest)
      }
      None => {
        let Ok(session) = Self::session(programs);
        Ok(Self::Interactive(session))
      }
    }
  }

  fn session(programs: &RendererPrograms) -> Result<Option<SessionWriter>, Never> {
    let started = SessionWriter::start(programs, LocalSessions)
      .run(&mut console_operating_system_workers::HostWorkers::default());

    Ok(match started {
      Ok(writer) => Some(writer),
      Err(fault) => {
        console_core_logging::warn!(
          "console-application-browser: starting the session writer: {fault}"
        );
        None
      }
    })
  }

  fn close(self) -> Result<(), Never> {
    match self {
      Self::Interactive(Some(writer)) => {
        console_operating_system_workers::HostWorkers::run(writer.close())
      }
      Self::Interactive(None) | Self::SmokeTest(_) => Ok(()),
    }
  }
}

struct WindowRun<'clock> {
  clock: &'clock dyn MonotonicClock<Instant = Instant>,
  browser: Browser,
  mode: BrowserRun,
  participant: Option<Participant>,
  closed: Closed,
}

impl WindowRun<'_> {
  fn run(mut self) -> Result<(), Box<dyn Error>> {
    let result = self.try_for_each(|step| step);
    let Ok(()) = self.browser.surface.perform(Surface::hide());
    let Self { browser, mode, .. } = self;
    drop(browser);
    let Ok(()) = mode.close();
    result
  }

  fn step(&mut self) -> Result<Closed, Box<dyn Error>> {
    let Ok(closed) = self.browser.surface.closed();

    match (closed, &self.mode) {
      (Closed::Yes, BrowserRun::SmokeTest(_)) => Err(Box::from(io::Error::other(
        "the browser window closed before its check finished",
      ))),
      (Closed::Yes, BrowserRun::Interactive(_)) => Ok(Closed::Yes),
      (Closed::No, _) => self.update(),
    }
  }

  fn update(&mut self) -> Result<Closed, Box<dyn Error>> {
    let Ok(()) = self.browser.receive();
    let Ok(()) = self.browser.receive_downloads();
    let input = match self.mode {
      BrowserRun::SmokeTest(_) => {
        let Ok(_) = self.browser.surface.key_presses();
        let Ok(_) = self.browser.surface.pointer_events();
        Closed::No
      }
      BrowserRun::Interactive(_) => self.browser.read_input()?,
    };

    match input {
      Closed::Yes => {
        let Ok(()) = self.remember();
        Ok(Closed::Yes)
      }
      Closed::No => self.present(),
    }
  }

  fn present(&mut self) -> Result<Closed, Box<dyn Error>> {
    let Ok(()) = self.remember();
    let Ok(()) = self.prepare();
    self.browser.refresh()?;
    let plan = self.wait_plan()?;

    match plan {
      WaitPlan::Finished => Ok(Closed::Yes),
      WaitPlan::Waiting(remaining) => self.wait(remaining),
    }
  }

  fn wait(&mut self, remaining: Option<Duration>) -> Result<Closed, Box<dyn Error>> {
    let channels: Vec<_> = std::iter::once(&self.browser.active)
      .chain(&self.browser.background)
      .flat_map(|tab| {
        let Ok(connection) = tab.connection.worker();

        connection.map(|worker| worker.channel.as_fd())
      })
      .chain(self.browser.download_scanner.iter().flat_map(|scanner| {
        let Ok(descriptors) = scanner.descriptors();

        descriptors
      }))
      .chain(self.participant.iter().map(AsFd::as_fd))
      .collect();
    self
      .browser
      .surface
      .perform(Surface::wait(&channels, remaining))?;

    Ok(Closed::No)
  }

  fn remember(&mut self) -> Result<(), Never> {
    let writer = match &mut self.mode {
      BrowserRun::Interactive(Some(writer)) => writer,
      BrowserRun::Interactive(None) | BrowserRun::SmokeTest(_) => return Ok(()),
    };

    match SessionWriter::remember(&self.browser).run(writer) {
      Ok(()) => {}
      Err(_stopped) => {
        console_core_logging::warn!("console-application-browser: session writer stopped");
        self.mode = BrowserRun::Interactive(None);
      }
    }

    Ok(())
  }

  fn prepare(&mut self) -> Result<(), Never> {
    let request = match self.participant.as_ref().map(Participant::poll).transpose() {
      Ok(Some(Some(request))) => request,
      Ok(Some(None) | None) => return Ok(()),
      Err(fault) => {
        console_core_logging::warn!(
          "console-application-browser: receiving checkpoint request: {fault}"
        );
        return Ok(());
      }
    };
    let Ok(result) = self.confirm_session(request.deadline);

    match request.reply(result) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!(
        "console-application-browser: replying to checkpoint request: {fault}"
      ),
    }

    Ok(())
  }

  fn confirm_session(&mut self, deadline: Instant) -> Result<Outcome, Never> {
    match &mut self.mode {
      BrowserRun::Interactive(Some(writer)) => {
        SessionWriter::prepare(deadline, self.clock).run(writer)
      }
      BrowserRun::Interactive(None) | BrowserRun::SmokeTest(_) => Ok(Outcome::AtRisk),
    }
  }

  fn wait_plan(&mut self) -> io::Result<WaitPlan> {
    let check = match &mut self.mode {
      BrowserRun::SmokeTest(check) => check,
      BrowserRun::Interactive(_) => return Ok(WaitPlan::Waiting(None)),
    };
    let progress = check.advance(&mut self.browser)?;

    match progress {
      CheckProgress::Complete => Ok(WaitPlan::Finished),
      CheckProgress::Pending => {
        let Ok(now) = self.clock.now();
        check
          .remaining(&self.browser, now)
          .map(|duration| WaitPlan::Waiting(Some(duration)))
      }
    }
  }
}

impl Iterator for WindowRun<'_> {
  type Item = Result<(), Box<dyn Error>>;

  fn next(&mut self) -> Option<Self::Item> {
    match self.closed {
      Closed::Yes => return None,
      Closed::No => {}
    }

    match self.step() {
      Ok(Closed::Yes) => {
        self.closed = Closed::Yes;

        None
      }
      Ok(Closed::No) => Some(Ok(())),
      Err(fault) => {
        self.closed = Closed::Yes;

        Some(Err(fault))
      }
    }
  }
}

fn launch_engine(browser: &mut Browser, retry_with: Vec<Renderer>) -> io::Result<()> {
  let first = browser.active.renderer;
  let launch = engine_start::Launch { first, retry_with };
  let launched = EngineStart::open(&launch, browser, try_engine)?;

  let Ok(choice) = Identity::SCHEMA.equivalent(&launched, &first);

  match choice {
    Equivalence::Different => browser.default_engine = launched,
    Equivalence::Equal => {}
  }

  Ok(())
}

fn try_engine(window: &mut Browser, effect: engine_start::Start) -> io::Result<()> {
  let renderer = effect.renderer;

  match effect.previous_failure {
    Some((previous, fault)) => {
      console_core_logging::warn!("could not start {previous}, opening {renderer}: {fault}");
    }
    None => {}
  }

  window.switch(renderer)
}

fn show(
  mut browser: Browser,
  test: Option<Renderer>,
  retry_with: Vec<Renderer>,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<(), Box<dyn Error>> {
  launch_engine(&mut browser, retry_with)?;
  let mode = BrowserRun::start(&browser.programs, test, clock)?;
  let Ok(participant) = mode.participant();
  WindowRun {
    clock,
    browser,
    mode,
    participant,
    closed: Closed::No,
  }
  .run()
}

#[derive(Clone, Copy)]
struct RendererOverrides<'a> {
  chromium: Option<&'a str>,
  servo: Option<&'a str>,
  webkit: Option<&'a str>,
}

#[derive(Clone, Copy)]
enum WorkerPaths {
  Requested,
  Restored,
}

enum WorkerDirectory {
  Packaged(PathBuf),
  System(PathBuf),
}

impl WorkerDirectory {
  fn locate(locations: &impl WorkerLocations) -> io::Result<Self> {
    let executable = locations.current_executable()?;
    let directory = executable
      .parent()
      .ok_or_else(|| io::Error::other("missing browser directory"))?;

    const ARCH_BIN: &str = concat!("/usr/local", "/bin");

    match directory.to_str() {
      Some(ARCH_BIN) => {
        let Ok(home) = locations.home();
        let selected = home
          .map(|path| path.join(".local/state/console-setup/browser-engines/bin"))
          .and_then(|path| match locations.metadata(&path) {
            Ok(entry) => entry.is_dir().then_some(path),
            Err(_unavailable) => None,
          });
        Ok(selected.map_or_else(|| Self::System(directory.to_owned()), Self::Packaged))
      }
      Some(_) | None => Ok(Self::Packaged(directory.to_owned())),
    }
  }

  fn worker(
    &self,
    renderer: Renderer,
    locations: &impl WorkerLocations,
  ) -> Result<Option<PathBuf>, Never> {
    let directory = match (self, renderer) {
      (Self::System(path), Renderer::Chromium) => {
        let Ok(browser) = console_device_external_programs::Program::Chromium
          .command_from(Path::new("/usr/bin"));
        let Ok(installed) = available_worker(PathBuf::from(browser.get_program()), locations);
        installed.map(|_| path)
      }
      (Self::System(path), Renderer::Servo | Renderer::WebKit) | (Self::Packaged(path), _) => {
        Some(path)
      }
    };
    Ok(directory.and_then(|path| {
      let Ok(found) = available_worker(path.join(WorkerFile(renderer)), locations);
      found
    }))
  }
}

struct WorkerFile(Renderer);

impl AsRef<Path> for WorkerFile {
  fn as_ref(&self) -> &Path {
    let Ok(name) = self.0.worker_name();
    Path::new(name)
  }
}

impl WorkerPaths {
  fn find(
    self,
    requested: Option<&str>,
    renderer: Renderer,
    directory: &WorkerDirectory,
    locations: &impl WorkerLocations,
  ) -> Result<Option<PathBuf>, Never> {
    let worker = match (self, requested) {
      (Self::Requested, Some(path)) => Some(PathBuf::from(path)),
      (Self::Restored, Some(path)) => {
        let Ok(existing) = available_worker(PathBuf::from(path), locations);
        existing
      }
      (_, None) => None,
    };

    Ok(
      worker
        .or_else(|| {
          let Ok(staged) = locations.staged_worker(renderer);
          staged.and_then(|path| {
            let Ok(found) = available_worker(path, locations);
            found
          })
        })
        .or_else(|| {
          let Ok(nearby) = directory.worker(renderer, locations);
          nearby
        }),
    )
  }
}

trait WorkerLocations: Sync {
  fn current_executable(&self) -> io::Result<PathBuf>;

  fn home(&self) -> Result<Option<PathBuf>, Never>;

  fn absolute(&self, worker: &Path) -> io::Result<PathBuf>;

  fn staged_worker(&self, renderer: Renderer) -> Result<Option<PathBuf>, Never>;

  fn metadata(&self, at: &Path) -> io::Result<std::fs::Metadata>;
}

struct LocalWorkerLocations;

impl WorkerLocations for LocalWorkerLocations {
  fn home(&self) -> Result<Option<PathBuf>, Never> {
    LocalPlaces::run(console_device_locations::home())
  }

  fn current_executable(&self) -> io::Result<PathBuf> {
    LocalInternalPrograms.current_executable()
  }

  fn absolute(&self, worker: &Path) -> io::Result<PathBuf> {
    LocalPrograms.absolute(worker)
  }

  fn staged_worker(&self, renderer: Renderer) -> Result<Option<PathBuf>, Never> {
    let variable = match renderer {
      Renderer::Chromium => "CONSOLE_BROWSER_CHROMIUM_WORKER",
      Renderer::Servo => "CONSOLE_BROWSER_SERVO_WORKER",
      Renderer::WebKit => "CONSOLE_BROWSER_WEBKIT_WORKER",
    };
    let Ok(path) = LocalPlaces.variable(variable);
    Ok(path.map(PathBuf::from))
  }

  fn metadata(&self, at: &Path) -> io::Result<std::fs::Metadata> {
    LocalFiles::run(filesystem::metadata(at))
  }
}

impl RendererPrograms {
  #[must_use = "run the effect to discover renderer programs"]
  fn discover<Dependency: WorkerLocations>(
    overrides: RendererOverrides<'_>,
    paths: WorkerPaths,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |locations: &mut Dependency| Self::discover_with(overrides, paths, locations)
  }

  fn discover_with(
    overrides: RendererOverrides<'_>,
    paths: WorkerPaths,
    locations: &impl WorkerLocations,
  ) -> io::Result<Self> {
    let directory = WorkerDirectory::locate(locations)?;
    let candidates = [
      (overrides.chromium, Renderer::Chromium),
      (overrides.servo, Renderer::Servo),
      (overrides.webkit, Renderer::WebKit),
    ];
    let Ok(budget) = console_operating_system_workers::Cores::for_batch(3);
    let discovered = budget
      .run(console_operating_system_workers::map_with_threads(
        &candidates,
        |&(requested, renderer)| {
          let Ok(found) = paths.find(requested, renderer, &directory, locations);
          found
            .as_deref()
            .map(|worker| locations.absolute(worker))
            .transpose()
        },
      ))
      .map_err(|_worker_panicked| io::Error::other("browser worker discovery failed"))?;
    let resolved = discovered.into_iter().collect::<io::Result<Vec<_>>>()?;
    let [chromium, servo, webkit] = <[Option<PathBuf>; 3]>::try_from(resolved)
      .map_err(|_| io::Error::other("incomplete browser worker discovery"))?;

    Ok(Self {
      chromium,
      servo,
      webkit,
      private: PrivateChromium::default(),
    })
  }

  fn initial_engine(&self, requested: Option<&str>) -> io::Result<Renderer> {
    match requested {
      Some("servo") => Ok(Renderer::Servo),
      Some("chromium") => Ok(Renderer::Chromium),
      Some("webkit") => Ok(Renderer::WebKit),
      Some(_) => Err(invalid("use --engine servo, chromium, or webkit")),
      None => self.preferred(),
    }
  }
}

struct BrowserLaunch<'a> {
  address: String,
  mode: Browsing,
  restored: Option<crate::session::Window>,
  engine: Option<&'a str>,
  test: Option<Renderer>,
  workers: RendererOverrides<'a>,
}

struct OpenTabs {
  active: Tab,
  background: Vec<Tab>,
  next_tab: u32,
}

impl OpenTabs {
  fn restore(
    window: crate::session::Window,
    programs: &RendererPrograms,
    default_engine: Renderer,
  ) -> io::Result<Self> {
    let Ok(next_tab) =
      console_core_number_conversion::fitted::<_, u32>(window.tabs.len().within_limits_add(1));
    let mut background = Vec::new();
    let mut selected = None;

    for (position, (tab, id)) in (0u64..).zip(window.tabs.into_iter().zip(1..)) {
      let Ok(program) = programs.path(tab.renderer);
      let renderer = program.map_or(default_engine, |_| tab.renderer);
      let Ok(restored) = Tab::new(id, Browsing::Standard, renderer, tab.address);

      match position.cmp(&window.active) {
        std::cmp::Ordering::Equal => selected = Some(restored),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => background.push(restored),
      }
    }

    let active = selected.ok_or_else(|| invalid("saved window has no active tab"))?;
    Ok(Self {
      active,
      background,
      next_tab,
    })
  }

  fn single(address: String, renderer: Renderer, mode: Browsing) -> Result<Self, Never> {
    let Ok(local) = console_operating_system_file_uniform_resource_locators::path(&address);
    let Ok(mut active) = Tab::new(1, mode, renderer, address);
    active.local_selection = local;
    Ok(Self {
      active,
      background: Vec::new(),
      next_tab: 2,
    })
  }
}

type LaunchArguments = console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>;

impl<'a> BrowserLaunch<'a> {
  fn read(line: &'a LaunchArguments) -> io::Result<Self> {
    let Ok(operands) = line.operands();
    let Ok(private) = line.presence(PRIVATE);
    let mode = match private {
      Presence::Present => Browsing::Private,
      Presence::Absent => Browsing::Standard,
    };
    let Ok(restored) = Self::restore(line, mode, operands);
    let typed = operands.first().map_or(BLANK, String::as_str);
    let Ok(resolved) = resolve(typed);
    let address =
      resolved.ok_or_else(|| invalid("enter a web address, local file path, or search term"))?;
    let Ok(engine) = line.value(ENGINE);
    let Ok(workers) = RendererOverrides::read(line);
    let Ok(test) = Self::test_engine(line);
    Ok(Self {
      address,
      mode,
      restored,
      engine,
      test,
      workers,
    })
  }

  fn restore(
    line: &LaunchArguments,
    mode: Browsing,
    operands: &[String],
  ) -> Result<Option<crate::session::Window>, Never> {
    let Ok(saved) = line.value(RESUME);

    match (mode, operands, saved) {
      (Browsing::Standard, [], Some(encoded)) => crate::session::Window::parse(encoded),
      _ => Ok(None),
    }
  }

  fn test_engine(line: &LaunchArguments) -> Result<Option<Renderer>, Never> {
    let Ok(smoke) = line.presence(SMOKE);
    let Ok(servo_test) = line.presence(SERVO_TEST);
    let Ok(webkit_test) = line.presence(WEBKIT_TEST);

    Ok(match (webkit_test, servo_test, smoke) {
      (Presence::Present, _, _) => Some(Renderer::WebKit),
      (_, Presence::Present, _) => Some(Renderer::Servo),
      (_, _, Presence::Present) => Some(Renderer::Chromium),
      (Presence::Absent, Presence::Absent, Presence::Absent) => None,
    })
  }

  fn programs(&self) -> io::Result<RendererPrograms> {
    let paths = self
      .restored
      .as_ref()
      .map_or(WorkerPaths::Requested, |_| WorkerPaths::Restored);
    RendererPrograms::discover(self.workers, paths).run(&mut LocalWorkerLocations)
  }

  fn default_engine(&self, programs: &RendererPrograms) -> io::Result<Renderer> {
    let fallback = programs.initial_engine(self.engine)?;
    let saved = self.restored.as_ref().and_then(|window| {
      let Ok(path) = programs.path(window.default_engine);
      path.map(|_| window.default_engine)
    });
    let selected = match (self.engine, saved) {
      (None, Some(renderer)) => renderer,
      _ => fallback,
    };
    let _executable = programs.for_renderer(selected)?;

    Ok(selected)
  }

  fn tabs(self, programs: &RendererPrograms, engine: Renderer) -> io::Result<OpenTabs> {
    match (self.restored, self.test) {
      (_, Some(checking)) => {
        let _worker = programs.for_renderer(checking)?;
        let Ok(tabs) = OpenTabs::single(self.address, Renderer::Chromium, self.mode);
        Ok(tabs)
      }
      (Some(window), None) => OpenTabs::restore(window, programs, engine),
      (None, None) => {
        let Ok(tabs) = OpenTabs::single(self.address, engine, self.mode);
        Ok(tabs)
      }
    }
  }

  fn retry_with(&self, programs: &RendererPrograms) -> Result<Vec<Renderer>, Never> {
    match (self.engine, self.test) {
      (None, None) => programs.available(),
      _ => Ok(Vec::new()),
    }
  }
}

impl<'a> RendererOverrides<'a> {
  fn read(line: &'a LaunchArguments) -> Result<Self, Never> {
    let Ok(chromium) = line.value(CHROMIUM_WORKER);
    let Ok(servo) = line.value(SERVO_WORKER);
    let Ok(webkit) = line.value(WEBKIT_WORKER);

    Ok(Self {
      chromium,
      servo,
      webkit,
    })
  }
}

fn start_browser(line: &LaunchArguments) -> Result<(), Box<dyn Error>> {
  let launch = BrowserLaunch::read(line)?;
  let programs = launch.programs()?;
  let engine = launch.default_engine(&programs)?;
  let Ok(retry_with) = launch.retry_with(&programs);
  let test = launch.test;
  let tabs = launch.tabs(&programs, engine)?;
  let browser = open_window(programs, engine, tabs)?;
  show(browser, test, retry_with, &SystemMonotonicClock)
}

fn open_window(
  programs: RendererPrograms,
  default_engine: Renderer,
  OpenTabs {
    active,
    background,
    next_tab,
  }: OpenTabs,
) -> Result<Browser, Box<dyn Error>> {
  let mut surface = Surface::run(Surface::connect())?;
  let Ok(()) = surface.accept_context_presses();
  surface.perform(Surface::request_window_sized(
    &Window {
      app_id: APP_ID.to_owned(),
      title: TITLE.to_owned(),
    },
    WINDOW,
  ))?;
  let Ok(available) = programs.available();
  let mut toolbar = Toolbar::with_renderers(&available)?;
  let Ok(shortcuts) = browsing::Controls::for_application(APP_ID);
  let Ok(_) = toolbar.address(&active.address);
  let Ok(download_refresh) = DownloadRefresh::initial_transition(&download_refresh::POLICY, None);
  let Ok(desktop_font) = crate::reader::desktop_font().run(&mut (LocalPlaces, LocalFiles));
  surface.perform(Surface::configured())?;
  let Ok(layout) = PageLayout::new(WINDOW);
  Ok(Browser {
    surface,
    toolbar,
    shortcuts,
    default_engine,
    active,
    programs,
    background,
    next_tab,
    desktop_font,
    viewport: layout.viewport,
    clipboard: String::new(),
    prompt: None,
    file_picker: None,
    download_notice: None,
    download_view: download_view::View::default(),
    download_scanner: None,
    download_refresh: download_refresh.state,
    download_ids: refresh::ReadIds::default(),
    bar: ToolbarFrame {
      visible: None,
      spare: Vec::new(),
      redraw: Redraw::Requested,
    },
    backdrop: Backdrop::Combined,
  })
}

pub fn run(arguments: Vec<OsString>) -> Result<ExitCode, Never> {
  let args = match launch_arguments(arguments) {
    Ok(args) => args,
    Err(argument) => {
      console_core_logging::error!(
        "console-application-browser: expected a UTF-8 address or local file path, received {argument:?}"
      );

      return Ok(ExitCode::FAILURE);
    }
  };
  let line = match console_core_arguments::read(&COMMAND, &args) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();
      return Ok(ExitCode::from(code));
    }
  };
  launch_window(&line)
}

fn launch_window(line: &LaunchArguments) -> Result<ExitCode, Never> {
  let result = start_browser(line);
  let Ok(()) = LocalSessions::run(console_device_locations::session::forget());
  Ok(match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      console_core_logging::warn!("console-application-browser: {error}");
      ExitCode::FAILURE
    }
  })
}

fn download_open_error(kind: io::ErrorKind) -> Result<&'static str, Never> {
  Ok(match kind.cmp(&io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => "The file or its default app is unavailable",
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => "Couldn’t open this download",
  })
}

enum LocalAddress {
  Absolute,
  Relative,
}

impl From<&Path> for LocalAddress {
  fn from(path: &Path) -> Self {
    match path.is_absolute() {
      true => Self::Absolute,
      false => Self::Relative,
    }
  }
}

enum RendererConnection {
  Connected(Worker),
  Disconnected,
}

impl RendererConnection {
  fn worker(&self) -> Result<Option<&Worker>, Never> {
    Ok(match self {
      Self::Connected(worker) => Some(worker),
      Self::Disconnected => None,
    })
  }
}

enum PopupGroup {
  Open,
  Closed,
}

enum ClickRegion {
  Toolbar,
  Page,
}

impl From<Point<f64>> for ClickRegion {
  fn from(point: Point<f64>) -> Self {
    match (..f64::from(toolbar::HEIGHT)).contains(&point.y) {
      true => Self::Toolbar,
      false => Self::Page,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::ffi::OsStringExt;

  #[test]
  fn tab_titles_keep_the_last_visible_character_intact() {
    let Ok(mut tab) = Tab::new(1, Browsing::Standard, Renderer::Servo, BLANK.to_owned());
    let prefix = "x".repeat(159);

    for ending in ["e\u{301}", "👩‍💻"] {
      tab.title = format!("{prefix}{ending}!");
      assert_eq!(tab.display_title(), Ok(format!("{prefix}{ending}")));
    }
  }

  #[test]
  fn only_the_outstanding_copy_request_can_supply_clipboard_text() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());
    let first = tab.begin_text(TextTool::Selection)?;
    let second = tab.begin_text(TextTool::Selection)?;
    assert_ne!(first, second);
    let Ok(_) = tab.text_reply(first, "old page".to_owned(), TabUpdate::Unchanged);
    assert_eq!(tab.selected_text(), Ok(None));
    let Ok(_) = tab.text_reply(second, "chosen".to_owned(), TabUpdate::Unchanged);
    let Ok(_) = tab.text_reply(second, "duplicate".to_owned(), TabUpdate::Unchanged);
    assert_eq!(tab.selected_text(), Ok(Some("chosen".to_owned())));
    assert_eq!(tab.selected_text(), Ok(None));

    let third = tab.begin_text(TextTool::Selection)?;
    let Ok(_) = tab.text_reply(third, String::new(), TabUpdate::Unchanged);
    let Ok(_) = tab.text_reply(third, "late".to_owned(), TabUpdate::Unchanged);
    assert_eq!(tab.selected_text(), Ok(None));
    Ok(())
  }

  #[test]
  fn a_load_in_the_same_batch_revokes_a_queued_chooser() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());
    let ask = Event::Update(PageUpdate::FileChooser(7));
    tab.observe(ask, &mut None, TabUpdate::Unchanged)?;
    tab.observe(
      Event::Load(LoadEvent::Started),
      &mut None,
      TabUpdate::Unchanged,
    )?;
    assert_eq!(tab.chooser.advance(chooser::Request::Present), Ok(None));

    Ok(())
  }

  fn renderer_picker(tab: &mut Tab) -> io::Result<Ticket> {
    tab.observe(
      Event::Update(PageUpdate::FileChooser(7)),
      &mut None,
      TabUpdate::Unchanged,
    )?;
    let Ok(open) = tab.chooser.present();
    open.ok_or_else(|| io::Error::other("missing file picker"))
  }

  #[test]
  fn page_changes_revoke_a_visible_chooser() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());

    for event in [
      Event::Address("https://example.org".to_owned()),
      Event::Load(LoadEvent::Started),
    ] {
      let ticket = renderer_picker(&mut tab)?;
      tab.observe(event, &mut None, TabUpdate::Unchanged)?;
      assert_eq!(tab.chooser.current(), Ok(None));
      let late = chooser::Request::Picked(
        ticket,
        file_picker::Choice::Selected(PathBuf::from("/report")),
      );
      assert_eq!(tab.chooser.advance(late), Ok(None));
    }

    Ok(())
  }

  #[test]
  fn renderer_loss_revokes_the_path_prompt() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());
    let ticket = renderer_picker(&mut tab)?;
    let Ok(_) = tab.chooser.advance(chooser::Request::Picked(
      ticket,
      file_picker::Choice::PathEntry,
    ));
    let Ok(()) = tab.stopped(io::Error::from(io::ErrorKind::BrokenPipe));
    assert_eq!(
      tab.chooser.advance(chooser::Request::Reply(
        ticket,
        chooser::Reply::Typed(Some(PathBuf::from("/report")))
      )),
      Ok(None)
    );
    assert_eq!(tab.chooser.current(), Ok(None));
    Ok(())
  }

  #[test]
  fn path_entry_accepts_local_paths_without_turning_input_into_a_search() {
    assert_eq!(
      Browser::upload_path("/my file"),
      Ok(Some(PathBuf::from("/my file")))
    );
    assert_eq!(
      Browser::upload_path("file:///my%20file"),
      Ok(Some(PathBuf::from("/my file")))
    );

    for refused in [
      "",
      "relative",
      "https://example.org",
      "file://elsewhere/report",
    ] {
      assert_eq!(Browser::upload_path(refused), Ok(None));
    }
  }

  fn renderer_text(tab: &mut Tab, request: TextRequest, text: &str) -> Result<TabUpdate, Never> {
    tab.page_update(
      PageUpdate::Text(request, text.to_owned()),
      &mut None,
      TabUpdate::Unchanged,
    )
  }

  fn deliver_twice(tab: &mut Tab, request: TextRequest) -> Result<(), Never> {
    let text = match request {
      TextRequest::Selection(_) => "chosen",
      TextRequest::Article(_) => "article",
    };
    let Ok(first) = renderer_text(tab, request, text);
    assert!(matches!(
      (request, first),
      (TextRequest::Article(_), TabUpdate::Modified)
        | (TextRequest::Selection(_), TabUpdate::Unchanged)
    ));
    let Ok(duplicate) = renderer_text(tab, request, "duplicate");
    assert!(matches!(duplicate, TabUpdate::Unchanged));
    Ok(())
  }

  #[test]
  fn article_and_copy_replies_are_scoped_to_their_tool_in_either_order() -> io::Result<()> {
    let article = TextRequest::Article(1);
    let selection = TextRequest::Selection(1);

    for order in [[article, selection], [selection, article]] {
      let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());
      let reading = tab.begin_text(TextTool::Article(Mode::Dark))?;
      let copying = tab.begin_text(TextTool::Selection)?;
      assert_eq!((reading, copying), (article, selection));
      tab.read(Mode::Desktop)?;
      assert!(matches!(tab.page.visible_reader(), Ok(Reader::Hidden)));

      for request in order {
        let Ok(()) = deliver_twice(&mut tab, request);
      }

      assert!(matches!(
        tab.page.visible_reader(),
        Ok(Reader::Open {
          mode: Mode::Desktop,
          ..
        })
      ));
      assert_eq!(tab.selected_text(), Ok(Some("chosen".to_owned())));
      assert_eq!(tab.selected_text(), Ok(None));
    }

    Ok(())
  }

  #[test]
  fn navigation_revokes_pending_text_without_resetting_either_counter() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());
    let old_article = tab.begin_text(TextTool::Article(Mode::Dark))?;
    let old_copy = tab.begin_text(TextTool::Selection)?;
    let Ok(()) = tab.observe_load(LoadEvent::Started);
    assert_eq!(tab.page.reader_mode(), Ok(None));
    let article = tab.begin_text(TextTool::Article(Mode::Dark))?;
    let copy = tab.begin_text(TextTool::Selection)?;
    assert_ne!(old_article, article);
    assert_ne!(old_copy, copy);
    let Ok(stale) = renderer_text(&mut tab, old_article, "old page");
    assert!(matches!(stale, TabUpdate::Unchanged));
    let Ok(_) = renderer_text(&mut tab, old_copy, "old page");
    assert_eq!(tab.selected_text(), Ok(None));
    let Ok(_) = renderer_text(&mut tab, copy, "new page");
    let Ok(shown) = renderer_text(&mut tab, article, "new page");
    assert!(matches!(shown, TabUpdate::Modified));
    assert_eq!(tab.selected_text(), Ok(Some("new page".to_owned())));
    Ok(())
  }

  #[test]
  fn failed_text_requests_cannot_deliver_a_late_answer() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());

    for tool in [TextTool::Selection, TextTool::Article(Mode::Dark)] {
      let request = tab.begin_text(tool)?;
      let failure = tab.text_submitted(request, Err(io::Error::from(io::ErrorKind::WouldBlock)));
      assert_eq!(
        failure.map_err(|fault| fault.kind()),
        Err(io::ErrorKind::WouldBlock)
      );
      let Ok(late) = renderer_text(&mut tab, request, "not delivered");
      assert!(matches!(late, TabUpdate::Unchanged));
      assert_eq!(tab.selected_text(), Ok(None));
      assert_eq!(tab.page.reader_mode(), Ok(None));
    }

    Ok(())
  }

  #[test]
  fn changing_address_discards_copy_text_awaiting_clipboard_delivery() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());
    let copy = tab.begin_text(TextTool::Selection)?;
    let Ok(_) = renderer_text(&mut tab, copy, "old selection");
    let Ok(()) = tab.observe_address("https://example.test/next".to_owned());
    assert_eq!(tab.selected_text(), Ok(None));
    let Ok(_) = renderer_text(&mut tab, copy, "duplicate");
    assert_eq!(tab.selected_text(), Ok(None));
    Ok(())
  }

  #[test]
  fn replacing_a_page_revokes_text_before_a_load_event_arrives() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());
    let copy = tab.begin_text(TextTool::Selection)?;
    let article = tab.begin_text(TextTool::Article(Mode::Dark))?;
    let Ok(_) = tab.page_update(PageUpdate::Popup(true), &mut None, TabUpdate::Unchanged);
    let Ok(_) = renderer_text(&mut tab, copy, "previous selection");
    let Ok(change) = renderer_text(&mut tab, article, "previous article");
    assert!(matches!(change, TabUpdate::Unchanged));
    assert_eq!(tab.selected_text(), Ok(None));
    assert_eq!(tab.page.reader_mode(), Ok(None));
    Ok(())
  }

  #[test]
  fn stopping_a_renderer_revokes_copy_and_settles_a_pending_article_once() -> io::Result<()> {
    let Ok(mut tab) = Tab::new(1, Browsing::Private, Renderer::Servo, BLANK.to_owned());
    let copy = tab.begin_text(TextTool::Selection)?;
    let article = tab.begin_text(TextTool::Article(Mode::Desktop))?;
    let Ok(()) = tab.stopped(io::Error::from(io::ErrorKind::BrokenPipe));
    let Ok(_) = renderer_text(&mut tab, copy, "late selection");
    let Ok(change) = renderer_text(&mut tab, article, "late article");
    assert!(matches!(change, TabUpdate::Unchanged));
    assert_eq!(tab.selected_text(), Ok(None));
    assert!(matches!(
      tab.page.visible_reader(),
      Ok(Reader::Open {
        mode: Mode::Desktop,
        ..
      })
    ));
    Ok(())
  }

  #[test]
  fn resizing_only_informs_the_renderer_when_the_rounded_size_changes() {
    let old = Size {
      width: 1100,
      height: 675,
    };
    let near = Size {
      width: 1199,
      height: 600,
    };
    let new = Size {
      width: 1200,
      height: 650,
    };
    let rounded = Size {
      width: 1200,
      height: 600,
    };
    assert_eq!(viewport_change(old, old), Ok(ViewportChange::Unchanged));
    assert_eq!(viewport_change(old, near), Ok(ViewportChange::Refit));
    assert_eq!(
      viewport_change(near, new),
      Ok(ViewportChange::Resize(rounded))
    );
    assert_eq!(
      viewport_change(new, old),
      Ok(ViewportChange::Resize(Size {
        width: 1000,
        height: 600
      }))
    );
  }

  #[test]
  fn page_clicks_follow_the_visible_area_after_a_resize() {
    let height = f64::from(toolbar::HEIGHT);
    let viewport = Size {
      width: 1199,
      height: 600,
    };
    let center = Point {
      x: 599.0,
      y: height + 300.0,
    };
    assert_eq!(
      page_position(viewport, center),
      Ok(Some(Point { x: 500.0, y: 300.0 }))
    );

    for outside in [
      Point { x: 98.0, y: height },
      Point {
        x: 1099.0,
        y: height,
      },
      Point {
        x: 99.0,
        y: height - 1.0,
      },
      Point {
        x: 99.0,
        y: height + 600.0,
      },
      Point {
        x: f64::NAN,
        y: height,
      },
    ] {
      assert_eq!(page_position(viewport, outside), Ok(None));
    }

    let taller = Size {
      width: 1100,
      height: 675,
    };
    let middle = Point {
      x: 550.0,
      y: height + 337.0,
    };
    assert_eq!(
      page_position(taller, middle),
      Ok(Some(Point { x: 500.0, y: 300.0 }))
    );
  }

  #[test]
  fn nearby_window_sizes_share_a_viewport_and_keep_the_page_proportions() {
    let first = Size {
      width: 1100,
      height: 675,
    };
    let second = Size {
      width: 1199,
      height: 600,
    };
    let Ok(content) = content_viewport(first);
    assert_eq!(
      content,
      Size {
        width: 1000,
        height: 600
      }
    );
    assert_eq!(content_viewport(second), Ok(content));

    let Ok(tall) = fitted_page(first, content);
    assert_eq!(
      tall.size,
      Size {
        width: 1100,
        height: 660
      }
    );
    assert_eq!(tall.at, Point { x: 0, y: 7 });

    let Ok(wide) = fitted_page(second, content);
    assert_eq!(wide.size, content);
    assert_eq!(wide.at, Point { x: 99, y: 0 });
  }

  #[test]
  fn installed_alternatives_are_preferred_over_chromium() {
    let mut programs = RendererPrograms {
      chromium: Some(PathBuf::from("chromium-worker")),
      servo: None,
      webkit: None,
      private: PrivateChromium::default(),
    };
    assert!(matches!(programs.preferred(), Ok(Renderer::Chromium)));
    programs.webkit = Some(PathBuf::from("webkit-worker"));
    assert!(matches!(programs.preferred(), Ok(Renderer::WebKit)));
    assert!(matches!(
      programs.initial_engine(Some("chromium")),
      Ok(Renderer::Chromium)
    ));
    programs.servo = Some(PathBuf::from("servo-worker"));
    assert!(matches!(programs.preferred(), Ok(Renderer::Servo)));
    programs.chromium = None;
    assert!(matches!(programs.preferred(), Ok(Renderer::Servo)));
    programs.servo = None;
    assert!(matches!(programs.preferred(), Ok(Renderer::WebKit)));
  }

  struct Installation(PathBuf, Option<PathBuf>);

  impl WorkerLocations for Installation {
    fn home(&self) -> Result<Option<PathBuf>, Never> {
      Ok(self.1.clone())
    }

    fn current_executable(&self) -> io::Result<PathBuf> {
      Ok(self.0.join("console-application-browser"))
    }

    fn absolute(&self, worker: &Path) -> io::Result<PathBuf> {
      LocalPrograms.absolute(worker)
    }

    fn staged_worker(&self, _: Renderer) -> Result<Option<PathBuf>, Never> {
      Ok(None)
    }

    fn metadata(&self, at: &Path) -> io::Result<std::fs::Metadata> {
      LocalFiles::run(filesystem::metadata(at))
    }
  }

  #[test]
  fn sandboxed_workers_keep_the_launch_directory_for_relative_paths() -> io::Result<()> {
    let mut installation = Installation(PathBuf::from("/build"), None);
    let programs = RendererPrograms::discover(
      RendererOverrides {
        chromium: Some("/installed/chromium"),
        servo: Some("crates/servo/target/debug/worker"),
        webkit: None,
      },
      WorkerPaths::Requested,
    )
    .run(&mut installation)?;

    assert_eq!(
      programs.chromium.as_deref(),
      Some(Path::new("/installed/chromium"))
    );
    let launch = LocalPrograms.absolute(Path::new("."))?;
    assert_eq!(
      programs.servo,
      Some(launch.join("crates/servo/target/debug/worker"))
    );
    Ok(())
  }

  #[test]
  fn restored_worker_paths_can_fall_back_to_the_current_installation() -> io::Result<()> {
    let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("browser-restored-worker"),
    )
    .map_err(io::Error::other)?;
    let worker = at.join("console-browser-renderer-chromium");
    LocalFiles::run(console_operating_system_atomic_writes::whole(&worker, b""))
      .map_err(io::Error::other)?;
    let mut installation = Installation(at, None);
    let programs = RendererPrograms::discover(
      RendererOverrides {
        chromium: Some("missing-browser-worker"),
        servo: None,
        webkit: None,
      },
      WorkerPaths::Restored,
    )
    .run(&mut installation)?;

    assert_eq!(programs.chromium, Some(worker));
    LocalFiles::run(filesystem::remove_folder_tree(installation.0))
  }

  #[test]
  fn selected_engines_replace_system_workers_and_survive_session_restore() -> io::Result<()> {
    use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

    let home = LocalTemporaryDirectories::run(private("browser-engine-selection"))
      .map_err(io::Error::other)?;
    let Ok(tree) = filesystem::TemporaryPath::directory(home, |path, failure| {
      eprintln!("{} — {failure}", path.display());
    });
    let bin = tree.join(".local/state/console-setup/browser-engines/bin");

    for engine in [Renderer::WebKit, Renderer::Servo] {
      let worker = bin.join(WorkerFile(engine));
      LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
        &worker, b"",
      ))
      .map_err(io::Error::other)?;
    }

    let mut installation =
      Installation(PathBuf::from("/usr/local/bin"), Some(tree.to_path_buf()));
    let programs = RendererPrograms::discover(
      RendererOverrides {
        chromium: Some("missing-browser-worker"),
        servo: None,
        webkit: None,
      },
      WorkerPaths::Restored,
    )
    .run(&mut installation)?;
    assert_eq!(
      programs.available(),
      Ok(vec![Renderer::WebKit, Renderer::Servo])
    );
    assert!(matches!(programs.preferred(), Ok(Renderer::Servo)));
    Ok(())
  }

  #[test]
  fn page_keys_carry_logical_input() {
    for (key, name) in [
      (Keysym::KP_Enter, "Return"),
      (Keysym::Return, "Return"),
      (Keysym::ISO_Left_Tab, "Tab"),
      (Keysym::Tab, "Tab"),
      (Keysym::BackSpace, "BackSpace"),
      (Keysym::Delete, "Delete"),
      (Keysym::Escape, "Escape"),
      (Keysym::Home, "Home"),
      (Keysym::End, "End"),
      (Keysym::Page_Up, "Page_Up"),
      (Keysym::Page_Down, "Page_Down"),
      (Keysym::Left, "Left"),
      (Keysym::Right, "Right"),
      (Keysym::Up, "Up"),
      (Keysym::Down, "Down"),
    ] {
      assert_eq!(page_key(key), Ok(Some(name)));
    }

    assert_eq!(page_key(Keysym::XF86Launch9), Ok(None));
    assert_eq!(page_key(Keysym::F9), Ok(None));
  }

  #[test]
  fn desktop_links_drop_tracking_without_reencoding_the_destination() {
    for (url, expected) in [
      (
        "https://example.org/?fbclid=1&gclid=2#top",
        "https://example.org/#top",
      ),
      (
        "example.org/?q=a+b&UtM_Source=x&q=%2f&&msclkid=3#?gclid=4",
        "https://example.org/?q=a+b&q=%2f&#?gclid=4",
      ),
      (
        "http://example.org/?utm_medium&ref=home",
        "http://example.org/?ref=home",
      ),
      (
        "https://example.org/?%66bclid=abc&%75tm_content=xyz&next=a%26b",
        "https://example.org/?next=a%26b",
      ),
    ] {
      let Ok(resolved) = resolve(url);
      assert_eq!(resolved.as_deref(), Some(expected));
    }
  }

  #[test]
  fn desktop_links_keep_their_query_and_fragment() {
    for url in [
      "http://127.0.0.1:8080/start?next=%2Fa%20b&keep=yes#top",
      "https://example.org/path?key=%23#heading",
      "https://example.org/?utm_source=x&X-Amz-Signature=abc",
      "https://example.org/?sig=xyz&fbclid=1",
      "https://example.org/?utm_medium=abc&%73ig=xyz",
      "https://example.org/?utm%zz_source=x&q=1",
      "https://example.org/?next=utm_source&gclid_extra=2#?utm_campaign=x",
      "data:text/plain,hello?gclid=1",
    ] {
      let Ok(resolved) = resolve(url);
      assert_eq!(resolved.as_deref(), Some(url));
    }
  }

  #[test]
  fn desktop_documents_accept_file_uris_and_native_paths() -> Result<(), Box<dyn Error>> {
    let file = OsString::from_vec(b"/documents/report #\xff.html".to_vec());
    let args = launch_arguments(vec![OsString::from("--"), file])
      .map_err(|_| invalid("could not read desktop arguments"))?;
    let line = console_core_arguments::read(&COMMAND, &args)?;
    let Ok(operands) = line.operands();
    let address = operands.first().and_then(|operand| {
      let Ok(address) = resolve(operand);

      address
    });
    assert_eq!(
      address.as_deref(),
      Some("file:///documents/report%20%23%FF.html")
    );
    let Ok(absolute) = resolve("/documents/report #1.html");
    assert_eq!(
      absolute.as_deref(),
      Some("file:///documents/report%20%231.html")
    );
    let url = "file://localhost/documents/report%20%231.html#heading";
    let Ok(resolved) = resolve(url);
    assert_eq!(resolved.as_deref(), Some(url));
    assert_eq!(resolve("file://remote/documents/report.html"), Ok(None));
    Ok(())
  }
}
