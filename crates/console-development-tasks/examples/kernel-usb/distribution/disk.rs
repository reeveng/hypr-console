//! The registry covers every byte except the private slots defined by this
//! generation. Preserve legacy anonymous identifiers and never mix seats.
use super::*;
use console_core_atomic_writes::Effect;
use console_core_computer_concepts::Equality;
use console_core_number_conversion::{fixed_index, index, indices};
use console_operating_system_consoleos::filesystem::boot;
use std::num::NonZeroU64;
use std::ops::Range;

pub(super) const LENGTH: u32 = 33 * 1024 * 1024;
pub(super) const SEAT: Range<u32> = 512..1024;
pub(super) const FORMAT: Range<u32> = 1024..1032;
pub(super) const PRIVATE: Range<u32> = 4096..8192;
pub(super) const FILES: Range<u32> = 12288..20480;
pub(super) const LAYOUT: &[u8; 8] = b"APPS0005";
pub(super) const VOLUMES: Range<u32> = 80 * 512..600 * 512;
const PREFIX: Range<u32> = VOLUMES.start..81 * 512;
const MOUNTS: Range<u32> = PREFIX.end..VOLUMES.end;
const INSTALLATION: &[u8; 8] = b"COSVOL01";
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
  let Ok(hash) = sha256::of(payload);
  *checksum = hash;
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
  (a != b).then_some(()).ok_or(INVALID_KEYS)?;
  let first = verifier(a)?;
  let second = verifier(b)?;
  signed(&[b"SEAT0001".as_slice(), &first, &second].concat())
}

const INVALID_KEYS: &str = "expected two distinct hexadecimal keys";

fn verifier(key: &[u8]) -> Result<[u8; 32]> {
  (key.len() == 32).then_some(()).ok_or(INVALID_KEYS)?;
  key
    .iter()
    .all(|v| b"0123456789abcdef".contains(v))
    .then_some(())
    .ok_or(INVALID_KEYS)?;
  let Ok(hash) = sha256::of(key);
  Ok(hash)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
  Legacy,
  Volumes,
}

fn layout(data: &[u8]) -> std::result::Result<(Layout, u32), Never> {
  let Ok(format) = indices(FORMAT);
  Ok(
    match data.get(format).and_then(|tag| tag.first_chunk::<8>()) {
      Some(b"APPS0001") => (Layout::Legacy, 14336),
      Some(b"APPS0002") => (Layout::Legacy, 16384),
      Some(b"APPS0003") => (Layout::Legacy, 18432),
      Some(b"APPS0004") => (Layout::Legacy, FILES.end),
      Some(LAYOUT) => (Layout::Volumes, FILES.end),
      Some(_) | None => (Layout::Legacy, FILES.start),
    },
  )
}

fn prefix_sector(number: u64) -> Result<[u8; 512]> {
  let mut header = [0; 16];
  put(&mut header, 0, INSTALLATION)?;
  put(&mut header, 8, &number.to_be_bytes())?;
  signed(&header)
}

fn checked_prefix(data: &[u8]) -> Result<NonZeroU64> {
  let Ok(range) = indices(PREFIX);
  let sector = data.get(range).ok_or("missing installation prefix")?;
  let header: &[u8; 512] = sector.try_into()?;
  boot::prefix(header)
    .map_err(|_| Failure::from("damaged installation prefix. Preserve the disk for recovery."))
}

#[doc = "Give a disposable image or a new installation its own nonzero origin."]
pub(super) fn seed_volumes(data: &mut [u8]) -> Result<()> {
  require_empty_slots(data, MOUNTS)?;
  let Ok(range) = indices(PREFIX);
  let previous = data.get(range).ok_or("short volume area")?;
  let mut random = [0; 8];
  SystemRandomness.fill(&mut random)?;
  let number = u64::from_be_bytes(random);
  let fresh = prefix_sector(number)?;

  match (number, previous == fresh) {
    (1.., false) => put(data, PREFIX.start, &fresh),
    _ => Err("failed to obtain a fresh installation prefix".into()),
  }
}

pub(super) enum Transition {
  Installation,
  FirstBoot,
  DisposableRebuild,
}

#[doc = "An install changes only the seed. First boot may initialize the two"]
#[doc = "selectors and volume grants. The reserved gap remains immutable."]
#[doc = "Rebuilt disposable machines reuse the exact saved disk and memory pair."]
pub(super) fn matches_transition(
  before: &[u8],
  after: &[u8],
  transition: Transition,
) -> Result<Equality> {
  let Ok((generation, _)) = layout(before);

  match generation {
    Layout::Legacy => return Ok(Equality::from(before == after)),
    Layout::Volumes => {}
  }

  let Ok(length) = index(LENGTH);

  match Equality::from((before.len(), after.len()) == (length, length)) {
    Equality::Unequal => return Ok(Equality::Unequal),
    Equality::Equal => {}
  }

  let original = checked_prefix(before)?;
  let observed = checked_prefix(after)?;
  require_empty_slots(before, MOUNTS)?;
  let protected = match transition {
    Transition::Installation => {
      (original != observed)
        .then_some(())
        .ok_or("installation reused the template prefix")?;
      [0..PREFIX.start, PREFIX.end..LENGTH, LENGTH..LENGTH]
    }
    Transition::FirstBoot => [0..PREFIX.end, 83 * 512..88 * 512, VOLUMES.end..LENGTH],
    Transition::DisposableRebuild => [0..PREFIX.start, 83 * 512..88 * 512, VOLUMES.end..LENGTH],
  };
  Ok(Equality::from(protected.into_iter().all(|region| {
    let Ok(range) = indices(region);
    before.get(range.clone()) == after.get(range)
  })))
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

fn registered_regions(data: &[u8]) -> Result<[Range<u32>; 4]> {
  let Ok(length) = index(LENGTH);
  (data.len() == length)
    .then_some(())
    .ok_or("wrong disk layout")?;
  data
    .starts_with(b"CONSOLE1")
    .then_some(())
    .ok_or("wrong disk layout")?;
  let kind = access(data)?;
  let home_end = match kind {
    Access::Anonymous => 6144,
    Access::Accounts => PRIVATE.end,
  };
  let Ok((generation, files_end)) = layout(data);
  let excluded = match generation {
    Layout::Legacy => LENGTH..LENGTH,
    Layout::Volumes => VOLUMES,
  };
  Ok([
    0..PRIVATE.start,
    home_end..FILES.start,
    files_end..excluded.start,
    excluded.end..LENGTH,
  ])
}

pub(super) fn identifier(data: &[u8]) -> Result<String> {
  let regions = registered_regions(data)?;
  let mut hash = Sha256::default();

  for part in regions {
    let Ok(range) = indices(part);
    let bytes = data.get(range).ok_or("short disk")?;
    let Ok(()) = hash.update(bytes);
  }

  let Ok(bytes) = hash.finalize();
  let Ok(encoded) = hex(&bytes);
  Ok(encoded)
}

fn blank(data: &[u8]) -> Result<()> {
  let Ok((generation, _)) = layout(data);
  let additional = match generation {
    Layout::Legacy => LENGTH..LENGTH,
    Layout::Volumes => {
      checked_prefix(data)?;
      MOUNTS
    }
  };

  for range in [PRIVATE, FILES, additional] {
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
  persist_marker(&marker, &registry)?;
  sync_directory(dir)?;
  Ok(())
}

fn persist_marker(path: &Path, registry: &Path) -> Result<()> {
  let registered = LocalFiles::run(filesystem::open_user_lock_file(path))?;
  sync(&registered)?;
  sync_directory(registry)?;
  Ok(())
}

fn parent_directory(path: &Path) -> std::result::Result<&Path, Never> {
  Ok(match path.parent() {
    Some(parent) => match parent.as_os_str().len() {
      0 => Path::new("."),
      _ => parent,
    },
    None => Path::new("."),
  })
}

fn open_disk(dir: &Path, path: &Path) -> Result<File> {
  let parent = LocalFiles::run(filesystem::open_read_only(dir))?;
  let name = path.file_name().ok_or("missing disk name")?;
  let file = transactions::open_nonblocking_read_at(parent, Path::new(name))?;
  let info = Effect::run(filesystem::file_metadata(), &mut &file)?;
  ((info.is_file(), info.len()) == (true, u64::from(LENGTH)))
    .then_some(())
    .ok_or_else(|| format!("invalid disk {}", path.display()))?;
  Ok(file)
}

pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
  let Ok(dir) = parent_directory(path);
  let file = open_disk(dir, path)?;
  let Ok(mut data) = empty_image();
  Effect::run(filesystem::read_exact_at(0, &mut data), &mut &file)?;
  let registered = marker(&dir.join("builds"), &data)?;
  require_registration(&registered, path)?;
  let Ok((generation, _)) = layout(&data);

  match generation {
    Layout::Volumes => {
      checked_prefix(&data)?;
    }
    Layout::Legacy => {}
  }

  Ok(data)
}

fn require_registration(registered: &Path, path: &Path) -> Result<()> {
  let registration = entry(registered)?;

  match registration {
    Entry::Present(record) => record.is_file().then_some(()),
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
  validate_template(&data)?;
  Ok(data)
}

pub(super) fn validate_template(data: &[u8]) -> Result<()> {
  (u32::try_from(data.len())? == LENGTH)
    .then_some(())
    .ok_or("wrong image length")?;
  blank(data)?;
  let anonymous = public()?;
  let Ok(seat) = indices(SEAT);
  let Ok(format) = indices(FORMAT);
  let fields = (data.get(seat), data.get(format));
  (fields == (Some(anonymous.as_slice()), Some(LAYOUT.as_slice())))
    .then_some(())
    .ok_or_else(|| Failure::from("expected a fresh anonymous distribution"))
}

pub(super) fn stage(path: &Path, data: &[u8]) -> Result<()> {
  let file = LocalFiles::run(filesystem::open_staged_copy(path))?;
  sparse(&file, data, &|_| {})
}

fn sparse(mut file: &File, data: &[u8], checkpoint: &dyn Fn(&str)) -> Result<()> {
  Effect::run(filesystem::set_file_length(0), &mut file)?;
  let mut offset = 0;

  for chunk in data.chunks(1_048_576) {
    let next = write_chunk(file, offset, chunk)?;
    let Ok(()) = staging_checkpoint(offset, checkpoint);
    offset = next;
  }

  Effect::run(filesystem::set_file_length(offset), &mut file)?;
  Ok(())
}

fn write_chunk(mut file: &File, offset: u64, chunk: &[u8]) -> Result<u64> {
  let Ok(length) = fixed_index(chunk.len());
  let next = offset.checked_add(length).ok_or("staged disk too large")?;

  match Equality::from(chunk.iter().all(|byte| *byte == 0)) {
    Equality::Equal => {}
    Equality::Unequal => Effect::run(filesystem::write_all_at(offset, chunk), &mut file)?,
  }

  Ok(next)
}

fn staging_checkpoint(offset: u64, checkpoint: &dyn Fn(&str)) -> std::result::Result<(), Never> {
  match offset {
    0 => checkpoint("staging"),
    _later_chunk => {}
  }

  Ok(())
}

pub(super) fn publish(path: &Path, data: &[u8], checkpoint: &dyn Fn(&str)) -> Result<()> {
  let dir = path.parent().ok_or("missing disk directory")?;
  temporary(dir, |stage| {
    let temp = stage.join("new.img");
    let file = LocalFiles::run(filesystem::create_stage(&temp))?;
    prepare_stage(&file, data, checkpoint)?;
    LocalFiles::run(filesystem::rename(temp, path))?;
    sync_directory(dir)?;
    checkpoint("activated");
    Ok(())
  })
}

fn prepare_stage(file: &File, data: &[u8], checkpoint: &dyn Fn(&str)) -> Result<()> {
  sparse(file, data, checkpoint)?;
  sync(file)?;
  verify_stage(file, data)?;
  checkpoint("staged");
  Ok(())
}

fn verify_stage(mut file: &File, data: &[u8]) -> Result<()> {
  let mut block = vec![0; 1_048_576];
  let mut offset = 0_u64;

  for expected in data.chunks(block.len().max(1)) {
    let next = verify_chunk(file, offset, expected, &mut block)?;
    offset = next;
  }

  let info = Effect::run(filesystem::file_metadata(), &mut file)?;
  (info.len() == offset)
    .then_some(())
    .ok_or_else(|| Failure::from("staged size changed"))
}

fn verify_chunk(mut file: &File, offset: u64, expected: &[u8], block: &mut [u8]) -> Result<u64> {
  let actual = block.get_mut(..expected.len()).ok_or("bad read size")?;
  Effect::run(filesystem::read_exact_at(offset, actual), &mut file)?;
  (actual == expected)
    .then_some(())
    .ok_or("staged disk failed readback")?;
  let Ok(length) = fixed_index(expected.len());
  offset
    .checked_add(length)
    .ok_or_else(|| Failure::from("staged disk too large"))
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

  let plan = activation(&disk, active, action, &mut candidate)?;

  match plan {
    Activation::Unchanged => return Ok(()),
    Activation::Backup(current) => publish(&dir.join(BACKUP), current, &|_| {})?,
    Activation::Replace => {}
  }

  publish(&disk, &candidate, checkpoint)
}

enum Activation<'a> {
  Unchanged,
  Backup(&'a [u8]),
  Replace,
}

fn activation<'a>(
  disk: &Path,
  active: Option<&'a [u8]>,
  action: Action,
  candidate: &mut [u8],
) -> Result<Activation<'a>> {
  match (active, action) {
    (None, Action::Rollback) => Err(Failure::from("missing active disk. Preserve the backup.")),
    (None, Action::Install | Action::Update) => fresh_install(disk, candidate),
    (Some(_), Action::Install) => {
      Err(Failure::from("refusing to overwrite an installed session"))
    }
    (Some(current), Action::Update | Action::Rollback) => replacement(current, candidate, action),
  }
}

fn fresh_install(disk: &Path, candidate: &mut [u8]) -> Result<Activation<'static>> {
  require_absent(disk, "session already exists")?;
  blank(candidate)?;
  let Ok((generation, _)) = layout(candidate);

  match generation {
    Layout::Volumes => seed_volumes(candidate)?,
    Layout::Legacy => {}
  }

  Ok(Activation::Replace)
}

fn replacement<'a>(
  current: &'a [u8],
  candidate: &mut [u8],
  action: Action,
) -> Result<Activation<'a>> {
  transfer(current, candidate)?;
  Ok(match (Equality::from(candidate == current), action) {
    (Equality::Equal, _) => Activation::Unchanged,
    (Equality::Unequal, Action::Update) => Activation::Backup(current),
    (Equality::Unequal, Action::Rollback | Action::Install) => Activation::Replace,
  })
}

fn transfer(current: &[u8], candidate: &mut [u8]) -> Result<()> {
  let seat = identity(current)?;
  let target = identity(candidate)?;
  (seat == target)
    .then_some(())
    .ok_or("refusing to transfer homes between seats")?;
  let Ok((source, old)) = layout(current);
  let Ok((target, new)) = layout(candidate);
  let common = old.min(new);
  require_empty_slots(current, common..old)?;

  match (source, target) {
    (Layout::Legacy, Layout::Legacy) => {}
    (Layout::Legacy, Layout::Volumes) => {
      require_empty_slots(current, VOLUMES)?;
      checked_prefix(candidate)?;
      seed_volumes(candidate)?;
    }
    (Layout::Volumes, Layout::Legacy) => {
      checked_prefix(current)?;
      require_empty_slots(current, MOUNTS)?;
    }
    (Layout::Volumes, Layout::Volumes) => {
      checked_prefix(current)?;
      let Ok(range) = indices(VOLUMES);
      let volumes = current.get(range).ok_or("missing volumes")?;
      put(candidate, VOLUMES.start, volumes)?;
    }
  }

  copy_records(current, candidate, common..new)
}

fn require_empty_slots(current: &[u8], discarded: Range<u32>) -> Result<()> {
  let Ok(range) = indices(discarded);
  let removed = current.get(range).ok_or("short disk")?;
  removed
    .iter()
    .all(|byte| *byte == 0)
    .then_some(())
    .ok_or_else(|| Failure::from("the selected system would discard private records"))
}

fn copy_records(current: &[u8], candidate: &mut [u8], extra: Range<u32>) -> Result<()> {
  let Ok(home) = indices(PRIVATE);
  let private = current.get(home).ok_or("missing home")?;
  put(candidate, PRIVATE.start, private)?;
  let Ok(shared) = indices(FILES.start..extra.start);
  let files = current.get(shared).ok_or("missing files")?;
  put(candidate, FILES.start, files)?;
  let Ok(range) = indices(extra);
  let slots = candidate.get_mut(range).ok_or("missing slots")?;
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
  validate_seat(seat)?;
  let action = provision_action(current, seat)?;
  let mut data = template(image)?;
  put(&mut data, SEAT.start, seat)?;
  register(dir, &data)?;
  activate(dir, data, current, action, &|_| {})
}

fn validate_seat(seat: &[u8; 512]) -> Result<()> {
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
  (expected == *seat)
    .then_some(())
    .ok_or_else(|| Failure::from(invalid))
}

fn provision_action(current: Option<&[u8]>, seat: &[u8; 512]) -> Result<Action> {
  match current {
    Some(data) => {
      let installed = identity(data)?;
      (installed == *seat)
        .then_some(Action::Update)
        .ok_or_else(|| Failure::from("refusing to reassign an installed seat"))
    }
    None => Ok(Action::Install),
  }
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
  ensure_pending(dir)?;
  read_keys(dir)
}

fn ensure_pending(dir: &Path) -> Result<()> {
  let existing = entry(&dir.join(PENDING))?;

  match existing {
    Entry::Missing => create_keys(dir),
    Entry::Present(_) => Ok(()),
  }
}

pub(super) fn accounts(
  dir: &Path,
  image: &Path,
  current: Option<&[u8]>,
  checkpoint: &dyn Fn(&str),
) -> Result<()> {
  let pending_keys = entry(&dir.join(PENDING))?;

  match (current, pending_keys) {
    (Some(_), Entry::Missing) => Ok(()),
    (Some(_), Entry::Present(_)) | (None, _) => finish_accounts(dir, image, current, checkpoint),
  }
}

fn finish_accounts(
  dir: &Path,
  image: &Path,
  current: Option<&[u8]>,
  checkpoint: &dyn Fn(&str),
) -> Result<()> {
  let seat = pending(dir)?;
  checkpoint("keys");

  match current {
    None => {
      provision(dir, image, &seat, None)?;
      checkpoint("disk");
    }
    Some(data) => verify_pending(data, &seat)?,
  }

  publish_keys(dir)
}

fn verify_pending(data: &[u8], seat: &[u8; 512]) -> Result<()> {
  let installed = identity(data)?;
  (installed == *seat)
    .then_some(())
    .ok_or_else(|| Failure::from("pending keys do not belong to this disk"))
}

fn publish_keys(dir: &Path) -> Result<()> {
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
  let _guard = session_lock(&dir)?;
  let disk = dir.join(SESSION);
  let session = Session {
    dir: &dir,
    image,
    kind,
  };
  session.run(name, &disk)
}

pub(super) fn install_release(dir: &Path, data: Vec<u8>) -> Result<()> {
  let _guard = session_lock(dir)?;
  let current = active_disk(&dir.join(SESSION), Access::Anonymous)?;
  validate_template(&data)?;
  register(dir, &data)?;
  activate(dir, data, current.as_deref(), Action::Update, &|_| {})
}

fn session_lock(dir: &Path) -> Result<File> {
  let guard = LocalFiles::run(filesystem::open_user_lock_file(&dir.join("session.lock")))?;
  Effect::run(filesystem::try_lock(), &mut &guard).map_err(|_| "session is already in use")?;
  Ok(guard)
}

fn active_disk(disk: &Path, kind: Access) -> Result<Option<Vec<u8>>> {
  let existing = entry(disk)?;

  match existing {
    Entry::Present(info) => {
      (info.nlink() == 1)
        .then_some(())
        .ok_or("expected a separate session disk")?;
      read_session(disk, kind).map(Some)
    }
    Entry::Missing => Ok(None),
  }
}

fn read_session(disk: &Path, kind: Access) -> Result<Vec<u8>> {
  let data = read(disk)?;
  let installed = access(&data)?;
  (kind == installed)
    .then_some(data)
    .ok_or_else(|| Failure::from("wrong session type"))
}

struct Session<'a> {
  dir: &'a Path,
  image: &'a Path,
  kind: Access,
}

impl Session<'_> {
  fn run(&self, name: &str, disk: &Path) -> Result<()> {
    let Ok(start) = SystemMonotonicClock::observe();
    let active = active_disk(disk, self.kind)?;
    let current = active.as_deref();
    self.prepare(name, current)?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
    println!("{} ready in {:.3}s", disk.display(), elapsed.as_secs_f64());

    match name {
      "boot" | "accounts" => self.boot(disk, current),
      _ => Ok(()),
    }
  }

  fn prepare(&self, name: &str, current: Option<&[u8]>) -> Result<()> {
    match (name, self.kind) {
      ("rollback" | "accounts-rollback", _) => self.rollback(current),
      ("accounts-update", Access::Accounts) => self.update_accounts(current),
      ("update", Access::Anonymous) => self.install(current, Action::Update),
      _ => self.resume(current),
    }
  }

  fn rollback(&self, current: Option<&[u8]>) -> Result<()> {
    let previous = read(&self.dir.join(BACKUP))?;
    activate(self.dir, previous, current, Action::Rollback, &|_| {})
  }

  fn update_accounts(&self, current: Option<&[u8]>) -> Result<()> {
    let data = current.ok_or("missing account disk")?;
    let seat = identity(data)?;
    provision(self.dir, self.image, &seat, current)
  }

  fn install(&self, current: Option<&[u8]>, action: Action) -> Result<()> {
    let next = template(self.image)?;
    activate(self.dir, next, current, action, &|_| {})
  }

  fn resume(&self, current: Option<&[u8]>) -> Result<()> {
    match (self.kind, current) {
      (_, None) => self.initialize(),
      (Access::Accounts, Some(data)) => accounts(self.dir, self.image, Some(data), &|_| {}),
      (Access::Anonymous, Some(_)) => Ok(()),
    }
  }

  fn initialize(&self) -> Result<()> {
    ensure_image(self.image)?;

    match self.kind {
      Access::Accounts => accounts(self.dir, self.image, None, &|_| {}),
      Access::Anonymous => self.install(None, Action::Install),
    }
  }

  fn boot(&self, disk: &Path, current: Option<&[u8]>) -> Result<()> {
    match current {
      Some(opened) => vm::interactive(disk, self.kind, opened),
      None => {
        let installed = read(disk)?;
        vm::interactive(disk, self.kind, &installed)
      }
    }
  }
}
