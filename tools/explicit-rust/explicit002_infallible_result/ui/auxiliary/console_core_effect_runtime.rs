pub struct Effect<Value, Error>(pub Result<Value, Error>);

pub mod layer {
    pub struct AsyncLayer<Value, Error>(pub super::Effect<Value, Error>);
}
