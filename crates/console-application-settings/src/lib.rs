//! What Legion right opens: the settings, each kind in its own place.
//!
//! Screen is how bright it is, what color it goes in the evening and how big
//! everything on it is, Battery is how hard the machine is allowed to work and
//! what it says on the way down, Wi-Fi and Bluetooth are what it talks to,
//! Sound controls playback and microphones, System is how it stops. Nothing that turns
//! the machine off shares a page with anything you would touch every day.
//!
//! Everything here is read from the machine each time the panel is drawn, so a
//! network that has just come into range appears and one that has gone is gone.
//! Reading the machine is one half and understanding what it said is the other,
//! and the second half is written here where it can be asked without a machine.

pub mod card;
pub mod command;
#[cfg(test)]
mod factory;
pub mod platform;
pub use console_application_settings_navigation::choosing;
pub mod rows;
pub mod search;

pub use console_application_settings_battery::{adaptive_sleep, power, power_profile, stopping};
pub use console_application_settings_controls::{level, words};
pub use console_application_settings_display::{
  display, learned, light, screen, screens, size, turning,
};
pub use console_application_settings_general::{defaults, hours, machine, named, search_sources};
pub use console_application_settings_language::languages;
pub use console_application_settings_network::{bluetooth, network_code, wifi};
pub use console_application_settings_security::login;
pub use console_application_settings_sound::{rocker, sound};
pub use console_application_settings_wallpaper::wallpaper;
pub use console_panel_user_interface::settings::SettingsTab;

pub use card::{COMMAND, WHO, card, card_with, door};

pub mod warm {
  pub use console_night_light_client::*;
}

pub use console_application_settings_general::window_placement::{
  TOGGLE_WINDOW_PLACEMENT, toggle_window_placement,
};
