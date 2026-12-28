//! A completed download has one directory keyed by its ID, with the display
//! filename inside it. Staging on the same filesystem allows one atomic rename.
//! Trash keeps the file and its metadata together for restore. If a download
//! directory contains extra user files, trash moves only the selected file.
//!
//! Keep the final inode outside the renderer's writable mount. An open
//! handle to the incoming file must not permit edits after publication.

use console_core_atomic_writes::filesystem::TemporaryPath;
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub use console_core_atomic_writes::Effect;
use console_core_atomic_writes::{LocalFiles, Writer, filesystem};
use console_core_filesystem_contract::{LinkResolution, open_nonblocking_read};
use console_core_never::Never;
use console_core_places::{Folder, LocalPlaces, Locations};
use console_core_temporary_directories::{LocalTemporaryDirectories, TemporaryDirectories};
use console_operating_system_unix::LocalFileDescriptors;
use serde_json::value::RawValue;

const PENDING: &str = ".partial";
const DETAILS: &str = ".download.json";
const DETAILS_LIMIT: u32 = 4096;

pub trait DownloadServices {
  type Files: filesystem::FileSystem + Writer;
  type Places: Locations;
  type Directories: TemporaryDirectories;

  fn files(&mut self) -> &mut Self::Files;

  fn places(&mut self) -> &mut Self::Places;

  fn temporary_directories(&mut self) -> &mut Self::Directories;

  fn create_private_directory(&mut self, at: &Path) -> io::Result<()>;

  fn open_without_following_links(&mut self, at: &Path) -> io::Result<File>;

  fn rename_without_replacing(&mut self, from: &Path, to: &Path) -> io::Result<()>;
}

pub struct LocalDownloads {
  files: LocalFiles,
  places: LocalPlaces,
  temporary_directories: LocalTemporaryDirectories,
}

impl LocalDownloads {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Default for LocalDownloads {
  fn default() -> Self {
    Self {
      files: LocalFiles,
      places: LocalPlaces,
      temporary_directories: LocalTemporaryDirectories,
    }
  }
}

impl DownloadServices for LocalDownloads {
  type Files = LocalFiles;
  type Places = LocalPlaces;
  type Directories = LocalTemporaryDirectories;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn temporary_directories(&mut self) -> &mut Self::Directories {
    &mut self.temporary_directories
  }

  fn create_private_directory(&mut self, at: &Path) -> io::Result<()> {
    console_core_temporary_directories::create_private(at).run(self.temporary_directories())
  }

  fn open_without_following_links(&mut self, at: &Path) -> io::Result<File> {
    LocalFileDescriptors::run(open_nonblocking_read(at, LinkResolution::RefuseFinalLink))
  }

  fn rename_without_replacing(&mut self, from: &Path, to: &Path) -> io::Result<()> {
    console_core_atomic_writes::rename_without_overwriting(from, to).run(self.files())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn folder<Dependency: DownloadServices>() -> impl Effect<PathBuf, io::Error, Dependency> {
  |services: &mut Dependency| {
    let Ok(downloads) = Folder::Downloads.user().run(services.places());
    let directory = downloads
      .reject(|path| !path.is_absolute())
      .ok_or_else(|| io::Error::other("the Downloads folder is unavailable"))?;
    let root = directory.join("Console Browser");
    filesystem::create_folders(&root).run(services.files())?;
    Ok(root)
  }
}

pub struct Staging(TemporaryPath);

impl Staging {
  fn owned(path: PathBuf) -> Result<Self, console_core_never::Never> {
    let Ok(directory) = TemporaryPath::directory(path, |_, fault| {
      console_core_logging::warn!("removing browser download staging directory: {fault}")
    });

    Ok(Self(directory))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn temporary<Dependency: TemporaryDirectories>(
    label: &str,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |directories: &mut Dependency| {
      let path = console_core_temporary_directories::private(label)
        .run(directories)
        .map_err(io::Error::other)?;
      let Ok(staging) = Self::owned(path);

      Ok(staging)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn new<Dependency: DownloadServices>(
    root: &Path,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |services: &mut Dependency| Self::stage(root, services)
  }

  fn stage(root: &Path, services: &mut impl DownloadServices) -> io::Result<Self> {
    let pending = root.join(PENDING);

    match services.create_private_directory(&pending) {
      Ok(()) => {}
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::AlreadyExists) {
        ::core::cmp::Ordering::Equal => {
          let metadata = filesystem::link_metadata(&pending).run(services.files())?;

          (metadata.is_dir()).then_some(()).ok_or(fault)?;
        }
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
      },
    }

    Self::beneath(
      &pending,
      "browser-downloads",
      services.temporary_directories(),
    )
  }

  fn beneath(
    parent: &Path,
    label: &str,
    directories: &mut impl TemporaryDirectories,
  ) -> io::Result<Self> {
    let path = console_core_temporary_directories::private_under(parent, label)
      .run(directories)
      .map_err(io::Error::other)?;
    let Ok(staging) = Self::owned(path);

    Ok(staging)
  }
}

impl AsRef<Path> for Staging {
  fn as_ref(&self) -> &Path {
    &self.0
  }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(String);

#[derive(Debug)]
pub struct InvalidId;

impl std::fmt::Display for InvalidId {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    out.write_str("invalid download ID")
  }
}

impl std::error::Error for InvalidId {}

impl Id {
  pub fn parse(guid: &str) -> Result<Self, InvalidId> {
    (guid.len() == 36
      && guid.bytes().enumerate().all(|(index, byte)| match index {
        8 | 13 | 18 | 23 => byte == b'-',
        _ => byte.is_ascii_hexdigit(),
      }))
    .then(|| Self(guid.to_owned()))
    .ok_or(InvalidId)
  }

  pub fn as_str(&self) -> Result<&str, Never> {
    Ok(&self.0)
  }
}

impl AsRef<Path> for Id {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

pub struct Name(String);

impl Name {
  pub fn suggested(suggested: &str) -> Result<Self, Never> {
    let Ok(basename) = Self::suggested_basename(suggested);
    let mut cleaned: String = basename
      .trim_start_matches('.')
      .chars()
      .map(|letter| match letter {
        '\u{0000}'..='\u{001f}'
        | '\u{007f}'..='\u{009f}'
        | '\u{061c}'
        | '\u{200e}'
        | '\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2066}'..='\u{2069}' => '_',
        other => other,
      })
      .collect();
    cleaned.truncate(cleaned.floor_char_boundary(240));

    Ok(Self(match cleaned.trim() {
      "" => "download".to_owned(),
      _ => cleaned,
    }))
  }

  fn suggested_basename(suggested: &str) -> Result<&str, Never> {
    Ok(
      match suggested.rsplit(['/', '\\']).next() {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => "",
      }
      .trim(),
    )
  }

  pub fn as_str(&self) -> Result<&str, Never> {
    Ok(&self.0)
  }
}

impl AsRef<Path> for Name {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

pub fn source_site(url: &str) -> Result<Option<&str>, Never> {
  let Ok(address) = source_site_strip_prefix(url);
  let without_scheme = address
    .strip_prefix("https://")
    .or_else(|| address.strip_prefix("http://"));
  let host_and_port = without_scheme
    .and_then(|part| part.split(['/', '?', '#']).next())
    .and_then(|authority| authority.rsplit('@').next());
  let host = host_and_port.and_then(|part| match part.strip_prefix('[') {
    Some(ipv6) => ipv6
      .split_once(']')
      .and_then(|(host, suffix)| match suffix {
        "" => host
          .parse::<core::net::Ipv6Addr>()
          .map_or_else(|_invalid_address| None, |_address| Some(host)),
        _with_port => part
          .parse::<core::net::SocketAddrV6>()
          .map_or_else(|_invalid_socket| None, |_socket| Some(host)),
      }),
    None => part.split(':').next(),
  });

  source_site_with_host(host)
}

fn source_site_strip_prefix(url: &str) -> Result<&str, Never> {
  Ok(match url.strip_prefix("blob:") {
    Some(origin) => origin,
    None => url,
  })
}

fn source_site_with_host(host: Option<&str>) -> Result<Option<&str>, Never> {
  match host {
    Some(domain) => site_name(domain),
    None => Ok(None),
  }
}

fn site_name(host: &str) -> Result<Option<&str>, Never> {
  let valid = !host.is_empty()
    && host.len() <= 253
    && host
      .bytes()
      .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b':'));

  Ok(valid.then_some(host))
}

#[derive(Default)]
struct Details {
  name: Option<String>,
  site: Option<String>,
  saved_at: Option<i64>,
}

impl Details {
  fn read(directory: &Path, services: &mut impl DownloadServices) -> io::Result<Self> {
    let file = match services.open_without_following_links(&directory.join(DETAILS)) {
      Ok(file) => file,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => return Ok(Self::default()),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
      },
    };

    Self::read_run_shared(&file)?;

    let bytes =
      console_core_bounded_reads::run(file, console_core_bounded_reads::bytes(DETAILS_LIMIT))?;
    Self::decode(&bytes)
  }

  fn read_run_shared(file: &File) -> io::Result<()> {
    let metadata = console_core_atomic_writes::run_shared(filesystem::file_metadata(), file)?;

    match RegularFile::from(metadata.is_file()) {
      RegularFile::Regular => {}
      RegularFile::Other => {
        return Err(io::Error::other("download metadata is not a regular file"));
      }
    }

    Ok(())
  }

  fn decode(bytes: &[u8]) -> io::Result<Self> {
    let fields: BTreeMap<String, &RawValue> = serde_json::from_slice(bytes)?;
    let mut details = Self::default();

    for (field, value) in fields {
      match field.as_str() {
        "name" => {
          let name = serde_json::from_str(value.get())?;
          details.name = name;
        }
        "site" => {
          let site: Option<String> = serde_json::from_str(value.get())?;

          details.site = site.reject(|hostname| {
            let Ok(valid) = site_name(hostname);
            valid.is_none()
          });
        }
        "saved_at" => {
          let saved_at = serde_json::from_str(value.get())?;
          details.saved_at = saved_at;
        }
        _ => {
          return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unknown download metadata field {field:?}"),
          ));
        }
      }
    }

    Ok(details)
  }
}

pub struct Stored {
  pub filename: OsString,
  pub saved_at: Option<i64>,
  pub site: Option<String>,
  path: PathBuf,
}

#[must_use = "this effect does nothing until it is run"]
pub fn stored<'location, Dependency: DownloadServices>(
  root: &'location Path,
  id: &'location Id,
) -> impl Effect<Option<Stored>, io::Error, Dependency> + 'location {
  move |services: &mut Dependency| read_stored(root, id, services)
}

fn read_stored(
  root: &Path,
  id: &Id,
  services: &mut impl DownloadServices,
) -> io::Result<Option<Stored>> {
  let directory = root.join(id);
  let directory_metadata = filesystem::link_metadata(&directory).run(services.files())?;

  match DirectoryKind::from(directory_metadata.is_dir()) {
    DirectoryKind::Directory => {}
    DirectoryKind::Other => return Ok(None),
  }

  let details = match Details::read(&directory, services) {
    Ok(details) => details,
    Err(fault) => {
      let Ok(id_text) = id.as_str();
      console_core_logging::debug!("reading download metadata for {id_text}: {fault}");

      Details::default()
    }
  };

  let found = stored_file(&directory, details.name.as_deref(), services.files())?;
  Ok(found.map(
    |DownloadFile {
       filename,
       path,
       metadata,
     }| {
      let saved_at = details.saved_at.or_else(|| match metadata.modified() {
        Ok(modified) => {
          let Ok(seconds) = unix_seconds(modified);
          seconds
        }
        Err(fault) => {
          let Ok(id_text) = id.as_str();
          console_core_logging::debug!("reading modification time for {id_text}: {fault}");

          None
        }
      });

      Stored {
        filename,
        saved_at,
        site: details.site,
        path,
      }
    },
  ))
}

struct DownloadFile {
  filename: OsString,
  metadata: Metadata,
  path: PathBuf,
}

struct MetadataName<'a>(&'a str);

impl AsRef<Path> for MetadataName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

enum LocatedFile {
  NotFound,
  One(filesystem::DirectoryEntry),
}

fn stored_file(
  directory: &Path,
  known_name: Option<&str>,
  files: &mut impl filesystem::FileSystem,
) -> io::Result<Option<DownloadFile>> {
  let Ok(validated) = stored_file_validated(known_name);

  match validated {
    Some(name) => {
      let path = directory.join(&name);

      match filesystem::link_metadata(&path).run(files) {
        Ok(metadata) => match RegularFile::from(metadata.is_file()) {
          RegularFile::Regular => {
            return Ok(Some(DownloadFile {
              filename: OsString::from(name.0),
              metadata,
              path,
            }));
          }
          RegularFile::Other => {}
        },
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
          ::core::cmp::Ordering::Equal => {}
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
        },
      }
    }
    None => {}
  }

  let mut only = LocatedFile::NotFound;
  let dir = filesystem::read_directory(directory).run(files)?;

  for result in dir {
    let entry = result?;

    match entry.file_name().as_encoded_bytes().first() {
      Some(b'.') => continue,
      Some(_) | None => {}
    }

    let file_type = entry.file_type()?;

    match RegularFile::from(file_type.is_file()) {
      RegularFile::Regular => {}
      RegularFile::Other => continue,
    }

    only = match only {
      LocatedFile::NotFound => LocatedFile::One(entry),
      LocatedFile::One(_already_found) => return Ok(None),
    };
  }

  match only {
    LocatedFile::One(entry) => {
      let metadata = entry.metadata()?;

      Ok(Some(DownloadFile {
        filename: entry.file_name(),
        metadata,
        path: entry.path(),
      }))
    }
    LocatedFile::NotFound => Ok(None),
  }
}

fn stored_file_validated(
  known_name: Option<&str>,
) -> core::result::Result<Option<MetadataName<'_>>, Never> {
  Ok(
    known_name
      .reject(|name| name.is_empty())
      .reject(|name| name.starts_with('.'))
      .reject(|name| name.contains(['/', '\0']))
      .map(MetadataName),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn locate<'location, Dependency: DownloadServices>(
  root: &'location Path,
  id: &'location Id,
) -> impl Effect<PathBuf, io::Error, Dependency> + 'location {
  move |services: &mut Dependency| {
    let found = stored(root, id).run(services)?;
    let item = found.ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::NotFound,
        "Download has moved or been removed",
      )
    })?;
    Ok(item.path)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn trash_target<'location, Dependency: DownloadServices>(
  root: &'location Path,
  id: &'location Id,
) -> impl Effect<PathBuf, io::Error, Dependency> + 'location {
  move |services: &mut Dependency| choose_trash_target(root, id, services)
}

enum SelectedFile {
  NotFound,
  Found,
}

fn choose_trash_target(
  root: &Path,
  id: &Id,
  services: &mut impl DownloadServices,
) -> io::Result<PathBuf> {
  let file = locate(root, id).run(services)?;
  let directory = root.join(id);

  let mut found = SelectedFile::NotFound;
  let dir = filesystem::read_directory(&directory).run(services.files())?;

  for entry in dir {
    let entry_2 = entry?;
    let name = entry_2.file_name();

    match (
      Equality::from(Some(name.as_os_str()) == file.file_name()),
      Equality::from(name == DETAILS),
    ) {
      (Equality::Equal, _) => {
        let file_type = entry_2.file_type()?;

        match RegularFile::from(file_type.is_file()) {
          RegularFile::Regular => found = SelectedFile::Found,
          RegularFile::Other => break,
        }
      }
      (Equality::Unequal, Equality::Equal) => {
        let file_type = entry_2.file_type()?;

        match RegularFile::from(file_type.is_file()) {
          RegularFile::Regular => {}
          RegularFile::Other => return Ok(file),
        }
      }
      (Equality::Unequal, Equality::Unequal) => return Ok(file),
    }
  }

  match found {
    SelectedFile::Found => Ok(directory),
    SelectedFile::NotFound => Err(io::Error::new(
      io::ErrorKind::NotFound,
      "Download has moved or been removed",
    )),
  }
}

fn unix_seconds(time: SystemTime) -> Result<Option<i64>, Never> {
  Ok(match time.duration_since(UNIX_EPOCH) {
    Ok(after) => i64::try_from(after.as_secs()).map_or_else(|_outside_integer_range| None, Some),
    Err(before) => {
      let span = before.duration();

      match i64::try_from(span.as_secs()) {
        Ok(seconds) => seconds
          .checked_neg()
          .and_then(|whole| whole.checked_sub(i64::from(span.subsec_nanos() != 0))),
        Err(_outside_integer_range) => None,
      }
    }
  })
}

fn write_details(
  directory: &Path,
  name: &Name,
  site: Option<&str>,
  completed_at: SystemTime,
  files: &mut impl Writer,
) -> io::Result<()> {
  let Ok(filename) = name.as_str();
  let Ok(saved_at) = unix_seconds(completed_at);
  let data = serde_json::to_vec(&serde_json::json!({
    "name": filename,
    "site": site,
    "saved_at": saved_at,
  }))?;
  let path = directory.join(DETAILS);

  console_core_atomic_writes::whole_without_overwriting(&path, &data)
    .run(files)
    .map_err(io::Error::other)
}

#[must_use = "this effect does nothing until it is run"]
pub fn publish<'download, Dependency: DownloadServices>(
  staging: &'download Path,
  id: &'download Id,
  name: &'download Name,
  site: Option<&'download str>,
  completed_at: SystemTime,
) -> impl Effect<(), io::Error, Dependency> + 'download {
  move |services: &mut Dependency| {
    publish_download(staging, id, name, site, completed_at, services)
  }
}

fn copy_download(
  source: File,
  metadata: &std::fs::Metadata,
  destination: &Path,
  files: &mut impl filesystem::FileSystem,
) -> io::Result<()> {
  use std::io::Read;
  use std::os::unix::fs::OpenOptionsExt;
  let mut options = File::options();
  #[cfg_attr(
    dylint_lib = "explicit040_no_torn_write",
    expect(
      explicit040_no_torn_write,
      reason = "This exclusively created file stays in a private staging directory until the synced directory is atomically renamed."
    )
  )]
  options.create_new(true).write(true).mode(0o600);
  let mut output = filesystem::open(destination, &options).run(files)?;
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "The local file length bounds a streaming copy with a fixed memory footprint"
    )
  )]
  let copied = io::copy(&mut source.take(metadata.len()), &mut output)?;
  (copied == metadata.len())
    .then_some(())
    .ok_or(io::ErrorKind::UnexpectedEof)?;
  filesystem::sync_file().run(&mut &output)
}

fn publish_download(
  staging: &Path,
  id: &Id,
  name: &Name,
  site: Option<&str>,
  completed_at: SystemTime,
  services: &mut impl DownloadServices,
) -> io::Result<()> {
  let root = staging
    .parent()
    .and_then(Path::parent)
    .ok_or_else(|| io::Error::other("the Downloads folder is unavailable"))?;
  let source = staging.join(id);
  let file = services.open_without_following_links(&source)?;

  let metadata = publish_download_metadata(&file)?;

  let completed = Staging::stage(root, services)?;
  copy_download(file, &metadata, &completed.0.join(name), services.files())?;
  filesystem::remove_file(&source).run(services.files())?;

  match write_details(&completed.0, name, site, completed_at, services.files()) {
    Ok(()) => {}
    Err(fault) => {
      let Ok(id_text) = id.as_str();
      console_core_logging::warn!("could not store download metadata for {id_text}: {fault}");

      let directory = filesystem::open_read_only(&completed.0).run(services.files())?;

      filesystem::sync_file().run(&mut &directory)?;
    }
  }

  services.rename_without_replacing(&completed.0, &root.join(id))?;
  let Ok(()) = completed.0.moved();
  let directory = filesystem::open_read_only(root).run(services.files())?;

  filesystem::sync_file().run(&mut &directory)
}

fn publish_download_metadata(file: &File) -> io::Result<Metadata> {
  let metadata = console_core_atomic_writes::run_shared(
    console_core_atomic_writes::filesystem::file_metadata(),
    file,
  )?;

  match RegularFile::from(metadata.is_file()) {
    RegularFile::Regular => {}
    RegularFile::Other => {
      return Err(io::Error::other("Chromium download data is not a file"));
    }
  }

  Ok(metadata)
}

enum DirectoryKind {
  Directory,
  Other,
}

impl ::core::convert::From<bool> for DirectoryKind {
  fn from(directory: bool) -> Self {
    match directory {
      true => Self::Directory,
      false => Self::Other,
    }
  }
}

enum RegularFile {
  Regular,
  Other,
}

impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn fixture(path: &Path, bytes: &[u8]) -> io::Result<()> {
    LocalFiles::run(console_core_atomic_writes::whole_without_overwriting(
      path, bytes,
    ))
    .map_err(io::Error::other)
  }

  #[test]
  fn trash_keeps_the_download_bundle_together_and_leaves_unrelated_files_alone() -> io::Result<()>
  {
    let root = LocalTemporaryDirectories::run(Staging::temporary("download-trash-target"))?;
    let id = Id::parse("456789ab-cdef-4567-abcd-0123456789ab").map_err(io::Error::other)?;
    let directory = root.0.join(&id);
    let file = prepare_file(&root, &id, directory)?;
    let individual = LocalDownloads::run(trash_target(&root.0, &id))?;
    assert_eq!(individual, file);
    Ok(())
  }

  #[cfg(test)]
  fn prepare_file(root: &Staging, id: &Id, directory: PathBuf) -> io::Result<PathBuf> {
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(&directory),
    )?;
    let Ok(name) = Name::suggested("report.txt");
    let file = directory.join(&name);
    fixture(&file, b"report")?;
    write_details(
      &directory,
      &name,
      Some("example.org"),
      UNIX_EPOCH,
      &mut LocalFiles,
    )?;
    let bundled = LocalDownloads::run(trash_target(&root.0, id))?;
    assert_eq!(bundled, directory);

    fixture(&directory.join("personal notes.txt"), b"keep")?;
    Ok(file)
  }

  #[test]
  fn the_source_site_keeps_the_host_without_credentials_or_url_parameters() {
    for (url, host) in [
      (
        "https://user:secret@example.org:443/download?q=token#part",
        Some("example.org"),
      ),
      (
        "blob:https://downloads.example.org/id",
        Some("downloads.example.org"),
      ),
      ("http://[::1]:4500/download", Some("::1")),
      ("https://[2001:db8::1]/file", Some("2001:db8::1")),
      ("https://[bad:address]/file", None),
      ("https://[::1]example.org/file", None),
      ("https://[::1]:65536/file", None),
      ("https://[::1]:+80/file", None),
      ("http://[::ffff:192.0.2.1]:80/", Some("::ffff:192.0.2.1")),
      ("file:///home/me/file.txt", None),
      ("data:text/plain,hello", None),
    ] {
      assert_eq!(source_site(url), Ok(host));
    }
  }

  #[test]
  fn site_names_cannot_choose_a_path_or_hide_the_download() {
    for (suggested, expected) in [
      ("../report.txt", "report.txt"),
      ("folder\\report.txt", "report.txt"),
      ("..", "download"),
      (".hidden", "hidden"),
      ("bad\u{202e}\n.txt", "bad__.txt"),
    ] {
      let Ok(name) = Name::suggested(suggested);
      assert_eq!(name.as_str(), Ok(expected));
    }

    let Ok(name) = Name::suggested(&"é".repeat(150));
    let Ok(name_text) = name.as_str();
    assert_eq!(name_text.len(), 240);
    assert!(matches!(Id::parse("../outside"), Err(InvalidId)));
  }

  #[test]
  fn an_invalid_metadata_name_uses_the_single_file_in_the_bundle() -> io::Result<()> {
    let root = LocalTemporaryDirectories::run(Staging::temporary("download-metadata-file"))?;
    let id = Id::parse("456789ab-cdef-4567-abcd-0123456789ab").map_err(io::Error::other)?;
    let directory = root.as_ref().join(&id);
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(&directory),
    )?;
    let file = check_fixture(&root, &directory)?;

    let located = LocalDownloads::run(locate(root.as_ref(), &id))?;
    assert_eq!(located, file);

    Ok(())
  }

  #[cfg(test)]
  fn check_fixture(root: &Staging, directory: &PathBuf) -> io::Result<PathBuf> {
    fixture(&root.as_ref().join("outside.txt"), b"outside")?;
    let file = directory.join("report.txt");
    fixture(&file, b"report")?;
    fixture(&directory.join(DETAILS), br#"{"name":"../outside.txt"}"#)?;
    Ok(file)
  }

  #[test]
  fn metadata_keeps_the_existing_fields_and_rejects_other_shapes() -> io::Result<()> {
    let details = Details::decode(br#"{"name":"notes.txt","site":null,"saved_at":12}"#)?;
    assert_eq!(details.name.as_deref(), Some("notes.txt"));
    assert_eq!(details.site, None);
    assert_eq!(details.saved_at, Some(12));

    for invalid in [
      br#"{"name":10}"#.as_slice(),
      br#"{"saved_at":"12"}"#.as_slice(),
      br#"{"extra":true}"#.as_slice(),
    ] {
      let decoded = Details::decode(invalid);
      assert!(matches!(decoded, Err(fault) if fault.kind() == io::ErrorKind::InvalidData));
    }

    Ok(())
  }

  #[test]
  fn publishing_a_known_id_twice_preserves_the_first_file() -> io::Result<()> {
    let root = LocalTemporaryDirectories::run(Staging::temporary("browser-downloads-test"))?;
    let staging = LocalDownloads::run(Staging::new(&root.0))?;
    let id = Id::parse("456789ab-cdef-4567-abcd-0123456789ab").map_err(io::Error::other)?;
    let Ok(name) = Name::suggested("report.txt");
    let source = staging.0.join(&id);
    assert!(matches!(
      LocalDownloads::run(publish(&staging.0, &id, &name, None, UNIX_EPOCH)),
      Err(fault) if fault.kind() == io::ErrorKind::NotFound
    ));
    let published = root.0.join(&id);
    assert!(matches!(
      LocalFiles::run(filesystem::link_metadata(&published)),
      Err(fault) if fault.kind() == io::ErrorKind::NotFound
    ));

    publish_then_mutate(&staging, &id, &name)?;
    fixture(&source, b"second")?;
    assert!(matches!(
      LocalDownloads::run(publish(&staging.0, &id, &name, None, UNIX_EPOCH)),
      Err(fault) if fault.kind() == io::ErrorKind::AlreadyExists
    ));
    assert_original(&published, &name)
  }

  fn assert_original(published: &Path, name: &Name) -> io::Result<()> {
    let read = LocalFiles::run(filesystem::read(published.join(name)))?;
    assert_eq!(read, b"first");
    let mode = LocalFiles::run(filesystem::link_metadata(published.join(name)))?;
    assert_eq!(std::os::unix::fs::MetadataExt::mode(&mode) & 0o177, 0);
    let metadata =
      LocalDownloads::run(|services: &mut LocalDownloads| Details::read(published, services))?;
    assert_eq!(metadata.site.as_deref(), Some("example.org"));
    assert_eq!(metadata.name.as_deref(), Some("report.txt"));
    assert_eq!(metadata.saved_at, Some(0));
    Ok(())
  }

  fn publish_then_mutate(staging: &Staging, id: &Id, name: &Name) -> io::Result<()> {
    let source = staging.0.join(id);
    fixture(&source, b"first")?;
    #[cfg_attr(
      dylint_lib = "explicit040_no_torn_write",
      expect(
        explicit040_no_torn_write,
        reason = "This test deliberately retains a writable handle to the original inode to check that later writes cannot affect the published copy."
      )
    )]
    let mut held = LocalFiles::run(filesystem::open(&source, File::options().write(true)))?;
    LocalDownloads::run(publish(
      &staging.0,
      id,
      name,
      Some("example.org"),
      UNIX_EPOCH,
    ))?;
    std::io::Write::write_all(&mut held, b"after")?;
    Ok(())
  }
}
