pub mod platform_error {
  pub use console_core_effect_platform_error::*;
}

pub mod platform {
  pub use console_core_effect_platform::*;
}

pub mod platform_logger {
  pub use console_core_effect_platform_logger::*;
}

pub mod configuration {
  pub use console_core_effect_configuration::*;
}

pub mod configuration_provider {
  pub use console_core_effect_configuration::{Error, File};
}

pub mod console {
  pub use console_core_effect_console::*;
}

pub mod terminal {
  pub use console_core_effect_terminal::*;
}

pub mod environment {
  pub use console_core_effect_environment::*;
}

pub mod filesystem {
  pub use console_core_effect_filesystem::*;
}

pub mod path {
  pub use console_core_effect_path::*;
}

pub mod process {
  pub use console_core_effect_process::*;
}

pub mod socket {
  pub use console_core_effect_socket::*;
}

pub mod remote_procedure_call {
  pub use console_core_effect_remote_procedure_call::*;
}

pub mod worker {
  pub use console_core_effect_worker::*;
}

pub mod random {
  pub use console_core_effect_random::*;
}

pub mod testing {
  pub use console_core_effect_testing::*;
}
