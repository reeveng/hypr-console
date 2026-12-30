// edition:2024

#![allow(dead_code)]

enum Download {
    Pending,
    Ready(Vec<u8>),
    Failed(std::io::Error),
}

fn received(download: Download) -> Result<Option<Vec<u8>>, std::io::Error> {
    match download {
        Download::Pending => Ok(None),
        Download::Ready(bytes) => Ok(Some(bytes)),
        Download::Failed(error) => Err(error),
    }
}

fn discarded(result: Result<u8, ()>, left: u8, right: u8) {
    let _ = result.is_ok();
    let _ = Result::is_err(&result);
    let _ = left == right;
    let _ = left != right;
    let _ = left < right;
    let _ = left <= right;
    let _ = left > right;
    let _ = left >= right;
    let _ = PartialEq::eq(&left, &right);
    let _ = left.lt(&right);
}

fn main() {}

enum State { Idle, Busy }
enum Event { Start, Stop }

fn incomplete(state: State, event: Event) -> State {
    let _ = matches!(state, State::Idle);
    match (state, event) {
        (State::Idle, Event::Start) => State::Busy,
        (_, Event::Stop) => State::Idle,
        _ => State::Busy,
    }
}

fn transition(state: State, event: Event) -> State {
    match (state, event) {
        (State::Idle, Event::Start) | (State::Busy, Event::Start) => State::Busy,
        (State::Busy, Event::Stop) | (State::Idle, Event::Stop) => State::Idle,
    }
}
