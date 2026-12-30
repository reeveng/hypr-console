//! Who is listening to what, and what the last word on each event group was.
//!
//! Each publication looks up the listeners for its event group. Disconnects
//! use the client's own subscriptions to remove it from those groups.

use console_core_arithmetic::WithinLimitsAdd;
use std::collections::{BTreeMap, BTreeSet};

use console_core_never::Never;
use console_program_contract::{Change, EventGroup};

pub type Who = u64;

#[derive(Debug, Default)]
pub struct Pool {
  subscribers: BTreeMap<Who, BTreeSet<EventGroup>>,
  listeners: BTreeMap<EventGroup, BTreeSet<Who>>,
  last: BTreeMap<EventGroup, String>,
  next: Who,
}

impl Pool {
  pub fn joined(&mut self) -> Result<Who, Never> {
    let who = self.next;

    self.next = who.within_limits_add(1);
    self.subscribers.insert(who, BTreeSet::new());

    Ok(who)
  }

  pub fn remove(&mut self, who: Who) -> Result<(), Never> {
    for event_group in self.subscribers.remove(&who).into_iter().flatten() {
      let Ok(()) = self.remove_listener(who, &event_group);
    }

    Ok(())
  }

  pub fn subscribe(
    &mut self,
    who: Who,
    event_group: EventGroup,
  ) -> Result<Option<Change>, Never> {
    // Connected is local to the reader. A change can arrive before the
    // relay registers it. Request a fresh observation after registration
    // instead of replaying a song or bell from a previous owner.
    let last = self
      .last
      .get(&event_group)
      .map(|previous| match event_group {
        EventGroup::Player | EventGroup::Notifications => crate::sources::REFRESH.to_owned(),
        _ => previous.clone(),
      });

    let event_groups = match self.subscribers.get_mut(&who) {
      Some(event_groups) => event_groups,
      None => return Ok(None),
    };

    let _ = event_groups.insert(event_group.clone());
    let _ = self
      .listeners
      .entry(event_group.clone())
      .or_default()
      .insert(who);

    Ok(last.map(|text| Change { event_group, text }))
  }

  pub fn unsubscribe(&mut self, who: Who, event_group: &EventGroup) -> Result<(), Never> {
    match self.subscribers.get_mut(&who) {
      Some(event_groups) => {
        let _ = event_groups.remove(event_group);
      }
      None => {}
    }

    self.remove_listener(who, event_group)
  }

  fn remove_listener(&mut self, who: Who, event_group: &EventGroup) -> Result<(), Never> {
    let listeners = match self.listeners.get_mut(event_group) {
      Some(listeners) => listeners,
      None => return Ok(()),
    };
    let _ = listeners.remove(&who);

    match listeners.len() {
      0 => {
        let _ = self.listeners.remove(event_group);
      }
      1.. => {}
    }

    Ok(())
  }

  pub fn publish(&mut self, change: &Change) -> Result<Vec<Who>, Never> {
    self
      .last
      .insert(change.event_group.clone(), change.text.clone());

    Ok(
      self
        .listeners
        .get(&change.event_group)
        .into_iter()
        .flatten()
        .copied()
        .collect(),
    )
  }

  pub(crate) fn listening(&self, group: &EventGroup) -> Result<bool, Never> {
    Ok(self.listeners.contains_key(group))
  }

  pub(crate) fn forget(&mut self, group: &EventGroup) -> Result<(), Never> {
    self.last.remove(group);
    Ok(())
  }

  pub fn event_groups(&self) -> Result<BTreeSet<EventGroup>, Never> {
    Ok(self.listeners.keys().cloned().collect())
  }

  pub fn last(&self, event_group: &EventGroup) -> Result<Option<&str>, Never> {
    Ok(self.last.get(event_group).map(String::as_str))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_word_reaches_everyone_who_asked_for_that_event_group_and_no_one_else() {
    let mut pool = Pool::default();
    let Ok(one) = pool.joined();
    let Ok(two) = pool.joined();
    let Ok(three) = pool.joined();

    let Ok(first) = pool.subscribe(one, EventGroup::Sound);
    let Ok(second) = pool.subscribe(two, EventGroup::Sound);
    let Ok(third) = pool.subscribe(three, EventGroup::Network);

    assert_eq!(first, None);
    assert_eq!(second, None);
    assert_eq!(third, None);

    let Ok(answered) = pool.publish(&Change {
      event_group: EventGroup::Sound,
      text: "sink 1".to_string(),
    });

    assert_eq!(answered, vec![one, two]);
  }

  #[test]
  fn whoever_arrives_late_is_told_the_last_word_first() {
    let mut pool = Pool::default();
    let Ok(early) = pool.joined();

    let Ok(answered) = pool.subscribe(early, EventGroup::Sound);

    assert_eq!(answered, None);

    let Ok(_) = pool.publish(&Change {
      event_group: EventGroup::Sound,
      text: "sink 1 at 40%".to_string(),
    });
    let Ok(late) = pool.joined();

    let Ok(answered_2) = pool.subscribe(late, EventGroup::Sound);

    assert_eq!(
      answered_2,
      Some(Change {
        event_group: EventGroup::Sound,
        text: "sink 1 at 40%".to_string()
      })
    );
  }

  #[test]
  fn the_last_word_is_the_last_one_and_not_all_of_them() {
    let mut pool = Pool::default();
    let Ok(_) = pool.publish(&Change {
      event_group: EventGroup::Sound,
      text: "40%".to_string(),
    });
    let Ok(_) = pool.publish(&Change {
      event_group: EventGroup::Sound,
      text: "45%".to_string(),
    });
    let Ok(late) = pool.joined();

    let Ok(answered) = pool.subscribe(late, EventGroup::Sound);

    assert_eq!(
      answered,
      Some(Change {
        event_group: EventGroup::Sound,
        text: "45%".to_string()
      })
    );
  }

  #[test]
  fn a_program_that_has_gone_is_told_nothing_and_holds_no_source_open() {
    let mut pool = Pool::default();
    let Ok(one) = pool.joined();
    let Ok(two) = pool.joined();

    let Ok(_) = pool.subscribe(one, EventGroup::Compositor);
    let Ok(_) = pool.subscribe(two, EventGroup::Compositor);
    let Ok(()) = pool.remove(one);

    let Ok(answered) = pool.publish(&Change {
      event_group: EventGroup::Compositor,
      text: "openwindow".to_string(),
    });

    assert_eq!(answered, vec![two]);
    let Ok(active) = pool.event_groups();

    assert_eq!(active, BTreeSet::from([EventGroup::Compositor]));

    let Ok(()) = pool.remove(two);

    let Ok(without_listeners) = pool.publish(&Change {
      event_group: EventGroup::Compositor,
      text: "closewindow".to_string(),
    });

    assert!(without_listeners.is_empty());
    let Ok(remaining_groups) = pool.event_groups();

    assert!(remaining_groups.is_empty());
  }

  #[test]
  fn a_program_that_stopped_caring_about_one_event_group_still_hears_the_others() {
    let mut pool = Pool::default();
    let Ok(who) = pool.joined();

    let Ok(_) = pool.subscribe(who, EventGroup::Sound);
    let Ok(_) = pool.subscribe(who, EventGroup::Network);
    let Ok(()) = pool.unsubscribe(who, &EventGroup::Sound);

    let Ok(answered) = pool.publish(&Change {
      event_group: EventGroup::Sound,
      text: "40%".to_string(),
    });

    assert!(answered.is_empty());
    let Ok(answered_2) = pool.publish(&Change {
      event_group: EventGroup::Network,
      text: "up".to_string(),
    });

    assert_eq!(answered_2, vec![who]);
  }

  #[test]
  fn no_one_is_ever_given_a_name_someone_else_had() {
    let mut pool = Pool::default();
    let Ok(one) = pool.joined();

    let Ok(()) = pool.remove(one);

    let Ok(two) = pool.joined();

    assert_ne!(one, two);
  }

  #[test]
  fn late_admission_requests_a_fresh_reading_after_registration() {
    for group in [EventGroup::Player, EventGroup::Notifications] {
      let mut pool = Pool::default();
      let Ok(first) = pool.joined();
      assert_eq!(pool.subscribe(first, group.clone()), Ok(None));
      let Ok(_) = pool.publish(&Change {
        event_group: group.clone(),
        text: "obsolete".to_owned(),
      });
      let Ok(who) = pool.joined();
      let Ok(admission) = pool.subscribe(who, group.clone());
      assert_eq!(
        admission,
        Some(Change {
          event_group: group,
          text: crate::sources::REFRESH.to_owned(),
        })
      );
    }
  }

  #[test]
  fn a_word_on_a_event_group_no_one_wants_is_still_remembered_for_whoever_comes() {
    let mut pool = Pool::default();

    let Ok(answered) = pool.publish(&Change {
      event_group: EventGroup::Player,
      text: "paused".to_string(),
    });

    assert!(answered.is_empty());
    let Ok(answered_2) = pool.last(&EventGroup::Player);

    assert_eq!(answered_2, Some("paused"));
  }
}
