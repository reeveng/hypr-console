// aux-build:console_core_state_machine_contract.rs
extern crate console_core_state_machine_contract;
struct Pending { generation: u64, pending: Option<String> }
struct Worker { reply: Option<std::sync::mpsc::Receiver<u32>> }
struct Flags { running: bool, cancelled: bool }
struct Independent { pending: Option<String>, description: Option<String> }
struct Explicit { running: bool, cancelled: bool }
impl console_core_state_machine_contract::SingleEffectMachine for Explicit {
    type State = Self;
    type Request = ();
    type Effect = ();
}
fn main() {}
