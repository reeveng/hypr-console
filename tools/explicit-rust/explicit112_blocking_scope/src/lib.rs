//! Check blocking operations in destructors and while holding standard guards.
#![feature(rustc_private)]

use console_core_iteration::reject::*;

extern crate rustc_ast;
extern crate rustc_hir;
extern crate rustc_index;
extern crate rustc_middle;
extern crate rustc_mir_dataflow;
extern crate rustc_span;

#[path = "../../shared/blocking.rs"]
mod blocking;
mod initialized;

use blocking::{Operation, calls, operation};
use clippy_utils::diagnostics::span_lint_hir_and_then;
use clippy_utils::fn_has_unsatisfiable_preds;
use rustc_hir::def::Res;
use rustc_hir::def_id::{DefId, LocalDefId};
use rustc_hir::intravisit::FnKind;
use rustc_hir::{Body, ExprKind, FnDecl, HirId, QPath};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::mir::TerminatorKind;
use rustc_middle::ty::print::with_resolve_crate_name;
use rustc_middle::ty::{self, Ty, TyCtxt};
use rustc_mir_dataflow::Analysis;
use rustc_span::Span;
use std::collections::HashSet;

dylint_linting::declare_late_lint! {
    /// EXPLICIT112: keep waits out of implicit cleanup and order nested locks.
    pub EXPLICIT112_BLOCKING_SCOPE,
    Deny,
    "blocking scope or unordered acquisition"
}

// Only the direct invocation gets the exception. Its arguments are still
// visited separately, and the MIR check treats it as a wait under a guard.
fn justified(tcx: TyCtxt<'_>, node: HirId) -> bool {
  let ExprKind::Call(_, [_, owner, reason]) = tcx.hir_expect_expr(node).kind else {
    return false;
  };
  let ExprKind::Path(QPath::Resolved(_, path)) = owner.kind else {
    return false;
  };
  if !matches!(path.res, Res::Local(id) if tcx.hir_name(id).as_str() == "self") {
    return false;
  };
  let ExprKind::Lit(literal) = reason.kind else {
    return false;
  };
  matches!(literal.node, rustc_ast::LitKind::Str(value, _) if !value.as_str().trim().is_empty())
}

// A helper can take more than one lock. Check every acquisition site, even
// when several calls resolve to the same generic Mutex::lock definition.
fn reached(
  tcx: TyCtxt<'_>,
  function: DefId,
  span: Span,
  mut permitted: impl FnMut(Operation, Option<HirId>) -> bool,
) -> Option<(Operation, Span)> {
  let mut pending = vec![(function, span, None)];
  let mut visited = HashSet::new();
  while let Some((id, site, node)) = pending.pop() {
    // rustc omits the crate prefix for local definitions. The same
    // service operation must be recognized in its own crate and in clients.
    let path = with_resolve_crate_name!(tcx.def_path_str(id));
    if let Some(op) = operation(&path) {
      if !permitted(op, node) {
        return Some((op, site));
      }
    } else if let Some(local) = id.as_local()
      && visited.insert(local)
      && let Some(body) = tcx.hir_maybe_body_owned_by(local)
    {
      pending.extend(
        calls(tcx, body)
          .into_iter()
          .rev()
          .map(|call| (call.function, call.span, Some(call.node))),
      );
    }
  }
  None
}

fn guard(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
  ty.ty_adt_def().is_some_and(|adt| {
    tcx.crate_name(adt.did().krate).as_str() == "std"
      && matches!(
        tcx.item_name(adt.did()).as_str(),
        "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard"
      )
  })
}

// An owned box does not add another synchronization boundary.
fn rank(tcx: TyCtxt<'_>, ty: Ty<'_>) -> Option<u32> {
  let ty::Adt(_, args) = ty.peel_refs().kind() else {
    return None;
  };
  let payload = args.types().next()?;
  let inner = payload.boxed_ty().unwrap_or(payload);
  declared_rank(tcx, inner.ty_adt_def()?.did())
}

fn acquisition_rank(tcx: TyCtxt<'_>, node: HirId) -> Option<u32> {
  let types = tcx.typeck(node.owner.def_id);
  let receiver = match tcx.hir_expect_expr(node).kind {
    ExprKind::MethodCall(_, receiver, ..) => receiver,
    ExprKind::Call(_, [receiver, ..]) => receiver,
    _ => return None,
  };
  // A named payload always wins. A field can also describe a leaf lock
  // protecting a plain Vec, Option or unit. Never infer a held rank from
  // such a field after its guard has been moved or aliased.
  if let Some(value) = rank(tcx, types.expr_ty_adjusted(receiver)) {
    return Some(value);
  }
  let ExprKind::Field(base, _) = receiver.kind else {
    return None;
  };
  let owner = types.expr_ty_adjusted(base).peel_refs().ty_adt_def()?;
  if !owner.is_struct() {
    return None;
  }
  let field = types.opt_field_index(receiver.hir_id)?;
  declared_rank(tcx, owner.non_enum_variant().fields.get(field)?.did)
}

#[allow(deprecated, reason = "read the complete list of doc strings")]
fn declared_rank(tcx: TyCtxt<'_>, id: DefId) -> Option<u32> {
  tcx.get_all_attrs(id).iter().find_map(|attr| {
    attr
      .doc_str()?
      .as_str()
      .trim()
      .strip_prefix("Lock rank ")?
      .strip_suffix('.')?
      .parse()
      .ok()
  })
}

impl<'tcx> LateLintPass<'tcx> for Explicit112BlockingScope {
  fn check_fn(
    &mut self,
    cx: &LateContext<'tcx>,
    _: FnKind<'tcx>,
    _: &'tcx FnDecl<'tcx>,
    body: &'tcx Body<'tcx>,
    _: Span,
    item: LocalDefId,
  ) {
    let tcx = cx.tcx;
    let id = item.to_def_id();
    if let Some(implementation) = tcx.trait_impl_of_assoc(id)
      && Some(tcx.impl_trait_ref(implementation).skip_binder().def_id)
        == tcx.lang_items().drop_trait()
    {
      for call in calls(tcx, body) {
        if let Some((op, site)) = reached(tcx, call.function, call.span, |op, via| {
          op == Operation::Finalizer && via.is_none() && justified(tcx, call.node)
        }) {
          span_lint_hir_and_then(
            cx,
            EXPLICIT112_BLOCKING_SCOPE,
            call.node,
            call.span,
            "destructor can block or perform I/O",
            |diag| {
              if site != call.span {
                diag.span_note(site, "blocking operation reached here");
              }
              if op == Operation::Finalizer {
                diag.help("call run_on_drop directly with self and a nonempty literal explaining the lifetime guarantee");
              } else {
                diag.help("finish work explicitly before the owner leaves scope");
              }
            },
          );
        }
      }
    }

    // Tests intentionally serialize access to process-global fixtures across I/O.
    if clippy_utils::is_in_test(tcx, body.value.hir_id)
      || !tcx
        .typeck_body(body.id())
        .node_types()
        .items()
        .any(|(_, ty)| guard(tcx, *ty))
      || fn_has_unsatisfiable_preds(cx, id)
    {
      return;
    }
    let mir = tcx.optimized_mir(id);
    let guards: Vec<_> = mir
      .local_decls
      .iter_enumerated()
      .reject(|(_, decl)| !guard(tcx, decl.ty))
      .collect();
    let mut liveness = initialized::Locals
      .iterate_to_fixpoint(tcx, mir, None)
      .into_results_cursor(mir);

    let mut origins = None;
    for (bb, block) in mir.basic_blocks.iter_enumerated() {
      if block.is_cleanup {
        continue;
      }
      let term = block.terminator();
      let TerminatorKind::Call { func, args, .. } = &term.kind else {
        continue;
      };
      let Some((callee, _)) = func.const_fn_def() else {
        continue;
      };
      liveness.seek_before_primary_effect(mir.terminator_loc(bb));
      let live = liveness.get();
      let mut held = guards
        .iter()
        .reject(|(local, _)| !live.contains(*local))
        .peekable();
      if held.peek().is_none() {
        continue;
      }
      let span = term.source_info.span;
      for &(local, decl) in held {
        let permitted = |op, node| match op {
          Operation::Condition => args.iter().any(|arg| match &arg.node {
            rustc_middle::mir::Operand::Move(place) => place.as_local() == Some(local),
            _ => false,
          }),
          Operation::Wait | Operation::Finalizer => false,
          Operation::Lock => {
            let Some(previous) = rank(tcx, decl.ty) else {
              return false;
            };
            let next = match node {
              Some(origin) => acquisition_rank(tcx, origin),
              None => args
                .first()
                .and_then(|arg| rank(tcx, arg.node.ty(mir, tcx)))
                .or_else(|| {
                  let origin = origins
                    .get_or_insert_with(|| calls(tcx, body))
                    .iter()
                    .find(|call| call.function == callee && call.span == span)?;
                  acquisition_rank(tcx, origin.node)
                }),
            };
            next.is_some_and(|rank| previous < rank)
          }
        };
        let Some((op, site)) = reached(tcx, callee, span, permitted) else {
          continue;
        };
        let message = if op == Operation::Lock {
          "nested lock requires strictly increasing lock ranks"
        } else {
          "blocking operation while holding a lock"
        };
        let node = match &mir.source_scopes[term.source_info.scope].local_data {
          rustc_middle::mir::ClearCrossCrate::Set(data) => data.lint_root,
          rustc_middle::mir::ClearCrossCrate::Clear => body.value.hir_id,
        };
        span_lint_hir_and_then(
          cx,
          EXPLICIT112_BLOCKING_SCOPE,
          node,
          span,
          message,
          |diag| {
            diag.span_note(decl.source_info.span, "guard may still be held here");
            if site != span {
              diag.span_note(site, "blocking operation reached here");
            }
          },
        );
        break;
      }
    }
  }
}

#[test]
fn ui() {
  dylint_testing::ui_test_example(env!("CARGO_PKG_NAME"), "critical");
}
