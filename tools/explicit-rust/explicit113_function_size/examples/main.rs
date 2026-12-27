fn six_parameters(a: u8, b: u8, c: u8, d: u8, e: u8, f: u8) -> u8 {
    a.saturating_add(b)
        .saturating_add(c)
        .saturating_add(d)
        .saturating_add(e)
        .saturating_add(f)
}

fn five_parameters(a: u8, b: u8, c: u8, d: u8, e: u8) -> u8 {
    a.saturating_add(b)
        .saturating_add(c)
        .saturating_add(d)
        .saturating_add(e)
}

struct Counter;

impl Counter {
    fn six_with_receiver(&self, a: u8, b: u8, c: u8, d: u8, e: u8) -> u8 {
        a.saturating_add(b)
            .saturating_add(c)
            .saturating_add(d)
            .saturating_add(e)
    }

    fn five_with_receiver(&self, a: u8, b: u8, c: u8, d: u8) -> u8 {
        a.saturating_add(b).saturating_add(c).saturating_add(d)
    }
}

fn seven_arms(held: u8) -> u8 {
    match held {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 5,
        _ => 6,
    }
}

fn six_complexity(held: u8) -> u8 {
    match held {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        _ => 4,
    }
}

fn asked(first: Result<u8, ()>) -> Result<u8, ()> {
    let a = first?;
    let b = Ok::<u8, ()>(a)?;
    let c = Ok::<u8, ()>(b)?;
    let d = Ok::<u8, ()>(c)?;
    let e = Ok::<u8, ()>(d)?;
    let f = Ok::<u8, ()>(e)?;
    Ok(f)
}

fn both(a: bool, b: bool, c: bool, d: bool, e: bool) -> bool {
    a && b && c && d && e || a || b
}

fn walked(rows: &[u8]) -> u8 {
    let mut sum = 0u8;

    for _ in rows {
        for _ in rows {
            for _ in rows {
                for _ in rows {
                    for _ in rows {
                        for _ in rows {
                            sum = sum.saturating_add(1);
                        }
                    }
                }
            }
        }
    }

    sum
}

fn outer(held: u8) -> u8 {
    fn inner(held: u8) -> u8 {
        match held {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            _ => 6,
        }
    }

    inner(held)
}

fn with_closure(held: u8) -> u8 {
    let choose = |n: u8| match n {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 5,
        _ => 6,
    };

    choose(held)
}

fn from_macro(held: u8) -> bool {
    matches!(held, 0 | 1 | 2 | 3 | 4 | 5 | 6)
}

fn handed(a: bool, b: bool, c: bool, d: bool, e: bool) -> bool {
    assert!(a && b && c && d && e && a && b);
    true
}

fn main() {
    let counter = Counter;
    let _ = (
        six_parameters(1, 2, 3, 4, 5, 6),
        five_parameters(1, 2, 3, 4, 5),
        counter.six_with_receiver(1, 2, 3, 4, 5),
        counter.five_with_receiver(1, 2, 3, 4),
        seven_arms(1),
        six_complexity(1),
        asked(Ok(1)),
        both(true, false, true, false, true),
        walked(&[1, 2]),
        outer(1),
        with_closure(1),
        from_macro(1),
        handed(true, true, true, true, true),
    );
}
