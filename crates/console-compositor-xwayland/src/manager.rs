//! X11 policy adapter. The Wayland thread owns layout, focus and placement.
//! This worker owns the X connection and all requests that need a round trip.

use super::{Close, Instruction, Observation, Placement, Target, channel::Channel};
use console_compositor_core::{WindowMode, WindowState, window::Identity};
use console_core_computer_concepts::Equality;
use console_core_effect_hosted::Step;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::collections::BTreeMap;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use x11rb::connection::Connection;
use x11rb::protocol::{
  Event,
  composite::{Redirect, redirect_subwindows},
  xproto::*,
};
use x11rb::rust_connection::{DefaultStream, RustConnection};
use x11rb::wrapper;
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

x11rb::atom_manager! {
  Atoms: Replies {
    WL_SURFACE_SERIAL, WM_S0, WM_PROTOCOLS, WM_DELETE_WINDOW, WM_STATE,
    UTF8_STRING, _NET_WM_CM_S0, _NET_WM_NAME, _NET_SUPPORTED,
    _NET_SUPPORTING_WM_CHECK, _NET_CLIENT_LIST, _NET_ACTIVE_WINDOW,
    _NET_WM_STATE, _NET_WM_STATE_FULLSCREEN, _NET_CLOSE_WINDOW,
    _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_DIALOG,
  }
}

struct Client {
  serial: u64,
  sent: Option<WindowState>,
}

struct Manager {
  connection: RustConnection,
  root: Window,
  atoms: Atoms,
  clients: BTreeMap<Window, Client>,
  channel: Channel<Observation, Instruction>,
}

pub(super) fn run(socket: UnixStream, channel: Channel<Observation, Instruction>) -> Result<()> {
  let (stream, _) = DefaultStream::from_unix_stream(socket)?;
  let connection = RustConnection::connect_to_stream(stream, 0)?;
  let screen = connection
    .setup()
    .roots
    .first()
    .ok_or("missing X11 screen")?;
  let root = screen.root;
  let replies = Atoms::new(&connection)?;
  let atoms = replies.reply()?;
  let mut manager = Manager {
    connection,
    root,
    atoms,
    clients: BTreeMap::new(),
    channel,
  };
  run_manager(&mut manager)
}

fn run_manager(manager: &mut Manager) -> Result<()> {
  manager.claim()?;
  manager.channel.post(Observation::Ready)?;

  console_core_effect_hosted::portable::Effect::run(
    console_core_effect_hosted::iterate_effect((), |()| Manager::dispatch),
    manager,
  )
}

impl Manager {
  fn dispatch(&mut self) -> Result<Step<(), ()>> {
    self.dispatch_instructions()?;

    for _ in 0..256 {
      let pending = self.connection.poll_for_event()?;

      match pending {
        Some(event) => self.event(event)?,
        None => return self.wait(),
      }
    }

    self.dispatch_flush()
  }

  fn dispatch_flush(&mut self) -> Result<Step<(), ()>> {
    self.connection.flush()?;
    Ok(Step::Again(()))
  }

  fn dispatch_instructions(&mut self) -> Result<()> {
    let instructions = self.channel.drain()?;

    for instruction in instructions {
      self.apply(instruction)?;
    }

    Ok(())
  }

  fn wait(&self) -> Result<Step<(), ()>> {
    self.connection.flush()?;
    let mut fds = [self.connection.stream().as_fd(), self.channel.wake.as_fd()]
      .map(|fd| WatchSource::from((fd, Conditions::READABLE)));

    match classify_io(wait_sources(&mut fds, None)) {
      Ok(_) => {}
      Err((IoCondition::Interrupted, _interrupted)) => return Ok(Step::Again(())),
      Err((_condition, fault)) => return Err(Box::new(fault)),
    }

    Self::wait_with_fds(&fds)
  }

  fn wait_with_fds(fds: &[WatchSource<'_>; 2]) -> Result<Step<(), ()>> {
    Ok(
      match Equality::from(fds.iter().any(|fd| {
        let fault = fd.observed & (Conditions::CLOSED | Conditions::FAILED);
        let readable = fd.observed & Conditions::READABLE;
        (fault != Conditions::EMPTY, readable != Conditions::READABLE) == (true, true)
      })) {
        Equality::Equal => Step::Halt(()),
        Equality::Unequal => Step::Again(()),
      },
    )
  }

  fn claim(&self) -> Result<()> {
    let c = &self.connection;
    let a = &self.atoms;
    let owner = c.generate_id()?;
    let create = c.create_window(
      COPY_DEPTH_FROM_PARENT,
      owner,
      self.root,
      0,
      0,
      1,
      1,
      0,
      WindowClass::INPUT_OUTPUT,
      0,
      &CreateWindowAux::default(),
    )?;
    create.check()?;
    let watch = c.change_window_attributes(
      self.root,
      &ChangeWindowAttributesAux::new()
        .event_mask(EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT),
    )?;
    watch.check()?;
    let redirect = redirect_subwindows(c, self.root, Redirect::MANUAL)?;
    redirect.check()?;

    for selection in [a.WM_S0, a._NET_WM_CM_S0] {
      let claim = c.set_selection_owner(owner, selection, CURRENT_TIME)?;
      claim.check()?;
    }

    for window in [owner, self.root] {
      wrapper::ConnectionExt::change_property32(
        c,
        PropMode::REPLACE,
        window,
        a._NET_SUPPORTING_WM_CHECK,
        AtomEnum::WINDOW,
        &[owner],
      )?;
    }

    self.claim_with_owner(c, a, owner)
  }

  fn claim_with_owner(&self, c: &RustConnection, a: &Atoms, owner: u32) -> Result<()> {
    wrapper::ConnectionExt::change_property8(
      c,
      PropMode::REPLACE,
      owner,
      a._NET_WM_NAME,
      a.UTF8_STRING,
      b"Console",
    )?;
    let supported = wrapper::ConnectionExt::change_property32(
      c,
      PropMode::REPLACE,
      self.root,
      a._NET_SUPPORTED,
      AtomEnum::ATOM,
      &[
        a._NET_SUPPORTING_WM_CHECK,
        a._NET_CLIENT_LIST,
        a._NET_WM_NAME,
        a._NET_WM_STATE,
        a._NET_WM_STATE_FULLSCREEN,
        a._NET_CLOSE_WINDOW,
      ],
    )?;
    supported.check()?;
    c.flush()?;
    Ok(())
  }

  fn event(&mut self, event: Event) -> Result<()> {
    let c = &self.connection;
    let a = &self.atoms;

    match event {
      Event::MapRequest(request) => {
        let xid = request.window;
        Self::event_for_map_request(c, a, xid)?;
      }
      Event::ConfigureRequest(request) => {
        match self
          .clients
          .get(&request.window)
          .and_then(|client| client.sent)
        {
          Some(state) => {
            let geometry = state.area;
            Self::event_for_configure_request(c, request, geometry)?;
          }
          None => {
            let change = ConfigureWindowAux::from_configure_request(&request);
            c.configure_window(request.window, &change)?;
          }
        }
      }
      Event::ClientMessage(message) => self.message(message)?,
      Event::PropertyNotify(property) => {
        let names = [
          a._NET_WM_NAME,
          Atom::from(AtomEnum::WM_NAME),
          Atom::from(AtomEnum::WM_CLASS),
        ];

        let contains_equality = match Equality::from(names.contains(&property.atom)) {
          Equality::Equal => Equality::from(self.clients.contains_key(&property.window)),
          Equality::Unequal => Equality::Unequal,
        };

        match contains_equality {
          Equality::Unequal => return Ok(()),
          Equality::Equal => {}
        }

        self.event_for_property_notify(property)?;
      }
      Event::UnmapNotify(unmapped) => self.unmap(unmapped.window)?,
      Event::DestroyNotify(destroyed) => self.unmap(destroyed.window)?,
      Event::Error(fault) => console_core_logging::debug!("X11 request rejected: {fault:?}"),
      _ => {}
    }

    Ok(())
  }

  fn event_for_map_request(c: &RustConnection, a: &Atoms, xid: u32) -> Result<()> {
    c.change_window_attributes(
      xid,
      &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;
    wrapper::ConnectionExt::change_property32(
      c,
      PropMode::REPLACE,
      xid,
      a.WM_STATE,
      a.WM_STATE,
      &[1, NONE],
    )?;
    c.map_window(xid)?;
    Ok(())
  }

  fn event_for_configure_request(
    c: &RustConnection,
    request: x11rb::protocol::xproto::ConfigureRequestEvent,
    geometry: Rectangle<i32>,
  ) -> Result<()> {
    let x = i16::try_from(
      geometry
        .origin
        .x
        .clamp(i32::from(i16::MIN), i32::from(i16::MAX)),
    )?;
    let y = i16::try_from(
      geometry
        .origin
        .y
        .clamp(i32::from(i16::MIN), i32::from(i16::MAX)),
    )?;
    let width = u16::try_from(geometry.size.width.clamp(1, 65535))?;
    let height = u16::try_from(geometry.size.height.clamp(1, 65535))?;
    let response = ConfigureNotifyEvent {
      response_type: CONFIGURE_NOTIFY_EVENT,
      event: request.window,
      window: request.window,
      x,
      y,
      width,
      height,
      ..ConfigureNotifyEvent::default()
    };
    c.send_event(false, request.window, EventMask::STRUCTURE_NOTIFY, response)?;
    Ok(())
  }

  fn event_for_property_notify(
    &mut self,
    property: x11rb::protocol::xproto::PropertyNotifyEvent,
  ) -> Result<()> {
    match self.identity(property.window) {
      Ok(identity) => self
        .channel
        .post(Observation::Identity(property.window, identity))?,
      Err(fault) => console_core_logging::debug!("X11 property no longer available: {fault}"),
    }

    Ok(())
  }

  fn message(&mut self, message: ClientMessageEvent) -> Result<()> {
    match message.format {
      32 => {}
      _ => return Ok(()),
    }

    let a = &self.atoms;
    let xid = message.window;
    let [first, second, third, _, _] = message.data.as_data32();
    let atom = message.type_;

    match (
      Equality::from(atom == a.WL_SURFACE_SERIAL),
      Equality::from(atom == a._NET_WM_STATE),
      Equality::from(atom == a._NET_CLOSE_WINDOW),
    ) {
      (Equality::Equal, _, _) => {
        let serial = u64::from(first) | u64::from(second).wrapping_shl(32);

        let Ok(()) = self.message_xid(xid, serial);
      }
      (_, Equality::Equal, _) => {
        match Equality::from([second, third].contains(&a._NET_WM_STATE_FULLSCREEN)) {
          Equality::Unequal => return Ok(()),
          Equality::Equal => {}
        }

        let current = self
          .clients
          .get(&xid)
          .and_then(|client| client.sent)
          .map(|state| state.mode);
        let mode = match (first, current) {
          (0, _) | (2, Some(WindowMode::Fullscreen)) => WindowMode::Tiled,
          (1 | 2, _) => WindowMode::Fullscreen,
          _ => return Ok(()),
        };
        self.channel.post(Observation::Fullscreen(xid, mode))?;
      }
      (_, _, Equality::Equal) => match Equality::from(self.clients.contains_key(&xid)) {
        Equality::Equal => self.close(xid, Close::Request)?,
        Equality::Unequal => {}
      },
      (Equality::Unequal, Equality::Unequal, Equality::Unequal) => {}
    }

    Ok(())
  }

  fn message_xid(&mut self, xid: u32, serial: u64) -> core::result::Result<(), Never> {
    match self.map(xid, serial) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("X11 window disappeared while mapping: {fault}")
      }
    }

    Ok(())
  }

  fn property(&self, xid: Window, atom: impl Into<Atom>) -> Result<GetPropertyReply> {
    let request = self
      .connection
      .get_property(false, xid, atom, AtomEnum::ANY, 0, 512)?;
    let reply = request.reply()?;
    Ok(reply)
  }

  fn identity(&self, xid: Window) -> Result<Identity> {
    let class = self.property(xid, AtomEnum::WM_CLASS)?;
    let Ok(app) = Self::identity_app(&class);
    let name = self.property(xid, self.atoms._NET_WM_NAME)?;
    let title = match Equality::from(name.value.is_empty()) {
      Equality::Equal => {
        let legacy = self.property(xid, AtomEnum::WM_NAME)?;
        legacy.value
      }
      Equality::Unequal => name.value,
    };
    let Ok(app_text) = decode(app);
    let Ok(title_text) = decode(&title);
    Ok(Identity {
      app_id: app_text.chars().take(128).collect(),
      title: title_text
        .trim_end_matches('\0')
        .chars()
        .take(512)
        .collect(),
    })
  }

  fn identity_app(
    class: &x11rb::protocol::xproto::GetPropertyReply,
  ) -> core::result::Result<&[u8], Never> {
    let mut parts = class.value.split(|byte| *byte == 0);
    let instance = match parts.next() {
      Some(value) => value,
      None => &[],
    };
    Ok(match parts.next() {
      None | Some([]) => instance,
      Some(value) => value,
    })
  }

  fn map(&mut self, xid: Window, serial: u64) -> Result<()> {
    let c = &self.connection;
    let a = &self.atoms;
    let attrs = c.get_window_attributes(xid)?;
    let attributes = attrs.reply()?;

    match attributes.map_state {
      MapState::UNMAPPED => return Ok(()),
      _ => {}
    }

    let identity = self.identity(xid)?;
    let property_fullscreen = self.property(xid, a._NET_WM_STATE)?;
    let Ok(mode) = Self::map_fullscreen(a, &property_fullscreen);
    let placement = match Equality::from(attributes.override_redirect) {
      Equality::Equal => {
        let area = self.initial_area(xid)?;
        Placement::OverrideRedirect(area)
      }
      Equality::Unequal => self.managed_placement(xid)?,
    };
    self.channel.post(Observation::Associate {
      xid,
      serial,
      identity,
      mode,
      placement,
    })?;
    let _previous = self.clients.insert(xid, Client { serial, sent: None });
    self.client_list()
  }

  fn managed_placement(&self, xid: Window) -> Result<Placement> {
    let a = &self.atoms;
    let property = self.property(xid, a._NET_WM_WINDOW_TYPE)?;
    let dialog = property
      .value32()
      .is_some_and(|mut atoms| atoms.any(|atom| atom == a._NET_WM_WINDOW_TYPE_DIALOG));
    let transient = self.property(xid, AtomEnum::WM_TRANSIENT_FOR)?;
    let area = match (Equality::from(dialog), transient.value.as_slice()) {
      (Equality::Unequal, []) => None,
      (Equality::Equal, _) | (Equality::Unequal, [_, ..]) => {
        let area = self.initial_area(xid)?;
        Some(area)
      }
    };
    Ok(Placement::Managed(area))
  }

  fn initial_area(&self, xid: Window) -> Result<Rectangle<i32>> {
    let query = self.connection.get_geometry(xid)?;
    let geometry = query.reply()?;
    Ok(Rectangle {
      origin: Point {
        x: i32::from(geometry.x),
        y: i32::from(geometry.y),
      },
      size: Size {
        width: i32::from(geometry.width),
        height: i32::from(geometry.height),
      },
    })
  }

  fn map_fullscreen(
    a: &Atoms,
    property_fullscreen: &x11rb::protocol::xproto::GetPropertyReply,
  ) -> core::result::Result<WindowMode, Never> {
    let fullscreen = property_fullscreen
      .value32()
      .is_some_and(|mut atoms| atoms.any(|atom| atom == a._NET_WM_STATE_FULLSCREEN));
    Ok(match Equality::from(fullscreen) {
      Equality::Equal => WindowMode::Fullscreen,
      Equality::Unequal => WindowMode::Tiled,
    })
  }

  fn unmap(&mut self, xid: Window) -> Result<()> {
    match Equality::from(self.clients.remove(&xid).is_some()) {
      Equality::Equal => {
        self.channel.post(Observation::Unmap(xid))?;
        self.client_list()
      }
      Equality::Unequal => Ok(()),
    }
  }

  fn client_list(&self) -> Result<()> {
    let ids: Vec<_> = self.clients.keys().copied().collect();
    wrapper::ConnectionExt::change_property32(
      &self.connection,
      PropMode::REPLACE,
      self.root,
      self.atoms._NET_CLIENT_LIST,
      AtomEnum::WINDOW,
      &ids,
    )?;
    Ok(())
  }

  fn geometry(&self, xid: Window, area: Rectangle<i32>) -> Result<()> {
    let width = u32::try_from(area.size.width.clamp(1, 65535))?;
    let height = u32::try_from(area.size.height.clamp(1, 65535))?;
    let change = ConfigureWindowAux::new()
      .x(area.origin.x)
      .y(area.origin.y)
      .width(width)
      .height(height)
      .border_width(0);
    self.connection.configure_window(xid, &change)?;
    Ok(())
  }

  fn current(&self, target: Target) -> std::result::Result<Option<Window>, Never> {
    Ok(
      self
        .clients
        .get(&target.xid)
        .reject(|client| client.serial != target.serial)
        .map(|_| target.xid),
    )
  }

  fn fullscreen(&self, xid: Window, mode: WindowMode) -> Result<()> {
    let a = &self.atoms;
    let property = match self.property(xid, a._NET_WM_STATE) {
      Ok(property) => property,
      Err(fault) => {
        console_core_logging::debug!("X11 state no longer available: {fault}");
        return Ok(());
      }
    };
    self.fullscreen_with_property(xid, mode, a, &property)
  }

  fn fullscreen_with_property(
    &self,
    xid: Window,
    mode: WindowMode,
    a: &Atoms,
    property: &x11rb::protocol::xproto::GetPropertyReply,
  ) -> Result<()> {
    let mut flags: Vec<_> = property.value32().into_iter().flatten().collect();
    let fullscreen = a._NET_WM_STATE_FULLSCREEN;

    match (mode, flags.contains(&fullscreen)) {
      (WindowMode::Fullscreen, false) => flags.push(fullscreen),
      (WindowMode::Tiled, true) => flags.retain(|flag| *flag != fullscreen),
      (WindowMode::Tiled, false) | (WindowMode::Fullscreen, true) => return Ok(()),
    }

    wrapper::ConnectionExt::change_property32(
      &self.connection,
      PropMode::REPLACE,
      xid,
      a._NET_WM_STATE,
      AtomEnum::ATOM,
      &flags,
    )?;
    Ok(())
  }

  fn apply(&mut self, instruction: Instruction) -> Result<()> {
    let c = &self.connection;
    let a = &self.atoms;

    match instruction {
      Instruction::Configure(target, state) => {
        let xid = target.xid;

        let client = match self
          .clients
          .get_mut(&xid)
          .reject(|client| client.serial != target.serial)
        {
          Some(matched) => matched,
          None => return Ok(()),
        };

        let previous = client.sent.replace(state);

        match Equality::from(previous.map(|before| before.area) == Some(state.area)) {
          Equality::Unequal => self.geometry(xid, state.area)?,
          Equality::Equal => {}
        }

        match Equality::from(previous.map(|before| before.mode) == Some(state.mode)) {
          Equality::Unequal => self.fullscreen(xid, state.mode)?,
          Equality::Equal => {}
        }
      }
      Instruction::Focus(current) => {
        let window = match current {
          Some(target) => {
            let Ok(found) = self.current(target);
            found.map_or(NONE, |xid| xid)
          }
          None => NONE,
        };

        match window {
          NONE => {}
          _ => {
            c.configure_window(
              window,
              &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            )?;
          }
        }

        c.set_input_focus(InputFocus::POINTER_ROOT, window, CURRENT_TIME)?;
        wrapper::ConnectionExt::change_property32(
          c,
          PropMode::REPLACE,
          self.root,
          a._NET_ACTIVE_WINDOW,
          AtomEnum::WINDOW,
          &[window],
        )?;
      }
      Instruction::Close(target, action) => {
        let Ok(found) = self.current(target);

        match found {
          Some(xid) => self.close(xid, action)?,
          None => {}
        }
      }
    }

    Ok(())
  }

  fn close(&self, xid: Window, action: Close) -> Result<()> {
    let a = &self.atoms;
    let protocols = match self.property(xid, a.WM_PROTOCOLS) {
      Ok(protocols) => protocols,
      Err(fault) => {
        console_core_logging::debug!("X11 close target disappeared: {fault}");
        return Ok(());
      }
    };
    self.close_with_protocols(xid, action, a, &protocols)
  }

  fn close_with_protocols(
    &self,
    xid: Window,
    action: Close,
    a: &Atoms,
    protocols: &x11rb::protocol::xproto::GetPropertyReply,
  ) -> Result<()> {
    let delete = protocols
      .value32()
      .is_some_and(|mut atoms| atoms.any(|atom| atom == a.WM_DELETE_WINDOW));

    match (action, delete) {
      (Close::Request, true) => {
        let close = ClientMessageEvent::new(
          32,
          xid,
          a.WM_PROTOCOLS,
          [a.WM_DELETE_WINDOW, CURRENT_TIME, 0, 0, 0],
        );
        self
          .connection
          .send_event(false, xid, EventMask::NO_EVENT, close)?;
      }
      _ => {
        self.connection.kill_client(xid)?;
      }
    }

    Ok(())
  }
}

#[doc = "Legacy X11 STRING properties can contain Latin-1 bytes."]
fn decode(bytes: &[u8]) -> std::result::Result<std::borrow::Cow<'_, str>, Never> {
  Ok(match std::str::from_utf8(bytes) {
    Ok(text) => std::borrow::Cow::Borrowed(text),
    Err(_legacy_encoding) => {
      std::borrow::Cow::Owned(bytes.iter().copied().map(char::from).collect())
    }
  })
}
