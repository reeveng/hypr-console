# Read job data before building rows

Supply the job source when constructing the page. Read it on the computed
row worker once per refresh. Only current observations authorize controls.
Use EXPLICIT111 to check the services a request may use.

```rust
use console_program_contract::background_job::{Id, Status};

fn may_start(observed: Result<Status, &'static str>) -> bool {
  matches!(observed, Ok(Status::Idle | Status::Finished { .. }))
}

assert!(!may_start(Err("offline")));
let Ok(id) = Id::from_bits(7);
assert!(!may_start(Ok(Status::Running(Some(id)))));
assert!(may_start(Ok(Status::Idle)));
```

See crates/console-panel-user-interface/src/background_job.rs and
crates/console-application-music/src/card/conversion.rs.
