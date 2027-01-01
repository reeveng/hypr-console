# Advance through every intermediate deadline

Use one private test clock to drive a retry or chained sleeps. The last
argument bounds the total polls per command, including intermediate wakes.

```rust
use console_core_effect::{Effect, Exit, Runtime};
use console_core_time::Duration;
let tick = Effect::<(), ()>::sleep(Duration::from_secs(1));
let Ok(mut driver) = Runtime::default().test_driver(tick.clone().zip(tick), (), 32);
assert_eq!(driver.advance_by(Duration::from_secs(2)), Ok(()));
assert!(matches!(driver.exit(), Some(Exit::Success(((), ())))));
```

See crates/console-core-effect-hosted/tests/the_test_driver.rs.
