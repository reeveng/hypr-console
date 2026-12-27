//! A service describes what the machine's driver supplies. Effect values carry
//! operation arguments such as a command or a path. Every effect declares its
//! direct service requirements, with an empty slice for no requirements.
//! Adapters can supply those services using their own dependencies.

use crate::Never;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Service {
  Audio,
  Authority,
  BlockDevice,
  Bluetooth,
  Boot,
  Channels,
  Clipboard,
  Clock,
  Compositor,
  Compute,
  Configuration,
  Console,
  Devices,
  Diagnostics,
  Display,
  Events,
  FileSystem,
  Firmware,
  Identity,
  Input,
  Installation,
  MediaPlayer,
  Memory,
  Network,
  Notifications,
  Panels,
  Peers,
  Power,
  Process,
  RemoteDesktop,
  Resources,
  Scheduler,
  Session,
  Software,
  Terminal,
  WorkQueue,
}

pub trait EffectDependencies {
  #[doc = "Reject unknown services."]
  #[doc = "Uses no services."]
  fn services(&self) -> Result<&'static [Service], Never>;
}

impl EffectDependencies for Never {
  fn services(&self) -> Result<&'static [Service], Never> {
    match *self {}
  }
}

#[doc = r"Declare the direct service requirements of an effect using exhaustive Rust patterns.
The expanded match has literal slices so EXPLICIT111 can check interpreter arms.

```
use console_core_state_machine::{EffectDependencies, Service, effect_services};
enum Work { Read, Idle }
effect_services! {
  Work {
    Self::Read => [FileSystem],
    Self::Idle => [],
  }
}
assert_eq!(Work::Read.services(), Ok([Service::FileSystem].as_slice()));
assert_eq!(Work::Idle.services(), Ok([].as_slice()));
```"]
#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "each interpreter declares its effect patterns and service names once, sharing the trait implementation and literal slices read by EXPLICIT111"
  )
)]
macro_rules! effect_services {
  ($effect:ty { $($pattern:pat => [$($service:ident),* $(,)?]),+ $(,)? }) => {
    impl $crate::EffectDependencies for $effect {
      fn services(&self) -> ::core::result::Result<&'static [$crate::Service], $crate::Never> {
        ::core::result::Result::Ok(match self {
          $($pattern => &[$($crate::Service::$service),*]),+
        })
      }
    }
  };
}
