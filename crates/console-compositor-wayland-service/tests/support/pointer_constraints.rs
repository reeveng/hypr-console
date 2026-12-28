//! Check guest and host pointer constraints on a nested Wayland session.

use super::*;
use console_compositor_core::input::{Press, RelativeMotion};
use console_core_computer_concepts::Equality;
use console_core_geometry::Point;
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use console_operating_system::wayland::protocols::wp::pointer_constraints::zv1::client::{
  zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use console_operating_system::wayland::surface::PointerCapture;
use zwp_confined_pointer_v1::ZwpConfinedPointerV1;
use zwp_locked_pointer_v1::ZwpLockedPointerV1;
use zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Notice {
  Locked,
  Unlocked,
  Confined,
  Unconfined,
}

delegate_noop!(Events: ignore ZwpPointerConstraintsV1);

delegate_dispatch!(Events: [ZwpLockedPointerV1: ()] => QueueEvents);

impl HandleEvent<ZwpLockedPointerV1, ()> for Events {
  fn event(
    events: &mut Self,
    _: &ZwpLockedPointerV1,
    event: zwp_locked_pointer_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (zwp_locked_pointer_v1::EVT_LOCKED_OPCODE, zwp_locked_pointer_v1::Event::Locked) => {
        events.pointer_constraint.push(Notice::Locked)
      }
      (zwp_locked_pointer_v1::EVT_UNLOCKED_OPCODE, zwp_locked_pointer_v1::Event::Unlocked) => {
        events.pointer_constraint.push(Notice::Unlocked)
      }
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [ZwpConfinedPointerV1: ()] => QueueEvents);

impl HandleEvent<ZwpConfinedPointerV1, ()> for Events {
  fn event(
    events: &mut Self,
    _: &ZwpConfinedPointerV1,
    event: zwp_confined_pointer_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (event.opcode(), event) {
      (
        zwp_confined_pointer_v1::EVT_CONFINED_OPCODE,
        zwp_confined_pointer_v1::Event::Confined,
      ) => events.pointer_constraint.push(Notice::Confined),
      (
        zwp_confined_pointer_v1::EVT_UNCONFINED_OPCODE,
        zwp_confined_pointer_v1::Event::Unconfined,
      ) => events.pointer_constraint.push(Notice::Unconfined),
      (_, _) => {}
    }

    Ok(())
  }
}

fn expect_notices(client: &mut Client, expected: &[Notice]) -> Result<()> {
  client.wait_for(
    |connection| Ok(connection.events.pointer_constraint == expected),
    "pointer constraint notices did not arrive",
  )
}

fn expect_position(client: &mut Client, at: (f64, f64)) -> Result<()> {
  client.wait_for(
    |connection| Ok(connection.events.pointer_at == Some(at)),
    "pointer did not reach its expected position",
  )
}

fn expect_host_capture(
  host: &host::Host,
  wanted: PointerCapture,
  description: &str,
) -> Result<()> {
  until(
    || {
      let captured = host.pointer_capture()?;

      Ok(captured == wanted)
    },
    description,
  )
}

fn confine_with_hole(
  client: &Client,
  surface: &wl_surface::WlSurface,
  pointer: &wl_pointer::WlPointer,
) -> Result<ZwpConfinedPointerV1> {
  let queue = client.queue.handle();
  let manager: ZwpPointerConstraintsV1 = client.globals.bind(&queue, 1..=1, ())?;
  let input = client.compositor.create_region(&queue, ());
  input.add(0, 0, 300, 240);
  surface.set_input_region(Some(&input));
  input.subtract(0, 0, 300, 240);
  surface.commit();
  input.destroy();

  let area = client.compositor.create_region(&queue, ());
  area.add(0, 0, 400, 240);
  area.subtract(200, 0, 30, 240);
  let confinement = manager.confine_pointer(
    surface,
    pointer,
    Some(&area),
    Lifetime::Persistent,
    &queue,
    (),
  );
  area.destroy();

  Ok(confinement)
}

#[test]
fn removing_the_host_pointer_ends_the_guest_constraint() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("lost-pointer"))?;
  let socket = directory.join("host");
  let host = host::Host::with_relative_pointer(&socket)?;
  let mut server = Server::launch_at(directory, Some(&socket), None)?;
  let (mut client, window) = Client::with_window(&server, "lost-pointer")?;
  let (pointer, _relative) = relative_pointer::subscribe(&mut client)?;
  let queue = client.queue.handle();
  let manager: ZwpPointerConstraintsV1 = client.globals.bind(&queue, 1..=1, ())?;
  let _lock = manager.lock_pointer(
    &window.surface,
    &pointer,
    None,
    Lifetime::Persistent,
    &queue,
    (),
  );
  client.roundtrip()?;

  host.send(host::Event::Enter { x: 50.0, y: 30.0 })?;
  expect_notices(&mut client, &[Notice::Locked])?;
  expect_host_capture(&host, PointerCapture::Locked, "nested host did not lock")?;

  host.send(host::Event::RemovePointerCapability)?;
  expect_notices(&mut client, &[Notice::Locked, Notice::Unlocked])?;
  expect_host_capture(
    &host,
    PointerCapture::Free,
    "host pointer constraint was retained after losing the device",
  )?;

  server.stop()?;
  host.stop()
}

#[test]
fn a_destroyed_pointer_cannot_restore_a_queued_cursor_hint() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("lost-cursor-hint"))?;
  let socket = directory.join("host");
  let host = host::Host::with_relative_pointer(&socket)?;
  let mut server = Server::borderless_at(directory, Some(&socket))?;
  let (mut client, window) = Client::with_window(&server, "lost-cursor-hint")?;
  let (pointer, _relative) = relative_pointer::subscribe(&mut client)?;
  let queue = client.queue.handle();
  let _observer = client.seat.get_pointer(&queue, ());
  let manager: ZwpPointerConstraintsV1 = client.globals.bind(&queue, 1..=1, ())?;
  let lock = manager.lock_pointer(
    &window.surface,
    &pointer,
    None,
    Lifetime::Oneshot,
    &queue,
    (),
  );
  client.roundtrip()?;

  host.send(host::Event::Enter { x: 50.0, y: 30.0 })?;
  expect_notices(&mut client, &[Notice::Locked])?;
  expect_position(&mut client, (100.0, 60.0))?;

  expect_host_capture(&host, PointerCapture::Locked, "nested host did not lock")?;
  lock.set_cursor_position_hint(290.0, 180.0);
  window.surface.commit();
  client.roundtrip()?;
  lock.destroy();
  pointer.release();
  client.roundtrip()?;
  expect_host_capture(
    &host,
    PointerCapture::Free,
    "nested host did not release its lock",
  )?;
  client.roundtrip()?;

  match Equality::from(client.events.pointer_at == Some((100.0, 60.0))) {
    Equality::Equal => {}
    Equality::Unequal => {
      return Err(Failure::from(
        "cursor moved to a hint from a destroyed pointer",
      ));
    }
  }

  server.stop()?;
  host.stop()
}

#[test]
fn nested_lock_preserves_relative_motion_and_follows_host_release() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("pointer-lock"))?;
  let socket = directory.join("host");
  let host = host::Host::with_relative_pointer(&socket)?;
  let mut server = Server::borderless_at(directory, Some(&socket))?;
  let (mut client, window) = Client::with_window(&server, "pointer-lock")?;
  let (pointer, _relative) = relative_pointer::subscribe(&mut client)?;
  let queue = client.queue.handle();
  let manager: ZwpPointerConstraintsV1 = client.globals.bind(&queue, 1..=1, ())?;
  let _lock = manager.lock_pointer(
    &window.surface,
    &pointer,
    None,
    Lifetime::Oneshot,
    &queue,
    (),
  );
  client.roundtrip()?;
  assert!(client.events.pointer_constraint.is_empty());

  host.send(host::Event::Enter { x: 50.0, y: 30.0 })?;
  expect_notices(&mut client, &[Notice::Locked])?;
  expect_position(&mut client, (100.0, 60.0))?;
  expect_host_capture(&host, PointerCapture::Locked, "nested host did not lock")?;

  host.send(host::Event::Motion { x: 350.0, y: 125.0 })?;
  let motion = RelativeMotion {
    microseconds: 1_731_000,
    delta: Point { x: 20.0, y: 14.0 },
    unaccelerated: Point { x: 8.0, y: 6.0 },
  };
  host.send(host::Event::RelativeMotion(motion))?;
  client.wait_for(
    |connection| Ok(!connection.events.relative_motion.is_empty()),
    "locked window did not receive relative motion",
  )?;
  assert_eq!(client.events.pointer_at, Some((100.0, 60.0)));

  host.send(host::Event::ReleasePointerCapture)?;
  expect_notices(&mut client, &[Notice::Locked, Notice::Unlocked])?;
  host.send(host::Event::Motion { x: 350.0, y: 125.0 })?;
  expect_position(&mut client, (700.0, 250.0))?;
  assert_eq!(
    client.events.pointer_constraint,
    [Notice::Locked, Notice::Unlocked]
  );

  let replacement = manager.lock_pointer(
    &window.surface,
    &pointer,
    None,
    Lifetime::Oneshot,
    &queue,
    (),
  );
  expect_notices(
    &mut client,
    &[Notice::Locked, Notice::Unlocked, Notice::Locked],
  )?;
  replacement.set_cursor_position_hint(130.0, 100.0);
  window.surface.commit();
  replacement.set_cursor_position_hint(600.0, 180.0);
  replacement.destroy();
  expect_position(&mut client, (130.0, 100.0))?;
  assert_eq!(client.events.relative_motion.len(), 1);
  expect_host_capture(&host, PointerCapture::Free, "nested host did not unlock")?;

  server.stop()?;
  host.stop()
}

#[test]
fn nested_confinement_respects_holes_input_regions_and_surface_commit() -> Result<()> {
  let (host, mut server) = check_directory()?;
  let (mut client, window) = Client::with_window(&server, "pointer-confinement")?;
  let (pointer, _relative) = relative_pointer::subscribe(&mut client)?;
  let queue = client.queue.handle();
  let confinement = confine_with_hole(&client, &window.surface, &pointer)?;
  client.roundtrip()?;
  let replacement = prepare_replacement(&host, &mut client, &queue)?;
  replacement.add(240, 0, 160, 240);
  confinement.set_region(Some(&replacement));
  replacement.subtract(240, 0, 160, 240);
  replacement.destroy();
  client.roundtrip()?;
  host.send(host::Event::Motion { x: 80.0, y: 30.0 })?;
  expect_position(&mut client, (160.0, 60.0))?;
  assert_eq!(client.events.pointer_constraint, [Notice::Confined]);

  window.surface.commit();
  check_host(&host, &mut client)?;

  let released = prepare_released(&host, &mut client)?;
  expect_position(&mut client, (280.0, 60.0))?;
  assert_eq!(client.events.pointer_constraint, released);

  server.stop()?;
  host.stop()
}

#[cfg(test)]
fn check_directory() -> Result<(crate::host::Host, Server)> {
  let directory = LocalTemporaryDirectories::run(private("pointer-confinement"))?;
  let socket = directory.join("host");
  let host = host::Host::with_relative_pointer(&socket)?;
  let server = Server::borderless_at(directory, Some(&socket))?;
  Ok((host, server))
}

#[cfg(test)]
fn prepare_replacement(
  host: &crate::host::Host,
  client: &mut Client,
  queue: &QueueHandle<Events>,
) -> Result<console_operating_system::wayland::client::protocol::wl_region::WlRegion> {
  host.send(host::Event::Enter { x: 50.0, y: 30.0 })?;
  expect_notices(client, &[Notice::Confined])?;
  expect_host_capture(
    host,
    PointerCapture::Confined,
    "nested host did not confine",
  )?;

  host.send(host::Event::Motion { x: 140.0, y: 30.0 })?;
  expect_position(client, (199.0, 60.0))?;
  Ok(client.compositor.create_region(queue, ()))
}

#[cfg(test)]
fn check_host(host: &crate::host::Host, client: &mut Client) -> Result<()> {
  expect_notices(client, &[Notice::Confined, Notice::Unconfined])?;
  host.send(host::Event::Motion { x: 140.0, y: 30.0 })?;
  expect_notices(
    client,
    &[Notice::Confined, Notice::Unconfined, Notice::Confined],
  )?;
  host.send(host::Event::Motion { x: 170.0, y: 30.0 })?;
  expect_position(client, (299.0, 60.0))?;
  Ok(())
}

#[cfg(test)]
fn prepare_released(host: &crate::host::Host, client: &mut Client) -> Result<[Notice; 4]> {
  for (code, press) in [
    (KeyCode::KEY_LEFTMETA, Press::Down),
    (KeyCode::KEY_ESC, Press::Down),
    (KeyCode::KEY_ESC, Press::Up),
    (KeyCode::KEY_LEFTMETA, Press::Up),
  ] {
    host.send(host::Event::KeyEdge { code, press })?;
  }

  let released = [
    Notice::Confined,
    Notice::Unconfined,
    Notice::Confined,
    Notice::Unconfined,
  ];
  expect_notices(client, &released)?;
  expect_host_capture(
    host,
    PointerCapture::Free,
    "nested host did not release confinement",
  )?;
  host.send(host::Event::Motion { x: 140.0, y: 30.0 })?;
  Ok(released)
}
