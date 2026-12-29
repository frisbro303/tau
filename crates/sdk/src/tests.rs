use tau_protocol::calls::shell::{JobShown, Watch};
use tau_protocol::{Error, Text, View};

use super::*;

#[derive(Default)]
struct Notes {
    said: Vec<String>,
}

impl App for Notes {
    type Saved = Vec<String>;

    fn manifest() -> Manifest {
        manifest("notes")
    }

    fn init(started: Started<Vec<String>>) -> (Self, Vec<Cmd>) {
        (Notes { said: started.saved.unwrap_or_default() }, vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        if let Msg::Entered { text, .. } = msg {
            self.said.push(text);
            return vec![Cmd::Save];
        }
        vec![]
    }

    fn view(&self) -> View {
        let text = |said: &String| Node::Text(Text { text: said.clone(), ..Text::default() });
        View {
            title: format!("{} notes", self.said.len()),
            blocks: self.said.iter().enumerate().map(|(at, said)| block(at as u64, text(said), false)).collect(),
            ..View::default()
        }
    }

    fn save(&self) -> Option<Vec<String>> {
        (!self.said.is_empty()).then(|| self.said.clone())
    }
}

fn entered(text: &str) -> Msg {
    Msg::Entered { field: "note".into(), text: text.into(), when: tau_protocol::When::Next }
}

fn told(step: &Step) -> Vec<(u64, bool)> {
    step.view.as_ref().unwrap().blocks.iter().map(|shown| (shown.id, shown.node.is_some())).collect()
}

#[test]
fn blocks_are_told_whole_only_when_they_change() {
    let mut runtime = Runtime::<Notes>::default();
    assert_eq!(runtime.name(), "notes");
    let first = runtime.init(Flags { saved: Some(serde_json::json!(["a", "b"])), ..Flags::default() }, 0);
    assert_eq!(told(&first), [(0, true), (1, true)]);
    let more = runtime.update(entered("c"), 0);
    assert_eq!(more.cmds, [Cmd::Save]);
    assert_eq!(told(&more), [(0, false), (1, false), (2, true)], "only the new one's node");
    assert_eq!(more.view.unwrap().title, "3 notes");
    assert_eq!(runtime.save(), Some(serde_json::json!(["a", "b", "c"])));
    let again = runtime.init(Flags { saved: runtime.save(), ..Flags::default() }, 0);
    assert_eq!(told(&again), [(0, true), (1, true), (2, true)], "started anew, all of it");
}

/// An app with as many agents as it's been told to have.
#[derive(Default)]
struct Agents(u32);

impl App for Agents {
    type Saved = ();

    fn manifest() -> Manifest {
        Manifest { uses: vec!["agent.*".into()], ..crate::manifest("agents") }
    }

    fn init(_: Started<()>) -> (Self, Vec<Cmd>) {
        (Agents(1), vec![Cmd::Clock])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Pressed(n) => self.0 = n.parse().unwrap(),
            Msg::Agent(..) => self.0 = 9,
            _ => {}
        }
        vec![]
    }

    fn view(&self) -> View {
        View::default()
    }

    fn agents(&self) -> Vec<tau_protocol::Agent> {
        (0..self.0).map(|id| tau_protocol::Agent { id, setup: tau_protocol::Setup::default() }).collect()
    }
}

#[test]
fn its_agents_are_set_up_first_and_cancelled_when_gone_and_why_one_failed_is_its_error() {
    let mut runtime = Runtime::<Agents>::default();
    let first = runtime.init(Flags::default(), 0).cmds;
    let Cmd::Use { call, command, .. } = &first[0] else { panic!("{first:?}") };
    assert_eq!((command.as_str(), &first[1]), ("agent.setup", &Cmd::Clock), "before what the update asks for");
    let setting = *call;
    let fewer = runtime.update(Msg::Pressed("0".into()), 0).cmds;
    assert!(matches!(&fewer[..], [Cmd::Use { command, input, .. }] if command == "agent.cancel" && input["agent"] == 0), "{fewer:?}");
    assert!(runtime.update(Msg::Pressed("0".into()), 0).cmds.is_empty(), "as they were: nothing");
    runtime.update(Msg::Reply { call: setting, part: tau_protocol::Part::Done(Err("no".into())) }, 0);
    assert_eq!(runtime.app().unwrap().0, 9, "told why, as its agent's error");
}

/// An app that answers `twice` with what `echo` says, twice over, and counts to `n` in steps.
#[derive(Default)]
struct Waits {
    counted: Option<u32>,
    counting: Option<crate::tasks::Task>,
}

impl App for Waits {
    type Saved = ();

    fn manifest() -> Manifest {
        Manifest { uses: vec!["other.*".into()], ..crate::manifest("waits") }
    }

    fn init(_: Started<()>) -> (Self, Vec<Cmd>) {
        (Waits::default(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, .. } if command == "twice" => crate::tasks::answer(call, async move {
                let said = crate::tasks::uses("other.echo", input).await?;
                Ok(serde_json::json!([said, said]))
            }),
            Msg::Pressed(n) => {
                let n: u32 = n.parse().unwrap();
                let counting = async move {
                    let mut counted = 0;
                    while counted < n {
                        counted += 1;
                        crate::tasks::yield_now().await;
                    }
                    counted
                };
                self.counting = Some(crate::tasks::spawn(counting, |app: &mut Waits, counted| {
                    app.counted = Some(counted);
                    vec![Cmd::Save]
                }));
            }
            Msg::Closing => self.counting = None,
            _ => {}
        }
        vec![]
    }

    fn view(&self) -> View {
        View::default()
    }
}

#[test]
fn a_command_answered_later_waits_for_what_it_uses_and_the_app_is_told_none_of_it() {
    let mut runtime = Runtime::<Waits>::default();
    runtime.init(Flags::default(), 0);
    let used = runtime.update(Msg::Used { call: 4, command: "twice".into(), input: serde_json::json!("hi"), caller: 1, given: None }, 0).cmds;
    let [Cmd::Use { call, command, input }] = &used[..] else { panic!("{used:?}") };
    assert_eq!((command.as_str(), input), ("other.echo", &serde_json::json!("hi")));
    let answered = runtime.update(Msg::Reply { call: *call, part: tau_protocol::Part::Done(Ok(serde_json::json!("hi"))) }, 0).cmds;
    assert_eq!(answered, vec![done(4, Ok(serde_json::json!(["hi", "hi"])))]);
}

#[test]
fn a_task_goes_on_in_turns_and_stops_when_its_handle_goes() {
    let mut runtime = Runtime::<Waits>::default();
    runtime.init(Flags::default(), 0);
    let mut cmds = runtime.update(Msg::Pressed("3".into()), 0).cmds;
    let mut turns = 0;
    while let [Cmd::Wake { after: 0, tag }] = &cmds[..] {
        turns += 1;
        cmds = runtime.update(Msg::Woke(tag.clone()), 0).cmds;
    }
    assert_eq!((turns, &cmds[..]), (3, &[Cmd::Save][..]));
    assert_eq!(runtime.app().unwrap().counted, Some(3));
    let cmds = runtime.update(Msg::Pressed("5".into()), 0).cmds;
    let [Cmd::Wake { tag, .. }] = &cmds[..] else { panic!("{cmds:?}") };
    runtime.update(Msg::Closing, 0);
    assert!(runtime.update(Msg::Woke(tag.clone()), 0).cmds.is_empty(), "stopped");
    assert_eq!(runtime.app().unwrap().counted, Some(3));
}

/// An app that keeps what `shell.watch` says as it goes, and wakes a while after it's told.
#[derive(Default)]
struct Streams {
    heard: Vec<Vec<JobShown>>,
    watching: Option<crate::tasks::Task>,
    slept: bool,
}

fn watch(mut stream: crate::tasks::Stream<Watch>) -> crate::tasks::Task {
    let next = async move {
        let part = stream.next_part().await;
        (part, stream)
    };
    crate::tasks::spawn(next, |app: &mut Streams, (part, stream): (Option<Result<Vec<JobShown>, Error>>, crate::tasks::Stream<Watch>)| {
        if let Some(Ok(part)) = part {
            app.heard.push(part);
            app.watching = Some(watch(stream));
        }
        vec![]
    })
}

impl App for Streams {
    type Saved = ();

    fn manifest() -> Manifest {
        Manifest { uses: vec!["shell.*".into()], ..crate::manifest("streams") }
    }

    fn init(_: Started<()>) -> (Self, Vec<Cmd>) {
        let watching = Some(watch(crate::tasks::stream(Watch {})));
        (Streams { watching, ..Streams::default() }, vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Pressed(_) => crate::tasks::spawn(crate::tasks::sleep(500), |app: &mut Streams, ()| {
                app.slept = true;
                vec![]
            })
            .detach(),
            Msg::Closing => self.watching = None,
            _ => {}
        }
        vec![]
    }

    fn view(&self) -> View {
        View::default()
    }
}

#[test]
fn a_stream_is_heard_part_by_part_across_tasks_and_stopped_when_dropped() {
    use tau_protocol::Part;
    let mut runtime = Runtime::<Streams>::default();
    let started = runtime.init(Flags::default(), 0).cmds;
    let [Cmd::Use { call, command, .. }] = &started[..] else { panic!("{started:?}") };
    assert_eq!(command, "shell.watch");
    let job = |id: u64| JobShown { id, command: "sleep 1".into(), ended: None, secs: 0 };
    for n in 0..3 {
        assert!(runtime.update(Msg::Reply { call: *call, part: Part::Data(serde_json::json!([job(n)])) }, 0).cmds.is_empty());
    }
    assert_eq!(runtime.app().unwrap().heard, vec![vec![job(0)], vec![job(1)], vec![job(2)]]);
    assert_eq!(runtime.update(Msg::Closing, 0).cmds, vec![Cmd::Stop(*call)]);
    runtime.update(Msg::Reply { call: *call, part: Part::Data(serde_json::json!([job(3)])) }, 0);
    assert_eq!(runtime.app().unwrap().heard.len(), 3, "no more once it's stopped");
}

#[test]
fn a_sleep_wakes_after_its_while() {
    let mut runtime = Runtime::<Streams>::default();
    runtime.init(Flags::default(), 0);
    let slept = runtime.update(Msg::Pressed("sleep".into()), 0).cmds;
    let [Cmd::Wake { after: 500, tag }] = &slept[..] else { panic!("{slept:?}") };
    assert!(!runtime.app().unwrap().slept);
    runtime.update(Msg::Woke(tag.clone()), 0);
    assert!(runtime.app().unwrap().slept);
}

/// An app that marks its field `text` as it's told, and keeps `notes` in a file.
#[derive(Default)]
struct Marks {
    marks: Option<Vec<tau_protocol::Mark>>,
    notes: String,
}

impl App for Marks {
    type Saved = ();

    fn manifest() -> Manifest {
        Manifest { uses: vec!["files.write".into()], ..crate::manifest("marks") }
    }

    fn init(_: Started<()>) -> (Self, Vec<Cmd>) {
        (Marks::default(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Pressed(what) if what == "gone" => self.marks = None,
            Msg::Pressed(what) => self.marks = Some(vec![tau_protocol::Mark { from: 0, to: what.len(), look: tau_protocol::Look::Hide }]),
            Msg::Typed { text, .. } => {
                self.notes = text;
                return vec![Cmd::Save];
            }
            _ => {}
        }
        vec![]
    }

    fn view(&self) -> View {
        View::default()
    }

    fn marks(&self) -> Vec<(String, Vec<tau_protocol::Mark>)> {
        self.marks.clone().map(|marks| ("text".to_string(), marks)).into_iter().collect()
    }

    fn save_files(&self) -> Vec<(String, String)> {
        vec![("/n.txt".into(), self.notes.clone())]
    }
}

#[test]
fn marks_are_told_as_they_change_and_files_written_as_it_saves() {
    let mut runtime = Runtime::<Marks>::default();
    runtime.init(Flags::default(), 0);
    let marked = |cmds: &[Cmd]| cmds.iter().filter_map(|cmd| if let Cmd::Mark { marks, .. } = cmd { Some(marks.len()) } else { None }).collect::<Vec<_>>();
    assert_eq!(marked(&runtime.update(Msg::Pressed("ab".into()), 0).cmds), vec![1]);
    assert!(marked(&runtime.update(Msg::Pressed("ab".into()), 0).cmds).is_empty(), "unchanged");
    assert_eq!(marked(&runtime.update(Msg::Pressed("gone".into()), 0).cmds), vec![0], "gone, told it has none");
    let typed = |runtime: &mut Runtime<Marks>, text: &str| runtime.update(Msg::Typed { field: "f".into(), text: text.into() }, 0).cmds;
    let writes = |cmds: &[Cmd]| cmds.iter().filter(|cmd| matches!(cmd, Cmd::Use { command, .. } if command == "files.write")).count();
    assert_eq!(writes(&typed(&mut runtime, "a")), 1);
    assert_eq!(writes(&typed(&mut runtime, "a")), 0, "unchanged");
    assert_eq!(writes(&typed(&mut runtime, "b")), 1);
}

#[test]
fn blocking_work_wakes_its_task_from_its_thread_and_is_stopped_with_it() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    static STOPPED: AtomicBool = AtomicBool::new(false);
    #[derive(Default)]
    struct Blocks {
        said: Option<u32>,
        task: Option<crate::tasks::Task>,
    }
    impl App for Blocks {
        type Saved = ();

        fn manifest() -> Manifest {
            crate::manifest("blocks")
        }
        fn init(_: Started<()>) -> (Self, Vec<Cmd>) {
            (Blocks::default(), vec![])
        }
        fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
            match msg {
                Msg::Pressed(what) if what == "spin" => {
                    let work = crate::tasks::blocking(|stop: &AtomicBool| {
                        while !stop.load(Ordering::SeqCst) {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        STOPPED.store(true, Ordering::SeqCst);
                    });
                    self.task = Some(crate::tasks::spawn(work, |_: &mut Blocks, _| vec![]));
                }
                Msg::Pressed(_) => {
                    let work = crate::tasks::blocking(|_: &AtomicBool| 6 * 7);
                    self.task = Some(crate::tasks::spawn(work, |app: &mut Blocks, said: Result<u32, tau_protocol::Error>| {
                        app.said = said.ok();
                        vec![]
                    }));
                }
                Msg::Closing => self.task = None,
                _ => {}
            }
            vec![]
        }
        fn view(&self) -> View {
            View::default()
        }
    }
    let (send, sent) = mpsc::channel();
    let outbox = crate::outbox::Outbox::new(move |cmds| send.send(cmds).unwrap());
    let mut runtime = Runtime::<Blocks>::default();
    crate::outbox::with(&outbox, || runtime.init(Flags::default(), 0));
    assert!(crate::outbox::with(&outbox, || runtime.update(Msg::Pressed("go".into()), 0)).cmds.is_empty());
    let woken = sent.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    let [Cmd::Wake { after: 0, tag }] = &woken[..] else { panic!("{woken:?}") };
    crate::outbox::with(&outbox, || runtime.update(Msg::Woke(tag.clone()), 0));
    assert_eq!(runtime.app().unwrap().said, Some(42));
    crate::outbox::with(&outbox, || runtime.update(Msg::Pressed("spin".into()), 0));
    crate::outbox::with(&outbox, || runtime.update(Msg::Closing, 0));
    let started = std::time::Instant::now();
    while !STOPPED.load(Ordering::SeqCst) && started.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(STOPPED.load(Ordering::SeqCst), "its task dropped, it's told to stop");
}
