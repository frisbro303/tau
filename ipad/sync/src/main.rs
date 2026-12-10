use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PORT: u16 = 47321;
const SERVICE: &str = "_tutorsync._tcp";
const MOST_BODY: usize = 64 << 20;
const MOST_FILE: u64 = 40 << 20;
const LOGS: [&str; 2] = ["reviews.jsonl", "answers.jsonl"];

fn home() -> PathBuf {
    std::env::home_dir().expect("a home folder")
}

fn tutor() -> PathBuf {
    std::env::var_os("TUTOR_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".tau/tutor"))
}

fn package_roots() -> Vec<PathBuf> {
    let home = home();
    vec![home.join("Library/Application Support/typst/packages"), home.join("Library/Caches/typst/packages")]
}

fn config() -> PathBuf {
    home().join(".tau/tutor-sync.json")
}

fn code() -> String {
    if let Some(code) = std::fs::read_to_string(config()).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|v| v["code"].as_str().map(str::to_string)) {
        return code;
    }
    let mut bytes = [0u8; 8];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).expect("random bytes");
    let letters = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let code: String = bytes.iter().map(|b| letters[*b as usize % letters.len()] as char).collect();
    std::fs::create_dir_all(config().parent().unwrap()).ok();
    std::fs::write(config(), json!({ "code": code }).to_string()).expect("the sync config written");
    code
}

fn host() -> String {
    std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Mac".into())
}

struct Entry {
    path: String,
    size: u64,
    sha: String,
}

fn hashes() -> &'static Mutex<HashMap<PathBuf, (u128, u64, String)>> {
    static HASHES: OnceLock<Mutex<HashMap<PathBuf, (u128, u64, String)>>> = OnceLock::new();
    HASHES.get_or_init(Mutex::default)
}

fn sha(file: &Path) -> Option<(u64, String)> {
    let meta = file.metadata().ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let size = meta.len();
    let mut cache = hashes().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, was, sha)) = cache.get(file)
        && *at == modified
        && *was == size
    {
        return Some((size, sha.clone()));
    }
    let bytes = std::fs::read(file).ok()?;
    let sha: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    cache.insert(file.to_path_buf(), (modified, size, sha.clone()));
    Some((size, sha))
}

fn walk(dir: &Path, prefix: &str, depth: usize, skip: &dyn Fn(&str, usize) -> bool, out: &mut Vec<Entry>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || skip(&name, depth) || entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
            continue;
        }
        let path = entry.path();
        let shown = format!("{prefix}/{name}");
        if path.is_dir() {
            if depth < 8 {
                walk(&path, &shown, depth + 1, skip, out);
            }
        } else if path.is_file()
            && path.metadata().is_ok_and(|m| m.len() <= MOST_FILE)
            && let Some((size, sha)) = sha(&path)
        {
            out.push(Entry { path: shown, size, sha });
        }
    }
}

fn manifest() -> Value {
    let mut files = vec![];
    let skip_course = |name: &str, depth: usize| depth == 1 && name == "problems.txt";
    walk(&tutor(), "tutor", 0, &skip_course, &mut files);
    let mut seen = std::collections::BTreeSet::new();
    for root in package_roots() {
        let mut found = vec![];
        walk(&root, "packages", 0, &|_, _| false, &mut found);
        files.extend(found.into_iter().filter(|entry| seen.insert(entry.path.clone())));
    }
    let files: Vec<Value> = files.into_iter().map(|e| json!({ "path": e.path, "size": e.size, "sha": e.sha })).collect();
    json!({ "name": host(), "files": files })
}

fn safe(path: &str) -> bool {
    !path.is_empty() && !path.starts_with('/') && path.split('/').all(|part| !part.is_empty() && part != ".." && part != "." && !part.starts_with('.'))
}

fn local(path: &str) -> Option<PathBuf> {
    if !safe(path) {
        return None;
    }
    if let Some(rest) = path.strip_prefix("tutor/") {
        return Some(tutor().join(rest));
    }
    let rest = path.strip_prefix("packages/")?;
    package_roots().into_iter().map(|root| root.join(rest)).find(|file| file.is_file() && !linked(file))
}

fn linked(file: &Path) -> bool {
    file.ancestors().take_while(|dir| !package_roots().iter().any(|root| root == dir)).any(|part| part.symlink_metadata().is_ok_and(|meta| meta.file_type().is_symlink()))
}

fn appending() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(Mutex::default)
}

fn append(path: &str, body: &str) -> Result<usize, String> {
    let rest = path.strip_prefix("tutor/").filter(|_| safe(path)).ok_or("not a log")?;
    let (course, name) = rest.split_once('/').ok_or("not a log")?;
    if !LOGS.contains(&name) || course.contains('/') {
        return Err("not a log".into());
    }
    let folder = tutor().join(course);
    if !folder.join("course.json").is_file() {
        return Err(format!("there's no course {course}"));
    }
    let _held = appending().lock().unwrap_or_else(|e| e.into_inner());
    let file = folder.join(name);
    let had = std::fs::read_to_string(&file).unwrap_or_default();
    let mut known: Vec<Value> = had.lines().filter_map(|line| serde_json::from_str(line.trim()).ok()).collect();
    let mut adding = String::new();
    let mut count = 0;
    for line in body.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else { continue };
        if !value.is_object() || known.contains(&value) {
            continue;
        }
        adding.push_str(line.trim());
        adding.push('\n');
        known.push(value);
        count += 1;
    }
    if count == 0 {
        return Ok(0);
    }
    if !had.is_empty() && !had.ends_with('\n') {
        adding.insert(0, '\n');
    }
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&file).map_err(|e| e.to_string())?;
    out.write_all(adding.as_bytes()).map_err(|e| e.to_string())?;
    Ok(count)
}

fn content(path: &str) -> Result<PathBuf, String> {
    let rest = path.strip_prefix("tutor/").filter(|_| safe(path)).ok_or("not a course's file")?;
    let (course, name) = rest.split_once('/').ok_or("not a course's file")?;
    if LOGS.contains(&name) || name == "problems.txt" {
        return Err(format!("{name} isn't written from the iPad"));
    }
    let folder = tutor().join(course);
    let file = folder.join(name);
    if file.ancestors().take_while(|dir| *dir != tutor()).any(|part| part.symlink_metadata().is_ok_and(|meta| meta.file_type().is_symlink())) {
        return Err("a linked path".into());
    }
    Ok(file)
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn unchanged(file: &Path, base: &str) -> Result<(), String> {
    let now = std::fs::read(file).ok().map(|bytes| digest(&bytes));
    match (now, base) {
        (None, "") => Ok(()),
        (Some(now), base) if now == base => Ok(()),
        _ => Err("changed on the Mac".into()),
    }
}

fn put(path: &str, base: &str, body: &[u8]) -> Result<(), String> {
    let file = content(path)?;
    if body.len() as u64 > MOST_FILE {
        return Err("too big".into());
    }
    let _held = appending().lock().unwrap_or_else(|e| e.into_inner());
    if std::fs::read(&file).ok().is_some_and(|had| had == body) {
        return Ok(());
    }
    unchanged(&file, base)?;
    let dir = file.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let name = file.file_name().ok_or("no name")?.to_string_lossy().to_string();
    let temporary = dir.join(format!(".{name}.ipad"));
    std::fs::write(&temporary, body).map_err(|e| e.to_string())?;
    std::fs::rename(&temporary, &file).map_err(|e| e.to_string())
}

fn remove(path: &str, base: &str) -> Result<(), String> {
    let file = content(path)?;
    let _held = appending().lock().unwrap_or_else(|e| e.into_inner());
    if !file.exists() {
        return Ok(());
    }
    unchanged(&file, base)?;
    std::fs::remove_file(&file).map_err(|e| e.to_string())
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' if at + 2 < bytes.len() => {
                match u8::from_str_radix(std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or("zz"), 16) {
                    Ok(byte) => {
                        out.push(byte);
                        at += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            byte => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next()?.to_string(), parts.next()?.to_string());
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).ok()? == 0 {
            break;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((key, value)) = header.split_once(':') {
            headers.insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length: usize = headers.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
    if length > MOST_BODY {
        return None;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let query = query.split('&').filter_map(|pair| pair.split_once('=')).map(|(k, v)| (unescape(k), unescape(v))).collect();
    Some(Request { method, path: path.to_string(), query, headers, body })
}

fn respond(mut stream: &TcpStream, status: &str, kind: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    stream.write_all(head.as_bytes()).ok();
    stream.write_all(body).ok();
    stream.flush().ok();
}

fn serve(stream: TcpStream, code: &str) {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(30))).ok();
    let Some(request) = request(&stream) else { return respond(&stream, "400 Bad Request", "text/plain", b"bad request") };
    let json = |status: &str, value: Value| respond(&stream, status, "application/json", value.to_string().as_bytes());
    if request.headers.get("x-tutor-code").map(|c| c.trim().to_ascii_uppercase()) != Some(code.to_string()) {
        return json("401 Unauthorized", json!({ "error": "wrong code" }));
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/hello") => json("200 OK", json!({ "name": host() })),
        ("GET", "/manifest") => json("200 OK", manifest()),
        ("GET", "/file") => {
            let path = request.query.get("path").cloned().unwrap_or_default();
            match local(&path).and_then(|file| std::fs::read(file).ok()) {
                Some(bytes) => respond(&stream, "200 OK", "application/octet-stream", &bytes),
                None => json("404 Not Found", json!({ "error": format!("no {path}") })),
            }
        }
        ("POST", "/append") => {
            let path = request.query.get("path").cloned().unwrap_or_default();
            match append(&path, &String::from_utf8_lossy(&request.body)) {
                Ok(added) => {
                    if added > 0 {
                        eprintln!("{path}: {added} from the iPad");
                    }
                    json("200 OK", json!({ "added": added }))
                }
                Err(why) => json("400 Bad Request", json!({ "error": why })),
            }
        }
        ("POST", "/put") | ("POST", "/remove") => {
            let path = request.query.get("path").cloned().unwrap_or_default();
            let base = request.query.get("base").cloned().unwrap_or_default();
            let done = if request.path == "/put" { put(&path, &base, &request.body) } else { remove(&path, &base) };
            match done {
                Ok(()) => {
                    eprintln!("{path}: {} from the iPad", if request.path == "/put" { "written" } else { "removed" });
                    json("200 OK", json!({ "ok": true }))
                }
                Err(why) if why == "changed on the Mac" => json("409 Conflict", json!({ "error": why })),
                Err(why) => json("400 Bad Request", json!({ "error": why })),
            }
        }
        _ => json("404 Not Found", json!({ "error": "no such thing" })),
    }
}

fn main() {
    let code = code();
    if std::env::args().nth(1).as_deref() == Some("code") {
        println!("{code}");
        return;
    }
    let port = std::env::var("TUTOR_SYNC_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT);
    let listener = TcpListener::bind(("0.0.0.0", port)).expect("the port free");
    let name = format!("Tutor on {}", host());
    let advert = std::process::Command::new("/usr/bin/dns-sd").args(["-R", &name, SERVICE, "local", &port.to_string()]).stdout(std::process::Stdio::null()).spawn();
    eprintln!("tutor-sync: serving {} on port {port}, code {code}", tutor().display());
    for stream in listener.incoming().flatten() {
        let code = code.clone();
        std::thread::spawn(move || serve(stream, &code));
    }
    if let Ok(mut advert) = advert {
        advert.kill().ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside() {
        assert!(safe("tutor/groups/course.json"));
        assert!(!safe("tutor/../x") && !safe("/etc/passwd") && !safe("tutor/.hidden") && !safe("tutor//x"));
    }

    #[test]
    fn only_course_files_are_written() {
        assert!(content("tutor/groups/intro.typ").is_ok() && content("tutor/groups/sources/w.txt").is_ok());
        assert!(content("tutor/groups/reviews.jsonl").is_err() && content("tutor/groups/problems.txt").is_err());
        assert!(content("tutor/x").is_err() && content("packages/a/b").is_err() && content("tutor/../x/y").is_err());
    }

    #[test]
    fn query_values_are_unescaped() {
        assert_eq!(unescape("tutor%2Fa%20b+c"), "tutor/a b c");
        assert_eq!(unescape("100%"), "100%");
    }
}
