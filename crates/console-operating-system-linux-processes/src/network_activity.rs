//! On-demand observations for the calling account. Never retain peers,
//! process names or descriptors between reads. Link totals are shared by
//! the network namespace and cannot be attributed to individual processes.

mod netlink;
mod owners;

use console_core_never::Never;
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_time::{Duration, ElapsedTime};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_operating_system_waiting::clock::{Instant, SystemMonotonicClock};
use console_program_contract::services::network_activity::{
  ByteCount, Bytes, Counters, Coverage, DisplayName, Failure, Full, Holder, Holders, Interface,
  Kind, Link, Measurement, NetworkActivity, PAGE_SIZE, Record, Records, Sample, Scope, Socket,
  SocketUse,
};
use netlink::{attribute, counter, field, word};
use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const IPV4: u8 = 2;
const IPV6: u8 = 10;

#[derive(Clone, Copy)]
enum Transport {
  Tcp,
  Udp,
}

const LIMIT: Duration = Duration::from_secs(1);

fn time_left(deadline: Instant) -> io::Result<Duration> {
  let Ok(now) = SystemMonotonicClock::observe();
  match deadline.checked_duration_since(now) {
    None | Some(Duration::ZERO) => Err(io::Error::from(io::ErrorKind::TimedOut)),
    Some(remaining) => Ok(remaining),
  }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Account {
  uid: u32,
  namespace: u64,
}

impl Account {
  fn at(root: &Path) -> io::Result<Self> {
    let directory = LocalFiles::run(filesystem::metadata(root))?;
    let network = LocalFiles::run(filesystem::metadata(root.join("ns/net")))?;

    Ok(Self {
      uid: directory.uid(),
      namespace: network.ino(),
    })
  }

  fn current() -> Result<Self, Failure> {
    let account = Self::at(Path::new("/proc/thread-self")).map_err(|_| Failure::Denied)?;
    let effective = rustix::process::geteuid();

    let Ok(credentials) = Identity::SCHEMA.equivalent(
      &(account.uid, rustix::process::getuid()),
      &(effective.as_raw(), effective),
    );

    match credentials {
      Equivalence::Equal => Ok(account),
      Equivalence::Different => Err(Failure::Denied),
    }
  }
}

#[doc = "One grant for this account in this namespace. No caller-supplied UID,"]
#[doc = "elevated mode, socket operations or firewall access."]
pub struct LocalActivity {
  account: Account,
  opened: Instant,
  previous: BTreeMap<u32, Counters>,
}

impl LocalActivity {
  pub fn for_current_user() -> Result<Self, Failure> {
    let account = Account::current()?;
    let Ok(opened) = SystemMonotonicClock::observe();

    Ok(Self {
      account,
      opened,
      previous: BTreeMap::new(),
    })
  }

  fn check(&self, deadline: Instant) -> Result<(), Failure> {
    time_left(deadline).map_err(|_| Failure::TimedOut)?;
    let current = Account::current()?;

    let Ok(grant) = Identity::SCHEMA.equivalent(&current, &self.account);

    match grant {
      Equivalence::Equal => {}
      Equivalence::Different => return Err(Failure::Denied),
    }

    time_left(deadline)
      .map(|_| ())
      .map_err(|_| Failure::TimedOut)
  }

  fn sockets(&self, listing: &mut Listing, deadline: Instant) -> Result<Coverage, Failure> {
    let mut failures = 0u8;

    for (family, protocol) in [
      (IPV4, Transport::Tcp),
      (IPV6, Transport::Tcp),
      (IPV4, Transport::Udp),
      (IPV6, Transport::Udp),
    ] {
      self.check(deadline)?;
      let dump = netlink::Dump::Sockets {
        family,
        transport: protocol,
      };
      let result = dump.run(deadline, listing, |page, data| {
        let observed = socket(data, family, protocol, self.account.uid)?;

        match observed {
          Some((inode, socket)) => {
            let Ok(()) = page.push(Record::Socket(socket), Some(inode));
          }
          None => {}
        }

        Ok(())
      });

      match result {
        Ok(()) => {}
        Err(_incomplete_dump) => {
          let count = failures.checked_add(1).ok_or(Failure::Unavailable)?;
          failures = count;
        }
      }
    }

    Ok(match (failures, listing.indices.len()) {
      (0, _) => Coverage::Observed,
      (4, 0) => Coverage::Unavailable,
      _ => Coverage::Partial,
    })
  }
}

#[derive(Default)]
struct Listing {
  offset: u32,
  skip: u32,
  records: Records,
  indices: BTreeMap<u32, u32>,
  next: Option<u32>,
  baseline: BTreeMap<u32, Counters>,
}

impl Listing {
  fn new(offset: u32) -> Result<Self, Never> {
    Ok(Self {
      offset,
      skip: offset,
      ..Self::default()
    })
  }

  fn push(&mut self, record: Record, inode: Option<u32>) -> Result<(), Never> {
    match self.skip.checked_sub(1) {
      Some(remaining) => {
        self.skip = remaining;
        return Ok(());
      }
      None => {}
    }

    let added = self.records.push(record);
    match (added, inode) {
      (Ok(position), Some(id)) => {
        let _previous = self.indices.insert(id, position);
      }
      (Ok(_), None) => {}
      (Err(Full), None | Some(_)) => self.next = self.offset.checked_add(PAGE_SIZE),
    }

    Ok(())
  }

  fn observe_link(
    &mut self,
    index: u32,
    mut link: Link,
    previous: &BTreeMap<u32, Counters>,
  ) -> Result<(), Never> {
    match (link.counters.generation, self.baseline.len()) {
      (0, _) | (_, 256..) => {}
      _ => {
        link.change = previous.get(&index).and_then(|last| {
          let Ok(change) = link.counters.change_since(*last);
          change.and_then(|delta| {
            Duration::from_secs(3)
              .checked_sub(delta.elapsed)
              .map(|_| delta)
          })
        });
        let _previous = self.baseline.insert(index, link.counters);
      }
    }

    self.push(Record::Link(link), None)
  }

  fn finish_links(&mut self, result: io::Result<()>) -> Result<Coverage, Never> {
    match result {
      Ok(()) => return Ok(Coverage::Observed),
      Err(_incomplete_dump) => self.baseline.clear(),
    }

    for record in self.records.iter_mut() {
      match record {
        Record::Link(link) => link.change = None,
        Record::Socket(_) => {}
      }
    }

    Ok(match self.records.len() {
      0 => Coverage::Unavailable,
      1.. => Coverage::Partial,
    })
  }
}

impl NetworkActivity for LocalActivity {
  fn read(&mut self, offset: u32) -> Result<Sample, Failure> {
    let previous = std::mem::take(&mut self.previous);
    let Ok(start) = SystemMonotonicClock::observe();
    let deadline = start.checked_add(LIMIT).ok_or(Failure::TimedOut)?;
    self.check(deadline)?;
    let sampled_at = start.time_since_or_zero(self.opened);
    let Ok(mut listing) = Listing::new(offset);
    let links = netlink::Dump::Links.run(deadline, &mut listing, |page, data| {
      let (index, link) = link(data, sampled_at)?;
      let Ok(()) = page.observe_link(index, link, &previous);
      Ok(())
    });
    let Ok(interfaces) = listing.finish_links(links);
    let sockets = self.sockets(&mut listing, deadline)?;
    let owners = match sockets {
      Coverage::Unavailable => Coverage::Unavailable,
      Coverage::Observed | Coverage::Partial => {
        self.check(deadline)?;
        let Ok(coverage) = owners::attach(
          self.account,
          deadline,
          &listing.indices,
          &mut listing.records,
        );
        coverage
      }
    };
    self.check(deadline)?;
    self.previous = listing.baseline;

    Ok(Sample {
      scope: Scope::UserInCurrentNamespace,
      generation: self.account.namespace,
      sampled_at,
      interfaces,
      sockets,
      owners,
      firewall: Coverage::Unavailable,
      records: listing.records,
      next: listing.next,
    })
  }
}

struct InterfaceName<'a>(&'a str);

impl AsRef<Path> for InterfaceName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

impl<'a> InterfaceName<'a> {
  fn read(attributes: &'a [u8]) -> io::Result<Self> {
    let found = attribute(attributes, 3)?;
    let raw = found.ok_or(io::ErrorKind::InvalidData)?;
    let terminated =
      std::ffi::CStr::from_bytes_until_nul(raw).map_err(|_| io::ErrorKind::InvalidData)?;
    let name = terminated
      .to_str()
      .map_err(|_| io::ErrorKind::InvalidData)?;

    match (name, name.find('/')) {
      ("" | "." | "..", _) | (_, Some(_)) => Err(io::Error::from(io::ErrorKind::InvalidData)),
      (_, None) => Ok(Self(name)),
    }
  }
}

fn link_kind(attributes: &[u8], flags: u32, path: &Path) -> io::Result<Kind> {
  let info = attribute(attributes, 18)?;
  let driver = match info {
    Some(nested) => attribute(nested, 1)?,
    None => None,
  };

  Ok(match (flags & 8, driver) {
    (8, _) => Kind::Loopback,
    (_, Some(b"wireguard\0" | b"tun\0" | b"gre\0" | b"ipip\0" | b"sit\0" | b"vxlan\0")) => {
      Kind::Tunnel
    }
    (_, Some(_)) => Kind::Virtual,
    (_, None) => match LocalFiles::run(filesystem::metadata(path.join("device"))) {
      Ok(_) => Kind::Physical,
      Err(_missing_or_denied) => Kind::Unknown,
    },
  })
}

fn totals(stats: &[u8]) -> io::Result<(Bytes, Measurement)> {
  let received = counter(stats, 16)?;
  let sent = counter(stats, 24)?;
  let receive_drops = counter(stats, 48)?;
  let send_drops = counter(stats, 56)?;
  Ok((
    Bytes {
      received: ByteCount(received),
      sent: ByteCount(sent),
    },
    Measurement::Interface {
      receive_drops,
      send_drops,
    },
  ))
}

#[doc = "Without a sysfs identity, preserve totals but never compare across ifindex reuse."]
fn link(data: &[u8], sampled_at: Duration) -> io::Result<(u32, Link)> {
  let index = word(data, 4)?;
  let flags = word(data, 8)?;
  let attributes = data.get(16..).ok_or(io::ErrorKind::InvalidData)?;
  let name = InterfaceName::read(attributes)?;
  let path = Path::new("/sys/class/net").join(&name);
  let kind = link_kind(attributes, flags, &path)?;
  let generation = match LocalFiles::run(filesystem::metadata(path)) {
    Ok(directory) => directory.ino(),
    Err(_unknown_device) => 0,
  };
  let found = attribute(attributes, 23)?;
  let stats = found.ok_or(io::ErrorKind::InvalidData)?;
  let (bytes, measurement) = totals(stats)?;

  Ok((
    index,
    Link {
      interface: Interface(u64::from(index)),
      name: DisplayName::from(name.0),
      kind,
      counters: Counters {
        generation,
        sampled_at,
        bytes,
      },
      measurement,
      change: None,
    },
  ))
}

fn address(data: &[u8], family: u8, offset: u16) -> io::Result<IpAddr> {
  match family {
    IPV4 => {
      let bytes: [u8; 4] = field(data, offset)?;
      Ok(IpAddr::V4(Ipv4Addr::from(bytes)))
    }
    IPV6 => {
      let bytes: [u8; 16] = field(data, offset)?;
      Ok(IpAddr::V6(Ipv6Addr::from(bytes)))
    }
    _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
  }
}

fn usage(data: &[u8], family: u8, protocol: Transport) -> io::Result<Option<SocketUse>> {
  let [reported, state] = field(data, 0)?;

  let Ok(verified) = Identity::SCHEMA.equivalent(&reported, &family);

  match verified {
    Equivalence::Equal => {}
    Equivalence::Different => return Err(io::Error::from(io::ErrorKind::InvalidData)),
  }

  let destination = address(data, family, 24)?;
  let remote_port = field(data, 6)?;
  let peer = SocketAddr::new(destination, u16::from_be_bytes(remote_port));

  Ok(match (protocol, state, peer.port()) {
    (Transport::Tcp, 10, _) => Some(SocketUse::TcpListener),
    (Transport::Tcp, _, 1..) => Some(SocketUse::TcpPeer(peer)),
    (Transport::Tcp, _, 0) => None,
    (Transport::Udp, _, 0) => Some(SocketUse::UdpBind),
    (Transport::Udp, _, 1..) => Some(SocketUse::UdpPeer(peer)),
  })
}

#[doc = "Older tcp_info layouts lack one or both byte counts. Queue lengths are unrelated."]
fn tcp_bytes(data: &[u8], usage: SocketUse) -> io::Result<Option<Bytes>> {
  match usage {
    SocketUse::TcpPeer(_) => {}
    SocketUse::TcpListener | SocketUse::UdpBind | SocketUse::UdpPeer(_) => return Ok(None),
  }

  let attributes = data.get(72..).ok_or(io::ErrorKind::InvalidData)?;
  let found = attribute(attributes, 2)?;
  let info = match found.and_then(<[u8]>::first_chunk::<208>) {
    Some(complete) => complete,
    None => return Ok(None),
  };
  let received = counter(info, 128)?;
  let sent = counter(info, 200)?;

  Ok(Some(Bytes {
    received: ByteCount(received),
    sent: ByteCount(sent),
  }))
}

#[doc = "Check ownership and live inode before copying any endpoints from inet_diag_msg."]
fn socket(
  data: &[u8],
  family: u8,
  protocol: Transport,
  uid: u32,
) -> io::Result<Option<(u32, Socket)>> {
  let owner = word(data, 64)?;
  let inode = word(data, 68)?;

  let Ok(ownership) = Identity::SCHEMA.equivalent(&owner, &uid);

  match (ownership, inode) {
    (Equivalence::Different, _) | (_, 0) => return Ok(None),
    (Equivalence::Equal, 1..) => {}
  }

  let observed = usage(data, family, protocol)?;
  let kind = match observed {
    Some(kind) => kind,
    None => return Ok(None),
  };
  let id = counter(data, 44)?;
  let source = address(data, family, 8)?;
  let port = field(data, 4)?;
  let local = SocketAddr::new(source, u16::from_be_bytes(port));
  let tcp = tcp_bytes(data, kind)?;
  Ok(Some((
    inode,
    Socket {
      id,
      local,
      usage: kind,
      holders: Holders::default(),
      tcp,
    },
  )))
}

#[cfg(test)]
mod tests {
  use super::*;
  use netlink::KernelBytes;
  use std::net::{TcpListener, UdpSocket};

  fn locate(
    sample: &Sample,
    local: SocketAddr,
    usage: SocketUse,
  ) -> Result<Option<&Socket>, Never> {
    Ok(sample.records.iter().find_map(|record| {
      let socket = match record {
        Record::Socket(socket) => socket,
        Record::Link(_) => return None,
      };
      let Ok(found) =
        Identity::SCHEMA
          .when_equivalent(&(socket.local, socket.usage), &(local, usage), || socket);
      found
    }))
  }

  fn verify_local_socket(
    reader: &mut LocalActivity,
    local: SocketAddr,
    usage: SocketUse,
  ) -> io::Result<()> {
    let mut offset = 0;

    for _ in 0..32 {
      let sample = reader
        .read(offset)
        .map_err(|error| io::Error::other(format!("sampling sockets failed: {error:?}")))?;
      assert_eq!(sample.interfaces, Coverage::Observed);
      assert_eq!(sample.sockets, Coverage::Observed);
      assert_eq!(sample.firewall, Coverage::Unavailable);
      let Ok(found) = locate(&sample, local, usage);

      match (found, sample.next) {
        (Some(socket), None | Some(_)) => {
          assert_eq!(
            socket.holders.len(),
            1,
            "holder coverage {:?}",
            sample.owners
          );
          assert_eq!(
            socket.holders.first().map(|holder| holder.pid),
            Some(std::process::id())
          );
          assert_eq!(socket.tcp, None);
          return Ok(());
        }
        (None, Some(next)) => offset = next,
        (None, None) => return Err(io::Error::from(io::ErrorKind::NotFound)),
      }
    }

    Err(io::Error::from(io::ErrorKind::QuotaExceeded))
  }

  #[test]
  #[ignore = "requires Linux TCP, UDP, route and socket diagnostic sockets"]
  fn local_sockets_include_windowless_owners_without_duplicate_descriptors() -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let _duplicate = listener.try_clone()?;
    let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let mut reader =
      LocalActivity::for_current_user().map_err(|_| io::ErrorKind::PermissionDenied)?;
    let first = reader
      .read(0)
      .map_err(|error| io::Error::other(format!("initial sample failed: {error:?}")))?;
    let loopback = first.records.iter().find_map(|record| match record {
      Record::Link(Link {
        kind: Kind::Loopback,
        change,
        ..
      }) => Some(change),
      Record::Link(_) | Record::Socket(_) => None,
    });
    assert_eq!(loopback, Some(&None));
    let tcp_address = listener.local_addr()?;
    let udp_address = udp.local_addr()?;
    verify_local_socket(&mut reader, tcp_address, SocketUse::TcpListener)?;
    verify_local_socket(&mut reader, udp_address, SocketUse::UdpBind)
  }

  #[test]
  fn page_bounds_also_limit_the_descriptor_index() {
    let Ok(mut listing) = Listing::new(PAGE_SIZE);

    for inode in 1..=97 {
      let socket = Socket {
        id: u64::from(inode),
        local: SocketAddr::from(([0, 0, 0, 0], 1024)),
        usage: SocketUse::UdpBind,
        holders: Holders::default(),
        tcp: None,
      };
      let Ok(()) = listing.push(Record::Socket(socket), Some(inode));
    }

    assert_eq!(listing.next, Some(96));
    assert_eq!(listing.records.len(), 48);
    assert_eq!(listing.indices.len(), 48);
    assert_eq!(listing.indices.get(&49), Some(&0));
    assert_eq!(listing.indices.get(&97), None);
  }

  #[test]
  fn interrupted_link_dump_discards_rates_and_the_next_baseline() {
    let before = Counters {
      generation: 1,
      sampled_at: Duration::ZERO,
      bytes: Bytes {
        received: ByteCount(2),
        sent: ByteCount(1),
      },
    };
    let link = Link {
      interface: Interface(1),
      name: DisplayName::from("lo"),
      kind: Kind::Loopback,
      counters: Counters {
        sampled_at: Duration::from_secs(1),
        ..before
      },
      measurement: Measurement::Interface {
        receive_drops: 0,
        send_drops: 0,
      },
      change: None,
    };
    let mut listing = Listing::default();
    let Ok(()) = listing.observe_link(1, link, &BTreeMap::from([(1, before)]));
    assert!(matches!(
      &*listing.records,
      [Record::Link(Link {
        change: Some(_),
        ..
      })]
    ));
    let interrupted = io::Error::from(io::ErrorKind::Interrupted);
    let Ok(coverage) = listing.finish_links(Err(interrupted));
    assert_eq!(coverage, Coverage::Partial);
    assert_eq!(listing.baseline.len(), 0);
    assert!(matches!(
      &*listing.records,
      [Record::Link(Link { change: None, .. })]
    ));
  }

  #[test]
  fn revocation_and_expiry_clear_the_baseline() -> io::Result<()> {
    let mut reader =
      LocalActivity::for_current_user().map_err(|_| io::ErrorKind::PermissionDenied)?;
    reader.previous.insert(
      1,
      Counters {
        generation: 1,
        sampled_at: Duration::ZERO,
        bytes: Bytes {
          received: ByteCount(2),
          sent: ByteCount(1),
        },
      },
    );
    reader.account.namespace = 0;
    assert_eq!(reader.read(0), Err(Failure::Denied));
    assert_eq!(reader.previous.len(), 0);
    let Ok(now) = SystemMonotonicClock::observe();
    assert_eq!(reader.check(now), Err(Failure::TimedOut));
    Ok(())
  }

  #[test]
  fn ipv6_peer_uses_network_order_and_never_charges_queue_lengths() -> io::Result<()> {
    let mut data = vec![IPV6, 1, 0, 0];
    data.extend(1234u16.to_be_bytes());
    data.extend(443u16.to_be_bytes());
    data.extend(Ipv6Addr::LOCALHOST.octets());
    data.extend(Ipv6Addr::LOCALHOST.octets());
    data.extend([0; 16]);
    data.extend([42; 8]);
    let Ok(()) = 1000u32.append_to(&mut data);
    let Ok(()) = 5u32.append_to(&mut data);
    let foreign = socket(&data, IPV6, Transport::Tcp, 1001)?;
    assert_eq!(foreign, None);
    let observed = socket(&data, IPV6, Transport::Tcp, 1000)?;
    let (inode, peer) = observed.ok_or(io::ErrorKind::InvalidData)?;
    assert_eq!(inode, 5);
    assert_eq!(peer.local, SocketAddr::from((Ipv6Addr::LOCALHOST, 1234)));
    assert_eq!(
      peer.usage,
      SocketUse::TcpPeer(SocketAddr::from((Ipv6Addr::LOCALHOST, 443)))
    );
    assert_eq!(peer.tcp, None);
    assert_eq!(peer.holders.len(), 0);
    let short = data.first_chunk::<50>().ok_or(io::ErrorKind::InvalidData)?;
    let truncated = socket(short, IPV6, Transport::Tcp, 1000);
    assert_eq!(
      truncated.err().map(|fault| fault.kind()),
      Some(io::ErrorKind::InvalidData)
    );
    let invalid_attribute = attribute(&[0; 4], 3);
    assert_eq!(
      invalid_attribute.err().map(|fault| fault.kind()),
      Some(io::ErrorKind::InvalidData)
    );
    let Ok(()) = 212u16.append_to(&mut data);
    let Ok(()) = 2u16.append_to(&mut data);
    data.extend([0; 128]);
    let Ok(()) = 123u64.append_to(&mut data);
    data.extend([0; 64]);
    let Ok(()) = 456u64.append_to(&mut data);
    let extended = socket(&data, IPV6, Transport::Tcp, 1000)?;
    let (_, counted) = extended.ok_or(io::ErrorKind::InvalidData)?;
    assert_eq!(
      counted.tcp,
      Some(Bytes {
        received: ByteCount(123),
        sent: ByteCount(456)
      })
    );
    Ok(())
  }

  #[test]
  fn tunnel_totals_are_64_bit_and_drop_counts_are_separate() -> io::Result<()> {
    let mut data = vec![0; 4];
    let Ok(()) = 7u32.append_to(&mut data);
    data.extend([0; 8]);
    let Ok(()) = 8u16.append_to(&mut data);
    let Ok(()) = 3u16.append_to(&mut data);
    data.extend(b"wg0\0");

    for header in [20u16, 18, 14, 1] {
      let Ok(()) = header.append_to(&mut data);
    }

    data.extend(b"wireguard\0\0\0");
    let Ok(()) = 68u16.append_to(&mut data);
    let Ok(()) = 23u16.append_to(&mut data);

    for field in [10u64, 15, 1_099_511_627_776, 4_294_967_296, 0, 0, 5, 6] {
      let Ok(()) = field.append_to(&mut data);
    }

    let (index, link) = link(&data, Duration::ZERO)?;
    assert_eq!(index, 7);
    assert_eq!(link.kind, Kind::Tunnel);
    assert_eq!(link.counters.bytes.received, ByteCount(1_099_511_627_776));
    assert_eq!(link.counters.bytes.sent, ByteCount(4_294_967_296));
    assert_eq!(
      link.measurement,
      Measurement::Interface {
        receive_drops: 5,
        send_drops: 6
      }
    );
    Ok(())
  }
}
