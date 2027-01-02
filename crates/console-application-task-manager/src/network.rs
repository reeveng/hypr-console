//! The active page owns a reader. Only the panel row worker touches it.
//! Expanding a record follows its identity across refreshes, never its position.

use super::{
  Aside, Effect, Handler, Never, Page, Picture, ReadError, Row, Rows, Selection,
  SelectionRequest, SendError, placeholder,
};
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_time::Duration;
use console_operating_system::processes::network_activity::LocalActivity;
use console_program_contract::services::network_activity::{
  self, ByteCount, Coverage, Failure, Interface, Kind, Link, Measurement, NetworkActivity,
  PAGE_SIZE, Record, Sample, Scope, Socket, SocketUse,
};
use std::net::IpAddr;
use std::num::NonZeroU32;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Detail {
  Link(Interface, u64),
  Socket(u64),
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct View {
  visit: u64,
  offset: u32,
  detail: Option<Detail>,
}

pub(super) enum Request {
  Gap,
  Change { from: View, to: View },
}

impl Request {
  pub(super) fn apply(self, current: Option<View>) -> Result<Option<View>, Never> {
    let showing = match current {
      None => return Ok(None),
      Some(view) => view,
    };

    Ok(match self {
      Self::Gap => showing.visit.checked_add(1).map(|visit| View {
        visit,
        ..View::default()
      }),
      Self::Change { from, to } => {
        let Ok(source) = Identity::SCHEMA.equivalent(&showing, &from);

        match source {
          Equivalence::Equal => Some(to),
          Equivalence::Different => current,
        }
      }
    })
  }
}

fn update(selected: &Selection, change: Request) -> Result<(), Never> {
  let sent = selected.send(SelectionRequest::Network(change));

  match sent {
    Ok(_no_effects) => {}
    Err(
      SendError::Closed
      | SendError::Stopped(_)
      | SendError::TimedOut
      | SendError::MachineDefect(_),
    ) => {
      let Ok(()) = super::LocalNotifications::run(super::notify(
        super::Application(super::TITLE),
        "Couldn’t update the network view",
        None,
      ));
    }
  }

  Ok(())
}

pub(super) fn page(selected: &Selection) -> Result<Page, Never> {
  viewer(selected, LocalActivity::for_current_user)
}

fn viewer<P: NetworkActivity + Send + 'static>(
  selected: &Selection,
  open: impl Fn() -> Result<P, Failure> + Send + Sync + 'static,
) -> Result<Page, Never> {
  let selected = selected.clone();
  let reader = Mutex::new(None);
  let entering = selected.clone();
  let Ok(rows) = Rows::computed(move || {
    let result = read(&reader, &open, &selected);
    let Ok(rows) = match result {
      Ok((view, sample)) => describe(sample, view, &selected),
      Err(Failure::Denied) => placeholder("Network observation denied"),
      Err(Failure::TimedOut) => placeholder("Network sample timed out"),
      Err(Failure::Unavailable) => placeholder("Network activity unavailable"),
    };
    rows
  });
  let Ok(page) = Page::new("Network", rows);
  let Ok(live) = page.refresh_every(NonZeroU32::MIN);
  let Ok(visiting) = live.on_subscription_gap(move || update(&entering, Request::Gap));
  visiting.meanwhile(|| {
    let Ok(loading) = placeholder("Reading network activity…");
    loading
  })
}

fn current(selected: &Selection) -> Result<View, Failure> {
  match selected.project(|state| Ok(state.network)) {
    Ok(Some(view)) => Ok(view),
    Ok(None) | Err(ReadError::Closed) => Err(Failure::Unavailable),
    Err(ReadError::TimedOut) => Err(Failure::TimedOut),
  }
}

fn read<P: NetworkActivity>(
  reader: &Mutex<Option<(u64, P)>>,
  open: &impl Fn() -> Result<P, Failure>,
  selected: &Selection,
) -> Result<(View, Sample), Failure> {
  let view = current(selected)?;
  let sample = sample_page(reader, open, view)?;
  let latest = current(selected)?;
  let Ok(valid) = Identity::SCHEMA.equivalent(&view, &latest);

  match valid {
    Equivalence::Equal => Ok((view, sample)),
    Equivalence::Different => Err(Failure::Unavailable),
  }
}

fn sample_page<P: NetworkActivity>(
  reader: &Mutex<Option<(u64, P)>>,
  open: &impl Fn() -> Result<P, Failure>,
  view: View,
) -> Result<Sample, Failure> {
  let mut guard = reader.try_lock().map_err(|_| Failure::Unavailable)?;
  let previous = guard.take();
  let mut provider = match previous {
    None => open()?,
    Some((visit, active)) => {
      let Ok(same) = Identity::SCHEMA.equivalent(&visit, &view.visit);

      match same {
        Equivalence::Equal => active,
        Equivalence::Different => {
          drop(active);
          open()?
        }
      }
    }
  };
  let sample = network_activity::page(view.offset).run(&mut provider)?;
  *guard = Some((view.visit, provider));
  Ok(sample)
}

fn navigate(selected: &Selection, from: View, offset: u32) -> Result<Handler, Never> {
  let selection = selected.clone();
  let to = View {
    offset,
    detail: None,
    ..from
  };

  Handler::and_stay(move |showing| {
    let Ok(()) = update(&selection, Request::Change { from, to });
    showing.replace(0);
  })
}

fn record_rows(
  record: &Record,
  view: View,
  selected: &Selection,
  rows: &mut Vec<Row>,
) -> Result<(), Never> {
  let Ok((key, title, summary)) = match record {
    Record::Link(link) => link_summary(link),
    Record::Socket(socket) => socket_summary(socket),
  };
  let Ok(expansion) = Identity::SCHEMA.equivalent(&view.detail, &Some(key));
  let detail = match expansion {
    Equivalence::Equal => None,
    Equivalence::Different => Some(key),
  };
  let selection = selected.clone();
  let Ok(toggle) = Handler::and_stay(move |showing| {
    let to = View { detail, ..view };
    let Ok(()) = update(&selection, Request::Change { from: view, to });
    showing.refresh();
  });
  let Ok(row) = Row::stacked_action(Picture::None, &title, Aside(&summary), toggle);
  rows.push(row);

  match expansion {
    Equivalence::Different => Ok(()),
    Equivalence::Equal => match record {
      Record::Link(link) => link_details(link, rows),
      Record::Socket(socket) => socket_details(socket, rows),
    },
  }
}

fn heading(sample: &Sample) -> Result<Vec<Row>, Never> {
  let (title, scope) = match sample.scope {
    Scope::UserInCurrentNamespace => (
      "Your sockets · shared links",
      "Current network namespace only",
    ),
    Scope::ServiceLink => ("Service link", "Ethernet frames only"),
  };
  let Ok(heading) = Row::stacked(Picture::None, title, Aside(scope));
  let Ok(limits) = Row::text("Short transfers may be missed", Aside("Live"));
  let mut rows = vec![heading, limits];
  for (label, coverage) in [
    ("Interface counters", sample.interfaces),
    ("Socket diagnostics", sample.sockets),
    ("Process visibility", sample.owners),
    ("Firewall decisions", sample.firewall),
  ] {
    let status = match coverage {
      Coverage::Observed => continue,
      Coverage::Partial => "Partial",
      Coverage::Unavailable => "Unavailable",
    };
    let Ok(row) = Row::text(label, Aside(status));
    rows.push(row);
  }
  Ok(rows)
}

fn describe(sample: Sample, view: View, selected: &Selection) -> Result<Vec<Row>, Never> {
  let Ok(mut rows) = heading(&sample);

  match view.offset.checked_sub(PAGE_SIZE) {
    Some(offset) => {
      let Ok(previous) = navigate(selected, view, offset);
      let Ok(row) = Row::new("Previous page", Aside(""), previous);
      rows.push(row);
    }
    None => {}
  }

  match &*sample.records {
    [] => {
      let Ok(empty) = Row::placeholder("No visible records on this page");
      rows.push(empty);
    }
    records => {
      for record in records {
        let Ok(()) = record_rows(record, view, selected, &mut rows);
      }
    }
  }

  match sample.next {
    Some(next) => {
      let Ok(more) = navigate(selected, view, next);
      let Ok(row) = Row::new("Next page", Aside("Live sample"), more);
      rows.push(row);
    }
    None => {}
  }
  Ok(rows)
}

fn amount(bytes: ByteCount) -> Result<String, Never> {
  let mut value = bytes.0;
  for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
    match value.checked_div(1024) {
      Some(0) | None => return Ok(format!("{value} {unit}")),
      Some(scaled) => value = scaled,
    }
  }
  Ok(format!("{value} EiB"))
}

fn rate(bytes: ByteCount, elapsed: Duration) -> Result<String, Never> {
  let per_second = u128::from(bytes.0)
    .checked_mul(Duration::from_secs(1).as_nanos())
    .and_then(|scaled| scaled.checked_div(elapsed.as_nanos()));

  Ok(match per_second.map(u64::try_from) {
    Some(Ok(value)) => {
      let Ok(text) = amount(ByteCount(value));
      format!("{text}/s")
    }
    Some(Err(_)) | None => String::from("Unavailable"),
  })
}

fn link_summary(link: &Link) -> Result<(Detail, String, String), Never> {
  let kind = match link.kind {
    Kind::Loopback => "Loopback",
    Kind::Physical => "Physical",
    Kind::Tunnel => "Tunnel",
    Kind::Virtual => "Virtual",
    Kind::Unknown => "Interface",
  };
  let title = format!("{} · {kind}", link.name);
  let bytes = link.counters.bytes;
  let Ok(received) = amount(bytes.received);
  let Ok(sent) = amount(bytes.sent);
  let summary = match link.measurement {
    Measurement::Interface { .. } => format!("↓ {received} received   ↑ {sent} sent"),
    Measurement::Ethernet { .. } => format!("{received} delivered   {sent} submitted"),
  };
  Ok((
    Detail::Link(link.interface, link.counters.generation),
    title,
    summary,
  ))
}

fn detail(rows: &mut Vec<Row>, label: &str, value: Aside<'_>) -> Result<(), Never> {
  let Ok(row) = Row::text(label, value);
  rows.push(row);
  Ok(())
}

fn link_details(link: &Link, rows: &mut Vec<Row>) -> Result<(), Never> {
  match link.measurement {
    Measurement::Interface {
      receive_drops,
      send_drops,
    } => {
      let bytes = link.counters.bytes;
      let Ok(()) = detail(rows, "Received", Aside(&format!("{} B", bytes.received.0)));
      let Ok(()) = detail(rows, "Sent", Aside(&format!("{} B", bytes.sent.0)));
      let Ok(()) = match link.change {
        None => detail(rows, "Rate", Aside("Unavailable")),
        Some(change) => {
          let elapsed = change.elapsed.as_secs_f64();
          let Ok(down) = rate(change.bytes.received, change.elapsed);
          let Ok(up) = rate(change.bytes.sent, change.elapsed);
          detail(
            rows,
            &format!("Rate · {elapsed:.2} s"),
            Aside(&format!("↓ {down}  ↑ {up}")),
          )
        }
      };
      detail(
        rows,
        "Dropped packets",
        Aside(&format!("↓ {receive_drops}  ↑ {send_drops}")),
      )
    }
    Measurement::Ethernet { completed } => {
      let Ok(text) = amount(completed);
      detail(rows, "Adapter completed", Aside(&text))
    }
  }
}

fn binding(ip: IpAddr) -> Result<&'static str, Never> {
  Ok(match (ip.is_loopback(), ip.is_unspecified()) {
    (true, _) => "Loopback",
    (false, true) => "Wildcard",
    (false, false) => "Specific address",
  })
}

fn socket_summary(socket: &Socket) -> Result<(Detail, String, String), Never> {
  let local = socket.local;
  let Ok(scope) = binding(local.ip());
  let (transport, address) = match socket.usage {
    SocketUse::TcpListener => ("TCP listener", format!("{local} · {scope}")),
    SocketUse::UdpBind => ("UDP bind", format!("{local} · {scope}")),
    SocketUse::TcpPeer(peer) => ("TCP", peer.to_string()),
    SocketUse::UdpPeer(peer) => ("UDP", peer.to_string()),
  };
  let owner = match &*socket.holders {
    [] => String::from("Unknown owner"),
    [one] => format!("{} ({})", one.name, one.pid),
    shared => format!("Shared · {} holders", shared.len()),
  };
  Ok((
    Detail::Socket(socket.id),
    format!("{owner} · {transport}"),
    address,
  ))
}

fn socket_details(socket: &Socket, rows: &mut Vec<Row>) -> Result<(), Never> {
  for holder in socket.holders.iter() {
    let Ok(()) = detail(
      rows,
      holder.name.as_ref(),
      Aside(&format!("PID {}", holder.pid)),
    );
  }
  match socket.usage {
    SocketUse::TcpListener | SocketUse::UdpBind => {
      detail(rows, "External reachability", Aside("Unknown"))
    }
    SocketUse::TcpPeer(_) | SocketUse::UdpPeer(_) => {
      let Ok(()) = detail(rows, "Local", Aside(&socket.local.to_string()));
      let Ok(()) = detail(rows, "Initiator", Aside("Unknown"));
      match socket.tcp {
        Some(bytes) => {
          let Ok(()) = detail(
            rows,
            "TCP data received",
            Aside(&format!("{} B", bytes.received.0)),
          );
          detail(rows, "TCP data sent", Aside(&format!("{} B", bytes.sent.0)))
        }
        None => detail(rows, "Socket bytes", Aside("Unavailable")),
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_panel_user_interface::page::Nowhere;
  use console_program_contract::services::network_activity::{
    DisplayName, Holder, Holders, Records,
  };

  struct Fixture;

  struct Interrupted<'a>(&'a Selection);

  impl NetworkActivity for Interrupted<'_> {
    fn read(&mut self, offset: u32) -> Result<Sample, Failure> {
      let sample = Fixture.read(offset)?;
      let Ok(()) = update(self.0, Request::Gap);
      Ok(sample)
    }
  }

  impl NetworkActivity for Fixture {
    fn read(&mut self, offset: u32) -> Result<Sample, Failure> {
      match offset {
        0 => {}
        1.. => return Err(Failure::Denied),
      }

      let mut holders = Holders::default();

      for (pid, name, started) in [(3, "worker", 1), (8, "service", 2)] {
        let holder = Holder {
          pid,
          name: DisplayName::from(name),
          started,
        };
        holders.push(holder).map_err(|_| Failure::Unavailable)?;
      }

      let mut records = Records::default();
      let socket = Socket {
        id: 8,
        local: std::net::SocketAddr::from(([0, 0, 0, 0], 8080)),
        usage: SocketUse::TcpListener,
        holders,
        tcp: None,
      };
      records
        .push(Record::Socket(socket))
        .map_err(|_| Failure::Unavailable)?;

      Ok(Sample {
        scope: Scope::UserInCurrentNamespace,
        generation: 1,
        sampled_at: Duration::ZERO,
        interfaces: Coverage::Unavailable,
        sockets: Coverage::Observed,
        owners: Coverage::Partial,
        firewall: Coverage::Unavailable,
        records,
        next: Some(PAGE_SIZE),
      })
    }
  }

  #[test]
  fn network_is_a_top_level_tab_even_without_a_window() {
    let Ok(card) = crate::card(&[]);
    let pages = (card.build)();
    let Ok(()) = (card.done)();
    assert_eq!(
      pages.get(1).map(|page| page.title.as_str()),
      Some("Network")
    );
  }

  #[test]
  fn inspect_a_shared_listener_then_discard_it_on_denial()
  -> Result<(), Box<dyn std::error::Error>> {
    let console_core_concurrency_actors::Booted { actor, scope, .. } =
      console_operating_system_workers::HostWorkers::run(
        console_core_concurrency_actors::boot::<crate::Queued<crate::WindowSelection>, _>(()),
      )?;
    let result = inspect(&actor);
    let Ok(()) = console_operating_system_workers::HostWorkers::run(scope.close());
    result?;
    Ok(())
  }

  fn inspect(actor: &Selection) -> Result<(), &'static str> {
    let Ok(page) = viewer(actor, || Ok(Fixture));
    let Ok(rows) = page.rows.read();
    let listener = rows
      .iter()
      .find(|row| row.says.contains("TCP listener"))
      .ok_or("missing socket")?;
    assert!(listener.says.contains("Shared"));
    assert!(listener.aside.contains("Wildcard"));
    let Some(Handler::Call(open)) = &listener.does else {
      return Err("missing expansion");
    };
    open(&Nowhere);
    let Ok(expanded) = page.rows.read();
    for label in [
      "worker",
      "service",
      "External reachability",
      "Firewall decisions",
    ] {
      assert!(expanded.iter().any(|row| row.says == label));
    }
    let more = expanded
      .iter()
      .find(|row| row.says == "Next page")
      .ok_or("missing next page")?;
    let Some(Handler::Call(next)) = &more.does else {
      return Err("missing action");
    };
    next(&Nowhere);
    let Ok(denied) = page.rows.read();
    assert_eq!(denied.len(), 1);
    assert_eq!(
      denied.first().map(|row| row.says.as_str()),
      Some("Network observation denied")
    );
    let Ok(()) = update(actor, Request::Gap);
    next(&Nowhere);
    let Ok(reopened) = page.rows.read();
    assert!(reopened.iter().any(|row| row.says.contains("TCP listener")));
    let reader = Mutex::new(None);
    let late = read(&reader, &|| Ok(Interrupted(actor)), actor);
    assert_eq!(late, Err(Failure::Unavailable));
    let fresh = read(&reader, &|| Err(Failure::Denied), actor);
    assert_eq!(fresh, Err(Failure::Denied));
    let retired = reader.into_inner().map_err(|_| "reader poisoned")?;
    assert!(matches!(retired, None));
    Ok(())
  }

  #[test]
  fn rates_require_elapsed_time_and_a_representable_byte_count() {
    let Ok(ordinary) = rate(ByteCount(512), Duration::from_millis(500));
    let Ok(stalled) = rate(ByteCount(1), Duration::ZERO);
    let Ok(overflow) = rate(ByteCount(u64::MAX), Duration::from_nanos(1));
    assert_eq!(ordinary, "1 KiB/s");
    assert_eq!(stalled, "Unavailable");
    assert_eq!(overflow, "Unavailable");
  }

  #[test]
  fn a_subscription_gap_rejects_a_late_page_change() {
    let from = View::default();
    let to = View {
      offset: PAGE_SIZE,
      ..from
    };
    let Ok(next) = Request::Change { from, to }.apply(Some(from));
    assert_eq!(next, Some(to));
    let Ok(reset) = Request::Gap.apply(next);
    assert_eq!(reset, Some(View { visit: 1, ..from }));
    assert_eq!(Request::Change { from, to }.apply(reset), Ok(reset));
    let last = View {
      visit: u64::MAX,
      ..to
    };
    assert_eq!(Request::Gap.apply(Some(last)), Ok(None));
    assert_eq!(Request::Change { from, to }.apply(None), Ok(None));
  }

  #[test]
  fn unknown_owner_and_missing_counts_are_explicit() {
    let socket = Socket {
      id: 100,
      local: ([127, 0, 0, 1], 3333).into(),
      usage: SocketUse::UdpPeer(([127, 0, 0, 1], 2222).into()),
      holders: Holders::default(),
      tcp: None,
    };
    let Ok((_, summary, peer)) = socket_summary(&socket);
    assert_eq!(peer, "127.0.0.1:2222");
    assert!(summary.contains("Unknown owner"));
    let mut rows = Vec::new();
    let Ok(()) = socket_details(&socket, &mut rows);
    assert!(
      rows
        .iter()
        .any(|row| row.says == "Socket bytes" && row.aside == "Unavailable")
    );
    assert!(
      rows
        .iter()
        .any(|row| row.says == "Initiator" && row.aside == "Unknown")
    );
  }
}
