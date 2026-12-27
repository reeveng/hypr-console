//! The compositor observations shared by the bar and overview.

use console_core_time::ElapsedTime;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::DurationArithmetic;
use console_core_time::Duration;
use std::path::Path;
use std::time::Instant;

use console_core_number_conversion::fixed_index;
use console_core_time::{MonotonicClock, monotonic_time};
use console_waiting::clock::SystemMonotonicClock;
use serde::{Deserialize, Serialize};

use crate::{
  ActiveWorkspace, Clients, Effect, Monitor, Monitors, Query, Question, Window, Workspace,
  Workspaces, answer, batch, socket,
};

pub use crate::batch::Error;

const QUESTIONS: [Query; 4] = [
  ActiveWorkspace::ASKED,
  Workspaces::ASKED,
  Clients::ASKED,
  Monitors::ASKED,
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "the input rule checks serde before cfg_attr expands"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "the versioned event client limits the complete snapshot frame before deserializing these lists"
)]
pub struct Snapshot {
  pub front: Option<Workspace>,
  pub workspaces: Vec<Workspace>,
  pub clients: Vec<Window>,
  pub monitors: Vec<Monitor>,
}

#[derive(Debug, Default)]
pub struct Timing {
  pub socket: Duration,
  pub decode: Duration,
  pub requests: u32,
  pub bytes: u64,
}

#[derive(Debug, Clone, Copy)]
pub enum QueryPlan {
  Batch,
  Separate,
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture_with<CompositorConnection: socket::Connection>(
  plan: QueryPlan,
) -> impl Effect<Snapshot, Error, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(native) = connection.native_control();

    match native {
      Some(at) => {
        return capture_at(&at, plan)
          .run(connection)
          .map(|(snapshot, _)| snapshot);
      }
      None => {}
    }

    let at = socket::socket(socket::Socket::Requests)
      .run(connection)
      .map_err(|fault| Error::Socket(socket::SocketError::Unplaced(fault)))?;

    capture_at(&at, plan)
      .run(connection)
      .map(|(snapshot, _timing)| snapshot)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture_at<CompositorConnection: socket::Connection>(
  at: &Path,
  plan: QueryPlan,
) -> impl Effect<(Snapshot, Timing), Error, CompositorConnection> {
  capture_at_with_clock(at, plan, &SystemMonotonicClock)
}

#[doc = "Capture a snapshot and measure each exchange and decode using the supplied clock."]
#[must_use = "this effect does nothing until it is run"]
pub fn capture_at_with_clock<CompositorConnection: socket::Connection>(
  at: &Path,
  plan: QueryPlan,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> impl Effect<(Snapshot, Timing), Error, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(native) = connection.native_control();

    match native {
      Some(endpoint) => native_capture(clock, &endpoint),
      None => hyprland_capture(at, plan, clock, connection),
    }
  }
}

fn native_capture(
  clock: &impl MonotonicClock<Instant = Instant>,
  endpoint: &Path,
) -> Result<(Snapshot, Timing), Error> {
  let error = |why| Error::Question(crate::HyprctlError::Console(Query::Clients, why));
  let mut clock_2 = clock;
  let Ok(start) = console_core_time::Effect::run(monotonic_time(), &mut clock_2);
  let (shell, text) = crate::native::snapshot(endpoint).map_err(error)?;
  let snapshot = shell.overview().map_err(error)?;
  let Ok(bytes) = fixed_index(text.len());
  let Ok(end) = console_core_time::Effect::run(monotonic_time(), &mut clock_2);

  Ok((
    snapshot,
    Timing {
      requests: 1,
      bytes,
      socket: end.time_since_or_zero(start),
      ..Timing::default()
    },
  ))
}

fn hyprland_capture<CompositorConnection: socket::Connection>(
  at: &Path,
  plan: QueryPlan,
  clock: &impl MonotonicClock<Instant = Instant>,
  connection: &mut CompositorConnection,
) -> Result<(Snapshot, Timing), Error> {
  let mut timing = Timing::default();
  let snapshot = match plan {
    QueryPlan::Batch => timed_reply(
      clock,
      &mut timing,
      |service: &mut CompositorConnection| batch::read_at(at, &QUESTIONS, service),
      decode_batch,
      connection,
    )?,
    QueryPlan::Separate => {
      let separated = separate_snapshot(at, clock, &mut timing, connection)?;

      separated
    }
  };

  Ok((snapshot, timing))
}

fn separate_snapshot<CompositorConnection: socket::Connection>(
  at: &Path,
  clock: &impl MonotonicClock<Instant = Instant>,
  timing: &mut Timing,
  connection: &mut CompositorConnection,
) -> Result<Snapshot, Error> {
  let front = separate(at, ActiveWorkspace, clock, timing, connection)?;
  let workspaces = separate(at, Workspaces, clock, timing, connection)?;
  let clients = separate(at, Clients, clock, timing, connection)?;
  let monitors = separate(at, Monitors, clock, timing, connection)?;

  Ok(Snapshot {
    front,
    workspaces,
    clients,
    monitors,
  })
}

fn separate<Q: Question, C: socket::Connection>(
  at: &Path,
  question: Q,
  clock: &impl MonotonicClock<Instant = Instant>,
  timing: &mut Timing,
  connection: &mut C,
) -> Result<Q::Reply, Error> {
  let Ok(line) = Q::ASKED.line();

  timed_reply(
    clock,
    timing,
    |service: &mut C| {
      socket::send_at(at, &line)
        .run(service)
        .map_err(Error::Socket)
    },
    |bytes| {
      let Ok(text) = answer::text(bytes);
      crate::read(question, &text).map_err(Error::Question)
    },
    connection,
  )
}

fn timed_reply<T, C: socket::Connection>(
  mut clock: &impl MonotonicClock<Instant = Instant>,
  timing: &mut Timing,
  request: impl Effect<Vec<u8>, Error, C>,
  decode: impl FnOnce(&[u8]) -> Result<T, Error>,
  connection: &mut C,
) -> Result<T, Error> {
  let Ok(began) = console_core_time::Effect::run(monotonic_time(), &mut clock);
  let bytes = request.run(connection)?;
  let Ok(received) = console_core_time::Effect::run(monotonic_time(), &mut clock);
  let Ok(reply_bytes) = fixed_index(bytes.len());

  let Ok(decoding) = console_core_time::Effect::run(monotonic_time(), &mut clock);
  let reply = decode(&bytes)?;
  let Ok(decoded) = console_core_time::Effect::run(monotonic_time(), &mut clock);

  timing.socket = timing
    .socket
    .within_limits_add(received.time_since_or_zero(began));
  timing.decode = timing
    .decode
    .within_limits_add(decoded.time_since_or_zero(decoding));
  timing.requests = timing.requests.within_limits_add(1);
  timing.bytes = timing.bytes.within_limits_add(reply_bytes);

  Ok(reply)
}

pub fn decode_batch(bytes: &[u8]) -> Result<Snapshot, Error> {
  batch::decode(bytes, |replies| {
    let front = batch::next(replies, ActiveWorkspace)?;
    let workspaces = batch::next(replies, Workspaces)?;
    let clients = batch::next(replies, Clients)?;
    let monitors = batch::next(replies, Monitors)?;

    Ok(Snapshot {
      front,
      workspaces,
      clients,
      monitors,
    })
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn batch_reads_one_reply_per_question_in_order() -> Result<(), Error> {
    let bytes = br#"{"id":3,"name":"three","windows":0}

    [{"id":3,"name":"three","windows":0}]

    []

    [{"name":"eDP-1"}]"#;

    let snapshot = decode_batch(bytes)?;
    assert_eq!(snapshot.front.as_ref().map(|front| front.id), Some(3));
    assert_eq!(snapshot.workspaces.len(), 1);
    assert!(snapshot.clients.is_empty());
    assert_eq!(
      snapshot
        .monitors
        .first()
        .map(|monitor| monitor.named.as_str()),
      Some("eDP-1")
    );
    let empty = br#"{"id":0,"name":""} [] []"#;
    assert!(matches!(
      decode_batch(empty),
      Err(Error::MissingReply(crate::Query::Monitors))
    ));
    assert!(matches!(
      decode_batch(br#"{"id":0,"name":""} [] [] [] []"#),
      Err(Error::ExtraReply)
    ));

    Ok(())
  }

  #[test]
  fn a_non_utf8_window_title_survives_the_batch() -> Result<(), Error> {
    let bytes =
      b"{\"id\":2,\"name\":\"two\"} [] [{\"address\":\"0x23\",\"title\":\"caf\xe9\"}] []";
    let snapshot = decode_batch(bytes)?;
    assert_eq!(
      snapshot.clients.first().map(|client| client.title.as_str()),
      Some("café")
    );

    Ok(())
  }
}
