//! A Wayland data drag between two clients of the nested compositor.

use super::{Client, Failure, Result, Server, desktop_shell, host};
use console_compositor_core::input::Press;
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use console_input_event_devices::keys::KeyCode;
use console_operating_system::wayland::client::protocol::{
  wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_surface,
};
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use console_operating_system::wayland::client::{
  QueueHandle, WEnum, delegate_noop, event_created_child,
};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;

const FORMAT: &str = "text/plain";
const ALTERNATE_FORMAT: &str = "text/plain;charset=utf-8";
const PAYLOAD: &[u8; 12] = b"dragged text";

type Manager = wl_data_device_manager::WlDataDeviceManager;
type Source = wl_data_source::WlDataSource;
type Device = wl_data_device::WlDataDevice;
type Offer = wl_data_offer::WlDataOffer;
type Action = wl_data_device_manager::DndAction;

struct Entered {
  serial: u32,
  surface: wl_surface::WlSurface,
  offer: Option<Offer>,
}

#[derive(Default, Debug, PartialEq, Eq)]
enum DestinationDrop {
  #[default]
  Waiting,
  Delivered,
}

#[derive(Default, PartialEq, Eq)]
enum SourceProgress {
  #[default]
  Dragging,
  Dropped(Source),
  Finished,
  Cancelled,
  Rejected,
  InvalidSequence,
}

enum SourceEvent {
  Dropped(Source),
  Finished { operation: Source },
  Cancelled(Source),
}

impl SourceProgress {
  fn observe(&mut self, event: SourceEvent) -> std::result::Result<(), Never> {
    *self = match (&*self, event) {
      (Self::Dragging, SourceEvent::Dropped(source)) => Self::Dropped(source),
      (Self::Dropped(source), SourceEvent::Finished { operation }) => {
        let Ok(next) = Self::complete(source, operation, Self::Finished);
        next
      }
      (Self::Dragging, SourceEvent::Cancelled(_)) => Self::Cancelled,
      (Self::Dropped(source), SourceEvent::Cancelled(owner)) => {
        let Ok(next) = Self::complete(source, owner, Self::Rejected);
        next
      }
      (_, _) => Self::InvalidSequence,
    };

    Ok(())
  }

  fn complete(
    source: &Source,
    operation: Source,
    next: Self,
  ) -> std::result::Result<Self, Never> {
    Ok(match Equality::from(source == &operation) {
      Equality::Equal => next,
      Equality::Unequal => Self::InvalidSequence,
    })
  }
}

#[derive(Default)]
enum Payload {
  #[default]
  Waiting,
  Written,
  Failed(std::io::Error),
}

impl Payload {
  fn send(format: &str, mut file: File) -> std::result::Result<Self, Never> {
    Ok(match format {
      FORMAT => match file.write_all(PAYLOAD) {
        Ok(()) => Self::Written,
        Err(error) => Self::Failed(error),
      },
      other => Self::Failed(std::io::Error::other(format!("unexpected format {other}"))),
    })
  }
}

#[derive(Default)]
pub(super) struct Events {
  entered: Option<Entered>,
  formats: Vec<String>,
  actions: Option<Action>,
  accepted: Option<String>,
  selected: Option<Action>,
  post_drop_action: Option<Action>,
  destination_drop: DestinationDrop,
  source_progress: SourceProgress,
  sent: Payload,
}

delegate_noop!(super::Events: ignore Manager);

delegate_dispatch!(super::Events: [Device: ()] => QueueEvents);

impl HandleEvent<Device, ()> for super::Events {
  fn event(
    state: &mut Self,
    _: &Device,
    event: wl_data_device::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let opcode = event.opcode();

    match (opcode, event) {
      (
        wl_data_device::EVT_ENTER_OPCODE,
        wl_data_device::Event::Enter {
          serial,
          surface,
          id,
          ..
        },
      ) => {
        state.drag.entered = Some(Entered {
          serial,
          surface,
          offer: id,
        });
      }
      (wl_data_device::EVT_LEAVE_OPCODE, wl_data_device::Event::Leave) => {
        state.drag.entered = None
      }
      (wl_data_device::EVT_DROP_OPCODE, wl_data_device::Event::Drop) => {
        state.drag.destination_drop = DestinationDrop::Delivered
      }
      (_, _) => {}
    }

    Ok(())
  }

  event_created_child!(super::Events, Device, [
    wl_data_device::EVT_DATA_OFFER_OPCODE => (Offer, ()),
  ]);
}

delegate_dispatch!(super::Events: [Offer: ()] => QueueEvents);

impl HandleEvent<Offer, ()> for super::Events {
  fn event(
    state: &mut Self,
    _: &Offer,
    event: wl_data_offer::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let opcode = event.opcode();

    match (opcode, event) {
      (wl_data_offer::EVT_OFFER_OPCODE, wl_data_offer::Event::Offer { mime_type }) => {
        state.drag.formats.push(mime_type)
      }
      (
        wl_data_offer::EVT_SOURCE_ACTIONS_OPCODE,
        wl_data_offer::Event::SourceActions {
          source_actions: WEnum::Value(actions),
        },
      ) => {
        state.drag.actions = Some(actions);
      }
      (
        wl_data_offer::EVT_ACTION_OPCODE,
        wl_data_offer::Event::Action {
          dnd_action: WEnum::Value(action),
        },
      ) => {
        state.drag.selected = Some(action);
      }
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [Source: ()] => QueueEvents);

impl HandleEvent<Source, ()> for super::Events {
  fn event(
    state: &mut Self,
    source: &Source,
    event: wl_data_source::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let opcode = event.opcode();

    match (opcode, event) {
      (wl_data_source::EVT_TARGET_OPCODE, wl_data_source::Event::Target { mime_type }) => {
        state.drag.accepted = mime_type
      }
      (
        wl_data_source::EVT_ACTION_OPCODE,
        wl_data_source::Event::Action {
          dnd_action: WEnum::Value(action),
        },
      ) => {
        let Ok(()) = Self::event_for_evt_action_opcode(state, action);
      }
      (wl_data_source::EVT_SEND_OPCODE, wl_data_source::Event::Send { mime_type, fd }) => {
        let Ok(payload) = Payload::send(&mime_type, File::from(fd));
        state.drag.sent = payload;
      }
      (_, remaining) => {
        let Ok(()) = state.drag.source_progress.source_event(source, remaining);
      }
    }

    Ok(())
  }
}

impl SourceProgress {
  fn source_event(
    &mut self,
    source: &Source,
    event: wl_data_source::Event,
  ) -> std::result::Result<(), Never> {
    match (event.opcode(), event) {
      (
        wl_data_source::EVT_DND_DROP_PERFORMED_OPCODE,
        wl_data_source::Event::DndDropPerformed,
      ) => self.observe(SourceEvent::Dropped(source.clone())),
      (wl_data_source::EVT_DND_FINISHED_OPCODE, wl_data_source::Event::DndFinished) => self
        .observe(SourceEvent::Finished {
          operation: source.clone(),
        }),
      (wl_data_source::EVT_CANCELLED_OPCODE, wl_data_source::Event::Cancelled) => {
        self.observe(SourceEvent::Cancelled(source.clone()))
      }
      (_, _) => Ok(()),
    }
  }
}

impl super::Events {
  fn event_for_evt_action_opcode(
    state: &mut Self,
    action: console_operating_system::wayland::client::protocol::wl_data_device_manager::DndAction,
  ) -> core::result::Result<(), Never> {
    match state.drag.source_progress {
      SourceProgress::Dropped(_) => state.drag.post_drop_action = Some(action),
      SourceProgress::Dragging
      | SourceProgress::Finished
      | SourceProgress::Cancelled
      | SourceProgress::Rejected
      | SourceProgress::InvalidSequence => {}
    }

    state.drag.selected = Some(action);
    Ok(())
  }
}

#[test]
fn drag_negotiates_and_transfers_between_clients_with_an_icon_under_the_cursor() -> Result<()> {
  drag_through_host(DragEnd::Complete(Action::Move))
}

#[test]
fn an_ask_drop_reports_the_final_move_when_the_destination_finishes() -> Result<()> {
  drag_through_host(DragEnd::Complete(Action::Ask))
}

#[test]
fn destroying_the_drag_source_clears_the_offer_and_icon() -> Result<()> {
  drag_through_host(DragEnd::DestroySource)
}

#[test]
fn a_rejected_drop_clears_the_source_action_before_reporting_the_release() -> Result<()> {
  drag_through_host(DragEnd::Reject)
}

struct DragHost {
  server: Server,
  host: host::Host,
  directory: std::path::PathBuf,
}

impl DragHost {
  fn start(name: &str) -> Result<Self> {
    let directory = LocalTemporaryDirectories::run(private(name))?;
    let path = directory.join("host");
    let host = host::Host::start(&path)?;
    let server = Server::borderless(Some(&path))?;
    Ok(Self {
      server,
      host,
      directory,
    })
  }

  fn press(&self, client: &mut Client) -> Result<u32> {
    self.host.send(host::Event::Enter { x: 50.0, y: 50.0 })?;
    self.host.send(host::Event::Button {
      code: KeyCode::BTN_LEFT,
      press: Press::Down,
    })?;
    press_serial(client)
  }

  fn stop(mut self) -> Result<()> {
    self.server.stop()?;
    self.host.stop()?;
    LocalFiles::run(filesystem::remove_folder_tree(self.directory))?;
    Ok(())
  }
}

#[test]
fn a_repressed_button_cannot_revive_a_drag_serial_after_release() -> Result<()> {
  let session = DragHost::start("drag-serial")?;
  let (mut client, origin) = Client::with_window(&session.server, "drag-source")?;
  let (manager, device) = connect_device(&client)?;
  let handle = client.queue.handle();
  let _pointer = client.seat.get_pointer(&handle, ());
  let source = manager.create_data_source(&handle, ());
  source.offer(FORMAT.to_owned());
  source.set_actions(Action::Copy);
  let serial = session.press(&mut client)?;
  check_reused_serial(
    &session.host,
    &mut client,
    &origin,
    (&device, &source),
    serial,
  )?;
  session.stop()
}

fn check_reused_serial(
  host: &host::Host,
  client: &mut Client,
  origin: &super::Window,
  (device, source): (&Device, &Source),
  serial: u32,
) -> Result<()> {
  client.events.clicks.clear();

  for (code, press) in [
    (KeyCode::BTN_RIGHT, Press::Down),
    (KeyCode::BTN_LEFT, Press::Up),
    (KeyCode::BTN_LEFT, Press::Down),
  ] {
    host.send(host::Event::Button { code, press })?;
  }

  client.wait_for(
    |observed| Ok(observed.events.clicks.len() == 2),
    "origin did not receive both subsequent presses",
  )?;
  device.start_drag(Some(source), &origin.surface, None, serial);
  client.roundtrip()?;
  check(
    Equality::from(client.events.pointer_focus.as_ref() == Some(&origin.surface)),
    "the reused serial started a drag after its original button was released",
  )
}

#[derive(Clone, Copy)]
enum DragEnd {
  Complete(Action),
  DestroySource,
  Reject,
}

fn drag_through_host(completion: DragEnd) -> Result<()> {
  let session = DragHost::start("drag-host")?;
  let (mut left, origin) = Client::with_window(&session.server, "drag-source")?;
  let (mut right, target) = Client::with_window(&session.server, "drag-destination")?;
  session.server.tiles(&[
    ("drag-source", 0, 0, 400, 480),
    ("drag-destination", 400, 0, 400, 480),
  ])?;
  transfer_drag(
    &session,
    (&mut left, &origin),
    (&mut right, &target),
    completion,
  )?;
  session.stop()
}

fn transfer_drag(
  session: &DragHost,
  (left, origin): (&mut Client, &super::Window),
  (right, target): (&mut Client, &super::Window),
  completion: DragEnd,
) -> Result<()> {
  let (manager, origin_device) = connect_device(left)?;
  let (_manager, _destination_device) = connect_device(right)?;
  right.roundtrip()?;
  let handle = left.queue.handle();
  let _pointer = left.seat.get_pointer(&handle, ());
  let source = manager.create_data_source(&handle, ());
  source.offer(FORMAT.to_owned());
  source.offer(ALTERNATE_FORMAT.to_owned());
  source.set_actions(Action::Copy | Action::Move | Action::Ask);
  let Ok(icon) = left.surface();

  start_drag(session, left, origin, (&origin_device, &source), &icon)?;
  finish_drag(&session.host, (left, &source), (right, target), completion)?;
  check_drag_ended(right, completion)
}

const ICON_COLOR: [u8; 4] = [0x77, 0x22, 0x11, 0xff];

fn start_drag(
  session: &DragHost,
  left: &mut Client,
  origin: &super::Window,
  (origin_device, source): (&Device, &Source),
  icon: &wl_surface::WlSurface,
) -> Result<()> {
  let serial = session.press(left)?;
  origin_device.start_drag(
    Some(source),
    &origin.surface,
    Some(icon),
    serial.wrapping_add(1),
  );
  left.roundtrip()?;
  check(
    Equality::from(left.events.pointer_focus.as_ref() == Some(&origin.surface)),
    "an unrelated serial started a drag",
  )?;

  origin_device.start_drag(Some(source), &origin.surface, Some(icon), serial);
  left.draw_color(icon, 5, ICON_COLOR)?;
  left.roundtrip()?;
  check(
    Equality::from(left.events.pointer_focus.is_none()),
    "drag did not take pointer focus",
  )
}

fn finish_drag(
  host: &host::Host,
  (left, source): (&mut Client, &Source),
  (right, target): (&mut Client, &super::Window),
  completion: DragEnd,
) -> Result<()> {
  host.send(host::Event::Motion { x: 250.0, y: 50.0 })?;
  let (entry, offer) = negotiate_at_destination(right, &target.surface, completion)?;
  let pixel = desktop_shell::capture_pixel(right, [510, 110])?;
  check(
    Equality::from(pixel == ICON_COLOR),
    "capture did not show the drag icon",
  )?;

  end_negotiation(host, (left, source), right, (entry, offer), completion)
}

fn end_negotiation(
  host: &host::Host,
  (left, source): (&mut Client, &Source),
  right: &mut Client,
  (entry, offer): (u32, Offer),
  completion: DragEnd,
) -> Result<()> {
  match completion {
    DragEnd::Complete(_) => {
      release(host)?;
      complete_drop(left, right, offer, entry)
    }
    DragEnd::Reject => {
      release(host)?;
      check_rejection(left, offer)
    }
    DragEnd::DestroySource => destroy_source(left, source, right, offer),
  }
}

fn release(host: &host::Host) -> Result<()> {
  host.send(host::Event::Button {
    code: KeyCode::BTN_LEFT,
    press: Press::Up,
  })
}

fn destroy_source(
  left: &mut Client,
  source: &Source,
  right: &mut Client,
  offer: Offer,
) -> Result<()> {
  source.destroy();
  left.roundtrip()?;
  right.wait_for(
    |client| Ok(client.events.drag.entered.is_none()),
    "destination did not receive a leave after source destruction",
  )?;
  offer.destroy();
  Ok(())
}

fn check_rejection(left: &mut Client, offer: Offer) -> Result<()> {
  left.wait_for(
    |client| Ok(client.events.drag.source_progress == SourceProgress::Rejected),
    "source did not receive a release followed by cancellation",
  )?;
  check(
    match Equality::from(left.events.drag.selected == Some(Action::empty())) {
      Equality::Equal => Equality::from(left.events.drag.post_drop_action.is_none()),
      Equality::Unequal => Equality::Unequal,
    },
    "rejected drop sent an action update after the release event",
  )?;
  offer.destroy();
  Ok(())
}

fn negotiate_at_destination(
  client: &mut Client,
  surface: &wl_surface::WlSurface,
  completion: DragEnd,
) -> Result<(u32, Offer)> {
  let (entry, offer) = accept_drop(client, surface)?;

  match completion {
    DragEnd::Complete(_) | DragEnd::DestroySource => offer.accept(entry, Some(FORMAT.to_owned())),
    DragEnd::Reject => {}
  }

  let Ok(preferred) = prepare_preferred(completion);
  offer.set_actions(Action::Copy | Action::Move | Action::Ask, preferred);
  client.wait_for(
    |observed| Ok(observed.events.drag.selected == Some(preferred)),
    "destination did not receive the negotiated drag action",
  )?;

  Ok((entry, offer))
}

fn prepare_preferred(
  completion: DragEnd,
) -> core::result::Result<
  console_operating_system::wayland::client::protocol::wl_data_device_manager::DndAction,
  Never,
> {
  Ok(match completion {
    DragEnd::Complete(action) => action,
    DragEnd::DestroySource | DragEnd::Reject => Action::Move,
  })
}

fn check(observed: Equality, fault: &'static str) -> Result<()> {
  match observed {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from(fault)),
  }
}

fn check_drag_ended(client: &mut Client, completion: DragEnd) -> Result<()> {
  let exposed = desktop_shell::capture_pixel(client, [510, 110])?;
  check(
    Equality::from(exposed == [0x33, 0x66, 0xaa, 0xff]),
    "drag icon stayed visible after the drag ended",
  )?;
  let expected = match completion {
    DragEnd::Complete(_) => DestinationDrop::Delivered,
    DragEnd::DestroySource | DragEnd::Reject => DestinationDrop::Waiting,
  };

  check(
    Equality::from(client.events.drag.destination_drop == expected),
    "destination received the wrong drop event",
  )
}

fn connect_device(client: &Client) -> Result<(Manager, Device)> {
  let handle = client.queue.handle();
  let manager: Manager = client.globals.bind(&handle, 3..=3, ())?;
  let device = manager.get_data_device(&client.seat, &handle, ());

  Ok((manager, device))
}

fn press_serial(client: &mut Client) -> Result<u32> {
  client.wait_for(
    |observed| Ok(!observed.events.clicks.is_empty()),
    "origin did not receive a pointer press",
  )?;
  let serial = client
    .events
    .clicks
    .last()
    .copied()
    .ok_or("missing drag press serial")?;

  Ok(serial)
}

fn accept_drop(client: &mut Client, surface: &wl_surface::WlSurface) -> Result<(u32, Offer)> {
  client.wait_for(
    |observed| Ok(observed.events.drag.entered.is_some()),
    "destination did not receive the drag",
  )?;
  let entered = client
    .events
    .drag
    .entered
    .as_ref()
    .ok_or("missing drag entry")?;
  let format_valid = client
    .events
    .drag
    .formats
    .iter()
    .any(|format| format == FORMAT);

  check(
    Equality::from(
      (&entered.surface, format_valid, client.events.drag.actions)
        == (
          surface,
          true,
          Some(Action::Copy | Action::Move | Action::Ask),
        ),
    ),
    "drag advertised the wrong surface, formats, or actions",
  )?;
  let offer = entered.offer.clone().ok_or("missing data offer")?;

  Ok((entered.serial, offer))
}

fn complete_drop(left: &mut Client, right: &mut Client, offer: Offer, entry: u32) -> Result<()> {
  right.wait_for(
    |client| Ok(client.events.drag.destination_drop == DestinationDrop::Delivered),
    "destination did not receive the drop",
  )?;
  let fd = console_operating_system_descriptors::memory::anonymous("console-drag-test")?;
  let data = File::from(fd);
  offer.receive(FORMAT.to_owned(), data.as_fd());
  let mut bytes = complete_drop_roundtrip(left, right)?;
  data.read_exact_at(&mut bytes, 0)?;

  check(
    Equality::from(&bytes == PAYLOAD),
    "destination received the wrong drag payload",
  )?;

  complete_drop_finish(left, right, &offer, entry)
}

fn complete_drop_finish(
  left: &mut Client,
  right: &mut Client,
  offer: &Offer,
  entry: u32,
) -> Result<()> {
  match right.events.drag.selected {
    Some(Action::Ask) => {
      offer.set_actions(Action::Move, Action::Move);
      offer.accept(entry, Some(ALTERNATE_FORMAT.to_owned()));
      complete_drop_for_ask(left, right)?;
    }
    Some(_) | None => {}
  }

  offer.finish();
  complete_drop_for_roundtrip(left, right, offer)
}

fn complete_drop_roundtrip(left: &mut Client, right: &mut Client) -> Result<[u8; 12]> {
  right.roundtrip()?;
  left.wait_for(
    |client| {
      Ok(matches!(
        client.events.drag.sent,
        Payload::Written | Payload::Failed(_)
      ))
    },
    "origin did not receive the payload request",
  )?;

  match std::mem::take(&mut left.events.drag.sent) {
    Payload::Written => {}
    Payload::Failed(error) => return Err(Failure::from(error)),
    Payload::Waiting => return Err(Failure::from("missing send result")),
  }

  let bytes = [0; 12];
  Ok(bytes)
}

fn complete_drop_for_ask(left: &mut Client, right: &mut Client) -> Result<()> {
  right.roundtrip()?;
  left.roundtrip()?;
  check(
    Equality::from(matches!(
      (&right.events.drag.selected, &left.events.drag.selected),
      (Some(Action::Ask), Some(Action::Ask))
    )),
    "the final action was published before the destination finished",
  )?;
  check(
    Equality::from(left.events.drag.accepted.as_deref() == Some(ALTERNATE_FORMAT)),
    "the source did not receive the MIME type chosen after the Ask drop",
  )?;
  Ok(())
}

fn complete_drop_for_roundtrip(
  left: &mut Client,
  right: &mut Client,
  offer: &Offer,
) -> Result<()> {
  right.roundtrip()?;
  left.wait_for(
    |client| {
      Ok(matches!(
        (
          &client.events.drag.source_progress,
          &client.events.drag.selected
        ),
        (SourceProgress::Finished, Some(Action::Move))
      ))
    },
    "origin did not receive the completed move",
  )?;
  offer.destroy();

  Ok(())
}
