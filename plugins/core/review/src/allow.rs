use serde_json::Value;

const COMMANDS: [&str; 27] = [
    "git", "ls", "rg", "grep", "cat", "head", "tail", "wc", "find", "sed", "sort", "uniq", "cut", "tree", "diff", "nl", "file", "pwd", "cd", "echo",
    "tr", "basename", "dirname", "stat", "du", "true", "jq",
];

const GIT: [&str; 18] = [
    "diff", "log", "show", "status", "blame", "ls-files", "ls-tree", "rev-parse", "merge-base", "branch", "grep", "cat-file", "shortlog", "describe",
    "rev-list", "name-rev", "show-ref", "stash",
];

pub fn allowed(name: &str, input: &str) -> Result<(), String> {
    let input: Value = serde_json::from_str(input).unwrap_or_default();
    match name {
        "read" => Ok(()),
        "bash" if input["background"] == true => Err("the guide runs nothing in the background".into()),
        "bash" => {
            let command = input["command"].as_str().unwrap_or_default();
            if reads_only(command) {
                Ok(())
            } else {
                Err("the guide only reads: git's reading commands, rg, ls, cat, sed -n, head, find and the like, with no redirects".into())
            }
        }
        _ => Err(format!("the guide only reads code: `{name}` isn't for it")),
    }
}

pub fn reads_only(command: &str) -> bool {
    if ["`", "$(", "<(", ">(", "\\\n"].iter().any(|bad| command.contains(bad)) {
        return false;
    }
    let cleaned = command.replace("2>&1", " ").replace("2>/dev/null", " ").replace("2> /dev/null", " ");
    if cleaned.contains('>') {
        return false;
    }
    cleaned.split(['&', '|', ';', '\n']).map(str::trim).filter(|part| !part.is_empty()).all(segment)
}

fn segment(part: &str) -> bool {
    let words: Vec<&str> = part.split_whitespace().collect();
    let Some(&first) = words.first() else { return true };
    if !COMMANDS.contains(&first) {
        return false;
    }
    match first {
        "sed" => sed(&words[1..]),
        "find" => !words.iter().any(|word| ["-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprintf", "-fls"].contains(word)),
        "rg" => !words.iter().any(|word| word.starts_with("--pre")),
        "git" => git(&words[1..]),
        _ => true,
    }
}

fn sed(words: &[&str]) -> bool {
    let (flags, rest): (Vec<&str>, Vec<&str>) = words.iter().partition(|word| word.starts_with('-'));
    let printing = |script: &str| !script.is_empty() && script.ends_with(['p', '\'', '"']) && script.chars().all(|c| c.is_ascii_digit() || ",$p'\"".contains(c));
    flags.iter().all(|flag| ["-n", "-E", "-r"].contains(flag)) && rest.first().is_some_and(|script| printing(script))
}

fn git(words: &[&str]) -> bool {
    let mut at = 0;
    while at < words.len() && words[at].starts_with('-') {
        at += if ["-C", "-c", "--git-dir", "--work-tree"].contains(&words[at]) { 2 } else { 1 };
    }
    let Some(&sub) = words.get(at) else { return true };
    if !GIT.contains(&sub) || words.iter().any(|word| word.starts_with("--output") || word.starts_with("--ext-diff")) {
        return false;
    }
    let rest = &words[at + 1..];
    match sub {
        "branch" => !rest.iter().any(|word| ["-d", "-D", "-m", "-M", "-c", "-C", "-f", "-u", "--delete", "--move", "--copy", "--force", "--set-upstream-to", "--unset-upstream", "--edit-description"].contains(word))
            && rest.iter().all(|word| word.starts_with('-')),
        "stash" => rest.first().is_some_and(|word| ["list", "show"].contains(word)),
        _ => true,
    }
}
