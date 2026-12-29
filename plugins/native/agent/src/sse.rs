use std::io::{BufRead as _, BufReader};
use std::time::Duration;

use serde::Deserialize;

/// What a server says went wrong, in the body of an answer that isn't a success.
#[derive(Deserialize)]
struct Failed {
    error: Failure,
}

#[derive(Deserialize)]
struct Failure {
    message: String,
}

pub(crate) fn client(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(timeout)).build().into()
}

pub(crate) fn data(response: ureq::http::Response<ureq::Body>, who: &str) -> Result<impl Iterator<Item = Result<String, String>>, String> {
    let status = response.status();
    let mut reader = BufReader::new(response.into_body().into_reader());
    if !status.is_success() {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut reader, &mut text).ok();
        let message = serde_json::from_str::<Failed>(&text).map_or(text, |failed| failed.error.message);
        return Err(format!("{who} {status}: {message}"));
    }
    Ok(reader.lines().filter_map(|line| match line {
        Err(e) => Some(Err(e.to_string())),
        Ok(line) => line.strip_prefix("data:").map(|data| Ok(data.trim().to_string())),
    }))
}
