pub trait MonotonicClock {
    type Instant;
    fn now(&self) -> Result<Self::Instant, std::convert::Infallible>;
}

pub trait Effect<R> {
    type Value;
    fn run(self, source: &mut R) -> Result<Self::Value, std::convert::Infallible>;
}

pub struct Read;

pub fn monotonic_time() -> Read { Read }

impl<T: MonotonicClock> Effect<&T> for Read {
    type Value = T::Instant;

    fn run(self, clock: &mut &T) -> Result<T::Instant, std::convert::Infallible> {
        clock.now()
    }
}

pub trait ElapsedTime {
    fn time_since_or_zero(self, start: Self) -> std::time::Duration;
}
impl ElapsedTime for std::time::Instant {
    fn time_since_or_zero(self, start: Self) -> std::time::Duration { self.duration_since(start) }
}
