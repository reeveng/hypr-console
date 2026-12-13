use std::cell::Cell;
use std::sync::atomic::AtomicBool;

type Flag = bool;

struct Job {
    capture_failed: Flag,
    sync_succeeded: Option<bool>,
    verification_passed: Cell<bool>,
    worker_panicked: AtomicBool,
    retry_on_failure: bool,
    enabled: bool,
}

enum Event {
    Transfer { upload_success: Result<bool, std::io::Error> },
    Changed { touched: bool },
}

static SCAN_FAILED: AtomicBool = AtomicBool::new(false);
const TEST_PASSED: bool = true;

fn report(succeeded: bool) {
    let failed = !succeeded;
    let (capture_ok, progress) = (succeeded, 50);
    let result: Result<(), &str> = Err("interrupted");
    let _ignored = (failed, capture_ok, progress);
    if result.is_err() {
        return;
    }
}

fn project(result: Result<(), &str>, exit: std::process::ExitStatus) {
    let committed = result.is_ok();
    let refused = !exit.success();
    let _ignored = (committed, refused);
}

enum Capture {
    Pending,
    Ready(Vec<u8>),
    Failed(std::io::Error),
}

struct Recording {
    capture: Capture,
    failed: Option<std::io::Error>,
}

fn write(result: Result<(), &str>, exit: std::process::ExitStatus) {
    struct Observations {
        last: bool,
        active: bool,
    }

    let mut observation = Observations {
        last: result.is_err(),
        active: true,
    };
    observation.last = exit.success();
    observation.active = !observation.active;
    let (observed, progress) = (result.is_ok(), 50);
    let _ignored = (observed, progress, observation);
    let _ = result.is_ok();
    if exit.success() {}
}

fn prefix() {
    let failed_to_launch = false;
    let use_defaults_on_success = false;
    let _ignored = (failed_to_launch, use_defaults_on_success);
}

fn main() {}
