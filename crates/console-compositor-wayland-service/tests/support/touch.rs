//! A nested client sees native touch events, including independent contacts.

use super::{Client, Failure, Result, Server, applied, host, write_configuration};
use console_core_computer_concepts::Equality;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use console_operating_system::wayland::client::protocol::{wl_seat, wl_surface::WlSurface, wl_touch};
use console_operating_system::wayland::client::{EventResult, HandleEvent, QueueEvents, delegate_dispatch};
use console_operating_system::wayland::client::{QueueHandle, WEnum};
use console_operating_system::wayland::protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1;
use serde_json::json;

#[derive(Default)]
pub(super) struct Events {
  capabilities: Option<wl_seat::Capability>,
  changes: Vec<Change>,
  cancelled: Vec<wl_touch::WlTouch>,
  releases: Vec<wl_touch::WlTouch>,
}

#[derive(Debug, PartialEq)]
enum Change {
  Down {
    id: i32,
    surface: WlSurface,
    at: (f64, f64),
  },
  Motion {
    id: i32,
    at: (f64, f64),
  },
  Up(i32),
  Frame,
  Cancel,
}

delegate_dispatch!(super::Events: [wl_seat::WlSeat: ()] => QueueEvents);

impl HandleEvent<wl_seat::WlSeat, ()> for super::Events {
  fn event(
    state: &mut Self,
    _: &wl_seat::WlSeat,
    event: wl_seat::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        wl_seat::EVT_CAPABILITIES_OPCODE,
        wl_seat::Event::Capabilities {
          capabilities: WEnum::Value(capabilities),
        },
      ) => state.touch.capabilities = Some(capabilities),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [wl_touch::WlTouch: ()] => QueueEvents);

impl HandleEvent<wl_touch::WlTouch, ()> for super::Events {
  fn event(
    state: &mut Self,
    wire: &wl_touch::WlTouch,
    event: wl_touch::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use wl_touch::{
      EVT_CANCEL_OPCODE, EVT_DOWN_OPCODE, EVT_FRAME_OPCODE, EVT_MOTION_OPCODE, EVT_UP_OPCODE,
      Event,
    };

    let change = match (event.opcode(), event) {
      (
        EVT_DOWN_OPCODE,
        Event::Down {
          id, surface, x, y, ..
        },
      ) => Change::Down {
        id,
        surface,
        at: (x, y),
      },
      (EVT_MOTION_OPCODE, Event::Motion { id, x, y, .. }) => Change::Motion { id, at: (x, y) },
      (EVT_UP_OPCODE, Event::Up { id, .. }) => {
        state.touch.releases.push(wire.clone());
        Change::Up(id)
      }
      (EVT_FRAME_OPCODE, Event::Frame) => Change::Frame,
      (EVT_CANCEL_OPCODE, Event::Cancel) => {
        state.touch.cancelled.push(wire.clone());
        Change::Cancel
      }
      (_, _) => return Ok(()),
    };

    state.touch.changes.push(change);

    Ok(())
  }
}

fn subscribe(client: &mut Client) -> Result<wl_touch::WlTouch> {
  client.wait_for(
    |client_2| {
      Ok(
        client_2
          .events
          .touch
          .capabilities
          .is_some_and(|available| available.contains(wl_seat::Capability::Touch)),
      )
    },
    "the nested seat did not advertise touch",
  )?;
  let touch = client.seat.get_touch(&client.queue.handle(), ());
  client.roundtrip()?;

  Ok(touch)
}

#[test]
fn nested_touch_keeps_each_contact_on_its_window_and_cancels_on_lock() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("touch-host"))?;
  let socket = directory.join("host");
  let config = directory.join("console/compositor.json");
  write_configuration(
    &config,
    &json!({"version": 1, "outputs": {"CONSOLE-1": {"transform": 1}}}),
  )?;
  let host = host::Host::start(&socket)?;
  let mut server = Server::launch_at(directory, Some(&socket), None)?;
  let (mut left, first) = Client::with_window(&server, "left")?;
  let _left_touch = subscribe(&mut left)?;
  let (mut right, second) = Client::with_window(&server, "right")?;
  let _right_touch = subscribe(&mut right)?;
  let outputs = server.outputs()?;
  let output = match outputs.as_slice() {
    [output] => output,
    others => {
      return Err(Failure::from(format!(
        "expected one host output, got {others:?}"
      )));
    }
  };

  assert_eq!((output.width, output.height), (480, 800));

  let windows = server.windows()?;

  for (window, x) in windows.into_iter().zip([0, 240]) {
    applied(
      &server,
      json!({
        "action": "set_floating_geometry", "id": window.id, "x": x, "y": 0, "width": 240, "height": 800
      }),
    )?;
  }

  server.tiles(&[("left", 0, 0, 240, 800), ("right", 240, 0, 240, 800)])?;

  let [initial_left, initial_right] = start_two_contacts(
    &host,
    [&mut left, &mut right],
    [&first.surface, &second.surface],
  )?;
  move_contact_outside_its_window(&host, &mut left, initial_left)?;
  let restarted = restart_cancelled_contact(&host, &mut right, initial_right)?;
  let _locker = lock_during_contact(
    &server,
    &host,
    &mut right,
    &second.surface,
    [initial_right, restarted],
  )?;

  server.stop()?;
  host.stop()
}

fn start_two_contacts(
  host: &host::Host,
  [left, right]: [&mut Client; 2],
  [first, second]: [&WlSurface; 2],
) -> Result<[i32; 2]> {
  let left_id = start_two_contacts_left_id(host, left, first)?;
  let right_id = expect_first_touch(right, second, (120.0, 200.0))?;

  match Equality::from(left_id == right_id) {
    Equality::Equal => Err(Failure::from(
      "concurrent contacts share a Wayland touch ID",
    )),
    Equality::Unequal => Ok([left_id, right_id]),
  }
}

fn start_two_contacts_left_id(
  host: &host::Host,
  left: &mut Client,
  first: &WlSurface,
) -> Result<i32> {
  host.send(host::Event::TouchDown {
    id: 8,
    x: 50.0,
    y: 30.0,
  })?;
  host.send(host::Event::TouchDown {
    id: 9,
    x: 300.0,
    y: 60.0,
  })?;
  host.send(host::Event::TouchFrame)?;
  let left_id = expect_first_touch(left, first, (60.0, 100.0))?;
  Ok(left_id)
}

fn expect_first_touch(
  client: &mut Client,
  expected_surface: &WlSurface,
  expected_at: (f64, f64),
) -> Result<i32> {
  client.wait_for(
    |observed| Ok(observed.events.touch.changes.contains(&Change::Frame)),
    "the first touch frame was not delivered",
  )?;

  match client.events.touch.changes.as_slice() {
    [Change::Down { id, surface, at }, Change::Frame] => {
      match Equality::from((surface, at) == (expected_surface, &expected_at)) {
        Equality::Equal => Ok(*id),
        Equality::Unequal => Err(Failure::from(format!(
          "touch {id} targeted {surface:?} at {at:?}"
        ))),
      }
    }
    events => Err(Failure::from(format!(
      "expected a down and a frame, got {events:?}"
    ))),
  }
}

fn move_contact_outside_its_window(
  host: &host::Host,
  client: &mut Client,
  id: i32,
) -> Result<()> {
  host.send(host::Event::TouchMotion {
    id: 8,
    x: 250.0,
    y: 45.0,
  })?;
  host.send(host::Event::TouchUp(8))?;
  host.send(host::Event::TouchFrame)?;
  client.wait_for(
    |observed| {
      Ok(observed.events.touch.changes.ends_with(&[
        Change::Motion {
          id,
          at: (300.0, 150.0),
        },
        Change::Up(id),
        Change::Frame,
      ]))
    },
    "motion outside the initial window did not follow its contact",
  )?;

  finish_clicks(client)
}

fn finish_clicks(client: &mut Client) -> Result<()> {
  match client.events.clicks.as_slice() {
    [] => Ok(()),
    clicks => Err(Failure::from(format!(
      "touch produced pointer clicks {clicks:?}"
    ))),
  }
}

fn restart_cancelled_contact(
  host: &host::Host,
  client: &mut Client,
  previous: i32,
) -> Result<i32> {
  host.send(host::Event::TouchCancel)?;
  client.wait_for(
    |observed| Ok(observed.events.touch.changes.last() == Some(&Change::Cancel)),
    "the host did not cancel its active touch",
  )?;
  host.send(host::Event::TouchUp(9))?;
  host.send(host::Event::TouchDown {
    id: 9,
    x: 300.0,
    y: 60.0,
  })?;
  host.send(host::Event::TouchFrame)?;
  finish_changes(client, previous)
}

fn finish_changes(client: &mut Client, previous: i32) -> Result<i32> {
  client.wait_for(
    |observed| Ok(observed.events.touch.changes.len() == 5),
    "the seat did not accept a new gesture after cancellation",
  )?;

  match client.events.touch.changes.as_slice() {
    [_, _, Change::Cancel, Change::Down { id, .. }, Change::Frame] => {
      match Equality::from(*id == previous) {
        Equality::Equal => Err(Failure::from(
          "the restarted contact reused its cancelled Wayland touch ID",
        )),
        Equality::Unequal => Ok(*id),
      }
    }
    events => Err(Failure::from(format!(
      "expected a fresh gesture after cancellation, got {events:?}"
    ))),
  }
}

fn lock_during_contact(
  server: &Server,
  host: &host::Host,
  client: &mut Client,
  surface: &WlSurface,
  [previous, restarted]: [i32; 2],
) -> Result<Client> {
  let mut locker = Client::connect(server)?;
  let queue = locker.queue.handle();
  let locks: ExtSessionLockManagerV1 = locker.globals.bind(&queue, 1..=1, ())?;
  let _lock = locks.lock(&queue, ());
  locker.roundtrip()?;
  lock_during_contact_send(host, client)?;
  let expected = [
    Change::Down {
      id: previous,
      surface: surface.clone(),
      at: (120.0, 200.0),
    },
    Change::Frame,
    Change::Cancel,
    Change::Down {
      id: restarted,
      surface: surface.clone(),
      at: (120.0, 200.0),
    },
    Change::Frame,
    Change::Cancel,
  ];
  let events = &client.events.touch.changes;

  lock_during_contact_with_events(locker, &expected, events)
}

fn lock_during_contact_send(host: &host::Host, client: &mut Client) -> Result<()> {
  client.wait_for(
    |observed| Ok(observed.events.touch.changes.last() == Some(&Change::Cancel)),
    "locking the session did not cancel its active touch",
  )?;
  host.send(host::Event::TouchUp(9))?;
  host.send(host::Event::TouchFrame)?;
  host.send(host::Event::TouchCancel)?;
  client.roundtrip()?;
  Ok(())
}

fn lock_during_contact_with_events(
  locker: Client,
  expected: &[Change; 6],
  events: &Vec<Change>,
) -> Result<Client> {
  match Equality::from(events.as_slice() == expected) {
    Equality::Equal => Ok(locker),
    Equality::Unequal => Err(Failure::from(format!(
      "expected contact cancellation on lock, got {events:?}"
    ))),
  }
}

#[test]
fn destroying_the_touch_target_cannot_route_its_contact_to_the_window_under_it() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("touch-destroyed-target"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut server = Server::borderless_at(directory, Some(&socket))?;
  let (mut left, first) = Client::with_window(&server, "left")?;
  let _left_touch = subscribe(&mut left)?;
  let (mut right, second) = Client::with_window(&server, "right")?;
  let _right_touch = subscribe(&mut right)?;
  server.tiles(&[("left", 0, 0, 400, 480), ("right", 400, 0, 400, 480)])?;

  host.send(host::Event::TouchDown {
    id: 8,
    x: 50.0,
    y: 30.0,
  })?;
  host.send(host::Event::TouchFrame)?;
  left.wait_for(
    |client| {
      Ok(matches!(
        client.events.touch.changes.as_slice(),
        [Change::Down { surface, .. }, Change::Frame] if *surface == first.surface
      ))
    },
    "the first window did not receive the touch",
  )?;

  first.toplevel.destroy();
  first.shell_surface.destroy();
  first.surface.destroy();
  left.wait_for(
    |client| Ok(client.events.touch.changes.last() == Some(&Change::Cancel)),
    "destroying the touched surface did not cancel its contact",
  )?;
  server.tiles(&[("right", 0, 0, 800, 480)])?;

  host.send(host::Event::TouchMotion {
    id: 8,
    x: 50.0,
    y: 30.0,
  })?;
  host.send(host::Event::TouchUp(8))?;
  host.send(host::Event::TouchFrame)?;
  host.send(host::Event::TouchDown {
    id: 8,
    x: 50.0,
    y: 30.0,
  })?;
  host.send(host::Event::TouchFrame)?;
  right.wait_for(
    |client| Ok(client.events.touch.changes.last() == Some(&Change::Frame)),
    "the replacement window did not receive a new touch",
  )?;
  assert!(matches!(
    right.events.touch.changes.as_slice(),
    [Change::Down { surface, .. }, Change::Frame] if *surface == second.surface
  ));

  server.stop()?;
  host.stop()
}

#[test]
fn cancel_only_reaches_touch_resources_that_saw_the_cancelled_contact() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("touch-resource-cancel"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut server = Server::borderless_at(directory, Some(&socket))?;
  let (mut client, first) = Client::with_window(&server, "left")?;
  let _second = client.window("right")?;
  let original = subscribe(&mut client)?;
  server.tiles(&[("left", 0, 0, 400, 480), ("right", 400, 0, 400, 480)])?;

  begin_contact_before_subscribing(&host, &mut client)?;

  let added = subscribe(&mut client)?;
  host.send(host::Event::TouchDown {
    id: 9,
    x: 300.0,
    y: 60.0,
  })?;
  host.send(host::Event::TouchFrame)?;
  client.wait_for(
    |observed| {
      Ok(matches!(
        observed.events.touch.changes.as_slice(),
        [
          Change::Down { .. },
          Change::Frame,
          Change::Down { .. },
          Change::Down { .. },
          Change::Frame,
          Change::Frame
        ]
      ))
    },
    "both touch resources did not see the second contact",
  )?;

  first.toplevel.destroy();
  first.shell_surface.destroy();
  first.surface.destroy();
  client.roundtrip()?;

  assert_eq!(
    client.events.touch.cancelled.as_slice(),
    std::slice::from_ref(&original),
    "cancellation reached a resource that never saw the first contact"
  );

  expect_surviving_contact_release(&host, &mut client, &added)?;
  server.stop()?;
  host.stop()
}

fn begin_contact_before_subscribing(host: &host::Host, client: &mut Client) -> Result<()> {
  host.send(host::Event::TouchDown {
    id: 8,
    x: 50.0,
    y: 30.0,
  })?;
  host.send(host::Event::TouchFrame)?;
  client.wait_for(
    |observed| {
      Ok(matches!(
        observed.events.touch.changes.as_slice(),
        [Change::Down { .. }, Change::Frame]
      ))
    },
    "the original touch resource did not see the first contact",
  )
}

fn expect_surviving_contact_release(
  host: &host::Host,
  client: &mut Client,
  receiver: &wl_touch::WlTouch,
) -> Result<()> {
  host.send(host::Event::TouchUp(9))?;
  host.send(host::Event::TouchFrame)?;
  client.wait_for(
    |observed| Ok(observed.events.touch.releases.as_slice() == std::slice::from_ref(receiver)),
    "the added resource did not receive the surviving contact's release",
  )
}

#[test]
fn the_last_virtual_pointer_restores_the_host_seat_capabilities() -> Result<()> {
  use console_operating_system::wayland::protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1;

  let directory = LocalTemporaryDirectories::run(private("nested-virtual-pointer"))?;
  let socket = directory.join("host");
  let host = host::Host::start(&socket)?;
  let mut nested = Server::launch(Some(&socket))?;
  let (mut client, window) = Client::with_window(&nested, "pointer")?;
  let queue = client.queue.handle();
  let manager: ZwlrVirtualPointerManagerV1 = client.globals.bind(&queue, 2..=2, ())?;
  host.send(host::Event::RemovePointerCapability)?;
  let base = wl_seat::Capability::Keyboard | wl_seat::Capability::Touch;
  client.wait_for(
    |observed| Ok(observed.events.touch.capabilities == Some(base)),
    "host pointer was not removed",
  )?;
  let first = manager.create_virtual_pointer(Some(&client.seat), &queue, ());
  let second = manager.create_virtual_pointer_with_output(Some(&client.seat), None, &queue, ());
  client.roundtrip()?;
  let available = Some(base | wl_seat::Capability::Pointer);
  assert_eq!(client.events.touch.capabilities, available);
  let _pointer = client.seat.get_pointer(&queue, ());
  first.destroy();
  second.motion_absolute(1, 50, 50, 100, 100);
  second.frame();
  client.roundtrip()?;
  assert_eq!(client.events.touch.capabilities, available);
  assert_eq!(client.events.pointer_focus, Some(window.surface));
  second.destroy();
  client.roundtrip()?;
  assert_eq!(client.events.touch.capabilities, Some(base));
  assert_eq!(client.events.pointer_focus, None);
  nested.stop()?;
  host.stop()
}
