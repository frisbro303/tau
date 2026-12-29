use std::io::{BufRead as _, BufReader};
use std::time::Duration;

use serde_json::Value;

pub(crate) fn client(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(timeout)).build().into()
}

pub(crate) fn data(response: ureq::http::Response<ureq::Body>, who: &str) -> Result<impl Iterator<Item = Result<String, String>>, String> {
    let status = response.status();
    let mut reader = BufReader::new(response.into_body().into_reader());
    if !status.is_success() {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut reader, &mut text).ok();
        let message = serde_json::from_str::<Value>(&text).ok().and_then(|v| v["error"]["message"].as_str().map(str::to_string)).unwrap_or(text);
        return Err(format!("{who} {status}: {message}"));
    }
    Ok(reader.lines().filter_map(|line| match line {
        Err(e) => Some(Err(e.to_string())),
        Ok(line) => line.strip_prefix("data:").map(|data| Ok(data.trim().to_string())),
    }))
}
