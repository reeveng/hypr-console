use super::*;

pub(super) const NAMES: [&str; 3] = ["delay", "zram", "watches"];
const SAVED: &str = "/var/lib/console-host-presets";

fn preset(name: &str) -> Result<(&'static str, &'static str)> {
  match name {
    "delay" => Ok((
      "systemd/logind.conf.d/50-console-delay.conf",
      "[Login]\nInhibitDelayMaxSec=15\n",
    )),
    "zram" => Ok((
      "systemd/zram-generator.conf.d/60-console.conf",
      "[zram0]\nzram-size = ram\ncompression-algorithm = zstd\nswap-priority = 100\n",
    )),
    "watches" => Ok((
      "sysctl.d/60-console-watches.conf",
      "fs.inotify.max_user_watches = 524288\n",
    )),
    _ => Err(Box::<dyn std::error::Error>::from(format!(
      "Unknown host preset {name}"
    ))),
  }
}

pub(super) fn validate(names: &[String]) -> Result<()> {
  for name in names {
    preset(name)?;
  }

  (!names.is_empty()).require("Choose a host preset")
}

pub(super) enum Operation {
  Apply,
  Restore,
}

fn active(text: &str) -> Result<Vec<String>, Never> {
  Ok(
    text
      .lines()
      .map(str::trim)
      .reject(|line| line.is_empty() || line.starts_with(['#', ';']))
      .map(|line| line.replace(' ', ""))
      .collect(),
  )
}

pub(super) fn swap_device(line: &str) -> Result<Swap, Never> {
  let path = line.split_whitespace().next().map(Path::new);

  match path {
    Some(device) => classify_device(device),
    None => Ok(Swap::Disk),
  }
}

fn classify_device(device: &Path) -> Result<Swap, Never> {
  let relative = match device.strip_prefix("/dev") {
    Ok(path) => path,
    Err(_outside_devices) => return Ok(Swap::Disk),
  };

  let suffix = relative.to_str().and_then(|name| name.strip_prefix("zram"));
  Ok(match suffix.map(str::parse::<u32>) {
    Some(Ok(_)) => Swap::Compressed,
    Some(Err(_invalid_index)) => Swap::Disk,
    None => Swap::Disk,
  })
}

#[derive(PartialEq, Eq, Debug)]
pub(super) enum Swap {
  Compressed,
  Disk,
}

fn configured(other: &Path, key: &str) -> Result<Presence> {
  let body = text(other)?;
  let Ok(lines) = active(&body);
  Ok(Presence::from(
    lines.iter().any(|line| line.starts_with(key)),
  ))
}

fn conflicts(path: &Path, key: &str) -> Result<Option<String>> {
  let folder = parent(path)?;
  let candidates = paths(folder)?;
  conflicting_setting(candidates, key)
}

fn conflicting_setting(candidates: Vec<PathBuf>, key: &str) -> Result<Option<String>> {

  for other in candidates
    .into_iter()
    .rev()
    .reject(|p| p.extension().is_none_or(|ext| ext != "conf"))
  {
    let found = configured(&other, key)?;

    match found {
      Presence::Present => {}
      Presence::Absent => continue,
    }

    return Ok(Some(format!("using {}", other.display())));
  }

  Ok(None)
}

fn watch_limit(path: &Path) -> Result<Option<String>> {
  let raw = text("/proc/sys/fs/inotify/max_user_watches")?;
  let count = raw.trim().parse::<u64>()?;

  match count {
    524288.. => Ok(Some(format!("current limit {count}"))),
    _ => conflicts(path, "fs.inotify.max_user_watches="),
  }
}

fn zram_conflict(root: &Path, path: &Path) -> Result<Option<String>> {
  let dir = root.join("systemd");
  let mut files = paths(&dir.join("zram-generator.conf.d"))?;
  files.push(dir.join("zram-generator.conf"));

  for other in files.into_iter().reject(|other| other == path) {
    let found = zram_setting(&other)?;

    match found {
      Presence::Present => {}
      Presence::Absent => continue,
    }

    return Ok(Some(format!("using {}", other.display())));
  }

  Ok(None)
}

fn zram_setting(path: &Path) -> Result<Presence> {
  let Ok(present) = file(path);

  match (present, path.extension().and_then(std::ffi::OsStr::to_str)) {
    (Presence::Present, Some("conf")) => configured(path, ""),
    _ => Ok(Presence::Absent),
  }
}

fn zram(path: &Path) -> Result<Option<String>> {
  let swaps = text("/proc/swaps")?;
  let running = swaps
    .lines()
    .any(|line| swap_device(line) == Ok(Swap::Compressed));
  let Ok(generator) = file(Path::new(
    "/usr/lib/systemd/system-generators/zram-generator",
  ));

  match (running, generator) {
    (true, _) => Ok(Some(String::from("existing zram in use"))),
    (false, Presence::Absent) => Ok(Some(String::from("requires zram-generator"))),
    (false, Presence::Present) => zram_files(path),
  }
}

fn zram_files(path: &Path) -> Result<Option<String>> {
  for root in ["/etc", "/usr/lib", "/run", "/usr/local/lib"] {
    let conflict = zram_conflict(Path::new(root), path)?;

    let reason = match conflict {
      Some(matched_reason) => matched_reason,
      ::core::option::Option::None => continue,
    };

    return Ok(Some(reason));
  }

  Ok(None)
}

fn availability(path: &Path, name: &str) -> Result<Option<String>> {
  match name {
    "delay" => conflicts(path, "InhibitDelayMaxSec="),
    "watches" => watch_limit(path),
    "zram" => zram(path),
    _ => Err(Box::<dyn std::error::Error>::from("Unknown preset")),
  }
}

fn settings(bytes: &[u8]) -> Result<Vec<String>> {
  let body = std::str::from_utf8(bytes)?;
  let Ok(lines) = active(body);
  Ok(lines)
}

fn state(path: &Path, name: &str) -> Result<Option<String>> {
  let item = current(path)?;

  match item {
    Entry::Absent => availability(path, name),
    Entry::Link(_) => Ok(Some(String::from("existing symlink preserved"))),
    Entry::Data(data) => compare(path, name, &data),
  }
}

fn compare(path: &Path, name: &str, data: &[u8]) -> Result<Option<String>> {
  let (_, desired) = preset(name)?;
  let Ok(expected) = active(desired);
  let lines = settings(data)?;

  match (lines.as_slice(), lines == expected) {
    ([], _) => availability(path, name),
    (_, true) => Ok(Some(String::from("configured"))),
    (_, false) => Ok(Some(String::from("custom settings preserved"))),
  }
}

pub(super) fn status(name: &str) -> Result<Option<String>> {
  let (rel, _) = preset(name)?;
  let path = under(Path::new("/etc"), rel)?;
  state(&path, name)
}

fn save_original(original: &Entry, folder: &Path) -> Result<()> {
  match original {
    Entry::Data(bytes) => {
      let lines = settings(bytes)?;
      lines.is_empty().require("Keep existing settings")?;
      write(&folder.join("original"), bytes, 0o600)
    }
    Entry::Absent => Ok(()),
    Entry::Link(_) => Err(Box::<dyn std::error::Error>::from("Preserve existing link")),
  }
}

fn save(backup: &Path, original: &Entry) -> Result<()> {
  let folder = parent(backup)?;
  let temporary = private(folder, "saving")?;
  let Ok(stage) = filesystem::TemporaryPath::directory(temporary, |path, fault| {
    eprintln!("{} — {fault}", path.display());
  });
  save_original(original, &stage)?;
  LocalFiles::run(filesystem::rename(&*stage, backup))?;
  let Ok(()) = stage.moved();
  Ok(())
}

fn failed(path: &Path, backup: &Path, original: Entry) -> Result<()> {
  let after = current(path)?;

  match console_core_computer_concepts::Equality::from(after == original) {
    console_core_computer_concepts::Equality::Equal => {
      archive(backup, "preset-failed")?;
    }
    console_core_computer_concepts::Equality::Unequal => {}
  }

  Ok(())
}

fn enable(path: &Path, backup: &Path, desired: &str) -> Result<()> {
  let original = current(path)?;
  save_if_unused(backup, &original)?;

  match put(path, &Entry::from(desired.to_owned()), 0o644) {
    Ok(()) => Ok(()),
    Err(fault) => {
      failed(path, backup, original)?;
      Err(fault)
    }
  }

}

fn save_if_unused(backup: &Path, original: &Entry) -> Result<()> {
  let saved = existing(backup)?;
  saved
    .is_none()
    .require(format!("Review {}", backup.display()))?;
  save(backup, original)
}

fn restore(path: &Path, backup: &Path, desired: &str) -> Result<()> {
  let installed = current(path)?;
  (installed == Entry::from(desired.to_owned()))
    .require(format!("Changed since setup. Review {}", path.display()))?;
  let original = current(&backup.join("original"))?;
  (!matches!(original, Entry::Link(_))).require("Invalid preset backup")?;
  put(path, &original, 0o644)?;
  archive(backup, "preset-restored").map(drop)
}

fn prepare(path: &Path) -> Result<()> {
  let folder = parent(path)?;
  let ancestor = parent(folder)?;
  trusted(ancestor)?;
  LocalFiles::run(filesystem::create_folders(folder))?;
  trusted(folder)
}

fn permissions(path: &Path) -> Result<()> {
  let meta = {
    let optional_meta = existing(path)?;

    match optional_meta {
      Some(matched_meta) => matched_meta,
      ::core::option::Option::None => return Ok(()),
    }
  };

  trusted(path)?;
  (meta.mode() & 0o7777 == 0o644).require("Review preset permissions")
}

fn apply(path: &Path, backup: &Path, name: &str) -> Result<()> {
  let reason = state(path, name)?;

  match reason {
    Some(why) => println!("{name} — {why}"),
    None => {
      write_preset(path, backup, name)?;
      println!("Updated {} for the next boot", path.display());
    }
  }

  Ok(())
}

fn write_preset(path: &Path, backup: &Path, name: &str) -> Result<()> {
  let (_, desired) = preset(name)?;
  permissions(path)?;
  enable(path, backup, desired)

}

fn update(name: &str, operation: &Operation, saved: &Path) -> Result<()> {
  let (rel, desired) = preset(name)?;
  let path = under(Path::new("/etc"), rel)?;
  let backup = under(saved, name)?;
  prepare(&path)?;
  perform(operation, &path, &backup, (name, desired))
}

fn perform(
  operation: &Operation,
  path: &Path,
  backup: &Path,
  preset: (&str, &str),
) -> Result<()> {
  let (name, desired) = preset;

  match operation {
    Operation::Restore => {
      trusted(backup)?;
      restore(path, backup, desired)?;
    }
    Operation::Apply => return apply(path, backup, name),
  }

  println!("Restored {} for the next boot", path.display());
  Ok(())
}

fn prepare_backups(saved: &Path) -> Result<()> {
  let folder = parent(saved)?;
  trusted(folder)?;
  LocalFiles::run(filesystem::create_private_folders(saved))?;
  trusted(saved)
}

pub(super) fn change(names: &[String], operation: Operation) -> Result<()> {
  validate(names)?;
  let saved = Path::new(SAVED);
  prepare_backups(saved)?;
  let distinct: std::collections::BTreeSet<_> = names.iter().collect();

  for name in distinct {
    update(name, &operation, saved)?;
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn verify_template(desired: &str) -> Result<()> {
    for line in desired.lines() {
      assert!(
        include_str!("../../../files/etc/systemd/logind.conf.d/50-console-delay.conf")
          .contains(line)
      );
    }

    Ok(())
  }

  #[test]
  fn preserve_custom_settings_and_restore_the_original() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let path = tree.join("delay.conf");
    let backup = tree.join("backup");
    let (_, desired) = preset("delay")?;
    verify_template(desired)?;
    check_recovery(&path, &backup, desired)
  }

  fn check_recovery(path: &Path, backup: &Path, desired: &str) -> Result<()> {
    write(path, b"# note\n", 0o644)?;
    enable(path, backup, desired)?;
    write(path, b"[Login]\nInhibitDelayMaxSec=20\n", 0o644)?;
    assert!(matches!(
      restore(path, backup, desired),
      Err(_changed_setting)
    ));
    let reason = state(path, "delay")?;
    assert!(reason.is_some());
    finish(path, backup, desired)
  }

  fn finish(path: &Path, backup: &Path, desired: &str) -> Result<()> {
    write(path, desired.as_bytes(), 0o644)?;
    restore(path, backup, desired)?;
    let actual = text(path)?;
    assert_eq!(actual, "# note\n");
    Ok(())
  }
}
