use rayon::prelude::*;
use rustc_hash::FxHashSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ruff_cache::{CacheKey, CacheKeyHasher};
use ruff_linter::package::PackageRoot;
use ruff_python_ast::PythonVersion;
use ruff_python_stdlib::identifiers::is_identifier;

use crate::project::cache::{Stat, stat};

use super::resolve::normalized;
use super::startup;

#[derive(Clone)]
pub struct SearchRoots {
    pub(super) roots: Vec<PathBuf>,
    pub(super) python_version: PythonVersion,
}

impl CacheKey for SearchRoots {
    fn cache_key(&self, state: &mut CacheKeyHasher) {
        self.roots.cache_key(state);
        std::hash::Hash::hash(&self.python_version, state);
    }
}

impl SearchRoots {
    // An import can change when a file outside the run appears, disappears or moves. Include directory timestamps in
    // the resolver cache key.
    pub fn layout_key<'a>(&self, files: impl Iterator<Item = &'a Path>, hasher: &mut CacheKeyHasher) {
        Self::hash_directories(&Self::walk(&self.roots, files), hasher);
    }

    fn hash_directories(directories: &[PathBuf], hasher: &mut CacheKeyHasher) {
        let stats: Vec<Option<Stat>> = directories.par_iter().map(|directory| stat(directory)).collect();
        for (directory, stat) in directories.iter().zip(stats) {
            directory.cache_key(hasher);
            stat.cache_key(hasher);
        }
    }

    fn walk<'a>(roots: &[PathBuf], files: impl Iterator<Item = &'a Path>) -> Vec<PathBuf> {
        let mut level: Vec<PathBuf> = roots.to_vec();
        level.extend(files.filter_map(Path::parent).flat_map(|directory| {
            let root = roots.iter().find(|root| directory.starts_with(root));
            directory
                .ancestors()
                .take_while(move |ancestor| root.is_some_and(|root| ancestor.starts_with(root)))
                .map(Path::to_path_buf)
        }));
        let mut walked: FxHashSet<PathBuf> = FxHashSet::default();
        // Track link targets to break cycles. Keep traversal order stable when listing a level in parallel.
        let mut linked: FxHashSet<PathBuf> = FxHashSet::default();
        while !level.is_empty() {
            level.retain(|directory| walked.insert(directory.clone()));
            let below: Vec<(PathBuf, Option<PathBuf>)> =
                level.par_iter().flat_map_iter(|directory| importable_directories(directory)).collect();
            level = below
                .into_iter()
                .filter_map(|(path, target)| target.is_none_or(|target| linked.insert(target)).then_some(path))
                .collect();
        }
        let mut walked: Vec<PathBuf> = walked.into_iter().collect();
        walked.sort_unstable();
        walked
    }

    // The sources `private-import-path` looks for may sit outside the search roots, so include those trees in the cache key.
    pub fn probed_layout(root: &Path, hasher: &mut CacheKeyHasher) {
        let directories = Self::walk(&[root.to_path_buf(), root.join("src")], std::iter::empty());
        Self::hash_directories(&directories, hasher);
        let mut links: Vec<PathBuf> =
            directories.par_iter().flat_map_iter(|directory| module_links(directory)).collect();
        links.sort_unstable();
        for link in links {
            link.cache_key(hasher);
            link.is_file().cache_key(hasher);
        }
    }

    // ty can also resolve an import from an ancestor of the importing file inside its source root.
    pub(super) fn module_names<'a>(&self, files: impl Iterator<Item = &'a Path>) -> Option<FxHashSet<String>> {
        let mut roots: FxHashSet<&Path> = self.roots.iter().map(PathBuf::as_path).collect();
        for parent in files.filter_map(Path::parent) {
            if let Some(root) = self.roots.iter().find(|root| parent.starts_with(root)) {
                roots.extend(parent.ancestors().take_while(|at| at.starts_with(root)));
            }
        }
        let mut seen = FxHashSet::default();
        let mut todo: Vec<PathBuf> = roots.iter().map(|root| root.to_path_buf()).collect();
        let mut names = FxHashSet::default();
        while let Some(directory) = todo.pop() {
            if !seen.insert(directory.clone()) {
                continue;
            }
            let prefixes: Vec<String> = directory
                .ancestors()
                .filter(|ancestor| roots.contains(*ancestor))
                .filter_map(|root| {
                    directory
                        .strip_prefix(root)
                        .expect("an ancestor is a prefix of the directory")
                        .iter()
                        .map(module_component)
                        .collect::<Option<Vec<_>>>()
                        .map(|parts| parts.join("."))
                })
                .collect();
            let entries = fs::read_dir(&directory)
                .ok()?
                .map(|entry| entry.and_then(|entry| entry.file_type().map(|kind| (entry, kind))));
            collect_module_names(entries, &prefixes, &mut todo, &mut names)?;
        }
        Some(names)
    }

    pub fn new<'a>(settings: &ruff_workspace::Settings, packages: impl IntoIterator<Item = PackageRoot<'a>>) -> Self {
        let mut roots: Vec<PathBuf> = settings.linter.src.iter().filter(|path| path.is_dir()).cloned().collect();
        let parents: Vec<&Path> = packages.into_iter().filter_map(|package| package.path().parent()).collect();
        let known: FxHashSet<&Path> = parents.iter().copied().collect();
        for &root in &parents {
            // A package under a directory of packages alone, as `jaraco/text` in a vendor root that holds `jaraco`, is
            // imported through that namespace; a directory with scripts of its own, as `tests`, is where they run.
            let namespace = root.parent().is_some_and(|above| known.contains(above)) && !holds_scripts(root);
            if !namespace && !roots.iter().any(|known| known == root) {
                roots.push(root.to_path_buf());
            }
        }
        Self { roots, python_version: settings.linter.unresolved_target_version.linter_version() }
    }

    pub fn is_root(&self, directory: &Path) -> bool {
        self.roots.iter().any(|root| root == directory)
    }

    pub fn startup_names(&self) -> Vec<String> {
        startup::names(&self.roots)
    }

    // Modules in namespace packages can have importable names even without an __init__.py.
    pub fn module_path(&self, path: &Path) -> Option<Vec<String>> {
        self.module_paths(path).into_iter().next()
    }

    // Try the closest search root first. A module in a namespace package can have different names relative to different
    // roots.
    pub fn module_paths(&self, path: &Path) -> Vec<Vec<String>> {
        let path = normalized(path);
        let mut roots: Vec<&PathBuf> = self.roots.iter().filter(|root| path.starts_with(root)).collect();
        roots.sort_by_key(|root| std::cmp::Reverse(root.components().count()));
        roots
            .into_iter()
            .filter_map(|root| {
                path.strip_prefix(root)
                    .expect("the root is a prefix of the path")
                    .iter()
                    .map(|part| {
                        Path::new(part).file_stem().expect("a normal component has a stem").to_str().map(str::to_owned)
                    })
                    .collect()
            })
            .collect()
    }
}

fn holds_scripts(directory: &Path) -> bool {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| Path::new(&entry.file_name()).extension().is_some_and(|extension| extension == "py"))
}

fn collect_module_names(
    entries: impl Iterator<Item = io::Result<(fs::DirEntry, fs::FileType)>>,
    prefixes: &[String],
    todo: &mut Vec<PathBuf>,
    names: &mut FxHashSet<String>,
) -> Option<()> {
    for entry in entries {
        let (entry, kind) = entry.ok()?;
        let raw = entry.file_name();
        // A directory link can give every module below it another name, including through a cycle.
        if kind.is_symlink() && entry.path().is_dir() {
            return None;
        }
        let name = if kind.is_dir() {
            let Some(name) = module_component(&raw) else { continue };
            todo.push(entry.path());
            name
        } else {
            let Some(stem) =
                raw.to_str().and_then(|name| name.strip_suffix(".py").or_else(|| name.strip_suffix(".pyi")))
            else {
                continue;
            };
            stem
        };
        for prefix in prefixes {
            names.insert(if prefix.is_empty() { name.to_owned() } else { format!("{prefix}.{name}") });
        }
    }
    Some(())
}

fn module_component(name: &OsStr) -> Option<&str> {
    let name = name.to_str()?;
    let name = name.strip_suffix("-stubs").unwrap_or(name);
    is_identifier(name).then_some(name)
}

fn importable_directories(directory: &Path) -> Vec<(PathBuf, Option<PathBuf>)> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            name.to_str().is_some_and(|name| is_identifier(name.strip_suffix("-stubs").unwrap_or(name)))
        })
        .filter_map(|entry| importable(entry.path(), entry.file_type()))
        .collect()
}

fn importable(path: PathBuf, kind: io::Result<fs::FileType>) -> Option<(PathBuf, Option<PathBuf>)> {
    let kind = kind.ok()?;
    if kind.is_dir() {
        return Some((path, None));
    }
    if !kind.is_symlink() {
        return None;
    }
    let target = fs::canonicalize(&path).ok()?;
    target.is_dir().then_some((path, Some(target)))
}

// The links to a `.py` or `.pyi` file in a directory. A link's target can go away without changing any entry of the
// directory, so each link is keyed by whether it still leads to a file.
fn module_links(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_symlink()))
        .map(|entry| entry.path())
        .filter(|path| ["py", "pyi"].iter().any(|extension| path.extension() == Some(OsStr::new(extension))))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;

    use tempfile::TempDir;

    use super::{SearchRoots, collect_module_names, importable};
    use ruff_python_ast::PythonVersion;

    #[test]
    fn module_names_include_stubs_and_importers_search_roots() {
        let folder = TempDir::new().expect("create a project");
        let root = folder.path();
        let scripts = root.join("my-scripts");
        fs::create_dir_all(scripts.join("lib-stubs/parts")).expect("create the stub package");
        fs::write(scripts.join("lib-stubs/parts/mod.pyi"), "").expect("write the module stub");
        fs::write(scripts.join("consumer.py"), "").expect("write the importing file");
        fs::write(root.join("README"), "").expect("write an unrelated file");
        let search = SearchRoots { roots: vec![root.to_owned()], python_version: PythonVersion::latest() };
        let consumer = scripts.join("consumer.py");
        let names = search.module_names([consumer.as_path()].into_iter()).expect("the search roots can be listed");
        assert_eq!(
            names,
            ["lib", "lib.parts", "lib.parts.mod", "consumer"]
                .map(str::to_owned)
                .into_iter()
                .collect::<rustc_hash::FxHashSet<_>>()
        );
        fs::remove_dir_all(&scripts).expect("remove the importer's directory");
        assert!(search.module_names([consumer.as_path()].into_iter()).is_none());
    }

    #[test]
    fn unreadable_entry_invalidates_the_module_inventory() {
        let entries = std::iter::once(Err(io::Error::other("directory changed")));
        assert!(collect_module_names(entries, &[], &mut Vec::new(), &mut rustc_hash::FxHashSet::default()).is_none());
    }

    #[test]
    fn entry_whose_type_cannot_be_read_is_not_importable() {
        let folder = TempDir::new().expect("create a temporary directory");
        assert_eq!(importable(folder.path().join("gone"), Err(io::Error::other("removed"))), None);
    }

    #[cfg(unix)]
    #[test]
    fn link_is_importable_when_it_reaches_a_directory() {
        let folder = TempDir::new().expect("create a temporary directory");
        let root = fs::canonicalize(folder.path()).expect("resolve the temporary directory");
        fs::create_dir(root.join("real")).expect("create the target directory");
        fs::write(root.join("file.py"), "").expect("write the target file");
        let importable_link = |name: &str, target: &str| {
            let link = root.join(name);
            std::os::unix::fs::symlink(root.join(target), &link).expect("create a link");
            importable(link.clone(), fs::symlink_metadata(&link).map(|metadata| metadata.file_type()))
        };
        assert_eq!(
            [importable_link("pkg", "real"), importable_link("module", "file.py"), importable_link("dangling", "gone")],
            [Some((root.join("pkg"), Some(root.join("real")))), None, None]
        );
        let search = SearchRoots { roots: vec![root], python_version: PythonVersion::latest() };
        assert!(search.module_names(std::iter::empty()).is_none());
    }
}
