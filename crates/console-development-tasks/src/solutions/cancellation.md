# Interrupt before releasing resources

A cancellation request starts cleanup. Wait for the exit before reusing
resources. The deterministic driver can interrupt a parked timer.

```rust
use console_core_effect::{Cause, Effect, Exit, Runtime};
use console_core_time::Duration;
let work = Effect::<(), ()>::sleep(Duration::from_secs(30));
let Ok(mut driver) = Runtime::default().test_driver(work, (), 32);
assert_eq!(driver.run_until_idle(), Ok(()));
assert_eq!(driver.interrupt(), Ok(()));
assert!(matches!(driver.exit(), Some(Exit::Failure(Cause::Interrupt))));
```

See crates/console-core-effect-hosted/tests/the_async_runtime.rs.
