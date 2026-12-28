use super::*;
use crate::copy::{receive_copy, send_copy};
use console_core_atomic_writes::{Unwritten, create_private, filesystem, read_bounded_bytes};
use console_core_temporary_directories::{LocalTemporaryDirectories, private};
use std::io::Cursor;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn in_directory(test: impl FnOnce(&Path) -> Result<(), Failure>) -> Result<(), Failure> {
  let directory = LocalTemporaryDirectories::run(private("console-peer-test"))?;
  let result = test(&directory);
  LocalFiles::run(filesystem::remove_folder_tree(directory))?;

  result
}

#[test]
fn the_key_is_private_stable_and_never_replaced() -> Result<(), Failure> {
  in_directory(|root| {
    let path = root.join("key");
    let identity = Identity::create(&path)?;
    let metadata = LocalFiles::run(filesystem::metadata(&path))?;
    assert_eq!(metadata.permissions().mode() & 0o077, 0);
    assert!(matches!(Identity::create(&path), Err(fault) if fault.is::<Unwritten>()));
    let reloaded = Identity::load(&path)?;
    assert_eq!(identity.id, reloaded.id);
    let shown = identity.id.to_string();
    let parsed = shown.parse::<Fingerprint>()?;
    assert_eq!(identity.id, parsed);
    assert!(
      matches!(Pair::new(identity, parsed), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    );
    assert!(
      matches!("abc".parse::<Fingerprint>(), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    );
    assert!(
      matches!("x".repeat(64).parse::<Fingerprint>(), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    );

    Ok(())
  })
}

#[test]
fn a_private_key_cannot_be_sent_even_if_renamed() -> Result<(), Failure> {
  in_directory(|root| {
    let path = root.join("renamed");
    Identity::create(&path)?;
    let document = LocalFiles::run(read_bounded_bytes(&path, 512))?;
    assert!(
      matches!(Identity::check_payload(&document), Err(fault) if fault.kind() == io::ErrorKind::PermissionDenied)
    );
    Identity::check_payload(b"ordinary data")?;

    Ok(())
  })
}

struct Devices {
  server: Identity,
  client: Identity,
}

impl Devices {
  fn create(root: &Path) -> Result<Self, Failure> {
    let server = Identity::create(&root.join("server"))?;
    let client = Identity::create(&root.join("client"))?;

    Ok(Self { server, client })
  }

  fn paired(self) -> Result<Peers, Failure> {
    let server_id = self.server.id.clone();
    let client_id = self.client.id.clone();
    let server = Pair::new(self.server, client_id)?;
    let client = Pair::new(self.client, server_id)?;

    Ok(Peers { server, client })
  }
}

struct Peers {
  server: Pair,
  client: Pair,
}

struct Outcome {
  sent: Result<(), Failure>,
  received: Result<(), Failure>,
}

fn sockets() -> io::Result<(TcpStream, TcpStream)> {
  let listener = TcpListener::bind("127.0.0.1:0")?;
  let address = listener.local_addr()?;
  let client = outgoing(address)?;
  let (server, _address) = listener.accept()?;

  Ok((client, server))
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  allow(
    explicit057_no_unbounded_wait,
    reason = "both ends of this test have a 30-second network budget and the scoped sender must finish before the directory is removed"
  )
)]
fn exchange(
  peers: Peers,
  protocol: Protocol,
  destination: &Path,
  data: &[u8],
) -> Result<Outcome, Failure> {
  let (client, server) = sockets()?;
  let (sent, received) = std::thread::scope(|scope| {
    let sender = scope.spawn(|| {
      peers
        .client
        .connect(client, protocol)
        .and_then(|mut channel| send_copy(&mut channel, data))
    });
    let received = peers
      .server
      .accept(server, Protocol::Copy)
      .and_then(|mut channel| receive_copy(&mut channel, destination, &mut LocalFiles));

    (sender.join(), received)
  });
  let result = sent.map_err(|_| "sender panicked")?;

  Ok(Outcome {
    sent: result,
    received,
  })
}

fn absent(path: &Path) -> Result<(), Failure> {
  let Ok(stored) = LocalFiles::run(console_core_atomic_writes::read(path));
  assert_eq!(stored, console_core_atomic_writes::Stored::Absent);

  Ok(())
}

fn refused(peers: Peers, protocol: Protocol, root: &Path) -> Result<(), Failure> {
  let destination = root.join("missing");
  let outcome = exchange(peers, protocol, &destination, b"private")?;
  assert!(matches!(outcome.sent, Err(fault) if fault.is::<io::Error>()));
  assert!(matches!(outcome.received, Err(fault) if fault.is::<io::Error>()));

  absent(&destination)
}

fn paired(root: &Path) -> Result<Peers, Failure> {
  let devices = Devices::create(root)?;

  devices.paired()
}

#[test]
fn both_sides_verify_and_the_receiver_commits_before_acknowledging() -> Result<(), Failure> {
  in_directory(|root| {
    let peers = paired(root)?;
    let destination = root.join("new");
    let data = vec![0x9a; 65_537];
    let outcome = exchange(peers, Protocol::Copy, &destination, &data)?;
    outcome.sent?;
    outcome.received?;
    let saved = LocalFiles::run(read_bounded_bytes(&destination, 65_537))?;
    assert_eq!(saved, data);

    Ok(())
  })
}

#[test]
fn the_sender_rejects_an_unrecognized_server() -> Result<(), Failure> {
  in_directory(|root| {
    let devices = Devices::create(root)?;
    let stranger = Identity::create(&root.join("stranger"))?;
    let server = Pair::new(devices.server, devices.client.id.clone())?;
    let client = Pair::new(devices.client, stranger.id)?;

    refused(Peers { server, client }, Protocol::Copy, root)
  })
}

#[test]
fn the_receiver_rejects_an_unrecognized_client() -> Result<(), Failure> {
  in_directory(|root| {
    let devices = Devices::create(root)?;
    let stranger = Identity::create(&root.join("stranger"))?;
    let client = Pair::new(devices.client, devices.server.id.clone())?;
    let server = Pair::new(devices.server, stranger.id)?;

    refused(Peers { server, client }, Protocol::Copy, root)
  })
}

#[test]
fn a_pinned_public_key_alone_does_not_prove_possession() -> Result<(), Failure> {
  in_directory(|root| {
    let mut devices = Devices::create(root)?;
    let other = Identity::create(&root.join("other"))?;
    devices.server.key.key = other.key.key;
    let peers = devices.paired()?;

    refused(peers, Protocol::Copy, root)
  })
}

#[test]
fn a_probe_cannot_start_a_copy() -> Result<(), Failure> {
  in_directory(|root| {
    let peers = paired(root)?;

    refused(peers, Protocol::Check, root)
  })
}

#[test]
fn an_existing_destination_gets_no_success_receipt() -> Result<(), Failure> {
  in_directory(|root| {
    let peers = paired(root)?;
    let destination = root.join("existing");
    LocalFiles::run(create_private(&destination, b"preserve"))?;
    let outcome = exchange(peers, Protocol::Copy, &destination, b"new")?;
    assert!(matches!(outcome.sent, Err(fault) if fault.to_string().contains("copy unconfirmed")));
    assert!(matches!(outcome.received, Err(fault) if fault.is::<Unwritten>()));
    let saved = LocalFiles::run(read_bounded_bytes(&destination, 8))?;
    assert_eq!(saved, b"preserve");

    Ok(())
  })
}

#[test]
fn oversized_and_truncated_frames_leave_no_file() -> Result<(), Failure> {
  in_directory(|root| {
    let path = root.join("missing");

    for (length, kind) in [
      (u32::MAX, io::ErrorKind::FileTooLarge),
      (1, io::ErrorKind::UnexpectedEof),
    ] {
      let mut frame = Cursor::new(length.to_be_bytes());
      assert!(
        matches!(receive_copy(&mut frame, &path, &mut LocalFiles), Err(fault) if fault.downcast_ref::<io::Error>().map(io::Error::kind) == Some(kind))
      );
    }

    absent(&path)
  })
}
