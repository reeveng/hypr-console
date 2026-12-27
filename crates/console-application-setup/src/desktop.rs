use super::*;
use serde_json::{Value, json};

type Plan = BTreeMap<String, Entry>;
type Settings = BTreeMap<String, BTreeMap<String, String>>;

fn merge(settings: &mut Settings, source: &str) -> Result<()> {
  let mut group = None;
  for row in source.lines().map(str::trim) {
    let Ok(heading) = ini::heading(row);
    match (row, heading) {
      ("", _) => {}
      (_, Some(section)) => group = Some(section.to_owned()),
      _ if row.starts_with(['#', ';']) => {}
      _ => {
        let section = group.as_ref().ok_or("Missing settings section")?;
        let (key, value) = row
          .split_once('=')
          .ok_or("Unable to preserve a settings line")?;
        settings
          .entry(section.clone())
          .or_default()
          .insert(key.trim().to_owned(), value.trim().to_owned());
      }
    }
  }
  Ok(())
}

fn render(settings: Settings) -> Entry {
  let mut text = String::new();
  for (group, values) in settings {
    text.push_str(&format!("[{group}]\n"));
    for (key, value) in values {
      text.push_str(&format!("{key}={value}\n"));
    }
    text.push('\n');
  }
  Entry::from(text)
}

fn source(user: &Account, name: &str) -> Result<String> {
  let path = user.release.join("files/home/@user@").join(name);
  Ok(text(path)?.replace("@user@", &user.name))
}

fn gtk(user: &Account, result: &mut Plan) -> Result<()> {
  for version in ["3.0", "4.0"] {
    let folder = format!(".config/gtk-{version}");
    let css = format!("{folder}/gtk.css");
    result.insert(css.clone(), source(user, &css)?.into());
    let name = format!("{folder}/settings.ini");
    let mut settings = Settings::new();
    merge(&mut settings, &optional(user.home.join(&name))?)?;
    merge(&mut settings, &source(user, &name)?)?;
    let section = settings.entry("Settings".into()).or_default();
    for (key, value) in [
      ("gtk-font-name", "Noto Sans, 10"),
      ("gtk-cursor-theme-name", "breeze_cursors"),
      ("gtk-cursor-theme-size", "24"),
      ("gtk-theme-name", "Adwaita"),
    ] {
      section.insert(key.to_owned(), value.to_owned());
    }
    section.remove("gtk-xft-dpi");
    section.remove("gtk-modules");
    result.insert(name, render(settings));
  }
  Ok(())
}

fn qt(user: &Account, result: &mut Plan) -> Result<()> {
  let name = ".config/kdeglobals";
  let mut settings = Settings::new();
  merge(&mut settings, &optional(user.home.join(name))?)?;
  let dialog = "KFileDialog Settings";
  let previous = settings.remove(dialog).unwrap_or_default();
  merge(&mut settings, &source(user, name)?)?;
  settings.entry(dialog.into()).or_default().extend(previous);
  let general = settings.get_mut("General").ok_or("Missing KDE defaults")?;
  for key in [
    "font",
    "menuFont",
    "toolBarFont",
    "smallestReadableFont",
    "fixed",
  ] {
    let value = general.get_mut(key).ok_or("Missing font")?;
    let mut parts = value.split(',');
    let original = parts.next().ok_or("Missing font family")?;
    let family = match key {
      "fixed" => "monospace",
      _ => original,
    };
    let size = match key {
      "smallestReadableFont" => "9",
      _ => "10",
    };
    parts.next().ok_or("Missing font size")?;
    *value = [family, size]
      .into_iter()
      .chain(parts)
      .collect::<Vec<_>>()
      .join(",");
  }
  for (group, size) in [
    ("SmallIcons", "16"),
    ("ToolbarIcons", "22"),
    ("MainToolbarIcons", "22"),
  ] {
    settings
      .entry(group.into())
      .or_default()
      .insert("Size".into(), size.into());
  }
  result.insert(name.into(), render(settings));
  Ok(())
}

fn terminal(user: &Account, result: &mut Plan) -> Result<()> {
  let name = ".config/alacritty/alacritty.toml";
  let old = optional(user.home.join(name))?;
  let parsed: toml::Table = toml::from_str(&old).map_err(|error| error.to_string())?;
  let template = source(user, name)?.replace("working_directory = \"None\"\n", "");
  let mut settings = match old.split_once("[font]") {
    Some((_, tail)) => {
      let font = tail.split("\n[").next().ok_or("Missing font block")?.trim();
      let (before, _) = template
        .split_once("[font]")
        .ok_or("Missing terminal font")?;
      let (_, after) = template
        .split_once("[colors]")
        .ok_or("Missing terminal colors")?;
      format!("{before}[font]\n{font}\n\n[colors]{after}")
    }
    None => template.replace("size = 12.0", "size = 10.0"),
  };
  let bindings = old
    .lines()
    .reject(|line| {
      !line.starts_with("{ key = \"Insert\"") && !line.starts_with("{ key = \"Return\"")
    })
    .collect::<Vec<_>>()
    .join("\n");
  let start = "[keyboard]\nbindings = [";
  settings = settings.replace(start, &format!("{start}\n{bindings}"));
  match parsed
    .get("terminal")
    .and_then(|v| v.get("osc52"))
    .and_then(toml::Value::as_str)
  {
    Some("CopyPaste") => settings.push_str("\n[terminal]\nosc52 = \"CopyPaste\"\n"),
    _ => {}
  }
  let _: toml::Table = toml::from_str(&settings).map_err(|error| error.to_string())?;
  result.insert(name.into(), settings.into());
  result.insert(
    ".config/xdg-terminals.list".into(),
    Entry::from(
      "# Console's default for terminal-based applications.\nAlacritty.desktop\n".to_owned(),
    ),
  );
  Ok(())
}

fn services(user: &Account, plan: &mut Plan) -> Result<()> {
  let root = ".config/systemd/user";
  for name in contents(user, "services")? {
    require(!name.contains('/'), "Invalid service name")?;
    let unit = Path::new("/etc/systemd/user").join(&name);
    require(
      text(&unit)?.contains("WantedBy=console.target"),
      format!("Review unit {name}"),
    )?;
    plan.insert(
      format!("{root}/console.target.wants/{name}"),
      Entry::Link(unit),
    );
  }
  for name in contents(user, "masked")? {
    require(name == "mako.service", "Review notification mask")?;
    plan.insert(format!("{root}/{name}"), Entry::Link("/dev/null".into()));
  }
  let old = format!("{root}/default.target.wants/syncthing.service");
  match current(&user.home.join(&old))? {
    Entry::Link(_) => {
      plan.insert(old, Entry::Absent);
    }
    _ => {}
  }
  for rel in [
    "wireplumber.service.d/zz-console-playback.conf",
    "console-panels.service.d/zz-console-equalizer.conf",
  ] {
    let name = format!("{root}/{rel}");
    match optional(user.home.join(&name))?.contains("equalizer-v0.1.23") {
      true => {
        plan.insert(name, Entry::Absent);
      }
      false => {}
    }
  }
  Ok(())
}

fn launchers(user: &Account, plan: &mut Plan) -> Result<()> {
  let old = ".local/share/applications/console-habits.desktop";
  match optional(user.home.join(old))?.contains(".local/libexec/console-habits/launch") {
    true => {
      plan.insert(old.into(), Entry::Absent);
    }
    false => {}
  }
  let profile = user.home.join(".librewolf/console");
  require(
    file(&profile.join("user.js")),
    "Missing separate LibreWolf profile",
  )?;
  plan.insert(".local/share/applications/console-librewolf.desktop".into(),Entry::from(format!(
    "[Desktop Entry]\nName=LibreWolf (Console profile)\nComment=Open Console's separate browser profile\nType=Application\nExec=/usr/bin/librewolf --no-remote --profile \"{}\"\nTerminal=false\nIcon=librewolf\nCategories=Network;WebBrowser;\n",profile.display())));
  Ok(())
}

fn handlers(user: &Account, plan: &mut Plan) -> Result<()> {
  let name = ".config/mimeapps.list";
  let mut settings = Settings::new();
  merge(&mut settings, &optional(user.home.join(name))?)?;
  merge(
    &mut settings,
    &text(user.release.join("files/etc/xdg/mimeapps.list"))?,
  )?;
  settings
    .entry("Default Applications".into())
    .or_default()
    .insert("inode/directory".into(), "console-files.desktop".into());
  plan.insert(name.into(), render(settings));
  Ok(())
}

fn plan(user: &Account, groups: &[&str]) -> Result<Plan> {
  let mut result = Plan::new();
  for group in groups {
    match *group {
      "gtk" => gtk(user, &mut result)?,
      "qt" => qt(user, &mut result)?,
      "terminal" => terminal(user, &mut result)?,
      "handlers" => handlers(user, &mut result)?,
      "launchers" => launchers(user, &mut result)?,
      "services" => services(user, &mut result)?,
      _ => return Err("Unknown desktop setting".into()),
    }
  }
  Ok(result)
}

fn changes(user: &Account, proposed: Plan) -> Result<Plan> {
  let mut todo = Plan::new();
  for (name, item) in proposed {
    match current(&user_path(&user.home, &name)?)? == item {
      true => {}
      false => {
        todo.insert(name, item);
      }
    }
  }
  Ok(todo)
}

pub(super) fn pending(user: &Account, group: &str) -> Result<usize> {
  Ok(changes(user, plan(user, &[group])?)?.len())
}

fn backup(user: &Account, folder: &Path, todo: &Plan) -> Result<Plan> {
  let mut previous = Plan::new();
  let mut files = BTreeMap::new();
  for name in todo.keys() {
    let path = user_path(&user.home, name)?;
    let value = current(&path)?;
    let record = match &value {
      Entry::Absent => json!({}),
      Entry::Link(target) => json!({"link":target.to_str().ok_or("Invalid symlink")?}),
      Entry::Data(bytes) => {
        write(&folder.join("originals").join(name), bytes, 0o600)?;
        json!({"saved":true})
      }
    };
    files.insert(name, record);
    previous.insert(name.clone(), value);
  }
  write(
    &folder.join("files.json"),
    &serde_json::to_vec_pretty(&files)?,
    0o600,
  )?;
  Ok(previous)
}

fn replace(user: &Account, name: &str, item: &Entry) -> Result<()> {
  let path = user_path(&user.home, name)?;
  let mode = match existing(&path)? {
    Some(meta) if meta.is_file() => meta.mode() & 0o777,
    _ => 0o600,
  };
  put(&path, item, mode)
}

fn commit(user: &Account, proposed: Plan, label: &str) -> Result<()> {
  let todo = changes(user, proposed)?;
  match todo.is_empty() {
    true => return Ok(()),
    false => {}
  }
  let state = user.home.join(STATE);
  LocalFiles::run(fs::create_private_folders(&state))?;
  let folder = private(&state, label)?;
  let previous = backup(user, &folder, &todo)?;
  println!("Private backup {}", folder.display());
  let mut done = Vec::new();
  for (name, item) in &todo {
    match replace(user, name, item) {
      Ok(()) => done.push(name),
      Err(error) => {
        for saved in done.into_iter().rev() {
          let value = previous.get(saved).ok_or("Missing backup")?;
          replace(user, saved, value)?;
        }
        return Err(error);
      }
    }
  }
  write(&folder.join("done"), b"", 0o600)?;
  match todo
    .keys()
    .any(|name| name.starts_with(".local/share/applications/"))
  {
    true => {
      let _status = checked(
        program(Program::UpdateDesktopDatabase).arg(user.home.join(".local/share/applications")),
      );
    }
    false => {}
  }
  match todo
    .keys()
    .any(|name| name.starts_with(".config/systemd/user/"))
  {
    true => {
      let _status = checked(program(Program::Systemctl).args(["--user", "daemon-reload"]));
    }
    false => {}
  }
  Ok(())
}

pub(super) fn apply(user: &Account, groups: &[&str]) -> Result<()> {
  commit(user, plan(user, groups)?, "desktop")
}

fn previous(folder: &Path, user: &Account) -> Result<Plan> {
  let files: BTreeMap<String, Value> = serde_json::from_str(&text(folder.join("files.json"))?)?;
  let mut plan = Plan::new();
  for (name, info) in files {
    user_path(&user.home, &name)?;
    let item = match (
      info.get("link").and_then(Value::as_str),
      info.get("saved").and_then(Value::as_bool),
    ) {
      (Some(target), None) => Entry::Link(target.into()),
      (None, Some(true)) => Entry::Data(LocalFiles::run(fs::read(
        folder.join("originals").join(&name),
      ))?),
      (None, None) if info == json!({}) => Entry::Absent,
      _ => return Err("Invalid backup record".into()),
    };
    plan.insert(name, item);
  }
  Ok(plan)
}

pub(super) fn undo(user: &Account) -> Result<()> {
  let mut batches = Vec::new();
  for path in paths(&user.home.join(STATE))? {
    let name = path
      .file_name()
      .and_then(|s| s.to_str())
      .ok_or("Invalid backup name")?;
    match (name.starts_with("desktop-") || name.starts_with("console-desktop-"))
      && file(&path.join("done"))
      && !file(&path.join("undone"))
    {
      true => batches.push((LocalFiles::run(fs::metadata(&path))?.modified()?, path)),
      false => {}
    }
  }
  let (_, folder) = batches
    .into_iter()
    .max()
    .ok_or("No desktop changes left to undo")?;
  let plan = previous(&folder, user)?;
  for name in plan.keys() {
    println!("  {name}");
  }
  match confirm(
    "Restore these paths and back up their current versions first?",
    false,
  )? {
    true => {
      commit(user, plan, "before-undo")?;
      write(&folder.join("undone"), b"", 0o600)
    }
    false => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn repeat_is_empty_and_undo_preserves_preferences_and_links() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let user = crate::tests::user(&tree);
    let original = b"[KFileDialog Settings]\nView Style=Detail\n";
    let qt = user.home.join(".config/kdeglobals");
    write(&qt, original, 0o600)?;
    let link = user.home.join(".config/gtk-3.0/gtk.css");
    put(&link, &Entry::Link("user.css".into()), 0o600)?;
    let groups = ["gtk", "qt", "terminal", "handlers"];
    apply(&user, &groups)?;
    assert!(text(&qt)?.contains("View Style=Detail"));
    assert!(changes(&user, plan(&user, &groups)?)?.is_empty());
    let folders = paths(&user.home.join(STATE))?;
    let folder = folders.first().ok_or("Missing backup")?;
    commit(&user, previous(folder, &user)?, "before-undo")?;
    assert_eq!(current(&qt)?, Entry::Data(original.to_vec()));
    assert_eq!(current(&link)?, Entry::Link("user.css".into()));
    assert!(!file(&user.home.join(".config/gtk-4.0/gtk.css")));
    assert!(user_path(&user.home, "../outside").is_err());
    Ok(())
  }
}
