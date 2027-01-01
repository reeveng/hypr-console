# Release a borrowed handle after failure

Use portable::using when acquisition, use and release borrow one service.
Keep both failures if cleanup also fails. EXPLICIT112 checks blocking cleanup.

```rust
use console_core_effect::portable::{Effect, using, ScopeError};
let program = using(
  |_: &mut u8| Ok(7u8),
  |_| |_: &mut u8| Err::<(), _>("read"),
  |id| move |closed: &mut u8| { *closed = id; Err("close") },
);
let mut closed = 0;
assert_eq!(program.run(&mut closed), Err(ScopeError::UseAndRelease("read", "close")));
assert_eq!(closed, 7);
```

See crates/console-core-effect-hosted/tests/the_layers.rs.
