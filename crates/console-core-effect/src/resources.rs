pub mod cache {
  pub use console_core_effect_cache::*;
}

pub mod scoped_cache {
  pub use console_core_effect_scoped_cache::*;
}

pub mod reference {
  pub use console_core_effect_reference::*;
}

pub mod scoped_reference {
  pub use console_core_effect_scoped_reference::*;
}

#[cfg(feature = "host")]
pub mod synchronized_reference {
  pub use console_core_effect_synchronized_reference::*;
}

pub mod reference_counted_map {
  pub use console_core_effect_reference_counted_map::*;
}

pub mod reference_counted_reference {
  pub use console_core_effect_reference_counted_reference::*;
}

pub mod layer_map {
  pub use console_core_effect_layer_map::*;
}

pub mod layer_reference {
  pub use console_core_effect_layer_reference::*;
}

#[cfg(feature = "host")]
pub mod layer_memoization {
  pub use console_core_effect_layer_memoization::*;
}

#[cfg(feature = "host")]
pub mod pool {
  pub use console_core_effect_pool::*;
}

pub mod semaphore {
  pub use console_core_effect_semaphore::*;
}

pub mod partitioned_semaphore {
  pub use console_core_effect_partitioned_semaphore::*;
}
