//! The registry covers every byte except the private slots defined by this
//! generation. Preserve legacy anonymous identifiers and never mix seats.
use super::*;
use console_core_atomic_writes::Effect;
use console_core_computer_concepts::Equality;
use console_core_number_conversion::{fixed_index, index, indices};
use std::ops::Range;

const LENGTH: u32 = 33 * 1024 * 1024;
pub(super) const SEAT: Range<u32> = 512..1024;
pub(super) const FORMAT: Range<u32> = 1024..1032;
pub(super) const PRIVATE: Range<u32> = 4096..8192;
pub(super) const FILES: Range<u32> = 12288..20480;
pub(super) const LAYOUT: &[u8; 8] = b"APPS0004";
pub(super) const SESSION: &str = "session.img";
pub(super) const BACKUP: &str = "previous.img";
const PENDING: &str = "initial-keys";
const KEYS: &str = "keys.txt";

pub(super) fn empty_image() -> std::result::Result<Vec<u8>, Never> {
  Ok(vec![0; const { 33 * 1024 * 1024 }])
}

pub(super) fn put(data: &mut [u8], offset: u32, bytes: &[u8]) -> Result<()> {
  let Ok(start) = index(offset);
  let mut dest = data
    .get_mut(start..)
    .and_then(|tail| tail.get_mut(..bytes.len()))
    .ok_or("short disk record")?;
  dest.write_all(bytes)?;
  Ok(())
}

fn signed(body: &[u8]) -> Result<[u8; 512]> {
  let mut sector = [0; 512];
  let (payload, checksum) = sector.split_last_chunk_mut::<32>().ok_or("short sector")?;
  put(payload, 0, body)?;
  *checksum = <[u8; 32]>::from(Sha256::digest(payload));
  Ok(sector)
}

pub(super) fn record(sequence: u64, value: &[u8]) -> Result<[u8; 512]> {
  let length = u16::try_from(value.len())?;
  signed(
    &[
      b"CONF-001".as_slice(),
      &sequence.to_le_bytes(),
      &length.to_le_bytes(),
      value,
    ]
    .concat(),
  )
}

pub(super) fn public() -> Result<[u8; 512]> {
  signed(b"SEAT0001")
}

pub(super) fn verifiers(pair: &[u8]) -> Result<[u8; 512]> {
  let mut keys = pair.split(|b| *b == b'\n');

  let (a, b) = match (keys.next(), keys.next(), keys.next(), keys.next()) {
    (Some(a), Some(b), Some([]), None) => (a, b),
    _ => return Err(Failure::from("incomplete pending keys")),
  };
  let invalid = "expected two distinct hexadecimal keys";
  (a != b).then_some(()).ok_or(invalid)?;

  for key in [a, b] {
    (key.len() == 32).then_some(()).ok_or(invalid)?;
    key
      .iter()
      .all(|v| b"0123456789abcdef".contains(v))
      .then_some(())
      .ok_or(invalid)?;
  }

  let first = Sha256::digest(a);
  let second = Sha256::digest(b);
  signed(&[b"SEAT0001".as_slice(), &first, &second].concat())
}

fn end(data: &[u8]) -> std::result::Result<u32, Never> {
  let Ok(format) = indices(FORMAT);
  Ok(match data.get(format) {
    Some(b"APPS0001") => 14336,
    Some(b"APPS0002") => 16384,
    Some(b"APPS0003") => 18432,
    Some(b"APPS0004") => FILES.end,
    Some(_) | None => FILES.start,
  })
}

pub(super) fn identity(data: &[u8]) -> Result<[u8; 512]> {
  let Ok(range) = indices(SEAT);
  let bytes = data.get(range).ok_or("missing seat")?;
  let sector: [u8; 512] = bytes.try_into()?;

  match Equality::from(sector == [0; 512]) {
    Equality::Equal => public(),
    Equality::Unequal => Ok(sector),
  }
}

pub(super) fn identifier(data: &[u8]) -> Result<String> {
  let Ok(length) = index(LENGTH);
  (data.len() == length)
    .then_some(())
    .ok_or("wrong disk layout")?;
  data
    .starts_with(b"CONSOLE1")
    .then_some(())
    .ok_or("wrong disk layout")?;
  let seat = identity(data)?;
  let anonymous = public()?;
  let home_end = match Equality::from(seat == anonymous) {
    Equality::Equal => 6144,
    Equality::Unequal => PRIVATE.end,
  };
  let Ok(files_end) = end(data);
  let mut hash = Sha256::new();

  for part in [0..PRIVATE.start, home_end..FILES.start, files_end..LENGTH] {
    let Ok(range) = indices(part);
    let bytes = data.get(range).ok_or("short disk")?;
    hash.update(bytes);
  }

  let Ok(encoded) = hex(&hash.finalize());
  Ok(encoded)
}

fn blank(data: &[u8]) -> Result<()> {
  for range in [PRIVATE, FILES] {
    let Ok(area) = indices(range);
    let region = data.get(area).ok_or("short disk")?;
    region
      .iter()
      .all(|byte| *byte == 0)
      .then_some(())
      .ok_or("refusing to install a template with user data")?;
  }

  Ok(())
}

struct BuildId(String);

impl AsRef<Path> for BuildId {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn marker(registry: &Path, data: &[u8]) -> Result<PathBuf> {
  let id = identifier(data)?;
  Ok(registry.join(BuildId(id)))
}

pub(super) fn register(dir: &Path, data: &[u8]) -> Result<()> {
  blank(data)?;
  let registry = dir.join("builds");
  LocalFiles::run(filesystem::create_folders(&registry))?;
  let marker = marker(&registry, data)?;
  let registered = transactions::open_user_lock_file(&marker)?;
  sync(&registered)?;
  sync_directory(&registry)?;
  sync_directory(dir)?;
  Ok(())
}

pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
  let dir = match path.parent() {
    Some(parent) => match parent.as_os_str().len() {
      0 => Path::new("."),
      _ => parent,
    },
    None => Path::new("."),
  };
  let parent = LocalFiles::run(filesystem::open_read_only(dir))?;
  let name = path.file_name().ok_or("missing disk name")?;
  let file = transactions::open_nonblocking_read_at(parent, Path::new(name))?;
  let info = Effect::run(filesystem::file_metadata(), &mut &file)?;
  ((info.is_file(), info.len()) == (true, u64::from(LENGTH)))
    .then_some(())
    .ok_or_else(|| format!("invalid disk {}", path.display()))?;
  let Ok(mut data) = empty_image();
  Effect::run(filesystem::read_exact_at(0, &mut data), &mut &file)?;
  let registered = marker(&dir.join("builds"), &data)?;
  let registration = entry(&registered)?;

  match registration {
    Entry::Present(record) => record.is_file().then_some(data),
    Entry::Missing => None,
  }
  .ok_or_else(|| {
    Failure::from(format!(
      "damaged or unregistered disk {}. Preserve it for recovery.",
      path.display()
    ))
  })
}

pub(super) fn template(path: &Path) -> Result<Vec<u8>> {
  let data = read(path)?;
  blank(&data)?;
  let anonymous = public()?;
  let Ok(seat) = indices(SEAT);
  let Ok(format) = indices(FORMAT);
  let fields = (data.get(seat), data.get(format));
  (fields == (Some(anonymous.as_slice()), Some(LAYOUT.as_slice())))
    .then_some(data)
    .ok_or_else(|| Failure::from("expected a fresh anonymous distribution"))
}

pub(super) fn stage(path: &Path, data: &[u8]) -> Result<()> {
  let mut file = LocalFiles::run(filesystem::open_staged_copy(path))?;
  sparse(&mut file, data, &|_| {})
}

pub(super) fn sparse(file: &mut File, data: &[u8], checkpoint: &dyn Fn(&str)) -> Result<()> {
  console_core_atomic_writes::Effect::run(filesystem::set_file_length(0), &mut &*file)?;
  file.rewind()?;
  let zero = vec![0; 1_048_576];
  let distance = i64::try_from(zero.len())?;

  for (i, chunk) in data.chunks(zero.len().max(1)).enumerate() {
    match Equality::from(chunk == zero) {
      Equality::Equal => {
        file.seek(io::SeekFrom::Current(distance))?;
      }
      Equality::Unequal => file.write_all(chunk)?,
    }

    match i {
      0 => {
        checkpoint("staging");
      }
      _ => {}
    }
  }

  let length = u64::try_from(data.len())?;
  console_core_atomic_writes::Effect::run(filesystem::set_file_length(length), &mut &*file)?;
  Ok(())
}

pub(super) fn publish(path: &Path, data: &[u8], checkpoint: &dyn Fn(&str)) -> Result<()> {
  let dir = path.parent().ok_or("missing disk directory")?;
  temporary(dir, |stage| {
    let temp = stage.join("new.img");
    let mut file = LocalFiles::run(filesystem::create_stage(&temp))?;
    sparse(&mut file, data, checkpoint)?;
    sync(&file)?;
    verify_stage(&file, data)?;
    checkpoint("staged");
    LocalFiles::run(filesystem::rename(temp, path))?;
    sync_directory(dir)?;
    checkpoint("activated");
    Ok(())
  })
}

fn verify_stage(mut file: &File, data: &[u8]) -> Result<()> {
  let mut block = vec![0; 1_048_576];
  let mut offset = 0_u64;

  for expected in data.chunks(block.len().max(1)) {
    let actual = block.get_mut(..expected.len()).ok_or("bad read size")?;
    Effect::run(filesystem::read_exact_at(offset, actual), &mut file)?;
    (actual == expected)
      .then_some(())
      .ok_or("staged disk failed readback")?;
    let Ok(length) = fixed_index(expected.len());
    let next = offset.checked_add(length).ok_or("staged disk too large")?;
    offset = next;
  }

  let info = Effect::run(filesystem::file_metadata(), &mut file)?;
  (info.len() == offset)
    .then_some(())
    .ok_or_else(|| Failure::from("staged size changed"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
  Install,
  Update,
  Rollback,
}

pub(super) fn activate(
  dir: &Path,
  mut candidate: Vec<u8>,
  active: Option<&[u8]>,
  action: Action,
  checkpoint: &dyn Fn(&str),
) -> Result<()> {
  let disk = dir.join(SESSION);

  match (active, action) {
    (None, Action::Rollback) => {
      return Err(Failure::from("missing active disk. Preserve the backup."));
    }
    (None, _) => {
      require_absent(&disk, "session already exists")?;
      blank(&candidate)?;
    }
    (Some(_), Action::Install) => {
      return Err(Failure::from("refusing to overwrite an installed session"));
    }
    (Some(current), _) => {
      transfer(current, &mut candidate)?;

      match Equality::from(candidate == current) {
        Equality::Equal => return Ok(()),
        Equality::Unequal => {}
      }

      match action {
        Action::Install | Action::Update => publish(&dir.join(BACKUP), current, &|_| {})?,
        Action::Rollback => {}
      }
    }
  }

  publish(&disk, &candidate, checkpoint)
}

fn transfer(current: &[u8], candidate: &mut [u8]) -> Result<()> {
  let seat = identity(current)?;
  let target = identity(candidate)?;
  (seat == target)
    .then_some(())
    .ok_or("refusing to transfer homes between seats")?;
  let Ok(old) = end(current);
  let Ok(new) = end(candidate);
  let common = old.min(new);
  let Ok(discarded) = indices(common..old);
  let removed = current.get(discarded).ok_or("short disk")?;
  removed
    .iter()
    .all(|byte| *byte == 0)
    .then_some(())
    .ok_or("the selected system would discard private records")?;
  let Ok(home) = indices(PRIVATE);
  let private = current.get(home).ok_or("missing home")?;
  put(candidate, PRIVATE.start, private)?;
  let Ok(shared) = indices(FILES.start..common);
  let files = current.get(shared).ok_or("missing files")?;
  put(candidate, FILES.start, files)?;
  let Ok(extra) = indices(common..new);
  let slots = candidate.get_mut(extra).ok_or("missing slots")?;
  slots.fill(0);
  Ok(())
}

pub(super) fn interrupt(dir: &Path, phase: &str) -> Result<()> {
  let current = read(&dir.join(SESSION))?;
  let next = template(&dir.join("update.img"))?;
  activate(
    dir,
    next,
    Some(&current),
    Action::Update,
    &|at| match Equality::from(at == phase) {
      Equality::Equal => simulate_power_loss(),
      Equality::Unequal => {}
    },
  )
}

#[cfg_attr(
  dylint_lib = "explicit042_no_leaving_early",
  expect(
    explicit042_no_leaving_early,
    reason = "the interruption test must stop its disposable child without running cleanup at the selected publication boundary"
  )
)]
fn simulate_power_loss() -> ! {
  std::process::exit(73)
}

pub(super) fn provision(
  dir: &Path,
  image: &Path,
  seat: &[u8; 512],
  current: Option<&[u8]>,
) -> Result<()> {
  let first = seat.get(8..40).ok_or("missing first verifier")?;
  let second = seat.get(40..72).ok_or("missing second verifier")?;

  let invalid = "invalid two-account seat";
  (first != second).then_some(()).ok_or(invalid)?;
  [first, second]
    .iter()
    .all(|key| *key != [0; 32])
    .then_some(())
    .ok_or(invalid)?;
  let expected = signed(&[b"SEAT0001".as_slice(), first, second].concat())?;
  (expected == *seat).then_some(()).ok_or(invalid)?;

  let action = match current {
    Some(data) => {
      let installed = identity(data)?;
      (installed == *seat)
        .then_some(())
        .ok_or("refusing to reassign an installed seat")?;
      Action::Update
    }
    None => Action::Install,
  };
  let mut data = template(image)?;
  put(&mut data, SEAT.start, seat)?;
  register(dir, &data)?;
  activate(dir, data, current, action, &|_| {})
}

fn create_keys(dir: &Path) -> Result<()> {
  let reason = "preserve the existing account installation for recovery";
  require_absent(&dir.join("accounts.img"), reason)?;
  require_absent(&dir.join("builds"), reason)?;
  let mut secrets = [[0; 16]; 2];

  for key in &mut secrets {
    SystemRandomness.fill(key)?;
  }

  let [a, b] = secrets;
  let Ok(first) = hex(&a);
  let Ok(second) = hex(&b);
  let keys = format!("{first}\n{second}\n");
  LocalFiles::run(console_core_atomic_writes::create_private(
    &dir.join(PENDING),
    keys.as_bytes(),
  ))?;
  Ok(())
}

fn read_keys(dir: &Path) -> Result<[u8; 512]> {
  let parent = LocalFiles::run(filesystem::open_read_only(dir))?;
  let file = transactions::open_nonblocking_read_at(parent, Path::new(PENDING))?;
  let info = console_core_atomic_writes::Effect::run(filesystem::file_metadata(), &mut &file)?;
  let Ok(uid) = transactions::real_user_id();
  let facts = (
    info.is_file(),
    info.uid(),
    info.mode() & 0o077,
    info.nlink(),
    info.len(),
  );
  (facts == (true, uid, 0, 1, 66))
    .then_some(())
    .ok_or("unsafe pending keys")?;
  let keys = console_core_bounded_reads::run(file, console_core_bounded_reads::bytes(66))?;
  verifiers(&keys)
}

fn pending(dir: &Path) -> Result<[u8; 512]> {
  let reason = "missing or incomplete account disk. Preserve keys and images for recovery.";
  require_absent(&dir.join(KEYS), reason)?;
  require_absent(&dir.join(BACKUP), reason)?;
  let existing = entry(&dir.join(PENDING))?;

  match existing {
    Entry::Missing => create_keys(dir)?,
    Entry::Present(_) => {}
  }

  read_keys(dir)
}

pub(super) fn accounts(
  dir: &Path,
  image: &Path,
  current: Option<&[u8]>,
  checkpoint: &dyn Fn(&str),
) -> Result<()> {
  let pending_keys = entry(&dir.join(PENDING))?;

  match (current, pending_keys) {
    (Some(_), Entry::Missing) => return Ok(()),
    (Some(_), Entry::Present(_)) | (None, _) => {}
  }

  let seat = pending(dir)?;
  checkpoint("keys");

  match current {
    None => {
      provision(dir, image, &seat, None)?;
      checkpoint("disk");
    }
    Some(data) => {
      let installed = identity(data)?;
      (installed == seat)
        .then_some(())
        .ok_or("pending keys do not belong to this disk")?;
    }
  }

  LocalFiles::run(filesystem::rename(dir.join(PENDING), dir.join(KEYS)))?;
  sync_directory(dir)?;
  println!(
    "Generated two test keys in {}. Keep the file private.",
    dir.join(KEYS).display()
  );
  Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
  Anonymous,
  Accounts,
}

fn session_directory(access: Access) -> Result<PathBuf> {
  match access {
    Access::Anonymous => Ok(PathBuf::from(OUT)),
    Access::Accounts => {
      let dir = Path::new(OUT).join("accounts");
      LocalFiles::run(filesystem::create_private_folders(&dir))?;
      let info = LocalFiles::run(filesystem::link_metadata(&dir))?;
      let Ok(uid) = transactions::real_user_id();
      let facts = (info.is_dir(), info.uid(), info.mode() & 0o077);
      (facts == (true, uid, 0))
        .then_some(dir)
        .ok_or_else(|| Failure::from("expected a private accounts directory"))
    }
  }
}

pub(super) fn access(data: &[u8]) -> Result<Access> {
  let seat = identity(data)?;
  let anonymous = public()?;
  Ok(match Equality::from(seat == anonymous) {
    Equality::Equal => Access::Anonymous,
    Equality::Unequal => Access::Accounts,
  })
}

pub(super) fn session(name: &str, image: &Path) -> Result<()> {
  let kind = match name.strip_prefix("accounts") {
    Some(_operation) => Access::Accounts,
    None => Access::Anonymous,
  };
  let dir = session_directory(kind)?;
  let guard = transactions::open_user_lock_file(&dir.join("session.lock"))?;
  guard.try_lock().map_err(|_| "session is already in use")?;
  let disk = dir.join(SESSION);
  let Ok(start) = SystemMonotonicClock::observe();
  let existing = entry(&disk)?;
  let active = match existing {
    Entry::Present(info) => {
      (info.nlink() == 1)
        .then_some(())
        .ok_or("expected a separate session disk")?;
      let data = read(&disk)?;
      let installed = access(&data)?;
      (kind == installed)
        .then_some(())
        .ok_or("wrong session type")?;
      Some(data)
    }
    Entry::Missing => None,
  };
  let current = active.as_deref();

  match (name, kind, current) {
    ("rollback" | "accounts-rollback", _, _) => {
      let previous = read(&dir.join(BACKUP))?;
      activate(&dir, previous, current, Action::Rollback, &|_| {})?;
    }
    ("accounts-update", Access::Accounts, _) => {
      let account_disk = current.ok_or("missing account disk")?;
      let seat = identity(account_disk)?;
      provision(&dir, image, &seat, current)?;
    }
    ("update", Access::Anonymous, _) => {
      let next = template(image)?;
      activate(&dir, next, current, Action::Update, &|_| {})?;
    }
    (_, _, None) => {
      ensure_image(image)?;

      match kind {
        Access::Accounts => accounts(&dir, image, None, &|_| {})?,
        Access::Anonymous => {
          let next = template(image)?;
          activate(&dir, next, None, Action::Install, &|_| {})?;
        }
      }
    }
    (_, Access::Accounts, Some(data)) => accounts(&dir, image, Some(data), &|_| {})?,
    (_, Access::Anonymous, Some(_)) => {}
  }

  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
  println!("{} ready in {:.3}s", disk.display(), elapsed.as_secs_f64());

  match name {
    "boot" | "accounts" => match current {
      Some(opened) => vm::interactive(&disk, kind, opened)?,
      None => {
        let installed = read(&disk)?;
        vm::interactive(&disk, kind, &installed)?;
      }
    },
    _ => {}
  }

  Ok(())
}
