//! One DevTools pipe drives the private tabs in a Console Browser window.
//! Page events identify the tab when a download starts. Browser events keep
//! reporting download progress even after the originating popup closes.
//! Shut down the control socket before closing tabs, so a reload cannot reuse
//! a failed host while it is still unwinding.

use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::PathBuf;

use console_browser_renderer::privacy::Browsing;
use console_browser_renderer::{Effect, invalid};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine::SingleEffectMachine;
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use serde_json::json;

use super::context::{self, Lifecycle, Request, State};
use super::{
  Chromium, DebuggingTransport, DevtoolsEvent, Diagnostics, DownloadEvent, INBOUND_IDLE,
  LocalDebuggingTransport, Message, PageIdentifier, PageRoute, Pipe, TargetEvent, deadline,
};

const CLOSED: Conditions = {
  let Ok(hangup) = Conditions::CLOSED.union(Conditions::INPUT_CLOSED);
  let Ok(closed) = hangup.union(Conditions::FAILED);
  closed
};
const INPUT: Conditions = {
  let Ok(input) = Conditions::READABLE.union(Conditions::INPUT_CLOSED);
  input
};

struct Host {
  pipe: Pipe,
  tabs: Vec<HostedTab>,
}

struct HostedTab {
  page: Chromium,
  context: State,
}

impl HostedTab {
  fn route(&self, message: &Message) -> Result<PageRoute, Never> {
    match message {
      Message::Reply(reply) => Ok(PageRoute::from(
        reply.session.as_deref() == Some(self.page.session.as_str()),
      )),
      Message::Event(Some(session), event) => self.session_event(session, event),
      Message::Event(None, event) => self.browser_event(event),
      Message::Ignored => Ok(PageRoute::Unknown),
    }
  }

  fn session_event(&self, session: &str, event: &DevtoolsEvent) -> Result<PageRoute, Never> {
    match event {
      DevtoolsEvent::Download(DownloadEvent::Started(..) | DownloadEvent::Progress(_)) => {
        self.page.route(PageIdentifier::Session(session))
      }
      DevtoolsEvent::Download(DownloadEvent::Ended(..)) => Ok(PageRoute::Unknown),
      DevtoolsEvent::Target(_) | DevtoolsEvent::Page(_) => {
        Ok(PageRoute::from(session == self.page.session))
      }
    }
  }

  fn browser_event(&self, event: &DevtoolsEvent) -> Result<PageRoute, Never> {
    match event {
      DevtoolsEvent::Target(target) => self.target_event(target),
      DevtoolsEvent::Download(DownloadEvent::Progress(id) | DownloadEvent::Ended(id, _)) => {
        Ok(PageRoute::from(self.page.downloads.contains_key(id)))
      }
      DevtoolsEvent::Download(DownloadEvent::Started(..)) | DevtoolsEvent::Page(_) => {
        Ok(PageRoute::Unknown)
      }
    }
  }

  fn target_event(&self, event: &TargetEvent) -> Result<PageRoute, Never> {
    match event {
      TargetEvent::Created(info) => {
        let Ok(context) = self.context.id();
        Ok(PageRoute::from(
          (info.context.as_deref(), info.opener.as_deref())
            == (context, Some(self.page.target.as_str())),
        ))
      }
      TargetEvent::Changed(info) => Ok(PageRoute::from(info.id == self.page.target)),
      TargetEvent::Closed(id) => self.page.route(PageIdentifier::Target(id)),
      TargetEvent::Crashed(id) => Ok(PageRoute::from(id == &self.page.target)),
    }
  }

  fn deliver(&mut self, pipe: &mut Pipe, message: Message) -> io::Result<()> {
    match message {
      Message::Reply(reply) => self.page.reply(pipe, reply),
      Message::Event(_, event) => self.page.devtools_event(pipe, event, &SystemWallClock),
      Message::Ignored => Ok(()),
    }
  }
}

impl Host {
  fn start(
    profile: PathBuf,
    diagnostics: Diagnostics,
    transport: &mut LocalDebuggingTransport,
  ) -> io::Result<Self> {
    let mut pipe = Pipe::start(profile, diagnostics).run(transport)?;
    super::hardware::watch_browser(&mut pipe)?;
    pipe
      .call(
        None,
        "Target.setDiscoverTargets",
        json!({ "discover": true }),
      )
      .run(transport)?;
    Ok(Self {
      pipe,
      tabs: Vec::new(),
    })
  }

  fn add(&mut self, attachment: Attachment) -> io::Result<()> {
    let opened = OpeningTab::open(&mut self.pipe, attachment)?;
    self.tabs.extend(opened);

    Ok(())
  }

  fn take_tab(&mut self, position: u64) -> io::Result<HostedTab> {
    let Ok(slot_index) = index(position);

    let () = (slot_index < self.tabs.len())
      .then_some(())
      .ok_or_else(|| invalid("Chromium has no tab at that position"))?;

    let last = self
      .tabs
      .pop()
      .ok_or_else(|| invalid("Chromium host has no tabs to close"))?;
    let tab = match self.tabs.get_mut(slot_index) {
      Some(slot) => std::mem::replace(slot, last),
      None => last,
    };

    Ok(tab)
  }

  fn remove(&mut self, position: u64) -> io::Result<()> {
    let tab = self.take_tab(position)?;
    let Ok(turn) = Lifecycle::handle(tab.context, Request::Close);

    let id = match turn.effect {
      Some(context::Effect::Dispose(id)) => id,
      Some(context::Effect::Create | context::Effect::Attach(_)) | None => {
        return Err(invalid("Chromium tab has no context to dispose"));
      }
    };

    dispose(&mut self.pipe, &id)?;
    let Ok(_) = Lifecycle::handle(turn.state, Request::Disposed);
    Ok(())
  }

  fn tab_failed(&mut self, position: u64, fault: io::Error) -> io::Result<()> {
    match TabStop::from(!matches!(
      fault.kind(),
      io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
    )) {
      TabStop::Report => {
        console_core_logging::debug!("Chromium tab stopped: {fault}");
      }
      TabStop::Disconnected => {}
    }

    self.remove(position)
  }

  fn receive_tab(&mut self, control: BorrowedFd<'_>) -> io::Result<()> {
    let packet =
      console_browser_renderer::LocalRenderer::run(console_browser_renderer::receive(control))?;
    let channel = packet
      .frame
      .ok_or_else(|| invalid("Chromium tab has no channel"))?;
    let Ok(attachment) = Browsing::attachment(&packet.line);
    let (mode, _location) =
      attachment.ok_or_else(|| invalid("unrecognized Chromium host request"))?;
    console_operating_system_descriptors::nonblocking(&channel)?;
    self.add(Attachment { channel, mode })
  }

  fn owner(&self, message: &Message) -> Result<Option<u64>, Never> {
    Ok((0u64..).zip(&self.tabs).find_map(|(position, tab)| {
      let Ok(route) = tab.route(message);
      (route == PageRoute::Known).then_some(position)
    }))
  }

  fn deliver(&mut self, message: Message) -> io::Result<()> {
    let Ok(owner) = self.owner(&message);
    let position = match owner {
      Some(position) => position,
      None => return Ok(()),
    };
    let Ok(slot_index) = index(position);
    let slot = self
      .tabs
      .get_mut(slot_index)
      .ok_or_else(|| invalid("Chromium reply has no live tab"))?;
    let result = slot.deliver(&mut self.pipe, message);

    match result {
      Ok(()) => Ok(()),
      Err(fault) => self.tab_failed(position, fault),
    }
  }

  fn run(&mut self, control: BorrowedFd<'_>) -> io::Result<()> {
    iterate(self, |host| {
      Ok(match host.turn(control) {
        Ok(HostTurn::Pending) => Step::Again(host),
        Ok(HostTurn::Closed) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(fault)),
      })
    })
    .map_err(io::Error::other)?
  }

  fn turn(&mut self, control: BorrowedFd<'_>) -> io::Result<HostTurn> {
    let polled = self.poll_ready(control)?;

    match polled {
      Some(ready) => self.process(control, ready),
      None => Ok(HostTurn::Pending),
    }
  }

  fn process(&mut self, control: BorrowedFd<'_>, ready: Readiness) -> io::Result<HostTurn> {
    match ParentStatus::from(ready.parent & CLOSED != Conditions::EMPTY) {
      ParentStatus::Closed => return Ok(HostTurn::Closed),
      ParentStatus::Open => {}
    }

    self.handle_tabs(ready.tabs)?;
    self.handle_control(control, ready.parent)?;
    self.forward_reply(ready.replies)?;

    Ok(HostTurn::Pending)
  }

  fn handle_tabs(&mut self, tabs: Vec<Conditions>) -> io::Result<()> {
    for (position, flags) in tabs.into_iter().enumerate().rev() {
      let Ok(fixed) = fixed_index(position);
      self.handle_tab(fixed, flags)?;
    }

    Ok(())
  }

  fn handle_control(&mut self, control: BorrowedFd<'_>, parent: Conditions) -> io::Result<()> {
    match ParentInput::from(parent & Conditions::READABLE == Conditions::READABLE) {
      ParentInput::Ready => self.receive_tab(control),
      ParentInput::Idle => Ok(()),
    }
  }

  fn forward_reply(&mut self, replies: Conditions) -> io::Result<()> {
    let next = self.receive_reply(replies)?;

    match next {
      Some(message) => self.deliver(message),
      None => Ok(()),
    }
  }

  fn poll_ready(&self, control: BorrowedFd<'_>) -> io::Result<Option<Readiness>> {
    let mut watched = Vec::with_capacity(self.tabs.len().within_limits_add(2));
    watched.push(WatchSource::from((
      self.pipe.incoming.get_ref(),
      Conditions::READABLE,
    )));
    watched.push(WatchSource::from((&control, INPUT)));
    watched.extend(
      self
        .tabs
        .iter()
        .map(|tab| WatchSource::from((&tab.page.channel, INPUT))),
    );
    let immediate = console_core_time::Duration::default();
    let timeout = match self.pipe.pending.front() {
      Some(_queued) => immediate,
      None => self
        .pipe
        .incoming
        .buffer()
        .contains(&0)
        .then_some(immediate)
        .map_or(INBOUND_IDLE, std::convert::identity),
    };

    match classify_io(wait_sources(&mut watched, Some(&timeout))) {
      Ok(_ready) => {}
      Err((IoCondition::Interrupted, _interrupted)) => return Ok(None),
      Err((_condition, fault)) => return Err(io::Error::from(fault)),
    }

    Readiness::from_watched(&watched).map(Some)
  }

  fn handle_tab(&mut self, position: u64, ready: Conditions) -> io::Result<()> {
    match (
      ready & CLOSED != Conditions::EMPTY,
      ready & Conditions::READABLE == Conditions::READABLE,
    ) {
      (true, _) => return self.remove(position),
      (false, false) => return Ok(()),
      (false, true) => self.handle_request(position),
    }
  }

  fn handle_request(&mut self, position: u64) -> io::Result<()> {
    let Ok(slot_index) = index(position);
    let tab = self
      .tabs
      .get_mut(slot_index)
      .ok_or_else(|| invalid("Chromium request has no live tab"))?;

    match tab.page.parent_request(&mut self.pipe) {
      Ok(()) => Ok(()),
      Err(fault) => self.tab_failed(position, fault),
    }
  }

  fn receive_reply(&mut self, ready: Conditions) -> io::Result<Option<Message>> {
    match self.pipe.pending.pop_front() {
      Some(message) => return Ok(Some(message)),
      None => {}
    }

    match (
      self.pipe.incoming.buffer().contains(&0),
      ready & (Conditions::READABLE | CLOSED) != Conditions::EMPTY,
    ) {
      (false, false) => Ok(None),
      (true, _) | (false, true) => {
        let mut transport = LocalDebuggingTransport;
        let Ok(now) = transport.now();
        let reply_deadline = deadline(now)?;

        console_browser_renderer::Effect::run(self.pipe.read(reply_deadline), &mut transport)
          .map(Some)
      }
    }
  }
}

enum HostTurn {
  Pending,
  Closed,
}

struct Readiness {
  replies: Conditions,
  parent: Conditions,
  tabs: Vec<Conditions>,
}

impl Readiness {
  fn from_watched(watched: &[WatchSource<'_>]) -> io::Result<Self> {
    match watched {
      [reply, parent, tabs @ ..] => Ok(Self {
        replies: reply.observed,
        parent: parent.observed,
        tabs: tabs.iter().map(|source| source.observed).collect(),
      }),
      [] | [_] => Err(invalid("Chromium host event sources disappeared")),
    }
  }
}

pub(super) struct Attachment {
  pub(super) channel: OwnedFd,
  pub(super) mode: Browsing,
}

struct OpeningTab {
  context: State,
  request: Request,
  arguments: Option<Attachment>,
  page: Option<Chromium>,
}

impl OpeningTab {
  fn open(pipe: &mut Pipe, attachment: Attachment) -> io::Result<Option<HostedTab>> {
    let Ok(initial) = Lifecycle::initialize(&(), None);
    let starting = Self {
      context: initial.state,
      request: Request::Open,
      arguments: Some(attachment),
      page: None,
    };

    iterate((pipe, starting), |(transport, opening)| {
      Ok(match opening.advance(transport) {
        Ok(Step::Again(next)) => Step::Again((transport, next)),
        Ok(Step::Halt(tab)) => Step::Halt(Ok(tab)),
        Err(fault) => Step::Halt(Err(fault)),
      })
    })
    .map_err(io::Error::other)?
  }

  fn advance(mut self, pipe: &mut Pipe) -> io::Result<Step<Self, Option<HostedTab>>> {
    let Ok(turn) = Lifecycle::handle(self.context, self.request);
    let effect = match turn.effect {
      Some(effect) => effect,
      None => {
        return Ok(Step::Halt(self.page.map(|page| HostedTab {
          page,
          context: turn.state,
        })));
      }
    };
    let next = Self::perform(pipe, effect, &mut self.arguments, &mut self.page)?;

    Ok(Step::Again(Self {
      context: turn.state,
      request: next,
      ..self
    }))
  }

  fn perform(
    pipe: &mut Pipe,
    effect: context::Effect,
    arguments: &mut Option<Attachment>,
    page: &mut Option<Chromium>,
  ) -> io::Result<Request> {
    match effect {
      context::Effect::Create => super::create_context(pipe).map(Request::Created),
      context::Effect::Attach(id) => {
        let attachment = arguments
          .take()
          .ok_or_else(|| invalid("Chromium tab was already attached"))?;
        let Ok(next) = Self::attach(pipe, &id, attachment, page);
        Ok(next)
      }
      context::Effect::Dispose(id) => dispose(pipe, &id).map(|()| Request::Disposed),
    }
  }

  fn attach(
    pipe: &mut Pipe,
    id: &str,
    attachment: Attachment,
    page: &mut Option<Chromium>,
  ) -> Result<Request, Never> {
    Ok(match Chromium::start(pipe, id, attachment) {
      Ok(opened) => {
        *page = Some(opened);
        Request::Attached
      }
      Err(fault) => {
        console_core_logging::warn!("could not open a private Chromium tab: {fault}");
        Request::Close
      }
    })
  }
}

fn dispose(pipe: &mut Pipe, context: &str) -> io::Result<()> {
  super::LocalDebuggingTransport::run(pipe.call(
    None,
    "Target.disposeBrowserContext",
    json!({ "browserContextId": context }),
  ))?;
  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn shared(
  profile: PathBuf,
  diagnostics: Diagnostics,
  control: BorrowedFd<'_>,
) -> impl console_browser_renderer::Effect<(), io::Error, LocalDebuggingTransport> {
  move |transport: &mut LocalDebuggingTransport| {
    let mut host = Host::start(profile, diagnostics, transport)?;
    let result = host.run(control);
    let disconnected = console_operating_system::sockets::disconnect(control);

    match disconnected {
      Ok(()) => {}
      Err(fault) => console_core_logging::debug!("closing Chromium host control: {fault}"),
    }

    let () = result?;
    host.pipe.close().run(transport)
  }
}

enum TabStop {
  Report,
  Disconnected,
}

impl From<bool> for TabStop {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Report,
      false => Self::Disconnected,
    }
  }
}

enum ParentStatus {
  Closed,
  Open,
}

impl From<bool> for ParentStatus {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Closed,
      false => Self::Open,
    }
  }
}

enum ParentInput {
  Ready,
  Idle,
}

impl From<bool> for ParentInput {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Ready,
      false => Self::Idle,
    }
  }
}
