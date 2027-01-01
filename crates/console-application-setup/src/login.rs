use console_device_internal_programs::InternalCommand as _;
use super::*;

pub(super) const DM: &str = "systemd/system/display-manager.service";
const SDDM: &str = "/usr/lib/systemd/system/sddm.service";
const SAVED: &str = "/var/lib/console-setup";
const SUPPORT: [&str; 4] = [
  "pam.d/console-login",
  "pam.d/console-greeter",
  "sysusers.d/console-greeter.conf",
  "systemd/system/console-recovery.service",
];
const MARK: &str = "# Console login selected by console-setup\n";
type Files = Vec<(&'static str, Entry)>;

#[derive(Clone, Copy)]
enum Phase {
  Preview,
  Install,
}

impl Phase {
  fn verify(self, path: &Path) -> Result<()> {
    match self {
      Self::Preview => Ok(()),
      Self::Install => trusted(path),
    }
  }
}

pub(super) fn manager() -> Result<String> {
  let item = current(&Path::new("/etc").join(DM))?;

  match item {
    Entry::Link(target) => Ok(
      target
        .file_stem()
        .and_then(|name| name.to_str())
        .map_or_else(|| String::from("unknown"), str::to_owned),
    ),
    Entry::Data(bytes) => {
      let unit = std::str::from_utf8(&bytes)?;
      Ok(String::from(
        unit
          .lines()
          .find(|line| line.starts_with("ExecStart=/usr/local/bin/login-window "))
          .map_or("unknown", |_| "Console"),
      ))
    }
    Entry::Absent => Ok(String::from("unknown")),
  }
}

fn service(body: &str) -> Result<String> {
  let cleaned: String = body
    .split_inclusive('\n')
    .reject(|line| {
      [
        "#",
        "Wants=console-boot-",
        "ExecStartPre=-/usr/bin/bootctl ",
        "ExecStartPre=-/usr/local/bin/console boot-failed-on-ordinary-root",
      ]
      .into_iter()
      .any(|prefix| line.starts_with(prefix))
    })
    .collect();
  (!["bootctl", "console-boot-", "/console boot-"]
    .iter()
    .any(|key| cleaned.contains(key)))
  .require("Review changed boot hooks")?;
  Ok(cleaned)
}

fn login_unit(user: &Account, body: &str) -> Result<String> {
  let launch = format!("ExecStart=/usr/local/bin/login-window {}", user.name);
  let original = format!("{launch} --autologin");
  let mut commands = body.lines().reject(|line| !line.starts_with("ExecStart="));
  ((commands.next(), commands.next()) == (Some(original.as_str()), None))
    .require("Review login command")?;
  body
    .lines()
    .any(|line| line == "OnFailure=console-recovery.service")
    .require("Review login recovery")?;
  Ok(format!("{MARK}{}", body.replace(&original, &launch)))
}

fn template(user: &Account, phase: Phase, rel: &str) -> Result<Entry> {
  let source = under(&user.release.join("files/etc"), rel)?;
  phase.verify(&source)?;
  let raw = text(source)?;
  let body = raw.replace("@user@", &user.name);
  (!body.contains("@user@")).require("Unresolved desktop user")?;
  contents_for(user, rel, body).map(Entry::from)
}

fn contents_for(user: &Account, rel: &str, body: String) -> Result<String> {
  match rel {
    DM => {
      let unit = service(&body)?;
      login_unit(user, &unit)
    }
    "systemd/system/console-recovery.service" => service(&body),
    _ => Ok(body),
  }
}

fn render(user: &Account, phase: Phase) -> Result<Files> {
  SUPPORT
    .into_iter()
    .chain([DM])
    .map(|rel| template(user, phase, rel).map(|item| (rel, item)))
    .collect()
}

fn console_session(entry: &str, config: &Path) -> Result<()> {
  let expected = format!(
    "/usr/local/bin/session-start --desktop {}",
    config.display()
  );
  let mut commands = entry.lines().reject(|line| !line.starts_with("Exec="));
  let launch = commands.next().ok_or("Missing session entry")?;
  commands
    .next()
    .is_none()
    .require("Multiple session entries")?;
  let command = launch
    .strip_prefix("Exec=")
    .ok_or("Missing session command")?;
  (command
    .strip_prefix(expected.as_str())
    .is_some_and(|suffix| matches!(suffix, "" | " --native-kms /dev/dri/card0")))
  .require("Review Console Wayland entry")
}

fn original_manager(etc: &Path) -> Result<()> {
  let device = menu::platform()?;
  (device == menu::Platform::Desktop).require("Use the handheld login profile")?;
  let installed = current(&etc.join(DM))?;
  let Ok(vendor) = file(Path::new(SDDM));
  ((installed, vendor) == (Entry::Link(PathBuf::from(SDDM)), Presence::Present))
    .require("Expected the original SDDM link")
}

fn programs(phase: Phase) -> Result<()> {
  for name in [
    "login-window",
    "login-greeter",
    "recovery",
    "session-start",
    "console",
    "console-compositor",
    "lock-screen",
  ] {
    let path = under(Path::new("/usr/local/bin"), name)?;
    executable(&path)?;
    phase.verify(&path)?;
  }

  Ok(())
}

fn executable(path: &Path) -> Result<()> {
  let meta = LocalFiles::run(filesystem::metadata(path))?;
  (matches!((meta.is_file(), meta.mode() & 0o111), (true, 1..)))
    .require(format!("Check {}", path.display()))
}

fn check_files(etc: &Path) -> Result<()> {
  for name in [
    "pam.d/system-local-login",
    "console-auth/console-fingerprint",
    "systemd/user/console.target",
  ] {
    let path = under(etc, name)?;
    let Ok(found) = file(&path);
    (found == Presence::Present).require(format!("Missing {name}"))?;
  }

  Ok(())
}

fn check_session(user: &Account, phase: Phase) -> Result<()> {
  let config = user.config.join("hypr/hyprland.lua");
  let Ok(present) = file(&config);
  (present == Presence::Present).require("Missing Console configuration")?;
  let entry = Path::new("/usr/share/wayland-sessions/console.desktop");
  phase.verify(entry)?;
  let desktop = text(entry)?;
  console_session(&desktop, &config)
}

fn autologin(etc: &Path) -> Result<()> {
  let choice = optional(etc.join("plasmalogin.conf.d/zz-steamos-autologin.conf"))?;
  let Ok(session) = console_core_initialization_files::field(
    &choice,
    console_core_initialization_files::Under("Autologin"),
    console_core_initialization_files::Key("Session"),
  );
  matches!(session, None | Some("console" | "console.desktop"))
    .require("Another session is selected")
}

fn support_files(etc: &Path) -> Result<()> {
  for name in SUPPORT {
    let path = under(etc, name)?;
    let entry = existing(&path)?;
    entry
      .is_none()
      .require(format!("Existing {name} needs review"))?;
  }

  Ok(())
}

fn verify_folders(etc: &Path) -> Result<()> {
  for name in SUPPORT.into_iter().chain([DM]) {
    let path = under(etc, name)?;
    let directory = parent(&path)?;
    trusted(directory)?;
  }

  Ok(())
}

fn graphics() -> Result<()> {
  let devices = paths(Path::new("/dev/dri"))?;
  let tty = existing(Path::new("/dev/tty1"))?;
  let graphics = devices.iter().any(|p| {
    p.file_name()
      .and_then(|s| s.to_str())
      .and_then(|s| s.strip_prefix("card"))
      .is_some_and(|s| s.parse::<u32>().is_ok_and(|_| true))
  });
  (matches!((graphics, &tty), (true, Some(_)))).require("Missing graphics card or tty1")
}

fn login_ready(user: &Account) -> Result<()> {
  let pattern = LocalFiles::run(filesystem::link_metadata(user.config.join(PATTERN)))?;
  ((
    pattern.is_file(),
    pattern.uid(),
    pattern.mode() & 0o077,
    (1..=384).contains(&pattern.len()),
  ) == (true, user.uid, 0, true))
    .require("Save a private login pattern first")
}

fn boot() -> Result<()> {
  let Ok(mut systemctl) = program(Program::Systemctl);
  let target = output(systemctl.arg("get-default"))?;
  (target == "graphical.target").require("Check boot target")?;
  let saved = existing(Path::new(SAVED))?;
  saved
    .is_none()
    .require("Previous login backup exists. Restore first.")
}

fn check(user: &Account, phase: Phase) -> Result<()> {
  let etc = Path::new("/etc");
  original_manager(etc)?;
  programs(phase)?;
  check_files(etc)?;
  check_session(user, phase)?;
  autologin(etc)?;
  support_files(etc)
}

fn choose_pattern(user: &Account) -> Result<()> {
  let path = user.config.join(PATTERN);
  let Ok(found) = file(&path);

  match found {
    Presence::Present => {}
    Presence::Absent => {
      println!("Save a private login pattern before switching.");
      let Ok(mut chooser) = console_device_internal_programs::LocalInternalPrograms::run(
        InternalProgram::SettingsLoginPattern.command(),
      );
      checked(&mut chooser)?;
    }
  }

  let meta = LocalFiles::run(filesystem::metadata(path))?;
  (meta.len() > 0).require("No saved login pattern")
}

pub(super) fn preview(user: &Account) -> Result<()> {
  let current = manager()?;

  match current.as_str() {
    "Console" => {
      println!("Console login already configured.");
      Ok(())
    }
    _ => review(user),
  }
}

fn review(user: &Account) -> Result<()> {
  check(user, Phase::Preview)?;
  let files = render(user, Phase::Preview)?;

  for (rel, _) in files {
    println!("Will install /etc/{rel}");
  }

  choose_pattern(user)?;
  admin("--apply-login", &[])
}

fn original_link(saved: &Path, vendor: &Path) -> Result<()> {
  let link = text(saved.join("original-link"))?;
  let Ok(found) = file(vendor);
  ((found, Path::new(&link)) == (Presence::Present, vendor)).require("Missing original SDDM unit")
}

fn restore_manager(path: &Path, saved: &Path, vendor: &Path) -> Result<()> {
  let installed = current(path)?;

  match installed {
    Entry::Link(link) => (link == vendor).require("Display manager link changed"),
    Entry::Absent => Err(Box::<dyn std::error::Error>::from(
      "Missing display manager",
    )),
    Entry::Data(_) => restore_unit(path, saved, vendor, &installed),
  }
}

fn restore_unit(path: &Path, saved: &Path, vendor: &Path, installed: &Entry) -> Result<()> {
  let backup = current(&saved.join(DM))?;
  (installed == &backup).require("Review the changed display manager")?;
  put(path, &Entry::Link(vendor.to_owned()), 0o644)
}

fn remove_support(path: &Path, backup: &Path) -> Result<()> {
  let installed = current(path)?;
  let previous = current(backup)?;

  match (installed, previous) {
    (Entry::Absent, _) => Ok(()),
    (Entry::Data(actual), Entry::Data(expected)) => {
      remove_owned(path, Equality::from(actual == expected))
    }
    _ => remove_owned(path, Equality::Unequal),
  }
}

fn remove_owned(path: &Path, matching: Equality) -> Result<()> {
  match matching {
    Equality::Equal => put(path, &Entry::Absent, 0o644),
    Equality::Unequal => {
      println!("Kept modified file {}", path.display());
      Ok(())
    }
  }
}

fn revert(etc: &Path, saved: &Path, vendor: &Path) -> Result<()> {
  original_link(saved, vendor)?;
  restore_manager(&etc.join(DM), saved, vendor)?;
  remove_files(etc, saved)?;
  let folder = archive(saved, "setup-restored")?;
  println!(
    "Restored SDDM for the next boot. Backup {}",
    folder.display()
  );
  Ok(())
}

fn remove_files(etc: &Path, saved: &Path) -> Result<()> {
  for name in SUPPORT {
    let path = under(etc, name)?;
    let backup = under(saved, name)?;
    remove_support(&path, &backup)?;
  }

  Ok(())
}

pub(super) fn restore() -> Result<()> {
  let etc = Path::new("/etc");
  trusted(Path::new(SAVED))?;
  verify_folders(etc)?;
  revert(etc, Path::new(SAVED), Path::new(SDDM))
}

fn switch(
  etc: &Path,
  files: &Files,
  mut install: impl FnMut(&Path, &Entry) -> Result<()>,
) -> Result<()> {
  for (rel, item) in files {
    let path = under(etc, rel)?;
    install(&path, item)?;
    let written = current(&path)?;
    (written == *item).require(format!("Failed to verify {rel}"))?;
  }

  Ok(())
}

fn stage(work: &Path, files: &Files) -> Result<()> {
  for (rel, item) in files {
    let path = under(work, rel)?;
    put(&path, item, 0o644)?;
  }

  Ok(())
}

fn verify(work: &Path) -> Result<()> {
  let Ok(mut accounts) = program(Program::SystemdSysusers);
  checked(
    accounts
      .arg("--dry-run")
      .arg(work.join("sysusers.d/console-greeter.conf")),
  )?;
  let Ok(mut analyze) = program(Program::SystemdAnalyze);
  checked(
    analyze
      .args([
        "verify",
        "--man=no",
        "--generators=no",
        "--recursive-errors=no",
      ])
      .arg(work.join("systemd/system/console-recovery.service"))
      .arg(work.join(DM)),
  )
}

fn save(files: &Files) -> Result<()> {
  let saved = Path::new(SAVED);
  let folder = parent(saved)?;
  trusted(folder)?;
  let path = private(folder, "login-stage")?;
  let Ok(work) = filesystem::TemporaryPath::directory(path, |at, fault| {
    eprintln!("{} — {fault}", at.display())
  });
  stage(&work, files)?;
  commit(work, saved)
}

fn commit(work: filesystem::TemporaryPath, saved: &Path) -> Result<()> {
  verify(&work)?;
  write(&work.join("original-link"), SDDM.as_bytes(), 0o600)?;
  LocalFiles::run(filesystem::rename(&*work, saved))?;
  let Ok(()) = work.moved();
  Ok(())
}

fn validate(user: &Account) -> Result<Files> {
  check(user, Phase::Install)?;
  verify_folders(Path::new("/etc"))?;
  graphics()?;
  boot()?;
  login_ready(user)?;
  render(user, Phase::Install)
}

pub(super) fn install(user: &Account) -> Result<()> {
  let files = validate(user)?;
  save(&files)?;

  match switch(Path::new("/etc"), &files, |path, item| {
    put(path, item, 0o644)
  }) {
    Ok(()) => {
      println!(
        "Console login configured for the next boot. Use console-setup --restore-login to undo."
      );
      Ok(())
    }
    Err(fault) => {
      restore()?;
      Err(fault)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn shipped_session_is_bound_to_the_selected_account() -> Result<()> {
    let entry = include_str!("../../../files/usr/share/wayland-sessions/console.desktop")
      .replace("@user@", "example");
    let config = Path::new("/home/example/.config/console/hypr/hyprland.lua");
    console_session(&entry, config)?;
    assert!(matches!(
      console_session(&entry, Path::new("/home/other/config")),
      Err(_invalid_path)
    ));
    assert!(matches!(
      console_session(&format!("{entry}\nExec=other"), config),
      Err(_invalid_name)
    ));
    Ok(())
  }

  #[test]
  fn rollback_after_every_login_write_keeps_the_vendor_unit() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let Ok(user) = crate::tests::user(&tree);
    let files = render(&user, Phase::Preview)?;
    let vendor = tree.join("sddm.service");
    write(&vendor, b"unchanged", 0o644)?;

    for failure in SUPPORT.into_iter().chain([DM, ""]) {
      run_switch(&tree, &files, &vendor, failure)?;
    }

    Ok(())
  }

  fn run_switch(tree: &Path, files: &Files, vendor: &Path, failure: &str) -> Result<()> {
    let etc = tree.join("etc");
    let saved = tree.join("backup");
    put(&etc.join(DM), &Entry::Link(vendor.to_owned()), 0o644)?;
    stage(&saved, files)?;
    check_unit(&saved, vendor)?;
    inject(&etc, files, failure)?;
    recover(&etc, &saved, vendor)
  }

  fn check_unit(saved: &Path, vendor: &Path) -> Result<()> {
    let displayed = text(saved.join(DM))?;
    assert!(displayed.contains("login-window example"));
    assert!(!displayed.contains("--autologin"));
    assert!(!displayed.contains("bootctl"));
    write(
      &saved.join("original-link"),
      vendor.as_os_str().as_encoded_bytes(),
      0o600,
    )
  }

  fn inject(etc: &Path, files: &Files, failure: &str) -> Result<()> {
    let targeted = files.iter().any(|(name, _)| *name == failure);
    let result = switch(etc, files, |path, item| {
      put(path, item, 0o644)?;
      (!path
        .strip_prefix(etc)
        .is_ok_and(|rel| rel == Path::new(failure)))
      .require("injected failure")
    });
    assert_eq!(matches!(result, Ok(())), !targeted);
    Ok(())
  }

  fn recover(etc: &Path, saved: &Path, vendor: &Path) -> Result<()> {
    revert(etc, saved, vendor)?;
    let restored = current(&etc.join(DM))?;
    assert_eq!(restored, Entry::Link(vendor.to_owned()));
    let contents = text(vendor)?;
    assert_eq!(contents, "unchanged");

    check_removed(etc)
  }

  fn check_removed(etc: &Path) -> Result<()> {
    for rel in SUPPORT {
      let path = under(etc, rel)?;
      let item = current(&path)?;
      assert_eq!(item, Entry::Absent);
    }

    Ok(())
  }
}
