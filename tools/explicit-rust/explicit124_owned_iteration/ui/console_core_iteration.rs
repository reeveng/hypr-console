fn main() {
    let _ = std::iter::repeat(()).try_fold(0, |n, ()| Err::<i32, _>(n));
}
