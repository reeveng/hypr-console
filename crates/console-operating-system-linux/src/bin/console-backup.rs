//! User-scoped backup and recovery. No implicit home or destination.
use console_core_schema::Codec;
use console_core_words::Words;
use console_operating_system_linux::Effect;
use console_operating_system_linux::files::backup::{
  Archive, DOCUMENT_LIMIT, Environment, recover,
};
use console_operating_system_linux::wall_clock::LinuxWallClock;
use console_operating_system_wall_clock::{UnixTime, WallClock};
use console_program_contract::services::backup::{Receipt, Selection, verify};
use std::io::{self, Read, Write};
use std::path::Path;

const USAGE: &str = "console-backup commands
  download HOME RELATIVE_FILE ORIGIN TARGET
  version|versions|resume|pin|unpin|offline|trash HOME RELATIVE_FILE
  checkpoint|save HOME RELATIVE_FILE BASE_SHA256 < edited-file
  revert HOME RELATIVE_FILE VERSION_SHA256
  untrash HOME TRASH_ID
  scan|scheduled|disable HOME
  enroll HOME MOUNTED_DIRECTORY
  backup HOME NEW_ARCHIVE
  verify ARCHIVE
  restore FRESH_HOME ARCHIVE
  restore-file HOME ARCHIVE RELATIVE_FILE";

#[derive(Clone, Copy, PartialEq, Eq, Words)]
#[schema(word)]
enum Command {
  #[words(word = "download")]
  Download,
  #[words(word = "save")]
  Save,
  #[words(word = "version")]
  Version,
  #[words(word = "versions")]
  Versions,
  #[words(word = "checkpoint")]
  Checkpoint,
  #[words(word = "resume")]
  Resume,
  #[words(word = "pin")]
  Pin,
  #[words(word = "unpin")]
  Unpin,
  #[words(word = "offline")]
  Offline,
  #[words(word = "trash")]
  Trash,
  #[words(word = "untrash")]
  Untrash,
  #[words(word = "revert")]
  Revert,
  #[words(word = "scan")]
  Scan,
  #[words(word = "backup")]
  Backup,
  #[words(word = "verify")]
  Verify,
  #[words(word = "restore")]
  Restore,
  #[words(word = "restore-file")]
  RestoreFile,
  #[words(word = "enroll")]
  Enroll,
  #[words(word = "scheduled")]
  Scheduled,
  #[words(word = "disable")]
  Disable,
}

fn print_receipt(receipt: Receipt) -> io::Result<()> {
  let hash: String = receipt.sha256.iter().map(|b| format!("{b:02x}")).collect();
  writeln!(
    io::stdout(),
    "Verified {} bytes SHA-256 {hash}",
    receipt.bytes
  )
}

fn invalid() -> io::Error {
  io::Error::new(io::ErrorKind::InvalidInput, USAGE)
}

fn main() -> io::Result<()> {
  let mut args = std::env::args_os().skip(1);
  let name = args.next();
  let label = match name.as_ref().and_then(|name| name.to_str()) {
    None | Some("--help") => return writeln!(io::stdout(), "{USAGE}"),
    Some(value) => value,
  };
  let action = Command::SCHEMA.decode(label).map_err(|_| invalid())?;
  let arguments = args
    .take(5)
    .map(std::path::PathBuf::from)
    .collect::<Vec<_>>();
  let (root, rest) = arguments.split_first().ok_or_else(invalid)?;
  match (action, rest) {
    (Command::Verify, []) => print_receipt(verify().run(&mut Archive::open(root)?)?),
    (Command::Restore, [archive]) => {
      print_receipt(recover(archive, root, Selection::FreshInstallation)?)
    }
    (Command::RestoreFile, [archive, path]) => print_receipt(recover(
      archive,
      root,
      Selection::File(path.as_os_str().as_encoded_bytes()),
    )?),
    _ => operate(&Environment::open(root)?, action, rest),
  }
}

fn text(path: &Path) -> io::Result<&str> {
  path.to_str().ok_or_else(invalid)
}

fn operate(home: &Environment, action: Command, args: &[std::path::PathBuf]) -> io::Result<()> {
  use Command::*;
  let mut output = io::stdout();
  match (action, args) {
    (Download, [path, origin, target]) => writeln!(
      output,
      "{}",
      home.download(
        &mut console_operating_system_linux::hypertext_transfer::Linux,
        text(origin)?,
        text(target)?,
        path
      )?
    ),
    (Version, [path]) => writeln!(output, "{}", home.version(path)?),
    (Versions, [path]) => home.versions(path, |id| writeln!(output, "{id}")),
    (Checkpoint | Save, [path, base]) => {
      let mut data = Vec::new();
      io::stdin()
        .take(u64::from(DOCUMENT_LIMIT) + 1)
        .read_to_end(&mut data)?;
      home.checkpoint(path, text(base)?, &data)?;
      if action == Save {
        writeln!(output, "{}", home.resume(path)?)?;
      }
      Ok(())
    }
    (Resume, [path]) => writeln!(output, "{}", home.resume(path)?),
    (Pin, [path]) => writeln!(output, "{}", home.pin(path)?),
    (Unpin, [path]) => home.unpin(path),
    (Offline, [path]) => output.write_all(&home.offline(path)?),
    (Revert, [path, version]) => writeln!(output, "{}", home.revert(path, text(version)?)?),
    (Trash, [path]) => writeln!(output, "{}", home.trash(path)?.display()),
    (Untrash, [id]) => writeln!(output, "{}", home.untrash(id)?.display()),
    (Scan, []) => home.scan(),
    (Backup, [archive]) => print_receipt(home.backup(archive)?),
    (Enroll, [directory]) => home.enroll(directory),
    (Scheduled, []) => {
      let Ok(now) = LinuxWallClock.now();
      match now {
        UnixTime::SinceEpoch(duration) => print_receipt(home.scheduled(duration.as_secs())?),
        UnixTime::BeforeEpoch(_) => Err(invalid()),
      }
    }
    (Disable, []) => home.disable(),
    _ => Err(invalid()),
  }
}
