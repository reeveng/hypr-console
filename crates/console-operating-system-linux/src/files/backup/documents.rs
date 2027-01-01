//! Each managed save has a durable draft, a checked base and an atomic
//! publication. Keep the preimage before replacement. Replaying a draft
//! already installed only retires the pending record.
use super::*;
use console_network_hypertext_transfer_client::{Method, Request};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

const HISTORY: &str = ".local/share/console/document-history";
const PENDING: &str = "pending";
const EXCHANGE: &str = "exchange";
const PIN: &str = "offline";
const PERSONAL: &[&str] = &[
  "Documents",
  "Notes",
  "Desktop",
  "Downloads",
  "Music",
  "Pictures",
  "Videos",
];
pub const DOCUMENT_LIMIT: u32 = 64 * 1024 * 1024;

pub(super) fn hex(bytes: &[u8]) -> String {
  bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn key(bytes: &[u8]) -> String {
  let Ok(hash) = sha256::of(bytes);
  hex(&hash)
}

pub(super) fn bytes(mut file: File, max: u64) -> io::Result<Vec<u8>> {
  let length = regular(&file, max)?;
  let size = usize::try_from(length).map_err(|_| LIMIT)?;
  let mut data = vec![0; size];
  file.read_exact(&mut data)?;
  let end = file.read(&mut [0])?;
  (end == 0).then_some(data).ok_or_else(|| INVALID.into())
}

pub(super) fn atomic(
  directory: &Directory,
  name: &Path,
  data: &[u8],
  placement: Placement,
) -> io::Result<()> {
  let stage = random_name()?;
  let mut file = directory.create(&stage)?;
  let owner = transactions::file_identity(&file)?;
  let result = (|| {
    file.write_all(data)?;
    run_shared(filesystem::sync_file(), &file)?;
    let size = u64::try_from(data.len()).map_err(|_| LIMIT)?;
    let reopened = directory.read(&stage)?;
    same_entry(&reopened, &file)?;
    let checked = bytes(reopened, size)?;
    (checked == data).then_some(()).ok_or(INVALID)?;
    directory.place(&stage, directory, name, placement)
  })();
  match result {
    Ok(()) => Ok(()),
    Err(failure) => {
      cleanup(directory, &stage, &owner)?;
      Err(failure)
    }
  }
}

fn read_version(history: &Directory, version: &str) -> io::Result<Vec<u8>> {
  (version.len() == 64 && version.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(())
    .ok_or(INVALID)?;
  let file = history.read(Path::new(version))?;
  let data = bytes(file, u64::from(DOCUMENT_LIMIT))?;
  (key(&data) == version)
    .then_some(data)
    .ok_or_else(|| INVALID.into())
}

fn remember(history: &Directory, data: &[u8]) -> io::Result<String> {
  let version = key(data);
  match read_version(history, &version) {
    Ok(existing) => (existing == data).then_some(()).ok_or(INVALID)?,
    Err(error) if error.kind() == io::ErrorKind::NotFound => {
      atomic(history, Path::new(&version), data, Placement::Vacant)?
    }
    Err(error) => return Err(error),
  }
  Ok(version)
}

#[doc = "After interruption, only retire a copy protected by the checkpoint or its saved base."]
fn recover_exchange(
  history: &Directory,
  path: &Path,
  base: &[u8],
  edit: &[u8],
) -> io::Result<()> {
  let slot = Path::new(EXCHANGE);
  let file = match history.read(slot) {
    Ok(file) => file,
    Err(fault) => match fault.kind() {
      io::ErrorKind::NotFound => return Ok(()),
      _ => return Err(fault),
    },
  };
  let owner = transactions::file_identity(&file)?;
  let saved = bytes(file, u64::from(DOCUMENT_LIMIT))?;

  match saved == edit || key(&saved).as_bytes() == base {
    true => cleanup(history, slot, &owner),
    false => {
      let folder = key(path.as_os_str().as_bytes());
      Err(io::Error::other(format!(
        "draft retained, recover the concurrent edit from {HISTORY}/{folder}/{EXCHANGE}"
      )))
    }
  }
}

#[doc = "Validate the actual displaced file. Exchange again on conflict so a third writer also retains a name."]
fn publish_edit(
  history: &Directory,
  directory: &Directory,
  name: &Path,
  current: &[u8],
  edit: &[u8],
  exchange: impl FnOnce(&Directory, &Path, &Directory, &Path) -> io::Result<()>,
) -> io::Result<()> {
  let slot = Path::new(EXCHANGE);
  atomic(history, slot, edit, Placement::Vacant)?;
  let staged = history.read(slot)?;
  let original = directory.read(name)?;
  let reader = original.try_clone()?;
  check_contents(reader, current)?;
  exchange(history, slot, directory, name)?;

  match check_publication(history, slot, &original, current) {
    Ok(owner) => cleanup(history, slot, &owner),
    Err(conflict) => {
      check_publication(directory, name, &staged, edit)?;
      history.place(slot, directory, name, Placement::Exchange)?;
      let owner = check_publication(history, slot, &staged, edit)?;
      cleanup(history, slot, &owner)?;
      Err(conflict)
    }
  }
}

fn check_publication(
  directory: &Directory,
  name: &Path,
  expected: &File,
  contents: &[u8],
) -> io::Result<EntryIdentity> {
  let file = directory.read(name)?;
  same_entry(&file, expected).map_err(|_| io::Error::other("file replaced, draft retained"))?;
  check_contents(file, contents)?;
  transactions::file_identity(expected)
}

fn check_contents(file: File, expected: &[u8]) -> io::Result<()> {
  let data = bytes(file, u64::from(DOCUMENT_LIMIT))?;
  (data == expected)
    .then_some(())
    .ok_or_else(|| io::Error::other("concurrent edit, draft retained"))
}

impl Environment {
  fn history(&self, path: &Path) -> io::Result<Directory> {
    home::allowed(path, PERSONAL)?;
    let directory = Path::new(HISTORY).join(key(path.as_os_str().as_bytes()));
    self.home.ensure(&directory)
  }

  pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
    home::allowed(path, PERSONAL)?;
    let file = self.home.read(path)?;
    bytes(file, u64::from(DOCUMENT_LIMIT))
  }

  pub fn download(
    &self,
    transport: &mut impl console_network_hypertext_transfer_client::Transport<Error = io::Error>,
    origin: &str,
    target: &str,
    path: &Path,
  ) -> io::Result<String> {
    home::allowed(path, PERSONAL)?;
    let request = Request {
      method: Method::Get,
      origin,
      target,
      authorization: None,
      content_type: "",
      body: &[],
      response_limit: DOCUMENT_LIMIT,
    };
    request
      .validate()
      .map_err(|_| io::ErrorKind::InvalidInput)?;
    let response = request.run(transport)?;
    let size = u32::try_from(response.body.len()).map_err(|_| LIMIT)?;
    (size <= DOCUMENT_LIMIT).then_some(()).ok_or(LIMIT)?;
    if response.status != 200 {
      return Err(io::Error::other(format!(
        "download returned HTTP {}",
        response.status
      )));
    }
    let (parent, name) = split(path)?;
    let directory = self.home.ensure(parent)?;
    let history = self.history(path)?;
    let version = remember(&history, &response.body)?;
    atomic(&directory, name, &response.body, Placement::Vacant)?;
    Ok(version)
  }

  #[doc = "Durable interruption boundary. Another pending edit is never discarded."]
  pub fn checkpoint(&self, path: &Path, base: &str, data: &[u8]) -> io::Result<()> {
    let size = u32::try_from(data.len()).map_err(|_| LIMIT)?;
    (size <= DOCUMENT_LIMIT).then_some(()).ok_or(LIMIT)?;
    let current = self.read(path)?;
    (key(&current) == base)
      .then_some(())
      .ok_or_else(|| io::Error::other("stale edit"))?;
    let history = self.history(path)?;
    let _version = remember(&history, &current)?;
    write_generation(&history, Path::new(PENDING), |output| {
      output.write_all(base.as_bytes())?;
      output.write_all(data)
    })?;
    Ok(())
  }

  pub fn resume(&self, path: &Path) -> io::Result<String> {
    self.resume_with(path, |history, slot, directory, name| {
      history.place(slot, directory, name, Placement::Exchange)
    })
  }

  pub(super) fn resume_with(
    &self,
    path: &Path,
    exchange: impl FnOnce(&Directory, &Path, &Directory, &Path) -> io::Result<()>,
  ) -> io::Result<String> {
    let history = self.history(path)?;
    let mut pending = Archive::checked(history.read(Path::new(PENDING))?)?;
    let _bounded = regular(&pending.0, u64::from(DOCUMENT_LIMIT) + 96)?;
    let receipt = pending.verify()?;
    (receipt.bytes <= u64::from(DOCUMENT_LIMIT) + 64)
      .then_some(())
      .ok_or(LIMIT)?;
    let size = usize::try_from(receipt.bytes).map_err(|_| LIMIT)?;
    let mut draft = vec![0; size];
    pending.load(receipt, &mut draft)?;
    let (base, edit) = draft.split_at_checked(64).ok_or(INVALID)?;
    recover_exchange(&history, path, base, edit)?;
    let current = self.read(path)?;
    if current != edit {
      (key(&current).as_bytes() == base)
        .then_some(())
        .ok_or_else(|| io::Error::other("base changed, draft retained"))?;
      let (parent, name) = split(path)?;
      let directory = self.home.directory(parent)?;
      // Allocate the immutable revision before replacing the only live copy.
      // A refused write still leaves the edit available in the recovery slot.
      let _version = remember(&history, edit)?;
      publish_edit(&history, &directory, name, &current, edit, exchange)?;
    }
    let reopened = self.read(path)?;
    (reopened == edit).then_some(()).ok_or(INVALID)?;
    let (parent, _) = split(path)?;
    let directory = self.home.directory(parent)?;
    run_shared(filesystem::sync_file(), directory.handle())?;
    history.remove(Path::new(PENDING))?;
    Ok(key(edit))
  }

  pub fn save(&self, path: &Path, base: &str, data: &[u8]) -> io::Result<String> {
    self.checkpoint(path, base, data)?;
    self.resume(path)
  }

  pub fn version(&self, path: &Path) -> io::Result<String> {
    let data = self.read(path)?;
    remember(&self.history(path)?, &data)
  }

  pub fn versions(
    &self,
    path: &Path,
    mut visit: impl FnMut(&str) -> io::Result<()>,
  ) -> io::Result<()> {
    let history = self.history(path)?;
    let mut remaining = 100_000_u32;
    selection::entries(history.handle(), |name| {
      remaining = remaining.checked_sub(1).ok_or(LIMIT)?;
      if let Some(text) = name.to_str()
        && text.len() == 64
        && text.bytes().all(|b| b.is_ascii_hexdigit())
      {
        visit(text)?;
      }
      Ok(())
    })
  }

  pub fn revert(&self, path: &Path, version: &str) -> io::Result<String> {
    let history = self.history(path)?;
    let data = read_version(&history, version)?;
    match self.read(path) {
      Ok(current) => self.save(path, &key(&current), &data),
      Err(error) if error.kind() == io::ErrorKind::NotFound => {
        let (parent, leaf) = split(path)?;
        let directory = self.home.ensure(parent)?;
        atomic(&directory, leaf, &data, Placement::Vacant)?;
        Ok(version.to_owned())
      }
      Err(error) => Err(error),
    }
  }

  pub fn pin(&self, path: &Path) -> io::Result<String> {
    let version = self.version(path)?;
    let history = self.history(path)?;
    atomic(
      &history,
      Path::new(PIN),
      version.as_bytes(),
      Placement::Replace,
    )?;
    Ok(version)
  }

  pub fn unpin(&self, path: &Path) -> io::Result<()> {
    self.history(path)?.remove(Path::new(PIN))
  }

  pub fn offline(&self, path: &Path) -> io::Result<Vec<u8>> {
    let history = self.history(path)?;
    let pinned = bytes(history.read(Path::new(PIN))?, 64)?;
    let version = std::str::from_utf8(&pinned).map_err(|_| INVALID)?;
    read_version(&history, version)
  }

  #[doc = "Capture external editors at timer boundaries. Abort on unreadable files."]
  pub fn scan(&self) -> io::Result<()> {
    self.walk(&["Documents", "Notes"], |path, file| {
      let info = run_shared(filesystem::file_metadata(), file)?;
      if info.is_file() && info.len() <= u64::from(DOCUMENT_LIMIT) {
        let _version = self.version(path)?;
      }
      Ok(())
    })?;
    Ok(())
  }

  #[doc = "Standard home Trash. Metadata is durable before moving the payload."]
  pub fn trash(&self, path: &Path) -> io::Result<PathBuf> {
    home::allowed(path, PERSONAL)?;
    let (parent, leaf) = split(path)?;
    let source = self.home.directory(parent)?;
    let _size = regular(&source.read(leaf)?, MAX_BYTES)?;
    let files = self.home.ensure(Path::new(".local/share/Trash/files"))?;
    let info = self.home.ensure(Path::new(".local/share/Trash/info"))?;
    let date =
      crate::calendar::formatted("%Y-%m-%dT%H:%M:%S").run(&mut crate::calendar::Local)?;
    let encode = |name: &Path| -> String {
      name
        .as_os_str()
        .as_bytes()
        .iter()
        .map(|byte| format!("%{byte:02X}"))
        .collect()
    };
    let encoded = encode(&self.path.join(path));
    let relative = encode(path);
    let record = format!(
      "[Trash Info]\nPath={encoded}\nDeletionDate={}\nX-Console-RelativePath={relative}\n",
      date.trim()
    );
    let mut random = [0; 16];
    SystemRandomness.fill(&mut random)?;
    let id = PathBuf::from(hex(&random));
    let entry = id.with_extension("trashinfo");
    atomic(&info, &entry, record.as_bytes(), Placement::Vacant)?;
    source.place(leaf, &files, &id, Placement::Vacant)?;
    Ok(id)
  }

  pub fn untrash(&self, id: &Path) -> io::Result<PathBuf> {
    let _leaf = selection::Name::checked(id.as_os_str())?;
    let mut name = id.as_os_str().to_owned();
    name.push(".trashinfo");
    let entry = Path::new(&name);
    let info = self.home.directory(Path::new(".local/share/Trash/info"))?;
    let files = self.home.directory(Path::new(".local/share/Trash/files"))?;
    let record = info.read(entry)?;
    let data = bytes(record, 32768)?;
    let mut lines = data.split(|b| *b == b'\n');
    (lines.next() == Some(b"[Trash Info]"))
      .then_some(())
      .ok_or(INVALID)?;
    let encoded = lines
      .find_map(|line| line.strip_prefix(b"Path="))
      .ok_or(INVALID)?;
    let Ok(decoded) = console_core_percent_decoding::decoded(encoded);
    let absolute = Path::new(OsStr::from_bytes(&decoded));
    let relocated;
    let path = match absolute.strip_prefix(&self.path) {
      Ok(original) => original,
      Err(_) => {
        let relative = lines
          .find_map(|line| line.strip_prefix(b"X-Console-RelativePath="))
          .ok_or(io::ErrorKind::PermissionDenied)?;
        let Ok(value) = console_core_percent_decoding::decoded(relative);
        relocated = value;
        Path::new(OsStr::from_bytes(&relocated))
      }
    };
    home::allowed(path, PERSONAL)?;
    let _size = regular(&files.read(id)?, MAX_BYTES)?;
    let (parent, leaf) = split(path)?;
    let directory = self.home.ensure(parent)?;
    files.place(id, &directory, leaf, Placement::Vacant)?;
    info.remove(entry)?;
    Ok(path.to_owned())
  }
}
