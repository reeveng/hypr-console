use super::{Command, Path, Result, run};
use std::fs::{self, File};
use std::process::Stdio;

fn install(source: &Path, name: &str) -> Result<()> {
  let path = Path::new("root").join(name.trim_start_matches('/'));
  let parent = path.parent().ok_or("missing parent")?;
  fs::create_dir_all(parent)?;
  fs::copy(source, &path)?;
  Ok(())
}

fn binary(source: &Path, name: &str) -> Result<()> {
  install(source, name)?;
  let output = Command::new("ldd").arg(source).output()?;

  if !output.status.success() {
    return Err("cannot enumerate guest libraries".into());
  }

  for library in std::str::from_utf8(&output.stdout)?.split_whitespace() {
    if library.starts_with('/') {
      install(Path::new(library), library)?;
    }
  }

  Ok(())
}

pub(super) fn prepare(kernel: &Path) -> Result<()> {
  fs::create_dir("driver")?;
  fs::create_dir("root")?;

  for directory in ["dev", "proc", "sys", "run", "tmp", "etc", "bin", "var/run"] {
    fs::create_dir_all(Path::new("root").join(directory))?;
  }

  fs::write("root/console-driver-test", b"")?;
  certificate()?;
  let executable = std::env::current_exe()?;
  binary(&executable, "init")?;

  for name in [
    "mount",
    "insmod",
    "iw",
    "ip",
    "wpa_supplicant",
    "wpa_cli",
    "stty",
  ] {
    binary(&Path::new("/usr/bin").join(name), &format!("bin/{name}"))?;
  }

  for name in ["regulatory.db", "regulatory.db.p7s"] {
    install(
      &Path::new("/usr/lib/firmware").join(name),
      &format!("lib/firmware/{name}"),
    )?;
  }

  install_modules(kernel)?;
  run(
    Command::new("bsdtar")
      .args([
        "--format=newc",
        "-cf",
        "driver/linux.cpio",
        "-C",
        "root",
        ".",
      ])
      .stdin(Stdio::null()),
  )
}

fn certificate() -> Result<()> {
  run(Command::new("openssl").args([
    "req",
    "-x509",
    "-newkey",
    "ec",
    "-pkeyopt",
    "ec_paramgen_curve:prime256v1",
    "-nodes",
    "-days",
    "2",
    "-subj",
    "/CN=console.test",
    "-addext",
    "subjectAltName=DNS:console.test",
    "-addext",
    "basicConstraints=critical,CA:FALSE",
    "-keyout",
    "driver/key.pem",
    "-outform",
    "DER",
    "-out",
    "root/server.der",
  ]))?;
  run(Command::new("openssl").args([
    "pkcs8",
    "-topk8",
    "-nocrypt",
    "-in",
    "driver/key.pem",
    "-outform",
    "DER",
    "-out",
    "root/key.der",
  ]))?;
  Ok(())
}

fn install_modules(kernel: &Path) -> Result<()> {
  let release = kernel.file_name().ok_or("missing kernel release")?;
  let mut list = String::new();

  for driver in ["aesni_intel", "ccm", "cmac", "mac80211_hwsim"] {
    let modules = Command::new("modprobe")
      .args(["--show-depends", "-S"])
      .arg(release)
      .arg(driver)
      .output()?;

    if !modules.status.success() {
      return Err(format!("missing {driver} or its dependencies").into());
    }

    for line in std::str::from_utf8(&modules.stdout)?.lines() {
      if let Some(path) = line
        .strip_prefix("insmod ")
        .and_then(|v| v.split_whitespace().next())
      {
        let name = Path::new(path)
          .file_stem()
          .and_then(|v| v.to_str())
          .ok_or("invalid module")?;

        if list.lines().any(|existing| existing == name) {
          continue;
        }

        run(
          Command::new("zstd")
            .args(["-dqfc", path])
            .stdout(File::create(Path::new("root").join(name))?),
        )?;
        list.push_str(name);
        list.push('\n');
      }
    }
  }

  fs::write("root/modules", list)?;
  Ok(())
}
