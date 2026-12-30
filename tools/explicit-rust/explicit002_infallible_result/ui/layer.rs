// edition:2024
// aux-build:console_core_effect_layer.rs
extern crate console_core_effect_layer;

pub fn acquire() -> impl console_core_effect_layer::Layer<u8, ()> {
    1_u8
}

fn main() {}
