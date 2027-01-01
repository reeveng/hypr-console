//! A name selects one complete drop-in. The administrator accepts no paths,
//! configuration text or individual overrides from the caller.

use console_core_never::Never;
use console_core_schema::Catalog;
use console_core_words::Words;
use console_device_preferences::setup::Item;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub(super) enum Size {
  #[words(setting = "ram")]
  Ram,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub(super) enum Compression {
  #[words(setting = "zstd")]
  Zstd,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Preset {
  Delay {
    seconds: u32,
  },
  Zram {
    size: Size,
    compression: Compression,
    priority: u16,
  },
  Watches {
    per_user: u64,
  },
}

const ENTRIES: [Preset; 3] = [
  Preset::Delay { seconds: 15 },
  Preset::Zram {
    size: Size::Ram,
    compression: Compression::Zstd,
    priority: 100,
  },
  Preset::Watches { per_user: 524_288 },
];

pub(super) const SCHEMA: Catalog<Preset> = Catalog {
  entries: &ENTRIES,
  key: |preset| {
    let Ok(key) = preset.key();
    key
  },
  label: |preset| {
    let Ok(item) = preset.item();
    let Ok(label) = item.label();
    label
  },
};

pub(crate) fn items() -> Result<[Item; 3], Never> {
  Ok(ENTRIES.map(|preset| {
    let Ok(item) = preset.item();
    item
  }))
}

pub(crate) fn review_label(item: Item) -> Result<String, Never> {
  let Ok(label) = item.label();
  let Ok(key) = item.key();
  let Ok(found) = SCHEMA.entry(key);
  let detail = match found {
    None => return Ok(label.to_owned()),
    Some(Preset::Delay { seconds }) => format!("up to {seconds} seconds"),
    Some(Preset::Zram {
      size,
      compression,
      priority,
    }) => {
      let limit = match size {
        Size::Ram => "RAM-sized",
      };
      let Ok(algorithm) = compression.setting();
      format!("{limit}, {algorithm}, priority {priority}")
    }
    Some(Preset::Watches { per_user }) => format!("{per_user} per user"),
  };
  Ok(format!("{label} ({detail})"))
}

impl Preset {
  fn item(self) -> Result<Item, Never> {
    Ok(match self {
      Self::Delay { .. } => Item::Delay,
      Self::Zram { .. } => Item::Zram,
      Self::Watches { .. } => Item::Watches,
    })
  }

  pub(super) fn key(self) -> Result<&'static str, Never> {
    let Ok(item) = self.item();
    item.key()
  }

  pub(super) fn relative_path(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Delay { .. } => "systemd/logind.conf.d/50-console-delay.conf",
      Self::Zram { .. } => "systemd/zram-generator.conf.d/60-console.conf",
      Self::Watches { .. } => "sysctl.d/60-console-watches.conf",
    })
  }

  pub(super) fn contents(self) -> Result<String, Never> {
    Ok(match self {
      Self::Delay { seconds } => format!("[Login]\nInhibitDelayMaxSec={seconds}\n"),
      Self::Zram {
        size,
        compression,
        priority,
      } => {
        let Ok(limit) = size.setting();
        let Ok(algorithm) = compression.setting();
        format!(
          "[zram0]\nzram-size = {limit}\ncompression-algorithm = {algorithm}\nswap-priority = {priority}\n"
        )
      }
      Self::Watches { per_user } => format!("fs.inotify.max_user_watches = {per_user}\n"),
    })
  }
}
