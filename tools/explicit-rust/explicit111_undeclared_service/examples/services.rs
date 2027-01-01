use console_core_state_machine::{EffectCollector, EffectDependencies, Never, Service};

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
      let _ = console_operating_system_atomic_writes::LocalFiles::run(
        |_: &mut console_operating_system_atomic_writes::LocalFiles| Ok::<(), ()>(()),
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

impl console_core_state_machine::MultiEffectMachine for Decision {
  type Input = ();
  type State = ();
  type Request = ();
  type Effect = Never;

  fn initialize(
    _: &(),
    _: Option<()>,
    _: &mut impl EffectCollector<Never>,
  ) -> Result<(), Never> {
    save();
    Ok(())
  }

  #[doc = "Uses services `Clock`."]
  fn handle(_: (), _: (), _: &mut impl EffectCollector<Never>) -> Result<(), Never> {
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
    let _ = console_operating_system_atomic_writes::LocalFiles::run(
      |_: &mut console_operating_system_atomic_writes::LocalFiles| Ok::<(), ()>(()),
    );
    Ok(console_core_state_machine::SingleTransition { state: (), effect: None })
  }
}

impl Decision {
  fn handle() {
    save();
  }
}

#[doc = "Uses no services."]
#[doc = "Reject unknown services."]
mod complete {
  pub fn callback(work: fn()) {
    work();
  }

  pub fn helper() {
    external();
  }

  fn external() {
    let _ = console_core_state_machine::Queue::<super::Never>::unbounded();
  }

  pub fn network() {
    let _ = std::net::TcpStream::connect("localhost:80");
  }

  pub fn configuration() {
    let _ = std::env::var("HOME");
  }

  pub fn pure() {
    super::builders();
  }
}

trait Lookup {
  fn opaque(&self);

  #[doc = "Uses no services."]
  fn checked(&self);
}

#[doc = "Uses no services."]
#[doc = "Reject unknown services."]
fn indirect_service(reader: &dyn Lookup) {
  reader.checked();
  reader.opaque();
}

#[doc = "Reject unknown services."]
fn interpret_with_callback(work: Work, callback: fn()) {
  match work {
    Work::Idle => callback(),
    _ => {}
  }
}

trait TimeSource {
  #[doc = "Uses services `Clock`."]
  fn now(&self);
}

struct Fixed;

impl TimeSource for Fixed {
  fn now(&self) {}
}

#[doc = "Uses no services."]
#[doc = "Reject unknown services."]
fn concrete_provider() {
  Fixed.now();
}

#[doc = "Reject unknown services."]
impl Fixed {
  fn unknown_callback(&self, callback: fn()) {
    callback();
  }
}

enum Misdeclared {
  Save,
}

impl EffectDependencies for Misdeclared {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Save => &[Service::Clock],
    })
  }
}

fn misdeclared_dispatch(effect: Misdeclared) {
  match effect {
    Misdeclared::Save => save(),
  }
}

struct Unresolved(fn());

impl EffectDependencies for Unresolved {
  fn services(&self) -> Result<&'static [Service], Never> {
    (self.0)();
    Ok(&[])
  }
}
