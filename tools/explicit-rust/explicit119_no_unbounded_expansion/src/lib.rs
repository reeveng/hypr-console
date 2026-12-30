//! Give decoded output an independent finite budget.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;
#[path = "../../shared/lzw.rs"]
mod lzw;

use clippy_utils::{
  consts::{ConstEvalCtxt, Constant},
  expr_or_init,
};
use rustc_hir::{
  Expr, ExprKind,
  def::{DefKind, Res},
};
use rustc_middle::ty::print::with_no_trimmed_paths;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT119: Give decoded output an independent finite budget.
    pub EXPLICIT119_NO_UNBOUNDED_EXPANSION,
    Warn,
    "Give decoded output an independent finite budget."
}

fn bounded<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
  let expr = expr_or_init(cx, expr);
  if let Some(value @ Constant::Int(_)) = ConstEvalCtxt::new(cx).eval(expr) {
    return Some(value) != Constant::new_numeric_max(cx.tcx, cx.typeck_results().expr_ty(expr));
  }
  let Some((id, Some(first), rest)) = call::resolve(cx, expr) else {
    return false;
  };
  if cx.tcx.crate_name(id.krate).as_str() != "core"
    || !cx.typeck_results().expr_ty(first).is_integral()
  {
    return false;
  }
  match (cx.tcx.item_name(id).as_str(), rest) {
    ("min", [other]) => bounded(cx, first) || bounded(cx, other),
    ("clamp", [_, upper]) => bounded(cx, upper),
    _ => false,
  }
}

fn capped_option<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
  let ExprKind::Call(callee, [limit]) = expr_or_init(cx, expr).kind else {
    return false;
  };
  let ExprKind::Path(ref path) = callee.kind else {
    return false;
  };
  matches!(cx.qpath_res(path, callee.hir_id), Res::Def(DefKind::Ctor(..), id)
    if cx.tcx.item_name(cx.tcx.parent(id)).as_str() == "Some")
    && bounded(cx, limit)
}

fn decoder(cx: &LateContext<'_>, source: &Expr<'_>) -> bool {
  let Some(adt) = cx.typeck_results().expr_ty(source).peel_refs().ty_adt_def() else {
    return false;
  };
  let id = adt.did();
  let name = cx.tcx.item_name(id);
  name.as_str().ends_with("Decoder") || matches!(name.as_str(), "ZipFile" | "Decompressor")
}

fn unchecked<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
  if let Some(option) = lzw::lzw_output_limit(cx, expr) {
    return !capped_option(cx, option);
  }
  let Some((id, Some(source), args)) = call::resolve(cx, expr) else {
    return false;
  };
  let name = cx.tcx.item_name(id);
  match (cx.tcx.crate_name(id.krate).as_str(), name.as_str()) {
    ("console_core_deflate", "inflate" | "decode" | "decode_prefix" | "decode_first")
    | ("console_core_zip_files", "inflate") => {
      args.first().is_none_or(|limit| !bounded(cx, limit))
    }
    ("std", "take") => {
      decoder(cx, source)
        && with_no_trimmed_paths!(cx.tcx.def_path_str(id)) == "std::io::Read::take"
        && args.first().is_none_or(|limit| !bounded(cx, limit))
    }
    ("std", "read_to_end" | "read_to_string" | "copy") => {
      decoder(cx, source)
        && with_no_trimmed_paths!(cx.tcx.def_path_str(id)).starts_with("std::io::")
    }
    ("zstd", "decode_all")
    | ("miniz_oxide", "decompress_to_vec" | "decompress_to_vec_zlib")
    | ("lz4_flex", "decompress_size_prepended") => true,
    _ => false,
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit119NoUnboundedExpansion {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if !expr.span.in_external_macro(cx.sess().source_map()) && unchecked(cx, expr) {
      span_lint_and_help(
        cx,
        EXPLICIT119_NO_UNBOUNDED_EXPANSION,
        expr.span,
        "decoded output has no independent ceiling",
        None,
        "cap expanded bytes with a finite policy limit before decoding, and reject excess output before publishing it",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
