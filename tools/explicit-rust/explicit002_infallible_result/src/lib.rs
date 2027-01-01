#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_abi;
extern crate rustc_hir;
extern crate rustc_errors;
extern crate rustc_lexer;
extern crate rustc_middle;
extern crate rustc_span;

mod private_helpers;
#[path = "../../shared/machine_contract.rs"]
mod machine_contract;

use clippy_utils::diagnostics::span_lint_and_then;
use rustc_abi::ExternAbi;
use rustc_hir::def_id::DefId;
use rustc_hir::{FnDecl, FnRetTy, TyKind};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty;

dylint_linting::impl_late_lint! {
    /// EXPLICIT002: an infallible function still returns `Result<T, Never>`, so
    /// that every call site reads the same and a function that learns how to
    /// fail does not change the shape of its callers.
    ///
    /// Registered `Deny`, and it was the last rule in this suite to get there.
    /// It stood alone in the warned tier for as long as it did because it was
    /// written ahead of the code and had nowhere to point -- there was no
    /// `Never` type in the workspace at all -- and it stayed there, printing
    /// its remaining distance on every run, while `console-core-never` was written
    /// and then carried a crate at a time into every signature that could not
    /// say it succeeded. The last of them was given the words, so the rule
    /// moved, and by the ratchet's one law it never moves back.
    ///
    /// What the warned tier was for is worth keeping written down, because
    /// nothing is standing in it now: a rule may be registered `Warn` while
    /// the tree is still walking toward it, so that the distance is counted
    /// on every run rather than guessed at, and `just explicit` is where that
    /// count is read.
    ///
    /// Four kinds of function are not asked, and each is a signature that was
    /// not chosen here: a method implementing someone else's trait, an
    /// `extern` function whose shape belongs to the ABI, the program's own
    /// entry point, and anything that answers `!`.
    ///
    /// What a function answers is read after the aliases are resolved, so a
    /// `Result` under another name is a function that already says how it
    /// fails. Console effects declare their execution error in the same way,
    /// as do service layers and the `Exit` those effects produce when they run.
    pub EXPLICIT002_INFALLIBLE_RESULT,
    Deny,
    "an infallible function should still return `Result<T, Never>`",
    Explicit002InfallibleResult {
        helpers: private_helpers::Helpers::default(),
        core_infallible: dylint_linting::config_or_default("explicit002_core_infallible"),
    }
}

#[derive(Default)]
pub struct Explicit002InfallibleResult {
    helpers: private_helpers::Helpers,
    /// Use the standard empty type in a crate without the workspace Never type.
    core_infallible: bool,
}

// A method that implements a trait did not choose its own signature, which is
// the reasoning EXPLICIT007 and EXPLICIT008 already skip an impl for.
// `Drop::drop` answers with nothing and `Default::default` answers with `Self`
// because the traits say so, and a type that wants to be dropped or defaulted
// has no other way to say it. Where the choice was made is the trait, and a
// trait written here is linted where it is written.
fn implements_a_trait(cx: &LateContext<'_>, def_id: rustc_hir::def_id::LocalDefId) -> bool {
    matches!(
        cx.tcx.def_kind(cx.tcx.parent(def_id.to_def_id())),
        rustc_hir::def::DefKind::Impl { of_trait: true }
    )
}

// `fn main` answers to no one. The rule's argument is that a caller should not
// have to change shape when the thing it calls learns how to fail, and the
// entry point has no caller to spare. Asked by the entry point's own def id
// rather than by the name, so a helper someone called `main` is still asked.
fn is_the_entry_point(cx: &LateContext<'_>, def_id: rustc_hir::def_id::LocalDefId) -> bool {
    matches!(cx.tcx.entry_fn(()), Some((entry, _)) if entry == def_id.to_def_id())
        || is_the_entry_point_under_a_harness(cx, def_id)
}

// The harness build of a binary puts its own `main` in as the entry point, so
// the one the binary wrote is asked by where it stands instead: a `main` at the
// root of a crate built with `--test` is the entry point of the ordinary build
// of that same crate.
fn is_the_entry_point_under_a_harness(cx: &LateContext<'_>, def_id: rustc_hir::def_id::LocalDefId) -> bool {
    cx.sess().opts.test
        && cx.tcx.opt_item_name(def_id.to_def_id()) == Some(rustc_span::sym::main)
        && cx.tcx.parent_module_from_def_id(def_id).is_top_level_module()
}

// An `extern` function's shape belongs to whoever calls it, which here is C:
// a signal handler and GTK's own callbacks. `Result` is not a thing that
// crosses that boundary, and the choice this rule is about was never on offer.
fn speaks_another_language(kind: rustc_hir::intravisit::FnKind<'_>) -> bool {
    let abi = match kind {
        rustc_hir::intravisit::FnKind::ItemFn(_, _, header) => header.abi,
        rustc_hir::intravisit::FnKind::Method(_, sig) => sig.header.abi,
        rustc_hir::intravisit::FnKind::Closure => ExternAbi::Rust,
    };
    abi != ExternAbi::Rust
}

// Polling and pinning change when the answer arrives, not how the effect
// reports failure. Only inspect the concrete output of the standard wrappers.
fn carries_exit<'tcx>(cx: &LateContext<'tcx>, output: ty::Ty<'tcx>) -> bool {
    let ty::Adt(wrapper, args) = output.kind() else { return false };
    let answer = if cx.tcx.is_lang_item(wrapper.did(), rustc_hir::LangItem::Poll) {
        args.type_at(0)
    } else if cx.tcx.is_lang_item(wrapper.did(), rustc_hir::LangItem::Pin) {
        let Some(future) = cx.tcx.lang_items().future_trait() else { return false };
        if !clippy_utils::ty::implements_trait(cx, output, future, &[]) {
            return false;
        }
        let Some(value) = cx.get_associated_type(output, future, rustc_span::sym::Output) else {
            return false;
        };
        value
    } else {
        return false;
    };
    matches!(answer.kind(), ty::Adt(held, _) if is_root_item(cx, held.did(), "console_program_lifetime_exit", "Exit"))
}

// Asked of the resolved type rather than of what is written, because an alias
// is a name for a `Result` and not a second kind of answer. `console-test-stages`
// spends one -- `Done` is `Result<(), Why>` -- and every check body in the tree
// is written in it. Read syntactically, those were the one thing this rule
// cannot ask for: a function that already says how it fails, told to say it
// again in a way that cannot.
fn declares_outcome<'tcx>(cx: &LateContext<'tcx>, def_id: rustc_hir::def_id::LocalDefId) -> bool {
    let returned = clippy_utils::return_ty(cx, rustc_hir::OwnerId { def_id });
    let output = if cx.tcx.asyncness(def_id).is_async() {
        let Some(future) = cx.tcx.lang_items().future_trait() else {
            return false;
        };
        let Some(output) = cx.get_associated_type(returned, future, rustc_span::sym::Output) else {
            return false;
        };
        output
    } else {
        returned
    };

    match output.kind() {
        ty::TyKind::Adt(held, _) => {
            cx.tcx.is_diagnostic_item(rustc_span::sym::Result, held.did())
                || carries_exit(cx, output)
                || is_root_item(cx, held.did(), "console_core_effect_runtime", "Effect")
                || is_root_item(cx, held.did(), "console_program_lifetime_exit", "Exit")
                || (cx.tcx.item_name(held.did()).as_str() == "AsyncLayer"
                    && is_root_item(cx, cx.tcx.parent(held.did()), "console_core_effect_runtime", "layer"))
        }
        ty::TyKind::Alias(alias) => {
            let definition = match alias.kind {
                ty::Opaque { def_id } => def_id,
                ty::Projection { def_id } if cx.tcx.is_impl_trait_in_trait(def_id) => def_id,
                _ => return false,
            };
            cx.tcx.explicit_item_self_bounds(definition).skip_binder().iter().any(|(clause, _)| {
                match clause.kind().skip_binder() {
                    ty::ClauseKind::Trait(bound) => {
                        let definition = bound.trait_ref.def_id;
                        is_root_item(cx, definition, "console_core_effect_layer", "Layer")
                            || (machine_contract::is_owner(cx.tcx.crate_name(definition.krate).as_str())
                                && cx.tcx.item_name(definition).as_str() == "Effect"
                                && cx.tcx.item_name(cx.tcx.parent(definition)).as_str() == "portable")
                    }
                    _ => false,
                }
            })
        }
        _ => false,
    }
}

fn is_root_item(
    cx: &LateContext<'_>,
    definition: DefId,
    owner: &str,
    item: &str,
) -> bool {
    cx.tcx.crate_name(definition.krate).as_str() == owner
        && cx.tcx.item_name(definition).as_str() == item
        && cx.tcx.parent(definition).is_crate_root()
}

impl<'tcx> LateLintPass<'tcx> for Explicit002InfallibleResult {
    fn check_fn(
        &mut self,
        cx: &LateContext<'tcx>,
        kind: rustc_hir::intravisit::FnKind<'tcx>,
        decl: &'tcx FnDecl<'tcx>,
        body: &'tcx rustc_hir::Body<'tcx>,
        _span: rustc_span::Span,
        def_id: rustc_hir::def_id::LocalDefId,
    ) {
        if matches!(kind, rustc_hir::intravisit::FnKind::Closure) {
            return;
        }
        if implements_a_trait(cx, def_id) {
            return;
        }
        if speaks_another_language(kind) {
            return;
        }
        if is_the_entry_point(cx, def_id) {
            return;
        }
        if clippy_utils::is_test_function(cx.tcx, def_id) {
            return;
        }
        if declares_outcome(cx, def_id) {
            return;
        }
        // A function that answers `!` never answers at all.
        if matches!(decl.output, FnRetTy::Return(ty) if matches!(ty.kind, TyKind::Never)) {
            return;
        }
        let span = match decl.output {
            FnRetTy::Return(ty) => ty.span,
            FnRetTy::DefaultReturn(sp) => sp,
        };
        span_lint_and_then(
            cx,
            EXPLICIT002_INFALLIBLE_RESULT,
            span,
            "this function cannot say it succeeded",
            |diag| {
                if let Some(edits) = self.helpers.edits(cx, def_id, decl, body, self.core_infallible) {
                    diag.multipart_suggestion(
                        "return an infallible result and handle its success at every call",
                        edits,
                        rustc_errors::Applicability::MachineApplicable,
                    );
                } else {
                    diag.help("return `Result<T, Never>` so that every call site reads the same whether or not it can fail");
                }
            },
        );
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "ui");
}

#[test]
fn core_infallible() {
    dylint_testing::ui::Test::src_base(env!("CARGO_PKG_NAME"), "ui_core_infallible")
        .dylint_toml("explicit002_core_infallible = true")
        .run();
}
