//! EXPLICIT077: read system entropy at the host boundary and pass it inward.
//!
//! Give randomized decisions the bytes or seed they use so they can be
//! replayed. Clock reads are checked by EXPLICIT039.
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_hir;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::def::{DefKind, Res};
use rustc_hir::{Expr, ExprKind};
use rustc_lint::{LateContext, LateLintPass};

dylint_linting::declare_late_lint! {
    /// EXPLICIT077: direct calls to ambient random sources bypass the host
    /// provider. Hand in the random bytes or seed.
    pub EXPLICIT077_NO_AMBIENT_RANDOMNESS,
    Warn,
    "randomness no caller provided; hand in the random bytes or seed"
}

fn from_nowhere(path: &str) -> Option<&'static str> {
    let (owner, name) = path.rsplit_once("::")?;

    match (owner, name) {
        ("rand", "random" | "random_bool" | "random_iter" | "random_range" | "random_ratio")
        | ("rand" | "rand::rngs::thread", "thread_rng" | "rng") => Some(
            "the generator is an input no caller named, and a decision read from it cannot be \
             replayed",
        ),
        (
            "getrandom",
            "fill" | "fill_uninit" | "getrandom" | "getrandom_uninit" | "u32" | "u64",
        )
        | ("rustix::rand" | "rustix::rand::getrandom", "getrandom") => {
            Some("the bytes are an input no caller named, and cannot be read again")
        }
        _ => None,
    }
}

fn what_is_called(cx: &LateContext<'_>, expr: &Expr<'_>) -> Option<String> {
    match expr.kind {
        ExprKind::Call(called, _) => {
            let ExprKind::Path(ref qpath) = called.kind else {
                return None;
            };

            let Res::Def(DefKind::Fn | DefKind::AssocFn, id) = cx.qpath_res(qpath, called.hir_id)
            else {
                return None;
            };

            Some(cx.tcx.def_path_str(id))
        }
        ExprKind::MethodCall(..) => {
            let id = cx.typeck_results().type_dependent_def_id(expr.hir_id)?;

            Some(cx.tcx.def_path_str(id))
        }
        _ => None,
    }
}

impl<'tcx> LateLintPass<'tcx> for Explicit077NoAmbientRandomness {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        if expr.span.from_expansion() {
            return;
        }

        let Some(named) = what_is_called(cx, expr) else {
            return;
        };

        let Some(harm) = from_nowhere(named.as_str()) else {
            return;
        };

        span_lint_and_help(
            cx,
            EXPLICIT077_NO_AMBIENT_RANDOMNESS,
            expr.span,
            format!("`{named}`: {harm}"),
            None,
            "read system entropy through console-core-randomness at the host boundary, then pass \
             the bytes or seed inward so the decision can be replayed",
        );
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test_example(env!("CARGO_PKG_NAME"), "main");
}

#[test]
fn matches_ambient_sources_and_leaves_seeded_generators_alone() {
    assert!(from_nowhere("rustix::rand::getrandom::getrandom").is_some());
    assert!(from_nowhere("getrandom::fill").is_some());
    assert!(from_nowhere("rand::rngs::thread::rng").is_some());
    assert!(from_nowhere("rand::Rng::random").is_none());
    assert!(from_nowhere("console_core_randomness::SystemRandomness::fill").is_none());
    assert!(from_nowhere("std::time::SystemTime::now").is_none());
}
