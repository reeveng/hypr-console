pub enum Exit<Value, Error> {
    Success(Value),
    Failure(Error),
}
