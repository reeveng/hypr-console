//! Exercise primary selection over separate client connections.

use super::*;
use console_operating_system::wayland::client::event_created_child;
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use console_operating_system::wayland::protocols::wp::primary_selection::zv1::client::{
  zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
  zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
  zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
  zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};

#[derive(Default)]
pub(super) struct Selection {
  current: Option<ZwpPrimarySelectionOfferV1>,
  formats: Vec<String>,
  writes: Vec<io::Result<()>>,
  cancelled: Vec<ZwpPrimarySelectionSourceV1>,
}

delegate_noop!(Events: ignore ZwpPrimarySelectionDeviceManagerV1);

delegate_dispatch!(Events: [ZwpPrimarySelectionDeviceV1: ()] => QueueEvents);

impl HandleEvent<ZwpPrimarySelectionDeviceV1, ()> for Events {
  fn event(
    state: &mut Self,
    _: &ZwpPrimarySelectionDeviceV1,
    event: zwp_primary_selection_device_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        zwp_primary_selection_device_v1::EVT_SELECTION_OPCODE,
        zwp_primary_selection_device_v1::Event::Selection { id },
      ) => state.primary.current = id,
      (_, _) => {}
    }

    Ok(())
  }

  event_created_child!(Events, ZwpPrimarySelectionDeviceV1, [zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (ZwpPrimarySelectionOfferV1, ())]);
}

delegate_dispatch!(Events: [ZwpPrimarySelectionOfferV1: ()] => QueueEvents);

impl HandleEvent<ZwpPrimarySelectionOfferV1, ()> for Events {
  fn event(
    state: &mut Self,
    _: &ZwpPrimarySelectionOfferV1,
    event: zwp_primary_selection_offer_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        zwp_primary_selection_offer_v1::EVT_OFFER_OPCODE,
        zwp_primary_selection_offer_v1::Event::Offer { mime_type },
      ) => state.primary.formats.push(mime_type),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [ZwpPrimarySelectionSourceV1: ()] => QueueEvents);

impl HandleEvent<ZwpPrimarySelectionSourceV1, ()> for Events {
  fn event(
    state: &mut Self,
    wire: &ZwpPrimarySelectionSourceV1,
    event: zwp_primary_selection_source_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        zwp_primary_selection_source_v1::EVT_SEND_OPCODE,
        zwp_primary_selection_source_v1::Event::Send { fd, .. },
      ) => state
        .primary
        .writes
        .push(File::from(fd).write_all_at(b"hello", 0)),
      (
        zwp_primary_selection_source_v1::EVT_CANCELLED_OPCODE,
        zwp_primary_selection_source_v1::Event::Cancelled,
      ) => state.primary.cancelled.push(wire.clone()),
      (_, _) => {}
    }

    Ok(())
  }
}

#[test]
fn only_focused_clients_can_claim_and_read_current_offers() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("nested-primary"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::borderless(Some(&socket))?;
  let (mut app, window) = Client::with_window(&nested, "select")?;
  let handle = app.queue.handle();
  let _pointer = app.seat.get_pointer(&handle, ());
  let _keyboard = app.seat.get_keyboard(&handle, ());
  let manager: ZwpPrimarySelectionDeviceManagerV1 = app.globals.bind(&handle, 1..=1, ())?;
  let device = manager.get_device(&app.seat, &handle, ());
  let serial = expect_nested_click_and_key(&host, &mut app, &window.surface)?;
  let source = manager.create_source(&handle, ());
  source.offer("text/plain".to_owned());
  device.set_selection(Some(&source), 0);
  app.roundtrip()?;
  assert!(app.events.primary.current.is_none());
  device.set_selection(Some(&source), serial);
  app.roundtrip()?;
  let stale = app
    .events
    .primary
    .current
    .take()
    .ok_or("missing original offer")?;
  let replacement = manager.create_source(&handle, ());
  replacement.offer("text/plain".to_owned());
  device.set_selection(Some(&replacement), serial);
  app.roundtrip()?;
  assert_eq!(app.events.primary.cancelled, [source]);
  assert!(app.events.primary.current.is_some());
  let mut reader = Client::connect(&nested)?;
  let queue = reader.queue.handle();
  let _keys = reader.seat.get_keyboard(&queue, ());
  let other: ZwpPrimarySelectionDeviceManagerV1 = reader.globals.bind(&queue, 1..=1, ())?;
  let _device = other.get_device(&reader.seat, &queue, ());
  let _target = reader.window("paste")?;
  reader.roundtrip()?;
  app.roundtrip()?;
  assert!(app.events.primary.current.is_none());
  check_transfer(&mut app, &mut reader, &stale, &device, serial)?;
  replacement.destroy();
  app.roundtrip()?;
  reader.roundtrip()?;
  assert!(reader.events.primary.current.is_none());
  nested.stop()?;
  host.stop()
}

fn check_transfer(
  app: &mut Client,
  reader: &mut Client,
  stale: &ZwpPrimarySelectionOfferV1,
  device: &ZwpPrimarySelectionDeviceV1,
  serial: u32,
) -> Result<()> {
  let received = reader
    .events
    .primary
    .current
    .as_ref()
    .ok_or("focus did not move to reader")?;

  match Equality::from(reader.events.primary.formats == ["text/plain"]) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Failure::from("unexpected primary selection formats")),
  }

  let memory = console_operating_system_descriptors::memory::anonymous("primary")?;
  let file = File::from(memory);
  stale.receive("text/plain".to_owned(), file.as_fd());
  device.set_selection(None, serial);
  received.receive("image/png".to_owned(), file.as_fd());
  reader.roundtrip()?;
  check_roundtrip(app, reader, &file)?;
  app.roundtrip()?;
  let transfer = app.events.primary.writes.pop().ok_or("no transfer")?;
  transfer?;
  check_transferred_contents(&file)
}

fn check_roundtrip(app: &mut Client, reader: &mut Client, file: &File) -> Result<()> {
  app.roundtrip()?;

  match (
    app.events.primary.writes.as_slice(),
    app.events.primary.cancelled.as_slice(),
  ) {
    ([], [_]) => {}
    _ => {
      return Err(Failure::from(
        "invalid request changed the primary selection",
      ));
    }
  }

  let current = reader.events.primary.current.as_ref().ok_or("lost offer")?;
  current.receive("text/plain".to_owned(), file.as_fd());
  reader.roundtrip()?;
  Ok(())
}

fn check_transferred_contents(file: &File) -> Result<()> {
  let mut bytes = [0; 5];
  file.read_exact_at(&mut bytes, 0)?;

  match &bytes {
    b"hello" => Ok(()),
    _ => Err(Failure::from("incorrect primary selection payload")),
  }
}
