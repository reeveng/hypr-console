//! Exercise relative motion on a scaled nested output with separate clients.

use super::*;
use console_compositor_core::input::RelativeMotion;
use console_core_geometry::Point;
use console_wayland::protocols::wp::relative_pointer::zv1::client::{
  zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1;
use zwp_relative_pointer_v1::ZwpRelativePointerV1;

delegate_noop!(Events: ignore ZwpRelativePointerManagerV1);

impl Dispatch<ZwpRelativePointerV1, ()> for Events {
  fn event(
    events: &mut Self,
    _: &ZwpRelativePointerV1,
    event: zwp_relative_pointer_v1::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    use zwp_relative_pointer_v1::{EVT_RELATIVE_MOTION_OPCODE, Event};

    match (event.opcode(), event) {
      (
        EVT_RELATIVE_MOTION_OPCODE,
        Event::RelativeMotion {
          utime_hi,
          utime_lo,
          dx,
          dy,
          dx_unaccel,
          dy_unaccel,
        },
      ) => {
        events.relative_motion.push(RelativeMotion {
          microseconds: u64::from(utime_hi).wrapping_shl(u32::BITS) | u64::from(utime_lo),
          delta: Point { x: dx, y: dy },
          unaccelerated: Point {
            x: dx_unaccel,
            y: dy_unaccel,
          },
        });
      }
      (_, _) => {}
    }
  }
}

pub(super) fn subscribe(
  client: &mut Client,
) -> Result<(wl_pointer::WlPointer, ZwpRelativePointerV1)> {
  let queue = client.queue.handle();
  let manager: ZwpRelativePointerManagerV1 = client.globals.bind(&queue, 1..=1, ())?;
  let pointer = client.seat.get_pointer(&queue, ());
  let relative = manager.get_relative_pointer(&pointer, &queue, ());
  manager.destroy();
  client.roundtrip()?;

  Ok((pointer, relative))
}

#[test]
fn nested_relative_motion_survives_edges_and_follows_pointer_focus() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("nested-relative"))?;
  let socket = directory.join("host");
  let host = host::Host::with_relative_pointer(&socket)?;
  let mut server = Server::launch_at(directory, Some(&socket), None)?;
  let mut left = Client::connect(&server)?;
  let left_window = left.window("relative-left")?;
  let (_left_pointer, _left_relative) = subscribe(&mut left)?;
  let mut right = Client::connect(&server)?;
  let right_window = right.window("relative-right")?;
  let (right_pointer, _right_relative) = subscribe(&mut right)?;

  host.send(host::Event::Enter { x: 30.0, y: 30.0 })?;
  host.send(host::Event::Motion { x: 0.0, y: 30.0 })?;
  until_handed(
    &mut left,
    |client| {
      client.roundtrip()?;
      Ok(client.events.pointer_at == Some((0.0, 60.0)))
    },
    "pointer did not reach the left edge",
  )?;
  assert!(left.events.relative_motion.is_empty());

  let motion = RelativeMotion {
    microseconds: 2_u64.wrapping_shl(u32::BITS) | 597,
    delta: Point { x: -3.25, y: 0.0 },
    unaccelerated: Point { x: -2.0, y: 0.0 },
  };
  host.send(host::Event::RelativeMotion(motion))?;
  let expected = RelativeMotion {
    delta: Point { x: -6.5, y: 0.0 },
    ..motion
  };
  expect_relative_motion(&mut left, expected)?;
  assert_eq!(left.events.pointer_at, Some((0.0, 60.0)));
  right.roundtrip()?;
  assert!(right.events.relative_motion.is_empty());

  host.send(host::Event::Motion { x: 300.0, y: 30.0 })?;
  until_handed(
    &mut right,
    |client| {
      client.roundtrip()?;
      Ok(client.events.pointer_focus.as_ref() == Some(&right_window.surface))
    },
    "right window did not gain pointer focus",
  )?;
  host.send(host::Event::RelativeMotion(motion))?;
  expect_relative_motion(&mut right, expected)?;

  right_pointer.release();
  right.roundtrip()?;
  host.send(host::Event::RelativeMotion(motion))?;
  host.send(host::Event::Motion { x: 30.0, y: 30.0 })?;
  until_handed(
    &mut left,
    |client| {
      client.roundtrip()?;
      Ok(client.events.pointer_focus.as_ref() == Some(&left_window.surface))
    },
    "pointer did not return to the left window",
  )?;
  assert_eq!(left.events.relative_motion, [expected]);
  right.roundtrip()?;
  assert_eq!(right.events.relative_motion, [expected]);

  server.stop()?;
  host.stop()
}

fn expect_relative_motion(client: &mut Client, expected: RelativeMotion) -> Result<()> {
  until_handed(
    client,
    |observed| {
      observed.roundtrip()?;

      Ok(observed.events.relative_motion.as_slice() == [expected])
    },
    "the focused client did not receive the expected relative motion",
  )
}
