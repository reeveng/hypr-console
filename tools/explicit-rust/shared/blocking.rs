//! Operations shared by the handler and critical section checks.

#[path = "blocking_service.rs"]
mod blocking_service;

use rustc_hir::def::{DefKind, Res};
use rustc_hir::def_id::DefId;
use rustc_hir::intravisit::{self, Visitor};
use rustc_hir::{Body, Expr, ExprKind, HirId};
use rustc_middle::ty::{TyCtxt, TypeckResults};
use rustc_span::Span;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
  Lock,
  Wait,
  Condition,
  Finalizer,
}

pub fn operation(path: &str) -> Option<Operation> {
  let (module, method) = path.rsplit_once("::")?;
  let module = module.split_once("::<").map_or(module, |(name, _)| name);
  match (module, method) {
    (
      "console_core_state_machine::portable" | "console_core_state_machine_contract::portable",
      "run_on_drop",
    ) => Some(Operation::Finalizer),
    ("std::sync::Mutex" | "console_core_synchronization::nonpoison::Mutex", "lock")
    | (
      "std::sync::RwLock" | "console_core_synchronization::nonpoison::RwLock",
      "read" | "write",
    ) => Some(Operation::Lock),
    ("std::sync::Condvar", "wait" | "wait_while" | "wait_timeout" | "wait_timeout_while") => {
      Some(Operation::Condition)
    }
    ("std::thread", "sleep" | "sleep_until" | "park" | "park_timeout" | "scope")
    | ("std::thread::JoinHandle" | "std::thread::ScopedJoinHandle", "join")
    | ("std::sync::mpsc::Receiver", "recv" | "recv_timeout" | "recv_deadline")
    | ("std::sync::mpsc::SyncSender", "send")
    | ("std::sync::Barrier", "wait")
    | ("console_core_concurrency_actors::Actor", "send" | "get")
    | ("console_core_concurrency_actors::Scope", "close")
    | (
      "console_core_concurrency_actors::Completions" | "console_core_concurrency_actors::events::Completions",
      "recv_timeout",
    )
    | (
      "console_core_concurrency::Worker"
      | "console_core_concurrency::Workers"
      | "console_operating_system_workers::Worker"
      | "console_operating_system_workers::Workers",
      "join",
    )
    | (
      "console_operating_system_atomic_writes::LocalFiles" | "console_operating_system_unix_atomic_writes::LocalFiles",
      "run",
    ) => Some(Operation::Wait),
    _ => blocking_service::blocking_service(module, method).map(|_| Operation::Wait),
  }
}

#[derive(Clone, Copy)]
pub struct Call {
  pub function: DefId,
  pub node: HirId,
  pub span: Span,
}

struct Calls<'tcx> {
  tcx: TyCtxt<'tcx>,
  types: &'tcx TypeckResults<'tcx>,
  found: Vec<Call>,
}

impl<'tcx> Visitor<'tcx> for Calls<'tcx> {
  fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(self.tcx.sess.source_map()) {
      intravisit::walk_expr(self, expr);
      return;
    }

    let function = match expr.kind {
      ExprKind::MethodCall(..) => self.types.type_dependent_def_id(expr.hir_id),
      ExprKind::Call(callee, _) => match callee.kind {
        ExprKind::Path(ref path) => match self.types.qpath_res(path, callee.hir_id) {
          Res::Def(DefKind::Fn | DefKind::AssocFn, function) => Some(function),
          _ => None,
        },
        _ => None,
      },
      _ => None,
    };

    if let Some(function) = function {
      self.found.push(Call {
        function,
        node: expr.hir_id,
        span: expr.span,
      });
    }

    intravisit::walk_expr(self, expr);
  }
}

pub fn calls<'tcx>(tcx: TyCtxt<'tcx>, body: &'tcx Body<'tcx>) -> Vec<Call> {
  let mut calls = Calls {
    tcx,
    types: tcx.typeck_body(body.id()),
    found: Vec::new(),
  };
  calls.visit_expr(body.value);
  calls.found
}
