//! Evaluate the 19 installed-image cases from independent suite logs.
use console_device_external_programs::ExternalCommand as _;
use super::*;

pub(super) const CASES: &[(&str, &[&str], &str)] = &[
  ("A1", &["installed", "cycles"], ""),
  (
    "A2",
    &["accounts", "cycles", "installed", "checkpoint"],
    "Wi-Fi and kernel-managed whole-session hibernation",
  ),
  ("P0-01", &["installed"], ""),
  ("P0-02", &["accounts", "panels", "awake", "long-run"], ""),
  ("P0-03", &["installed", "cycles"], ""),
  ("P0-04", &["installed"], ""),
  ("P0-05", &["installed"], ""),
  ("P0-06", &["panels"], ""),
  ("P0-07", &["installed", "update"], ""),
  ("P0-08", &["accounts"], ""),
  ("P0-09", &["recovery-check"], ""),
  ("P1-01", &["installed"], ""),
  ("P1-02", &["accounts"], ""),
  (
    "P1-03",
    &["panels"],
    "Music player and paired Bluetooth headset routing",
  ),
  ("P1-04", &["installed", "panels"], ""),
  (
    "P1-05",
    &["panels"],
    "Handheld controller and touchpad hardware",
  ),
  (
    "P1-06",
    &["panels"],
    "Physical backlight, battery and AC transitions",
  ),
  ("P1-07", &["accounts"], ""),
  ("P1-08", &["installed"], ""),
];
pub(super) const MARKERS: &[(&str, &[&str])] = &[
  (
    "recovery-check",
    &[
      "Verified backup of",
      "Verified restore of",
      "Recovered both users on a new installation after removing the original disk",
    ],
  ),
  (
    "installed",
    &[
      "P0-01",
      "A1 fresh reader",
      "A2 cold layout",
      "P0-03 replacement checkpoint Reopened",
      "P0-03 replacement checkpoint Full",
      "P0-03 replacement checkpoint Published",
      "P0-04",
      "P0-05",
      "P1-01",
      "P1-04",
      "P1-08 full disk",
      "P1-08 live app",
      "A1 installed views switched",
      "P0-01 verified rotated framebuffer for 12+34 = 4.6e1",
      "Rejected damaged invalid display",
      "Rejected damaged invalid workspace",
      "Rejected damaged installation prefix",
    ],
  ),
  (
    "accounts",
    &[
      "A2 lock",
      "A2 recovered focused HTML input",
      "A2 Ethernet resolved",
      "P0-08",
      "P1-02",
      "P1-07",
      "P0-02 second account",
    ],
  ),
  (
    "panels",
    &[
      "P0-02 sign-out from the external display",
      "P0-06",
      "P1-03 PCM peak",
      "P1-04",
      "P1-05",
      "P1-06 external frame",
      "P1-06 verified text scale",
    ],
  ),
  (
    "update",
    &[
      "interruption at staging",
      "interruption at staged",
      "interruption at activated",
      "P0-07 rolled back",
      "P0-07 retained both private drafts",
    ],
  ),
  (
    "checkpoint",
    &[
      "A2 VM saved while suspended and source QEMU exited",
      "A2 VM restored live child, account lock, both fields, positions, HTML pixels and new server bytes",
    ],
  ),
  ("cycles", &["A1/A2 ten suspend"]),
  (
    "awake",
    &["P0-02 Awake accepted fresh input past minute 31"],
  ),
  (
    "long-run",
    &["P0-02 LongRun accepted fresh input past minute 31"],
  ),
];

#[derive(Clone, Copy)]
pub(super) struct Suite(pub(super) &'static str);

impl Suite {
  pub(super) fn validate(self, log: &str, elapsed: Duration) -> Result<()> {
    let (_, markers) = MARKERS
      .iter()
      .find(|(suite, _)| *suite == self.0)
      .ok_or("unknown suite")?;

    for marker in *markers {
      log
        .contains(marker)
        .then_some(())
        .ok_or_else(|| Failure::from(format!("missing evidence {marker}")))?;
    }

    self.confirm(log, elapsed)
  }

  fn confirm(self, log: &str, elapsed: Duration) -> Result<()> {
    match self.0 {
      "installed" => (log.matches("Rejected damaged ").count() == 13)
        .then_some(())
        .ok_or_else(|| Failure::from("incomplete damage checks")),
      "awake" | "long-run" => self.timed(log, elapsed),
      "cycles" => receipts(log, Session::Cycles),
      "recovery-check" => {
        let (before, after) = log.split_once("Verified backup of").ok_or("missing backup")?;
        let (_, reboot) = after.split_once("Verified restore of").ok_or("missing restore")?;
        let opened = "P0-07 each account reopened its own draft and signed out";
        (before.contains(opened) && reboot.contains(opened))
          .then_some(())
          .ok_or_else(|| Failure::from("missing pre-backup or post-restore account check"))
      }
      _ => Ok(()),
    }
  }

  fn timed(self, log: &str, elapsed: Duration) -> Result<()> {
    (elapsed >= Duration::from_secs(1860))
      .then_some(())
      .ok_or("timed session too short")?;
    let session = match self.0 {
      "awake" => Session::Awake,
      "long-run" => Session::LongRun,
      _ => return Err(Failure::from("unknown timed suite")),
    };
    receipts(log, session)
  }
}

enum Session {
  Awake,
  LongRun,
  Cycles,
}

fn receipts(log: &str, session: Session) -> Result<()> {
  let label = match session {
    Session::Awake => "Awake",
    Session::LongRun => "LongRun",
    Session::Cycles => "Cycles",
  };
  let prefix = format!("{label} session confirmed revision ");
  let receipts = log.lines().flat_map(|line| line.strip_prefix(&prefix));
  receipts
    .eq((1..=10).map(|i| i.to_string()))
    .then_some(())
    .ok_or("incomplete session receipts")?;
  ["Deliberate sign-out", "Cold boot reopened revision 10"]
    .iter()
    .all(|text| log.contains(text))
    .then_some(())
    .ok_or_else(|| Failure::from("incomplete session receipts"))
}

struct Evidence<'a> {
  failed: Vec<&'a str>,
  skipped: Vec<&'a str>,
}

impl<'a> Evidence<'a> {
  fn collect(suites: &Value, required: &[&'a str]) -> std::result::Result<Self, Never> {
    let mut evidence = Self {
      failed: Vec::new(),
      skipped: Vec::new(),
    };

    for &name in required {
      match suites.get(name) {
        None => evidence.skipped.push(name),
        Some(item) => match item.get("status").and_then(Value::as_str) {
          Some("pass") => {}
          Some(_) | None => evidence.failed.push(name),
        },
      }
    }

    Ok(evidence)
  }

  fn outcome(&self, gap: &str) -> std::result::Result<(&'static str, String), Never> {
    Ok(
      match (self.failed.as_slice(), self.skipped.as_slice(), gap) {
        ([_, ..], _, _) => (
          "fail",
          format!("Required suite failed {:?}. See logs.", self.failed),
        ),
        ([], [_, ..], _) => ("blocked", format!("Run with --long for {:?}", self.skipped)),
        ([], [], "") => ("pass", String::new()),
        ([], [], reason) => ("unsupported", String::from(reason)),
      },
    )
  }
}

pub(super) fn record(
  suites: &Value,
  required: &[&str],
  gap: &str,
) -> std::result::Result<Value, Never> {
  let Ok(evidence) = Evidence::collect(suites, required);
  let Ok((status, reason)) = evidence.outcome(gap);
  Ok(json!({"status":status,"evidence":required,"reason":reason}))
}

struct Runner<'a> {
  dir: &'a Path,
  build: &'a str,
  image: PathBuf,
  driver: PathBuf,
}

impl Runner<'_> {
  fn verify_build(&self, phase: &'static str) -> Result<()> {
    let data = disk::template(&self.image)?;
    let Ok(actual) = digest(&data);
    (actual == self.build)
      .then_some(())
      .ok_or_else(|| Failure::from(format!("template changed {phase} run")))
  }

  fn launch(&self, suite: Suite, log: &File) -> Result<()> {
    let timeout = match suite.0 {
      "awake" | "long-run" => "5500",
      _ => "1900",
    };
    let stdout = log.try_clone()?;
    let stderr = log.try_clone()?;
    let Ok(mut command) = console_device_external_programs::Program::Timeout.command();
    checked(
      command
        .arg(timeout)
        .arg(&self.driver)
        .args(["--distribution", "suite", suite.0])
        .arg(&self.image)
        .stdout(stdout)
        .stderr(stderr),
    )
  }

  fn test(&self, suite: Suite, log: &File, path: &Path, start: Instant) -> Result<()> {
    self.verify_build("before")?;
    self.launch(suite, log)?;
    self.verify_build("during")?;
    let output = LocalFiles::run(filesystem::read(path))?;
    let Ok(duration) = SystemMonotonicClock::elapsed_since(start);
    let text = std::str::from_utf8(&output)?;
    suite.validate(text, duration)
  }

  fn exercise(&self, suite: Suite) -> Result<Value> {
    let name = suite.0;
    let filename = Component::checked(format!("{name}.log"))?;
    let path = self.dir.join(&filename);
    let log = LocalFiles::run(filesystem::open_staged_copy(&path))?;
    let Ok(start) = SystemMonotonicClock::observe();
    println!("Starting {name} ({})", path.display());

    let result = self.test(suite, &log, &path, start);
    let (status, failure) = suite_status(&log, result)?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
    let seconds = elapsed.as_secs_f64();
    println!("{name} {status} ({seconds:.2}s)");
    let hash = checksum(&path)?;
    Ok(
      json!({"status":status,"log":filename.0,"seconds":seconds,"failure":failure,"log_sha256":hash}),
    )
  }

  fn batch(&self, names: &[Suite], suites: &mut serde_json::Map<String, Value>) -> Result<()> {
    let width = u32::try_from(names.len())?;
    let Ok(budget) = console_operating_system_workers::Cores::for_batch(width);
    let results = budget
      .run(console_operating_system_workers::map_with_threads(
        names,
        |&suite| self.exercise(suite).map_err(|error| error.to_string()),
      ))
      .map_err(|_| "suite panicked")?;

    for (name, result) in names.iter().zip(results) {
      let item = result?;
      suites.insert(String::from(name.0), item);
    }

    Ok(())
  }

  fn execute(&self, selection: Selection) -> Result<Value> {
    const NORMAL: &[&[Suite]] = &[
      &[Suite("installed"), Suite("cycles")],
      &[Suite("accounts"), Suite("panels")],
      &[Suite("update"), Suite("checkpoint")],
      &[Suite("recovery-check")],
    ];
    const LONG: &[&[Suite]] = &[
      &[
        Suite("awake"),
        Suite("long-run"),
        Suite("installed"),
        Suite("cycles"),
      ],
      &[
        Suite("accounts"),
        Suite("panels"),
        Suite("update"),
        Suite("checkpoint"),
        Suite("recovery-check"),
      ],
    ];
    let batches = match selection {
      Selection::Normal => NORMAL,
      Selection::Long => LONG,
    };
    let mut suites = serde_json::Map::new();

    for batch in batches {
      self.batch(batch, &mut suites)?;
    }

    Ok(Value::Object(suites))
  }
}

fn suite_status(mut log: &File, result: Result<()>) -> Result<(&'static str, Option<String>)> {
  match result {
    Ok(()) => Ok(("pass", None)),
    Err(error) => {
      writeln!(log, "{error}")?;
      Ok(("fail", Some(error.to_string())))
    }
  }
}

struct Component(String);

impl Component {
  fn checked(text: String) -> Result<Self> {
    let path = Path::new(&text);
    (path.file_name() == Some(path.as_os_str()))
      .then_some(Self(text))
      .ok_or_else(|| Failure::from("invalid report name"))
  }
}

impl AsRef<Path> for Component {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

#[derive(Clone, Copy)]
enum Selection {
  Normal,
  Long,
}

#[derive(Clone, Copy)]
enum Requirements {
  Available,
  All,
}

struct Options<'a> {
  selection: Selection,
  requirements: Requirements,
  source: &'a Path,
}

impl<'a> Options<'a> {
  fn parse(flags: &'a [String]) -> Result<Option<Self>> {
    let mut options = Self {
      selection: Selection::Normal,
      requirements: Requirements::Available,
      source: Path::new(IMAGE),
    };
    let mut args = flags.iter().map(String::as_str);

    for _ in flags {
      let flag = match args.next() {
        Some("--help" | "-h") => return Ok(None),
        Some(word) => word,
        None => break,
      };
      options.apply(flag, &mut args)?;
    }

    Ok(Some(options))
  }

  fn apply(&mut self, flag: &str, args: &mut impl Iterator<Item = &'a str>) -> Result<()> {
    match flag {
      "--long" => self.selection = Selection::Long,
      "--require-all" => self.requirements = Requirements::All,
      "--image" => {
        let file = args.next().ok_or("missing image")?;
        self.source = Path::new(file);
      }
      _ => return Err(Failure::from(format!("unknown acceptance flag {flag}"))),
    }

    Ok(())
  }
}

impl Requirements {
  fn check(self, suites: &Value) -> Result<(Value, Result<()>)> {
    let mut cases = serde_json::Map::new();
    let mut outcome = Ok(());

    for &(name, required, gap) in CASES {
      let Ok(item) = record(suites, required, gap);
      let status = item
        .get("status")
        .and_then(Value::as_str)
        .ok_or("missing case status")?;
      let reason = item.get("reason").ok_or("missing case reason")?;
      println!("{name} \"{status}\" {reason}");

      match (self, status) {
        (_, "pass") | (Self::Available, "blocked" | "unsupported") => {}
        _ => outcome = Err(Failure::from("acceptance requirements not met")),
      }

      cases.insert(String::from(name), item);
    }

    Ok((Value::Object(cases), outcome))
  }
}

fn prepare_image(work: &Path, data: &[u8]) -> Result<PathBuf> {
  let path = work.join("template.img");
  disk::register(work, data)?;
  disk::publish(&path, data, &|_| {})?;
  image::audit(&path)?;
  Ok(path)
}

fn run_suites(
  work: &Path,
  data: &[u8],
  dir: &Path,
  build: &str,
  selection: Selection,
) -> Result<(Value, String)> {
  let image = prepare_image(work, data)?;
  let driver = work.join("kernel-usb");
  let executable = std::env::current_exe()?;
  LocalFiles::run(filesystem::copy(executable, &driver))?;
  let hash = checksum(&driver)?;
  let runner = Runner {
    dir,
    build,
    image,
    driver,
  };
  let suites = runner.execute(selection)?;
  Ok((suites, hash))
}

fn save(dir: &Path, report: &Value) -> Result<()> {
  let path = dir.join("results.json");
  let mut encoded = serde_json::to_vec_pretty(report)?;
  encoded.push(b'\n');
  LocalFiles::run(whole(&path, &encoded))?;
  println!("{}", path.display());
  Ok(())
}

fn report_directory(data: &[u8]) -> Result<(Component, PathBuf)> {
  let Ok(hash) = digest(data);
  let build = Component::checked(hash)?;
  let root = Path::new(OUT).join("acceptance").join(&build);
  LocalFiles::run(filesystem::create_folders(&root))?;
  let dir = LocalTemporaryDirectories::run(private_under(&root, "run"))?;
  Ok((build, dir))
}

fn evaluate(options: Options<'_>) -> Result<()> {
  let data = disk::template(options.source)?;
  let (build, dir) = report_directory(&data)?;
  println!("Installed QEMU image {}", build.0);
  let (suites, driver_hash) =
    scratch(|work| run_suites(work, &data, &dir, &build.0, options.selection))?;
  let (cases, outcome) = options.requirements.check(&suites)?;
  let report = json!({"target":"installed QEMU x86-64 Q35","sha256":build.0,"driver_sha256":driver_hash,
     "suites":suites,"cases":cases});
  save(&dir, &report)?;
  outcome
}

pub(super) fn run(flags: &[String]) -> Result<()> {
  let requested = Options::parse(flags)?;

  match requested {
    Some(options) => evaluate(options),
    None => {
      println!("ConsoleOS acceptance [--image FILE] [--long] [--require-all]");
      Ok(())
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn options_reject_missing_images_and_preserve_help() -> Result<()> {
    let flags = ["--require-all", "--image", "test.img", "--long"].map(String::from);
    let options = Options::parse(&flags)?.ok_or("missing options")?;
    assert_eq!(options.source, Path::new("test.img"));
    assert!(matches!(options.selection, Selection::Long));
    assert!(matches!(options.requirements, Requirements::All));
    assert!(Options::parse(&[String::from("--image")]).is_err());
    assert!(Options::parse(&[String::from("--unknown")]).is_err());
    assert!(Options::parse(&[String::from("--help")])?.is_none());
    Ok(())
  }

  #[test]
  fn report_names_stay_in_the_report_directory() {
    assert!(Component::checked(String::from("installed.log")).is_ok());
    for name in ["", "..", ".", "/tmp.log", "../escape", "a/b", "a/"] {
      assert!(Component::checked(String::from(name)).is_err());
    }
  }

  #[test]
  fn missing_results_block_strict_acceptance_and_failures_block_both() -> Result<()> {
    let empty = json!({});
    let (_, available) = Requirements::Available.check(&empty)?;
    available?;
    let (_, strict) = Requirements::All.check(&empty)?;
    assert!(strict.is_err());
    let failed = json!({"installed":{"status":"fail"}});
    for requirements in [Requirements::Available, Requirements::All] {
      let (_, outcome) = requirements.check(&failed)?;
      assert!(outcome.is_err());
    }
    Ok(())
  }
}
