//! EXPLICIT113: a function holds few decisions and few parameters.
//!
//! EXPLICIT075 holds nesting and a crowd of eight parameters, and EXPLICIT050
//! holds a body to a screen. Orbit's blocking check is stricter on the two
//! scores a reader still counts after those: cyclomatic complexity at six,
//! and five parameters with the receiver among them. The remaining functions
//! that pass this suite and fail that check are the ones this rule names.
//!
//! Complexity starts at one. Each written match arm, loop, `?`, `&&` and
//! `||` adds a point, and so does an `if`, which EXPLICIT019 already refuses
//! along with a match guard. A nested function owns its own score. A closure
//! is inline, so its decisions belong to the function that wrote it. What a
//! macro wrote is the macro's; what the caller handed it is still counted.
//! A `for` is the loop it was written as, and the `match` a `?` lowers into
//! is not a second set of arms.
//!
//! There is no recorded allowance. A function over either limit is split
//! into named steps, or its parameters become one value with parts.
//!
//! It arrives `Warn`, printing the scores the tree still holds above the
//! limits.
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

use console_core_arithmetic::WithinLimitsAdd;
extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

use clippy_utils::diagnostics::span_lint_and_help;
use clippy_utils::higher::ForLoop;
use rustc_hir::def_id::LocalDefId;
use rustc_hir::intravisit::{self, FnKind, Visitor};
use rustc_hir::{Arm, BinOpKind, Body, Expr, ExprKind, FnDecl, LoopSource, MatchSource};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::hir::nested_filter::OnlyBodies;
use rustc_middle::ty::TyCtxt;
use rustc_span::Span;

dylint_linting::declare_late_lint! {
    /// EXPLICIT113: past six cyclomatic complexity or five parameters,
    /// including the receiver, a function is over Orbit's limit. Split it
    /// into named steps, or make the parameters one value with parts.
    pub EXPLICIT113_FUNCTION_SIZE,
    Warn,
    "cyclomatic complexity past six or parameters past five, including the receiver"
}

const COMPLEXITY_HELD: u32 = 6;
const PARAMETERS_HELD: usize = 5;

struct Score<'tcx> {
    tcx: TyCtxt<'tcx>,
    complexity: u32,
}

impl Score<'_> {
    fn point(&mut self) {
        self.complexity = self.complexity.within_limits_add(1);
    }

    fn written(&self, span: Span) -> bool {
        !span.from_expansion()
    }
}

impl<'tcx> Visitor<'tcx> for Score<'tcx> {
    type MaybeTyCtxt = TyCtxt<'tcx>;
    type NestedFilter = OnlyBodies;

    fn maybe_tcx(&mut self) -> Self::MaybeTyCtxt {
        self.tcx
    }

    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        match ForLoop::hir(expr) {
            Some(walked) => {
                self.visit_expr(walked.arg);
                self.point();

                match walked.body.kind {
                    ExprKind::Block(block, _) => intravisit::walk_block(self, block),
                    _ => self.visit_expr(walked.body),
                }

                return;
            }
            None => {}
        }

        match expr.kind {
            ExprKind::Match(scrutinee, _, MatchSource::TryDesugar(_)) => {
                self.point();
                self.visit_expr(scrutinee);
                return;
            }
            ExprKind::Match(scrutinee, _, MatchSource::AwaitDesugar | MatchSource::FormatArgs) => {
                self.visit_expr(scrutinee);
                return;
            }
            ExprKind::Match(_, _, MatchSource::ForLoopDesugar) => {
                intravisit::walk_expr(self, expr);
                return;
            }
            ExprKind::If(..) | ExprKind::Loop(_, _, LoopSource::Loop | LoopSource::While, _) => {
                match self.written(expr.span) {
                    true => self.point(),
                    false => {}
                }
            }
            ExprKind::Binary(op, _, _) => match op.node {
                BinOpKind::And | BinOpKind::Or => match self.written(expr.span) {
                    true => self.point(),
                    false => {}
                },
                BinOpKind::Add
                | BinOpKind::Sub
                | BinOpKind::Mul
                | BinOpKind::Div
                | BinOpKind::Rem
                | BinOpKind::BitXor
                | BinOpKind::BitAnd
                | BinOpKind::BitOr
                | BinOpKind::Shl
                | BinOpKind::Shr
                | BinOpKind::Eq
                | BinOpKind::Lt
                | BinOpKind::Le
                | BinOpKind::Ne
                | BinOpKind::Ge
                | BinOpKind::Gt => {}
            },
            ExprKind::Match(_, _, MatchSource::Normal | MatchSource::Postfix)
            | ExprKind::AddrOf(..)
            | ExprKind::Array(_)
            | ExprKind::Assign(_, _, _)
            | ExprKind::AssignOp(_, _, _)
            | ExprKind::Become(_)
            | ExprKind::Block(_, _)
            | ExprKind::Break(_, _)
            | ExprKind::Call(_, _)
            | ExprKind::Cast(_, _)
            | ExprKind::Closure(_)
            | ExprKind::ConstBlock(_)
            | ExprKind::Continue(_)
            | ExprKind::DropTemps(_)
            | ExprKind::Err(_)
            | ExprKind::Field(_, _)
            | ExprKind::Index(_, _, _)
            | ExprKind::InlineAsm(_)
            | ExprKind::Let(_)
            | ExprKind::Lit(_)
            | ExprKind::Loop(_, _, LoopSource::ForLoop, _)
            | ExprKind::MethodCall(..)
            | ExprKind::OffsetOf(_, _)
            | ExprKind::Path(_)
            | ExprKind::Repeat(_, _)
            | ExprKind::Ret(_)
            | ExprKind::Struct(..)
            | ExprKind::Tup(_)
            | ExprKind::Type(_, _)
            | ExprKind::Unary(_, _)
            | ExprKind::UnsafeBinderCast(_, _, _)
            | ExprKind::Use(_, _)
            | ExprKind::Yield(_, _) => {}
        }

        intravisit::walk_expr(self, expr);
    }

    fn visit_arm(&mut self, arm: &'tcx Arm<'tcx>) {
        match self.written(arm.span) {
            true => self.point(),
            false => {}
        }

        intravisit::walk_arm(self, arm);
    }
}

impl<'tcx> LateLintPass<'tcx> for Explicit113FunctionSize {
    fn check_fn(
        &mut self,
        cx: &LateContext<'tcx>,
        kind: FnKind<'tcx>,
        decl: &'tcx FnDecl<'tcx>,
        body: &'tcx Body<'tcx>,
        span: Span,
        def_id: LocalDefId,
    ) {
        match kind {
            FnKind::Closure => return,
            FnKind::ItemFn(..) | FnKind::Method(..) => {}
        }

        match span.from_expansion() {
            true => return,
            false => {}
        }

        let passed = decl.inputs.len();

        match passed > PARAMETERS_HELD {
            true => {
                span_lint_and_help(
                    cx,
                    EXPLICIT113_FUNCTION_SIZE,
                    span,
                    format!(
                        "this function takes {passed} parameters, past the {PARAMETERS_HELD} a \
                         call site can keep in order, counting the receiver"
                    ),
                    None,
                    "make the crowd one value with parts -- a struct of the things that travel \
                     together -- or split the function into named steps",
                );
            }
            false => {}
        }

        let mut score = Score {
            tcx: cx.tcx,
            complexity: 1,
        };

        score.visit_expr(body.value);

        match score.complexity > COMPLEXITY_HELD {
            true => {
                let name = cx.tcx.item_name(def_id.to_def_id());

                span_lint_and_help(
                    cx,
                    EXPLICIT113_FUNCTION_SIZE,
                    span,
                    format!(
                        "`{name}` has cyclomatic complexity {}, past the {COMPLEXITY_HELD} a \
                         function holds",
                        score.complexity
                    ),
                    None,
                    "split the function into named steps. Each match arm, loop, `?`, `&&` and \
                     `||` is a path a reader follows, and past six those paths are the only \
                     thing being held",
                );
            }
            false => {}
        }
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test_example(env!("CARGO_PKG_NAME"), "main");
}
