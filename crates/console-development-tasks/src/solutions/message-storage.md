# Supply bounded storage through an effect

Provide `Inline<N>` to borrow text and keep up to N items inside the
message. A larger input returns `Full` before copying any items. Provide
`Owned` when a queued message must outlive its inputs. The provider chooses
the representation for this request. Other allocations in the program
still use Rust's global allocator.

```rust
use console_program_contract::{Executable, message_storage::{command, Full, Inline, Owned}};
use console_core_external_programs::Program;
use console_core_state_machine::portable::Effect;
let program = Executable::External(Program::True);
let words = ["first", "second"];
let borrowed = command(program, &words).provide_service(Inline::<2>).run(&mut ());
assert!(matches!(borrowed, Ok(value) if value.arguments.as_slice() == words));
let request = command(program, &words).provide_service(Inline::<1>);
assert_eq!(request.run(&mut ()), Err(Full));
let Ok(saved) = command(program, &words).provide_service(Owned).run(&mut ());
assert_eq!(saved.arguments, words);
```

See crates/console-program-contract/src/message_storage.rs.
