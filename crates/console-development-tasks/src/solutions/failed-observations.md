# Keep the last reading across failures

A successful empty observation clears old results. A failed refresh
retains them for display. Check freshness separately before acting.

```rust
use console_core_state_machine::observation::Observation;
let mut jobs = Observation::default();
let Ok(()) = jobs.resolve(Ok("running"));
let Ok(()) = jobs.begin();
let Ok(()) = jobs.resolve(Err("offline"));
assert_eq!(jobs.snapshot(), Ok(Some(&"running")));
assert!(matches!(jobs, Observation::Failed { .. }));
let Ok(()) = jobs.resolve(Ok(""));
assert_eq!(jobs, Observation::Ready(""));
```

See crates/console-core-state-machine-observation/src/observation.rs.
