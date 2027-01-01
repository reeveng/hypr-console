//! Look for heap-backed temporaries in operations with caller-supplied buffers.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/call.rs"]
mod call;
#[path = "../../shared/storage.rs"]
mod storage;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{Expr, Mutability, def::DefKind};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::ty::TyKind;

dylint_linting::impl_late_lint! {
  /// EXPLICIT144: expose required scratch space to the caller.
  pub EXPLICIT144_HIDDEN_SCRATCH,
  Warn,
  "caller-buffer operation creates heap storage",
  Explicit144HiddenScratch::default()
}

#[derive(Default)]
struct Explicit144HiddenScratch {
  enabled: bool,
}

impl<'tcx> LateLintPass<'tcx> for Explicit144HiddenScratch {
  fn check_crate(&mut self, cx: &LateContext<'tcx>) {
    self.enabled = storage::minimum(cx);
  }

  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    let owner = expr.hir_id.owner.def_id;
    if !self.enabled
      || !matches!(cx.tcx.def_kind(owner), DefKind::Fn | DefKind::AssocFn)
      || !cx.effective_visibilities.is_exported(owner)
    {
      return;
    }
    let Some((id, _, _)) = call::resolve(cx, expr) else {
      return;
    };
    let Some(name) = storage::collection(cx, cx.typeck_results().expr_ty(expr)) else {
      return;
    };
    let sig = cx.tcx.fn_sig(owner).instantiate_identity().skip_binder();
    let has_buffer = sig.inputs().iter().any(|ty| {
      matches!(ty.kind(), TyKind::Ref(_, inner, Mutability::Mut)
        if matches!(inner.kind(), TyKind::Slice(_) | TyKind::Array(..)))
    });
    if !has_buffer {
      return;
    }
    let method = cx.tcx.item_name(id);
    if matches!((name.as_str(), method.as_str()), ("Arc" | "Rc", "clone")) {
      return;
    }
    if matches!(
      cx.tcx.crate_name(id.krate).as_str(),
      "core" | "alloc" | "std" | "hashbrown"
    ) && matches!(
      method.as_str(),
      "new"
        | "with_capacity"
        | "collect"
        | "from"
        | "from_iter"
        | "to_vec"
        | "to_owned"
        | "to_string"
        | "clone"
        | "from_elem"
        | "into_vec"
        | "format"
        | "repeat"
    ) {
      span_lint_and_help(
        cx,
        EXPLICIT144_HIDDEN_SCRATCH,
        expr.span.source_callsite(),
        format!("caller-buffer operation creates a heap-backed `{name}`"),
        None,
        "work in place or expose the scratch size and accept caller storage. Report insufficient capacity before writing",
      );
    }
  }
}

#[test]
fn ui() {
  dylint_testing::ui_test(
    env!("CARGO_PKG_NAME"),
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui"),
  );
}
