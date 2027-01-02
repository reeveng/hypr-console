//! A scan covers the selected process tree, possibly several different
//! holders. A link name proves neither a read nor the contents of a send.

use super::{Aside, Never, Row};
use console_operating_system::processes::exposure::Exposure;
use std::collections::BTreeSet;

pub(super) fn describe(observed: &BTreeSet<Exposure>, rows: &mut Vec<Row>) -> Result<(), Never> {
  let Ok(limit) = Row::placeholder("Live scan only. Brief or brokered access can be missed.");
  rows.push(limit);
  let Ok(()) = explain(observed, rows);

  for &item in observed {
    let Ok(row) = observation(item);
    rows.push(row);
  }

  Ok(())
}

fn explain(observed: &BTreeSet<Exposure>, rows: &mut Vec<Row>) -> Result<(), Never> {
  match observed
    .get(&Exposure::MachineId)
    .or_else(|| observed.get(&Exposure::HardwareId))
  {
    Some(_) => {
      let Ok(row) = Row::placeholder("Stable IDs can link sessions on this device");
      rows.push(row);
      let Ok(peer) = non_loopback_peer(observed);
      match peer {
        Some(_) => {
          let Ok(row) = Row::placeholder("ID file and non-loopback peer seen in this app tree");
          rows.push(row);
          let Ok(tip) = Row::placeholder("Try an offline launch in Settings → Security");
          rows.push(tip);
        }
        None => {}
      }
    }
    None => {}
  }

  match observed
    .get(&Exposure::InputDevice)
    .or_else(|| observed.get(&Exposure::RawHidDevice))
  {
    Some(_) => {
      let Ok(row) = Row::placeholder("Direct input can include keys or game controls");
      rows.push(row);
    }
    None => {}
  }

  match observed.len() {
    0 => {}
    1.. => {
      let Ok(row) = Row::placeholder("Cannot tell what was read, recorded or sent");
      rows.push(row);
    }
  }

  Ok(())
}

fn non_loopback_peer(
  observed: &BTreeSet<Exposure>,
) -> Result<Option<std::net::SocketAddr>, Never> {
  Ok(observed.iter().find_map(|item| match item {
    Exposure::Tcp(peer) | Exposure::Udp(peer) => {
      let ip = peer.ip().to_canonical();
      (!ip.is_loopback() && !ip.is_unspecified()).then_some(*peer)
    }
    Exposure::MachineId
    | Exposure::HardwareId
    | Exposure::BootId
    | Exposure::CpuInfo
    | Exposure::VideoDevice
    | Exposure::AudioCaptureDevice
    | Exposure::InputDevice
    | Exposure::RawHidDevice
    | Exposure::SensorDevice => None,
  }))
}

fn observation(item: Exposure) -> Result<Row, Never> {
  match item {
    Exposure::MachineId => Row::text("Machine ID file", Aside("Open")),
    Exposure::BootId => Row::text("Boot ID file", Aside("Open")),
    Exposure::HardwareId => Row::text("Hardware serial or UUID file", Aside("Open")),
    Exposure::CpuInfo => Row::text("CPU information", Aside("Open")),
    Exposure::InputDevice => Row::text("Direct input device", Aside("Open")),
    Exposure::RawHidDevice => Row::text("Raw HID device", Aside("Open")),
    Exposure::SensorDevice => Row::text("Sensor device (IIO)", Aside("Open")),
    Exposure::VideoDevice => Row::text("Video device", Aside("Open")),
    Exposure::AudioCaptureDevice => Row::text("Audio capture device", Aside("Open")),
    Exposure::Tcp(peer) => Row::text(&peer.to_string(), Aside("TCP")),
    Exposure::Udp(peer) => Row::text(&peer.to_string(), Aside("UDP")),
  }
}

#[cfg(test)]
mod tests {
  use super::super::{Coverage, Snapshot, describe_observations};
  use super::*;

  #[test]
  fn pair_only_stable_identifiers_and_non_loopback_peers() -> Result<(), std::net::AddrParseError>
  {
    let peer = Exposure::Tcp("192.0.2.1:443".parse()?);
    let local = Exposure::Udp("[::ffff:127.0.0.1]:53".parse()?);

    for (source, connection, paired) in [
      (Exposure::MachineId, peer, true),
      (Exposure::HardwareId, peer, true),
      (Exposure::CpuInfo, peer, false),
      (Exposure::BootId, peer, false),
      (Exposure::MachineId, local, false),
    ] {
      let mut rows = Vec::new();
      let snapshot = Snapshot {
        observed: BTreeSet::from([source, connection]),
        coverage: Coverage::Partial,
      };
      let Ok(()) = describe_observations(snapshot, &mut rows);
      assert_eq!(
        rows.iter().any(|row| row.says.contains("non-loopback")),
        paired
      );
      assert!(rows.iter().any(|row| row.says.contains("unavailable")));
      assert!(rows.iter().any(|row| row.says.contains("Cannot tell")));
      assert!(rows.iter().any(|row| row.aside == "Open"));
    }

    Ok(())
  }
}
