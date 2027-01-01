use console_device_applications::service::{self, Availability, Effect, Launcher, Trash};
use console_core_never::Never;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Application {
  Browser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct File(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Busy;

#[derive(Debug, Default, PartialEq, Eq)]
enum TrashSlot {
  #[default]
  Empty,
  Claimed(File),
}

#[derive(Default)]
struct Desktop {
  launched: Option<Application>,
  trashed: TrashSlot,
}

impl Launcher for Desktop {
  type Application = Application;
  type Options = ();
  type Error = Never;

  fn available(&mut self) -> Result<Availability, Never> {
    Ok(Availability::Available)
  }

  fn launch(&mut self, application: &Application, _options: Option<&()>) -> Result<(), Never> {
    self.launched = Some(*application);
    Ok(())
  }
}

impl Trash for Desktop {
  type Target = File;
  type Error = Busy;

  fn trash(&mut self, file: &File) -> Result<(), Busy> {
    match self.trashed {
      TrashSlot::Claimed(_) => Err(Busy),
      TrashSlot::Empty => {
        self.trashed = TrashSlot::Claimed(*file);
        Ok(())
      }
    }
  }
}

#[test]
fn the_platform_supplies_application_and_file_identifiers() -> Result<(), Never> {
  let mut desktop = Desktop::default();
  let Ok(available) = service::available().run(&mut desktop);
  assert_eq!(available, Availability::Available);

  let Ok(()) = service::launch(&Application::Browser, None).run(&mut desktop);
  assert_eq!(desktop.launched, Some(Application::Browser));

  assert_eq!(service::trash(&File(1)).run(&mut desktop), Ok(()));
  assert_eq!(service::trash(&File(2)).run(&mut desktop), Err(Busy));
  assert_eq!(desktop.trashed, TrashSlot::Claimed(File(1)));
  Ok(())
}
