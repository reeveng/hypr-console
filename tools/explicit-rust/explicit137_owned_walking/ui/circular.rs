struct Custom;
impl Custom {
    fn len(&self) -> usize { 8 }
}

fn navigate(plan: &[u8], other: &[u8], position: usize, queue: Vec<u8>) {
    let count = queue.len();
    let _ = (position + 1) % plan.len();
    let _ = (position + plan.len() - 1) % plan.len();
    let _ = position.wrapping_add(1).checked_rem(count);
    let _ = usize::rem_euclid(position + 1, queue.len());
    let _ = plan.get(position % plan.len());
    let _ = queue[position % count];
    let _ = position.checked_rem(plan.len()).and_then(|at| plan.get(at));

    let _ = position % plan.len() == 0;
    let _ = (position + 1) % Custom.len();
    let _ = (position + 1) % "text".len();
    let _ = other.get(position % plan.len());
    let _ = position.checked_rem(plan.len()).and_then(|at| other.get(at));
    let _ = position.checked_rem(plan.len()).and_then(|_| plan.get(position));
    let _ = (position + 1) % 4;
}

const fn next(plan: &[u8], position: usize) -> usize {
    (position + 1) % plan.len()
}

fn main() {
    navigate(&[1, 2], &[0], next(&[0], 0), vec![3]);
}
