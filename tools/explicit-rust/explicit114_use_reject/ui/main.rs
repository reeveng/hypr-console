struct Audio;

impl Audio {
    fn filter(self, sample: i32) -> i32 {
        sample / 2
    }
}

fn main() {
    let _ = (0..5).filter(|n| *n > 1).count();
    let _ = Some(3).filter(|n| *n > 1);
    let _ = Iterator::filter_map(0..5, Some).count();
    let _ = Option::filter(Some(3), |n| *n > 1);
    let _ = Iterator::filter(0..5, |n| *n > 1).count();
    let _ = Audio.filter(1);
    let _ = (0..5).flat_map(Some).count();
}
