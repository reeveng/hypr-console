//! Use the shared URL decoders and POSIX word quoting.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::consts::{ConstEvalCtxt, Constant};
use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{Expr, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT135: Use the shared URL decoders and POSIX word quoting.
    pub EXPLICIT135_OWNED_ESCAPING,
    Warn,
    "Use the shared URL decoders and POSIX word quoting"
}

fn advice(cx: &LateContext<'_>, method: &str, args: &[Expr<'_>]) -> Option<&'static str> {
  let local = cx.tcx.crate_name(LOCAL_CRATE);
  let eval = ConstEvalCtxt::new(cx);
  match (method, args) {
    ("strip_prefix" | "trim_start_matches", [prefix]) => {
      let Constant::Str(text) = eval.eval(prefix)? else {
        return None;
      };
      match text.as_str() {
        "file://" if local.as_str() != "console_operating_system_file_uniform_resource_locators" => Some(
          "use `console_operating_system_file_uniform_resource_locators::path` to percent-decode file path bytes. Validate any authority separately",
        ),
        "data:" if local.as_str() != "console_core_uniform_resource_locators" => Some(
          "use `console_core_uniform_resource_locators::DataUrl::process` to parse a data URL before decoding its payload",
        ),
        _ => None,
      }
    }
    ("replace", [from, to]) if local.as_str() != "console_core_shells" => {
      let apostrophe = match eval.eval(from)? {
        Constant::Char(c) => c == '\'',
        Constant::Str(s) => s == "'",
        _ => false,
      };
      let Constant::Str(escaped) = eval.eval(to)? else {
        return None;
      };
      (apostrophe && matches!(escaped.as_str(), "'\\''" | "'\"'\"'")).then_some(
        "use `console_core_shells::quote` or `quote_word` for the entire POSIX shell word, or pass arguments directly without a shell"
      )
    }
    _ => None,
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit135OwnedEscaping {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if !expr.span.in_external_macro(cx.sess().source_map())
      && let Some((id, Some(_), args)) = call::resolve(cx, expr)
      && matches!(cx.tcx.crate_name(id.krate).as_str(), "core" | "alloc")
      && let name = cx.tcx.item_name(id)
      && matches!(
        name.as_str(),
        "replace" | "strip_prefix" | "trim_start_matches"
      )
      && let Some(implementation) = cx.tcx.inherent_impl_of_assoc(id)
      && cx
        .tcx
        .type_of(implementation)
        .instantiate_identity()
        .skip_norm_wip()
        .is_str()
      && let Some(help) = advice(cx, name.as_str(), args)
    {
      span_lint_and_help(
        cx,
        EXPLICIT135_OWNED_ESCAPING,
        expr.span,
        format!("review manual escaping or decoding with `{name}`"),
        None,
        help,
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
