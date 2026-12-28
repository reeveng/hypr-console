//! Verify presentation promises across commits and synchronized surface trees.

use super::{
  Client, Failure, LocalTemporaryDirectories, Result, Server, applied, output, private,
  write_configuration,
};
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_core_time::{Duration, monotonic_time};
use console_operating_system::timer::LinuxMonotonic;
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use console_operating_system::wayland::client::{QueueHandle, WEnum};
use console_operating_system::wayland::protocols::wp::presentation_time::client::{
  wp_presentation::{self, WpPresentation},
  wp_presentation_feedback::{self, WpPresentationFeedback},
};
use console_operating_system::wayland::{Effect, client::protocol::wl_output::WlOutput};
use serde_json::json;
use std::{cmp::Ordering, ops::RangeInclusive};

const LINUX_MONOTONIC_CLOCK: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Promise {
  Superseded,
  Visible,
  SameCommit,
  Uncommitted,
  SynchronizedChild,
}

#[derive(Default)]
pub(super) struct Events {
  clock: Option<u32>,
  received: Vec<(Promise, wp_presentation_feedback::Event)>,
}

delegate_dispatch!(super::Events: [WpPresentation: ()] => QueueEvents);

impl HandleEvent<WpPresentation, ()> for super::Events {
  fn event(
    state: &mut Self,
    _: &WpPresentation,
    event: wp_presentation::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use wp_presentation::{EVT_CLOCK_ID_OPCODE, Event};

    match (event.opcode(), event) {
      (EVT_CLOCK_ID_OPCODE, Event::ClockId { clk_id }) => state.presentation.clock = Some(clk_id),
      (_, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(super::Events: [WpPresentationFeedback: Promise] => QueueEvents);

impl HandleEvent<WpPresentationFeedback, Promise> for super::Events {
  fn event(
    state: &mut Self,
    _: &WpPresentationFeedback,
    event: wp_presentation_feedback::Event,
    tag: &Promise,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    state.presentation.received.push((*tag, event));

    Ok(())
  }
}

#[test]
fn presentation_reports_the_visible_commit_and_discards_superseded_promises() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("presentation-output"))?;
  write_configuration(
    &directory.join("console/compositor.json"),
    &json!({
      "version": 1, "virtual_outputs": [{"width": 320, "height": 200}]
    }),
  )?;
  let mut server = Server::launch_at(directory, None, None)?;
  applied(&server, json!({"action": "focus_output", "output": 2}))?;
  let (mut client, window) = Client::with_window(&server, "presentation-feedback")?;
  let queue = client.queue.handle();
  let presentation: WpPresentation = client.globals.bind(&queue, 1..=1, ())?;
  let (_first, second) = output::bind_both_outputs(&mut client)?;
  assert_eq!(
    client.events.presentation.clock,
    Some(LINUX_MONOTONIC_CLOCK)
  );

  let Ok(started) = monotonic_time().run(&mut &LinuxMonotonic);
  let _superseded = presentation.feedback(&window.surface, &queue, Promise::Superseded);
  window.surface.commit();
  let _visible = presentation.feedback(&window.surface, &queue, Promise::Visible);
  let _same_commit = presentation.feedback(&window.surface, &queue, Promise::SameCommit);
  window.surface.commit();
  let _uncommitted = presentation.feedback(&window.surface, &queue, Promise::Uncommitted);
  expect_same_commit_presented(&mut client)?;

  let Ok(finished) = monotonic_time().run(&mut &LinuxMonotonic);
  let interval = started..=finished;
  let notices = &client.events.presentation.received;
  assert!(notices.iter().any(|(tag, event)| matches!(
    (*tag, event),
    (
      Promise::Superseded,
      wp_presentation_feedback::Event::Discarded
    )
  )));
  let visible = presented(notices, Promise::Visible, &second, &interval)?;
  let same_commit = presented(notices, Promise::SameCommit, &second, &interval)?;
  assert_eq!(visible, same_commit);
  assert!(notices.iter().all(|(tag, _)| *tag != Promise::Uncommitted));
  window.toplevel.destroy();
  window.shell_surface.destroy();
  window.surface.destroy();
  client.wait_for(
    |observed| {
      Ok(
        observed
          .events
          .presentation
          .received
          .iter()
          .any(|(tag, event)| {
            matches!(
              (*tag, event),
              (
                Promise::Uncommitted,
                wp_presentation_feedback::Event::Discarded
              )
            )
          }),
      )
    },
    "destroying the surface did not discard its uncommitted promise",
  )?;

  server.stop()
}

fn expect_same_commit_presented(client: &mut Client) -> Result<()> {
  client.wait_for(
    |observed| {
      Ok(
        observed
          .events
          .presentation
          .received
          .iter()
          .any(|(tag, event)| {
            matches!(
              (*tag, &event),
              (
                Promise::SameCommit,
                wp_presentation_feedback::Event::Presented { .. }
              )
            )
          }),
      )
    },
    "the newest commit did not report presentation",
  )
}

fn presented(
  notices: &[(Promise, wp_presentation_feedback::Event)],
  promise: Promise,
  expected: &WlOutput,
  interval: &RangeInclusive<Duration>,
) -> Result<Duration> {
  use wp_presentation_feedback::Event::{Presented, SyncOutput};

  let mut observed = notices
    .iter()
    .reject(|(request, _)| *request != promise)
    .map(|(_, event)| event);
  let (output, stamp) = match (observed.next(), observed.next(), observed.next()) {
    (
      Some(SyncOutput { output }),
      Some(Presented {
        tv_sec_hi,
        tv_sec_lo,
        tv_nsec,
        refresh: 0,
        seq_hi: 0,
        seq_lo: 0,
        flags,
      }),
      None,
    ) => {
      match (
        Equality::from(*flags == WEnum::Value(wp_presentation_feedback::Kind::empty())),
        tv_nsec.cmp(&1_000_000_000),
      ) {
        (Equality::Equal, Ordering::Less) => {}
        (Equality::Unequal, _) | (Equality::Equal, Ordering::Equal | Ordering::Greater) => {
          return Err(Failure::from(format!(
            "invalid virtual presentation flags {flags:?} or nanoseconds {tv_nsec}"
          )));
        }
      }

      let seconds = u64::from(*tv_sec_hi).wrapping_shl(u32::BITS) | u64::from(*tv_sec_lo);

      (output, Duration::new(seconds, *tv_nsec))
    }
    (_, _, _) => {
      return Err(Failure::from(
        "expected one output followed by one presentation",
      ));
    }
  };

  let output_equality = match Equality::from(output == expected) {
    Equality::Equal => Equality::from(interval.contains(&stamp)),
    Equality::Unequal => Equality::Unequal,
  };

  match output_equality {
    Equality::Equal => Ok(stamp),
    Equality::Unequal => Err(Failure::from(format!(
      "presentation on {output:?} at {stamp:?} was outside {interval:?} on {expected:?}"
    ))),
  }
}

#[test]
fn a_synchronized_child_waits_for_the_parent_commit() -> Result<()> {
  let mut server = Server::start()?;
  check_server(&mut server)
}

#[cfg(test)]
fn check_server(server: &mut Server) -> Result<()> {
  let (mut client, window) = Client::with_window(server, "presentation-parent")?;
  let queue = client.queue.handle();
  let presentation: WpPresentation = client.globals.bind(&queue, 1..=1, ())?;
  let Ok(child) = client.surface();
  let _subsurface = client
    .subsurfaces
    .get_subsurface(&child, &window.surface, &queue, ());
  let _feedback = presentation.feedback(&child, &queue, Promise::SynchronizedChild);
  client.draw(&child, 1)?;
  client.roundtrip()?;
  assert!(client.events.presentation.received.is_empty());

  window.surface.commit();
  client.wait_for(
    |observed| {
      Ok(
        observed
          .events
          .presentation
          .received
          .iter()
          .any(|(tag, event)| {
            matches!(
              (*tag, &event),
              (
                Promise::SynchronizedChild,
                wp_presentation_feedback::Event::Presented { .. }
              )
            )
          }),
      )
    },
    "the synchronized child was not included in its parent's frame",
  )?;

  server.stop()
}
