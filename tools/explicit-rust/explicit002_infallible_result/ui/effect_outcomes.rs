// edition:2024
// aux-build:console_core_effect_runtime.rs
// aux-build:console_program_lifetime_exit.rs
extern crate console_core_effect_runtime;
extern crate console_program_lifetime_exit;

mod facade {
    pub use console_core_effect_runtime::Effect;
    pub use console_program_lifetime_exit::Exit;
}

pub fn work() -> facade::Effect<u8, ()> {
    facade::Effect(Ok(7))
}

pub fn acquire() -> console_core_effect_runtime::layer::AsyncLayer<u8, ()> {
    console_core_effect_runtime::layer::AsyncLayer(work())
}

pub fn run(effect: facade::Effect<u8, ()>) -> facade::Exit<u8, ()> {
    match effect.0 {
        Ok(value) => facade::Exit::Success(value),
        Err(error) => facade::Exit::Failure(error),
    }
}

type Task = std::pin::Pin<Box<dyn std::future::Future<Output = facade::Exit<u8, ()>> + Send>>;

pub fn later() -> Task {
    Box::pin(async { run(work()) })
}

type Scoped<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = facade::Exit<u8, ()>> + Send + 'a>>;

pub fn guarded<'a>(task: Scoped<'a>) -> Scoped<'a> {
    task
}

pub fn pending() -> std::task::Poll<facade::Exit<u8, ()>> {
    std::task::Poll::Pending
}

fn main() {
    let _ = run(work());
}
