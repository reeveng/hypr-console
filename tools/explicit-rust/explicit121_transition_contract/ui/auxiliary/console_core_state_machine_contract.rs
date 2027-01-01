pub trait SingleEffectMachine {
    type State;
    type Request;
    type Effect;
    fn handle(request: Self::Request) -> Self::Effect;
}
pub trait MultiEffectMachine {
    type State;
    type Request;
    type Effect;
}
