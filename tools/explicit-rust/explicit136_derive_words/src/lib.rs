//! Keep exhaustive spellings on the enum variants with console_core_words.
#![feature(rustc_private)]

extern crate rustc_ast;
extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

use clippy_utils::{diagnostics::span_lint_and_help, is_lang_item_or_ctor, peel_blocks};
use rustc_hir::{
  Body, Expr, ExprKind, FnDecl, LangItem, MatchSource, PatExpr, PatExprKind, PatKind,
  def::{CtorKind, CtorOf, DefKind, Res},
  def_id::LocalDefId,
  intravisit::FnKind,
};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::ty;
use rustc_span::{Span, kw, sym};

dylint_linting::declare_late_lint! {
    /// EXPLICIT136: Derive exhaustive literal accessors with console_core_words.
    pub EXPLICIT136_DERIVE_WORDS,
    Warn,
    "an enum accessor repeats spellings supported by the Words derive"
}

fn success<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
  let ExprKind::Call(callee, [value]) = expr.kind else {
    return None;
  };
  let ExprKind::Path(ref path) = callee.kind else {
    return None;
  };
  let id = cx.qpath_res(path, callee.hir_id).opt_def_id()?;
  is_lang_item_or_ctor(cx, id, LangItem::ResultOk).then(|| peel_blocks(value))
}

fn returns_words(cx: &LateContext<'_>, body: &Body<'_>) -> bool {
  let ty::Adt(result, args) = cx.typeck_results().expr_ty(body.value).kind() else {
    return false;
  };
  if !cx.tcx.is_diagnostic_item(sym::Result, result.did()) {
    return false;
  }
  let ty::Adt(error, _) = args.type_at(1).kind() else {
    return false;
  };
  matches!(args.type_at(0).kind(), ty::Ref(_, inner, _) if inner.is_str())
    && cx.tcx.crate_name(error.did().krate).as_str() == "console_core_never"
    && cx.tcx.item_name(error.did()).as_str() == "Never"
}

impl<'tcx> LateLintPass<'tcx> for Explicit136DeriveWords {
  fn check_fn(
    &mut self,
    cx: &LateContext<'tcx>,
    kind: FnKind<'tcx>,
    _: &'tcx FnDecl<'tcx>,
    body: &'tcx Body<'tcx>,
    _: Span,
    item: LocalDefId,
  ) {
    let FnKind::Method(name, _) = kind else {
      return;
    };
    let [param] = body.params else { return };
    let PatKind::Binding(_, binding, ident, _) = param.pat.kind else {
      return;
    };
    if ident.name != kw::SelfLower
      || name.span.from_expansion()
      || cx.tcx.inherent_impl_of_assoc(item.to_def_id()).is_none()
    {
      return;
    }
    let tail = peel_blocks(body.value);
    let wrapped = success(cx, tail);
    let ExprKind::Match(input, arms, MatchSource::Normal) = wrapped.unwrap_or(tail).kind else {
      return;
    };
    let ExprKind::Path(ref path) = input.kind else {
      return;
    };
    let ty::Adt(adt, _) = cx.typeck_results().expr_ty(input).kind() else {
      return;
    };
    if cx.qpath_res(path, input.hir_id) != Res::Local(binding)
      || !adt.is_enum()
      || arms.len() < 2
      || adt.variants().len() != arms.len()
      || input.span.from_expansion()
      || !returns_words(cx, body)
    {
      return;
    }
    for arm in arms {
      let PatKind::Expr(PatExpr {
        kind: PatExprKind::Path(path),
        hir_id,
        ..
      }) = arm.pat.kind
      else {
        return;
      };
      if arm.guard.is_some()
        || !matches!(
          cx.qpath_res(path, *hir_id),
          Res::Def(DefKind::Ctor(CtorOf::Variant, CtorKind::Const), _)
        )
      {
        return;
      }
      let mut value = peel_blocks(arm.body);
      if wrapped.is_none() {
        let Some(inner) = success(cx, value) else {
          return;
        };
        value = inner;
      }
      if value.span.from_expansion()
        || !matches!(value.kind,
          ExprKind::Lit(literal) if matches!(literal.node, rustc_ast::LitKind::Str(..)))
      {
        return;
      }
    }
    span_lint_and_help(
      cx,
      EXPLICIT136_DERIVE_WORDS,
      name.span,
      format!("`{name}` assigns a literal spelling to each enum variant"),
      None,
      format!(
        "use `console_core_words::Words` and add `{name} = \"…\"` to each variant's `#[words(...)]`. Check the generated visibility, `from_{name}` and `VARIANTS`"
      ),
    );
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
