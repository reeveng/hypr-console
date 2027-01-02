use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_operating_system_resource_usage::{Percent, Usage};

use crate::arrangement::Widget;
use crate::preferences::{Placement, Preferences, Resource, Visibility};
use crate::reading::Tone;
use crate::showing::{Face, Lit, Slot, Span};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResourceReadings {
  processor: Option<Percent>,
  memory: Option<Percent>,
  graphics: Option<Percent>,
  swap: Option<Percent>,
}

impl ResourceReadings {
  pub fn of(usage: Usage) -> Result<Self, Never> {
    let percentage = |memory: console_operating_system_resource_usage::Memory| {
      let Ok(percent) = memory.usage();
      percent
    };

    Ok(Self {
      processor: usage.processor,
      memory: usage.memory.and_then(percentage),
      graphics: usage.graphics,
      swap: usage.swap.and_then(percentage),
    })
  }

  fn percent(self, resource: Resource) -> Result<Option<Percent>, Never> {
    Ok(match resource {
      Resource::Processor => self.processor,
      Resource::Memory => self.memory,
      Resource::Graphics => self.graphics,
      Resource::Swap => self.swap,
    })
  }

  pub fn compare_visible(self, other: Self, preferences: &Preferences) -> Result<Equality, Never> {
    for &resource in Resource::VARIANTS {
      let Ok(before) = self.percent(resource);
      let Ok(after) = other.percent(resource);
      if before != after {
        let Ok(shown) = preferences.widget_visibility(&Widget::Resource(resource));
        match shown {
          Visibility::Shown => return Ok(Equality::Unequal),
          Visibility::Hidden => {}
        }
      }
    }

    Ok(Equality::Equal)
  }

  fn label(self, resource: Resource) -> Result<(String, Tone), Never> {
    let Ok(percent) = self.percent(resource);
    Ok(match percent {
      Some(present) => (format!("{present}%"), Tone::Plain),
      None => ("—".to_owned(), Tone::Secondary),
    })
  }
}

pub(crate) fn slots(
  usage: ResourceReadings,
  preferences: &Preferences,
) -> Result<Vec<(Widget, Slot)>, Never> {
  let face = match preferences.placement {
    Placement::Top | Placement::Bottom => Face::Reading,
    Placement::Left | Placement::Right => Face::SideReading,
  };
  let mut slots = Vec::new();

  for &resource in Resource::VARIANTS {
    let widget = Widget::Resource(resource);
    let Ok(shown) = preferences.widget_visibility(&widget);

    match shown {
      Visibility::Shown => {}
      Visibility::Hidden => continue,
    }

    let Ok(name) = resource.name();
    let Ok((value, tone)) = usage.label(resource);

    slots.push((
      widget,
      Slot {
        spans: vec![
          Span {
            text: name.to_owned(),
            face,
          },
          Span { text: value, face },
        ],
        tone,
        lit: Lit::No,
        action: None,
      },
    ));
  }

  Ok(slots)
}
