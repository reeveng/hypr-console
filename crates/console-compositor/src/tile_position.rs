use console_core_arithmetic::{SignedValue, WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use std::fmt;
use std::path::Path;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use serde::Deserialize;

use crate::{
  DispatchResult, Operation, Query, Request, RequestedDirection, Script, TileColumn, TileEdge,
  WindowAction, batch, lua, socket,
};

#[derive(Clone, Copy)]
pub(crate) struct Placement {
  pub(crate) column: TileColumn,
  pub(crate) edge: TileEdge,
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
    let Ok(focused) = self.moving_tile();
    let moving = match focused {
      Some(tile) => tile,
      None => return Ok(None),
    };
    let Ok(neighbor) = self.chosen_anchor(moving, placement);
    let Ok(planned) = match placement.edge {
      TileEdge::Beside => self.shift(moving, placement.column, neighbor),
      TileEdge::Above => Insertion::stack(neighbor, RequestedDirection::Up),
      TileEdge::Below => Insertion::stack(neighbor, RequestedDirection::Down),
    };

    Ok(planned.map(|motion| Move {
      moving: moving.address.clone(),
      workspace: moving.workspace.id,
      motion,
    }))
  }

  fn moving_tile(&self) -> Result<Option<&Tile>, Never> {
    let address = match &self.focus {
      Focus::Window { address } => address,
      Focus::Empty(Unfocused {}) => return Ok(None),
    };
    let focused = self.clients.iter().find(|tile| {
      (&tile.address, tile.mapped, tile.hidden, tile.floating) == (address, true, false, false)
    });
    let Ok(eligible) = self.eligible_tile(focused);

    Ok(eligible)
  }

  fn eligible_tile<'a>(&'a self, focused: Option<&'a Tile>) -> Result<Option<&'a Tile>, Never> {
    Ok(focused.reject(|tile| {
      match (tile.fullscreen, tile.grouped.len()) {
        (0, 0) => !self
          .workspaces
          .iter()
          .any(|space| (space.id, space.layout.as_str()) == (tile.workspace.id, "dwindle")),
        _ => true,
      }
    }))
  }

  fn others(&self, moving: &Tile) -> Result<impl Iterator<Item = &Tile>, Never> {
    Ok(self.clients.iter().reject(|tile| {
      (
        tile.address != moving.address,
        tile.workspace.id,
        tile.mapped,
        tile.hidden,
        tile.floating,
        tile.fullscreen,
      ) != (true, moving.workspace.id, true, false, false, 0)
    }))
  }

  fn chosen_anchor(&self, moving: &Tile, placement: Placement) -> Result<Option<&Tile>, Never> {
    let Ok(others) = self.others(moving);
    let anchor = others
      .flat_map(|tile| {
        let Ok(distance) = moving.distance(tile, placement.column);
        let Ok(end) = tile.edge(placement.edge);
        distance.map(|gap| ((gap, end), tile))
      })
      .min_by_key(|(rank, _)| *rank);

    Ok(anchor.map(|(_, tile)| tile))
  }

  #[doc = "Leave the stack before crossing into a neighboring column."]
  fn shift(
    &self,
    moving: &Tile,
    column: TileColumn,
    neighbor: Option<&Tile>,
  ) -> Result<Option<Motion>, Never> {
    let side = match column {
      TileColumn::Left => RequestedDirection::Left,
      TileColumn::Right => RequestedDirection::Right,
    };
    let Ok(split) = self.split_stack(moving, side);

    Ok(match split {
      Some(motion) => Some(motion),
      None => neighbor.map(|_| Motion::Swap(side)),
    })
  }

  fn split_stack(
    &self,
    moving: &Tile,
    side: RequestedDirection,
  ) -> Result<Option<Motion>, Never> {
    let Ok(others) = self.others(moving);
    let Ok(origin) = moving.span();
    let mut stack: Vec<_> = others
      .reject(|tile| {
        let Ok(span) = tile.span();
        span != origin
      })
      .collect();

    stack.sort_unstable_by_key(|tile| {
      let [_, y] = tile.at;
      y
    });
    Ok(stack.split_first().map(|(top, rest)| {
      Motion::Insert(Insertion {
        anchor: top.address.clone(),
        side,
        below: rest.iter().map(|tile| tile.address.clone()).collect(),
      })
    }))
  }
}

impl Tile {
  fn span(&self) -> Result<(i32, i32), Never> {
    let [x, _] = self.at;
    let [width, _] = self.size;
    Ok((x, width))
  }

  #[doc = "Measure the gap between facing edges, regardless of either column’s width."]
  fn distance(&self, other: &Self, column: TileColumn) -> Result<Option<i64>, Never> {
    let (left, right) = match column {
      TileColumn::Left => (other, self),
      TileColumn::Right => (self, other),
    };
    let Ok((start, width)) = left.span();
    let [end, _] = right.at;
    let boundary = i64::from(start).within_limits_add(i64::from(width));
    let gap = i64::from(end).within_limits_subtract(boundary);

    Ok((gap >= 0).then_some(gap))
  }

  fn edge(&self, edge: TileEdge) -> Result<i64, Never> {
    let [_, y] = self.at;
    let [_, height] = self.size;

    Ok(match edge {
      TileEdge::Beside => 0,
      TileEdge::Above => i64::from(y),
      TileEdge::Below => i64::from(y)
        .within_limits_add(i64::from(height))
        .within_limits_reverse_sign(),
    })
  }
}

pub(crate) struct Move {
  pub(crate) moving: String,
  workspace: i64,
  pub(crate) motion: Motion,
}

pub(crate) enum Motion {
  Swap(RequestedDirection),
  Insert(Insertion),
}

pub(crate) struct Insertion {
  anchor: String,
  side: RequestedDirection,
  below: Vec<String>,
}

impl Insertion {
  fn stack(neighbor: Option<&Tile>, side: RequestedDirection) -> Result<Option<Motion>, Never> {
    Ok(neighbor.map(|tile| {
      Motion::Insert(Self {
        anchor: tile.address.clone(),
        side,
        below: Vec::new(),
      })
    }))
  }

  #[doc = "Dwindle splits a leaf, so reattach the remaining stack beneath its original top."]
  pub(crate) fn operations<'a>(&'a self, moving: &'a str) -> Result<Vec<Operation<'a>>, Never> {
    let mut operations = vec![Operation::PlaceBeside {
      address: moving,
      anchor: &self.anchor,
      side: self.side,
    }];

    for address in self.below.iter().rev() {
      operations.push(Operation::PlaceBeside {
        address,
        anchor: &self.anchor,
        side: RequestedDirection::Down,
      });
    }

    match self.below.as_slice() {
      [] => {}
      [_, ..] => operations.push(Operation::Window {
        address: moving,
        action: WindowAction::Focus,
      }),
    }

    Ok(operations)
  }
}

impl Move {
  fn script(&self) -> Result<String, Never> {
    let Ok(moving) = lua::quote(&self.moving);
    let workspace = self.workspace;
    let action = match &self.motion {
      Motion::Swap(direction) => {
        let Ok(name) = direction.name();
        format!("hl.dispatch(hl.dsp.window.swap({{ direction = '{name}' }}))")
      }
      Motion::Insert(insertion) => {
        let Ok(operations) = insertion.operations(&self.moving);
        let Ok(script) = Script::operations(&operations);
        let Ok(anchor) = lua::window(&insertion.anchor);
        format!(
          r#"local target = hl.get_window({anchor})
if not target or not target.workspace or target.workspace.id ~= {workspace} then return end
{script}"#
        )
      }
    };

    Ok(format!(
      r#"local moving = hl.get_active_window()
if not moving or moving.address ~= {moving} or not moving.workspace or moving.workspace.id ~= {workspace}
  or not moving.layout or moving.layout.name ~= "dwindle" or moving.fullscreen ~= 0 or moving.group
  or not moving.mapped or moving.hidden or moving.floating then return end
{action}"#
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

#[doc = "Owner = tile placement command"]
#[doc = "Lifetime = 1 snapshot through move reply"]
#[doc = "Cost = 1 snapshot read or move per turn"]
#[doc = "Failure = Retain the read or move error"]
#[doc = "Recovery = Read a fresh snapshot for another command"]
#[doc = "Late events = Accept moves only while moving"]
#[doc = "Authorize Initialize by command caller -> Read"]
#[doc = "Authorize Moved by compositor -> none"]
#[doc = "Authorize Read by workspace provider -> Move"]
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

pub(crate) fn plan(
  clients: &[crate::Window],
  moving: &crate::Window,
  placement: Placement,
) -> Result<Option<Move>, Never> {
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
  snapshot.plan(placement)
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
    TileEdge::Beside => "beside",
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
  fn stacking_uses_the_nearest_column_before_choosing_its_end() -> Result<(), serde_json::Error> {
    let snapshot = decoded(br#"
      {"address":"center"}
      [{"id":2,"tiledLayout":"dwindle"}]
      [
        {"address":"far-left","workspace":{"id":2},"at":[-200,0],"size":[120,90],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"lower-left","workspace":{"id":2},"at":[-70,50],"size":[60,40],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"center","workspace":{"id":2},"at":[0,0],"size":[30,90],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"far-right","workspace":{"id":2},"at":[90,0],"size":[100,90],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"upper-right","workspace":{"id":2},"at":[40,0],"size":[40,40],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"upper-left","workspace":{"id":2},"at":[-70,0],"size":[60,40],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"lower-right","workspace":{"id":2},"at":[40,50],"size":[40,40],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]}
      ]"#)?;

    for (column, edge, expected) in [
      (TileColumn::Left, TileEdge::Above, "upper-left"),
      (TileColumn::Left, TileEdge::Below, "lower-left"),
      (TileColumn::Right, TileEdge::Above, "upper-right"),
      (TileColumn::Right, TileEdge::Below, "lower-right"),
    ] {
      let Ok(plan) = snapshot.plan(Placement { column, edge });
      assert!(matches!(plan, Some(Move {
        motion: Motion::Insert(Insertion { anchor, .. }), ..
      }) if anchor == expected));
    }

    Ok(())
  }

  #[test]
  fn a_stacked_tile_splits_beside_its_own_column_in_either_direction()
  -> Result<(), serde_json::Error> {
    let snapshot = decoded(br#"
      {"address":"moving"}
      [{"id":2,"tiledLayout":"dwindle"}]
      [
        {"address":"left","workspace":{"id":2},"at":[0,0],"size":[20,40],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"top","workspace":{"id":2},"at":[20,0],"size":[20,20],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"moving","workspace":{"id":2},"at":[20,20],"size":[20,20],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
        {"address":"right","workspace":{"id":2},"at":[40,0],"size":[20,40],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]}
      ]"#)?;

    for (column, expected) in [
      (TileColumn::Left, RequestedDirection::Left),
      (TileColumn::Right, RequestedDirection::Right),
    ] {
      let Ok(plan) = snapshot.plan(Placement {
        column,
        edge: TileEdge::Beside,
      });
      assert!(matches!(plan, Some(Move {
        workspace: 2,
        motion: Motion::Insert(Insertion { anchor, side, .. }), ..
      }) if (anchor.as_str(), side) == ("top", expected)));
    }

    Ok(())
  }

  #[test]
  fn an_outer_tile_stops_at_the_workspace_edge() -> Result<(), serde_json::Error> {
    let snapshot = decoded(br#"
      {"address":"0x1"}
      [{"id":2,"tiledLayout":"dwindle"}]
      [
        {"address":"other","workspace":{"id":1},"at":[-20,0],"size":[20,20],"mapped":true,"hidden":false,"floating":false,"fullscreen":0,"grouped":[]},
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

    let Ok(shift) = snapshot.plan(Placement {
      column: TileColumn::Left,
      edge: TileEdge::Beside,
    });
    assert!(shift.is_none());
    assert!(left.is_none());
    assert!(matches!(right, Some(Move {
      motion: Motion::Insert(Insertion { anchor, .. }), ..
    }) if anchor == "0x3"));

    Ok(())
  }
}
