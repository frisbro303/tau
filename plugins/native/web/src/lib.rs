//! `web`, a plugin built into tau: fetch what's at a URL, from a thread of its own.

use base64::Engine as _;
use serde_json::{Value, json};
use tau_protocol::{Cmd, Flags, Manifest, Msg, View};
use tau_sdk::outbox::Working;
use tau_sdk::{App, command};

/// The most a fetch takes in.
const MOST: u64 = 256 << 20;
/// The most of a page's text that's given.
const MAX_BYTES: usize = 50 * 1024;

#[derive(Default)]
pub struct Web {
    working: Working,
}

impl App for Web {
    fn manifest() -> Manifest {
        let provides = vec![command(
            "fetch",
            "Fetch what's at a URL. A web page comes as its text, without its markup, cut if it's long; \
             with bytes: what's there exactly, in base64 (for a file, a picture, a PDF).",
            json!({ "type": "object", "properties": {
                "url": { "type": "string" },
                "bytes": { "type": "boolean" }
            }, "required": ["url"] }),
        )];
        Manifest { about: "fetch anything from the internet, and so send what's in the address to anyone".into(), provides, ..tau_sdk::manifest("web") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Web::default(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, .. } if command == "fetch" => {
                self.working.start(call, move |_, _| fetched(&input));
                vec![]
            }
            Msg::Used { call, command, .. } => vec![tau_sdk::done(call, Err(format!("there's no command `web.{command}`")))],
            Msg::Stopped(call) => {
                self.working.stop(call);
                vec![]
            }
            _ => vec![],
        }
    }

    fn view(&self) -> View {
        View::default()
    }
}

fn fetched(input: &Value) -> Result<Value, String> {
    let url = input["url"].as_str().ok_or("missing `url`")?;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(format!("{url}: only http and https"));
    }
    let (bytes, kind) = fetch(url)?;
    if input["bytes"] == true {
        return Ok(json!(base64::engine::general_purpose::STANDARD.encode(bytes)));
    }
    let text = String::from_utf8_lossy(&bytes);
    let text = if kind.contains("html") { unmarked(&text) } else { text.into_owned() };
    Ok(json!(head(&text)))
}

/// `text`, cut to its first `MAX_BYTES`, if it's longer, at a line's end.
fn head(text: &str) -> String {
    if text.len() <= MAX_BYTES {
        return text.to_string();
    }
    let mut end = MAX_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = text[..end].rfind('\n').unwrap_or(end);
    format!("{}\n[cut: {} of {} bytes shown]", &text[..cut], cut, text.len())
}

/// What's at `url`, and its type.
fn fetch(url: &str) -> Result<(Vec<u8>, String), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(120))).build().into();
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("{url}: {status}"));
    }
    let kind = response.headers().get("content-type").and_then(|kind| kind.to_str().ok()).unwrap_or_default().to_string();
    let bytes = response.body_mut().with_config().limit(MOST).read_to_vec().map_err(|e| e.to_string())?;
    Ok((bytes, kind))
}

/// A page's text: what's between its tags, but for scripts and styles, a line for each block.
fn unmarked(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&entities(&rest[..open]));
        let Some(close) = rest[open..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[open + 1..open + close].trim().to_ascii_lowercase();
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or_default().to_string();
        rest = &rest[open + close + 1..];
        if matches!(name.as_str(), "script" | "style" | "noscript" | "svg") && !tag.starts_with('/') {
            let end = format!("</{name}");
            rest = rest.to_ascii_lowercase().find(&end).map_or("", |at| &rest[at..]);
        } else if matches!(name.as_str(), "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article" | "pre") {
            out.push('\n');
        }
    }
    out.push_str(&entities(rest));
    let lines: Vec<String> = out.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|line| !line.is_empty()).collect();
    lines.join("\n")
}

fn entities(text: &str) -> String {
    text.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_page_is_its_text() {
        let page = "<html><head><style>p{}</style><script>var a = 1 < 2;</script></head><body><h1>Title</h1><p>One &amp; <b>two</b></p></body></html>";
        assert_eq!(super::unmarked(page), "Title\nOne & two");
    }
}
