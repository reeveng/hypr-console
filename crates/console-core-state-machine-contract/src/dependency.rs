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
