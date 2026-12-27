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

pub(super) fn manager() -> Result<String> {
  let path = Path::new("/etc").join(DM);
  match current(&path)? {
    Entry::Link(target) => Ok(
      target
        .file_stem()
        .and_then(|name| name.to_str())
        .map_or_else(|| "unknown".into(), str::to_owned),
    ),
    Entry::Data(bytes)
      if std::str::from_utf8(&bytes)?.contains("ExecStart=/usr/local/bin/login-window ") =>
    {
      Ok("Console".into())
    }
    _ => Ok("unknown".into()),
  }
}

fn render(user: &Account, admin: bool) -> Result<Files> {
  let mut files = Vec::new();
  for rel in SUPPORT.into_iter().chain([DM]) {
    let source = user.release.join("files/etc").join(rel);
    match admin {
      true => trusted(&source)?,
      false => {}
    }
    let mut body = text(source)?.replace("@user@", &user.name);
    match rel.ends_with(".service") {
      true => {
        body = body
          .split_inclusive('\n')
          .reject(|line| {
            line.starts_with('#')
              || line.starts_with("Wants=console-boot-")
              || line.starts_with("ExecStartPre=-/usr/bin/bootctl ")
              || line
                .starts_with("ExecStartPre=-/usr/local/bin/console boot-failed-on-ordinary-root")
          })
          .collect();
        require(
          !["bootctl", "console-boot-", "/console boot-"]
            .iter()
            .any(|key| body.contains(key)),
          "Review changed boot hooks",
        )?;
      }
      false => {}
    }
    match rel {
      DM => {
        let launch = format!("ExecStart=/usr/local/bin/login-window {}", user.name);
        let original = format!("{launch} --autologin");
        require(
          body.lines().reject(|line| *line != original).count() == 1
            && body
              .lines()
              .any(|line| line == "OnFailure=console-recovery.service"),
          "Review login unit",
        )?;
        body = format!("{MARK}{}", body.replace(&original, &launch));
      }
      _ => {}
    }
    require(!body.contains("@user@"), "Unresolved desktop user")?;
    files.push((rel, body.into()));
  }
  Ok(files)
}

fn console_session(entry: &str, config: &Path) -> bool {
  let command = format!(
    "/usr/local/bin/session-start --desktop {}",
    config.display()
  );
  let mut commands = entry.lines().filter_map(|line| line.strip_prefix("Exec="));
  matches!(
    (commands.next(), commands.next()),
    (Some(value), None)
      if value == command || value.strip_suffix(" --native-kms /dev/dri/card0") == Some(&command)
  )
}

fn check(user: &Account, admin: bool) -> Result<()> {
  let etc = Path::new("/etc");
  require(!menu::handheld(), "Use the handheld login profile")?;
  require(
    current(&etc.join(DM))? == Entry::Link(SDDM.into()) && file(Path::new(SDDM)),
    "Expected the original SDDM link",
  )?;
  let config = user.config().join("hypr/hyprland.lua");
  require(file(&config), "Missing Console configuration")?;
  for name in [
    "login-window",
    "login-greeter",
    "recovery",
    "session-start",
    "console",
    "console-compositor",
    "lock-screen",
  ] {
    let path = Path::new("/usr/local/bin").join(name);
    let meta = LocalFiles::run(fs::metadata(&path))?;
    require(
      meta.is_file() && meta.mode() & 0o111 != 0,
      format!("Check {name}"),
    )?;
    match admin {
      true => trusted(&path)?,
      false => {}
    }
  }
  for name in [
    "pam.d/system-local-login",
    "console-auth/console-fingerprint",
    "systemd/user/console.target",
  ] {
    require(file(&etc.join(name)), format!("Missing {name}"))?;
  }
  let entry = Path::new("/usr/share/wayland-sessions/console.desktop");
  require(
    console_session(&text(entry)?, &config),
    "Review Console Wayland entry",
  )?;
  let choice = optional(etc.join("plasmalogin.conf.d/zz-steamos-autologin.conf"))?;
  let Ok(session) = ini::field(&choice, ini::Under("Autologin"), ini::Key("Session"));
  require(
    matches!(session, None | Some("console" | "console.desktop")),
    "Another session is selected",
  )?;
  for name in SUPPORT {
    require(
      existing(&etc.join(name))?.is_none(),
      format!("Existing {name} needs review"),
    )?;
  }
  match admin {
    false => Ok(()),
    true => {
      trusted(entry)?;
      for name in SUPPORT.into_iter().chain([DM]) {
        trusted(parent(&etc.join(name))?)?;
      }
      require(
        paths(Path::new("/dev/dri"))?.iter().any(|p| {
          p.file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("card"))
            .is_some_and(|s| s.parse::<u32>().is_ok())
        }) && existing(Path::new("/dev/tty1"))?.is_some(),
        "Missing graphics card or tty1",
      )?;
      require(
        output(program(Program::Systemctl).arg("get-default"))? == "graphical.target",
        "Check boot target",
      )?;
      require(
        existing(Path::new(SAVED))?.is_none(),
        "Previous login backup exists. Restore first.",
      )?;
      let pattern = LocalFiles::run(fs::link_metadata(user.config().join(PATTERN)))?;
      require(
        pattern.is_file()
          && pattern.uid() == user.uid
          && pattern.mode() & 0o077 == 0
          && (1..=384).contains(&pattern.len()),
        "Save a private login pattern first",
      )
    }
  }
}

pub(super) fn preview(user: &Account) -> Result<()> {
  match manager()?.as_str() {
    "Console" => {
      println!("Console login already configured.");
      return Ok(());
    }
    _ => check(user, false)?,
  }
  for (rel, _) in render(user, false)? {
    println!("Will install /etc/{rel}");
  }
  match file(&user.config().join(PATTERN)) {
    true => {}
    false => {
      println!("Save a private login pattern before switching.");
      let Ok(mut chooser) = console_core_internal_programs::LocalInternalPrograms::run(
        InternalProgram::SettingsLoginPattern.command(),
      );
      checked(&mut chooser)?;
    }
  }
  require(
    LocalFiles::run(fs::metadata(user.config().join(PATTERN)))?.len() > 0,
    "No saved login pattern",
  )?;
  admin("--apply-login", &[])
}

fn revert(etc: &Path, saved: &Path, vendor: &Path) -> Result<()> {
  require(
    file(vendor) && Path::new(&text(saved.join("original-link"))?) == vendor,
    "Missing original SDDM unit",
  )?;
  let manager = etc.join(DM);
  match current(&manager)? {
    Entry::Link(link) => require(link == vendor, "Display manager link changed")?,
    item => {
      require(
        matches!(item, Entry::Data(_)) && item == current(&saved.join(DM))?,
        "Review the changed display manager",
      )?;
      put(&manager, &Entry::Link(vendor.to_owned()), 0o644)?;
    }
  }
  for name in SUPPORT {
    let path = etc.join(name);
    match current(&path)? {
      Entry::Absent => {}
      item if item == current(&saved.join(name))? => put(&path, &Entry::Absent, 0o644)?,
      _ => println!("Kept modified file {}", path.display()),
    }
  }
  let archive = archive(saved, "setup-restored")?;
  println!(
    "Restored SDDM for the next boot. Backup {}",
    archive.display()
  );
  Ok(())
}

pub(super) fn restore() -> Result<()> {
  let etc = Path::new("/etc");
  trusted(Path::new(SAVED))?;
  for name in SUPPORT.into_iter().chain([DM]) {
    trusted(parent(&etc.join(name))?)?;
  }
  revert(etc, Path::new(SAVED), Path::new(SDDM))
}

fn switch(
  etc: &Path,
  files: &Files,
  mut install: impl FnMut(&Path, &Entry) -> Result<()>,
) -> Result<()> {
  for (rel, item) in files {
    let path = etc.join(rel);
    install(&path, item)?;
    require(current(&path)? == *item, format!("Failed to verify {rel}"))?;
  }
  Ok(())
}

pub(super) fn install(user: &Account) -> Result<()> {
  check(user, true)?;
  let files = render(user, true)?;
  let saved = Path::new(SAVED);
  trusted(parent(saved)?)?;
  let stage = private(parent(saved)?, "login-stage")?;
  let Ok(work) = fs::TemporaryPath::directory(stage, |path, fault| {
    eprintln!("{} — {fault}", path.display())
  });
  for (rel, item) in &files {
    put(&work.join(rel), item, 0o644)?;
  }
  checked(
    program(Program::SystemdSysusers)
      .arg("--dry-run")
      .arg(work.join("sysusers.d/console-greeter.conf")),
  )?;
  checked(
    program(Program::SystemdAnalyze)
      .args([
        "verify",
        "--man=no",
        "--generators=no",
        "--recursive-errors=no",
      ])
      .arg(work.join("systemd/system/console-recovery.service"))
      .arg(work.join(DM)),
  )?;
  write(&work.join("original-link"), SDDM.as_bytes(), 0o600)?;
  LocalFiles::run(fs::rename(&*work, saved))?;
  let Ok(()) = work.moved();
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
  fn shipped_session_is_bound_to_the_selected_account() {
    let entry = include_str!("../../../files/usr/share/wayland-sessions/console.desktop")
      .replace("@user@", "example");
    let config = Path::new("/home/example/.config/console/hypr/hyprland.lua");
    assert!(console_session(&entry, config));
    assert!(!console_session(&entry, Path::new("/home/other/config")));
    assert!(!console_session(&format!("{entry}\nExec=other"), config));
  }

  #[test]
  fn rollback_after_every_login_write_keeps_the_vendor_unit() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let user = crate::tests::user(&tree);
    let files = render(&user, false)?;
    let etc = tree.join("etc");
    let saved = tree.join("backup");
    let vendor = tree.join("sddm.service");
    write(&vendor, b"unchanged", 0o644)?;
    put(&etc.join(DM), &Entry::Link(vendor.clone()), 0o644)?;
    for failure in SUPPORT.into_iter().chain([DM, ""]) {
      for (rel, item) in &files {
        put(&saved.join(rel), item, 0o644)?;
      }
      let displayed = text(saved.join(DM))?;
      assert!(displayed.contains("login-window example"));
      assert!(!displayed.contains("--autologin") && !displayed.contains("bootctl"));
      write(
        &saved.join("original-link"),
        vendor.as_os_str().as_encoded_bytes(),
        0o600,
      )?;
      let result = switch(&etc, &files, |path, item| {
        put(path, item, 0o644)?;
        require(path != etc.join(failure), "injected failure")
      });
      assert_eq!(result.is_ok(), failure.is_empty());
      revert(&etc, &saved, &vendor)?;
      assert_eq!(current(&etc.join(DM))?, Entry::Link(vendor.clone()));
      assert_eq!(text(&vendor)?, "unchanged");
      for rel in SUPPORT {
        assert_eq!(current(&etc.join(rel))?, Entry::Absent);
      }
    }
    Ok(())
  }
}
