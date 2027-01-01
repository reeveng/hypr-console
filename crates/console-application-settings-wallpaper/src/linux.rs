use crate::Wallpaper;
use console_application_settings_controls::Linux;
use console_application_settings_controls::Reading;
use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_panel_user_interface::before::{self, LocalObservations, ObservationServices, last};
use console_panel_user_interface::page::{Handler, Showing};
use console_panel_user_interface::tasks::Task;
use console_wallpaper_client::{LocalWallpaper, Request, WallpaperServices};
use console_wallpaper::{
  choose::{Set, Wanted},
  rules,
};
use console_wallpaper::{place, scene};

impl Wallpaper for Linux {
  fn current(reading: Reading) -> Result<String, Never> {
    match reading {
      Reading::Cached => LocalObservations::run(was_on_the_screen()),
      Reading::Fresh => {
        let Ok(wallpaper) = LocalWallpaper::new();
        let Ok(observations) = LocalObservations::new();
        on_the_screen().run(&mut (wallpaper, observations))
      }
    }
  }

  fn pictures() -> Result<Vec<String>, Never> {
    place::LocalWallpaperFiles::run(place::every())
  }

  fn scenes() -> Result<Vec<String>, Never> {
    place::LocalWallpaperFiles::run(scene::every())
  }

  fn collection() -> Result<Option<Set>, Never> {
    LocalFiles::run(Set::load())
  }

  fn choice() -> Result<Wanted, Never> {
    place::LocalWallpaperFiles::run(Wanted::load())
  }

  fn choose(showing: &dyn Showing, wanted: &Wanted, message: &str) -> Result<(), Never> {
    ask_for(showing, wanted, message)
  }

  fn rule(name: &str) -> Result<Option<rules::Rule>, Never> {
    place::LocalWallpaperFiles::run(rules::load(name))
  }

  fn reset_rule(name: &str) -> std::io::Result<()> {
    place::LocalWallpaperFiles::run(rules::reset(name))
  }

  fn save_rule(name: &str, rule: &rules::Rule) -> std::io::Result<()> {
    place::LocalWallpaperFiles::run(rules::save(name, rule))
  }

  fn dropped() -> Result<u32, Never> {
    place::LocalWallpaperFiles::run(place::count_dropped())
  }

  fn jobs() -> std::io::Result<Vec<console_program_contract::background_job::Work>> {
    dropped_jobs()
  }

  fn browse() -> Result<Handler, Never> {
    Handler::run(&["files", "Pictures"])
  }
}

const UP: &str = "wallpaper";

#[must_use = "this effect does nothing until it is run"]
fn on_the_screen<Wallpaper: WallpaperServices, Observations: ObservationServices>()
-> impl Effect<String, Never, (Wallpaper, Observations)> {
  |(wallpaper, observations): &mut (Wallpaper, Observations)| {
    let said = match console_wallpaper_client::ask(&Request::Query).run(wallpaper) {
      Ok(said) => {
        let Ok(()) = before::keep(UP, said.as_bytes()).run(observations);
        said
      }
      Err(fault) => {
        console_core_logging::warn!("could not query the wallpaper: {fault}");
        return was_on_the_screen().run(observations);
      }
    };

    place::current_picture(&said)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn was_on_the_screen<Observations: ObservationServices>()
-> impl Effect<String, Never, Observations> {
  |observations: &mut Observations| {
    let Ok(said) = last(UP).run(observations);

    place::current_picture(&said)
  }
}

fn ask_for(showing: &dyn Showing, wanted: &Wanted, going_on: &str) -> Result<(), Never> {
  match place::LocalWallpaperFiles::run(wanted.save()) {
    Ok(()) => {
      let Ok(keeping) = console_program_contract::Command::internal(
        InternalProgram::Wallpaper,
        &[console_wallpaper::keeping::NOW.spelling],
      );
      let Ok(keeps) = Task::of(keeping);

      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Settings"),
          going_on,
          None,
        ),
      );
      showing.run(keeps);
    }
    Err(why) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::saying::report(
          console_notifications_client::Application("Settings"),
          "wallpaper-choice",
          console_notifications_client::saying::Content {
            summary: "Couldn't change the wallpaper",
            body: &why.to_string(),
          },
        ),
      );
    }
  }

  Ok(())
}

fn dropped_jobs() -> std::io::Result<Vec<console_program_contract::background_job::Work>> {
  use console_operating_system_atomic_writes::filesystem;
  let Ok(directory) = place::LocalPlaces::run(place::dropped());
  let folder = directory.ok_or(std::io::ErrorKind::NotFound)?;
  let files = LocalFiles::run(filesystem::read_directory(&folder))?;
  let mut jobs = Vec::new();

  for file in files {
    let item = file?;
    let Ok(job) = render_job(&item.path());
    jobs.extend(job);
  }

  Ok(jobs)
}

fn render_job(
  path: &std::path::Path,
) -> Result<Option<console_program_contract::background_job::Work>, Never> {
  use console_program_contract::background_job::{FileOperation, Work};

  let Ok(status) = place::LocalFiles::run(place::file_status(path));

  Ok(match (status, path.to_str()) {
    (place::FileStatus::File, Some(path_2)) => Some(Work::File {
      path: path_2.to_owned(),
      operation: FileOperation::RenderWallpaper,
    }),
    (place::FileStatus::Other, _) | (_, None) => None,
  })
}
