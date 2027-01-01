//! Offline owner operation. Restore only APPS0005 user regions, never the
//! boot code, registry or sign-in credentials. Both account slots are bound
//! to the original ordered seat. Retire the source before resuming the journal.
use super::*;
use console_operating_system::files::backup::{Archive, store};
use console_program_contract::services::backup::{
  self, Receipt, Restoration, Selection, Verification,
};

const REGIONS: [Range<u32>; 3] = [PRIVATE, FILES, VOLUMES];

fn binding(data: &[u8]) -> Result<[u8; 32]> {
  let Ok(format) = indices(FORMAT);
  (data.get(format) == Some(LAYOUT.as_slice()))
    .then_some(())
    .ok_or("unsupported home layout")?;
  let seat = identity(data)?;
  if access(data)? == Access::Accounts {
    validate_seat(&seat)?;
  }
  let Ok(hash) = sha256::of(&seat);
  Ok(hash)
}

fn snapshot(data: &[u8]) -> Result<Vec<u8>> {
  let mut payload = LAYOUT.to_vec();
  payload.extend(binding(data)?);
  for area in REGIONS {
    let Ok(range) = indices(area);
    payload.extend_from_slice(data.get(range).ok_or("short home region")?);
  }
  Ok(payload)
}

struct Replacement<'a> {
  target: &'a Path,
  fresh: Vec<u8>,
  archive: Archive,
}

impl Verification for Replacement<'_> {
  type Error = Failure;

  fn verify(&mut self) -> Result<Receipt> {
    Ok(self.archive.verify()?)
  }
}

impl Restoration for Replacement<'_> {
  fn install(&mut self, selection: Selection<'_>, expected: Receipt) -> Result<()> {
    (selection == Selection::FreshInstallation)
      .then_some(())
      .ok_or("whole installations only")?;
    blank(&self.fresh)?;
    let mut payload = snapshot(&self.fresh)?;
    self.archive.load(expected, &mut payload)?;
    let mut records = payload
      .strip_prefix(LAYOUT)
      .ok_or("wrong snapshot layout")?;
    let owner = binding(&self.fresh)?;
    records = records
      .strip_prefix(&owner)
      .ok_or("backup belongs to another seat")?;
    for area in REGIONS {
      let Ok(range) = indices(area.clone());
      let (record, rest) = records
        .split_at_checked(range.len())
        .ok_or("short home record")?;
      put(&mut self.fresh, area.start, record)?;
      records = rest;
    }
    checked_prefix(&self.fresh)?;
    publish(self.target, &self.fresh, &|_| {})
  }
}

pub(in super::super) fn run(action: &str, dir: &Path, path: &Path) -> Result<()> {
  let _guard = session_lock(dir)?;
  let disk = dir.join(SESSION);
  let data = read(&disk)?;
  let receipt = match action {
    "backup" => store(path, &snapshot(&data)?)?,
    "restore" => {
      let mut replacement = Replacement {
        target: &disk,
        fresh: data,
        archive: Archive::open(path)?,
      };
      backup::restore(Selection::FreshInstallation).run(&mut replacement)?
    }
    _ => return Err("unknown recovery operation".into()),
  };
  let Ok(hash) = hex(&receipt.sha256);
  println!(
    "Verified {action} of {} user bytes, SHA-256 {hash}",
    receipt.bytes
  );
  Ok(())
}
