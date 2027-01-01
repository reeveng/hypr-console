//! Stable identities and reading order for the desktop bar's three sections.
//! Widget variant order decides the default order within a section.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_words::Words;
use serde::{Deserialize, Serialize};

use crate::preferences::{
  Item, MAX_PREFERENCE_BYTES, Placement, Preferences, Resource, Visibility,
};
use crate::settings::Indicator;
use console_panel_user_interface::settings::SettingsTab;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Widget {
  Settings(SettingsTab),
  Applet(String),
  BuiltIn(Item),
  Resource(Resource),
}

impl Widget {
  pub fn settings(tab: SettingsTab) -> Result<Self, Never> {
    let Ok(indicator) = tab.indicator();

    Ok(match indicator {
      Some(item) => Self::BuiltIn(item),
      None => Self::Settings(tab),
    })
  }

  fn default_section(&self) -> Result<Section, Never> {
    Ok(match self {
      Self::BuiltIn(Item::Launcher | Item::Keyboard | Item::Clipboard | Item::Workspaces) => {
        Section::Start
      }
      Self::BuiltIn(Item::Clock) => Section::Center,
      Self::BuiltIn(
        Item::Music
        | Item::Sound
        | Item::Bluetooth
        | Item::Network
        | Item::Battery
        | Item::Notifications
        | Item::UpdateProgress,
      )
      | Self::Settings(_)
      | Self::Applet(_)
      | Self::Resource(_) => Section::End,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(horizontal, vertical)]
pub enum Section {
  #[words(horizontal = "Left", vertical = "Top")]
  Start,
  #[words(horizontal = "Center", vertical = "Center")]
  Center,
  #[words(horizontal = "Right", vertical = "Bottom")]
  End,
}

impl Section {
  pub fn name(self, placement: Placement) -> Result<&'static str, Never> {
    match placement {
      Placement::Top | Placement::Bottom => self.horizontal(),
      Placement::Left | Placement::Right => self.vertical(),
    }
  }

  fn get<T>(self, [start, center, end]: &mut [T; 3]) -> Result<&mut T, Never> {
    Ok(match self {
      Self::Start => start,
      Self::Center => center,
      Self::End => end,
    })
  }
}

#[derive(Clone, Copy)]
pub enum Movement {
  To(Section),
  Earlier,
  Later,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Arrangement {
  start: WidgetOrder,
  center: WidgetOrder,
  end: WidgetOrder,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
struct WidgetOrder(Vec<Widget>);

impl<'de> Deserialize<'de> for WidgetOrder {
  fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    decoder.deserialize_seq(WidgetOrderVisitor)
  }
}

struct WidgetOrderVisitor;

impl<'de> serde::de::Visitor<'de> for WidgetOrderVisitor {
  type Value = WidgetOrder;

  fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      out,
      "a widget list within the status bar configuration limit"
    )
  }

  fn visit_seq<A: serde::de::SeqAccess<'de>>(
    self,
    mut source: A,
  ) -> Result<WidgetOrder, A::Error> {
    let mut widgets = Vec::new();

    for _ in 0..MAX_PREFERENCE_BYTES {
      let next = source.next_element()?;

      match next {
        Some(widget) => widgets.push(widget),
        None => return Ok(WidgetOrder(widgets)),
      }
    }

    WidgetOrder(widgets).finish(source)
  }
}

impl WidgetOrder {
  fn finish<'de, A: serde::de::SeqAccess<'de>>(self, mut source: A) -> Result<Self, A::Error> {
    let excess = source.next_element::<serde::de::IgnoredAny>()?;

    match excess {
      Some(serde::de::IgnoredAny) => Err(serde::de::Error::custom("too many status bar widgets")),
      None => Ok(self),
    }
  }
}

impl Arrangement {
  pub(crate) fn remove_applets(&mut self) -> Result<(), Never> {
    for section in [&mut self.start, &mut self.center, &mut self.end] {
      section.0 = std::mem::take(&mut section.0)
        .into_iter()
        .flat_map(|widget| match widget {
          Widget::Applet(_) => None,
          Widget::Settings(_) | Widget::BuiltIn(_) | Widget::Resource(_) => Some(widget),
        })
        .collect();
    }

    Ok(())
  }

  #[doc = "Fill the old desktop slots from the incoming layout in order. Keep"]
  #[doc = "each local applet in its section, including currently disabled applets."]
  pub(crate) fn restore_applets(&mut self, local: &Self) -> Result<(), Never> {
    let Ok(previous) = local.sections();
    let sections = [&mut self.start, &mut self.center, &mut self.end];

    for (incoming, saved) in sections.into_iter().zip(previous) {
      let mut desktop = std::mem::take(&mut incoming.0).into_iter();

      for widget in saved {
        match widget {
          Widget::Applet(_) => incoming.0.push(widget.clone()),
          Widget::Settings(_) | Widget::BuiltIn(_) | Widget::Resource(_) => {
            incoming.0.extend(desktop.next());
          }
        }
      }

      incoming.0.extend(desktop);
    }

    Ok(())
  }

  pub(crate) fn sections(&self) -> Result<[&[Widget]; 3], Never> {
    Ok([&self.start.0, &self.center.0, &self.end.0])
  }

  pub(crate) fn section(&self, widget: &Widget) -> Result<Section, Never> {
    let Ok(sections) = self.sections();

    for (&section, widgets) in Section::VARIANTS.iter().zip(sections) {
      match Equality::from(widgets.contains(widget)) {
        Equality::Equal => return Ok(section),
        Equality::Unequal => {}
      }
    }

    widget.default_section()
  }

  pub(crate) fn arrange<T>(
    &self,
    widgets: impl IntoIterator<Item = (Widget, T)>,
  ) -> Result<[Vec<T>; 3], Never> {
    let mut remaining = BTreeMap::<Widget, Vec<T>>::new();

    for (widget, value) in widgets {
      remaining.entry(widget).or_default().push(value);
    }

    let Ok(sections) = self.sections();
    let mut grouped = [Vec::new(), Vec::new(), Vec::new()];

    for (saved, group) in sections.into_iter().zip(&mut grouped) {
      for widget in saved {
        group.extend(remaining.remove(widget).into_iter().flatten());
      }
    }

    for (widget, values) in remaining {
      let Ok(section) = widget.default_section();
      let Ok(group) = section.get(&mut grouped);
      group.extend(values);
    }

    Ok(grouped)
  }

  pub(crate) fn with_changes(
    &self,
    widget: &Widget,
    movement: Movement,
    available: &BTreeSet<Widget>,
    preferences: &Preferences,
  ) -> Result<Self, Never> {
    match available.get(widget) {
      Some(_available) => {}
      None => return Ok(self.clone()),
    }

    let Ok(sections) = self.sections();
    let known: BTreeSet<_> = available
      .iter()
      .chain(sections.into_iter().flatten())
      .collect();
    let Ok(mut grouped) = self.arrange(known.into_iter().map(|one| (one.clone(), one.clone())));
    let Ok(section) = self.section(widget);
    let change = Change {
      widget,
      section,
      available,
      preferences,
    };
    let Ok(applied) = change.apply(&mut grouped, movement);

    match applied {
      Applied::No => return Ok(self.clone()),
      Applied::Yes => {}
    }

    let [start, center, end] = grouped;

    Ok(Self {
      start: WidgetOrder(start),
      center: WidgetOrder(center),
      end: WidgetOrder(end),
    })
  }
}

enum Applied {
  Yes,
  No,
}

struct Change<'a> {
  widget: &'a Widget,
  section: Section,
  available: &'a BTreeSet<Widget>,
  preferences: &'a Preferences,
}

impl Change<'_> {
  fn apply(&self, groups: &mut [Vec<Widget>; 3], movement: Movement) -> Result<Applied, Never> {
    match movement {
      Movement::To(destination) => self.transfer(groups, destination),
      Movement::Earlier | Movement::Later => {
        let Ok(group) = self.section.get(groups);
        let Ok(other) = self.neighbor(group, movement);

        match other {
          Some(widget) => self.swap(group, widget),
          None => Ok(Applied::No),
        }
      }
    }
  }

  fn transfer(
    &self,
    groups: &mut [Vec<Widget>; 3],
    destination: Section,
  ) -> Result<Applied, Never> {
    match Equality::from(destination == self.section) {
      Equality::Equal => return Ok(Applied::No),
      Equality::Unequal => {}
    }

    let Ok(group) = self.section.get(groups);
    group.retain(|one| one != self.widget);
    let Ok(target) = destination.get(groups);
    target.push(self.widget.clone());
    Ok(Applied::Yes)
  }

  fn neighbor(&self, group: &[Widget], movement: Movement) -> Result<Option<Widget>, Never> {
    let visible = |one: &Widget| {
      self.available.get(one).is_some_and(|candidate| {
        self.preferences.widget_visibility(candidate) == Ok(Visibility::Shown)
      })
    };
    let found = match movement {
      Movement::Earlier => group
        .iter()
        .take_while(|one| *one != self.widget)
        .reject(|one| !visible(one))
        .last(),
      Movement::Later => group
        .iter()
        .skip_while(|one| *one != self.widget)
        .skip(1)
        .find(|one| visible(one)),
      Movement::To(_) => None,
    };
    Ok(found.cloned())
  }

  fn swap(&self, group: &mut [Widget], other: Widget) -> Result<Applied, Never> {
    for one in group {
      match (
        Equality::from(one == self.widget),
        Equality::from(*one == other),
      ) {
        (Equality::Equal, _) => *one = other.clone(),
        (Equality::Unequal, Equality::Equal) => *one = self.widget.clone(),
        (Equality::Unequal, Equality::Unequal) => {}
      }
    }

    Ok(Applied::Yes)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn existing_widget_lists_round_trip() -> Result<(), serde_json::Error> {
    let text = r#"{"start":[{"built-in":"clock"}],"center":[],"end":[{"resource":"processor"}]}"#;
    let arrangement: Arrangement = serde_json::from_str(text)?;
    let written = serde_json::to_string(&arrangement)?;

    assert_eq!(written, text);

    Ok(())
  }
}
