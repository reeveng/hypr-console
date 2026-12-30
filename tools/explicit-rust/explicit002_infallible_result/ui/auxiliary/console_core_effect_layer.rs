pub trait Layer<Service, Error> {}

impl Layer<u8, ()> for u8 {}
