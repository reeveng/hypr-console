//! Compose a host or simulation from explicit, independently selected service roles.
//! Supply () for unused slots. A missing provider cannot execute that role's effects.
#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_context::service_bundle;
use console_core_effect_layer::{Layer, effect};
use console_core_state_machine::portable::Effect;

pub struct Files;

pub struct Paths;

pub struct Settings;

pub struct Processes;

pub struct Terminal;

pub struct Diagnostics;

pub struct Clock;

pub struct Random;

service_bundle! {
  pub struct Platform<FileProvider, PathProvider, Environment, Commands, Console, Logger, Time, Entropy> {
    pub files: FileProvider => Files,
    pub paths: PathProvider => Paths,
    pub environment: Environment => Settings,
    pub processes: Commands => Processes,
    pub terminal: Console => Terminal,
    pub diagnostics: Logger => Diagnostics,
    pub clock: Time => Clock,
    pub random: Entropy => Random,
  }
}

#[must_use = "provide this platform layer to a program"]
pub fn layer<F, P, E, C, T, L, K, R, Error, Host: ?Sized>(
  build: impl Effect<Platform<F, P, E, C, T, L, K, R>, Error, Host>,
) -> impl Layer<Platform<F, P, E, C, T, L, K, R>, Error, Host> {
  effect(build)
}
