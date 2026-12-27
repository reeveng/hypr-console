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
    _ => Err(format!("Unknown host preset {name}").into()),
  }
}

pub(super) fn validate(names: &[String]) -> Result<()> {
  for name in names {
    preset(name)?;
  }
  require(!names.is_empty(), "Choose a host preset")
}

fn active(text: &str) -> Vec<String> {
  text
    .lines()
    .map(str::trim)
    .reject(|line| line.is_empty() || line.starts_with(['#', ';']))
    .map(|line| line.replace(' ', ""))
    .collect()
}

fn conflicts(path: &Path, name: &str) -> Result<Option<String>> {
  let key = match name {
    "delay" => "InhibitDelayMaxSec=",
    "watches" => {
      let count = text("/proc/sys/fs/inotify/max_user_watches")?
        .trim()
        .parse::<u64>()?;
      match count >= 524288 {
        true => return Ok(Some(format!("current limit {count}"))),
        false => "fs.inotify.max_user_watches=",
      }
    }
    "zram" => return zram(path),
    _ => return Err("Unknown preset".into()),
  };
  for other in paths(parent(path)?)?.into_iter().rev() {
    match other.extension().is_some_and(|ext| ext == "conf")
      && active(&text(&other)?)
        .iter()
        .any(|line| line.starts_with(key))
    {
      true => return Ok(Some(format!("using {}", other.display()))),
      false => {}
    }
  }
  Ok(None)
}

fn zram(path: &Path) -> Result<Option<String>> {
  match text("/proc/swaps")?
    .lines()
    .any(|line| line.starts_with("/dev/zram"))
  {
    true => return Ok(Some("existing zram in use".into())),
    false => {}
  }
  match file(Path::new(
    "/usr/lib/systemd/system-generators/zram-generator",
  )) {
    false => return Ok(Some("requires zram-generator".into())),
    true => {}
  }
  for root in ["/etc", "/usr/lib", "/run", "/usr/local/lib"] {
    let dir = Path::new(root).join("systemd");
    let mut files = paths(&dir.join("zram-generator.conf.d"))?;
    files.push(dir.join("zram-generator.conf"));
    for other in files {
      match other != path
        && other.extension().is_some_and(|ext| ext == "conf")
        && file(&other)
        && !active(&text(&other)?).is_empty()
      {
        true => return Ok(Some(format!("using {}", other.display()))),
        false => {}
      }
    }
  }
  Ok(None)
}

fn state(path: &Path, name: &str, desired: &str) -> Result<Option<String>> {
  let lines = match current(path)? {
    Entry::Absent => Vec::new(),
    Entry::Link(_) => return Ok(Some("existing symlink preserved".into())),
    Entry::Data(data) => active(std::str::from_utf8(&data)?),
  };
  match lines.is_empty() {
    true => conflicts(path, name),
    false if lines == active(desired) => Ok(Some("configured".into())),
    false => Ok(Some("custom settings preserved".into())),
  }
}

pub(super) fn status(name: &str) -> Result<Option<String>> {
  let (rel, desired) = preset(name)?;
  state(&Path::new("/etc").join(rel), name, desired)
}

fn enable(path: &Path, backup: &Path, desired: &str) -> Result<()> {
  let original = current(path)?;
  require(
    existing(backup)?.is_none(),
    format!("Review {}", backup.display()),
  )?;
  let temporary = private(parent(backup)?, "saving")?;
  let Ok(stage) = fs::TemporaryPath::directory(temporary, |path, fault| {
    eprintln!("{} — {fault}", path.display());
  });
  match &original {
    Entry::Data(bytes) => {
      require(
        active(std::str::from_utf8(bytes)?).is_empty(),
        "Keep existing settings",
      )?;
      write(&stage.join("original"), bytes, 0o600)?;
    }
    Entry::Absent => {}
    Entry::Link(_) => return Err("Preserve existing link".into()),
  }
  LocalFiles::run(fs::rename(&*stage, backup))?;
  let Ok(()) = stage.moved();
  match put(path, &Entry::from(desired.to_owned()), 0o644) {
    Ok(()) => Ok(()),
    Err(fault) => {
      match current(path)? == original {
        true => {
          archive(backup, "preset-failed")?;
        }
        false => {}
      }
      Err(fault)
    }
  }
}

fn restore(path: &Path, backup: &Path, desired: &str) -> Result<()> {
  require(
    current(path)? == Entry::from(desired.to_owned()),
    format!("Changed since setup. Review {}", path.display()),
  )?;
  let original = current(&backup.join("original"))?;
  require(!matches!(original, Entry::Link(_)), "Invalid preset backup")?;
  put(path, &original, 0o644)?;
  archive(backup, "preset-restored")?;
  Ok(())
}

pub(super) fn change(names: &[String], undo: bool) -> Result<()> {
  validate(names)?;
  let saved = Path::new(SAVED);
  trusted(parent(saved)?)?;
  LocalFiles::run(fs::create_private_folders(saved))?;
  trusted(saved)?;
  let mut seen = std::collections::BTreeSet::new();
  for name in names {
    match seen.insert(name) {
      true => {}
      false => continue,
    }
    let (rel, desired) = preset(name)?;
    let path = Path::new("/etc").join(rel);
    let backup = saved.join(name);
    let folder = parent(&path)?;
    trusted(parent(folder)?)?;
    LocalFiles::run(fs::create_folders(folder))?;
    trusted(folder)?;
    match undo {
      true => {
        trusted(&backup)?;
        restore(&path, &backup, desired)?;
      }
      false => {
        match state(&path, name, desired)? {
          Some(why) => {
            println!("{name} — {why}");
            continue;
          }
          None => {}
        }
        match existing(&path)? {
          Some(meta) => {
            trusted(&path)?;
            require(meta.mode() & 0o7777 == 0o644, "Review preset permissions")?;
          }
          None => {}
        }
        enable(&path, &backup, desired)?;
      }
    }
    println!("Updated {} for the next boot", path.display());
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn preserve_custom_settings_and_restore_the_original() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let path = tree.join("delay.conf");
    let backup = tree.join("backup");
    let (_, desired) = preset("delay")?;
    for line in desired.lines() {
      assert!(
        include_str!("../../../files/etc/systemd/logind.conf.d/50-console-delay.conf")
          .contains(line)
      );
    }
    write(&path, b"# note\n", 0o644)?;
    enable(&path, &backup, desired)?;
    write(&path, b"[Login]\nInhibitDelayMaxSec=20\n", 0o644)?;
    assert!(restore(&path, &backup, desired).is_err());
    assert!(state(&path, "delay", desired)?.is_some());
    write(&path, desired.as_bytes(), 0o644)?;
    restore(&path, &backup, desired)?;
    assert_eq!(text(&path)?, "# note\n");
    Ok(())
  }
}
