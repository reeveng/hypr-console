#[path = "../src/userspace/scheduled/terminal/lifecycle.rs"]
mod lifecycle;

use lifecycle::{
  Command::{Fault, Input, Logout, Stream},
  Launch,
  Plan::{Busy, Cancel, Empty, Resume, Start},
  Wait::{Key, Space},
};

#[test]
fn commands_never_replace_a_parked_child() {
  for (waiting, plans) in [
    (
      None,
      [
        Start(Launch::Input),
        Start(Launch::Stream),
        Start(Launch::Fault),
        Empty,
      ],
    ),
    (Some(Key(37)), [Resume(37), Cancel, Busy, Cancel]),
    (Some(Space), [Busy, Cancel, Busy, Cancel]),
  ] {
    for (command, plan) in [Input, Stream, Fault, Logout].into_iter().zip(plans) {
      assert_eq!(command.plan(waiting), Ok(plan));
    }
  }
}
