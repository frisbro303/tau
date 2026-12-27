use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

use serde_json::Value;

pub type Start = (String, Value);

pub trait Extensions: Send + Sync {
    fn start(&self);
    fn schema(&self) -> Vec<Value>;
    fn describe(&self, name: &str, input: &Value) -> Option<String>;
    fn asks(&self, name: &str) -> bool;
    fn call(&self, name: &str, input: &Value, cancel: &AtomicBool) -> Option<(Result<String, String>, Vec<Start>)>;
    fn skill(&self, name: &str) -> Option<String>;
    fn skill_names(&self) -> Vec<String>;
    fn skills_listed(&self, allowed: Option<&[String]>) -> String;
}

static EXTENSIONS: OnceLock<Box<dyn Extensions>> = OnceLock::new();

pub fn extend(extensions: Box<dyn Extensions>) {
    EXTENSIONS.set(extensions).ok();
}

fn get() -> Option<&'static dyn Extensions> {
    EXTENSIONS.get().map(|extensions| extensions.as_ref())
}

pub fn start() {
    if let Some(extensions) = get() {
        extensions.start();
    }
}

pub fn schema() -> Vec<Value> {
    get().map(|extensions| extensions.schema()).unwrap_or_default()
}

pub fn describe(name: &str, input: &Value) -> Option<String> {
    get()?.describe(name, input)
}

pub fn asks(name: &str) -> bool {
    get().is_some_and(|extensions| extensions.asks(name))
}

pub fn call(name: &str, input: &Value, cancel: &AtomicBool) -> Option<(Result<String, String>, Vec<Start>)> {
    get()?.call(name, input, cancel)
}

pub fn skill(name: &str) -> Option<String> {
    get()?.skill(name)
}

pub fn skill_names() -> Vec<String> {
    get().map(|extensions| extensions.skill_names()).unwrap_or_default()
}

pub fn skills_listed(allowed: Option<&[String]>) -> String {
    get().map(|extensions| extensions.skills_listed(allowed)).unwrap_or_default()
}
