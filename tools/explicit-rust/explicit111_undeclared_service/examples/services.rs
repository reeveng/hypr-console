use console_core_state_machine::{EffectDependencies, Never, Service};

enum Work {
  Save,
  Read(u8),
  Report,
  Idle,
}

fn interpret(work: Work) {
  match work {
    Work::Save => save(),
    Work::Read(0..=255) | Work::Report => {
      let _ = std::fs::read("report");
    }
    Work::Idle => {
      let _later = || save();
      dispatch(Other::Load);
    }
  }
}

fn save() {
  write_file();
}

fn write_file() {
  let _ = std::fs::write("state", []);
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Idle | Self::Save => &[],
      Self::Read(_) => &[Service::FileSystem],
      Self::Report => &[Service::Console],
    })
  }
}

enum Other {
  Load,
  Launch { name: String },
}

impl EffectDependencies for Other {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem])
  }
}

fn dispatch(other: Other) {
  match other {
    Other::Load => {
      let _ = std::fs::read("other");
    }
    Other::Launch { name } => {
      let _ = std::process::Command::new(name).status();
    }
  }
}

fn main() {
  interpret(Work::Idle);
  deterministic::run();
  deterministic::nested::read();
  restricted();
  let _ = (Work::Save, Work::Read(0), Work::Report);
  let _ = Other::Launch {
    name: String::new(),
  };
}

#[doc = "Uses no services."]
mod deterministic {
  pub fn run() {
    super::save();
  }

  pub mod nested {
    pub fn read() {
      let _ = console_core_atomic_writes::LocalFiles::run(
        |_: &mut console_core_atomic_writes::LocalFiles| Ok::<(), ()>(()),
      );
    }
  }
}

#[doc = "Uses services `Clock`."]
fn restricted() {
  let _ = std::time::Instant::now();
  let _ = std::fs::read("file");
}

fn guarded(work: Work) {
  match work {
    Work::Idle if present() => {}
    Work::Read(_) if present() => {}
    Work::Report => {
      let _ = std::fs::OpenOptions::new().read(true).open("report");
    }
    _ => {}
  }
}

fn present() -> bool {
  std::path::Path::new("settings").exists()
}

#[doc = "Uses no services."]
fn builders() {
  let _ = std::fs::OpenOptions::new().read(true);
  let _ = std::process::Command::new("example");
}

struct Decision;

impl console_core_state_machine::Machine for Decision {
  type Input = ();
  type State = ();
  type Request = ();
  type Effect = Never;

  fn initialize(
    _: &(),
    _: Option<()>,
    _: &mut console_core_state_machine::Queue<Never>,
  ) -> Result<(), Never> {
    save();
    Ok(())
  }

  #[doc = "Uses services `Clock`."]
  fn handle(_: (), _: (), _: &mut console_core_state_machine::Queue<Never>) -> Result<(), Never> {
    let _ = std::time::Instant::now();
    Ok(())
  }
}

impl console_core_state_machine::SingleEffectMachine for Decision {
  type Input = ();
  type State = ();
  type Request = ();
  type Effect = Work;

  fn initialize(
    _: &(),
    _: Option<()>,
  ) -> Result<console_core_state_machine::SingleTransition<(), Work>, Never> {
    Ok(console_core_state_machine::SingleTransition { state: (), effect: Some(Work::Read(0)) })
  }

  fn handle(
    _: (),
    _: (),
  ) -> Result<console_core_state_machine::SingleTransition<(), Work>, Never> {
    let _ = console_core_atomic_writes::LocalFiles::run(
      |_: &mut console_core_atomic_writes::LocalFiles| Ok::<(), ()>(()),
    );
    Ok(console_core_state_machine::SingleTransition { state: (), effect: None })
  }
}

impl Decision {
  fn handle() {
    save();
  }
}
