use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::settings::metadata::canonical_name;

// The modules each of the given distributions installs, as the project's environment records them: the active
// `VIRTUAL_ENV`, else the first `.venv` among `dirs`. Only the listed distributions are read, so a large environment
// costs a directory listing.
pub(super) fn installed_modules(dirs: &[&Path], distributions: &FxHashSet<String>) -> FxHashMap<String, Vec<String>> {
    let Some(environment) = std::env::var_os("VIRTUAL_ENV")
        .map(PathBuf::from)
        .into_iter()
        .chain(dirs.iter().map(|dir| dir.join(".venv")))
        .find(|environment| environment.join("pyvenv.cfg").is_file())
    else {
        return FxHashMap::default();
    };
    // POSIX environments keep packages under `lib/pythonX.Y/site-packages`, Windows ones under `Lib/site-packages`.
    std::fs::read_dir(environment.join("lib"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("site-packages"))
        .chain([environment.join("Lib").join("site-packages")])
        .filter_map(|site_packages| std::fs::read_dir(site_packages).ok())
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let name = canonical_name(file_name.strip_suffix(".dist-info")?.split('-').next().unwrap_or_default());
            distributions.contains(&name).then(|| (name, modules(&entry.path())))
        })
        .collect()
}

// setuptools writes the top-level names to `top_level.txt`; other backends leave them to be read from the files the
// install recorded.
fn modules(dist_info: &Path) -> Vec<String> {
    let names: BTreeSet<String> = match std::fs::read_to_string(dist_info.join("top_level.txt")) {
        Ok(text) => text.lines().filter_map(|line| line.trim().split('/').next()).map(str::to_owned).collect(),
        Err(_) => std::fs::read_to_string(dist_info.join("RECORD"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| recorded_module(line.split(',').next().unwrap_or_default()))
            .map(str::to_owned)
            .collect(),
    };
    names.into_iter().filter(|name| is_module_name(name)).map(|name| name.to_ascii_lowercase()).collect()
}

fn recorded_module(path: &str) -> Option<&str> {
    match path.split_once('/') {
        Some(("__pycache__", _)) => None,
        Some((directory, _)) => Some(directory),
        None => {
            let extension = Path::new(path).extension()?;
            ["py", "so", "pyd"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
                .then(|| path.split('.').next())
                .flatten()
        }
    }
}

// Rejects the `*.dist-info` and `*.data` folders and the `..` paths of scripts a RECORD lists beside the modules.
fn is_module_name(name: &str) -> bool {
    name.chars().next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && name.chars().all(|char| char.is_ascii_alphanumeric() || char == '_')
}
