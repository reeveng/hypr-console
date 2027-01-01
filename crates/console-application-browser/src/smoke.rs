//! Exercise the live renderer and native window against the browser fixture.

use console_operating_system_waiting::clock::Instant;
use std::io;
use std::path::{Path, PathBuf};

use console_browser_renderer::{Effect, invalid};
use console_core_geometry::{Point, Size};
use console_core_highlight::Heading;
use console_core_never::Never;
use console_device_locations::Locations;
use console_core_schema::{Identity, Schema};
use console_core_time::{Duration, ElapsedTime};
use console_core_web_engine::DownloadState;
use console_input_key_symbols::Keysym;
use console_panel_user_interface::ui::browsing::{Control, WindowInput};
use console_panel_user_interface::ui::surface::{KeyPress, PhysicalKeyPress, PointerEvent};

use super::{
  Browser, FileAction, FileProgress, NewTab, PageLoad, Renderer, content_viewport, download_view,
  downloads, fitted_page, toolbar,
};

pub(super) enum CheckProgress {
  Pending,
  Complete,
}

enum DownloadCheck {
  Link(String),
  Address(String),
  Catalogue,
  Trashing {
    removed: downloads::Id,
    kept: downloads::Id,
  },
}

fn typed(key: Keysym) -> Result<PhysicalKeyPress, Never> {
  let Ok(translated) = KeyPress::unmodified(key);
  Ok(PhysicalKeyPress {
    code: 0,
    depressed_modifiers: 0,
    translated,
  })
}

struct CheckedDownloads {
  first: downloads::Id,
  second: downloads::Id,
  paths: [PathBuf; 2],
}

fn open_download(view: &mut download_view::View) -> io::Result<downloads::Id> {
  let Ok(_focused) = view.input(WindowInput::Control(Control::Toward(Heading::Down)));
  let Ok(action) = view.input(WindowInput::Control(Control::Activate));

  match action {
    download_view::Action::Open(download_view::Target::File(id)) => Ok(id),
    download_view::Action::Handled
    | download_view::Action::Dismiss
    | download_view::Action::Refresh
    | download_view::Action::Open(download_view::Target::Folder)
    | download_view::Action::File { .. } => {
      Err(invalid("download catalogue did not open the focused file"))
    }
  }
}

impl CheckedDownloads {
  fn search(browser: &mut Browser) -> io::Result<Self> {
    for character in "report ordinary.test".chars() {
      let Ok(key) = Keysym::from_char(character);
      let Ok(press) = typed(key);
      browser.window_key(press)?;
    }

    let view = &mut browser.download_view;
    let Ok(count) = view.count();

    match count {
      2 => Self::open(view),
      _ => Err(invalid(
        "catalogue search did not find both fixture downloads",
      )),
    }
  }

  fn open(view: &mut download_view::View) -> io::Result<Self> {
    let first = open_download(view)?;
    let second = open_download(view)?;
    let () = (first != second)
      .then_some(())
      .ok_or_else(|| invalid("download catalogue did not resolve separate files by ID"))?;
    let paths = Self::paths(view, &first, &second)?;
    Self::reveal(view, &second)?;
    println!("The native download catalogue found and resolved both IDs.");
    Ok(Self {
      first,
      second,
      paths,
    })
  }

  fn paths(
    view: &download_view::View,
    first: &downloads::Id,
    second: &downloads::Id,
  ) -> io::Result<[PathBuf; 2]> {
    let first_path = view.file(first)?;
    let second_path = view.file(second)?;
    let expected = Some(std::ffi::OsStr::new("report.txt"));

    for path in [&first_path, &second_path] {
      let Ok(report) = Identity::SCHEMA.when_equivalent(&path.file_name(), &expected, || ());
      let () =
        report.ok_or_else(|| invalid("catalogue did not open the expected fixture paths"))?;
    }

    Ok([first_path, second_path])
  }

  fn reveal(view: &mut download_view::View, expected: &downloads::Id) -> io::Result<()> {
    let Ok(_menu) = view.input(WindowInput::Control(Control::Toward(Heading::Right)));
    let Ok(reveal) = view.input(WindowInput::Control(Control::Activate));

    Self::selected(&reveal, expected, FileAction::Reveal)
  }

  fn selected(
    action: &download_view::Action,
    expected: &downloads::Id,
    operation: FileAction,
  ) -> io::Result<()> {
    let selected = match action {
      download_view::Action::File { id, action: chosen } => Some((id, *chosen)),
      download_view::Action::Handled
      | download_view::Action::Dismiss
      | download_view::Action::Refresh
      | download_view::Action::Open(_) => None,
    };
    let Ok(correct) =
      Identity::SCHEMA.when_equivalent(&selected, &Some((expected, operation)), || ());
    correct.ok_or_else(|| invalid("the catalogue did not select the focused file action"))
  }

  fn trash(self, browser: &mut Browser, root: &Path) -> io::Result<DownloadCheck> {
    for path in self.paths {
      let () = (path.parent().and_then(Path::parent) == Some(root))
        .then_some(())
        .ok_or_else(|| invalid("trash check needs paths in its private fixture"))?;
    }

    let view = &mut browser.download_view;
    let Ok(_menu) = view.input(WindowInput::Control(Control::Toward(Heading::Right)));
    let Ok(_select) = view.input(WindowInput::Control(Control::Toward(Heading::Down)));
    let Ok(trash) = view.input(WindowInput::Control(Control::Activate));
    Self::selected(&trash, &self.second, FileAction::Trash)?;
    browser.download_action(trash)?;
    let Ok(progress) = browser.download_view.file_busy();
    let () = (progress == FileProgress::Working)
      .then_some(())
      .ok_or_else(|| invalid("the catalogue did not queue Move to Trash"))?;

    Ok(DownloadCheck::Trashing {
      removed: self.second,
      kept: self.first,
    })
  }
}

impl DownloadCheck {
  fn phase(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Link(_) => "downloading the clicked link",
      Self::Address(_) => "returning from the address download",
      Self::Catalogue => "opening the catalogue",
      Self::Trashing { .. } => "moving the report to Trash",
    })
  }

  fn begin(browser: &mut Browser) -> io::Result<Self> {
    let page = browser.active.address.clone();
    let Ok(press) = page_press(browser.viewport, Point { x: 40, y: 96 });
    browser.pointer(press)?;
    Ok(Self::Link(page))
  }

  fn downloaded(browser: &Browser) -> io::Result<CheckProgress> {
    let notice = browser
      .download_notice
      .as_ref()
      .map(|value| (value.state, value.name.as_str()));

    match notice {
      Some((DownloadState::Failed, name)) => {
        Err(io::Error::other(format!("fixture download failed: {name}")))
      }
      Some((DownloadState::Saved, "report.txt")) => Ok(CheckProgress::Complete),
      Some((DownloadState::Started | DownloadState::Saved, _)) | None => {
        Ok(CheckProgress::Pending)
      }
    }
  }

  fn advance(
    &mut self,
    browser: &mut Browser,
    trash_root: Option<&Path>,
  ) -> io::Result<CheckProgress> {
    let next = match self {
      Self::Catalogue => return self.catalogue(browser, trash_root),
      Self::Trashing { removed, kept } => return Self::trashed(browser, removed, kept),
      Self::Link(page) => Self::open_second(browser, page),
      Self::Address(page) => Self::returned(browser, page),
    };

    self.transition(next)
  }

  fn transition(&mut self, next: io::Result<Option<Self>>) -> io::Result<CheckProgress> {
    let stage = next?;

    match stage {
      Some(check) => *self = check,
      None => {}
    }

    Ok(CheckProgress::Pending)
  }

  fn open_second(browser: &mut Browser, page: &str) -> io::Result<Option<Self>> {
    let progress = Self::downloaded(browser)?;

    match progress {
      CheckProgress::Pending => return Ok(None),
      CheckProgress::Complete => {}
    }

    let host = page
      .strip_suffix("/page")
      .ok_or_else(|| invalid("unexpected fixture URL"))?;
    browser.download_notice = None;
    browser.open(&format!("{host}/download/second"))?;
    Ok(Some(Self::Address(page.to_owned())))
  }

  fn returned(browser: &mut Browser, page: &str) -> io::Result<Option<Self>> {
    let progress = Self::downloaded(browser)?;

    match (
      progress,
      page == browser.active.address,
      browser.active.loading,
    ) {
      (CheckProgress::Complete, true, PageLoad::Ready) => {
        browser.navigation_command(super::browsing::Navigation::Downloads)?;
        Ok(Some(Self::Catalogue))
      }
      _ => Ok(None),
    }
  }

  fn catalogue(
    &mut self,
    browser: &mut Browser,
    trash_root: Option<&Path>,
  ) -> io::Result<CheckProgress> {
    let Ok(visible) = browser.download_view.visibility();
    let Ok(available) = browser.download_view.availability();

    match (visible, available) {
      (download_view::Visibility::Hidden, _) => {
        return Err(invalid("Ctrl+J did not open the download catalogue"));
      }
      (_, download_view::Availability::Pending) => return Ok(CheckProgress::Pending),
      (_, download_view::Availability::Ready) => {}
    }

    let files = CheckedDownloads::search(browser)?;
    self.handle_files(browser, files, trash_root)
  }

  fn handle_files(
    &mut self,
    browser: &mut Browser,
    files: CheckedDownloads,
    trash_root: Option<&Path>,
  ) -> io::Result<CheckProgress> {
    match trash_root {
      Some(root) => {
        let next = files.trash(browser, root)?;
        *self = next;
        Ok(CheckProgress::Pending)
      }
      None => Self::verify_icon(browser),
    }
  }

  fn trashed(
    browser: &mut Browser,
    removed: &downloads::Id,
    kept: &downloads::Id,
  ) -> io::Result<CheckProgress> {
    let view = &browser.download_view;
    let Ok(busy) = view.file_busy();
    let Ok(available) = view.availability();

    match (busy, available) {
      (FileProgress::Idle, download_view::Availability::Ready) => {}
      (FileProgress::Working, _) | (_, download_view::Availability::Pending) => {
        return Ok(CheckProgress::Pending);
      }
    }

    let Ok(count) = view.count();
    let () = (count == 1)
      .then_some(())
      .ok_or_else(|| invalid("the catalogue should contain one report after Trash"))?;
    let _retained = view.file(kept)?;
    Self::missing(view, removed)?;
    Self::verify_icon(browser)
  }

  fn missing(view: &download_view::View, removed: &downloads::Id) -> io::Result<()> {
    match view.file(removed) {
      Ok(_path) => Err(invalid("the trashed download is still in the catalogue")),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
      },
    }
  }

  fn verify_icon(browser: &mut Browser) -> io::Result<CheckProgress> {
    let Ok(center) = browser.toolbar.downloads_center();
    let Ok(point) = center.map(f64::from);
    let icon = <(f64, f64)>::from(point);
    browser.pointer(PointerEvent::Down { at: icon })?;

    let () = matches!(
      browser.download_view.visibility(),
      Ok(download_view::Visibility::Hidden)
    )
    .then_some(())
    .ok_or_else(|| invalid("the download icon did not close the catalogue"))?;

    browser.pointer(PointerEvent::Down { at: icon })?;

    let () = matches!(
      browser.download_view.visibility(),
      Ok(download_view::Visibility::Visible)
    )
    .then_some(())
    .ok_or_else(|| invalid("the download icon did not open the catalogue"))?;

    Ok(CheckProgress::Complete)
  }
}

enum InputCheck {
  Page,
  Click,
  Text,
  Scroll,
}

impl InputCheck {
  fn phase(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Page => "waiting to click the page input",
      Self::Click => "focusing the page input",
      Self::Text => "typing into the page",
      Self::Scroll => "scrolling the page",
    })
  }

  fn advance(&mut self, browser: &mut Browser) -> io::Result<CheckProgress> {
    let action = match (&self, browser.active.title.as_str()) {
      (Self::Page, "Console browser test") => {
        let Ok(click) = page_press(browser.viewport, Point { x: 40, y: 40 });
        browser.pointer(click).map(|_| Self::Click)
      }
      (Self::Click, "Console browser input focused") => {
        let Ok(press) = typed(Keysym::z);
        browser.window_key(press).map(|_| Self::Text)
      }
      (Self::Text, "Console browser input typed") => browser
        .pointer(PointerEvent::Scrolled { by: 120.0 })
        .map(|_| Self::Scroll),
      (Self::Scroll, "Console browser scrolled down") => {
        println!(
          "{} handled a click, text input and scrolling down",
          browser.active.renderer
        );
        return Ok(CheckProgress::Complete);
      }
      _ => return Ok(CheckProgress::Pending),
    };

    self.sent(action)
  }

  fn sent(&mut self, action: io::Result<Self>) -> io::Result<CheckProgress> {
    let next = action?;
    *self = next;
    Ok(CheckProgress::Pending)
  }
}

#[must_use]
fn page_press(
  viewport: Size<u32>,
  at: Point<u32>,
) -> core::result::Result<PointerEvent, console_core_never::Never> {
  let Ok(content) = content_viewport(viewport);
  let Ok(visible) = fitted_page(viewport, content);

  Ok(PointerEvent::Down {
    at: (
      f64::from(visible.at.x)
        + f64::from(at.x) * f64::from(visible.size.width) / f64::from(content.width),
      f64::from(toolbar::HEIGHT)
        + f64::from(visible.at.y)
        + f64::from(at.y) * f64::from(visible.size.height) / f64::from(content.height),
    ),
  })
}

enum Stage {
  Initial,
  Input(InputCheck),
  Return,
  Tabs(TabCheck),
  Downloads(DownloadCheck),
}

enum TabCheck {
  Fresh,
  Private { previous: u32 },
  Restored,
}

impl TabCheck {
  fn phase(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Fresh => "checking a fresh tab",
      Self::Private { .. } => "checking a private tab",
      Self::Restored => "returning to the standard tab",
    })
  }

  fn advance(&self, browser: &mut Browser) -> io::Result<Stage> {
    match self {
      Self::Fresh => Self::open_private(browser),
      Self::Private { previous } => {
        let Ok(()) = browser.select_tab(*previous, super::PreviousTab::Close);
        Ok(Stage::Tabs(Self::Restored))
      }
      Self::Restored => DownloadCheck::begin(browser).map(Stage::Downloads),
    }
  }

  fn open_private(browser: &mut Browser) -> io::Result<Stage> {
    let previous = browser.active.id;
    let address = browser.active.address.clone();
    browser.new_tab(NewTab::Private)?;
    browser.open(&address)?;
    Ok(Stage::Tabs(Self::Private { previous }))
  }
}

impl Stage {
  fn phase(&self) -> Result<&'static str, Never> {
    match self {
      Self::Initial => Ok("rendering the initial page"),
      Self::Input(input) => input.phase(),
      Self::Return => Ok("switching back to Chromium"),
      Self::Tabs(check) => check.phase(),
      Self::Downloads(check) => check.phase(),
    }
  }
}

pub(super) struct SmokeCheck {
  engine: Renderer,
  deadline: Instant,
  stage: Stage,
  trash_root: Option<PathBuf>,
}

pub(super) struct SmokeConfiguration {
  duration: Duration,
  trash_root: Option<PathBuf>,
}

impl SmokeConfiguration {
  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn read<Dependency: Locations>(
    engine: Renderer,
  ) -> impl Effect<Self, Never, Dependency> {
    move |locations: &mut Dependency| {
      let Ok(timeout) = locations.variable_text("CONSOLE_BROWSER_CHECK_TIMEOUT");
      let Ok(duration) = Self::timeout(engine, timeout.as_deref());
      let Ok(trash) = locations.variable("CONSOLE_BROWSER_CHECK_TRASH_ROOT");

      Ok(Self {
        duration,
        trash_root: trash.map(PathBuf::from),
      })
    }
  }

  fn timeout(engine: Renderer, value: Option<&str>) -> Result<Duration, Never> {
    let default = match engine {
      Renderer::WebKit => 100,
      Renderer::Chromium | Renderer::Servo => 40,
    };

    let parsed = value.map(str::parse::<u64>).transpose();
    let seconds = match parsed {
      Ok(Some(seconds)) => seconds,
      Ok(None) => default,
      Err(fault) => {
        console_core_logging::debug!("invalid browser check timeout {value:?}: {fault}");
        default
      }
    };
    Ok(Duration::from_secs(seconds))
  }
}

impl SmokeCheck {
  pub(super) fn new(
    engine: Renderer,
    now: Instant,
    configuration: SmokeConfiguration,
  ) -> io::Result<Self> {
    let SmokeConfiguration {
      duration,
      trash_root,
    } = configuration;
    let deadline = now
      .checked_add(duration)
      .ok_or_else(|| io::Error::other("browser check deadline is too far away"))?;

    Ok(Self {
      engine,
      deadline,
      stage: Stage::Initial,
      trash_root,
    })
  }

  pub(super) fn advance(&mut self, browser: &mut Browser) -> io::Result<CheckProgress> {
    let Ok(connection) = browser.active.connection.worker();
    let _worker = connection.ok_or_else(|| io::Error::other(browser.active.title.clone()))?;

    match &mut self.stage {
      Stage::Downloads(check) => check.advance(browser, self.trash_root.as_deref()),
      Stage::Initial | Stage::Input(_) | Stage::Return | Stage::Tabs(_) => self.render(browser),
    }
  }

  fn render(&mut self, browser: &mut Browser) -> io::Result<CheckProgress> {
    let Ok(first_pixel) = browser.first_pixel();

    match (browser.active.loading, first_pixel) {
      (PageLoad::Ready, Some([12, 34, 56, 255])) => {}
      _ => return Ok(CheckProgress::Pending),
    }

    let progress = self.page_ready(browser)?;

    match progress {
      CheckProgress::Pending => Ok(CheckProgress::Pending),
      CheckProgress::Complete => self.next(browser),
    }
  }

  fn page_ready(&mut self, browser: &mut Browser) -> io::Result<CheckProgress> {
    let title = browser.active.title.as_str();

    let failure = title
      .strip_prefix("Browser ")
      .or_else(|| title.strip_prefix("Chromium exposed "));

    match (failure, &mut self.stage, title) {
      (Some(_), _, _) => Err(io::Error::other(title.to_owned())),
      (None, Stage::Input(check), _) => check.advance(browser),
      (None, _, "Console browser test") => Ok(CheckProgress::Complete),
      (None, _, _) => Ok(CheckProgress::Pending),
    }
  }

  fn next(&mut self, browser: &mut Browser) -> io::Result<CheckProgress> {
    println!(
      "{} rendered HTML, CSS and JavaScript in the Console window",
      browser.active.renderer
    );

    let stage = self.start_next(browser)?;
    self.stage = stage;
    Ok(CheckProgress::Pending)
  }

  fn start_next(&self, browser: &mut Browser) -> io::Result<Stage> {
    match (&self.stage, self.engine) {
      (Stage::Initial, engine) => browser
        .switch(engine)
        .map(|()| Stage::Input(InputCheck::Page)),
      (Stage::Input(_), Renderer::WebKit | Renderer::Servo) => {
        browser.switch(Renderer::Chromium).map(|()| Stage::Return)
      }
      (Stage::Return | Stage::Input(_), _) => Self::fresh_tab(browser),
      (Stage::Tabs(check), _) => check.advance(browser),
      (Stage::Downloads(_), _) => Err(invalid("unexpected render during the download check")),
    }
  }

  fn fresh_tab(browser: &mut Browser) -> io::Result<Stage> {
    let address = browser.active.address.clone();
    browser.default_engine = Renderer::Chromium;
    browser.new_tab(NewTab::Inherit)?;
    browser.open(&address)?;
    Ok(Stage::Tabs(TabCheck::Fresh))
  }

  pub(super) fn remaining(&self, browser: &Browser, now: Instant) -> io::Result<Duration> {
    let remaining = self.deadline.time_since_or_zero(now);

    match remaining {
      Duration::ZERO => {
        let Ok(first) = browser.first_pixel();
        let Ok(phase) = self.stage.phase();
        let download = browser.download_notice.as_ref().map(|notice| notice.state);

        Err(io::Error::other(format!(
          "{} check timed out while {phase}. Current title {:?}, pending load {}, first pixel {:?}, download {download:?}",
          browser.active.renderer,
          browser.active.title,
          browser.active.loading == PageLoad::Loading,
          first
        )))
      }
      _ => Ok(remaining),
    }
  }
}
