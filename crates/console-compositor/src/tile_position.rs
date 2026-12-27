use console_core_iteration::reject::*;
use console_core_arithmetic::{SignedValue, WithinLimitsAdd};
use std::fmt;
use std::path::Path;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use serde::Deserialize;

use crate::{DispatchResult, Query, Request, TileColumn, TileEdge, batch, lua, socket};

#[derive(Clone, Copy)]
struct Placement {
  column: TileColumn,
  edge: TileEdge,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Focus {
  Window { address: String },
  Empty(Unfocused),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unfocused {}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  explicit064_no_unvalidated_input,
  reason = "Hyprland includes workspace names alongside the observed ID"
)]
struct WorkspaceId {
  id: i64,
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  explicit064_no_unvalidated_input,
  reason = "Hyprland replies include fields beyond the required ID and layout, and the compositor read caps the entire reply"
)]
struct Workspace {
  id: i64,
  #[serde(rename = "tiledLayout")]
  layout: String,
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  explicit064_no_unvalidated_input,
  reason = "Hyprland publishes additional window fields, and the compositor read caps the aggregate addresses and group list"
)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "mapped, hidden, and floating independently report the observed Hyprland window state"
  )
)]
struct Tile {
  address: String,
  workspace: WorkspaceId,
  at: [i32; 2],
  size: [i32; 2],
  mapped: bool,
  hidden: bool,
  floating: bool,
  fullscreen: u8,
  grouped: Vec<String>,
}

struct Snapshot {
  focus: Focus,
  workspaces: Vec<Workspace>,
  clients: Vec<Tile>,
}

impl Snapshot {
  fn plan(&self, placement: Placement) -> Result<Option<Move>, Never> {
    let Ok(moving) = self.moving_tile();
    let moving_2 = match moving {
      Some(tile) => tile,
      None => return Ok(None),
    };
    let Ok(anchor) = self.chosen_anchor(moving_2, placement);

    Ok(anchor.map(|tile| Move {
      moving: moving_2.address.clone(),
      anchor: tile.address.clone(),
      workspace: moving_2.workspace.id,
      edge: placement.edge,
    }))
  }

  fn moving_tile(&self) -> Result<Option<&Tile>, Never> {
    let address = match &self.focus {
      Focus::Window { address } => address,
      Focus::Empty(Unfocused {}) => return Ok(None),
    };
    let focused = self.clients.iter().find(|tile| &tile.address == address);
    let Ok(eligible) = self.eligible_tile(focused);

    Ok(eligible)
  }

  fn eligible_tile<'a>(&'a self, focused: Option<&'a Tile>) -> Result<Option<&'a Tile>, Never> {
    Ok(focused.reject(|tile| {
      tile.fullscreen != 0
        || !tile.grouped.is_empty()
        || !self
          .workspaces
          .iter()
          .any(|space| space.id == tile.workspace.id && space.layout == "dwindle")
    }))
  }

  fn chosen_anchor(&self, moving: &Tile, placement: Placement) -> Result<Option<&Tile>, Never> {
    let candidates = self.clients.iter().reject(|tile| {
      tile.workspace.id != moving.workspace.id
        || !tile.mapped
        || tile.hidden
        || tile.floating
        || tile.fullscreen != 0
    });
    let outer = candidates
      .clone()
      .map(|tile| {
        let Ok(column) = tile.column(placement.column);

        column
      })
      .min();
    let Ok(anchor) = outer_anchor(candidates, moving, placement, outer);

    Ok(anchor)
  }
}

fn outer_anchor<'a>(
  candidates: impl Iterator<Item = &'a Tile>,
  moving: &Tile,
  placement: Placement,
  outer: Option<i64>,
) -> Result<Option<&'a Tile>, Never> {
  Ok(
    candidates
      .reject(|tile| {
        let Ok(column) = tile.column(placement.column);

        tile.address == moving.address || Some(column) != outer
      })
      .min_by_key(|tile| {
        let Ok(edge) = tile.edge(placement.edge);

        edge
      }),
  )
}

impl Tile {
  fn column(&self, column: TileColumn) -> Result<i64, Never> {
    let [x, _] = self.at;
    let [width, _] = self.size;

    Ok(match column {
      TileColumn::Left => i64::from(x),
      TileColumn::Right => i64::from(x)
        .within_limits_add(i64::from(width))
        .within_limits_reverse_sign(),
    })
  }

  fn edge(&self, edge: TileEdge) -> Result<i64, Never> {
    let [_, y] = self.at;
    let [_, height] = self.size;

    Ok(match edge {
      TileEdge::Above => i64::from(y),
      TileEdge::Below => i64::from(y)
        .within_limits_add(i64::from(height))
        .within_limits_reverse_sign(),
    })
  }
}

struct Move {
  moving: String,
  anchor: String,
  workspace: i64,
  edge: TileEdge,
}

impl Move {
  fn script(&self) -> Result<String, Never> {
    let Ok(moving) = lua::quote(&self.moving);
    let Ok(anchor) = lua::window(&self.anchor);
    let workspace = self.workspace;
    let split = match self.edge {
      TileEdge::Above => "u",
      TileEdge::Below => "d",
    };

    Ok(format!(
      r#"local moving = hl.get_active_window()
local target = hl.get_window({anchor})
if not moving or moving.address ~= {moving} or not moving.workspace or moving.workspace.id ~= {workspace}
  or not moving.layout or moving.layout.name ~= "dwindle" or moving.fullscreen ~= 0 or moving.group
  or not target or not target.workspace or target.workspace.id ~= {workspace} or not target.mapped or target.hidden
  or target.floating or target.fullscreen ~= 0 then return end
hl.dispatch(hl.dsp.focus({{ window = target }}))
local focused = hl.get_active_window()
if not focused or focused.address ~= target.address then return end
hl.dispatch(hl.dsp.window.float({{ window = moving, action = "set" }}))
if moving.floating then
  hl.dispatch(hl.dsp.layout("preselect {split}"))
  hl.dispatch(hl.dsp.window.float({{ window = moving, action = "unset" }}))
  hl.dispatch(hl.dsp.layout("preselect reset"))
end
hl.dispatch(hl.dsp.focus({{ window = moving }}))"#
    ))
  }
}

struct Position;

enum State {
  Reading(Placement),
  Moving,
  Finished(DispatchResult),
}

enum Effect {
  Read,
  Move(Move),
}

enum Reply {
  Read(Result<Snapshot, ObservationFault>),
  Moved(DispatchResult),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Compositor])
  }
}

impl SingleEffectMachine for Position {
  type Input = Placement;
  type State = State;
  type Request = Reply;
  type Effect = Effect;

  fn initialize(
    input: &Placement,
    _: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Reading(*input),
      effect: Some(Effect::Read),
    })
  }

  fn handle(state: State, reply: Reply) -> Result<SingleTransition<State, Effect>, Never> {
    let (next, effect) = match (state, reply) {
      (State::Reading(placement), Reply::Read(Ok(snapshot))) => {
        let Ok(planned) = planned_move(snapshot, placement);

        planned
      }
      (State::Reading(_), Reply::Read(Err(fault))) => (
        State::Finished(DispatchResult::Failure(fault.to_string())),
        None,
      ),
      (State::Moving, Reply::Moved(result)) => (State::Finished(result), None),
      (
        unchanged @ (State::Reading(_) | State::Moving | State::Finished(_)),
        Reply::Read(_) | Reply::Moved(_),
      ) => (unchanged, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

fn planned_move(
  snapshot: Snapshot,
  placement: Placement,
) -> Result<(State, Option<Effect>), Never> {
  let Ok(plan) = snapshot.plan(placement);

  Ok(match plan {
    Some(target) => (State::Moving, Some(Effect::Move(target))),
    None => (State::Finished(DispatchResult::Success), None),
  })
}

enum ObservationFault {
  Request(batch::Error),
  Json(serde_json::Error),
}

impl fmt::Display for ObservationFault {
  fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Request(fault) => fault.fmt(output),
      Self::Json(fault) => fault.fmt(output),
    }
  }
}

fn snapshot(
  at: &Path,
  connection: &mut impl socket::Connection,
) -> Result<Snapshot, ObservationFault> {
  let bytes = batch::read_at(
    at,
    &[Query::ActiveWindow, Query::Workspaces, Query::Clients],
    connection,
  )
  .map_err(ObservationFault::Request)?;
  decoded(&bytes).map_err(ObservationFault::Json)
}

fn decoded(bytes: &[u8]) -> Result<Snapshot, serde_json::Error> {
  let Ok(text) = crate::answer::text(bytes);
  let mut replies = serde_json::Deserializer::from_str(&text);
  let focus = Focus::deserialize(&mut replies)?;
  let workspaces = Vec::deserialize(&mut replies)?;
  let clients = Vec::deserialize(&mut replies)?;
  replies.end()?;

  Ok(Snapshot {
    focus,
    workspaces,
    clients,
  })
}

fn perform(
  at: &Path,
  effect: Effect,
  connection: &mut impl socket::Connection,
) -> Result<Reply, Never> {
  Ok(match effect {
    Effect::Read => Reply::Read(snapshot(at, connection)),
    Effect::Move(moving) => {
      let Ok(script) = moving.script();
      let Ok(line) = Request::Script.line(&script);
      let Ok(result) = crate::Effect::run(crate::dispatch_at(at, &line), connection);

      Reply::Moved(result)
    }
  })
}

pub(crate) fn anchor(
  clients: &[crate::Window],
  moving: &crate::Window,
  column: TileColumn,
  edge: TileEdge,
) -> Result<Option<String>, Never> {
  use console_core_number_conversion::fitted;
  let clients_2 = clients
    .iter()
    .reject(|client| client.workspace != moving.workspace)
    .map(|client| {
      let Ok(x) = fitted(client.at.0);
      let Ok(y) = fitted(client.at.1);
      let Ok(width) = fitted(client.size.0);
      let Ok(height) = fitted(client.size.1);
      Tile {
        address: client.address.clone(),
        workspace: WorkspaceId {
          id: client.workspace,
        },
        at: [x, y],
        size: [width, height],
        mapped: true,
        hidden: false,
        floating: client.floating == crate::Floating::Yes,
        fullscreen: u8::from(client.filling != crate::Filling::None),
        grouped: Vec::new(),
      }
    })
    .collect();
  let snapshot = Snapshot {
    focus: Focus::Window {
      address: moving.address.clone(),
    },
    workspaces: vec![Workspace {
      id: moving.workspace,
      layout: "dwindle".to_owned(),
    }],
    clients: clients_2,
  };
  let Ok(plan) = snapshot.plan(Placement { column, edge });
  Ok(plan.map(|place| place.anchor))
}

pub(crate) fn place(
  column: TileColumn,
  edge: TileEdge,
  connection: &mut impl socket::Connection,
) -> Result<DispatchResult, Never> {
  let at = match crate::Effect::run(socket::socket(socket::Socket::Requests), connection) {
    Ok(at) => at,
    Err(fault) => return Ok(DispatchResult::Failure(fault.to_string())),
  };
  let Ok(turn) = Position::initialize(&Placement { column, edge }, None);

  let completed = Position::run_effects(turn, 2, connection, |socket, effect| {
    let Ok(reply) = perform(&at, effect, socket);

    reply
  });

  Ok(match completed {
    Ok(State::Finished(result)) => result,
    Ok(State::Reading(_) | State::Moving) | Err(SingleTransition { .. }) => {
      DispatchResult::Failure("tile placement did not finish".to_owned())
    }
  })
}

pub(crate) fn dispatcher(column: TileColumn, edge: TileEdge) -> Result<String, Never> {
  let column_word = match column {
    TileColumn::Left => "left",
    TileColumn::Right => "right",
  };
  let edge_word = match edge {
    TileEdge::Above => "above",
    TileEdge::Below => "below",
  };

  lua::exec(
    &format!("console-compositor tile-place {column_word} {edge_word}"),
    lua::Exec::Dispatcher,
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_outer_tile_anchors_only_its_own_column() -> Result<(), serde_json::Error> {
    let snapshot = decoded(br#"
      {"address":"0x1"}
      [{"id":2,"tiledLayout":"dwindle"}]
      [
        {"address":"0x1","workspace":{"id":2},"at":[0,0],"size":[20,20],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"0x2","workspace":{"id":2},"at":[20,0],"size":[40,20],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"0x3","workspace":{"id":2},"at":[20,20],"size":[40,20],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"0x4","workspace":{"id":2},"at":[20,40],"size":[40,20],"mapped":true,"hidden":true,"floating":false,"fullscreen":0,"grouped":[]}
      ]"#)?;
    let Ok(left) = snapshot.plan(Placement {
      column: TileColumn::Left,
      edge: TileEdge::Below,
    });
    let Ok(right) = snapshot.plan(Placement {
      column: TileColumn::Right,
      edge: TileEdge::Below,
    });

    assert!(left.is_none());
    assert_eq!(
      right.as_ref().map(|moving| moving.anchor.as_str()),
      Some("0x3")
    );

    Ok(())
  }
}
