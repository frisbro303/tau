//! What the files plugin does, as pi's tools have it: text read a page at a time, edits by
//! exact replacement.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;

use base64::Engine as _;
use tau_protocol::calls::Image;
use tau_protocol::calls::files::Replace;
use tau_protocol::{Error, ErrorKind};

/// What a tool says back at most: more is cut, with a note.
pub const MAX_LINES: usize = 2000;
pub const MAX_BYTES: usize = 50 * 1024;
const MAX_DIFFED: u64 = 1 << 20;
/// An image goes as it is up to this many pixels a side and this many bytes (the API
/// takes 5MB of base64); a bigger one is made smaller.
const MAX_SIDE: u32 = 2000;
const MAX_IMAGE: usize = 3_700_000;

/// If `path` is an image: what's said of it, and the image itself.
pub fn look(path: &Path) -> Option<Result<(String, Image), String>> {
    // Anything unreadable is `read`'s to report.
    let mut start = [0; 12];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut start)).ok()?;
    let mime = image_type(&start)?;
    Some(picture(path, mime).map(|picture| {
        let size = picture.data.len() * 3 / 4 / 1024;
        (format!("{}: an image ({}, {}KB), shown to you.", path.display(), picture.mime, size.max(1)), picture)
    }))
}

/// What kind of image a file starting with `start` is, if one.
fn image_type(start: &[u8]) -> Option<&'static str> {
    match start {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// The image at `path`, within the limits.
fn picture(path: &Path, mime: &'static str) -> Result<Image, String> {
    let mut bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut mime = mime;
    let too_wide = sides(path).is_some_and(|(w, h)| w.max(h) > MAX_SIDE);
    if too_wide || bytes.len() > MAX_IMAGE {
        // As PNG, which keeps text sharp; as JPEG if that's still too much.
        (bytes, mime) = (shrunk(path, "png")?, "image/png");
        if bytes.len() > MAX_IMAGE {
            (bytes, mime) = (shrunk(path, "jpeg")?, "image/jpeg");
        }
        if bytes.len() > MAX_IMAGE {
            return Err(format!("{} is too big an image, even made smaller", path.display()));
        }
    }
    Ok(Image { mime: mime.into(), data: base64::engine::general_purpose::STANDARD.encode(bytes) })
}

/// An image's width and height, as macOS's `sips` has them.
fn sides(path: &Path) -> Option<(u32, u32)> {
    let out = Command::new("/usr/bin/sips").args(["-g", "pixelWidth", "-g", "pixelHeight"]).arg(path).output().ok()?;
    let out = String::from_utf8_lossy(&out.stdout);
    let side = |key: &str| out.lines().find_map(|l| l.trim().strip_prefix(key)?.trim().parse().ok());
    Some((side("pixelWidth:")?, side("pixelHeight:")?))
}

/// The image at `path` as `format`, no side longer than [`MAX_SIDE`].
fn shrunk(path: &Path, format: &str) -> Result<Vec<u8>, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let out = std::env::temp_dir().join(format!("tau-image-{}-{}.{format}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut sips = Command::new("/usr/bin/sips");
    // `-Z` would enlarge a small one.
    if sides(path).is_none_or(|(w, h)| w.max(h) > MAX_SIDE) {
        sips.arg("-Z").arg(MAX_SIDE.to_string());
    }
    let done = sips.args(["-s", "format", format]).arg(path).arg("--out").arg(&out).output();
    let bytes = std::fs::read(&out);
    std::fs::remove_file(&out).ok();
    match (done, bytes) {
        (Ok(done), Ok(bytes)) if done.status.success() => Ok(bytes),
        _ => Err(format!("{} is too big an image, and couldn't be made smaller", path.display())),
    }
}

/// What's in `path` now, to show what a change does to it: none if it's too big.
pub fn before(path: &Path) -> Option<String> {
    let before = match std::fs::metadata(path) {
        Ok(file) if file.len() > MAX_DIFFED => return None,
        Ok(_) => std::fs::read_to_string(path).ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };
    Some(before)
}

pub fn diff(path: &Path, before: &str) -> Option<String> {
    let after = std::fs::read_to_string(path).ok().filter(|after| after.len() as u64 <= MAX_DIFFED)?;
    unified(before, &after)
}

/// What `after` would be, against what's in `path` now.
pub fn proposed(path: &Path, after: &str) -> Option<String> {
    let before = before(path)?;
    (after.len() as u64 <= MAX_DIFFED).then(|| unified(&before, after)).flatten()
}

fn unified(before: &str, after: &str) -> Option<String> {
    let lines = similar::TextDiff::from_lines(before, after);
    let diff = lines.unified_diff().context_radius(3).missing_newline_hint(false).to_string();
    (!diff.is_empty()).then(|| head(&diff))
}

pub fn resolve(cwd: &Path, path: &str) -> PathBuf {
    let path = match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(path),
    };
    if path.is_absolute() { path } else { cwd.join(path) }
}

/// Why `path` couldn't be read: not found, if it isn't there.
pub fn unreadable(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |why| {
        let kind = if why.kind() == std::io::ErrorKind::NotFound { ErrorKind::NotFound } else { ErrorKind::Failed };
        Error::new(kind, format!("{}: {why}", path.display()))
    }
}

pub fn read(path: &Path, offset: Option<u64>, limit: Option<u64>) -> Result<String, Error> {
    let bytes = std::fs::read(path).map_err(unreadable(path))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{} isn't UTF-8 text", path.display()))?;
    let lines: Vec<&str> = text.lines().collect();
    let from = offset.unwrap_or(1).max(1) as usize - 1;
    if from >= lines.len() && !lines.is_empty() {
        return Err(format!("offset {} is past the end ({} lines)", from + 1, lines.len()).into());
    }
    let wanted = limit.map_or(lines.len() - from, |l| l as usize).min(lines.len() - from);
    let mut out = String::new();
    let mut shown = 0;
    for line in &lines[from..from + wanted] {
        if shown == MAX_LINES || out.len() + line.len() > MAX_BYTES {
            break;
        }
        out.push_str(line);
        out.push('\n');
        shown += 1;
    }
    let rest = lines.len() - from - shown;
    if rest > 0 {
        out.push_str(&format!("\n[{rest} more lines. Use offset={} to continue.]", from + shown + 1));
    }
    Ok(out)
}

pub fn write(path: &Path, content: &str) -> Result<String, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("Wrote {} bytes to {}", content.len(), path.display()))
}

pub fn edit(path: &Path, edits: &[Replace]) -> Result<String, Error> {
    let text = std::fs::read_to_string(path).map_err(unreadable(path))?;
    let (out, made) = edited(&text, edits)?;
    std::fs::write(path, &out).map_err(|e| e.to_string())?;
    Ok(format!("Made {made} edit{} to {}", if made == 1 { "" } else { "s" }, path.display()))
}

pub fn edited(text: &str, edits: &[Replace]) -> Result<(String, usize), String> {
    let mut spans = vec![];
    for (i, edit) in edits.iter().enumerate() {
        let (old, new) = (edit.old_text.as_str(), edit.new_text.as_str());
        if old.is_empty() {
            return Err(format!("edit {i}: `oldText` is empty"));
        }
        let mut found = text.match_indices(old).map(|(at, _)| at);
        let at = found.next().ok_or(format!("edit {i}: `oldText` isn't in the file"))?;
        if found.next().is_some() {
            return Err(format!("edit {i}: `oldText` is in the file more than once; include more context"));
        }
        spans.push((at, at + old.len(), new));
    }
    spans.sort_by_key(|s| s.0);
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err("edits overlap".into());
    }
    let mut out = text.to_string();
    for (from, to, new) in spans.iter().rev() {
        out.replace_range(from..to, new);
    }
    Ok((out, spans.len()))
}

/// The start of `text`, within the limits.
pub fn head(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = 0;
    let mut bytes = 0;
    for line in &lines {
        if kept == MAX_LINES || bytes + line.len() > MAX_BYTES {
            break;
        }
        bytes += line.len() + 1;
        kept += 1;
    }
    let shown = lines[..kept].join("\n");
    if kept < lines.len() { format!("{shown}\n[{} more lines cut]", lines.len() - kept) } else { text.to_string() }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tau-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn edits_replace_unique_text_and_refuse_ambiguous() {
        let dir = scratch("edit");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one two three two").unwrap();
        let replace = |old: &str, new: &str| Replace { old_text: old.into(), new_text: new.into() };
        assert!(edit(&file, &[replace("two", "2")]).is_err());
        edit(&file, &[replace("one", "1"), replace("three", "3")]).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1 two 3 two");
    }

    #[test]
    fn a_change_shows_its_diff_before_it_is_made() {
        let dir = scratch("proposed");
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        let diff = proposed(&dir.join("a.txt"), "one\n2\n").unwrap();
        assert!(diff.contains("-two") && diff.contains("+2"));
        assert!(proposed(&dir.join("new.txt"), "hi\n").unwrap().contains("+hi"));
        assert!(!dir.join("new.txt").exists());
    }

    #[test]
    fn an_image_is_looked_at_and_a_big_one_made_smaller() {
        let dir = scratch("image");
        let side = |data: &str| {
            let out = dir.join("out.png");
            std::fs::write(&out, base64::engine::general_purpose::STANDARD.decode(data).unwrap()).unwrap();
            sides(&out).unwrap()
        };
        for (name, wide, expected) in [("small", 40, (40, 20)), ("big", 3000, (2000, 20 * 2000 / 3000))] {
            std::fs::write(dir.join(name), red_bmp(wide, 20)).unwrap();
            let png = shrunk(&dir.join(name), "png").unwrap();
            // Whatever its name: it's known by how it starts.
            std::fs::write(dir.join(name), &png).unwrap();
            let (said, picture) = look(&dir.join(name)).unwrap().unwrap();
            assert!(said.contains("image/png"), "{said}");
            let got = side(&picture.data);
            assert!(got.0 == expected.0 && got.1.abs_diff(expected.1) <= 1, "{name}: {got:?}");
        }
        std::fs::write(dir.join("text"), "only words, no picture").unwrap();
        assert!(look(&dir.join("text")).is_none());
        assert!(look(&dir.join("absent")).is_none());
    }

    /// A red rectangle, as a BMP.
    pub fn red_bmp(w: u32, h: u32) -> Vec<u8> {
        let row = (w * 3).next_multiple_of(4);
        let mut bmp = b"BM".to_vec();
        for n in [54 + row * h, 0, 54, 40, w, h] {
            bmp.extend(n.to_le_bytes());
        }
        bmp.extend([1, 0, 24, 0]);
        bmp.extend([0; 24]);
        for _ in 0..h {
            let mut line: Vec<u8> = [0, 0, 255].repeat(w as usize);
            line.resize(row as usize, 0);
            bmp.extend(line);
        }
        bmp
    }

    #[test]
    fn read_pages() {
        let dir = scratch("read");
        std::fs::write(dir.join("f"), "a\nb\nc\n").unwrap();
        let out = read(&dir.join("f"), Some(2), Some(1)).unwrap();
        assert!(out.starts_with("b\n") && out.contains("offset=3"));
    }
}
