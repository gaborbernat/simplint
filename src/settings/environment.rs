use std::collections::BTreeSet;
use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::project::environment::{Lookup, locate};
use crate::settings::Python;
use crate::settings::metadata::canonical_name;

// The modules each of the given distributions installs, as the project's environment records them. Only the listed
// distributions are read, so a large environment costs a directory listing, and a project that lists none looks for no
// environment. A setting that names no environment fails only the runs that read installed modules for lazy imports, so
// here it, like a broken environment, leaves each distribution matched by name. ty resolves only a relative path an
// environment variable holds against the directory it is given, and an activation sets an absolute one.
pub(super) fn installed_modules(
    python: Option<&Python>,
    root: &Path,
    distributions: &FxHashSet<String>,
) -> FxHashMap<String, Vec<String>> {
    let Some(Lookup::Found(environment)) =
        python.filter(|_| !distributions.is_empty()).map(|python| locate(python, root, root))
    else {
        return FxHashMap::default();
    };
    environment
        .site_packages()
        .iter()
        .filter_map(|site_packages| std::fs::read_dir(site_packages.as_std_path()).ok())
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
