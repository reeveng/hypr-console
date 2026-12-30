extern crate core;
use core::iter::repeat as steps;
use std::ops::ControlFlow;

fn main() {
    let _ = steps(()).try_fold(0, |n, ()| ControlFlow::Break(n));
    let mut ticks = std::iter::repeat(());
    let _ = Iterator::try_for_each(&mut ticks, |()| Ok::<_, ()>(()));
    for () in steps(()) { break; }
    let _ = steps(()).scan(0, |state, ()| Some(*state));
    let _ = core::iter::repeat_with(|| ()).any(|()| true);

    let _ = steps(()).take(4).fold(0, |n, ()| n + 1);
    let _ = std::iter::repeat_n((), 3).fold(0, |n, ()| n + 1);
    let _ = steps(2).find_map(Some);
    let _ = core::iter::repeat_with(|| 1).find_map(Some);
    let _ = (0..5).try_fold(0, i32::checked_add);
}
