//! The hourly timer can retry an absent disk. A day is covered only after a
//! verified generation exists. Never create a missing mount or trust its path
//! alone. Enrollment is local to this machine and excluded from recovery.
use super::*;
use documents::{atomic, bytes, hex};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

const PLAN: &str = ".local/state/console-backup";
const MARKER: &str = ".console-backup-drive";
const CONFIG: &str = "destination";

fn external(home: &Directory, path: &Path) -> io::Result<Directory> {
  let drive = Directory::open(path)?;
  (drive.handle().metadata()?.dev() != home.handle().metadata()?.dev())
    .then_some(drive)
    .ok_or_else(|| io::Error::other("expected a separate backup filesystem"))
}

impl Environment {
  pub fn enroll(&self, path: &Path) -> io::Result<()> {
    path.is_absolute().then_some(()).ok_or(INVALID)?;
    let drive = external(&self.home, path)?;
    let mut id = [0; 16];
    SystemRandomness.fill(&mut id)?;
    let marker = PathBuf::from(format!("{MARKER}-{}", hex(&id)));
    atomic(&drive, &marker, &id, Placement::Vacant)?;
    let plan = self.home.ensure(Path::new(PLAN))?;
    let data = [id.as_slice(), path.as_os_str().as_bytes()].concat();
    atomic(&plan, Path::new(CONFIG), &data, Placement::Replace)
  }

  pub fn disable(&self) -> io::Result<()> {
    self
      .home
      .directory(Path::new(PLAN))?
      .remove(Path::new(CONFIG))
  }

  pub fn scheduled(&self, seconds: u64) -> io::Result<Receipt> {
    let plan = self.home.directory(Path::new(PLAN))?;
    let data = bytes(plan.read(Path::new(CONFIG))?, 4112)?;
    let (id, location) = data.split_first_chunk::<16>().ok_or(INVALID)?;
    let path = Path::new(OsStr::from_bytes(location));
    path.is_absolute().then_some(()).ok_or(INVALID)?;
    self.scan()?;
    let drive = external(&self.home, path)?;
    let (name, receipt) = self.daily(&drive, id, seconds)?;
    let current = external(&self.home, path)?;
    let stamp = |dir: &Directory| -> io::Result<_> {
      let m = dir.handle().metadata()?;
      Ok((m.dev(), m.ino()))
    };
    (stamp(&drive)? == stamp(&current)?)
      .then_some(())
      .ok_or(io::ErrorKind::NotConnected)?;
    let report = format!("{name}\n{}\n", hex(&receipt.sha256));
    atomic(
      &plan,
      Path::new("last-verified"),
      report.as_bytes(),
      Placement::Replace,
    )?;
    Ok(receipt)
  }

  pub(super) fn daily(
    &self,
    drive: &Directory,
    id: &[u8; 16],
    seconds: u64,
  ) -> io::Result<(String, Receipt)> {
    let marker = PathBuf::from(format!("{MARKER}-{}", hex(id)));
    let check = || {
      let token = bytes(drive.read(&marker)?, 16)?;
      (token == id)
        .then_some(())
        .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
    };
    check()?;
    let day = seconds.div_euclid(86400);
    let name = format!("console-{}-{day}.backup", hex(id));
    let target = Path::new(&name);
    let receipt = match drive.read(target) {
      Ok(file) => Archive::checked(file)?.verify()?,
      Err(error) if error.kind() == io::ErrorKind::NotFound => {
        self.capture(drive, target, &check)?
      }
      Err(error) => return Err(error),
    };
    check()?;
    Ok((name, receipt))
  }
}
