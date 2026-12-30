//! Use console-core-bytes for hexadecimal byte decoding.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::consts::{ConstEvalCtxt, Constant};
use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{Expr, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::{self, UintTy};

dylint_linting::declare_late_lint! {
    /// EXPLICIT131: Use console-core-bytes for hexadecimal byte decoding.
    pub EXPLICIT131_OWNED_HEX_BYTES,
    Warn,
    "Use console-core-bytes for hexadecimal byte decoding"
}

impl<'tcx> LateLintPass<'tcx> for Explicit131OwnedHexBytes {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if !expr.span.in_external_macro(cx.sess().source_map())
      && cx.tcx.crate_name(LOCAL_CRATE).as_str() != "console_core_bytes"
      && let Some((id, _, [radix])) = call::resolve(cx, expr)
      && cx.tcx.crate_name(id.krate).as_str() == "core"
      && cx.tcx.item_name(id).as_str() == "from_str_radix"
      && let Some(implementation) = cx.tcx.inherent_impl_of_assoc(id)
      && matches!(
        cx.tcx
          .type_of(implementation)
          .instantiate_identity()
          .skip_norm_wip()
          .kind(),
        ty::Uint(UintTy::U8)
      )
      && let Some(Constant::Int(16)) = ConstEvalCtxt::new(cx).eval(radix)
    {
      span_lint_and_help(
        cx,
        EXPLICIT131_OWNED_HEX_BYTES,
        expr.span,
        "parsing a hexadecimal integer accepts more spellings than a pair of hex digits",
        None,
        "for encoded bytes use `console_core_bytes::hex::decode_pair` or `hex::decode` for a sequence. Keep integer parsing for variable-width numbers",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
