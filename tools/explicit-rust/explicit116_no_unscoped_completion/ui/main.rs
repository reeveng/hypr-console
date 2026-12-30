#![allow(dead_code)]
struct OperationId(u64);
struct Tagged<T> { id: OperationId, value: T }
enum Request {
    Completed(Result<u32, ()>),
    WorkerFinished { value: u32 },
    Reply { generation: u64, value: u32 },
    ReadCompleted(Tagged<u32>),
    WriteFinished(OperationId, u32),
    Start,
}
struct Owner { pending: Option<u64>, result: u32 }
impl Owner {
    fn complete(&mut self, value: u32) { self.result = value; }
    fn apply_reply(&mut self, _generation: u64, value: u32) { self.result = value; }
    fn handle_reply(&mut self, reply: Tagged<u32>) { self.result = reply.value; }
    fn receive(&mut self, request: Request) {
        match request {
            Request::Reply { generation: _, value } => self.result = value,
            _ => {}
        }
    }
    fn on_complete(&mut self, generation: u64, value: u32) {
        if self.pending == Some(generation) {
            self.pending = None;
            self.result = value;
        }
    }
}
fn main() {}
