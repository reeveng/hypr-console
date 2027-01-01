//! Encode paths before including them in file URLs.
#![feature(rustc_private)]

extern crate rustc_ast;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_ast::{Expr, ExprKind, FormatArgsPiece};
use rustc_lint::{EarlyContext, EarlyLintPass, LintContext};

dylint_linting::declare_early_lint! {
    /// EXPLICIT132: Encode paths before including them in file URLs.
    pub EXPLICIT132_FILE_URL_FORMAT,
    Warn,
    "Encode paths before including them in file URLs"
}

impl EarlyLintPass for Explicit132FileUrlFormat {
  fn check_expr(&mut self, cx: &EarlyContext<'_>, expr: &Expr) {
    if let ExprKind::FormatArgs(args) = &expr.kind
      && !args.span.in_external_macro(cx.sess().source_map())
      && args.template.windows(2).any(|pair| {
        matches!(pair,
        [FormatArgsPiece::Literal(text), FormatArgsPiece::Placeholder(_)]
        if text.as_str().ends_with("file://") || text.as_str().ends_with("file:///"))
      })
    {
      span_lint_and_help(
        cx,
        EXPLICIT132_FILE_URL_FORMAT,
        args.span,
        "interpolating a path after a file URL scheme can change the meaning of its bytes",
        None,
        "build the complete URL with `console_operating_system_file_uniform_resource_locators::url` before formatting. Use `escaped` for just the encoded path",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
