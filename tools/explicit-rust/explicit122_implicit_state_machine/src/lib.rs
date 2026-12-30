//! Identify lifecycle state spread across fields or optional worker handles.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/machine.rs"]
mod machine;

use clippy_utils::sym;
use rustc_hir::{Item, ItemKind, def_id::DefId};
use rustc_middle::ty::Ty;
use std::collections::HashSet;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::impl_late_lint! {
    /// EXPLICIT122: Identify lifecycle state spread across fields or optional worker handles.
    pub EXPLICIT122_IMPLICIT_STATE_MACHINE,
    Warn,
    "Identify lifecycle state spread across fields or optional worker handles.",
    Explicit122ImplicitStateMachine::default()
}

#[derive(Default)]
struct Explicit122ImplicitStateMachine {
  states: HashSet<DefId>,
}

fn optional<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
  let rustc_middle::ty::Adt(adt, args) = ty.kind() else {
    return None;
  };
  cx.tcx
    .is_diagnostic_item(sym::Option, adt.did())
    .then(|| args.type_at(0))
}

fn worker(cx: &LateContext<'_>, ty: Ty<'_>) -> bool {
  let Some(adt) = ty.ty_adt_def() else {
    return false;
  };
  matches!(
    cx.tcx.item_name(adt.did()).as_str(),
    "Receiver" | "JoinHandle" | "Child" | "Worker" | "Completions"
  )
}

impl<'tcx> LateLintPass<'tcx> for Explicit122ImplicitStateMachine {
  fn check_crate(&mut self, cx: &LateContext<'tcx>) {
    for item in cx.tcx.hir_crate_items(()).free_items() {
      let item = cx.tcx.hir_item(item);
      if let Some(id) = machine::implementation(cx, item)
        && let Some(state) = machine::associated(cx, id, "State")
      {
        self.states.insert(state.did());
      }
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    let ItemKind::Struct(name, _, data) = item.kind else {
      return;
    };
    if self.states.contains(&item.owner_id.to_def_id())
      || item.span.in_external_macro(cx.sess().source_map())
    {
      return;
    }
    let mut lifecycle = Vec::new();
    let mut handles = Vec::new();
    for field in data.fields() {
      let ty = cx
        .tcx
        .type_of(field.def_id)
        .instantiate_identity()
        .skip_normalization();
      let payload = optional(cx, ty);
      if payload.is_some_and(|ty| worker(cx, ty)) {
        handles.push(field.ident);
      }
      let role = field.ident.as_str();
      if matches!(role, "generation" | "operation_id" | "request_id")
        || ((ty.is_bool() || payload.is_some())
          && matches!(
            role,
            "pending"
              | "in_flight"
              | "running"
              | "cancelled"
              | "canceled"
              | "done"
              | "finished"
              | "completed"
              | "busy"
              | "started"
              | "stopped"
              | "active"
              | "failed"
              | "result"
              | "error"
          ))
      {
        lifecycle.push(field.ident);
      }
    }
    let fields = if !handles.is_empty() {
      handles
    } else if lifecycle.len() >= 2 {
      lifecycle
    } else {
      return;
    };
    let names = fields
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>()
      .join(", ");
    span_lint_and_help(
      cx,
      EXPLICIT122_IMPLICIT_STATE_MACHINE,
      name.span,
      format!("review `{name}` for an implicit operation lifecycle ({names})"),
      None,
      "consider a state enum or a generation-checked slot with explicit start, completion, cancellation and recovery transitions",
    );
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
