pub trait SingleEffectMachine {
    type State;
    type Request;
    type Effect;
}
pub trait MultiEffectMachine {
    type State;
    type Request;
    type Effect;
}
