//! A Wayland data drag between two clients of the nested compositor.

use super::{Client, Failure, Result, Server, desktop_shell, host, until_handed};
use console_compositor_core::input::Press;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_temporary_directories::{LocalTemporaryDirectories, private};
use console_input_event_devices::keys::KeyCode;
use console_wayland::client::protocol::{
  wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_surface,
};
use console_wayland::client::{
  Connection, Dispatch, QueueHandle, WEnum, delegate_noop, event_created_child,
};
use rustix::fs::{MemfdFlags, memfd_create};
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
  Dropped,
  Finished,
  Cancelled,
  Rejected,
  InvalidSequence,
}

enum SourceEvent {
  Dropped,
  Finished,
  Cancelled,
}

impl SourceProgress {
  fn observe(&mut self, event: SourceEvent) -> std::result::Result<(), Never> {
    *self = match (&*self, event) {
      (Self::Dragging, SourceEvent::Dropped) => Self::Dropped,
      (Self::Dropped, SourceEvent::Finished) => Self::Finished,
      (Self::Dragging, SourceEvent::Cancelled) => Self::Cancelled,
      (Self::Dropped, SourceEvent::Cancelled) => Self::Rejected,
      (_, _) => Self::InvalidSequence,
    };

    Ok(())
  }
}

#[derive(Default)]
enum Payload {
  #[default]
  Waiting,
  Written,
  Failed(std::io::Error),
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

impl Dispatch<Device, ()> for super::Events {
  fn event(
    state: &mut Self,
    _: &Device,
    event: wl_data_device::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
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
  }

  event_created_child!(super::Events, Device, [
    wl_data_device::EVT_DATA_OFFER_OPCODE => (Offer, ()),
  ]);
}

impl Dispatch<Offer, ()> for super::Events {
  fn event(
    state: &mut Self,
    _: &Offer,
    event: wl_data_offer::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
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
  }
}

impl Dispatch<Source, ()> for super::Events {
  fn event(
    state: &mut Self,
    _: &Source,
    event: wl_data_source::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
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
        match state.drag.source_progress {
          SourceProgress::Dropped => state.drag.post_drop_action = Some(action),
          SourceProgress::Dragging
          | SourceProgress::Finished
          | SourceProgress::Cancelled
          | SourceProgress::Rejected
          | SourceProgress::InvalidSequence => {}
        }

        state.drag.selected = Some(action);
      }
      (wl_data_source::EVT_SEND_OPCODE, wl_data_source::Event::Send { mime_type, fd }) => {
        state.drag.sent = match Equality::from(mime_type == FORMAT) {
          Equality::Equal => match File::from(fd).write_all(PAYLOAD) {
            Ok(()) => Payload::Written,
            Err(error) => Payload::Failed(error),
          },
          Equality::Unequal => Payload::Failed(std::io::Error::other(format!(
            "unexpected format {mime_type}"
          ))),
        };
      }
      (
        wl_data_source::EVT_DND_DROP_PERFORMED_OPCODE,
        wl_data_source::Event::DndDropPerformed,
      ) => {
        let Ok(()) = state.drag.source_progress.observe(SourceEvent::Dropped);
      }
      (wl_data_source::EVT_DND_FINISHED_OPCODE, wl_data_source::Event::DndFinished) => {
        let Ok(()) = state.drag.source_progress.observe(SourceEvent::Finished);
      }
      (wl_data_source::EVT_CANCELLED_OPCODE, wl_data_source::Event::Cancelled) => {
        let Ok(()) = state.drag.source_progress.observe(SourceEvent::Cancelled);
      }
      (_, _) => {}
    }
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

#[test]
fn a_repressed_button_cannot_revive_a_drag_serial_after_release() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("drag-serial"))?;
  let host = host::Host::start(&directory.join("host"))?;
  let mut server = Server::borderless(Some(&directory.join("host")))?;
  let mut client = Client::connect(&server)?;
  let origin = client.window("drag-source")?;
  let (manager, device) = connect_device(&client)?;
  let handle = client.queue.handle();
  let _pointer = client.seat.get_pointer(&handle, ());
  let source = manager.create_data_source(&handle, ());
  source.offer(FORMAT.to_owned());
  source.set_actions(Action::Copy);
  host.send(host::Event::Enter { x: 50.0, y: 50.0 })?;
  host.send(host::Event::Button {
    code: KeyCode::BTN_LEFT,
    press: Press::Down,
  })?;
  let serial = press_serial(&mut client)?;
  client.events.clicks.clear();

  for (code, press) in [
    (KeyCode::BTN_RIGHT, Press::Down),
    (KeyCode::BTN_LEFT, Press::Up),
    (KeyCode::BTN_LEFT, Press::Down),
  ] {
    host.send(host::Event::Button { code, press })?;
  }

  until_handed(
    &mut client,
    |observed| {
      observed.roundtrip()?;
      Ok(observed.events.clicks.len() == 2)
    },
    "origin did not receive both subsequent presses",
  )?;
  device.start_drag(Some(&source), &origin.surface, None, serial);
  client.roundtrip()?;
  check(
    Equality::from(client.events.pointer_focus.as_ref() == Some(&origin.surface)),
    "the reused serial started a drag after its original button was released",
  )?;

  server.stop()?;
  host.stop()?;
  LocalFiles::run(filesystem::remove_folder_tree(directory))?;

  Ok(())
}

#[derive(Clone, Copy)]
enum DragEnd {
  Complete(Action),
  DestroySource,
  Reject,
}

fn drag_through_host(completion: DragEnd) -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("drag-host"))?;
  let path = directory.join("host");
  let host = host::Host::start(&path)?;
  let mut server = Server::borderless(Some(&path))?;
  let mut left = Client::connect(&server)?;
  let origin = left.window("drag-source")?;
  let mut right = Client::connect(&server)?;
  let target = right.window("drag-destination")?;
  server.tiles(&[
    ("drag-source", 0, 0, 400, 480),
    ("drag-destination", 400, 0, 400, 480),
  ])?;
  let (manager, origin_device) = connect_device(&left)?;
  let (_manager, _destination_device) = connect_device(&right)?;
  right.roundtrip()?;
  let handle = left.queue.handle();
  let _pointer = left.seat.get_pointer(&handle, ());
  let source = manager.create_data_source(&handle, ());
  source.offer(FORMAT.to_owned());
  source.offer(ALTERNATE_FORMAT.to_owned());
  source.set_actions(Action::Copy | Action::Move | Action::Ask);
  let Ok(icon) = left.surface();

  host.send(host::Event::Enter { x: 50.0, y: 50.0 })?;
  host.send(host::Event::Button {
    code: KeyCode::BTN_LEFT,
    press: Press::Down,
  })?;
  let serial = press_serial(&mut left)?;
  origin_device.start_drag(
    Some(&source),
    &origin.surface,
    Some(&icon),
    serial.wrapping_add(1),
  );
  left.roundtrip()?;
  check(
    Equality::from(left.events.pointer_focus.as_ref() == Some(&origin.surface)),
    "an unrelated serial started a drag",
  )?;

  origin_device.start_drag(Some(&source), &origin.surface, Some(&icon), serial);
  let color = [0x77, 0x22, 0x11, 0xff];
  left.draw_color(&icon, 5, color)?;
  left.roundtrip()?;
  check(
    Equality::from(left.events.pointer_focus.is_none()),
    "drag did not take pointer focus",
  )?;
  host.send(host::Event::Motion { x: 250.0, y: 50.0 })?;
  let (entry, offer) = negotiate_at_destination(&mut right, &target.surface, completion)?;
  let pixel = desktop_shell::capture_pixel(&mut right, [510, 110])?;
  check(
    Equality::from(pixel == color),
    "capture did not show the drag icon",
  )?;

  match completion {
    DragEnd::Complete(_) => {
      host.send(host::Event::Button {
        code: KeyCode::BTN_LEFT,
        press: Press::Up,
      })?;
      complete_drop(&mut left, &mut right, offer, entry)?;
    }
    DragEnd::DestroySource => {
      source.destroy();
      left.roundtrip()?;
      until_handed(
        &mut right,
        |client| {
          client.roundtrip()?;
          Ok(client.events.drag.entered.is_none())
        },
        "destination did not receive a leave after source destruction",
      )?;
      offer.destroy();
    }
    DragEnd::Reject => {
      host.send(host::Event::Button {
        code: KeyCode::BTN_LEFT,
        press: Press::Up,
      })?;
      until_handed(
        &mut left,
        |client| {
          client.roundtrip()?;
          Ok(client.events.drag.source_progress == SourceProgress::Rejected)
        },
        "source did not receive a release followed by cancellation",
      )?;
      check(
        Equality::from(
          left.events.drag.selected == Some(Action::empty())
            && left.events.drag.post_drop_action.is_none(),
        ),
        "rejected drop sent an action update after the release event",
      )?;
      offer.destroy();
    }
  }

  check_drag_ended(&mut right, completion)?;

  server.stop()?;
  host.stop()?;
  LocalFiles::run(filesystem::remove_folder_tree(directory))?;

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

  let preferred = match completion {
    DragEnd::Complete(action) => action,
    DragEnd::DestroySource | DragEnd::Reject => Action::Move,
  };
  offer.set_actions(Action::Copy | Action::Move | Action::Ask, preferred);
  until_handed(
    client,
    |observed| {
      observed.roundtrip()?;
      Ok(observed.events.drag.selected == Some(preferred))
    },
    "destination did not receive the negotiated drag action",
  )?;

  Ok((entry, offer))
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
  until_handed(
    client,
    |observed| {
      observed.roundtrip()?;
      Ok(!observed.events.clicks.is_empty())
    },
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
  until_handed(
    client,
    |observed| {
      observed.roundtrip()?;
      Ok(observed.events.drag.entered.is_some())
    },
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
      &entered.surface == surface
        && format_valid
        && client.events.drag.actions == Some(Action::Copy | Action::Move | Action::Ask),
    ),
    "drag advertised the wrong surface, formats, or actions",
  )?;
  let offer = entered.offer.clone().ok_or("missing data offer")?;

  Ok((entered.serial, offer))
}

fn complete_drop(left: &mut Client, right: &mut Client, offer: Offer, entry: u32) -> Result<()> {
  until_handed(
    right,
    |client| {
      client.roundtrip()?;
      Ok(client.events.drag.destination_drop == DestinationDrop::Delivered)
    },
    "destination did not receive the drop",
  )?;
  let fd = memfd_create("console-drag-test", MemfdFlags::CLOEXEC)?;
  let data = File::from(fd);
  offer.receive(FORMAT.to_owned(), data.as_fd());
  right.roundtrip()?;
  until_handed(
    left,
    |client| {
      client.roundtrip()?;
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

  let mut bytes = [0; 12];
  data.read_exact_at(&mut bytes, 0)?;

  check(
    Equality::from(&bytes == PAYLOAD),
    "destination received the wrong drag payload",
  )?;

  match right.events.drag.selected {
    Some(Action::Ask) => {
      offer.set_actions(Action::Move, Action::Move);
      offer.accept(entry, Some(ALTERNATE_FORMAT.to_owned()));
      right.roundtrip()?;
      left.roundtrip()?;
      check(
        Equality::from(
          right.events.drag.selected == Some(Action::Ask)
            && left.events.drag.selected == Some(Action::Ask),
        ),
        "the final action was published before the destination finished",
      )?;
      check(
        Equality::from(left.events.drag.accepted.as_deref() == Some(ALTERNATE_FORMAT)),
        "the source did not receive the MIME type chosen after the Ask drop",
      )?;
    }
    Some(_) | None => {}
  }

  offer.finish();
  right.roundtrip()?;
  until_handed(
    left,
    |client| {
      client.roundtrip()?;
      Ok(
        client.events.drag.source_progress == SourceProgress::Finished
          && client.events.drag.selected == Some(Action::Move),
      )
    },
    "origin did not receive the completed move",
  )?;
  offer.destroy();

  Ok(())
}
