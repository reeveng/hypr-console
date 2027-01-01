//! A real curl download, process loss, an absent source disk and a new home.
#![cfg(target_os = "linux")]
use console_network_hypertext_transfer_client::{Request, Response, Transport};
use console_operating_system_atomic_writes::{
  LocalFiles, Stored, filesystem, read, whole_with_folders,
};
use console_operating_system_linux::files::backup::{Archive, Environment, recover};
use console_operating_system_linux::hypertext_transfer::Linux;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use console_operating_system_unix::files::transactions::PathFailure;
use console_program_contract::services::backup::{Selection, Verification};
use std::fs;
use std::io::{self, Read, Write};
use std::net::TcpListener;

use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DOCUMENT: &[u8] = include_bytes!("../../../os_contracts.md");
const NAME: &str = "Documents/Travel/Contrats été.md";
const EDIT: &[u8] = b"# Service contracts\n\nEdited locally.\n";
const SETTINGS: &str = ".config/console/calculator/number-format";
const STATE: &str = ".local/state/console/notes/position";
const STORE: &str = ".local/state/console/software-store";

fn private_home(test: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
  let root = LocalTemporaryDirectories::run(private("recovery"))?;
  let result = test(&root);
  fs::remove_dir_all(&root)?;
  result
}

fn serve(mut input: impl Read, mut stream: impl Write, body: &'static [u8]) -> io::Result<()> {
  let mut request = Vec::new();
  for byte in io::BufReader::new(&mut input).bytes().take(4096) {
    request.push(byte?);
    if request.ends_with(b"\r\n\r\n") {
      break;
    }
  }
  assert!(
    request.starts_with(b"GET /contracts.md HTTP/"),
    "{request:?}"
  );
  write!(
    stream,
    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
    DOCUMENT.len()
  )?;
  stream.write_all(body)
}

// A connected pair also exercises actual byte transfer in runners that
// disallow bind(). The separate loopback case uses the production client.
struct Connected(io::PipeWriter, io::PipeReader);

impl Transport for Connected {
  type Error = io::Error;
  fn exchange(&mut self, request: Request<'_>) -> io::Result<Response> {
    request
      .validate()
      .map_err(|_| io::ErrorKind::InvalidInput)?;
    write!(
      self.0,
      "GET {} HTTP/1.1\r\nHost: localhost\r\n\r\n",
      request.target
    )?;

    let mut response = Vec::new();
    (&mut self.1)
      .take(u64::from(request.response_limit))
      .read_to_end(&mut response)?;
    let header = format!(
      "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
      DOCUMENT.len()
    );
    let body = response
      .strip_prefix(header.as_bytes())
      .ok_or(io::ErrorKind::InvalidData)?;
    if body.len() != DOCUMENT.len() {
      return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Response {
      status: 200,
      body: body.to_vec(),
    })
  }
}

fn download(home: &Environment, body: &'static [u8]) -> Result<String> {
  let (request, client) = io::pipe()?;
  let (response_stream, server) = io::pipe()?;
  let worker = std::thread::spawn(move || serve(request, server, body));
  let response = home.download(
    &mut Connected(client, response_stream),
    "http://localhost",
    "/contracts.md",
    Path::new(NAME),
  );

  worker.join().map_err(|_| "HTTP server stopped")??;
  Ok(response?)
}

fn loopback(home: &Environment, body: &'static [u8]) -> Result<String> {
  let socket = TcpListener::bind("127.0.0.1:0")?;
  let origin = format!("http://{}", socket.local_addr()?);
  socket.set_nonblocking(true)?;
  let worker = std::thread::spawn(move || {
    for _ in 0..500 {
      match socket.accept() {
        Ok((stream, _)) => {
          stream.set_read_timeout(Some(Duration::from_secs(5)))?;
          stream.set_write_timeout(Some(Duration::from_secs(5)))?;
          return serve(&stream, &stream, body);
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
          std::thread::sleep(Duration::from_millis(10))
        }
        Err(error) => return Err(error),
      }
    }
    Err(io::ErrorKind::TimedOut.into())
  });
  let response = home.download(&mut Linux, &origin, "/contracts.md", Path::new(NAME));
  worker.join().map_err(|_| "HTTP server stopped")??;
  Ok(response?)
}

#[test]
fn interrupted_save() -> Result<()> {
  let Some(root) = std::env::var_os("CONSOLE_TEST_DRAFT_HOME") else {
    return Ok(());
  };
  let home = Environment::open(Path::new(&root))?;
  let path = Path::new(NAME);
  home.checkpoint(path, &std::env::var("CONSOLE_TEST_BASE")?, EDIT)?;
  // No destructors, cleanup or acknowledgement on the interrupted path.
  std::process::exit(73)
}

#[test]
fn replace_the_disk_and_reopen_the_whole_environment() -> Result<()> {
  lifecycle(download)
}

#[test]
#[ignore = "requires permission to bind a loopback TCP listener"]
fn production_http_lifecycle() -> Result<()> {
  lifecycle(loopback)
}

fn lifecycle(fetch: fn(&Environment, &'static [u8]) -> Result<String>) -> Result<()> {
  private_home(|root| {
    let old = root.join("installation");
    let new = root.join("fresh");
    let drive = root.join("external");
    fs::create_dir(&drive)?;
    fs::create_dir(&old)?;
    let path = Path::new(NAME);
    let home = Environment::open(&old)?;
    assert!(fetch(&home, b"truncated").is_err());
    assert!(!old.join(path).exists());
    let first = fetch(&home, DOCUMENT)?;
    assert_eq!(home.read(path)?, DOCUMENT);
    drop(home);
    let child = Command::new(std::env::current_exe()?)
      .args(["--exact", "interrupted_save"])
      .env("CONSOLE_TEST_DRAFT_HOME", &old)
      .env("CONSOLE_TEST_BASE", &first)
      .status()?;
    assert_eq!(child.code(), Some(73));
    let home = Environment::open(&old)?;
    assert_eq!(home.read(path)?, DOCUMENT);
    let second = home.resume(path)?;
    assert_ne!(first, second);
    assert_eq!(home.read(path)?, EDIT);
    assert!(home.save(path, &first, b"stale").is_err());
    assert_eq!(home.pin(path)?, second);
    drop(home);

    let home = Environment::open(&old)?;
    assert_eq!(home.offline(path)?, EDIT);
    for (name, data) in [(SETTINGS, b"CALC\x01S".as_slice()), (STATE, b"3\ntrip.md")] {
      let file = old.join(name);
      fs::create_dir_all(file.parent().ok_or("missing parent")?)?;
      fs::write(file, data)?;
    }
    let deleted = Path::new("Documents/Old draft.txt");
    fs::write(old.join(deleted), b"from Trash")?;
    let deleted_id = home.trash(deleted)?;
    let snapshot = drive.join("day1");
    assert!(home.backup(&old.join("Documents/recursive")).is_err());
    let receipt = home.backup(&snapshot)?;
    assert_eq!(Archive::open(&snapshot)?.verify()?, receipt);
    assert!(home.backup(&snapshot).is_err());
    let item = home.trash(path)?;
    assert!(home.read(path).is_err());
    fs::write(old.join(path), b"occupied")?;
    assert!(home.untrash(&item).is_err());
    assert_eq!(home.read(path)?, b"occupied");
    fs::remove_file(old.join(path))?;
    assert_eq!(home.untrash(&item)?, path);
    assert_eq!(home.read(path)?, EDIT);
    home.trash(path)?;
    drop(home);
    fs::remove_dir_all(&old)?;
    fs::create_dir(&new)?;
    assert_eq!(
      recover(&snapshot, &new, Selection::FreshInstallation)?,
      receipt
    );
    assert_eq!(fs::read(new.join(SETTINGS))?, b"CALC\x01S");
    assert_eq!(fs::read(new.join(STATE))?, b"3\ntrip.md");
    let recovered = Environment::open(&new)?;
    assert_eq!(recovered.read(path)?, EDIT);
    assert_eq!(recovered.untrash(&deleted_id)?, deleted);
    assert_eq!(recovered.read(deleted)?, b"from Trash");
    assert_eq!(recovered.offline(path)?, EDIT);
    assert_eq!(recovered.revert(path, &first)?, first);
    assert_eq!(recovered.read(path)?, DOCUMENT);
    assert_eq!(recovered.revert(path, &second)?, second);
    recovered.unpin(path)?;
    assert!(recovered.offline(path).is_err());
    drop(recovered);
    assert!(recover(&snapshot, &new, Selection::FreshInstallation).is_err());
    let one = Selection::File(NAME.as_bytes());
    assert!(recover(&snapshot, &new, one).is_err());
    fs::remove_file(new.join(path))?;
    fs::write(new.join(STATE), b"newer state")?;
    recover(&snapshot, &new, one)?;
    assert_eq!(fs::read(new.join(path))?, EDIT);
    assert_eq!(fs::read(new.join(STATE))?, b"newer state");
    Ok(())
  })
}

fn install_profile(directory: &Path) -> Result<()> {
  let lock = directory.join("profile.lock");
  LocalFiles::run(whole_with_folders(&lock, b"kept"))?;
  LocalFiles::run(filesystem::symbolic_link(
    "profile-12-link",
    directory.join("profile"),
  ))?;
  LocalFiles::run(filesystem::symbolic_link(
    "/nix/store/current",
    directory.join("profile-12-link"),
  ))?;
  LocalFiles::run(filesystem::symbolic_link(
    "/nix/store/previous",
    directory.join("profile-1-link"),
  ))?;
  Ok(())
}

#[test]
fn backup_skips_only_the_software_stores_nix_links() -> Result<()> {
  private_home(|root| {
    let old = root.join("home");
    let new = root.join("fresh");
    let archive = root.join("snapshot");
    install_profile(&old.join(STORE))?;
    let home = Environment::open(&old)?;
    let receipt = home.backup(&archive)?;
    let restored_receipt = recover(&archive, &new, Selection::FreshInstallation)?;
    assert_eq!(restored_receipt, receipt);
    let restored = new.join(STORE);
    let Ok(lock) = LocalFiles::run(read(&restored.join("profile.lock")));
    assert_eq!(lock, Stored::Text(String::from("kept")));
    let entries = LocalFiles::run(filesystem::read_directory(restored))?;
    assert_eq!(entries.count(), 1);
    Ok(())
  })
}

#[test]
fn similar_links_do_not_get_the_profile_exception() -> Result<()> {
  private_home(|root| {
    let old = root.join("home");
    let directory = old.join(STORE);
    LocalFiles::run(filesystem::create_folders(&directory))?;
    let home = Environment::open(&old)?;
    let next = root.join("next");

    for link in [
      directory.join("profile--link"),
      directory.join("profile-x-link"),
      directory.with_file_name("profile"),
    ] {
      LocalFiles::run(filesystem::symbolic_link("unrelated", &link))?;
      let result = home
        .backup(&next)
        .map_err(|error| PathFailure::from(&error));
      assert!(matches!(result, Err(PathFailure::SymlinkLoop)));
      let Ok(snapshot) = LocalFiles::run(read(&next));
      assert_eq!(snapshot, Stored::Absent);
      LocalFiles::run(filesystem::remove_file(link))?;
    }

    Ok(())
  })
}

#[test]
fn refuse_a_damaged_snapshot_a_changed_base_or_a_link() -> Result<()> {
  private_home(|root| {
    let old = root.join("home");
    let new = root.join("fresh");
    let archive = root.join("snapshot");
    let path = Path::new("Documents/x");
    fs::create_dir_all(old.join("Documents"))?;
    fs::write(old.join(path), b"before")?;
    let home = Environment::open(&old)?;
    home.scan()?;
    let mut history = Vec::new();
    home.versions(path, |id| {
      history.push(id.to_owned());
      Ok(())
    })?;
    let base = history.first().ok_or("missing automatic version")?;
    home.checkpoint(path, base, b"after")?;
    fs::write(old.join(path), b"another writer")?;
    assert!(home.resume(path).is_err());
    assert_eq!(home.read(path)?, b"another writer");
    fs::write(old.join(path), b"before")?;
    home.resume(path)?;
    home.backup(&archive)?;
    let mut damaged = fs::read(&archive)?;
    damaged[10] ^= 1;
    fs::write(&archive, &damaged)?;
    assert!(Archive::open(&archive)?.verify().is_err());
    assert!(recover(&archive, &new, Selection::FreshInstallation).is_err());
    assert!(!new.exists());
    fs::write(&archive, &damaged[..15])?;
    assert!(Archive::open(&archive)?.verify().is_err());
    symlink(root, old.join("Documents/link"))?;
    let next = root.join("next");
    assert!(home.backup(&next).is_err());
    assert!(!next.exists());
    assert!(home.version(Path::new("Documents/link/snapshot")).is_err());
    assert!(home.version(Path::new("Documents/../../secret")).is_err());
    assert!(home.enroll(&root.join("missing")).is_err());
    assert!(!root.join("missing").exists());
    Ok(())
  })
}
