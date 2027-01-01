//! Installed-image tests. Every guest runs on a private disk.
use super::*;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Program, command_for};
use console_core_number_conversion::{index, indices};
use console_operating_system_processes::Effect;
use disk::{
  Action, BACKUP, FILES, PRIVATE, SESSION, activate, identifier, identity, put, read, record,
};

fn driver(disk: &Path, scenario: &str, seconds: u32) -> Result<()> {
  let driver = std::env::current_exe()?;
  let Ok(mut timeout) = Program::Timeout.command();
  checked(
    timeout
      .arg(seconds.to_string())
      .arg(driver)
      .arg(disk)
      .arg(scenario),
  )
}

fn damage(work: &Path, image: &Path) -> Result<()> {
  driver(image, "consoleos", 1500)?;
  let original = disk::template(image)?;
  damaged_images(&work.join("damaged.img"), &original)
}

fn damaged_images(path: &Path, original: &[u8]) -> Result<()> {
  for (name, sector, value) in [
    ("layout", 0, None),
    ("seat", 1, None),
    ("second draft", 15, None),
    ("program", 16, None),
    ("settings", 9, None),
    ("draft", 11, None),
    ("directory layout", 2, None),
    ("installation prefix", 80, None),
    ("folder", 29, None),
    (
      "unknown package with intact checksum",
      25,
      Some(b"untrusted".as_slice()),
    ),
    ("invalid display with intact checksum", 33, Some(&[0, 100])),
    (
      "invalid workspace with intact checksum",
      37,
      Some(&[1, 2, 255]),
    ),
    ("invalid format with intact checksum", 9, Some(b"CALC\x01?")),
  ] {
    let mut damaged = original.to_vec();
    corrupt(&mut damaged, sector, value)?;
    rejected(path, name, &damaged)?;
  }

  Ok(())
}

fn corrupt(data: &mut [u8], sector: u32, payload: Option<&[u8]>) -> Result<()> {
  let position = sector.checked_mul(512).ok_or("sector overflow")?;
  let Ok(offset) = index(position);

  match payload {
    Some(bytes) => {
      let replacement = record(1, bytes)?;
      put(data, position, &replacement)
    }
    None => {
      let byte = data.get_mut(offset).ok_or("short test disk")?;
      *byte ^= 1;
      Ok(())
    }
  }
}

fn damaged_boot(path: &Path) -> Result<Command> {
  let mode = vm::accelerator("auto")?;
  let mut command = vm::installed(path, vm::Serial::Terminal, mode)?;
  command.args(["-display", "none"]);
  let Ok(mut timeout) = Program::Timeout.command();
  timeout
    .arg("120")
    .arg(command.get_program())
    .args(command.get_args());
  Ok(timeout)
}

fn rejected(path: &Path, name: &str, damaged: &[u8]) -> Result<()> {
  disk::stage(path, damaged)?;
  let mut timeout = damaged_boot(path)?;
  let Ok(start) = SystemMonotonicClock::observe();
  let output = Effect::run(capture_command(COMMAND_BUDGET), &mut timeout)?;
  confirm_rejection(path, name, damaged, &output)?;
  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
  println!(
    "Rejected damaged {name} before launch, disk unchanged ({:.2}s)",
    elapsed.as_secs_f64()
  );
  Ok(())
}

fn confirm_rejection(
  path: &Path,
  name: &str,
  damaged: &[u8],
  output: &std::process::Output,
) -> Result<()> {
  let lines = std::str::from_utf8(&output.stdout)?;
  let current = LocalFiles::run(filesystem::read(path))?;
  let observed = (
    output.status.code(),
    lines.contains("ConsoleOS refused the system disk"),
    lines.contains("Console launcher"),
    current == damaged,
  );
  matches!(observed, (Some(3), true, false, true))
    .then_some(())
    .ok_or_else(|| Failure::from(format!("unsafe boot with damaged {name} {lines}")))?;
  Ok(())
}

fn owners() -> Result<[u8; 512]> {
  disk::verifiers(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\nbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n")
}

pub(super) fn suite(name: &str, image: &Path) -> Result<()> {
  scratch(|work| match name {
    "check" | "installed" => damage(work, image),
    "update-check" | "update" => updates(work, image),
    "recovery-check" => replacement_disk(work, image),
    "accounts-check" => account_suite(work, image, "accounts"),
    "accounts" | "cycles" | "awake" | "long-run" | "panels" | "checkpoint" => {
      account_suite(work, image, name)
    }
    _ => Err(Failure::from("unknown suite")),
  })
}

fn account_suite(work: &Path, image: &Path, mode: &str) -> Result<()> {
  let disk = work.join(SESSION);
  let seat = owners()?;
  disk::provision(work, image, &seat, None)?;
  refuse_reassignment(work, image, &disk)?;
  let seconds = match mode {
    "awake" | "long-run" => 5400,
    _ => 1800,
  };
  driver(&disk, &format!("consoleos-{mode}"), seconds)
}

fn refuse_reassignment(work: &Path, image: &Path, active: &Path) -> Result<()> {
  let before = read(active)?;
  let wrong =
    disk::verifiers(b"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\naaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n")?;

  match disk::provision(work, image, &wrong, Some(&before)) {
    Ok(()) => Err(Failure::from("installer reassigned private sectors")),
    Err(_refused) => {
      let after = read(active)?;
      (after == before)
        .then_some(())
        .ok_or_else(|| Failure::from("installer reassigned private sectors"))
    }
  }
}

fn verify_homes(actual: &[u8], expected: &[u8]) -> Result<()> {
  let Ok(home) = indices(PRIVATE);
  let Ok(files) = indices(FILES);
  let Ok(volumes) = indices(disk::VOLUMES);
  let original = (
    expected.get(home.clone()),
    expected.get(files.clone()),
    expected.get(volumes.clone()),
  );
  let current = (actual.get(home), actual.get(files), actual.get(volumes));
  (current == original)
    .then_some(())
    .ok_or_else(|| Failure::from("lost user sectors"))
}

fn save(path: &Path, records: &[(u32, &[u8; 512])]) -> Result<()> {
  let mut data = read(path)?;

  for (sector, record) in records {
    let position = sector.checked_mul(512).ok_or("sector overflow")?;
    put(&mut data, position, *record)?;
  }

  disk::publish(path, &data, &|_| {})
}

pub(super) fn draft(version: u64, text: &[u8]) -> Result<[u8; 512]> {
  let mut body = [0; 64];
  put(&mut body, 0, text)?;
  record(version, &body)
}

fn install_homes(dir: &Path, image: &Path, seat: &[u8; 512]) -> Result<Vec<u8>> {
  LocalFiles::run(filesystem::create_directory(dir))?;
  let active = dir.join(SESSION);
  disk::provision(dir, image, seat, None)?;
  let a = draft(1, b"alpha")?;
  let b = draft(1, b"bravo")?;
  save(&active, &[(11, &a), (15, &b)])?;
  read(&active)
}

fn homes(dir: &Path, first: &Path, second: &Path) -> Result<()> {
  let seat = owners()?;
  let old = install_homes(dir, first, &seat)?;
  disk::provision(dir, second, &seat, Some(&old))?;
  let active = dir.join(SESSION);
  verify_switch(&active, &old, &seat, Action::Update)?;
  verify_rollback(dir, &active, &old, &seat)
}

fn verify_rollback(dir: &Path, active: &Path, old: &[u8], seat: &[u8; 512]) -> Result<()> {
  let updated = read(active)?;
  rollback(dir, &updated)?;
  verify_switch(active, old, seat, Action::Rollback)?;
  println!("P0-07 retained both private drafts across authenticated update and rollback");
  Ok(())
}

fn rollback(dir: &Path, current: &[u8]) -> Result<()> {
  let previous = read(&dir.join(BACKUP))?;
  activate(dir, previous, Some(current), Action::Rollback, &|_| {})
}

fn verify_switch(active: &Path, old: &[u8], seat: &[u8; 512], action: Action) -> Result<()> {
  let current = read(active)?;
  let owner = identity(&current)?;
  (&owner == seat)
    .then_some(())
    .ok_or("account system did not switch safely")?;
  verify_homes(&current, old)?;
  verify_generation(&current, old, action)?;
  driver(active, "consoleos-homes", 300)
}

fn verify_generation(current: &[u8], old: &[u8], action: Action) -> Result<()> {
  let generation = identifier(current)?;
  let previous = identifier(old)?;
  ((generation == previous) == (action == Action::Rollback))
    .then_some(())
    .ok_or_else(|| Failure::from("account system did not switch safely"))
}

fn verify(path: &Path, id: &str, expected: &[u8]) -> Result<()> {
  let actual = read(path)?;
  let generation = identifier(&actual)?;
  (generation == id).then_some(()).ok_or("mixed generation")?;
  verify_homes(&actual, expected)
}

struct Update {
  initial: PathBuf,
  candidate: PathBuf,
  active: PathBuf,
  backup: PathBuf,
  old: String,
  new: String,
}

impl Update {
  fn build(dir: &Path, blank: &[u8]) -> Result<Self> {
    let initial = dir.join("initial.img");
    let candidate = dir.join("update.img");
    disk::register(dir, blank)?;
    disk::publish(&initial, blank, &|_| {})?;
    image::build(&candidate, "consoleos,effect-smoke")?;
    let old = identifier(blank)?;
    let updated = read(&candidate)?;
    Self::versions(dir, initial, candidate, old, &updated)
  }

  fn versions(
    dir: &Path,
    initial: PathBuf,
    candidate: PathBuf,
    old: String,
    updated: &[u8],
  ) -> Result<Self> {
    let new = identifier(updated)?;
    (old != new).then_some(()).ok_or("need distinct kernels")?;
    Ok(Self {
      initial,
      candidate,
      old,
      new,
      active: dir.join(SESSION),
      backup: dir.join(BACKUP),
    })
  }

  fn install(&self, dir: &Path, blank: Vec<u8>) -> Result<Vec<u8>> {
    homes(&dir.join("homes"), &self.initial, &self.candidate)?;
    activate(dir, blank, None, Action::Install, &|_| {})?;
    let text = draft(1, b"draft-01")?;
    let settings = record(1, &[1, 1, 0])?;
    save(&self.active, &[(11, &text), (37, &settings)])?;
    read(&self.active)
  }

  fn interruptions(&self, dir: &Path, original: &[u8]) -> Result<()> {
    for (phase, id) in [
      ("staging", &self.old),
      ("staged", &self.old),
      ("activated", &self.new),
    ] {
      interrupt(dir, phase)?;
      verify(&self.active, id, original)?;
      verify(&self.backup, &self.old, original)?;
      println!("P0-07 complete generation and draft after interruption at {phase}");
    }

    Ok(())
  }

  fn edit(&self) -> Result<Vec<u8>> {
    let text = draft(2, b"draft-02")?;
    let workspace = record(2, &[2, 1, 1])?;
    save(&self.active, &[(10, &text), (36, &workspace)])?;
    let latest = read(&self.active)?;
    driver(&self.active, "consoleos-recovery", 300)?;
    Ok(latest)
  }

  fn refuse_damage(&self) -> Result<()> {
    let mut damaged = read(&self.candidate)?;
    let byte = damaged.get_mut(8192).ok_or("missing Calculator")?;
    *byte ^= 1;
    LocalFiles::run(whole(&self.candidate, &damaged))?;

    self.verify_damage(&damaged)
  }

  fn verify_damage(&self, damaged: &[u8]) -> Result<()> {
    match read(&self.candidate) {
      Ok(_) => Err(Failure::from("damaged candidate accepted")),
      Err(_refused) => {
        let after = LocalFiles::run(filesystem::read(&self.candidate))?;
        (after == damaged)
          .then_some(())
          .ok_or_else(|| Failure::from("damaged candidate changed"))
      }
    }
  }

  fn refuse_downgrade(&self, dir: &Path, latest: &[u8]) -> Result<()> {
    let mut legacy = read(&self.initial)?;
    put(&mut legacy, disk::FORMAT.start, b"APPS0003")?;
    put(&mut legacy, disk::VOLUMES.start, &[0; 512])?;
    disk::register(dir, &legacy)?;

    match activate(dir, legacy, Some(latest), Action::Update, &|_| {}) {
      Ok(()) => Err(Failure::from("lost workspace")),
      Err(_refused) => verify(&self.active, &self.new, latest),
    }
  }

  fn recover(&self, dir: &Path, original: &[u8], latest: &[u8]) -> Result<()> {
    self.refuse_damage()?;
    verify(&self.active, &self.new, latest)?;
    self.refuse_downgrade(dir, latest)?;
    verify(&self.backup, &self.old, original)?;
    println!("P0-07 refused a format downgrade that would drop the workspace");
    rollback(dir, latest)?;
    self.reopen(latest)
  }

  fn reopen(&self, latest: &[u8]) -> Result<()> {
    verify(&self.active, &self.old, latest)?;
    driver(&self.active, "consoleos-recovery", 300)?;
    println!("P0-07 rolled back to the original kernel and reopened the newer draft");
    Ok(())
  }
}

fn interrupt(dir: &Path, phase: &str) -> Result<()> {
  let executable = std::env::current_exe()?;
  let Ok(mut command) = command_for(executable);
  command
    .args(["--distribution", "interrupt"])
    .arg(dir)
    .arg(phase);
  let exit = Effect::run(command_status(COMMAND_BUDGET.time), &mut command)?;
  (exit.code() == Some(73))
    .then_some(())
    .ok_or_else(|| Failure::from(format!("missed interruption at {phase}")))
}

fn updates(dir: &Path, source: &Path) -> Result<()> {
  let blank = disk::template(source)?;
  let update = Update::build(dir, &blank)?;
  let original = update.install(dir, blank)?;
  update.interruptions(dir, &original)?;
  let latest = update.edit()?;
  update.recover(dir, &original, &latest)
}

fn measurement(tail: &str) -> Result<(u32, u64)> {
  let (trial, time) = tail
    .split_once(" exchanges=20000 elapsed_ns=")
    .ok_or("invalid benchmark")?;
  let nanos = time
    .split_whitespace()
    .next()
    .ok_or("missing elapsed time")?;
  let number = trial.parse()?;
  let elapsed = nanos.parse()?;
  Ok((number, elapsed))
}

pub(super) enum Transport {
  Linux,
  Queued,
  Direct,
}

impl Transport {
  fn label(self) -> std::result::Result<&'static str, Never> {
    Ok(match self {
      Self::Linux => "unix-stream",
      Self::Queued => "channel-queued",
      Self::Direct => "channel-direct",
    })
  }
}

pub(super) fn median(log: &str, transport: Transport) -> Result<Duration> {
  let Ok(path) = transport.label();
  let prefix = format!("IPC {path} trial=");
  let mut trials = Vec::new();

  for (_, tail) in log.lines().flat_map(|line| line.split_once(&prefix)) {
    let trial = measurement(tail)?;
    trials.push(trial);
  }

  trials.sort_unstable();
  trials
    .iter()
    .map(|(i, _)| *i)
    .eq(0..7)
    .then_some(())
    .ok_or("invalid trials")?;
  trials
    .iter()
    .all(|(_, ns)| *ns > 0)
    .then_some(())
    .ok_or("invalid trials")?;

  trials.sort_unstable_by_key(|(_, time)| *time);
  let median_trial = trials.get(3).ok_or("missing median")?;
  let ns = median_trial.1;
  let elapsed = Duration::from_nanos(ns);
  let latency = elapsed.as_secs_f64() * 50_000.0;
  println!("{path} {latency:.1} ns per round trip (median of seven trial means)");
  Ok(elapsed)
}

const LINUX_ECHO: &str = "target/consoleos/linux-echo";

fn compile_echo() -> Result<()> {
  let Ok(mut compiler) = Program::Rustc.command();
  checked(compiler.args([
    "--edition=2024",
    "-O",
    "crates/console-operating-system-consoleos/distribution/linux_echo.rs",
    "-o",
    LINUX_ECHO,
  ]))
}

fn measure(cpu: &str, args: &[&str], log: &Path) -> Result<String> {
  let Ok(mut taskset) = command_for("taskset");
  taskset.args(["--cpu-list", cpu]).args(args);
  let out = Effect::run(capture_command(COMMAND_BUDGET), &mut taskset)?;
  LocalFiles::run(whole(log, &out.stdout))?;
  let stderr = std::str::from_utf8(&out.stderr)?;
  out
    .status
    .success()
    .then_some(())
    .ok_or_else(|| Failure::from(format!("benchmark failed {stderr}")))?;
  String::from_utf8(out.stdout).map_err(Failure::from)
}

pub(super) fn benchmark() -> Result<()> {
  let status = LocalFiles::run(filesystem::read_text("/proc/self/status"))?;
  let cpu = status
    .lines()
    .find_map(|s| s.strip_prefix("Cpus_allowed_list:"))
    .and_then(|s| s.trim().split([',', '-']).next())
    .ok_or("no available CPU")?;
  let mode = vm::accelerator("auto")?;
  println!("CPU {cpu}, QEMU {mode}");
  compile_echo()?;
  let acceleration = acceleration(mode)?;
  compare(cpu, acceleration)
}

fn acceleration(mode: &str) -> Result<Acceleration> {
  Ok(match mode {
    "kvm" => Acceleration::Kvm,
    "tcg" => Acceleration::Tcg,
    _ => return Err(Failure::from("unknown benchmark mode")),
  })
}

enum Acceleration {
  Kvm,
  Tcg,
}

fn compare(cpu: &str, acceleration: Acceleration) -> Result<()> {
  let out = Path::new(OUT);
  let host = measure(cpu, &[LINUX_ECHO], &out.join("linux.log"))?;
  let linux = median(&host, Transport::Linux)?;
  let (mode, log) = match acceleration {
    Acceleration::Tcg => ("tcg", out.join("tcg.log")),
    Acceleration::Kvm => ("kvm", out.join("kvm.log")),
  };
  let guest = measure(cpu, &["just", "kernel-ipc-benchmark", mode], &log)?;
  report(acceleration, &guest, linux)
}

fn report(acceleration: Acceleration, guest: &str, linux: Duration) -> Result<()> {
  median(guest, Transport::Queued)?;
  let direct = median(guest, Transport::Direct)?;

  match acceleration {
    Acceleration::Tcg => {
      println!("Software emulation timings cannot establish relative native speed.")
    }
    Acceleration::Kvm => println!(
      "Virtualized direct channel / host Linux stream latency {:.2}x",
      direct.as_secs_f64() / linux.as_secs_f64()
    ),
  }

  Ok(())
}

fn replacement_disk(work: &Path, image: &Path) -> Result<()> {
  let seat = owners()?;
  let old = work.join("original");
  let new = work.join("replacement");
  let backup = work.join("external.backup");
  install_homes(&old, image, &seat)?;
  let original = old.join(SESSION);
  let format = record(1, b"CALC\x01S")?;
  let layout = record(1, &[1, 1, 0])?;
  save(&original, &[(9, &format), (37, &layout)])?;
  driver(&original, "consoleos-homes", 300)?;
  let expected = read(&original)?;
  disk::recovery::run("backup", &old, &backup)?;
  LocalFiles::run(filesystem::remove_folder_tree(&old))?;
  LocalFiles::run(filesystem::create_directory(&new))?;
  disk::provision(&new, image, &seat, None)?;
  let active = new.join(SESSION);
  let fresh = read(&active)?;
  let generation = identifier(&fresh)?;
  disk::recovery::run("restore", &new, &backup)?;
  verify(&active, &generation, &expected)?;
  driver(&active, "consoleos-homes", 300)?;
  println!("Recovered both users on a new installation after removing the original disk");
  Ok(())
}
