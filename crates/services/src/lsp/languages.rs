use std::path::{Path, PathBuf};

pub(super) struct Language {
    pub(super) id: &'static str,
    pub(super) extensions: &'static [&'static str],
    pub(super) servers: &'static [&'static [&'static str]],
    pub(super) roots: &'static [&'static str],
}

pub(super) const LANGUAGES: &[Language] = &[
    Language { id: "rust", extensions: &["rs"], servers: &[&["rust-analyzer"]], roots: &["Cargo.toml"] },
    Language {
        id: "cpp",
        extensions: &["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "m", "mm"],
        servers: &[&["clangd"]],
        roots: &["compile_commands.json", "compile_flags.txt", ".clangd", ".git"],
    },
    Language { id: "swift", extensions: &["swift"], servers: &[&["sourcekit-lsp"]], roots: &["Package.swift", ".git"] },
    Language {
        id: "python",
        extensions: &["py", "pyi"],
        servers: &[&["basedpyright-langserver", "--stdio"], &["pyright-langserver", "--stdio"], &["pylsp"]],
        roots: &["pyproject.toml", "setup.py", "setup.cfg", ".git"],
    },
    Language {
        id: "typescript",
        extensions: &["ts", "tsx", "js", "jsx", "mjs", "cjs"],
        servers: &[&["typescript-language-server", "--stdio"]],
        roots: &["tsconfig.json", "jsconfig.json", "package.json", ".git"],
    },
    Language { id: "go", extensions: &["go"], servers: &[&["gopls"]], roots: &["go.mod", ".git"] },
    Language { id: "typst", extensions: &["typ"], servers: &[&["tinymist"]], roots: &[".git"] },
    Language { id: "lean", extensions: &["lean"], servers: &[&["lake", "serve"]], roots: &["lakefile.lean", "lakefile.toml", "lean-toolchain"] },
];

/// The language a code block's `lang` names: its id, an extension, or a common name.
pub(super) fn language_named(lang: &str) -> Option<&'static Language> {
    let lang = lang.trim().to_ascii_lowercase();
    let lang = match lang.as_str() {
        "c++" => "cpp",
        "javascript" => "js",
        "objc" | "objective-c" => "m",
        "golang" => "go",
        other => other,
    };
    LANGUAGES.iter().find(|language| language.id == lang || language.extensions.contains(&lang))
}

pub(super) fn resolve(path: &Path) -> PathBuf {
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    match path.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) if path.is_relative() => home().join(path),
        Err(_) => path.to_path_buf(),
    }
}

pub(super) fn language_of(path: &Path) -> Option<&'static Language> {
    let extension = path.extension()?.to_str()?;
    LANGUAGES.iter().find(|language| language.extensions.contains(&extension))
}

/// Where `word` starts in `line`, of its places the nearest `column`; `column` if it isn't there.
pub(super) fn nearest(line: &str, word: &str, column: usize) -> usize {
    let chars: Vec<char> = line.chars().collect();
    let wanted: Vec<char> = word.chars().collect();
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    if wanted.is_empty() || wanted.len() > chars.len() {
        return column.min(chars.len());
    }
    let starts = (0..=chars.len() - wanted.len()).filter(|&at| {
        chars[at..at + wanted.len()] == wanted[..] && (at == 0 || !ident(chars[at - 1])) && chars.get(at + wanted.len()).is_none_or(|&c| !ident(c))
    });
    starts.min_by_key(|&at| (at as isize - column as isize).unsigned_abs()).unwrap_or(column.min(chars.len()))
}

/// The folder a project's in: for Rust the outermost Cargo.toml with a workspace, or else the
/// nearest of the language's markers.
pub(super) fn root(language: &Language, path: &Path) -> PathBuf {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let has = |dir: &Path, marker: &str| dir.join(marker).exists();
    if language.id == "rust"
        && let Some(workspace) =
            folder.ancestors().filter(|dir| std::fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|toml| toml.contains("[workspace]"))).last()
    {
        return workspace.to_path_buf();
    }
    language.roots.iter().find_map(|marker| folder.ancestors().find(|dir| has(dir, marker))).unwrap_or(folder).to_path_buf()
}

pub(super) fn found(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&crate::claude::login_path()).map(|dir| dir.join(program)).find(|path| path.is_file())
}

pub(super) fn installed(language: &Language) -> bool {
    language.servers.iter().any(|command| found(command[0]).is_some())
}
