fn main() {
    let _ = std::sync::PoisonError::<u32>::into_inner;
}
