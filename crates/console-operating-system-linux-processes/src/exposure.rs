//! An on-demand view of open devices and connected sockets. Procfs network
//! tables describe a namespace, so only report inodes actually held by the
//! chosen process tree. Never resolve names or retain paths and traffic.

use super::{
  Effect, FileSystem, Never, ProcessId, descriptor_target, filesystem, io, socket_inode,
};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const PROCESS_LIMIT: u16 = 128;
const DESCRIPTOR_LIMIT: u16 = 4096;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Exposure {
  MachineId,
  BootId,
  HardwareId,
  CpuInfo,
  InputDevice,
  RawHidDevice,
  SensorDevice,
  VideoDevice,
  AudioCaptureDevice,
  Tcp(SocketAddr),
  Udp(SocketAddr),
}

#[derive(Default)]
pub struct Snapshot {
  pub observed: BTreeSet<Exposure>,
  pub coverage: Coverage,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub enum Coverage {
  #[default]
  BestEffort,
  Partial,
}

#[derive(Default)]
struct Handles {
  sockets: BTreeSet<u64>,
  snapshot: Snapshot,
}

impl ProcessId {
  #[must_use = "this effect does nothing until it is run"]
  pub fn exposure<Dependency: FileSystem>(self) -> impl Effect<Snapshot, io::Error, Dependency> {
    move |files: &mut Dependency| {
      let root = i32::try_from(self.0).map_err(|_| io::ErrorKind::InvalidInput)?;
      let () = (root > 0)
        .then_some(())
        .ok_or(io::ErrorKind::InvalidInput)?;
      let mut handles = Handles::default();
      let Ok(()) = handles.collect(root, files);
      let Ok(()) = handles.network(root, files);
      Ok(handles.snapshot)
    }
  }
}

struct Processes {
  pending: Vec<i32>,
  seen: BTreeSet<i32>,
}

impl Processes {
  fn queue(&mut self, child: i32) -> Result<(), Never> {
    match child {
      1.. => self
        .pending
        .extend(self.seen.insert(child).then_some(child)),
      ..=0 => {}
    }

    Ok(())
  }

  fn include(&mut self, children: Vec<i32>) -> Result<Coverage, Never> {
    for child in children {
      match u16::try_from(self.seen.len()) {
        Ok(..PROCESS_LIMIT) => {}
        Ok(_) => return Ok(Coverage::Partial),
        Err(_too_many) => return Ok(Coverage::Partial),
      }

      let Ok(()) = self.queue(child);
    }

    Ok(Coverage::BestEffort)
  }

  fn descend(&mut self, pid: i32, files: &mut impl FileSystem) -> Result<Coverage, Never> {
    match ProcessId::from(pid).children().run(files) {
      Ok(children) => self.include(children),
      Err(_unreadable_children) => Ok(Coverage::Partial),
    }
  }
}

type Transport = fn(SocketAddr) -> Exposure;

impl Handles {
  fn collect(&mut self, root: i32, files: &mut impl FileSystem) -> Result<(), Never> {
    let mut processes = Processes {
      pending: vec![root],
      seen: BTreeSet::from([root]),
    };
    let mut budget = 0..DESCRIPTOR_LIMIT;

    for _ in 0..PROCESS_LIMIT {
      let pid = match processes.pending.pop() {
        Some(pid) => pid,
        None => break,
      };
      let Ok(()) = self.descriptors(pid, &mut budget, files);
      let Ok(coverage) = processes.descend(pid, files);

      match coverage {
        Coverage::Partial => self.snapshot.coverage = Coverage::Partial,
        Coverage::BestEffort => {}
      }
    }

    Ok(())
  }

  fn descriptors(
    &mut self,
    pid: i32,
    budget: &mut std::ops::Range<u16>,
    files: &mut impl FileSystem,
  ) -> Result<(), Never> {
    let entries = match filesystem::read_directory(format!("/proc/{pid}/fd")).run(files) {
      Ok(entries) => entries,
      Err(_unreadable_directory) => {
        self.snapshot.coverage = Coverage::Partial;
        return Ok(());
      }
    };

    for entry in entries {
      match budget.next() {
        Some(_slot) => {}
        None => {
          self.snapshot.coverage = Coverage::Partial;
          break;
        }
      }

      let target = descriptor_target(entry, files);
      let Ok(()) = self.link(target);
    }

    Ok(())
  }

  fn link(&mut self, target: io::Result<std::path::PathBuf>) -> Result<(), Never> {
    match target {
      Ok(destination) => match destination.to_str() {
        Some(name) => self.observe(name),
        None => Ok(()),
      },
      Err(_unreadable_link) => {
        self.snapshot.coverage = Coverage::Partial;
        Ok(())
      }
    }
  }

  fn observe(&mut self, target: &str) -> Result<(), Never> {
    match socket_inode(target) {
      Ok(Some(inode)) => {
        self.sockets.insert(inode);
      }
      Err(_malformed_socket) => self.snapshot.coverage = Coverage::Partial,
      Ok(None) => {
        let Ok(device) = device(target);
        self.snapshot.observed.extend(device);
      }
    }

    Ok(())
  }

  fn network(&mut self, root: i32, files: &mut impl FileSystem) -> Result<(), Never> {
    match self.sockets.len() {
      0 => return Ok(()),
      1.. => {}
    }

    let tables: [(&str, Transport); 4] = [
      ("tcp", Exposure::Tcp),
      ("tcp6", Exposure::Tcp),
      ("udp", Exposure::Udp),
      ("udp6", Exposure::Udp),
    ];

    for (name, protocol) in tables {
      match filesystem::read_text(format!("/proc/{root}/net/{name}")).run(files) {
        Ok(table) => {
          let Ok(()) = self.connected(&table, protocol);
        }
        Err(_unreadable_table) => self.snapshot.coverage = Coverage::Partial,
      }
    }

    Ok(())
  }

  fn remote<'a>(&self, row: &'a str) -> Result<Option<&'a str>, Never> {
    let mut fields = row.split_ascii_whitespace();
    let remote = fields.nth(2);

    match (fields.next(), fields.nth(5)) {
      (Some("01"), Some(inode)) => match inode.parse::<u64>() {
        Ok(id) => Ok(self.sockets.contains(&id).then_some(remote).flatten()),
        Err(_invalid_inode) => Ok(None),
      },
      _ => Ok(None),
    }
  }

  fn connected(&mut self, table: &str, protocol: Transport) -> Result<(), Never> {
    for row in table.lines().skip(1) {
      let Ok(remote) = self.remote(row);
      let address = match remote {
        Some(address) => address,
        None => continue,
      };

      match peer(address) {
        Ok(socket) => {
          self.snapshot.observed.insert(protocol(socket));
        }
        Err(MalformedPeer) => self.snapshot.coverage = Coverage::Partial,
      }
    }

    Ok(())
  }
}

#[doc = "Classify link names without opening devices or reading identifiers."]
fn device(target: &str) -> Result<Option<Exposure>, Never> {
  let Ok(identity) = identity_source(target);
  match identity {
    Some(source) => return Ok(Some(source)),
    None => {}
  }

  for (prefix, kind) in [
    ("/dev/video", Exposure::VideoDevice),
    ("/dev/input/event", Exposure::InputDevice),
    ("/dev/input/js", Exposure::InputDevice),
    ("/dev/hidraw", Exposure::RawHidDevice),
    ("/dev/iio:device", Exposure::SensorDevice),
  ] {
    match target.strip_prefix(prefix).and_then(|suffix| {
      let Ok(number) = decimal(suffix);
      number
    }) {
      Some(()) => return Ok(Some(kind)),
      None => {}
    }
  }

  let capture = target
    .strip_prefix("/dev/snd/pcmC")
    .and_then(|device| device.strip_suffix('c'))
    .and_then(|device| device.split_once('D'))
    .and_then(|(card, device)| {
      let Ok(first) = decimal(card);
      let Ok(second) = decimal(device);
      first.and(second)
    });
  Ok(capture.map(|()| Exposure::AudioCaptureDevice))
}

fn decimal(value: &str) -> Result<Option<()>, Never> {
  Ok((!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())).then_some(()))
}

fn identity_source(target: &str) -> Result<Option<Exposure>, Never> {
  const SOURCES: &[(&str, Exposure)] = &[
    ("/etc/machine-id", Exposure::MachineId),
    ("/var/lib/dbus/machine-id", Exposure::MachineId),
    ("/proc/sys/kernel/random/boot_id", Exposure::BootId),
    ("/proc/cpuinfo", Exposure::CpuInfo),
  ];
  let known = SOURCES
    .iter()
    .find_map(|&(path, kind)| (target == path).then_some(kind));
  let serial = target
    .strip_prefix("/sys/devices/virtual/dmi/id/")
    .is_some_and(|name| {
      [
        "product_uuid",
        "product_serial",
        "board_serial",
        "chassis_serial",
      ]
      .contains(&name)
    });
  Ok(known.or(serial.then_some(Exposure::HardwareId)))
}

#[derive(Debug, PartialEq, Eq)]
struct MalformedPeer;

#[doc = "Procfs prints each network-order address word as a native integer."]
fn address_word(hex: &str) -> Result<u32, MalformedPeer> {
  let word = u32::from_str_radix(hex, 16).map_err(|_invalid_hex| MalformedPeer)?;
  Ok(u32::from_be(word))
}

fn ipv6(host: &str) -> Result<Ipv6Addr, MalformedPeer> {
  let mut bits = 0u128;

  for word in host.as_bytes().chunks_exact(8) {
    let hex = std::str::from_utf8(word).map_err(|_invalid_hex| MalformedPeer)?;
    let value = address_word(hex)?;
    bits = bits.wrapping_shl(32) | u128::from(value);
  }

  Ok(Ipv6Addr::from_bits(bits))
}

fn peer(address: &str) -> Result<SocketAddr, MalformedPeer> {
  let (host, port) = address.split_once(':').ok_or(MalformedPeer)?;
  let number = u16::from_str_radix(port, 16).map_err(|_invalid_port| MalformedPeer)?;
  let ip = match host.len() {
    8 => address_word(host).map(Ipv4Addr::from_bits).map(IpAddr::V4),
    32 => ipv6(host).map(IpAddr::V6),
    _ => Err(MalformedPeer),
  };

  ip.map(|ip_address| SocketAddr::new(ip_address, number))
}

#[cfg(test)]
mod tests {
  use super::*;

  use std::net::{TcpListener, TcpStream, UdpSocket};

  #[test]
  fn distinguish_identifier_and_device_paths_from_lookalikes() {
    for (path, expected) in [
      ("/etc/machine-id", Exposure::MachineId),
      ("/var/lib/dbus/machine-id", Exposure::MachineId),
      ("/proc/sys/kernel/random/boot_id", Exposure::BootId),
      (
        "/sys/devices/virtual/dmi/id/product_uuid",
        Exposure::HardwareId,
      ),
      ("/proc/cpuinfo", Exposure::CpuInfo),
      ("/dev/input/event12", Exposure::InputDevice),
      ("/dev/input/js0", Exposure::InputDevice),
      ("/dev/hidraw7", Exposure::RawHidDevice),
      ("/dev/iio:device2", Exposure::SensorDevice),
    ] {
      assert_eq!(device(path), Ok(Some(expected)));
    }

    for path in [
      "/home/me/etc/machine-id",
      "/etc/machine-id.backup",
      "/proc/cpuinfo (deleted)",
      "/sys/devices/virtual/dmi/id/product_name",
      "/dev/input/event",
      "/dev/input/event-1",
      "/dev/hidraw+1",
      "/dev/iio:device2/other",
      "/dev/snd/pcmC0D1p",
      "/dev/snd/pcmCabc",
    ] {
      assert_eq!(device(path), Ok(None));
    }
  }

  #[test]
  fn children_are_unique_and_the_root_counts_toward_the_process_budget() {
    let mut processes = Processes {
      pending: Vec::new(),
      seen: BTreeSet::from([1]),
    };
    assert_eq!(
      processes.include(vec![1, 2, 0, -1, 2]),
      Ok(Coverage::BestEffort)
    );
    assert_eq!(processes.pending, [2]);
    let rest = (3..=i32::from(PROCESS_LIMIT)).collect();
    assert_eq!(processes.include(rest), Ok(Coverage::BestEffort));
    assert_eq!(processes.include(vec![999]), Ok(Coverage::Partial));
    assert!(!processes.seen.contains(&999));
  }

  #[test]
  fn malformed_peers_only_affect_coverage_for_owned_connections() {
    let mut handles = Handles::default();
    let Ok(()) = handles.observe("socket:[42]");
    let foreign = "headers\n0: local invalid 01 q t r uid timer 99";
    let owned = "headers\n0: local invalid 01 q t r uid timer 42";
    let Ok(()) = handles.connected(foreign, Exposure::Udp);
    assert_eq!(handles.snapshot.coverage, Coverage::BestEffort);
    let Ok(()) = handles.connected(owned, Exposure::Udp);
    assert_eq!(handles.snapshot.coverage, Coverage::Partial);
    assert!(handles.snapshot.observed.is_empty());
  }

  fn tcp_pair() -> io::Result<(SocketAddr, TcpStream, TcpStream)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let tcp = listener.local_addr()?;
    let client = TcpStream::connect(tcp)?;
    let (accepted, _) = listener.accept()?;
    Ok((tcp, client, accepted))
  }

  fn udp_pair() -> io::Result<(SocketAddr, UdpSocket, UdpSocket)> {
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    let other = UdpSocket::bind("127.0.0.1:0")?;
    let udp = other.local_addr()?;
    socket.connect(udp)?;
    Ok((udp, socket, other))
  }

  #[test]
  #[ignore = "requires procfs and loopback sockets"]
  fn observe_local_connections_without_recording_traffic() -> io::Result<()> {
    use console_operating_system_atomic_writes::LocalFiles;
    let (tcp, _client, _accepted) = tcp_pair()?;
    let (udp, _socket, _other) = udp_pair()?;
    let Ok(pid) = crate::current_number();
    let snapshot = LocalFiles::run(ProcessId::from(pid.get()).exposure())?;
    assert!(snapshot.observed.contains(&Exposure::Tcp(tcp)));
    assert!(snapshot.observed.contains(&Exposure::Udp(udp)));
    Ok(())
  }

  #[test]
  fn ignore_listeners_unowned_sockets_and_playback() -> io::Result<()> {
    let mut handles = Handles::default();

    for target in [
      "socket:[42]",
      "/dev/video0",
      "/dev/snd/pcmC0D0p",
      "/dev/video-old",
    ] {
      let Ok(()) = handles.observe(target);
    }

    let table = "headers\n0: local 00000000:01BB 01 q t r uid timer 42\n1: local 00000000:00FF 0A q t r uid timer 42\n2: local 00000000:00AA 01 q t r uid timer 99";
    let Ok(()) = handles.connected(table, Exposure::Tcp);
    let Ok(()) = handles.connected(table, Exposure::Tcp);
    let peer = "0.0.0.0:443".parse().map_err(io::Error::other)?;
    assert_eq!(
      handles.snapshot.observed,
      BTreeSet::from([Exposure::VideoDevice, Exposure::Tcp(peer)])
    );
    let Ok(()) = handles.observe("/dev/snd/pcmC0D0c");
    assert!(
      handles
        .snapshot
        .observed
        .contains(&Exposure::AudioCaptureDevice)
    );
    Ok(())
  }

  #[test]
  fn read_native_words_and_reject_malformed_addresses() {
    let localhost = u32::from(Ipv4Addr::LOCALHOST).to_be();
    let ipv4 = format!("{localhost:08X}:01BB");
    assert_eq!(
      peer(&ipv4),
      Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 443))
    );
    let one = 1u32.to_be();
    let address = format!("000000000000000000000000{one:08X}:0035");
    assert_eq!(
      peer(&address),
      Ok(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 53))
    );
    assert_eq!(peer("bad:1234"), Err(MalformedPeer));
    assert_eq!(peer("00000000:ZZZZ"), Err(MalformedPeer));
  }
}
