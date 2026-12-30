pub mod clock {
    use std::convert::Infallible;
    use std::time::{Duration, Instant};

    pub struct SystemMonotonicClock;

    impl SystemMonotonicClock {
        pub fn observe() -> Result<Instant, Infallible> {
            unimplemented!()
        }

        pub fn elapsed_since(_start: Instant) -> Result<Duration, Infallible> {
            unimplemented!()
        }
    }
}
