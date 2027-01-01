//! Record resolved platform access and enforce declared package limits.
//!
//! `docs/architecture/` is a map of how the running desktop is connected, and
//! the half of it that is not in `desktop.conf` or a unit file is in the code:
//! which program a crate runs, which pool event group it subscribes to, whether
//! it asks the compositor, opens a socket, or keeps a clock of its own. A
//! search of the text had been answering those, one test at a time -- the
//! pool's own listener test read the tree for a spelling -- and a search sees a
//! spelling, not a call. `use console_compositor::socket::Socket as S` and a
//! word in a string both read wrong to it. The compiler has already resolved
//! every path to its definition by the time a late pass runs, so this asks the
//! compiler.
//!
//! It is a lint because that is the one door into the compiler this tree
//! already keeps open: the suite's nightly, `clippy_utils`, and `cargo dylint`
//! to drive it. The portable check also supplies package host limits through
//! Dylint configuration. The collector writes one file per compiled
//! crate, under the directory `CONSOLE_ARCHITECTURE_FACTS` names, and without
//! that variable it writes nothing at all, so a run that did not ask for the
//! facts is not slowed by them. The file is written at the end of every crate
//! it is handed, empty or not, which is what lets `just map` say it visited
//! every crate: a cached crate is not handed to it, so the file it wrote the
//! last time stands until cargo builds the crate again, the recipe cleans the
//! workspace's own crates only when there are no facts at all, and
//! `console-development-architecture` refuses facts that are missing a target cargo says
//! exists.
//!
//! It is named outside the `explicit*` pattern on purpose, so `cargo dylint
//! --all` and the gate never load it.
//!
//! What a fact means is decided here and nowhere else: the definitions below
//! are the vocabulary, and the reader of the facts sees `runs Hyprctl` rather
//! than a path it would have to know how to spell. Effects are usually
//! recorded when a call crosses into another crate. The Linux adapter also
//! records subscription calls because its runtime shares a crate with the
//! event client.
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
#[path = "../../shared/host.rs"]
mod host;
#[path = "../../shared/platform_contract.rs"]
mod platform_contract;

extern crate rustc_hir;
extern crate rustc_middle;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::path::PathBuf;

use clippy_utils::visitors::for_each_expr;
use rustc_hir::def::{CtorKind, DefKind, Res};
use rustc_hir::def_id::{DefId, LOCAL_CRATE};
use rustc_hir::{HirId, Mod, Path};
use rustc_hir::{Arm, Expr, ExprKind, PatExprKind, PatKind, QPath};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::print::with_no_trimmed_paths;

dylint_linting::impl_late_lint! {
    /// Records architecture and host access facts for `just map`.
    pub ARCHITECTURE_FACTS,
    Deny,
    "host operation outside the service limit for this package",
    ArchitectureFacts::default()
}

const WHERE: &str = "CONSOLE_ARCHITECTURE_FACTS";

#[derive(Default)]
pub struct ArchitectureFacts {
    facts: BTreeSet<(&'static str, String)>,
    allowed: Option<BTreeSet<String>>,
    source_helpers: BTreeMap<String, BTreeSet<String>>,
    worker_factories: BTreeSet<String>,
}

type Limits = BTreeMap<String, [BTreeSet<String>; 2]>;

fn allowed_services(mut limits: Limits, package: &str, test: bool) -> Option<BTreeSet<String>> {
    let [mut base, extra] = limits.remove(package)?;
    if test {
        base.extend(extra);
    }
    Some(base)
}

enum Class {
    Runs,
    Starts,
    Subscribes,
    SubscribesTo(&'static str),
    Asks,
    Socket,
    SocketEvents,
    Connects,
    Binds,
    Timer(&'static str),
}

const ASKING: [&str; 13] = [
    "ask_recorded",
    "query",
    "query_at",
    "query_with",
    "request",
    "request_with",
    "dispatch_at",
    "switch_layout",
    "switch_layout_with",
    "set_layouts",
    "set_layouts_with",
    "asked",
    "asked_at",
];

fn classify(krate: &str, path: &str) -> Option<Class> {
    let two = tail(path, 2);
    let last = tail(path, 1);

    match (krate, two.as_str()) {
        ("console_program_executables", _) if two.starts_with("Program::") => Some(Class::Runs),
        ("console_program_executables", _) if two.starts_with("InternalProgram::") => Some(Class::Starts),
        ("console_operating_system_linux_events", "subscription::connect" | "subscription::connect_at" | "subscription::connect_with" | "subscription::connect_to" | "Subscriber::subscribe" | "Subscriptions::subscribe")
        | ("console_device_events_client", "again::about" | "again::about_with" | "again::subscribe") => Some(Class::Subscribes),
        ("console_device_events_client", "again::layers" | "again::layers_with") => Some(Class::SubscribesTo("Compositor")),
        ("console_panel_user_interface", "Page::with_subscription") => Some(Class::Subscribes),
        ("console_program_contract", "Subscription::EventGroup") => Some(Class::Subscribes),
        ("console_program_contract", "Subscription::Timer" | "Timer::new") => Some(Class::Timer("contract")),
        ("console_compositor", "Socket::Events" | "Socket::Requests") => Some(Class::Socket),
        ("console_compositor", "Action::dispatch") => Some(Class::Asks),
        ("console_compositor", _) if ASKING.contains(&last.as_str()) => Some(Class::Asks),
        ("console_device_visibility", "console_device_visibility::events") => Some(Class::SocketEvents),
        ("std", "UnixStream::connect" | "UnixStream::connect_addr" | "UnixDatagram::connect") => Some(Class::Connects),
        ("std", "UnixListener::bind" | "UnixListener::bind_addr" | "UnixDatagram::bind") => Some(Class::Binds),
        ("console_application_status_bar", "watch::tick") => Some(Class::Timer("status-refresh")),
        ("std", "Receiver::recv_timeout") => Some(Class::Timer("recv_timeout")),
        ("std", "Instant::checked_add") => Some(Class::Timer("deadline")),
        ("glib", _) if last.starts_with("timeout_add") => Some(Class::Timer("glib")),
        _ => None,
    }
}

// A generic type's own method spells its parameters as a segment of the path
// -- `Receiver::<T>::recv_timeout` -- which is not a name anyone asks for.
fn tail(path: &str, count: usize) -> String {
    let parts: Vec<&str> = path.split("::").reject(|part| part.starts_with('<')).collect();
    let from = parts.len().within_limits_subtract(count);

    parts[from..].join("::")
}

fn path_of(cx: &LateContext<'_>, id: DefId) -> String {
    with_no_trimmed_paths!(cx.tcx.def_path_str(id))
}

fn is_event_group(cx: &LateContext<'_>, variant: DefId) -> bool {
    cx.tcx.crate_name(variant.krate).as_str() == "console_program_contract"
        && cx.tcx.item_name(cx.tcx.parent(variant)).as_str() == "EventGroup"
}

// A tuple variant's constructor is a definition of its own under the variant,
// so the variant above it is what carries the name.
fn variant_of(cx: &LateContext<'_>, res: Res) -> Option<(DefId, CtorKind)> {
    match res {
        Res::Def(DefKind::Ctor(_, kind), id) => Some((cx.tcx.parent(id), kind)),
        _ => None,
    }
}

fn event_group_named(cx: &LateContext<'_>, expr: &Expr<'_>) -> Option<String> {
    let res = match expr.kind {
        ExprKind::Path(ref qpath) => cx.qpath_res(qpath, expr.hir_id),
        _ => return None,
    };
    let (variant, _) = variant_of(cx, res)?;

    match variant.krate != LOCAL_CRATE && is_event_group(cx, variant) {
        true => Some(cx.tcx.item_name(variant).to_string()),
        false => None,
    }
}

// The event groups a listen names where it names them literally:
// `&[EventGroup::Sound]`, `EventGroup::Path(folder)`. An event group handed in
// as a variable is `*`, and the reader of the facts widens it to every event
// group the same crate names.
fn event_groups_in<'tcx>(cx: &LateContext<'tcx>, given: &[&'tcx Expr<'tcx>]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();

    for one in given {
        let _ = for_each_expr(cx, *one, |inner| {
            if let Some(event_group) = event_group_named(cx, inner) {
                found.insert(event_group);
            }

            ControlFlow::<()>::Continue(())
        });
    }

    if found.is_empty() {
        found.insert("*".to_string());
    }

    found
}

impl ArchitectureFacts {
    // Calls alone miss types in signatures and imports through hosted facades.
    // Ask rustc for the defining crate, including renamed and glob imports.
    fn record_platform_path(&mut self, cx: &LateContext<'_>, id: DefId) {
        if id.is_local() || is_left_out(cx) {
            return;
        }

        let krate = cx.tcx.crate_name(id.krate);
        let name = krate.as_str();
        if name == "rustix" || name == "console_operating_system_linux_wayland" || name.starts_with("wayland_") {
            let path = path_of(cx, id);
            let origin = if path.split("::").next() == Some(name) {
                path
            } else {
                format!("{name} via {path}")
            };
            self.said("host-access", format!("platform {origin}"));
        }
    }

    fn record_host_access(&mut self, cx: &LateContext<'_>, id: DefId, expr: &Expr<'_>) {
        let krate = cx.tcx.crate_name(id.krate);
        if !matches!(krate.as_str(), "std" | "rustix" | "libc") {
            return;
        }

        let path = path_of(cx, id);
        let Some(access) = host::operation(krate.as_str(), &path) else { return };
        let (capability, _) = access;
        self.said("host-access", format!("{capability} {path}"));

        if let Some(required) = self.excluded(access) {
            clippy_utils::diagnostics::span_lint(
                cx, ARCHITECTURE_FACTS, expr.span,
                format!("package host-services excludes `{required}` required by `{path}`"),
            );
        }
    }

    fn excluded(&self, access: host::Access) -> Option<&'static str> {
        let limit = self.allowed.as_ref()?;
        // The portability collector also records filesystem builders and raw
        // platform APIs that have no finer operation summary.
        let required = match access {
            (_, Some(service)) => service,
            ("filesystem", None) => "FileSystem",
            (_, None) => "System",
        };
        (!limit.contains(required)).then_some(required)
    }

    fn record<'tcx>(&mut self, cx: &LateContext<'tcx>, id: DefId, given: &[&'tcx Expr<'tcx>]) {
        let krate = cx.tcx.crate_name(id.krate).to_string();
        let path = path_of(cx, id);
        let class = classify(&krate, &path);

        if id.krate == LOCAL_CRATE {
            return;
        }

        let last = tail(&path, 1);
        let variant = matches!(cx.tcx.def_kind(id), DefKind::Variant);

        // A program is the variant; `Program::command` is the same program
        // asked for its spelling, and was already written where it was named.
        match class {
            Some(Class::Runs) if variant => self.said("runs", last),
            Some(Class::Starts) if variant => self.said("starts", last),
            Some(Class::Runs | Class::Starts) => {}
            Some(Class::Subscribes) => {
                for event_group in event_groups_in(cx, given) {
                    self.said("subscribes", event_group);
                }
            }
            Some(Class::SubscribesTo(event_group)) => self.said("subscribes", event_group.to_string()),
            Some(Class::Asks) => self.said("asks", "compositor".to_string()),
            Some(Class::Socket) => self.said("socket", last),
            Some(Class::SocketEvents) => self.said("socket", "Events".to_string()),
            Some(Class::Connects) => self.said("connects", "unix".to_string()),
            Some(Class::Binds) => self.said("binds", "unix".to_string()),
            Some(Class::Timer(how)) => self.said("timer", how.to_string()),
            None => {}
        }
    }

    fn said(&mut self, kind: &'static str, what: String) {
        self.facts.insert((kind, what));
    }
}

fn is_left_out(cx: &LateContext<'_>) -> bool {
    cx.sess().opts.test || cx.tcx.crate_name(LOCAL_CRATE).as_str() == "build_script_build"
}

fn in_function(cx: &LateContext<'_>, arm: &Arm<'_>) -> String {
    let owner = cx.tcx.hir_enclosing_body_owner(arm.hir_id);

    path_of(cx, owner.to_def_id())
}

fn pattern_path<'a>(pattern: &'a rustc_hir::Pat<'a>) -> Option<(&'a QPath<'a>, rustc_hir::HirId)> {
    match pattern.kind {
        PatKind::TupleStruct(ref qpath, ..) => Some((qpath, pattern.hir_id)),
        PatKind::Expr(expr) => match expr.kind {
            PatExprKind::Path(ref qpath) => Some((qpath, expr.hir_id)),
            _ => None,
        },
        _ => None,
    }
}

impl<'tcx> LateLintPass<'tcx> for ArchitectureFacts {
    fn check_crate(&mut self, cx: &LateContext<'tcx>) {
        if let Ok(package) = std::env::var("CARGO_PKG_NAME") {
            let limits = dylint_linting::config_or_default::<Limits>("host-services");
            self.allowed = allowed_services(limits, &package, cx.sess().opts.test);
        }
    }

    fn check_path(&mut self, cx: &LateContext<'tcx>, path: &Path<'tcx>, site: HirId) {
        if let Some(id) = path.res.opt_def_id() {
            self.record_platform_path(cx, id);
            if platform_contract::signature(cx, path, site) == Some(platform_contract::Platform::Rustix) {
                clippy_utils::diagnostics::span_lint(
                    cx, ARCHITECTURE_FACTS, path.span,
                    "public contracts must expose platform-independent types. Keep Rustix types private",
                );
            }
        }
    }

    fn check_mod(&mut self, cx: &LateContext<'tcx>, _: &'tcx Mod<'tcx>, module: HirId) {
        // Resolve exports after glob expansion. The glob's source can itself
        // be an ordinary module that re-exports a native definition.
        for child in cx.tcx.module_children_local(module.owner.def_id) {
            if child.vis.is_public() && let Some(id) = child.res.opt_def_id() {
                self.record_platform_path(cx, id);
                if platform_contract::reexport(cx, module, child) == Some(platform_contract::Platform::Rustix)
                {
                    clippy_utils::diagnostics::span_lint(
                        cx, ARCHITECTURE_FACTS, child.ident.span,
                        "keep Rustix re-exports private to the platform implementation",
                    );
                }
            }
        }
    }

    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        if is_left_out(cx) && self.allowed.is_none() {
            return;
        }

        let expanded = expr.span.from_expansion();
        match expr.kind {
            ExprKind::Call(called, arguments) if !expanded => {
                let ExprKind::Path(ref qpath) = called.kind else {
                    return;
                };
                let given: Vec<&'tcx Expr<'tcx>> = arguments.iter().collect();

                match cx.qpath_res(qpath, called.hir_id) {
                    Res::Def(DefKind::Fn | DefKind::AssocFn, id) => self.record(cx, id, &given),
                    Res::Def(DefKind::Ctor(_, CtorKind::Fn), id) => self.record(cx, cx.tcx.parent(id), &given),
                    _ => {}
                }
            }
            ExprKind::MethodCall(_, receiver, arguments, _) => {
                let Some(id) = cx.typeck_results().type_dependent_def_id(expr.hir_id) else {
                    return;
                };

                self.record_host_access(cx, id, expr);
                if expanded {
                    return;
                }

                let given: Vec<&'tcx Expr<'tcx>> = std::iter::once(receiver).chain(arguments.iter()).collect();

                self.record(cx, id, &given);
            }
            ExprKind::Path(ref qpath) => {
                let res = cx.qpath_res(qpath, expr.hir_id);

                if let Res::Def(DefKind::Fn | DefKind::AssocFn, id) = res {
                    self.record_host_access(cx, id, expr);
                }
                if expanded {
                    return;
                }

                if let Some(event_group) = event_group_named(cx, expr) {
                    self.said("names", event_group);
                }

                if let Some((variant, _)) = variant_of(cx, res) {
                    if cx.tcx.crate_name(LOCAL_CRATE).as_str() == "console_device_events_service"
                        && tail(&path_of(cx, variant), 2) == "Subscribed::Worker"
                    {
                        let owner = cx.tcx.hir_enclosing_body_owner(expr.hir_id);
                        self.worker_factories.insert(path_of(cx, owner.to_def_id()));
                    }
                    self.record(cx, variant, &[]);
                }
            }
            _ => {}
        }
    }

    // The entry match defines the groups. Follow individual arms in the
    // monitor and bus dispatchers to avoid crediting a whole fallback arm
    // with a worker that only one of its groups starts.
    fn check_arm(&mut self, cx: &LateContext<'tcx>, arm: &'tcx Arm<'tcx>) {
        if is_left_out(cx) || cx.tcx.crate_name(LOCAL_CRATE).as_str() != "console_device_events_service" {
            return;
        }
        let owner = tail(&in_function(cx, arm), 2);
        let entry = owner == "sources::hold_with";
        if !entry && !matches!(owner.as_str(), "sources::hold_monitor" | "sources::hold_bus") {
            return;
        }

        let patterns = match arm.pat.kind {
            PatKind::Or(alternatives) => alternatives,
            _ => std::slice::from_ref(arm.pat),
        };
        for pattern in patterns {
            let Some((qpath, id)) = pattern_path(pattern) else { continue };
            let Some((variant, _)) = variant_of(cx, cx.qpath_res(qpath, id)) else { continue };
            if !is_event_group(cx, variant) {
                continue;
            }

            let group = cx.tcx.item_name(variant).to_string();
            if entry {
                self.said("handles", group.clone());
            }
            if patterns.len() != 1 {
                continue;
            }

            let source = for_each_expr(cx, arm.body, |inner| {
                if owner == "sources::hold_bus"
                    && let ExprKind::MethodCall(method, ..) = inner.kind
                    && method.ident.name.as_str() == "hold"
                {
                    return ControlFlow::Break(());
                }
                let ExprKind::Path(ref path) = inner.kind else {
                    return ControlFlow::Continue(());
                };
                let resolved = cx.qpath_res(path, inner.hir_id);
                if let Res::Def(DefKind::Fn, helper) = resolved && helper.is_local() {
                    let name = path_of(cx, helper);
                    if owner == "sources::hold_bus" && tail(&name, 1) == "hold" {
                        return ControlFlow::Break(());
                    }
                    self.source_helpers.entry(name).or_default().insert(group.clone());
                }
                match variant_of(cx, resolved) {
                    Some((said, _)) if matches!(
                        tail(&path_of(cx, said), 2).as_str(),
                        "Subscribed::Desktop" | "Subscribed::Worker" | "Subscribed::Hardware"
                    ) => ControlFlow::Break(()),
                    _ => ControlFlow::Continue(()),
                }
            });
            if source.is_some() {
                self.said("sources", group);
            }
        }
    }

    fn check_crate_post(&mut self, cx: &LateContext<'tcx>) {
        if is_left_out(cx) {
            return;
        }

        let Some(into) = std::env::var_os(WHERE).map(PathBuf::from) else {
            return;
        };
        let package = std::env::var("CARGO_PKG_NAME").unwrap_or_else(|_| cx.tcx.crate_name(LOCAL_CRATE).to_string());
        let target = std::env::var("CARGO_BIN_NAME").unwrap_or_else(|_| "lib".to_string());

        for name in &self.worker_factories {
            if let Some(groups) = self.source_helpers.get(name) {
                self.facts.extend(groups.iter().cloned().map(|group| ("sources", group)));
            }
        }

        self.said("builds", cx.tcx.crate_name(LOCAL_CRATE).to_string());

        for &number in cx.tcx.crates(()) {
            let name = cx.tcx.crate_name(number).to_string();

            if name.starts_with("console_") {
                if cx.tcx.extern_crate(number).is_some_and(|crate_| crate_.is_direct()) {
                    self.said("direct-link", name.clone());
                }

                self.said("links", name);
            }
        }

        let mut written = String::new();

        for (kind, what) in &self.facts {
            written.push_str(&format!(
                "{{\"package\":\"{package}\",\"target\":\"{target}\",\"kind\":\"{kind}\",\"what\":\"{what}\"}}\n"
            ));
        }

        let _ = std::fs::create_dir_all(&into);
        let file = into.join(format!("{package}.{target}.jsonl"));
        let beside = into.join(format!(".{package}.{target}.jsonl.part"));

        if std::fs::write(&beside, written).is_ok() {
            let _ = std::fs::rename(&beside, &file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_calls_are_charged_at_their_resolved_definition() {
        let pass = ArchitectureFacts {
            allowed: Some(BTreeSet::from(["Clock".into()])),
            ..Default::default()
        };
        for (krate, path, exclusion) in [
            ("std", "std::time::SystemTime::now", None),
            ("std", "std::fs::read", Some("FileSystem")),
            ("std", "std::net::TcpStream::connect", Some("Network")),
            ("libc", "libc::syscall", Some("System")),
        ] {
            let access = host::operation(krate, path).expect("known host access");
            assert_eq!(pass.excluded(access), exclusion);
        }
    }

    #[test]
    fn test_permissions_extend_only_the_declaring_package() {
        let limits = Limits::from([
            ("pure".into(), [BTreeSet::new(), BTreeSet::new()]),
            ("adapter".into(), [BTreeSet::from(["Clock".into()]), BTreeSet::from(["FileSystem".into()])]),
        ]);

        assert_eq!(allowed_services(limits.clone(), "other", true), None);
        assert_eq!(allowed_services(limits.clone(), "pure", false), Some(BTreeSet::new()));
        assert_eq!(allowed_services(limits.clone(), "adapter", false), Some(BTreeSet::from(["Clock".into()])));
        assert_eq!(allowed_services(limits, "adapter", true), Some(BTreeSet::from(["Clock".into(), "FileSystem".into()])));
    }
}
