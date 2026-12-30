//! The Servo process drives its own event loop and publishes sealed RGBA frames.

#![forbid(unsafe_code)]

use std::cell::Cell;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use console_waiting::clock::Instant;

use console_browser_renderer::keys::PageKey;
use console_browser_renderer::tracking::{self, Access};
use console_browser_renderer::{Instruction, LocalRenderer, MAX_SIDE, invalid};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::nearest_f32_from_f64;
use console_core_state_machine::batch::Batch;
use console_core_time::{Duration, DurationArithmetic};
use console_core_web_engine::page_tools::{self, TextRequest};
use console_core_web_engine::{
  Event, FrameLayout, LoadEvent, PageCommand, PageInput, PageUpdate, Request, TabCommand,
  encoded_event,
};
use console_waiting::clock::SystemMonotonicClock;
use console_operating_system_descriptors::{WatchSource, Conditions, wait_sources};
use servo::{
  Code, DeviceIntPoint, DeviceIntRect, DeviceIntSize, DevicePoint, EventLoopWaker, InputEvent,
  InputEventId, InputEventResult, JSValue, Key, KeyState, KeyboardEvent, LoadStatus, Location,
  Modifiers, MouseButton, MouseButtonAction, MouseButtonEvent, PermissionRequest, Preferences,
  RenderingContext, Servo, ServoBuilder, ServoDelegate, SoftwareRenderingContext, Theme,
  UserContentManager, UserScript, WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder,
  WebViewDelegate, WebViewPoint, WheelDelta, WheelEvent, WheelMode,
};
use url::Url;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Servo clones the event-loop waker across threads and each clone needs the same notification pipe"
  )
)]
#[derive(Clone)]
struct Wake(Arc<OwnedFd>);

impl EventLoopWaker for Wake {
  fn clone_box(&self) -> Box<dyn EventLoopWaker> {
    Box::new(self.clone())
  }

  #[doc = "A full nonblocking pipe already has a wake queued."]
  fn wake(&self) {
    let _notification = console_operating_system_descriptors::write_available(self.0.as_ref(), &[1]);
  }
}

enum FramePublication {
  Available,
  AwaitingRelease,
}

#[derive(Clone, Copy, Default)]
enum Click {
  #[default]
  Ready,
  Sent {
    release: InputEventId,
    began: Instant,
  },
}

impl Click {
  fn handled(self, event: InputEventId) -> Result<Self, Never> {
    Ok(match self {
      Self::Ready => Self::Ready,
      Self::Sent { release, .. } => (release == event)
        .then_some(Self::Ready)
        .map_or(self, core::convert::identity),
    })
  }

  fn remaining(self) -> Result<Duration, Never> {
    let began = match self {
      Self::Ready => return Ok(Duration::ZERO),
      Self::Sent { began, .. } => began,
    };

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(began);
    Ok(Duration::from_millis(250).within_limits_subtract(elapsed))
  }
}

#[derive(Default)]
struct Updates {
  click: Cell<Click>,
  events: Cell<Vec<Event>>,
  frame: Cell<Batch<()>>,
  crashed: Cell<Option<String>>,
}

impl Updates {
  fn frame_ready(&self) -> Result<(), Never> {
    let mut pending = self.frame.get();
    let Ok(()) = pending.accumulate(());
    self.frame.set(pending);
    Ok(())
  }

  fn take_frame(&self, publication: &FramePublication) -> Result<Option<()>, Never> {
    match publication {
      FramePublication::AwaitingRelease => Ok(None),
      FramePublication::Available => self.frame.take().flush(),
    }
  }

  fn record(&self, event: Event) -> Result<(), Never> {
    let mut events = self.events.take();
    events.push(event);
    self.events.set(events);
    Ok(())
  }
}

fn reject_blocked_resource(load: WebResourceLoad) -> Result<(), Never> {
  let url = &load.request().url;
  let host = match url.host_str() {
    Some(host) => host,
    None => return Ok(()),
  };
  let Ok(access) = tracking::access(host);

  match access {
    Access::Allow => {}
    Access::Block => {
      let response = WebResourceResponse::new(url.as_url().clone());
      load.intercept(response).cancel();
    }
  }

  Ok(())
}

impl ServoDelegate for Updates {
  fn load_web_resource(&self, load: WebResourceLoad) {
    let Ok(()) = reject_blocked_resource(load);
  }
}

impl WebViewDelegate for Updates {
  fn notify_input_event_handled(&self, _: WebView, event: InputEventId, _: InputEventResult) {
    let Ok(click) = self.click.get().handled(event);
    self.click.set(click);
  }

  fn load_web_resource(&self, _: WebView, load: WebResourceLoad) {
    let Ok(()) = reject_blocked_resource(load);
  }

  fn request_permission(&self, _: WebView, request: PermissionRequest) {
    request.deny();
  }

  fn notify_url_changed(&self, _: WebView, url: Url) {
    let Ok(()) = self.record(Event::Address(url.to_string()));
  }

  fn notify_page_title_changed(&self, _: WebView, title: Option<String>) {
    let displayed = match title {
      Some(page_title) => page_title,
      None => String::new(),
    };

    let Ok(()) = self.record(Event::Title(displayed));
  }

  fn notify_load_status_changed(&self, _: WebView, status: LoadStatus) {
    let event = match status {
      LoadStatus::Started => Event::Load(LoadEvent::Started),
      LoadStatus::Complete | LoadStatus::Stopped => Event::Load(LoadEvent::Finished),
      LoadStatus::HeadParsed => return,
    };

    let Ok(()) = self.record(event);
  }

  fn notify_new_frame_ready(&self, _: WebView) {
    let Ok(()) = self.frame_ready();
  }

  fn notify_crashed(&self, _: WebView, reason: String, _: Option<String>) {
    self.crashed.set(Some(reason));
  }
}

fn bounded(size: Size<u32>) -> Result<(u32, u32), Never> {
  Ok((
    size.width.clamp(1, MAX_SIDE),
    size.height.clamp(1, MAX_SIDE),
  ))
}

fn event(socket: BorrowedFd<'_>, event: Event, frame: Option<&OwnedFd>) -> io::Result<()> {
  let Ok(line) = encoded_event(&event);
  console_browser_renderer::LocalRenderer::run(console_browser_renderer::send(
    socket, &line, frame,
  ))
}

fn send_frame(
  socket: BorrowedFd<'_>,
  view: &WebView,
  context: &SoftwareRenderingContext,
) -> io::Result<FramePublication> {
  view.paint();
  let rendered = context.size();
  let width = i32::try_from(rendered.width)
    .map_err(|_outside_device_width| invalid("invalid Servo frame size"))?;
  let height = i32::try_from(rendered.height)
    .map_err(|_outside_device_height| invalid("invalid Servo frame size"))?;
  let area = DeviceIntRect::from_origin_and_size(
    DeviceIntPoint::zero(),
    DeviceIntSize::new(width, height),
  );
  let image = context.read_to_image(area);
  context.present();

  let frame_image = match image {
    Some(rendered_image) => rendered_image,
    None => return Ok(FramePublication::Available),
  };
  let size = Size {
    width: frame_image.width(),
    height: frame_image.height(),
  };
  publish_frame(socket, size, frame_image.as_raw())
}

fn publish_frame(
  socket: BorrowedFd<'_>,
  size: Size<u32>,
  pixels: &[u8],
) -> io::Result<FramePublication> {
  let layout =
    FrameLayout::rgba(size).map_err(|_invalid_layout| invalid("invalid Servo frame layout"))?;
  let _validated_pixels = layout
    .pixels(pixels)
    .map_err(|_wrong_buffer_length| invalid("incomplete Servo frame"))?;
  let frame =
    console_browser_renderer::LocalRenderer::run(console_browser_renderer::sealed(pixels))?;
  event(socket, Event::Frame(size), Some(&frame))?;

  Ok(FramePublication::AwaitingRelease)
}

fn input_key(view: &WebView, key: Key) -> Result<(), Never> {
  for state in [KeyState::Down, KeyState::Up] {
    let event = KeyboardEvent::new_without_event(
      state,
      key.clone(),
      Code::Unidentified,
      Location::Standard,
      Modifiers::empty(),
      false,
      false,
    );
    view.notify_input_event(InputEvent::Keyboard(event));
  }

  Ok(())
}

enum NamedKey {
  Supported(Key),
  Unknown,
}

fn named_key(name: &str) -> Result<NamedKey, Never> {
  let Ok(mapping) = PageKey::named(name);
  let named = mapping.map_or(name, |entry| entry.key);

  Ok(match named.parse() {
    Ok(key) => NamedKey::Supported(key),
    Err(_unknown_key_name) => NamedKey::Unknown,
  })
}

#[doc = "The channel uses page coordinates. Servo's wheel API uses content motion."]
fn wheel_delta(Point { x, y }: Point<f64>) -> Result<WheelDelta, Never> {
  Ok(WheelDelta {
    x: -x,
    y: -y,
    z: 0.0,
    mode: WheelMode::DeltaPixel,
  })
}

fn input(
  view: &WebView,
  updates: &Updates,
  cursor: &mut WebViewPoint,
  input: PageInput,
) -> Result<(), Never> {
  match input {
    PageInput::Click(at) => return click(view, updates, cursor, at),
    PageInput::Scroll(point) => {
      let Ok(delta) = wheel_delta(point);
      view.notify_input_event(InputEvent::Wheel(WheelEvent::new(delta, *cursor)));
    }
    PageInput::Text(text) | PageInput::Paste(text) => {
      let Ok(()) = input_key(view, Key::Character(text));
    }
    PageInput::Key(name) => return key(view, &name),
  }

  Ok(())
}

fn click(
  view: &WebView,
  updates: &Updates,
  cursor: &mut WebViewPoint,
  Point { x, y }: Point<f64>,
) -> Result<(), Never> {
  let Ok(horizontal) = nearest_f32_from_f64(x);
  let Ok(vertical) = nearest_f32_from_f64(y);
  *cursor = WebViewPoint::Device(DevicePoint::new(horizontal, vertical));

  let button = |action| {
    InputEvent::MouseButton(MouseButtonEvent::new(action, MouseButton::Primary, *cursor))
  };
  view.notify_input_event(button(MouseButtonAction::Down));
  let release = view.notify_input_event(button(MouseButtonAction::Up));
  let Ok(began) = SystemMonotonicClock::observe();
  updates.click.set(Click::Sent { release, began });
  Ok(())
}

fn key(view: &WebView, name: &str) -> Result<(), Never> {
  let Ok(named) = named_key(name);

  match named {
    NamedKey::Supported(supported) => input_key(view, supported),
    NamedKey::Unknown => Ok(()),
  }
}

fn tab_command(view: &WebView, command: TabCommand) -> Result<(), Never> {
  match command {
    TabCommand::Back => {
      let _navigation = view.go_back(1);
    }
    TabCommand::Forward => {
      let _navigation = view.go_forward(1);
    }
    TabCommand::Stop => {
      let Ok(script) = page_tools::stop();
      view.evaluate_javascript(&script, |_| {});
    }
    TabCommand::ClosePopup | TabCommand::Visible(_) => {}
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Servo keeps static page callbacks that must post their replies to the WebView delegate's event queue"
  )
)]
fn page_command(
  view: &WebView,
  updates: &Rc<Updates>,
  command: PageCommand,
) -> Result<(), Never> {
  match command {
    PageCommand::Tab(tab) => return tab_command(view, tab),
    PageCommand::Zoom(percent) => view.set_page_zoom(f32::from(percent.clamp(25, 300)) / 100.0),
    PageCommand::Find { text, direction } => {
      let Ok(search) = page_tools::find(&text, direction);
      let destination = Rc::clone(updates);
      view.evaluate_javascript(&search, move |result| {
        let found = matches!(result, Ok(JSValue::Boolean(true)));
        let Ok(()) = destination.record(Event::Update(PageUpdate::FindResult(found)));
      });
    }
    PageCommand::Upload { .. } => {}
    PageCommand::Extract(request) => {
      let destination = Rc::clone(updates);
      return extract_text(view, request, move |event| {
        let Ok(()) = destination.record(event);
      });
    }
  }

  Ok(())
}

fn extract_text(
  view: &WebView,
  request: TextRequest,
  publish: impl FnOnce(Event) + 'static,
) -> Result<(), Never> {
  let Ok(script) = request.script();
  view.evaluate_javascript(&script, move |result| {
    let text = match result {
      Ok(JSValue::String(text)) => text,
      Ok(
        JSValue::Undefined
        | JSValue::Null
        | JSValue::Boolean(_)
        | JSValue::Number(_)
        | JSValue::Element(_)
        | JSValue::ShadowRoot(_)
        | JSValue::Frame(_)
        | JSValue::Window(_)
        | JSValue::Array(_)
        | JSValue::Object(_),
      ) => String::new(),
      Err(fault) => {
        console_core_logging::debug!("Servo text extraction failed: {fault:?}");

        String::new()
      }
    };
    let Ok(reply) = request.reply(text);
    publish(reply);
  });
  Ok(())
}

enum PollProgress {
  Continue,
  Disconnected,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the renderer borrows the same delegate handle that Servo requires for its callbacks"
  )
)]
struct Renderer<'a> {
  socket: BorrowedFd<'a>,
  wake_reader: BorrowedFd<'a>,
  servo: &'a Servo,
  context: &'a SoftwareRenderingContext,
  view: &'a WebView,
  updates: &'a Rc<Updates>,
  cursor: WebViewPoint,
  publication: FramePublication,
}

impl Renderer<'_> {
  fn publish_updates(&mut self) -> io::Result<()> {
    self.servo.spin_event_loop();

    match self.updates.crashed.take() {
      Some(reason) => return Err(io::Error::other(reason)),
      None => {}
    }

    for update in self.updates.events.take() {
      event(self.socket, update, None)?;
    }

    self.publish_picture()
  }

  fn publish_picture(&mut self) -> io::Result<()> {
    let Ok(frame) = self.updates.take_frame(&self.publication);

    match frame {
      Some(()) => {
        let publication = send_frame(self.socket, self.view, self.context)?;
        self.publication = publication;
      }
      None => {}
    }

    Ok(())
  }

  fn receive_request(&mut self) -> io::Result<()> {
    let instruction = LocalRenderer::run(console_browser_renderer::instruction(self.socket))?;

    match instruction {
      Some(Instruction::Release) => self.publication = FramePublication::Available,
      Some(Instruction::Command(request)) => {
        let Ok(()) = self.control(request);
      }
      None => {}
    }

    Ok(())
  }

  fn control(&mut self, request: Request) -> Result<(), Never> {
    match request {
      Request::Open(address) => return self.open(&address),
      Request::Resize(size) => {
        let Ok(viewport) = bounded(size);
        self.view.resize(From::from(viewport));
      }
      Request::Reload => self.view.reload(),
      Request::Input(action) => return input(self.view, self.updates, &mut self.cursor, action),
      Request::Command(command) => return page_command(self.view, self.updates, command),
    }

    Ok(())
  }

  fn open(&self, address: &str) -> Result<(), Never> {
    match address.parse() {
      Ok(url) => self.view.load(url),
      Err(error) => console_core_logging::error!("invalid Servo address: {error}"),
    }

    Ok(())
  }

  fn handle_events(&mut self) -> io::Result<PollProgress> {
    self.publish_updates()?;
    let events = self.wait()?;

    match events {
      Some((commands, wake)) => {
        let Ok(()) = self.woken(wake);

        self.dispatch(commands)
      }
      None => Ok(PollProgress::Continue),
    }
  }

  fn command_interest(&self) -> io::Result<(Conditions, Option<console_core_time::Duration>)> {
    let Ok(remaining) = self.updates.click.get().remaining();

    match remaining.cmp(&Duration::ZERO) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
        self.updates.click.set(Click::Ready);
        Ok((Conditions::READABLE, None))
      }
      std::cmp::Ordering::Greater => {
        let timeout = remaining;
        Ok((Conditions::EMPTY, Some(timeout)))
      }
    }
  }

  fn wait(&self) -> io::Result<Option<(Conditions, Conditions)>> {
    let (interest, timeout) = self.command_interest()?;
    let (command_events, wake_events) = {
      let mut sources = [
        WatchSource::from((&self.socket, interest)),
        WatchSource::from((&self.wake_reader, Conditions::READABLE)),
      ];

      match wait_sources(&mut sources, timeout.as_ref()) {
        Ok(_ready_sources) => {}
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::Interrupted) {
          std::cmp::Ordering::Equal => return Ok(None),
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
        },
      }

      let [commands, signal] = sources;
      (commands.observed, signal.observed)
    };

    Ok(Some((command_events, wake_events)))
  }

  fn dispatch(&mut self, command_events: Conditions) -> io::Result<PollProgress> {
    match (
      command_events & (Conditions::CLOSED | Conditions::FAILED) != Conditions::EMPTY,
      command_events & Conditions::READABLE == Conditions::READABLE,
    ) {
      (true, true | false) => return Ok(PollProgress::Disconnected),
      (false, true) => self.receive_request()?,
      (false, false) => {}
    }

    Ok(PollProgress::Continue)
  }

  fn woken(&self, wake_events: Conditions) -> Result<(), Never> {
    match WakeSignal::from(wake_events & Conditions::READABLE == Conditions::READABLE) {
      WakeSignal::Received => {
        let _notification_bytes = console_operating_system_descriptors::read_available(self.wake_reader, &mut [0_u8; 1024]);
      }
      WakeSignal::Idle => {}
    }

    Ok(())
  }
}

enum WakeSignal {
  Received,
  Idle,
}

impl From<bool> for WakeSignal {
  fn from(received: bool) -> Self {
    match received {
      true => Self::Received,
      false => Self::Idle,
    }
  }
}

impl Iterator for Renderer<'_> {
  type Item = io::Result<()>;

  fn next(&mut self) -> Option<Self::Item> {
    match self.handle_events() {
      Ok(PollProgress::Continue) => Some(Ok(())),
      Ok(PollProgress::Disconnected) => None,
      Err(renderer_failure) => Some(Err(renderer_failure)),
    }
  }
}

fn startup(socket: BorrowedFd<'_>) -> io::Result<(Size<u32>, Url)> {
  let page = LocalRenderer::run(console_browser_renderer::opening_page(socket))?;
  let url = page.address.parse().map_err(io::Error::other)?;

  Ok((page.viewport, url))
}

fn initialize_tls() -> io::Result<()> {
  rustls::crypto::aws_lc_rs::default_provider()
    .install_default()
    .map_err(|_provider_already_installed| io::Error::other("could not initialize TLS"))
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Servo receives owned waker clones and shares its rendering context and delegate with the parent event loop"
  )
)]
#[must_use]
fn run<Channel: AsFd>() -> impl console_browser_renderer::Effect<(), io::Error, Channel> {
  move |channel: &mut Channel| {
    let socket = channel.as_fd();
    let (size, url) = startup(socket)?;
    initialize_tls()?;
    let (wake_reader, wake_writer) = console_operating_system_descriptors::notification_pipe()?;
    let Ok(viewport) = bounded(size);
    let software_context =
      SoftwareRenderingContext::new(From::from(viewport)).map_err(|error| {
        io::Error::other(format!("cannot initialize Servo rendering: {error:?}"))
      })?;
    let context = Rc::new(software_context);
    let servo = ServoBuilder::default()
      .event_loop_waker(Box::new(Wake(Arc::new(wake_writer))))
      .preferences(Preferences {
        dom_bluetooth_enabled: false,
        dom_canvas_capture_enabled: false,
        dom_canvas_text_enabled: false,
        dom_gamepad_enabled: false,
        dom_geolocation_enabled: false,
        dom_offscreen_canvas_enabled: false,
        dom_touch_events_legacy_apis_enabled: false,
        dom_webgl2_enabled: false,
        dom_webgpu_enabled: false,
        dom_webrtc_enabled: false,
        intl_locale_override: "en-US".to_owned(),
        webgl_testing_context_creation_error: true,
        ..Preferences::default()
      })
      .build();
    let updates = Rc::new(Updates::default());
    servo.set_delegate(updates.clone());
    let manager = Rc::new(UserContentManager::new(&servo));
    manager.add_script(Rc::new(UserScript::from(tracking::SCRIPT.to_owned())));
    let view = WebViewBuilder::new(&servo, context.clone())
      .url(url)
      .user_content_manager(manager)
      .delegate(updates.clone())
      .build();
    view.notify_theme_change(Theme::Dark);

    let requests = Renderer {
      socket,
      wake_reader: wake_reader.as_fd(),
      servo: &servo,
      context: &context,
      view: &view,
      updates: &updates,
      cursor: WebViewPoint::Device(DevicePoint::new(0.0, 0.0)),
      publication: FramePublication::Available,
    };

    requests.into_iter().try_for_each(|result| result)
  }
}

fn main() -> ExitCode {
  let result = console_browser_renderer::Effect::run(run(), &mut std::io::stdin());
  let Ok(exit) = console_browser_renderer::worker_exit("Servo", result);
  exit
}

#[test]
fn ready_frames_coalesce_until_the_previous_picture_is_released() {
  let updates = Updates::default();
  let Ok(()) = updates.frame_ready();
  let Ok(()) = updates.frame_ready();
  assert_eq!(
    updates.take_frame(&FramePublication::AwaitingRelease),
    Ok(None)
  );
  assert_eq!(
    updates.take_frame(&FramePublication::Available),
    Ok(Some(()))
  );
  assert_eq!(updates.take_frame(&FramePublication::Available), Ok(None));
}
