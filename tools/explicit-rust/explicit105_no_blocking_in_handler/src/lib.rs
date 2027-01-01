//! EXPLICIT105: a machine handler describes external work and returns.
//!
//! A handler owns the machine's state while it runs. Waiting for another
//! thread, a device, or a deadline keeps it from handling the next request.
//! Offer an effect instead and have the driver deliver the outcome as a request.
//! The pass follows statically resolved calls within the crate from
//! the handlers and initializers of `MultiEffectMachine` and `SingleEffectMachine`.
//! It reports the call in the machine and points to the blocking operation
//! when a helper reaches it.
//! Closures can be handed to an effect runner, so the pass leaves their bodies
//! to the code that invokes them. The migration needs a decision about the
//! reply and what state to keep while waiting.
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

use std::collections::HashSet;

use clippy_utils::diagnostics::span_lint_hir_and_then;
#[path = "../../shared/blocking.rs"]
mod blocking;
#[path = "../../shared/machine_contract.rs"]
mod machine_contract;
use blocking::{calls, operation, Call};
use rustc_hir::def_id::LocalDefId;
use rustc_hir::intravisit::FnKind;
use rustc_hir::{Body, FnDecl};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::ty::print::with_resolve_crate_name;
use rustc_middle::ty::TyCtxt;
use rustc_span::Span;

dylint_linting::declare_late_lint! {
    /// EXPLICIT105: a machine handler submits effects and returns to its driver.
    pub EXPLICIT105_NO_BLOCKING_IN_HANDLER,
    Warn,
    "blocking call in an event handler"
}

fn migration(path: &str) -> Option<&'static str> {
    operation(path)?;
    let (module, method) = path.rsplit_once("::")?;
    let module = module.split_once("::<").map_or(module, |(name, _)| name);
    let guidance = match (module, method) {
        ("std::thread", "sleep" | "sleep_until") => {
            "offer a timer effect and resume on its reply. Programs can schedule \
             `Subscription::Once` and resume on `Event::Tick`"
        }
        ("std::process::Command", "spawn" | "status" | "output") => {
            "offer a process effect and handle its reply. Programs can use `Effect::Run` or \
             `Effect::Fork` with `Event::Replied`"
        }
        ("std::fs", "read" | "read_to_string" | "read_dir" | "metadata")
        | ("std::fs::File", "open") => {
            "offer a read effect and deliver the data or error as another request"
        }
        _ => {
            "offer an effect for the driver to perform and handle its outcome as another request"
        }
    };

    Some(guidance)
}

fn machine_method(cx: &LateContext<'_>, item: LocalDefId) -> Option<&'static str> {
    let implementation = cx.tcx.trait_impl_of_assoc(item.to_def_id())?;
    let machine = cx.tcx.impl_trait_ref(implementation).skip_binder().def_id;
    if !machine_contract::is_owner(cx.tcx.crate_name(machine.krate).as_str())
        || !matches!(
            cx.tcx.item_name(machine).as_str(),
            "MultiEffectMachine" | "SingleEffectMachine"
        )
    {
        return None;
    }

    match cx.tcx.item_name(item.to_def_id()).as_str() {
        "handle" => Some("an event handler"),
        "initialize" => Some("machine initialization"),
        _ => None,
    }
}

fn reached(tcx: TyCtxt<'_>, origin: Call, method: LocalDefId) -> Option<(Call, &'static str)> {
    let mut pending = vec![origin];
    let mut visited = HashSet::from([method]);

    while let Some(call) = pending.pop() {
        if let Some(help) = migration(&with_resolve_crate_name!(tcx.def_path_str(call.function))) {
            return Some((call, help));
        }

        if let Some(local) = call.function.as_local()
            && visited.insert(local)
            && let Some(body) = tcx.hir_maybe_body_owned_by(local)
        {
            pending.extend(calls(tcx, body).into_iter().rev());
        }
    }

    None
}

impl<'tcx> LateLintPass<'tcx> for Explicit105NoBlockingInHandler {
    fn check_fn(
        &mut self,
        cx: &LateContext<'tcx>,
        _kind: FnKind<'tcx>,
        _decl: &'tcx FnDecl<'tcx>,
        body: &'tcx Body<'tcx>,
        _span: Span,
        item: LocalDefId,
    ) {
        let Some(method) = machine_method(cx, item) else {
            return;
        };

        for origin in calls(cx.tcx, body) {
            let Some((blocking, help)) = reached(cx.tcx, origin, item) else {
                continue;
            };
            span_lint_hir_and_then(
                cx,
                EXPLICIT105_NO_BLOCKING_IN_HANDLER,
                origin.node,
                origin.span,
                format!("blocking call in {method}"),
                |diagnostic| {
                    if blocking.node != origin.node {
                        diagnostic.span_note(blocking.span, "this helper reaches a blocking operation");
                    }
                    diagnostic.help(format!(
                        "{help}. When the machine needs a reply, record the pending work in its \
                         state and decide how to handle failure, cancellation, and stale replies"
                    ));
                },
            );
        }
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test_example(env!("CARGO_PKG_NAME"), "handlers");
}
