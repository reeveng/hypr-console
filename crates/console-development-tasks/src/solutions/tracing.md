# Trace related operations on one runtime clock

Install a nonblocking recorder at startup. Child effects inherit the
enclosing span. Production diagnostics go through console-core-logging.

```rust
use console_core_effect::{Effect, Exit, Runtime};
let (send, events) = std::sync::mpsc::sync_channel(4);
let Ok(runtime) = Runtime::default().with_recorder(move |event| {
  assert!(send.try_send(event).is_ok());
});
let read = Effect::<_, ()>::succeed(1).with_span("read").with_span("request");
assert!(matches!(runtime.run(read, ()), Exit::Success(1)));
let parent = events.try_recv().unwrap();
let child = events.try_recv().unwrap();
assert_eq!(child.span.parent, Some(parent.span.id));
```

See crates/console-device-events-client/src/ipc/watch.rs.
