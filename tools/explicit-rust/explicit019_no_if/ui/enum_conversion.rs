// edition:2024

enum Presence {
    Present,
    Missing,
}

impl From<bool> for Presence {
    fn from(present: bool) -> Self {
        match present {
            true => Self::Present,
            false => Self::Missing,
        }
    }
}

impl Presence {
    fn ordinary_decision(present: bool) -> Self {
        //~v EXPLICIT019_NO_IF
        match present {
            true => Self::Present,
            false => Self::Missing,
        }
    }
}

enum Destination {
    Stay,
    Leave,
}

impl From<bool> for Destination {
    fn from(leave: bool) -> Self {
        //~v EXPLICIT019_NO_IF
        match leave {
            true => {
                eprintln!("leaving");
                Self::Leave
            }
            false => Self::Stay,
        }
    }
}

fn route(present: bool) -> Destination {
    //~v EXPLICIT019_NO_IF
    match Presence::from(present) {
        Presence::Present => Destination::Stay,
        Presence::Missing => Destination::Leave,
    }
}

fn route_existing(presence: Presence) -> Destination {
    match presence {
        Presence::Present => Destination::Stay,
        Presence::Missing => Destination::Leave,
    }
}

enum Permission {
    Granted,
    Refused,
}

impl From<bool> for Permission {
    fn from(granted: bool) -> Self {
        match granted {
            true => Self::Granted,
            false => Self::Refused,
        }
    }
}

fn route_shared(granted: bool) -> Destination {
    match Permission::from(granted) {
        Permission::Granted => Destination::Stay,
        Permission::Refused => Destination::Leave,
    }
}

fn permission(granted: bool) -> Permission {
    Permission::from(granted)
}

fn main() {}
