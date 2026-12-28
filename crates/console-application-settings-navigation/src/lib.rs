//! Navigation and effect dispatch shared by the settings pages.

pub mod choosing;
pub mod wifi;

use console_actor::Actor;
use console_compositor::quick_workspace::Assignment;
use console_core_never::Never;
use console_home_screen::shape::Shape;
use console_panel_user_interface::page::{ActionOutcome, Handler, Page, Showing};
use console_program_contract::{Effect, Event};

use console_application_settings_controls::rows::Chosen;

use crate::choosing::{Closes, Destination, Settings, SettingsEffect, SettingsEvent, closes};

#[derive(Clone)]
pub struct Navigation {
  pub address: Actor<Settings>,
  pub save_workspace: fn(&Assignment) -> Result<(), Never>,
  pub set_home_screen: fn(Shape) -> Result<(), Never>,
}

pub fn looking_at(held: &Navigation) -> Result<Destination, Never> {
  Ok(match held.address.get() {
    Ok(state) => state.destination,
    Err(_the_actor_has_gone) => Destination::Settings,
  })
}

pub fn press(
  held: &Navigation,
  heard: SettingsEvent,
  showing: &dyn Showing,
) -> Result<(), Never> {
  let Ok(effects) = press_effects(held, heard);

  for effect in effects {
    match effect {
      Effect::Custom(SettingsEffect::Replace(row)) => {
        let Ok(row_2) = console_core_number_conversion::fitted(row);

        showing.replace(row_2)
      }
      Effect::Custom(SettingsEffect::SaveWorkspaceApp(assignment)) => {
        let Ok(()) = (held.save_workspace)(&assignment);
        showing.refresh();
      }
      Effect::Custom(SettingsEffect::HomeScreen(shape)) => {
        let Ok(()) = (held.set_home_screen)(shape);
      }
      Effect::Custom(
        SettingsEffect::DisplaySelected
        | SettingsEffect::NetworkShown
        | SettingsEffect::NetworkHidden,
      ) => showing.refresh(),

      Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Prompt(_)
      | Effect::Spawn(_)
      | Effect::Subscribe(_)
      | Effect::Unsubscribe(_)
      | Effect::Write(_)
      | Effect::Notify(_)
      | Effect::Print(_)
      | Effect::Stop(_) => {}
    }
  }

  Ok(())
}

fn press_effects(
  held: &Navigation,
  heard: SettingsEvent,
) -> Result<Vec<Effect<SettingsEffect>>, Never> {
  Ok(match held.address.send(Event::Custom(heard)) {
    Ok(effects) => effects,
    Err(_the_actor_has_gone) => {
      console_core_logging::warn!(
        "settings-panel: the panel's own state is missing, so the press did nothing"
      );

      Vec::new()
    }
  })
}

pub fn went_up(held: &Navigation, showing: &dyn Showing) -> Result<(), Never> {
  press(held, SettingsEvent::Back, showing)
}

pub fn back_up(held: &Navigation) -> Result<impl Chosen, Never> {
  let address = held.clone();

  Ok(move |showing: &dyn Showing| {
    let Ok(()) = went_up(&address, showing);
  })
}

pub fn open(held: &Navigation, onto: Destination) -> Result<Handler, Never> {
  let held_2 = held.clone();

  Handler::and_stay(move |showing| {
    let Ok(()) = press(&held_2, SettingsEvent::Opened(onto.clone()), showing);
  })
}

pub fn backed(page: Page, looking: &Navigation) -> Result<Page, Never> {
  let backing = looking.clone();

  page.on_back(move |showing| {
    let Ok(was) = looking_at(&backing);

    let Ok(section) = choosing::under(&was);

    match section {
      choosing::Under::Wallpaper => return ActionOutcome::Close,
      choosing::Under::Language | choosing::Under::Configuration => {}
    }

    let Ok(()) = press(&backing, SettingsEvent::Back, showing);

    let Ok(closes) = closes(&was);

    match closes {
      Closes::Yes => ActionOutcome::Close,
      Closes::No => ActionOutcome::Stay,
    }
  })
}
