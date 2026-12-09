use tau_protocol::{Cmd, Color, File, Node, div, size, text};

pub const FIELD: &str = "open";
const SHOWN: usize = 8;

pub struct Opening {
    typed: String,
    listed: Option<(String, Vec<File>)>,
    pick: usize,
    moved: bool,
    failed: Option<String>,
}

impl Opening {
    pub fn start(folder: Option<String>, out: &mut Vec<Cmd>) -> Opening {
        let typed = folder.map_or("~/".into(), |folder| if folder.ends_with('/') { folder } else { format!("{folder}/") });
        out.extend([Cmd::SetField { id: FIELD.into(), text: typed.clone() }, Cmd::FocusField(FIELD.into()), Cmd::List(typed.clone())]);
        Opening { typed, listed: None, pick: 0, moved: false, failed: None }
    }

    fn split(&self) -> (&str, &str) {
        match self.typed.rfind('/') {
            Some(at) => self.typed.split_at(at + 1),
            None => ("", self.typed.as_str()),
        }
    }

    fn matches(&self) -> Vec<&File> {
        let Some((folder, files)) = &self.listed else { return vec![] };
        let (dir, name) = self.split();
        if folder != dir {
            return vec![];
        }
        let name = name.to_lowercase();
        let hidden = name.starts_with('.');
        let mut found: Vec<(u8, &File)> = files
            .iter()
            .filter(|file| hidden || !file.name.starts_with('.'))
            .filter_map(|file| {
                let lower = file.name.to_lowercase();
                if lower == name {
                    Some((0, file))
                } else if lower.starts_with(&name) {
                    Some((1, file))
                } else if lower.contains(&name) {
                    Some((2, file))
                } else {
                    None
                }
            })
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, file)| file).collect()
    }

    pub fn typed(&mut self, typed: String, out: &mut Vec<Cmd>) {
        self.typed = typed;
        (self.pick, self.moved, self.failed) = (0, false, None);
        let dir = self.split().0.to_string();
        if !dir.is_empty() && self.listed.as_ref().is_none_or(|(folder, _)| *folder != dir) {
            out.push(Cmd::List(dir));
        }
    }

    pub fn listed(&mut self, path: String, files: Result<Vec<File>, String>) {
        if path != self.split().0 {
            return;
        }
        match files {
            Ok(files) => (self.listed, self.failed) = (Some((path, files)), None),
            Err(why) => (self.listed, self.failed) = (None, Some(why)),
        }
    }

    pub fn step(&mut self, by: isize) {
        let count = self.matches().len().min(SHOWN);
        if count > 0 {
            self.pick = (self.pick as isize + by).rem_euclid(count as isize) as usize;
            self.moved = true;
        }
    }

    fn fill(&mut self, file: &File, out: &mut Vec<Cmd>) {
        let typed = format!("{}{}{}", self.split().0, file.name, if file.folder { "/" } else { "" });
        out.push(Cmd::SetField { id: FIELD.into(), text: typed.clone() });
        self.typed(typed, out);
    }

    pub fn complete(&mut self, out: &mut Vec<Cmd>) {
        if let Some(file) = self.matches().get(self.pick).map(|file| (*file).clone()) {
            self.fill(&file, out);
        }
    }

    pub fn entered(&mut self, typed: String, out: &mut Vec<Cmd>) -> Option<String> {
        if typed != self.typed {
            self.typed(typed, out);
        }
        let (dir, name) = self.split();
        let matches = self.matches();
        let exact = matches.iter().find(|file| file.name == name);
        let chosen = if self.moved {
            matches.get(self.pick).copied()
        } else if let Some(file) = exact {
            Some(*file)
        } else if name.contains('.') || name.is_empty() {
            None
        } else {
            matches.first().copied()
        };
        match chosen.cloned() {
            Some(file) if file.folder => {
                self.fill(&file, out);
                None
            }
            Some(file) => Some(format!("{dir}{}", file.name)),
            None if name.is_empty() => None,
            None if dir.starts_with('/') || dir.starts_with("~/") => Some(self.typed.clone()),
            None => {
                self.failed = Some("Give the file's path from / or ~/".into());
                None
            }
        }
    }

    pub fn view(&self) -> Node {
        let field = Node::Field { id: FIELD.into(), placeholder: "A file's path…".into() };
        let head = div().row().gap(8).center().child(text("Open").color(Color::Accent)).child(field);
        let mut list = div().gap(2).size(size::SMALL);
        let matches = self.matches();
        for (ix, file) in matches.iter().take(SHOWN).enumerate() {
            let name = if file.folder { format!("{}/", file.name) } else { file.name.clone() };
            let row = div().pad(8, 2).round(4).child(text(name).color(if file.folder { Color::Link } else { Color::Foreground }));
            list = list.child(if ix == self.pick { row.fill(Color::Background) } else { row });
        }
        let note = match &self.failed {
            Some(why) => Some(text(why.clone()).color(Color::Danger)),
            None if matches.len() > SHOWN => Some(text(format!("{} more", matches.len() - SHOWN)).color(Color::Dim)),
            None if matches.is_empty() && !self.split().1.is_empty() => Some(text("↵ makes it").color(Color::Dim)),
            None => None,
        };
        if let Some(note) = note {
            list = list.child(div().pad(8, 2).child(note));
        }
        let keys = text("↑↓ pick · Tab fills in · ↵ opens · Esc closes").size(size::SMALL).color(Color::Dim);
        div().gap(8).pad(12, 8).width(560).fill(Color::Surface).border(Color::Border).round(6).shadow().float(40).child(head).child(list).child(keys).into()
    }
}
