//! Commands: what plugins give, used by instances and their agents. Those of tau's own plugins
//! (built in) and of the plugins installed are all `<plugin>.<name>`, and are used the same way:
//! told the one instance of the plugin that gives them, which answers when it's ready. An
//! instance may use those its plugin's manifest lists, which the user accepted when they
//! installed it; any other is refused. Tau's own plugins may use any.

use tau_protocol::Command;

/// What an instance may use.
#[derive(Clone, Debug, PartialEq)]
pub enum Uses {
    All,
    /// Those its manifest lists: full names, or `<plugin>.*`.
    Listed(Vec<String>),
}

impl Uses {
    pub fn takes(&self, command: &str) -> bool {
        match self {
            Uses::All => true,
            Uses::Listed(listed) => tau_protocol::uses(listed, command),
        }
    }
}

/// A command there is.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    /// `<plugin>.<name>`.
    pub name: String,
    /// As its plugin gives it, by its own name for it.
    pub command: Command,
}

impl Listed {
    pub fn plugin(&self) -> &str {
        self.name.split_once('.').map_or(&self.name, |(plugin, _)| plugin)
    }

    /// As it's described to one given the commands it may use: by its full name.
    pub fn described(&self) -> serde_json::Value {
        serde_json::to_value(Command { name: self.name.clone(), ..self.command.clone() }).unwrap_or_default()
    }
}

/// Every command there is: tau's own, then the plugins'.
pub fn listed() -> Vec<Listed> {
    let mut all: Vec<Listed> = crate::bundled::manifests()
        .into_iter()
        .flat_map(|manifest| {
            let plugin = manifest.name;
            manifest.provides.into_iter().map(move |command| Listed { name: format!("{plugin}.{}", command.name), command })
        })
        .collect();
    all.extend(crate::plugins::loaded().commands.iter().map(|provided| Listed { name: provided.name.clone(), command: provided.command.clone() }));
    all
}

/// Command `name`, if there is one.
pub fn find(name: &str) -> Option<Listed> {
    listed().into_iter().find(|listed| listed.name == name)
}

/// What using `command` can do at most, for the user deciding to install what uses it.
pub fn bound(command: &str) -> String {
    let plugin = command.split_once('.').map_or(command, |(plugin, _)| plugin);
    if let Some(manifest) = crate::bundled::manifests().into_iter().find(|manifest| manifest.name == plugin) {
        return format!("{plugin}: it can {}", manifest.about);
    }
    match crate::plugins::named(plugin).and_then(|plugin| plugin.read_manifest()) {
        Some(manifest) if manifest.uses.is_empty() => format!("{plugin}: it can do nothing but what it is"),
        Some(manifest) => format!("{plugin}: it can use {}", manifest.uses.join(", ")),
        None => format!("{plugin}: which isn't installed"),
    }
}
