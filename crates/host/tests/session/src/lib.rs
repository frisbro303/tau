use tau_protocol::{Cmd, Flags, Manifest, Msg, View};
use tau_sdk::App;

struct Session;

impl App for Session {
    fn manifest() -> Manifest {
        tau_sdk::manifest("session")
    }
    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Session, vec![])
    }
    fn update(&mut self, _: Msg, _: u64) -> Vec<Cmd> {
        vec![]
    }
    fn view(&self) -> View {
        View { title: "Session".into(), ..View::default() }
    }
}

tau_sdk::app!(Session);
