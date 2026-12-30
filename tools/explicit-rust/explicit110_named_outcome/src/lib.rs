//! Operation outcomes need named states for success, failure, and additional cases.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{
  Expr, ExprKind, FieldDef, ImplItem, ImplItemKind, Item, ItemKind, LetStmt, Pat, PatKind,
  TraitItem, TraitItemKind, UnOp,
};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::{Ty, TyKind};

#[path = "../../shared/boolean_state.rs"]
mod boolean_state;
use boolean_state::boolean_state;
use rustc_span::{Ident, Span, sym};

dylint_linting::declare_late_lint! {
    /// EXPLICIT110: store an operation outcome in a named state or typed result.
    pub EXPLICIT110_NAMED_OUTCOME,
    Deny,
    "store named states instead of boolean flags"
}

fn projects_outcome(cx: &LateContext<'_>, expression: &Expr<'_>) -> bool {
  match expression.kind {
    ExprKind::Unary(UnOp::Not, operand) => projects_outcome(cx, operand),
    ExprKind::Array(elements) | ExprKind::Tup(elements) => {
      elements.iter().any(|element| projects_outcome(cx, element))
    }
    ExprKind::MethodCall(member, receiver, _, _) => {
      let receiver = cx.typeck_results().expr_ty(receiver).peel_refs();
      let TyKind::Adt(adt, _) = receiver.kind() else {
        return false;
      };
      match member.ident.as_str() {
        "is_ok" | "is_err" => cx.tcx.is_diagnostic_item(sym::Result, adt.did()),
        "success" => cx.tcx.def_path_str(adt.did()) == "std::process::ExitStatus",
        _ => false,
      }
    }
    _ => false,
  }
}

fn report(cx: &LateContext<'_>, span: Span, message: impl Into<String>) {
  span_lint_and_help(
    cx,
    EXPLICIT110_NAMED_OUTCOME,
    span,
    message.into(),
    None,
    "keep the current state and its data in an enum and handle each transition explicitly",
  );
}

fn check<'tcx>(cx: &LateContext<'tcx>, name: Ident, value: impl FnOnce() -> Option<Ty<'tcx>>) {
  if !name.span.in_external_macro(cx.sess().source_map())
    && value().is_some_and(|value| boolean_state(cx, value))
  {
    report(cx, name.span, format!("`{name}` stores boolean state"));
  }
}

fn check_projection(cx: &LateContext<'_>, expression: &Expr<'_>) {
  if !expression.span.in_external_macro(cx.sess().source_map())
    && projects_outcome(cx, expression)
  {
    report(
      cx,
      expression.span,
      "stored boolean discards the operation outcome",
    );
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit110NamedOutcome {
  fn check_field_def(&mut self, cx: &LateContext<'tcx>, field: &'tcx FieldDef<'tcx>) {
    check(cx, field.ident, || {
      Some(
        cx.tcx
          .type_of(field.def_id)
          .instantiate_identity()
          .skip_normalization(),
      )
    });
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let ItemKind::Const(name, ..) | ItemKind::Static(_, name, ..) = item.kind {
      check(cx, name, || {
        Some(
          cx.tcx
            .type_of(item.owner_id)
            .instantiate_identity()
            .skip_normalization(),
        )
      });
    }
  }

  fn check_pat(&mut self, cx: &LateContext<'tcx>, pat: &'tcx Pat<'tcx>) {
    if let PatKind::Binding(_, _, name, _) = pat.kind {
      check(cx, name, || cx.typeck_results().node_type_opt(pat.hir_id));
    }
  }

  fn check_impl_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx ImplItem<'tcx>) {
    if let ImplItemKind::Const(..) = item.kind {
      check(cx, item.ident, || {
        Some(
          cx.tcx
            .type_of(item.owner_id)
            .instantiate_identity()
            .skip_normalization(),
        )
      });
    }
  }

  fn check_trait_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx TraitItem<'tcx>) {
    if let TraitItemKind::Const(..) = item.kind {
      check(cx, item.ident, || {
        Some(
          cx.tcx
            .type_of(item.owner_id)
            .instantiate_identity()
            .skip_normalization(),
        )
      });
    }
  }

  fn check_local(&mut self, cx: &LateContext<'tcx>, local: &'tcx LetStmt<'tcx>) {
    let Some(initializer) = local.init else {
      return;
    };
    match local.pat.kind {
      PatKind::Binding(_, _, _, None) | PatKind::Wild => {}
      _ => check_projection(cx, initializer),
    }
  }

  fn check_expr(&mut self, cx: &LateContext<'tcx>, expression: &'tcx Expr<'tcx>) {
    match expression.kind {
      ExprKind::Assign(_, value, _) => check_projection(cx, value),
      ExprKind::Struct(_, fields, _) => {
        for field in fields {
          check_projection(cx, field.expr);
        }
      }
      _ => {}
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
