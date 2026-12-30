//! Accessibility callbacks enqueue actions and lifecycle transitions. The panel
//! loop owns the published node identifiers and checks each queued action against
//! its current view. A full lifecycle mailbox requests a full tree because the
//! adapter may have transitioned while the panel was drawing.

use console_core_arithmetic::{SignedValue, WithinLimitsAdd, WithinLimitsDivide};
use console_core_iteration::reject::*;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, Hash, RandomState};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

use accesskit::{
  Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Node,
  NodeId, Rect, Role, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use console_core_controls::{Range, Switch};
use console_core_geometry::Point;
use console_core_never::Never;
use console_draw_surface::KeyboardFocus;

use super::{
  Beside, Card, HitRegion, HitTarget, Lands, Owner, PageHit, PanelHit, Panelled, RowHit, Secret,
  State, TrackHit, Viewport, nth,
};
use crate::frames::{self, Notice};
use crate::page::{self, ActionOutcome, Control, Face, Heading, Row};

const ROOT: NodeId = NodeId(0);
const REQUEST_LIMIT: u16 = 16;

#[derive(Clone, Copy)]
enum LifecycleEvent {
  Activate,
  Deactivate,
}

#[derive(Clone)]
struct Lifecycle(SyncSender<LifecycleEvent>);

impl Lifecycle {
  fn notify(&self, event: LifecycleEvent) -> Result<(), Never> {
    match self.0.try_send(event) {
      Ok(()) | Err(TrySendError::Full(_)) => frames::tell(Notice::Accessibility),
      Err(TrySendError::Disconnected(_bridge_has_ended)) => Ok(()),
    }
  }
}

impl ActivationHandler for Lifecycle {
  fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
    let Ok(()) = self.notify(LifecycleEvent::Activate);
    None
  }
}

impl DeactivationHandler for Lifecycle {
  fn deactivate_accessibility(&mut self) {
    let Ok(()) = self.notify(LifecycleEvent::Deactivate);
  }
}

struct Requests(SyncSender<ActionRequest>);

impl ActionHandler for Requests {
  fn do_action(&mut self, request: ActionRequest) {
    let supported = matches!(
      request.action,
      Action::Click
        | Action::Focus
        | Action::Increment
        | Action::Decrement
        | Action::SetValue
        | Action::ScrollDown
        | Action::ScrollUp
    );

    let allowed =
      match ((request.target_tree, supported) == (TreeId::ROOT, true)).then_some(request) {
        Some(supported_request) => supported_request,
        None => return,
      };

    match self.0.try_send(allowed) {
      Ok(()) | Err(TrySendError::Full(_)) => {
        let Ok(()) = frames::tell(Notice::Accessibility);
      }
      Err(TrySendError::Disconnected(expired)) => drop(expired),
    }
  }
}

pub(super) enum ViewChange {
  Unchanged,
  Different,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeChange {
  InitialTree,
  ChangedNodes,
}

#[derive(Clone, Copy)]
enum Publication {
  Inactive,
  Initial,
  Published,
}

impl Publication {
  fn advance(self, events: &Receiver<LifecycleEvent>) -> Result<Self, Never> {
    let mut next = self;
    let mut delivered = 0u16;
    let Ok(capacity) = console_core_number_conversion::index(REQUEST_LIMIT);

    for event in events.try_iter().take(capacity) {
      next = match event {
        LifecycleEvent::Activate => Self::Initial,
        LifecycleEvent::Deactivate => Self::Inactive,
      };
      delivered = delivered.within_limits_add(1);
    }

    Ok(
      match ::core::cmp::Ord::cmp(
        &::core::convert::identity(delivered),
        &::core::convert::identity(REQUEST_LIMIT),
      ) {
        ::core::cmp::Ordering::Equal => Self::Initial,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => next,
      },
    )
  }
}

pub(super) struct Bridge {
  adapter: accesskit_unix::Adapter,
  lifecycle: Receiver<LifecycleEvent>,
  requests: Receiver<ActionRequest>,
  ids: RandomState,
  published: Snapshot,
  publication: Publication,
  focus: KeyboardFocus,
  name: String,
}

impl Bridge {
  #[must_use]
  pub(super) fn new(name: &str) -> Result<Self, Never> {
    let Ok(capacity) = console_core_number_conversion::index(REQUEST_LIMIT);
    let (notify, lifecycle) = mpsc::sync_channel(capacity);
    let registration = Lifecycle(notify);
    let (send, requests) = mpsc::sync_channel(capacity);
    let adapter =
      accesskit_unix::Adapter::new(registration.clone(), Requests(send), registration);

    Ok(Self {
      adapter,
      lifecycle,
      requests,
      ids: RandomState::new(),
      published: Snapshot::default(),
      publication: Publication::Inactive,
      focus: KeyboardFocus::Elsewhere,
      name: name.to_owned(),
    })
  }

  pub(super) fn update(
    &mut self,
    change: ViewChange,
    focus: KeyboardFocus,
    state: &State,
    view: &Panelled,
  ) -> Result<(), Never> {
    match (focus != self.focus).then_some(focus) {
      Some(next) => {
        self
          .adapter
          .update_window_focus_state(next == KeyboardFocus::Here);
        self.focus = next;
      }
      None => {}
    }

    let Ok(publication) = self.publication.advance(&self.lifecycle);
    self.publication = publication;

    match (publication, change) {
      (Publication::Inactive, _) => self.published = Snapshot::default(),
      (Publication::Published, ViewChange::Unchanged) => {}
      (Publication::Initial, _) | (Publication::Published, ViewChange::Different) => {
        let Ok(next) = Snapshot::from_panel(&self.ids, &self.name, state, view);
        let Ok(()) = self.publish(next);
      }
    }

    Ok(())
  }

  fn publish(&mut self, next: Snapshot) -> Result<(), Never> {
    let applied = Cell::new(None);
    let former = self.publication;
    let lifecycle = &self.lifecycle;
    let previous = &self.published;

    self.adapter.update_if_active(|| {
      let Ok(publication) = former.advance(lifecycle);
      let change = match publication {
        Publication::Inactive | Publication::Initial => TreeChange::InitialTree,
        Publication::Published => TreeChange::ChangedNodes,
      };
      let Ok(update) = next.changes(previous, change);
      applied.set(Some(Publication::Published));
      update
    });

    match applied.get() {
      Some(publication) => {
        self.publication = publication;
        self.published = next;
      }
      None => {
        self.publication = Publication::Inactive;
        self.published = Snapshot::default();
      }
    }

    Ok(())
  }

  #[must_use]
  pub(super) fn action(
    &mut self,
    focus: KeyboardFocus,
    view: &Panelled,
  ) -> Result<Option<Requested>, Never> {
    let Ok(publication) = self.publication.advance(&self.lifecycle);
    self.publication = publication;
    let Ok(limit) = console_core_number_conversion::index(REQUEST_LIMIT);

    for request in self.requests.try_iter().take(limit) {
      match (focus, self.publication) {
        (KeyboardFocus::Here, Publication::Published) => {}
        (KeyboardFocus::Here, Publication::Inactive | Publication::Initial)
        | (KeyboardFocus::Elsewhere, _) => continue,
      }

      let Ok(hit) = self.published.action(request, view);

      match hit {
        Some(action) => {
          let Ok(()) = frames::tell(Notice::Accessibility);
          return Ok(Some(action));
        }
        None => {}
      }
    }

    Ok(None)
  }
}

pub(super) struct Snapshot {
  nodes: HashMap<NodeId, Node>,
  targets: HashMap<NodeId, Target>,
  focus: NodeId,
}

#[derive(Clone, Copy)]
enum Target {
  Region(HitRegion),
  Choice { picker: HitRegion, which: u32 },
}

pub(super) struct Requested {
  pub(super) action: Action,
  target: Option<Target>,
  data: Option<ActionData>,
}

impl Default for Snapshot {
  fn default() -> Self {
    Self {
      nodes: HashMap::new(),
      targets: HashMap::new(),
      focus: ROOT,
    }
  }
}

#[derive(Default)]
struct RowNodes {
  parent: Option<NodeId>,
  controls: Vec<NodeId>,
}

impl Snapshot {
  fn insert(
    &mut self,
    ids: &RandomState,
    key: impl Hash,
    node: Node,
  ) -> Result<Option<NodeId>, Never> {
    let first = ids.hash_one(key);
    let Ok(count) = console_core_number_conversion::fitted::<_, u64>(self.nodes.len());
    let available = (0..count.within_limits_add(2))
      .map(|offset| NodeId(first.wrapping_add(offset)))
      .reject(|id| *id == ROOT)
      .find(|id| !self.nodes.contains_key(id));

    match available {
      Some(id) => {
        let _prior_node = self.nodes.insert(id, node);
      }
      None => {}
    }

    Ok(available)
  }

  #[must_use]
  pub(super) fn from_panel(
    ids: &RandomState,
    name: &str,
    state: &State,
    view: &Panelled,
  ) -> Result<Self, Never> {
    let mut snapshot = Self::default();
    let mut children = Vec::new();
    let mut rows = BTreeMap::new();
    let Ok(mut window) = named(Role::Window, name);

    let scroll = matches!(
      (&state.asking, &state.sure, state.rows.as_slice()),
      (None, None, [_, ..])
    );
    let scrolling = scroll.then_some([Action::ScrollDown, Action::ScrollUp]);

    for action in scrolling.into_iter().flatten() {
      window.add_action(action);
    }

    let Ok(prompt) = snapshot.prompt_node(ids, state);
    children.extend(prompt);

    for hit in &view.touching {
      let Ok(()) = snapshot.record_hit(ids, state, *hit, (&mut rows, &mut children));
    }

    let Ok(()) = snapshot.attach_rows(rows, &mut children);
    window.set_children(children);
    let _prior_root = snapshot.nodes.insert(ROOT, window);
    Ok(snapshot)
  }

  fn attach_rows(
    &mut self,
    rows: BTreeMap<u32, RowNodes>,
    children: &mut Vec<NodeId>,
  ) -> Result<(), Never> {
    for (_, row) in rows {
      match row.parent {
        Some(id) => {
          match self.nodes.get_mut(&id) {
            Some(node) => node.set_children(row.controls),
            None => {}
          }

          children.push(id);
        }
        None => children.extend(row.controls),
      }
    }

    Ok(())
  }

  fn prompt_node(&mut self, ids: &RandomState, state: &State) -> Result<Option<NodeId>, Never> {
    match (state.asking.as_ref(), state.sure.as_ref()) {
      (Some(prompt), _) => {
        let Ok(role) = Self::prompt_node_role(prompt);
        let Ok(mut node) = named(role, &prompt.question);

        match prompt.secret {
          Secret::No => {
            let Ok(value) = prompt.typed.text();
            let Ok(text) = safe_text(value);
            node.set_value(text);
          }
          Secret::Hidden | Secret::Shown => {}
        }

        let Ok(id) = self.insert(ids, ("prompt", prompt.identity), node);
        let Ok(()) = self.focus_node(id);
        Ok(id)
      }
      (None, Some(sure)) => {
        let Ok(mut node) = named(Role::Heading, &sure.question);
        let Ok(about) = safe_text(&sure.about);
        node.set_description(about);
        self.insert(ids, ("confirm", state.here, &sure.question), node)
      }
      (None, None) => Ok(None),
    }
  }

  fn prompt_node_role(prompt: &crate::surface::Prompt) -> Result<Role, Never> {
    Ok(match prompt.secret {
      Secret::No => Role::TextInput,
      Secret::Hidden | Secret::Shown => Role::PasswordInput,
    })
  }

  fn focus_node(&mut self, id: Option<NodeId>) -> Result<(), Never> {
    match id {
      Some(node) => self.focus = node,
      None => {}
    }

    Ok(())
  }

  fn record_hit(
    &mut self,
    ids: &RandomState,
    state: &State,
    hit: HitRegion,
    (rows, children): (&mut BTreeMap<u32, RowNodes>, &mut Vec<NodeId>),
  ) -> Result<(), Never> {
    let Ok((_, owner)) = hit.lands.label_and_owner();
    let Ok(row) = Self::record_row(state, owner);
    let Ok(hit_node) = hit_node(state, hit.lands, row.map(|(_, selected)| selected));
    let mut node = match hit_node {
      Some(accessible) => accessible,
      None => return Ok(()),
    };
    let at = hit.panel.at;
    let size = hit.panel.size;
    node.set_bounds(Rect {
      x0: f64::from(at.x),
      y0: f64::from(at.y),
      x1: f64::from(at.x) + f64::from(size.width),
      y1: f64::from(at.y) + f64::from(size.height),
    });
    let Ok(inserted) = self.insert_hit((ids, state), hit, row, node);
    let id = match inserted {
      Some(accessible) => accessible,
      None => return Ok(()),
    };
    let _prior_target = self.targets.insert(id, Target::Region(hit));

    let Ok(()) = Self::record_hit_for_row(hit, rows, children, row, id);

    let Ok(focus) = focused(state, hit.lands);

    self.record_focus(id, focus)
  }

  fn insert_hit(
    &mut self,
    (ids, state): (&RandomState, &State),
    hit: HitRegion,
    row: Option<(u32, &Row)>,
    mut node: Node,
  ) -> Result<Option<NodeId>, Never> {
    let Ok(region) = slot(hit.lands);

    match row {
      Some((index, selected)) => {
        let Ok(key) = row_key(selected, index);

        match hit.lands {
          Lands::Picker { .. } => {
            let Ok(options) = self.picker_choices(ids, (state.here, key), hit, selected);
            node.set_children(options);
          }
          Lands::Row(_)
          | Lands::Nudge { .. }
          | Lands::Else(_)
          | Lands::ButtonPress { .. }
          | Lands::Seek { .. }
          | Lands::Slider { .. }
          | Lands::Tab(_)
          | Lands::More(_)
          | Lands::Search
          | Lands::Answer(_)
          | Lands::Back
          | Lands::Reveal => {}
        }

        self.insert(ids, ("row", state.here, key, region), node)
      }
      None => self.insert_panel_hit(ids, state, (hit.lands, region), node),
    }
  }

  fn insert_panel_hit(
    &mut self,
    ids: &RandomState,
    state: &State,
    (lands, region): (Lands, Slot),
    node: Node,
  ) -> Result<Option<NodeId>, Never> {
    match lands {
      Lands::Reveal => self.insert(ids, ("reveal", state.prompt_identity), node),
      Lands::Search => self.insert(ids, ("search", state.here), node),
      Lands::Answer(_) => {
        let label = node.label().map_or("", |text| text).to_owned();
        self.insert(ids, ("answer", region, label), node)
      }
      Lands::Row(_)
      | Lands::Nudge { .. }
      | Lands::Else(_)
      | Lands::ButtonPress { .. }
      | Lands::Seek { .. }
      | Lands::Slider { .. }
      | Lands::Picker { .. }
      | Lands::Tab(_)
      | Lands::More(_)
      | Lands::Back => self.insert(ids, ("panel", region), node),
    }
  }

  fn record_row(state: &State, owner: Owner) -> Result<Option<(u32, &Row)>, Never> {
    Ok(match owner {
      Owner::Row(index) => {
        let Ok(found) = nth(&state.rows, index);
        found.map(|selected| (index, selected))
      }
      Owner::Card => None,
    })
  }

  fn record_hit_for_row(
    hit: HitRegion,
    rows: &mut BTreeMap<u32, RowNodes>,
    children: &mut Vec<NodeId>,
    row: Option<(u32, &Row)>,
    id: NodeId,
  ) -> Result<(), Never> {
    match row {
      Some((index, _)) => {
        let entry = rows.entry(index).or_default();

        match (hit.lands == Lands::Row(index)).then_some(id) {
          Some(parent) => entry.parent = Some(parent),
          None => entry.controls.push(id),
        }
      }
      None => children.push(id),
    }

    Ok(())
  }

  fn record_focus(&mut self, id: NodeId, focus: KeyboardFocus) -> Result<(), Never> {
    match focus {
      KeyboardFocus::Here => self.focus = id,
      KeyboardFocus::Elsewhere => {}
    }

    Ok(())
  }

  fn picker_choices(
    &mut self,
    ids: &RandomState,
    (tab, key): (u32, RowKey<'_>),
    picker: HitRegion,
    row: &Row,
  ) -> Result<Vec<NodeId>, Never> {
    let choices = {
      let optional_choices = row.choices.as_ref();

      match optional_choices {
        Some(matched_choices) => matched_choices,
        ::core::option::Option::None => return Ok(Vec::new()),
      }
    };

    let mut children = Vec::new();

    for (index, value) in choices.said.iter().enumerate() {
      let Ok(which) = console_core_number_conversion::fitted::<_, u32>(index);
      let Ok(choice) = Self::picker_choices_set_toggled(choices, value, which);

      let Ok(inserted) = self.insert(ids, ("choice", tab, &key, which, value), choice);

      match inserted {
        Some(id) => {
          let _prior_target = self.targets.insert(id, Target::Choice { picker, which });
          children.push(id);
        }
        ::core::option::Option::None => {}
      }
    }

    Ok(children)
  }

  fn picker_choices_set_toggled(
    choices: &crate::page::Choices,
    value: &str,
    which: u32,
  ) -> Result<Node, Never> {
    let Ok(mut choice) = named(Role::RadioButton, value);
    choice.set_toggled(
      match ::core::cmp::Ord::cmp(
        &::core::convert::identity(which),
        &::core::convert::identity(choices.chosen),
      ) {
        ::core::cmp::Ordering::Equal => Toggled::True,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Toggled::False,
      },
    );

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(which),
      &::core::convert::identity(choices.chosen),
    ) {
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        choice.add_action(Action::Click);
      }
      ::core::cmp::Ordering::Equal => {}
    }

    Ok(choice)
  }

  #[must_use]
  pub(super) fn changes(&self, previous: &Self, change: TreeChange) -> Result<TreeUpdate, Never> {
    let initial = match change {
      TreeChange::InitialTree => true,
      TreeChange::ChangedNodes => previous.nodes.is_empty(),
    };
    let nodes = self
      .nodes
      .iter()
      .reject(|(id, node)| (initial, previous.nodes.get(id)) == (false, Some(*node)))
      .map(|(id, node)| (*id, node.clone()))
      .collect();

    Ok(TreeUpdate {
      nodes,
      tree: initial.then(|| TreeInfo::new(ROOT)),
      tree_id: TreeId::ROOT,
      focus: self.focus,
    })
  }

  #[must_use]
  pub(super) fn action(
    &self,
    request: ActionRequest,
    view: &Panelled,
  ) -> Result<Option<Requested>, Never> {
    Ok(self.nodes.get(&request.target_node).and_then(|node| {
      (request.target_tree == TreeId::ROOT).then_some(())?;
      let allowed = node.supports_action(request.action).then_some(request)?;

      match allowed.target_node {
        ROOT => {
          return Some(Requested {
            action: allowed.action,
            target: None,
            data: allowed.data,
          });
        }
        _ => {}
      }

      let hit = self.targets.get(&allowed.target_node).reject(|target| {
        let hit = match target {
          Target::Region(hit) | Target::Choice { picker: hit, .. } => hit,
        };
        !view.touching.contains(hit)
      });

      hit.map(|target| Requested {
        action: allowed.action,
        target: Some(*target),
        data: allowed.data,
      })
    }))
  }
}

#[derive(Clone, Copy, Hash)]
enum RowKey<'a> {
  Key(&'a str),
  At(u32, &'a str, &'a str),
}

#[must_use]
fn row_key(row: &Row, index: u32) -> Result<RowKey<'_>, Never> {
  Ok(
    row
      .key
      .as_deref()
      .map_or(RowKey::At(index, &row.says, &row.aside), RowKey::Key),
  )
}

type Slot = (&'static str, i64);

fn slot(lands: Lands) -> Result<Slot, Never> {
  match HitTarget::from(lands) {
    HitTarget::RowHit(target) => target.slot(),
    HitTarget::TrackHit(target) => target.slot(),
    HitTarget::PageHit(target) => target.slot(),
    HitTarget::PanelHit(target) => target.slot(),
  }
}

impl RowHit {
  fn slot(self) -> Result<Slot, Never> {
    Ok(match self {
      Self::Row(_) => ("row", 0),
      Self::Nudge { step, .. } => ("step", i64::from(step)),
      Self::Else(_) => ("else", 0),
      Self::ButtonPress { which, .. } => ("button", i64::from(which)),
    })
  }
}

impl TrackHit {
  fn slot(self) -> Result<Slot, Never> {
    Ok(match self {
      Self::Seek { .. } => ("seek", 0),
      Self::Slider { .. } => ("slider", 0),
      Self::Picker { .. } => ("picker", 0),
    })
  }
}

impl PageHit {
  fn slot(self) -> Result<Slot, Never> {
    Ok(match self {
      Self::Tab(index) => ("tab", i64::from(index)),
      Self::More(step) => ("more", i64::from(step)),
      Self::Search => ("search", 0),
    })
  }
}

impl PanelHit {
  fn slot(self) -> Result<Slot, Never> {
    Ok(match self {
      Self::Answer(index) => ("answer", i64::from(index)),
      Self::Back => ("back", 0),
      Self::Reveal => ("reveal", 0),
    })
  }
}

#[must_use]
fn safe_text(text: &str) -> Result<String, Never> {
  Ok(text.replace('\0', "\u{fffd}"))
}

#[must_use]
fn named(role: Role, name: &str) -> Result<Node, Never> {
  let mut node = Node::new(role);
  let Ok(label) = safe_text(name);
  node.set_label(label);
  Ok(node)
}

#[must_use]
fn button(name: &str) -> Result<Node, Never> {
  let Ok(mut node) = named(Role::Button, name);
  node.add_action(Action::Click);
  Ok(node)
}

#[must_use]
fn hit_node(state: &State, lands: Lands, row: Option<&Row>) -> Result<Option<Node>, Never> {
  match HitTarget::from(lands) {
    HitTarget::PageHit(hit) => page_node(state, hit),
    HitTarget::PanelHit(hit) => panel_node(state, hit),
    HitTarget::RowHit(hit) => row.map_or(Ok(None), |selected| hit_row_node(state, hit, selected)),
    HitTarget::TrackHit(hit) => row.map_or(Ok(None), |selected| track_node(hit, selected)),
  }
}

fn page_node(state: &State, target: PageHit) -> Result<Option<Node>, Never> {
  match target {
    PageHit::Tab(index) => tab_node(state, index),
    PageHit::Search => search_node(state),
    PageHit::More(step) => hit_node_button(step).map(Some),
  }
}

fn panel_node(state: &State, target: PanelHit) -> Result<Option<Node>, Never> {
  match target {
    PanelHit::Back => button("Back").map(Some),
    PanelHit::Answer(index) => answer_node(state, index),
    PanelHit::Reveal => reveal_node(state),
  }
}

fn tab_node(state: &State, index: u32) -> Result<Option<Node>, Never> {
  let Ok(found) = nth(&state.pages, index);
  let page = match found {
    Some(current) => current,
    None => return Ok(None),
  };
  let Ok(mut tab) = named(Role::Tab, &page.title);
  tab.set_selected(state.here == index);
  tab.add_action(Action::Click);

  Ok(Some(tab))
}

fn answer_node(state: &State, index: u32) -> Result<Option<Node>, Never> {
  let prompt = match state.sure.as_ref() {
    Some(confirming) => confirming,
    None => return Ok(None),
  };
  let Ok(found) = nth(&prompt.answers, index);
  let answer = match found {
    Some(value) => value,
    None => return Ok(None),
  };

  button(answer).map(Some)
}

fn search_node(state: &State) -> Result<Option<Node>, Never> {
  let Ok(search) = state.search();
  let field = match search {
    Some(field) => field,
    None => return Ok(None),
  };
  let Ok(mut node) = named(Role::SearchInput, &field.about);
  let Ok(value) = state.typed.text();
  let Ok(text) = safe_text(value);
  node.set_value(text);
  node.add_action(Action::Click);
  node.add_action(Action::Focus);

  Ok(Some(node))
}

fn reveal_node(state: &State) -> Result<Option<Node>, Never> {
  match state.asking.as_ref().map(|prompt| prompt.secret) {
    Some(Secret::Hidden) => button("Show password").map(Some),
    Some(Secret::Shown) => button("Hide password").map(Some),
    Some(Secret::No) | None => Ok(None),
  }
}

fn hit_node_button(step: i32) -> core::result::Result<Node, Never> {
  button(
    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(step),
      &::core::convert::identity(0),
    ) {
      ::core::cmp::Ordering::Less => "Previous tabs",
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => "Next tabs",
    },
  )
}

fn hit_row_node(state: &State, hit: RowHit, row: &Row) -> Result<Option<Node>, Never> {
  match hit {
    RowHit::Row(_) => row_node(row, &state.selected).map(Some),
    RowHit::Else(_) => button(&format!("More options for {}", row.says)).map(Some),
    RowHit::ButtonPress { which, .. } => press_node(row, which),
    RowHit::Nudge { step, .. } => nudge_node(row, step).map(Some),
  }
}

fn nudge_node(row: &Row, step: i32) -> Result<Node, Never> {
  let Ok((less, more)) = crate::page::ends_of(row);
  button(match step {
    ..0 => less,
    0.. => more,
  })
}

fn press_node(row: &Row, which: u32) -> Result<Option<Node>, Never> {
  let buttons = match row.buttons.as_ref() {
    Some(group) => group,
    None => return Ok(None),
  };
  let Ok(found) = nth(&buttons.presses, which);
  let press = match found {
    Some(selected) => selected,
    None => return Ok(None),
  };

  let Ok(label) = press_label(press.face, which);
  button(&label).map(Some)
}

fn press_label(face: Face, which: u32) -> Result<String, Never> {
  Ok(match face {
    Face::Written(text) => text.to_owned(),
    Face::Swatch(_) => format!("Color {}", which.within_limits_add(1)),
    Face::Glyph(icon) => {
      let Ok(name) = icon.name();
      name.trim_end_matches("-symbolic").replace('-', " ")
    }
  })
}

fn track_node(hit: TrackHit, row: &Row) -> Result<Option<Node>, Never> {
  match hit {
    TrackHit::Seek { .. } => Ok(None),
    TrackHit::Picker { .. } => named(Role::RadioGroup, &row.says).map(Some),
    TrackHit::Slider { .. } => slider_node(row),
  }
}

fn slider_node(row: &Row) -> Result<Option<Node>, Never> {
  let slider = match row.control {
    Some(Control::Slider(value)) => value,
    Some(Control::Switch(_)) | None => return Ok(None),
  };
  let Ok(mut slider_node) = named(Role::Slider, &row.says);
  let Ok(at) = slider.at();
  let Ok(most) = slider.most();
  slider_node.set_numeric_value(f64::from(at));
  slider_node.set_min_numeric_value(0.0);
  slider_node.set_max_numeric_value(f64::from(most.get()));
  slider_node.set_numeric_value_step(1.0);
  slider_node.add_action(Action::SetValue);
  slider_node.add_action(Action::Increment);
  slider_node.add_action(Action::Decrement);

  Ok(Some(slider_node))
}

#[must_use]
fn row_node(row: &Row, selected: &[String]) -> Result<Node, Never> {
  let Ok(mut node) = row_identity(row);

  match row.aside.as_str() {
    "" => {}
    detail => {
      let Ok(aside) = safe_text(detail);
      node.set_description(aside);
    }
  }

  match row.key.as_ref() {
    Some(key) => node.set_selected(selected.contains(key)),
    None => {}
  }

  let Ok(()) = row_actions(row, &mut node);
  Ok(node)
}

fn row_identity(row: &Row) -> Result<Node, Never> {
  let Ok(heading) = row.heading();
  let title = row
    .headline
    .as_ref()
    .map_or(row.says.as_str(), |headline| &headline.title);

  match (row.control, heading) {
    (Some(Control::Switch(switch)), _) => {
      let Ok(mut toggle) = named(Role::Switch, title);
      toggle.set_toggled(match switch {
        Switch::On => Toggled::True,
        Switch::Off => Toggled::False,
      });
      Ok(toggle)
    }
    (Some(Control::Slider(_)) | None, Heading::Yes) => named(Role::Heading, title),
    (Some(Control::Slider(_)) | None, Heading::No) => named(Role::ListItem, title),
  }
}

fn row_actions(row: &Row, node: &mut Node) -> Result<(), Never> {
  let Ok(interaction) = row.interaction();

  match interaction {
    page::Action::Yes => node.add_action(Action::Focus),
    page::Action::None => {}
  }

  match (!matches!((&row.does, &row.buttons), (None, None))).then_some(Action::Click) {
    Some(action) => node.add_action(action),
    None => {}
  }

  Ok(())
}

#[must_use]
fn focused(state: &State, lands: Lands) -> Result<KeyboardFocus, Never> {
  let Ok(mode) = super::driving(state);
  let matched = match (mode, HitTarget::from(lands)) {
    (super::Driving::Search, _) => lands == Lands::Search,
    (_, HitTarget::PanelHit(PanelHit::Answer(index))) => {
      state.sure.as_ref().is_some_and(|sure| sure.at == index)
    }
    (_, HitTarget::RowHit(hit)) => return row_focus(state, hit),
    _ => false,
  };

  focus_of(matched.then_some(KeyboardFocus::Here))
}

fn focus_of(focus: Option<KeyboardFocus>) -> Result<KeyboardFocus, Never> {
  Ok(match focus {
    Some(current) => current,
    None => KeyboardFocus::Elsewhere,
  })
}

fn row_focus(state: &State, hit: RowHit) -> Result<KeyboardFocus, Never> {
  let matched = match hit {
    RowHit::Row(row) => {
      let Ok(focus) = super::selectable_row(&state.rows, row);
      focus.is_some_and(|target| {
        (state.at, state.beside, state.pressing) == (Some(target), Beside::No, None)
      })
    }
    RowHit::Else(row) => (state.at, state.beside) == (Some(row), Beside::Yes),
    RowHit::ButtonPress { row, which } => state.pressing == Some((row, which)),
    RowHit::Nudge { .. } => false,
  };

  focus_of(matched.then_some(KeyboardFocus::Here))
}

pub(super) fn perform(
  state: &mut State,
  card: &Card,
  room: i32,
  Requested {
    action,
    target,
    data,
  }: Requested,
) -> Result<ActionOutcome, Never> {
  match action {
    Action::Click => click(state, card, target),
    Action::Focus => focus_target(state, target),
    Action::Increment | Action::Decrement | Action::SetValue => {
      adjust_target(state, action, target, data)
    }
    Action::ScrollDown | Action::ScrollUp => scroll_target(state, room, action, target),
    Action::Blur
    | Action::Collapse
    | Action::Expand
    | Action::CustomAction
    | Action::HideTooltip
    | Action::ShowTooltip
    | Action::ReplaceSelectedText
    | Action::ScrollLeft
    | Action::ScrollRight
    | Action::ScrollIntoView
    | Action::ScrollToPoint
    | Action::SetScrollOffset
    | Action::SetTextSelection
    | Action::SetSequentialFocusNavigationStartingPoint
    | Action::ShowContextMenu => Ok(ActionOutcome::Stay),
  }
}

fn click(state: &mut State, card: &Card, target: Option<Target>) -> Result<ActionOutcome, Never> {
  Ok(match target {
    Some(Target::Region(target_2)) => {
      let at = target_2.panel.at;
      let Ok(half_width) = console_core_number_conversion::fitted::<_, i32>(
        target_2.panel.size.width.within_limits_divide(2),
      );
      let Ok(half_height) = console_core_number_conversion::fitted::<_, i32>(
        target_2.panel.size.height.within_limits_divide(2),
      );
      let point = Point {
        x: at.x.within_limits_add(half_width),
        y: at.y.within_limits_add(half_height),
      };
      let Ok(outcome) = super::tapped(state, Some(target_2.lands), point, card);
      outcome
    }
    Some(Target::Choice {
      picker: HitRegion {
        lands: Lands::Picker { row, .. },
        ..
      },
      which,
    }) => {
      state.at = Some(row);
      state.beside = Beside::No;
      let Ok(outcome) = super::carried_out(
        &mut state.model,
        &state.rows,
        super::Outcome::Picked { row, which },
      );
      outcome
    }
    Some(Target::Choice { .. }) | None => ActionOutcome::Stay,
  })
}

fn focus_target(state: &mut State, target: Option<Target>) -> Result<ActionOutcome, Never> {
  Ok(match target {
    Some(Target::Region(HitRegion {
      lands: Lands::Row(row),
      ..
    })) => {
      let Ok(focus) = super::selectable_row(&state.rows, row);
      let at = match focus {
        Some(at) => at,
        None => return Ok(ActionOutcome::Stay),
      };
      let Ok(()) = state.reveal_focus();
      let Ok(()) = state.model.focus_search(super::SearchFocus::Rows);
      state.at = Some(at);
      state.beside = Beside::No;
      state.pressing = None;
      ActionOutcome::Stay
    }
    Some(Target::Region(HitRegion {
      lands: Lands::Search,
      ..
    })) => {
      let Ok(()) = state.model.focus_search(super::SearchFocus::Input);
      ActionOutcome::Stay
    }
    Some(Target::Region(_) | Target::Choice { .. }) | None => ActionOutcome::Stay,
  })
}

fn adjust_target(
  state: &mut State,
  action: Action,
  target: Option<Target>,
  data: Option<ActionData>,
) -> Result<ActionOutcome, Never> {
  Ok(match (action, target) {
    (
      Action::Increment | Action::Decrement,
      Some(Target::Region(HitRegion {
        lands: Lands::Slider { row, .. },
        ..
      })),
    ) => {
      let Ok(step) = perform_region(action);
      state.at = Some(row);
      state.beside = Beside::No;
      let Ok(outcome) = super::nudge_level(&state.rows, row, step, &mut state.model.adjustment);
      let Ok(outcome_2) = super::carried_out(&mut state.model, &state.rows, outcome);
      outcome_2
    }
    (
      Action::SetValue,
      Some(Target::Region(HitRegion {
        lands: Lands::Slider { row, .. },
        ..
      })),
    ) => {
      let Ok(()) = set_level(&state.rows, row, data, &mut state.model.adjustment);

      ActionOutcome::Stay
    }
    _ => ActionOutcome::Stay,
  })
}

fn scroll_target(
  state: &mut State,
  room: i32,
  action: Action,
  target: Option<Target>,
) -> Result<ActionOutcome, Never> {
  Ok(match (action, target) {
    (Action::ScrollUp | Action::ScrollDown, None) => {
      let page = room.max(crate::fitting::ROW);
      let Ok(offset) = perform_offset(action, page);
      let y = state.scroll.within_limits_add(offset);
      let Ok(_dirty) = super::scrolled_to(state, Viewport { room, y });
      ActionOutcome::Stay
    }
    _ => ActionOutcome::Stay,
  })
}

fn perform_region(action: Action) -> Result<i32, Never> {
  Ok(
    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(action),
      &::core::convert::identity(Action::Increment),
    ) {
      ::core::cmp::Ordering::Equal => 1,
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => -1,
    },
  )
}

fn perform_offset(action: Action, page: i32) -> Result<i32, Never> {
  Ok(
    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(action),
      &::core::convert::identity(Action::ScrollUp),
    ) {
      ::core::cmp::Ordering::Equal => page.within_limits_reverse_sign(),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => page,
    },
  )
}

fn set_level(
  rows: &[Row],
  row: u32,
  data: Option<ActionData>,
  held: &mut Option<super::HeldLevel>,
) -> Result<(), Never> {
  let Ok(value) = requested_level(data);
  let requested = match value {
    Some(requested) => requested,
    None => return Ok(()),
  };
  let Ok(selected) = nth(rows, row);

  let (slider, level) = match selected.map(|entry| (entry.control, entry.level.as_ref())) {
    Some((Some(Control::Slider(slider)), Some(level))) => (slider, level),
    Some((Some(Control::Slider(_)), None) | (Some(Control::Switch(_)) | None, _)) | None => {
      return Ok(());
    }
  };

  let Ok(most) = slider.most();
  let Ok(range) = Range::through(most);
  let Ok(base) = super::resumed(held, row, slider);
  let Ok((adjustment, asked)) = base.place(range, requested.min(most.get()));
  let Ok(()) = super::carry_out(level, asked);
  let Ok(()) = super::remember(held, row, adjustment, asked);
  Ok(())
}

fn requested_level(data: Option<ActionData>) -> Result<Option<u32>, Never> {
  let value = match data {
    Some(ActionData::NumericValue(value)) => value,
    Some(
      ActionData::CustomAction(_)
      | ActionData::Value(_)
      | ActionData::ScrollUnit(_)
      | ActionData::ScrollHint(_)
      | ActionData::ScrollToPoint(_)
      | ActionData::SetScrollOffset(_)
      | ActionData::SetTextSelection(_),
    )
    | None => return Ok(None),
  };

  match (value).classify() {
    ::core::num::FpCategory::Normal
    | ::core::num::FpCategory::Subnormal
    | ::core::num::FpCategory::Zero => {
      let Ok(requested) = console_core_number_conversion::whole_u32(value);
      Ok(Some(requested))
    }
    ::core::num::FpCategory::Nan | ::core::num::FpCategory::Infinite => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_full_lifecycle_batch_refreshes_the_whole_tree() {
    let Ok(capacity) = console_core_number_conversion::index(REQUEST_LIMIT);
    let (notify, lifecycle) = mpsc::sync_channel(capacity);

    for _ in 0..REQUEST_LIMIT {
      assert!(matches!(
        notify.try_send(LifecycleEvent::Deactivate),
        Ok(())
      ));
    }

    assert!(matches!(
      notify.try_send(LifecycleEvent::Activate),
      Err(TrySendError::Full(_))
    ));
    assert!(matches!(
      Publication::Published.advance(&lifecycle),
      Ok(Publication::Initial)
    ));
  }
}
