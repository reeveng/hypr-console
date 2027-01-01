//! Whether each panel the bar opens is open, as one machine.
//!
//! The bar held one `Open` and three things wrote it: a press flipped a slot,
//! the compositor's answer replaced the lot, and one promise -- the last press,
//! and only the last -- was laid back over it until the compositor agreed or
//! the program the press started ended. A second press before the first panel
//! came up dropped the first promise, so the compositor's next answer put the
//! first slot out under the thumb that had pressed it, and lit it again a
//! moment later when the surface arrived.
//!
//! Each panel has its own phase. A press moves it to `Opening` or `Closing`.
//! Each press asks the resident service first. Only a failed send starts
//! the standalone program. The compositor can confirm a change immediately.
//! Once the host finishes the request or the program ends, the next
//! compositor observation settles even a failed attempt. The old picker stays dark
//! while a close or replacement is pending. A later observation restores the
//! indicator when the attempt ended and the old picker is still visible.
//! The keyboard toggle exits as soon as it sends its request, so only
//! the compositor can confirm that change. Most slots give immediate
//! feedback from their phase.
//! The clock indicates when the calendar is visible, so it follows the
//! latest compositor observation through both opening and dismissal.
//!
//! Every other panel is a picker, and there is one picker at a time: the one
//! on the screen goes and the new one takes its place. So a press that opens
//! one puts every other picker into `Closing` at once, which is what keeps a
//! settings tab tapped from lighting beside the tab it is about to replace.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};

use console_compositor::Layer;
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_device_visibility::Up;

use crate::showing::{BarAction, BarCommand, Desktop, Lit, Tool};
use console_panel_user_interface::settings::SettingsTab;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Panel {
  Launcher,
  Keyboard,
  Clipboard,
  Music,
  Notifications,
  Calendar,
  Settings(SettingsTab),
}

enum Target {
  Control(Control),
  Content(Content),
}

enum Control {
  Launcher,
  Keyboard,
  Clipboard,
}

enum Content {
  Music,
  Notifications,
  Calendar,
  Settings(SettingsTab),
}

impl From<Panel> for Target {
  fn from(message: Panel) -> Self {
    match message {
      Panel::Launcher => Self::Control(Control::Launcher),
      Panel::Keyboard => Self::Control(Control::Keyboard),
      Panel::Clipboard => Self::Control(Control::Clipboard),
      Panel::Music => Self::Content(Content::Music),
      Panel::Notifications => Self::Content(Content::Notifications),
      Panel::Calendar => Self::Content(Content::Calendar),
      Panel::Settings(item) => Self::Content(Content::Settings(item)),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requested {
  Running,
  Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
  Closed,
  Opening(Requested),
  Open,
  Closing(Closing),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closing {
  ByPress(Requested),
  ForPicker(Panel),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelEvent {
  Pressed(Panel),
  Dispatched,
  ResidentUnavailable(Panel),
  Shown(Vec<Panel>),
  Ended(Panel),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelEffect {
  RequestResident(Panel),
  Start(Panel),
}

impl EffectDependencies for PanelEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::RequestResident(_) => &[Service::Panels],
      Self::Start(_) => &[Service::Process, Service::Panels],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presentation {
  AsAPicker,
  ByTheKeyboard,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Panels {
  phases: BTreeMap<Panel, Phase>,
  visible: BTreeSet<Panel>,
}

impl Panel {
  pub fn of(action: BarAction) -> Result<Option<Panel>, Never> {
    match BarCommand::from(action) {
      BarCommand::Tool(tool) => {
        let Ok(panel) = tool.panel();
        Ok(Some(panel))
      }
      BarCommand::Desktop(desktop) => desktop.panel(),
      BarCommand::Device(_) => Ok(None),
    }
  }

  pub fn invocation(self) -> Result<(InternalProgram, Vec<String>), Never> {
    match Target::from(self) {
      Target::Control(control) => control.invocation(),
      Target::Content(content) => content.invocation(),
    }
  }

  fn drawn(self) -> Result<Presentation, Never> {
    Ok(match self {
      Panel::Keyboard => Presentation::ByTheKeyboard,
      Panel::Launcher
      | Panel::Clipboard
      | Panel::Music
      | Panel::Notifications
      | Panel::Calendar
      | Panel::Settings(_) => Presentation::AsAPicker,
    })
  }
}

impl Tool {
  fn panel(self) -> Result<Panel, Never> {
    Ok(match self {
      Self::Launcher => Panel::Launcher,
      Self::Keyboard => Panel::Keyboard,
      Self::Clipboard => Panel::Clipboard,
      Self::Calendar => Panel::Calendar,
    })
  }
}

impl Desktop {
  fn panel(self) -> Result<Option<Panel>, Never> {
    Ok(match self {
      Self::Music => Some(Panel::Music),
      Self::Notifications => Some(Panel::Notifications),
      Self::Settings(tab) => Some(Panel::Settings(tab)),
      Self::Workspace(_) | Self::Applet(_) => None,
    })
  }
}

impl Control {
  fn invocation(self) -> Result<(InternalProgram, Vec<String>), Never> {
    let program = match self {
      Self::Launcher => InternalProgram::Launcher,
      Self::Keyboard => InternalProgram::KeyboardToggle,
      Self::Clipboard => InternalProgram::Clipboard,
    };
    Ok((program, Vec::new()))
  }
}

impl Content {
  fn invocation(self) -> Result<(InternalProgram, Vec<String>), Never> {
    Ok(match self {
      Self::Music => (InternalProgram::MusicPanel, Vec::new()),
      Self::Notifications => (InternalProgram::NotificationsPanel, Vec::new()),
      Self::Calendar => (InternalProgram::CalendarPanel, Vec::new()),
      Self::Settings(item) => {
        let Ok(title) = item.title();
        (InternalProgram::SettingsPanel, vec![title])
      }
    })
  }
}

impl Panels {
  pub fn phase(&self, panel: Panel) -> Result<Phase, Never> {
    Ok(match self.phases.get(&panel) {
      Some(phase) => *phase,
      None => Phase::Closed,
    })
  }

  pub fn lit(&self, panel: Panel) -> Result<Lit, Never> {
    let lit = match panel {
      Panel::Calendar => self.visible.contains(&panel).then_some(()),
      Panel::Launcher
      | Panel::Keyboard
      | Panel::Clipboard
      | Panel::Music
      | Panel::Notifications
      | Panel::Settings(_) => {
        let Ok(phase) = self.phase(panel);

        match phase {
          Phase::Opening(_) | Phase::Open => Some(()),
          Phase::Closed | Phase::Closing(_) => None,
        }
      }
    };

    Ok(lit.as_ref().map_or(Lit::No, |_| Lit::Yes))
  }

  fn set_phase(&mut self, panel: Panel, phase: Phase) -> Result<(), Never> {
    match phase {
      Phase::Closed => {
        let _was = self.phases.remove(&panel);
      }
      Phase::Opening(_) | Phase::Open | Phase::Closing(_) => {
        let _was = self.phases.insert(panel, phase);
      }
    }

    Ok(())
  }

  pub(super) fn press(&mut self, panel: Panel) -> Result<PanelEffect, Never> {
    let Ok(phase) = self.phase(panel);
    let Ok(next) = pressed(phase);

    match next {
      Phase::Opening(_) => {
        let Ok(()) = self.displaced_by(panel);
      }
      Phase::Closed | Phase::Open | Phase::Closing(_) => {}
    }

    let Ok(()) = self.set_phase(panel, next);

    Ok(PanelEffect::RequestResident(panel))
  }

  fn displaced_by(&mut self, coming: Panel) -> Result<(), Never> {
    let Ok(drawn) = coming.drawn();

    match drawn {
      Presentation::ByTheKeyboard => {}
      Presentation::AsAPicker => {
        for (panel, phase) in &mut self.phases {
          let Ok(presentation) = panel.drawn();
          let Ok(next) = displaced(*phase, presentation, coming);
          *phase = next;
        }
      }
    }

    Ok(())
  }

  fn shown(self, up: &[Panel]) -> Result<Self, Never> {
    let up_2: BTreeSet<Panel> = up.iter().copied().collect();
    let arrived = up_2
      .iter()
      .reject(|panel| self.phases.contains_key(panel))
      .map(|panel| (*panel, Phase::Closed));
    let phases = self
      .phases
      .iter()
      .map(|(panel, phase)| (*panel, *phase))
      .chain(arrived)
      .flat_map(|(panel, phase)| {
        let standing = up_2.get(&panel).map_or(Up::NotThere, |_| Up::OnScreen);
        let Ok(seen) = self.seen(panel, phase, standing, &up_2);

        match seen {
          Phase::Closed => None,
          Phase::Opening(_) | Phase::Open | Phase::Closing(_) => Some((panel, seen)),
        }
      })
      .collect();

    Ok(Panels {
      phases,
      visible: up_2,
    })
  }

  fn seen(
    &self,
    panel: Panel,
    phase: Phase,
    standing: Up,
    up: &BTreeSet<Panel>,
  ) -> Result<Phase, Never> {
    let Ok(drawn) = panel.drawn();

    Ok(match (phase, standing, drawn) {
      (Phase::Opening(Requested::Running), Up::NotThere, _)
      | (
        Phase::Closing(Closing::ByPress(Requested::Running)),
        Up::OnScreen,
        Presentation::AsAPicker,
      ) => phase,
      (Phase::Closing(Closing::ForPicker(replacing)), Up::OnScreen, _) => {
        let Ok(replacement) = self.phase(replacing);

        {
          let Ok(selected) = Self::seen_for_on_screen(phase, up, replacing, replacement);
          selected
        }
      }
      (_, Up::OnScreen, _) => Phase::Open,
      (_, Up::NotThere, _) => Phase::Closed,
    })
  }

  fn seen_for_on_screen(
    phase: Phase,
    up: &BTreeSet<Panel>,
    replacing: Panel,
    replacement: Phase,
  ) -> Result<Phase, Never> {
    Ok(match (replacement, up.contains(&replacing).then_some(())) {
      (Phase::Opening(Requested::Running), _) | (_, Some(())) => phase,
      (_, None) => Phase::Open,
    })
  }
}

fn pressed(phase: Phase) -> Result<Phase, Never> {
  Ok(match phase {
    Phase::Closed | Phase::Closing(_) => Phase::Opening(Requested::Running),
    Phase::Open | Phase::Opening(_) => Phase::Closing(Closing::ByPress(Requested::Running)),
  })
}

fn displaced(phase: Phase, drawn: Presentation, coming: Panel) -> Result<Phase, Never> {
  Ok(match (phase, drawn) {
    (
      Phase::Open | Phase::Opening(_) | Phase::Closing(Closing::ForPicker(_)),
      Presentation::AsAPicker,
    ) => Phase::Closing(Closing::ForPicker(coming)),
    (Phase::Closed | Phase::Closing(Closing::ByPress(_)), Presentation::AsAPicker)
    | (_, Presentation::ByTheKeyboard) => phase,
  })
}

fn ended(phase: Phase) -> Result<Phase, Never> {
  Ok(match phase {
    Phase::Opening(_) => Phase::Opening(Requested::Ended),
    Phase::Closing(Closing::ByPress(_)) => Phase::Closing(Closing::ByPress(Requested::Ended)),
    Phase::Closed | Phase::Open | Phase::Closing(Closing::ForPicker(_)) => phase,
  })
}

#[doc = "Owner = the status bar owns each panel phase"]
#[doc = "Lifetime = 1 turn per panel event"]
#[doc = "Cost = 1 launch or resident request per turn"]
#[doc = "Failure = fall back to launch when a resident is unavailable"]
#[doc = "Recovery = reconcile against the next visible panel list"]
#[doc = "Late events = process termination against the current panel phase"]
#[doc = "Authorize Initialize by status bar -> none"]
#[doc = "Authorize Dispatched by resident dispatcher -> none"]
#[doc = "Authorize Ended by panel monitor -> none"]
#[doc = "Authorize Pressed by panel control -> RequestResident"]
#[doc = "Authorize ResidentUnavailable by resident dispatcher -> Start"]
#[doc = "Authorize Shown by compositor -> none"]
impl SingleEffectMachine for Panels {
  type Input = ();
  type State = Panels;
  type Request = PanelEvent;
  type Effect = PanelEffect;

  fn initialize(
    _input: &(),
    _previous: Option<Panels>,
  ) -> Result<SingleTransition<Panels, PanelEffect>, Never> {
    Ok(SingleTransition {
      state: Panels::default(),
      effect: None,
    })
  }

  fn handle(
    mut panels: Panels,
    event: PanelEvent,
  ) -> Result<SingleTransition<Panels, PanelEffect>, Never> {
    let effect = match event {
      PanelEvent::Pressed(panel) => {
        let Ok(effect) = panels.press(panel);

        Some(effect)
      }
      PanelEvent::Dispatched => None,
      PanelEvent::ResidentUnavailable(panel) => Some(PanelEffect::Start(panel)),
      PanelEvent::Ended(panel) => {
        let Ok(phase) = panels.phase(panel);
        let Ok(drawn) = panel.drawn();
        let Ok(next) = Self::handle_panel(phase, drawn);

        let Ok(()) = panels.set_phase(panel, next);

        None
      }
      PanelEvent::Shown(up) => {
        let Ok(shown) = panels.shown(&up);
        panels = shown;

        None
      }
    };

    Ok(SingleTransition {
      state: panels,
      effect,
    })
  }
}

impl Panels {
  fn handle_panel(phase: Phase, drawn: Presentation) -> Result<Phase, Never> {
    match drawn {
      Presentation::AsAPicker => ended(phase),
      Presentation::ByTheKeyboard => Ok(phase),
    }
  }
}

pub fn on_screen(layers: &[Layer], tab: Option<&str>) -> Result<Vec<Panel>, Never> {
  let up = |namespace: &str| {
    let Ok(up) = console_device_visibility::up(layers, namespace);

    up
  };
  let Ok(launcher) = InternalProgram::Launcher.name();
  let clipboard = console_panel_user_interface::handoff::CLIPBOARD;
  let Ok(music) = InternalProgram::MusicPanel.name();
  let Ok(notifications) = InternalProgram::NotificationsPanel.name();
  let Ok(calendar) = InternalProgram::CalendarPanel.name();
  let Ok(settings) = InternalProgram::SettingsPanel.name();
  let named = [
    (Panel::Launcher, up(launcher)),
    (Panel::Keyboard, up(console_device_visibility::KEYBOARD)),
    (Panel::Clipboard, up(clipboard)),
    (Panel::Music, up(music)),
    (Panel::Notifications, up(notifications)),
    (Panel::Calendar, up(calendar)),
  ];
  let settings_tab = match (up(settings), tab) {
    (Up::OnScreen, Some(front)) => SettingsTab::EVERY
      .into_iter()
      .find(|tab_2| {
        let Ok(title) = tab_2.title();

        title == front
      })
      .map(Panel::Settings),
    (Up::OnScreen, None) | (Up::NotThere, _) => None,
  };

  Ok(
    named
      .into_iter()
      .flat_map(|(panel, standing)| match standing {
        Up::OnScreen => Some(panel),
        Up::NotThere => None,
      })
      .chain(settings_tab)
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn after(events: &[PanelEvent]) -> Result<Panels, Never> {
    let mut panels = Panels::default();

    for event in events {
      let Ok(next) = Panels::handle(panels, event.clone());
      panels = next.state;
    }

    Ok(panels)
  }

  #[test]
  fn launcher_toggles_ask_the_host_and_keep_feedback_until_the_request_ends() {
    let press = PanelEvent::Pressed(Panel::Launcher);
    let Ok(opening) = Panels::handle(Panels::default(), press.clone());
    assert_eq!(
      opening.effect,
      Some(PanelEffect::RequestResident(Panel::Launcher))
    );
    assert_eq!(opening.state.lit(Panel::Launcher), Ok(Lit::Yes));

    let Ok(sent) = Panels::handle(opening.state, PanelEvent::Dispatched);
    assert_eq!(sent.effect, None);
    let Ok(waiting) = Panels::handle(sent.state, PanelEvent::Shown(vec![]));
    assert_eq!(waiting.state.lit(Panel::Launcher), Ok(Lit::Yes));

    let Ok(closing) = Panels::handle(waiting.state, press);
    assert_eq!(
      closing.effect,
      Some(PanelEffect::RequestResident(Panel::Launcher))
    );
    assert_eq!(closing.state.lit(Panel::Launcher), Ok(Lit::No));
    let Ok(ended) = Panels::handle(closing.state, PanelEvent::Ended(Panel::Launcher));
    let Ok(closed) = Panels::handle(ended.state, PanelEvent::Shown(vec![]));
    assert_eq!(closed.state.phase(Panel::Launcher), Ok(Phase::Closed));
  }

  #[test]
  fn an_unavailable_host_starts_the_launcher_once_for_the_same_press() -> Result<(), &'static str>
  {
    let Ok(first) = Panels::handle(Panels::default(), PanelEvent::Pressed(Panel::Launcher));
    let mut attempts = Vec::new();
    let settled = Panels::run_portable_effects(first, 2, &mut attempts, |effect| {
      move |performed: &mut Vec<PanelEffect>| {
        performed.push(effect);
        Ok(match effect {
          PanelEffect::RequestResident(panel) => PanelEvent::ResidentUnavailable(panel),
          PanelEffect::Start(panel) => PanelEvent::Ended(panel),
        })
      }
    })
    .map_err(|_| "the launcher requested a third attempt")?;
    assert_eq!(
      attempts,
      [
        PanelEffect::RequestResident(Panel::Launcher),
        PanelEffect::Start(Panel::Launcher)
      ]
    );
    assert_eq!(
      settled.phase(Panel::Launcher),
      Ok(Phase::Opening(Requested::Ended))
    );
    let Ok(observed) = Panels::handle(settled, PanelEvent::Shown(vec![]));
    assert_eq!(observed.state.lit(Panel::Launcher), Ok(Lit::No));
    Ok(())
  }

  #[test]
  fn a_second_press_before_the_first_panel_is_up_keeps_both_lit() {
    let Ok(panels) = after(&[
      PanelEvent::Pressed(Panel::Launcher),
      PanelEvent::Pressed(Panel::Keyboard),
      PanelEvent::Shown(vec![]),
    ]);

    assert_eq!(panels.lit(Panel::Keyboard), Ok(Lit::Yes));
    assert_eq!(
      panels.lit(Panel::Launcher),
      Ok(Lit::Yes),
      "the first press went dark under the thumb that pressed it"
    );
  }

  #[test]
  fn a_press_asks_for_its_panel_whichever_way_it_goes() {
    let calendar = Panel::Calendar;
    let Ok(opening) = Panels::handle(Panels::default(), PanelEvent::Pressed(calendar));
    let Ok(waiting) = Panels::handle(opening.state, PanelEvent::Shown(vec![]));
    let Ok(closing) = Panels::handle(waiting.state, PanelEvent::Pressed(calendar));
    let Ok(ended) = Panels::handle(closing.state, PanelEvent::Ended(calendar));

    assert_eq!(opening.effect, Some(PanelEffect::RequestResident(calendar)));
    assert_eq!(waiting.effect, None);
    assert_eq!(closing.effect, Some(PanelEffect::RequestResident(calendar)));
    assert_eq!(ended.effect, None);
    assert_eq!(
      ended.state.lit(calendar),
      Ok(Lit::No),
      "the compositor has never shown the calendar"
    );
  }

  #[test]
  fn the_clock_follows_the_calendar_through_open_and_close_requests() {
    let calendar = Panel::Calendar;
    let Ok(opening) = after(&[PanelEvent::Pressed(calendar), PanelEvent::Shown(vec![])]);
    assert_eq!(
      opening.phase(calendar),
      Ok(Phase::Opening(Requested::Running))
    );
    assert_eq!(opening.lit(calendar), Ok(Lit::No));

    let mut panels = opening;

    for (event, lit) in [
      (PanelEvent::Shown(vec![calendar]), Lit::Yes),
      (PanelEvent::Pressed(calendar), Lit::Yes),
      (PanelEvent::Ended(calendar), Lit::Yes),
      (PanelEvent::Shown(vec![]), Lit::No),
    ] {
      let Ok(next) = Panels::handle(panels, event);
      panels = next.state;
      assert_eq!(panels.lit(calendar), Ok(lit));
    }
  }

  #[test]
  fn a_panel_whose_program_ended_without_it_is_let_go() {
    let Ok(panels) = after(&[
      PanelEvent::Pressed(Panel::Music),
      PanelEvent::Ended(Panel::Music),
      PanelEvent::Shown(vec![]),
    ]);

    assert_eq!(panels.phase(Panel::Music), Ok(Phase::Closed));
  }

  #[test]
  fn the_keyboard_waits_for_the_screen_because_its_program_only_asks() {
    let Ok(panels) = after(&[
      PanelEvent::Pressed(Panel::Keyboard),
      PanelEvent::Ended(Panel::Keyboard),
      PanelEvent::Shown(vec![]),
    ]);

    assert_eq!(panels.lit(Panel::Keyboard), Ok(Lit::Yes));

    let Ok(up) = after(&[
      PanelEvent::Pressed(Panel::Keyboard),
      PanelEvent::Ended(Panel::Keyboard),
      PanelEvent::Shown(vec![Panel::Keyboard]),
    ]);

    assert_eq!(up.phase(Panel::Keyboard), Ok(Phase::Open));
  }

  #[test]
  fn a_panel_dims_on_press_and_closes_when_it_leaves_the_screen() {
    let Ok(panels) = after(&[
      PanelEvent::Shown(vec![Panel::Notifications]),
      PanelEvent::Pressed(Panel::Notifications),
    ]);

    assert_eq!(panels.lit(Panel::Notifications), Ok(Lit::No));

    let Ok(gone) = after(&[
      PanelEvent::Shown(vec![Panel::Notifications]),
      PanelEvent::Pressed(Panel::Notifications),
      PanelEvent::Shown(vec![]),
    ]);

    assert_eq!(gone.phase(Panel::Notifications), Ok(Phase::Closed));
  }

  #[test]
  fn a_launcher_that_is_still_visible_after_a_close_attempt_lights_again() {
    let Ok(panels) = after(&[
      PanelEvent::Shown(vec![Panel::Launcher]),
      PanelEvent::Pressed(Panel::Launcher),
      PanelEvent::Ended(Panel::Launcher),
      PanelEvent::Shown(vec![Panel::Launcher]),
    ]);

    assert_eq!(panels.phase(Panel::Launcher), Ok(Phase::Open));
  }

  #[test]
  fn a_launcher_close_stays_dark_while_the_compositor_still_lists_it() {
    let Ok(pending) = after(&[
      PanelEvent::Shown(vec![Panel::Launcher]),
      PanelEvent::Pressed(Panel::Launcher),
      PanelEvent::Shown(vec![Panel::Launcher]),
    ]);
    assert_eq!(pending.lit(Panel::Launcher), Ok(Lit::No));
  }

  #[test]
  fn a_picker_replacement_lights_only_the_incoming_slot_during_handoff() {
    let settings = Panel::Settings(SettingsTab::Display);
    let Ok(during) = after(&[
      PanelEvent::Shown(vec![settings]),
      PanelEvent::Pressed(Panel::Launcher),
      PanelEvent::Shown(vec![settings]),
      PanelEvent::Shown(vec![settings, Panel::Launcher]),
    ]);

    assert_eq!(during.lit(settings), Ok(Lit::No));
    assert_eq!(during.lit(Panel::Launcher), Ok(Lit::Yes));
  }

  #[test]
  fn a_settings_panel_that_stays_visible_after_a_failed_replacement_lights_again() {
    let settings = Panel::Settings(SettingsTab::Display);
    let Ok(panels) = after(&[
      PanelEvent::Shown(vec![settings]),
      PanelEvent::Pressed(Panel::Launcher),
      PanelEvent::Ended(Panel::Launcher),
      PanelEvent::Shown(vec![settings]),
    ]);

    assert_eq!(panels.lit(settings), Ok(Lit::Yes));
    assert_eq!(panels.lit(Panel::Launcher), Ok(Lit::No));
  }

  #[test]
  fn a_tab_pressed_puts_out_the_tab_it_replaces_at_once() {
    let sound = Panel::Settings(SettingsTab::Sound);
    let display = Panel::Settings(SettingsTab::Display);
    let Ok(panels) = after(&[PanelEvent::Shown(vec![sound]), PanelEvent::Pressed(display)]);

    assert_eq!(panels.lit(display), Ok(Lit::Yes));
    assert_eq!(panels.lit(sound), Ok(Lit::No));

    let Ok(switched) = after(&[
      PanelEvent::Shown(vec![sound]),
      PanelEvent::Pressed(display),
      PanelEvent::Shown(vec![display]),
    ]);

    assert_eq!(switched.phase(display), Ok(Phase::Open));
    assert_eq!(switched.phase(sound), Ok(Phase::Closed));
  }

  #[test]
  fn a_picker_opened_leaves_the_keyboard_alone() {
    let Ok(panels) = after(&[
      PanelEvent::Shown(vec![Panel::Keyboard]),
      PanelEvent::Pressed(Panel::Launcher),
    ]);

    assert_eq!(panels.lit(Panel::Keyboard), Ok(Lit::Yes));
  }

  #[test]
  fn a_settings_slot_is_on_the_screen_only_while_its_own_tab_is_in_front() {
    let Ok(settings) = InternalProgram::SettingsPanel.name();

    let layers = vec![Layer {
      namespace: settings.to_string(),
      address: None,
      x: Some(0),
      y: Some(0),
      width: Some(640),
      height: Some(480),
    }];
    for tab in SettingsTab::EVERY {
      let Ok(title) = tab.title();
      assert_eq!(
        on_screen(&layers, Some(&title)),
        Ok(vec![Panel::Settings(tab)])
      );
    }

    assert_eq!(on_screen(&layers, None), Ok(vec![]));
    assert_eq!(on_screen(&[], Some("Display")), Ok(vec![]));
  }
}
