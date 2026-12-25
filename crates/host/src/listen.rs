use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub const RATE: u32 = 16_000;
const MODEL: &str = "ggml-large-v3-turbo-q5_0.bin";
const SOURCE: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

fn settings() -> serde_json::Value {
    let file = std::env::home_dir().map(|home| home.join(".tau/settings.json"));
    file.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn dictation(key: &str) -> Option<String> {
    settings()["dictation"][key].as_str().map(String::from)
}

pub fn model_path() -> PathBuf {
    if let Some(path) = dictation("whisper") {
        return PathBuf::from(path);
    }
    std::env::home_dir().unwrap_or_default().join(".tau/models").join(MODEL)
}

pub fn remote_url() -> Option<String> {
    dictation("whisper_url").map(|url| url.trim_end_matches('/').to_string()).filter(|url| !url.is_empty())
}

pub fn have_model() -> bool {
    remote_url().is_some() || model_path().is_file()
}

pub fn fetch(progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf, String> {
    let path = model_path();
    if path.is_file() {
        return Ok(path);
    }
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("no model name")?.to_string();
    std::fs::create_dir_all(path.parent().ok_or("no models folder")?).map_err(|e| e.to_string())?;
    let response = ureq::get(&format!("{SOURCE}{name}")).call().map_err(|e| format!("couldn't fetch {name}: {e}"))?;
    let total = response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
    let partial = path.with_extension("part");
    let mut file = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
    let mut body = response.into_body().into_with_config().limit(u64::MAX).reader();
    let mut buffer = vec![0u8; 1 << 16];
    let mut got = 0u64;
    loop {
        let n = body.read(&mut buffer).map_err(|e| format!("fetching {name}: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        progress(got, total);
    }
    std::fs::rename(&partial, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

static WHISPER: OnceLock<Mutex<Option<WhisperContext>>> = OnceLock::new();

fn with_whisper<R>(run: impl FnOnce(&WhisperContext) -> Result<R, String>) -> Result<R, String> {
    let slot = WHISPER.get_or_init(|| Mutex::new(None));
    let mut slot = slot.lock().map_err(|_| "whisper poisoned")?;
    if slot.is_none() {
        whisper_rs::install_logging_hooks();
        let path = model_path();
        if !path.is_file() {
            return Err(format!("no speech model at {}", path.display()));
        }
        let context = WhisperContext::new_with_params(&path, WhisperContextParameters::default()).map_err(|e| format!("couldn't load {}: {e}", path.display()))?;
        *slot = Some(context);
    }
    run(slot.as_ref().expect("loaded"))
}

pub fn warm() -> Result<(), String> {
    if remote_url().is_some() {
        return Ok(());
    }
    with_whisper(|_| Ok(()))
}

pub fn transcribe(audio: &[f32], prompt: &str) -> Result<String, String> {
    if audio.len() < RATE as usize / 4 {
        return Ok(String::new());
    }
    let mut padded;
    let audio = if audio.len() < RATE as usize {
        padded = audio.to_vec();
        padded.resize(RATE as usize + RATE as usize / 10, 0.0);
        &padded[..]
    } else {
        audio
    };
    if let Some(url) = remote_url() {
        return transcribe_remote(&url, audio, prompt);
    }
    with_whisper(|context| {
        let mut state = context.create_state().map_err(|e| e.to_string())?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let language = dictation("language");
        params.set_language(Some(language.as_deref().unwrap_or("auto")));
        params.set_n_threads(std::thread::available_parallelism().map_or(4, |n| n.get().min(8)) as i32);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        params.set_no_timestamps(true);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        if !prompt.trim().is_empty() {
            params.set_initial_prompt(prompt);
        }
        state.full(params, audio).map_err(|e| e.to_string())?;
        let mut text = String::new();
        for i in 0..state.full_n_segments() {
            if let Some(segment) = state.get_segment(i)
                && let Ok(piece) = segment.to_str_lossy()
            {
                text.push_str(&piece);
            }
        }
        Ok(clean(&text))
    })
}

fn wav(audio: &[f32]) -> Vec<u8> {
    let data = (audio.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in audio {
        out.extend_from_slice(&((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

fn transcribe_remote(url: &str, audio: &[f32], prompt: &str) -> Result<String, String> {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(60))).build().into());
    let boundary = format!("tau-{:x}", crate::now() ^ 0x05ee_d7a0);
    let mut body = Vec::new();
    let mut field = |name: &str, value: &str| {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    };
    field("response_format", "json");
    field("temperature", "0.0");
    field("no_timestamps", "true");
    field("language", dictation("language").as_deref().unwrap_or("auto"));
    if !prompt.trim().is_empty() {
        field("prompt", prompt);
    }
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"said.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend_from_slice(&wav(audio));
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let endpoint = if url.ends_with("/inference") { url.to_string() } else { format!("{url}/inference") };
    let mut response = agent
        .post(&endpoint)
        .header("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
        .send(&body[..])
        .map_err(|e| format!("the whisper server at {url}: {e}"))?;
    let reply: serde_json::Value = response.body_mut().read_json().map_err(|e| format!("the whisper server at {url}: {e}"))?;
    if let Some(error) = reply["error"].as_str() {
        return Err(format!("the whisper server: {error}"));
    }
    Ok(clean(reply["text"].as_str().unwrap_or_default()))
}

fn clean(text: &str) -> String {
    let text = text.trim();
    let noise = ["[BLANK_AUDIO]", "(silence)", "[silence]", "[Music]", "(music)"];
    let mut text = text.to_string();
    for n in noise {
        text = text.replace(n, "");
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub struct Recorder {
    heard: Arc<Mutex<Vec<f32>>>,
    rate: u32,
    stop: Arc<AtomicBool>,
    level: Arc<Mutex<f32>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recorder {
    pub fn start() -> Result<Self, String> {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(Mutex::new(0.0));
        let (ready, started) = mpsc::channel::<Result<u32, String>>();
        let thread = {
            let (heard, stop, level) = (heard.clone(), stop.clone(), level.clone());
            std::thread::Builder::new()
                .name("microphone".into())
                .spawn(move || {
                    let stream = match open(heard, level) {
                        Ok((stream, rate)) => {
                            let _ = ready.send(Ok(rate));
                            stream
                        }
                        Err(e) => {
                            let _ = ready.send(Err(e));
                            return;
                        }
                    };
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::park_timeout(std::time::Duration::from_millis(50));
                    }
                    drop(stream);
                })
                .map_err(|e| e.to_string())?
        };
        let rate = started.recv().map_err(|_| "the microphone went away".to_string())??;
        Ok(Self { heard, rate, stop, level, thread: Some(thread) })
    }

    pub fn audio(&self) -> Vec<f32> {
        let heard = self.heard.lock().map(|h| h.clone()).unwrap_or_default();
        resample(&heard, self.rate)
    }

    pub fn level(&self) -> f32 {
        self.level.lock().map(|l| *l).unwrap_or(0.0)
    }

    pub fn stop(mut self) -> Vec<f32> {
        self.halt();
        self.audio()
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.halt();
    }
}

fn open(heard: Arc<Mutex<Vec<f32>>>, level: Arc<Mutex<f32>>) -> Result<(cpal::Stream, u32), String> {
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("no microphone")?;
    let supported = device.default_input_config().map_err(|e| format!("the microphone: {e}"))?;
    let format = supported.sample_format();
    let config = supported.config();
    let channels = config.channels.max(1) as usize;
    let rate = config.sample_rate;
    let failed = |e: cpal::Error| eprintln!("tau: microphone: {e}");
    let take = move |samples: &mut dyn Iterator<Item = f32>| {
        let samples: Vec<f32> = samples.collect();
        let mono: Vec<f32> = samples.chunks(channels).map(|frame| frame.iter().sum::<f32>() / frame.len() as f32).collect();
        let rms = (mono.iter().map(|s| s * s).sum::<f32>() / mono.len().max(1) as f32).sqrt();
        if let Ok(mut l) = level.lock() {
            *l = rms;
        }
        if let Ok(mut h) = heard.lock() {
            h.extend_from_slice(&mono);
        }
    };
    let stream = match format {
        cpal::SampleFormat::F32 => {
            device.build_input_stream::<f32, _, _>(config, move |data: &[f32], _| take(&mut data.iter().copied()), failed, None)
        }
        cpal::SampleFormat::I16 => {
            device.build_input_stream::<i16, _, _>(config, move |data: &[i16], _| take(&mut data.iter().map(|&s| s as f32 / 32768.0)), failed, None)
        }
        cpal::SampleFormat::I32 => {
            device.build_input_stream::<i32, _, _>(config, move |data: &[i32], _| take(&mut data.iter().map(|&s| s as f32 / 2147483648.0)), failed, None)
        }
        other => return Err(format!("the microphone gives {other:?} samples")),
    }
    .map_err(|e| format!("couldn't open the microphone: {e}"))?;
    stream.play().map_err(|e| format!("couldn't start the microphone: {e}"))?;
    Ok((stream, rate))
}

fn resample(audio: &[f32], rate: u32) -> Vec<f32> {
    if rate == RATE || audio.is_empty() {
        return audio.to_vec();
    }
    let step = rate as f64 / RATE as f64;
    let n = (audio.len() as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let at = i as f64 * step;
            let j = at as usize;
            let t = (at - j as f64) as f32;
            let a = audio[j];
            let b = audio.get(j + 1).copied().unwrap_or(a);
            a + (b - a) * t
        })
        .collect()
}
