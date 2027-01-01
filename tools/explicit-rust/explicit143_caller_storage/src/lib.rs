//! Let the caller choose storage in the minimum freestanding API.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/storage.rs"]
mod storage;

use clippy_utils::{diagnostics::span_lint_and_help, trait_ref_of_method};
use rustc_hir::{
  FieldDef, FnDecl, FnRetTy, ImplItem, ImplItemKind, Item, ItemKind, TraitItem, TraitItemKind,
  def_id::LocalDefId,
};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::ty::Ty;
use rustc_span::Span;

dylint_linting::declare_late_lint! {
  /// EXPLICIT143: keep concrete heap storage out of freestanding contracts.
  pub EXPLICIT143_CALLER_STORAGE,
  Warn,
  "public API requires a heap collection"
}

fn check(cx: &LateContext<'_>, span: Span, value: Ty<'_>) {
  // Resolved types include aliases and nested arguments such as Result<Option<Vec<_>>, E>.
  if let Some(name) = value
    .walk()
    .find_map(|part| storage::collection(cx, part.as_type()?))
  {
    span_lint_and_help(
      cx,
      EXPLICIT143_CALLER_STORAGE,
      span.source_callsite(),
      format!("freestanding API fixes the caller's storage to `{name}`"),
      None,
      "borrow a slice or str, return an iterator, or accept a fallible sink. Keep owned adapters behind an optional alloc feature",
    );
  }
}

fn signature(cx: &LateContext<'_>, id: LocalDefId, decl: &FnDecl<'_>) {
  if !cx.effective_visibilities.is_exported(id) || !storage::minimum(cx) {
    return;
  }
  let sig = cx.tcx.fn_sig(id).instantiate_identity().skip_binder();
  for (input, &ty) in decl.inputs.iter().zip(sig.inputs()) {
    check(cx, input.span, ty);
  }
  if let FnRetTy::Return(output) = decl.output {
    check(cx, output.span, sig.output());
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit143CallerStorage {
  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let ItemKind::Fn { sig, .. } = item.kind {
      signature(cx, item.owner_id.def_id, sig.decl);
    }
  }

  fn check_impl_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx ImplItem<'tcx>) {
    if let ImplItemKind::Fn(sig, _) = item.kind
      && trait_ref_of_method(cx, item.owner_id).is_none()
    {
      signature(cx, item.owner_id.def_id, sig.decl);
    }
  }

  fn check_trait_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx TraitItem<'tcx>) {
    if let TraitItemKind::Fn(sig, _) = item.kind {
      signature(cx, item.owner_id.def_id, sig.decl);
    }
  }

  fn check_field_def(&mut self, cx: &LateContext<'tcx>, field: &'tcx FieldDef<'tcx>) {
    if cx.effective_visibilities.is_exported(field.def_id) && storage::minimum(cx) {
      check(
        cx,
        field.ty.span,
        cx.tcx
          .type_of(field.def_id)
          .instantiate_identity()
          .skip_normalization(),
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
