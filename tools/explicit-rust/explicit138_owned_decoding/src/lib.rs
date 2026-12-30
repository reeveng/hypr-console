//! Keep percent escapes and unlabelled text with their workspace decoders.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::consts::{ConstEvalCtxt, Constant};
use clippy_utils::{diagnostics::span_lint_and_help, sym};
use rustc_hir::{Expr, LangItem, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::{self, UintTy};

dylint_linting::declare_late_lint! {
    /// EXPLICIT138: Prefer the shared percent and text decoders.
    pub EXPLICIT138_OWNED_DECODING,
    Warn,
    "manual decoding bypasses a shared decoder"
}

fn replaces_escape(cx: &LateContext<'_>, from: &Expr<'_>, to: &Expr<'_>) -> bool {
  let eval = ConstEvalCtxt::new(cx);
  let Some(Constant::Str(spelling)) = eval.eval(from) else {
    return false;
  };
  let Some(Constant::Str(plain)) = eval.eval(to) else {
    return false;
  };
  matches!(plain.as_bytes(), [byte] if spelling.eq_ignore_ascii_case(&format!("%{byte:02X}")))
}

fn iterator<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, &'tcx [Expr<'tcx>], rustc_span::Symbol)> {
  let (id, input, args) = call::resolve(cx, expr)?;
  let owner = cx.tcx.trait_of_assoc(id)?;
  cx.tcx
    .is_diagnostic_item(sym::Iterator, owner)
    .then_some((input?, args, cx.tcx.item_name(id)))
}

// Only match a direct copy from a slice. An adapter before the map may
// already have produced ASCII, for example flat_map(ascii::escape_default).
fn byte_text<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
  mapped: &'tcx Expr<'tcx>,
) -> bool {
  let types = cx.typeck_results();
  if let Some(output) = types.expr_ty(expr).ty_adt_def()
    && cx.tcx.is_lang_item(output.did(), LangItem::String)
    && let Some((copied, [convert], map)) = iterator(cx, mapped)
    && map.as_str() == "map"
    && let ty::FnDef(id, args) = *types.expr_ty(convert).kind()
    && cx
      .tcx
      .trait_of_assoc(id)
      .is_some_and(|owner| cx.tcx.is_diagnostic_item(sym::From, owner))
    && args.type_at(0).is_char()
    && matches!(args.type_at(1).kind(), ty::Uint(UintTy::U8))
    && let Some((iter, [], copy)) = iterator(cx, copied)
    && matches!(copy.as_str(), "copied" | "cloned")
    && let Some((id, Some(bytes), [])) = call::resolve(cx, iter)
    && cx.tcx.crate_name(id.krate).as_str() == "core"
    && cx.tcx.item_name(id).as_str() == "iter"
    && types.expr_ty_adjusted(bytes).peel_refs().is_slice()
  {
    return true;
  }
  false
}

impl<'tcx> LateLintPass<'tcx> for Explicit138OwnedDecoding {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(cx.sess().source_map()) {
      return;
    }
    let Some((id, Some(input), args)) = call::resolve(cx, expr) else {
      return;
    };
    let local = cx.tcx.crate_name(LOCAL_CRATE);
    match (cx.tcx.item_name(id).as_str(), args) {
      ("replace", [from, to])
        if local.as_str() != "console_core_percent_decoding"
          && matches!(cx.tcx.crate_name(id.krate).as_str(), "alloc" | "core")
          && cx.tcx.inherent_impl_of_assoc(id).is_some()
          && cx
            .typeck_results()
            .expr_ty_adjusted(input)
            .peel_refs()
            .is_str()
          && replaces_escape(cx, from, to) =>
      {
        span_lint_and_help(
          cx,
          EXPLICIT138_OWNED_DECODING,
          expr.span,
          "replacing one percent escape can miss other spellings or decode twice",
          None,
          "for a percent-encoded component use `console_core_percent_decoding::decoded` once on its bytes. Use `escaped_byte` after the percent sign when the format selects which escapes to decode",
        );
      }
      ("collect", [])
        if local.as_str() != "console_core_text_encodings"
          && cx
            .tcx
            .trait_of_assoc(id)
            .is_some_and(|owner| cx.tcx.is_diagnostic_item(sym::Iterator, owner))
          && byte_text(cx, expr, input) =>
      {
        span_lint_and_help(
          cx,
          EXPLICIT138_OWNED_DECODING,
          expr.span,
          "converting each byte to a character assumes Latin-1",
          None,
          "for unlabelled text use `console_core_text_encodings::decode` on a complete unit for UTF-8 with Windows-1252 fallback, or `decode_file` for a file with a possible byte-order mark. Keep strict Latin-1 where required by the format",
        );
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
