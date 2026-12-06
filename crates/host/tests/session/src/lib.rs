use tau_protocol::{Cmd, Flags, Manifest, Msg, Skill, View};
use tau_sdk::App;

struct Session;

impl App for Session {
    fn manifest() -> Manifest {
        let mut manifest = tau_sdk::manifest("session");
        manifest.skills = vec![Skill { name: "testing".into(), description: "For the tests.".into(), text: "Nothing to do.".into() }];
        manifest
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
