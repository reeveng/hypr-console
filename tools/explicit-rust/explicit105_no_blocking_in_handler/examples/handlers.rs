use std::sync::Mutex;
use std::sync::mpsc::Receiver;
use std::thread::sleep as wait;
use std::time::Duration;

use console_core_concurrency_actors::{Actor, Completions};
use console_core_state_machine::{EffectCollector, Never, SingleEffectMachine, SingleTransition};

const WAIT: Duration = Duration::from_millis(1);

pub struct Service;

pub struct Request {
    events: Receiver<()>,
    actor: Actor<Service>,
    completions: Completions<u32, ()>,
}

impl console_core_state_machine::MultiEffectMachine for Service {
    type Input = ();
    type State = ();
    type Request = Box<Request>;
    type Effect = Never;

    fn initialize(_: &(), _: Option<()>, _: &mut impl EffectCollector<Never>) -> Result<(), Never> {
        startup();
        Ok(())
    }

    fn handle(_: (), mut request: Self::Request, _: &mut impl EffectCollector<Never>) -> Result<(), Never> {
        wait(WAIT);
        let _ = request.events.recv_timeout(WAIT);
        let _ = Receiver::recv_timeout(&request.events, WAIT);
        let _ = request.events.try_recv();
        let mutex = Mutex::new(());
        let _guard = mutex.lock();
        let _ = request.actor.get();
        let _ = request.completions.recv_timeout(WAIT);
        let _ = request.completions.try_recv();
        let _deferred = || wait(WAIT);
        query();
        let _deferred_helper = || startup();

        Ok(())
    }
}

fn startup() {
    read(0);
}

fn read(retry: u8) {
    if retry > 0 {
        read(retry - 1);
    }
    let _ = std::fs::read_to_string("settings");
}

fn query() {
    let _ = std::process::Command::new("example").output();
}

impl Service {
    pub fn handle(events: &Receiver<()>) {
        let _ = events.recv_timeout(WAIT);
    }
}

fn main() {}

pub struct Inline;

impl SingleEffectMachine for Inline {
    type Input = ();
    type State = ();
    type Request = ();
    type Effect = Never;

    fn initialize(_: &(), _: Option<()>) -> Result<SingleTransition<(), Never>, Never> {
        Ok(SingleTransition { state: (), effect: None })
    }

    fn handle(_: (), _: ()) -> Result<SingleTransition<(), Never>, Never> {
        wait(WAIT);
        Ok(SingleTransition { state: (), effect: None })
    }
}

use console_operating_system_atomic_writes::LocalFiles;
use console_core_concurrency::Worker;
use console_core_synchronization::nonpoison;

pub struct Background;

impl SingleEffectMachine for Background {
    type Input = ();
    type State = ();
    type Request = Worker;
    type Effect = Never;

    fn initialize(_: &(), _: Option<()>) -> Result<SingleTransition<(), Never>, Never> {
        Ok(SingleTransition { state: (), effect: None })
    }

    fn handle(_: (), worker: Worker) -> Result<SingleTransition<(), Never>, Never> {
        let lock = nonpoison::Mutex::new(());
        drop(lock.try_lock());
        drop(lock.lock());
        let _ = worker.state();
        let _ = worker.join();
        let _ = LocalFiles::run(|_: &mut LocalFiles| Ok::<(), ()>(()));
        let _ = std::fs::OpenOptions::new().read(true).open("settings");
        Ok(SingleTransition { state: (), effect: None })
    }
}
