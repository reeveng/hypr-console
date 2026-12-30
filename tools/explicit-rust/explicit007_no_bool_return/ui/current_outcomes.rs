// edition:2024
#![allow(dead_code)]

type Flag = bool;

fn pair() -> (u32, Flag) { (0, false) }
fn nested() -> Result<Option<[Flag; 2]>, ()> { Ok(None) }

enum State {
    Idle,
    Running(u32),
    Failed,
}

fn main() {
    let _ = |count: u32| count > 0;
    let _ = || { return Some(true); };
    let _ = |state: State| match state {
        State::Idle => State::Running(1),
        State::Running(count) => State::Running(count),
        State::Failed => State::Failed,
    };
}
