//! Carry operation identity into completion transitions.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

use clippy_utils::res::MaybeResPath;
use clippy_utils::visitors::{for_each_expr, is_local_used};
use rustc_hir::{
  Arm, Body, ExprKind, FnDecl, HirId, Item, ItemKind, Node, PatKind, def_id::LocalDefId,
  intravisit::FnKind,
};
use rustc_middle::ty::Ty;
use rustc_span::Span;
use std::ops::ControlFlow;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT116: Carry operation identity into completion transitions.
    pub EXPLICIT116_NO_UNSCOPED_COMPLETION,
    Warn,
    "Carry operation identity into completion transitions."
}

fn identity(name: &str) -> bool {
  matches!(
    name,
    "id"
      | "identifier"
      | "generation"
      | "operation"
      | "correlation"
      | "ticket"
      | "token"
      | "epoch"
      | "attempt"
      | "permit"
  ) || name.ends_with("_id")
    || name.ends_with("_generation")
}

fn identified(cx: &LateContext<'_>, ty: Ty<'_>, depth: u8) -> bool {
  let Some(adt) = ty.peel_refs().ty_adt_def() else {
    return false;
  };
  let name = cx.tcx.item_name(adt.did());
  if matches!(
    name.as_str(),
    "Tagged"
      | "Operation"
      | "Generation"
      | "Correlation"
      | "Ticket"
      | "Permit"
      | "OperationToken"
  ) || name.as_str().ends_with("Id")
    || name.as_str().ends_with("Identifier")
  {
    return true;
  }
  depth > 0
    && adt.is_struct()
    && adt.all_fields().any(|field| {
      identity(field.name.as_str())
        || identified(
          cx,
          cx.tcx
            .type_of(field.did)
            .instantiate_identity()
            .skip_normalization(),
          depth - 1,
        )
    })
}

fn completion(name: &str) -> bool {
  ["Completed", "Finished", "Reply", "Resolved"]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

fn uses_identity<'tcx>(cx: &LateContext<'tcx>, body: &'tcx Body<'tcx>, binding: HirId) -> bool {
  for_each_expr(cx, body.value, |expr| {
    if expr.res_local_id() == Some(binding) {
      if let Node::Expr(parent) = cx.tcx.parent_hir_node(expr.hir_id)
        && let ExprKind::Field(_, field) = parent.kind
        && matches!(field.as_str(), "value" | "result" | "outcome" | "data")
      {
        return ControlFlow::Continue(());
      }
      return ControlFlow::Break(());
    }
    ControlFlow::Continue(())
  })
  .is_some()
}

fn report(cx: &LateContext<'_>, span: Span) {
  span_lint_and_help(
    cx,
    EXPLICIT116_NO_UNSCOPED_COMPLETION,
    span,
    "completion lacks a usable operation identity",
    None,
    "carry a fresh generation or Tagged reply and consume the matching pending slot before applying effects or refunding it",
  );
}

impl<'tcx> LateLintPass<'tcx> for Explicit116NoUnscopedCompletion {
  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    let ItemKind::Enum(name, _, variants) = item.kind else {
      return;
    };
    if item.span.in_external_macro(cx.sess().source_map())
      || !["Request", "Event", "Message", "Response"]
        .iter()
        .any(|suffix| name.as_str().ends_with(suffix))
    {
      return;
    }
    for variant in variants.variants {
      let event = variant.ident.as_str();
      if !completion(event) {
        continue;
      }
      if !variant.data.fields().iter().any(|field| {
        identity(field.ident.as_str())
          || identified(
            cx,
            cx.tcx
              .type_of(field.def_id)
              .instantiate_identity()
              .skip_normalization(),
            2,
          )
      }) {
        report(cx, variant.ident.span);
      }
    }
  }

  fn check_arm(&mut self, cx: &LateContext<'tcx>, arm: &'tcx Arm<'tcx>) {
    let PatKind::Struct(ref path, fields, _) = arm.pat.kind else {
      return;
    };
    let Some(variant) = cx.qpath_res(path, arm.pat.hir_id).opt_def_id() else {
      return;
    };
    if cx.tcx.def_kind(variant) != rustc_hir::def::DefKind::Variant
      || !completion(cx.tcx.item_name(variant).as_str())
      || arm.pat.span.in_external_macro(cx.sess().source_map())
    {
      return;
    }
    let mut keys = fields
      .iter()
      .filter(|field| identity(field.ident.as_str()))
      .peekable();
    if keys.peek().is_some()
      && !keys.any(|field| match field.pat.kind {
        PatKind::Wild => false,
        PatKind::Binding(_, id, ..) => is_local_used(cx, arm, id),
        _ => true,
      })
    {
      report(cx, arm.pat.span);
    }
  }

  fn check_fn(
    &mut self,
    cx: &LateContext<'tcx>,
    _: FnKind<'tcx>,
    _: &'tcx FnDecl<'tcx>,
    body: &'tcx Body<'tcx>,
    span: Span,
    item: LocalDefId,
  ) {
    let Some(name) = cx.tcx.opt_item_name(item.to_def_id()) else {
      return;
    };
    if span.in_external_macro(cx.sess().source_map())
      || !(matches!(
        name.as_str(),
        "complete" | "on_complete" | "apply_result" | "apply_reply" | "handle_reply" | "on_reply"
      ) || name.as_str().ends_with("_completed")
        || name.as_str().starts_with("complete_"))
    {
      return;
    }
    if body.params.iter().any(|param| {
      let PatKind::Binding(_, id, ident, _) = param.pat.kind else {
        return false;
      };
      let ty = cx.typeck_results().pat_ty(param.pat);
      ident.as_str() != "self"
        && (identity(ident.as_str()) || identified(cx, ty, 2))
        && uses_identity(cx, body, id)
    }) {
      return;
    }
    report(cx, cx.tcx.def_ident_span(item).unwrap_or(span));
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
