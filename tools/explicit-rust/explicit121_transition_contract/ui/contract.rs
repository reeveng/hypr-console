// aux-build:console_core_state_machine_contract.rs
extern crate console_core_state_machine_contract;
use console_core_state_machine_contract::{SingleEffectMachine, MultiEffectMachine};
enum Request { Begin, Cancel }
enum Work { Start, Refund }
struct Owner;
/// Owner = slot
/// Lifetime = 2 turns
/// Cost = 1 reservation
/// Failure = release the reservation
/// Recovery = start empty
/// Late events = ignore retired tickets
/// Authorize Initialize by supervisor -> none
/// Authorize Begin by caller -> Start
/// Authorize Cancel by holder -> Refund
impl SingleEffectMachine for Owner {
    type State = Self;
    type Request = Request;
    type Effect = Work;
    fn handle(request: Request) -> Work {
        match request {
            Request::Begin => Work::Refund,
            Request::Cancel => Work::Refund,
        }
    }
}
/// Lifetime = 0 turns
/// Cost = unlimited
/// Authorize Initialize by supervisor -> none
/// Authorize Begin by caller -> Start, Write
impl MultiEffectMachine for Owner {
    type State = Self;
    type Request = Request;
    type Effect = Work;
}
fn main() {}

struct Restricted;
/// Owner = slot
/// Lifetime = 1 turn
/// Cost = 1 reservation
/// Failure = keep the slot
/// Recovery = start empty
/// Late events = ignore retired tickets
/// Authorize Initialize by supervisor -> none
/// Authorize Begin by caller -> Start
/// Authorize Cancel by holder -> none
/// Forbid Refund
impl SingleEffectMachine for Restricted {
    type State = Self;
    type Request = Request;
    type Effect = Work;
    fn handle(_: Request) -> Work {
        Work::Refund
    }
}
/// Owner = slot
/// Lifetime = 1 turn
/// Cost = 1 reservation
/// Failure = keep the slot
/// Recovery = start empty
/// Late events = ignore retired tickets
/// Authorize Initialize by supervisor -> none
/// Authorize Begin by caller -> Start
/// Authorize Cancel by holder -> Refund
/// Forbid Refund
impl MultiEffectMachine for Restricted {
    type State = Self;
    type Request = Request;
    type Effect = Work;
}
