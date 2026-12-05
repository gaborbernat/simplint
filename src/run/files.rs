use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Result;
use itertools::Itertools;
use rayon::prelude::*;
use ruff_linter::package::PackageRoot;
use ruff_python_ast::helpers::to_module_path;
use ruff_python_ast::{ModModule, PythonVersion};
use ruff_python_parser::Parsed;
use rustc_hash::{FxHashMap, FxHashSet};

use super::Resolved;
use super::conflicts::{self, Scope};
use super::digest::probed_layout_key;
use crate::lint::registry::{Rule, RuleSet};
use crate::project::environment::{Environment, Environments};
use crate::project::{Deferral, DocReferences, Parts, SearchRoots};
use crate::rules::imports::is_dependency_host;
use crate::run::cache::FileIdentity;
use crate::settings::{FileSettings, ModuleRole, Settings};

// A nested project is indexed on its own, so its files only take in the ones of their own group.
pub(super) struct ProjectInputs<'f> {
    pub(super) entry_points: Vec<(PathBuf, String)>,
    pub(super) build_hooks: Vec<(PathBuf, String)>,
    pub(super) coverage_plugins: Vec<(PathBuf, String)>,
    pub(super) coverage_paths: Vec<(PathBuf, PathBuf)>,
    pub(super) duplicate_statements: Option<usize>,
    pub(super) probed: Option<u64>,
    pub(super) roles: FxHashMap<&'f Path, ModuleRole>,
    pub(super) test_modules: FxHashSet<&'f Path>,
    pub(super) distribution_roots: FxHashMap<&'f Path, &'f Path>,
    pub(super) dependency_hosts: FxHashSet<&'f Path>,
    // Each project root whose files a rule that reads installed packages checks, with the environment it found, if any.
    pub(super) environments: Vec<(PathBuf, Option<Arc<Environment>>)>,
}

impl<'f> ProjectInputs<'f> {
    pub(super) fn of(
        files: &'f [RunFile<'f>],
        roots: &SearchRoots,
        environments: &Environments,
        cwd: &Path,
        parts: Parts,
    ) -> Result<Self> {
        let linted: Vec<&RunFile> = files.iter().filter(|file| file.linted).collect();
        let settings: Vec<&Settings> = linted
            .iter()
            .map(|file| file.settings.project)
            .unique_by(|settings| std::ptr::from_ref(*settings))
            .collect();
        let environments = linted
            .iter()
            .filter(|file| parts.has(Parts::LOAD_EFFECTS) && file.settings.rules.overlaps(RuleSet::environment()))
            .map(|file| file.settings.project)
            .unique_by(|settings| std::ptr::from_ref(*settings))
            .map(|settings| Ok((settings.root.clone(), environments.of(&settings.knobs.python, &settings.root, cwd)?)))
            .collect::<Result<_>>()?;
        Ok(Self {
            entry_points: by_project(&settings, |settings| &settings.metadata.entry_points),
            build_hooks: settings
                .iter()
                .flat_map(|settings| settings.build_hooks.iter().cloned())
                .sorted_unstable()
                .dedup()
                .collect(),
            coverage_plugins: by_project(&settings, |settings| &settings.coverage.modules),
            coverage_paths: by_project(&settings, |settings| &settings.coverage.search_paths),
            duplicate_statements: duplicate_window(&linted, rules_of(&linted)),
            probed: probed_layout_key(&linted),
            roles: module_roles(files, roots),
            test_modules: files
                .iter()
                .filter(|file| file.settings.is_test)
                .map(|file| file.absolute.as_path())
                .collect(),
            distribution_roots: files
                .iter()
                .map(|file| (file.absolute.as_path(), file.settings.project.project_dir.as_path()))
                .collect(),
            dependency_hosts: linted
                .iter()
                .filter(|file| {
                    file.settings.rules.contains(Rule::UnusedDependency)
                        && is_dependency_host(file.settings.project, file.module_path.as_deref(), file.settings.is_test)
                })
                .map(|file| file.absolute.as_path())
                .collect(),
            environments,
        })
    }
}

// Each project's items paired with its directory, so two projects naming the same item keep both.
fn by_project<T: Clone + Ord>(settings: &[&Settings], items: impl Fn(&Settings) -> &Vec<T>) -> Vec<(PathBuf, T)> {
    settings
        .iter()
        .flat_map(|settings| items(settings).iter().map(|item| (settings.project_dir.clone(), item.clone())))
        .sorted_unstable()
        .dedup()
        .collect()
}

// The fewest statements a duplicate block spans: each file reports the blocks its own setting allows, so the index
// finds the shortest any file asks for. `None` when no file checks for duplicate code, whose statements the facts then
// lack.
fn duplicate_window(files: &[&RunFile], rules: RuleSet) -> Option<usize> {
    if !rules.contains(Rule::DuplicateCode) {
        return None;
    }
    files.iter().map(|file| file.settings.project.knobs.min_duplicate_statements).min()
}

// Where each file sits in its library's public API, by the first of the names the file imports as, from its package or
// from a search root, that an API package holds. Unlinted files count too: an `__init__.py` Ruff's `lint.exclude`
// leaves out still re-exports public names.
fn module_roles<'s>(files: &'s [RunFile<'_>], roots: &SearchRoots) -> FxHashMap<&'s Path, ModuleRole> {
    files
        .par_iter()
        .map(|file| {
            let settings = file.settings.project;
            let is_test = file.settings.is_test;
            let roles: Vec<ModuleRole> = file
                .module_path
                .iter()
                .cloned()
                .chain(roots.module_paths(file.path))
                .map(|module_path| settings.api.role(Some(&module_path), is_test))
                .collect();
            let role = roles.iter().copied().find(|role| role.public).or_else(|| roles.first().copied());
            (file.absolute.as_path(), role.unwrap_or_else(|| settings.api.role(None, is_test)))
        })
        .collect()
}

// Keep both import paths for the index. A namespace package can resolve relative imports through a search root even
// when Ruff finds no package around the file.
pub(super) struct RunFile<'a> {
    pub(super) first_parse: OnceLock<Box<WorkerParse>>,
    pub(super) path: &'a Path,
    // The path the index keys the file by. The run's paths may be relative to the working directory, so they are made
    // absolute once here rather than at every lookup.
    pub(super) absolute: PathBuf,
    pub(super) settings: FileSettings<'a>,
    pub(super) ruff: &'a ruff_workspace::Settings,
    pub(super) ruff_config: Option<&'a Path>,
    pub(super) package: Option<PackageRoot<'a>>,
    pub(super) module_path: Option<Vec<String>>,
    pub(super) importable: Option<Vec<String>>,
    pub(super) sibling_init: bool,
    pub(super) at: usize,
    pub(super) linted: bool,
    // The directory of the nested project the file is in, which the index of the run keeps apart from the rest.
    pub(super) nested: Option<PathBuf>,
}

pub(super) struct WorkerParse {
    pub(super) worker: usize,
    pub(super) syntax: Mutex<Option<(String, Parsed<ModModule>)>>,
}

impl<'a> RunFile<'a> {
    pub(super) fn identity(&self) -> FileIdentity<'_> {
        FileIdentity {
            settings: &self.settings,
            ruff: &self.ruff.linter,
            module_path: self.module_path.as_ref(),
            sibling_init: self.sibling_init,
        }
    }

    pub(super) fn new(
        path: &'a Path,
        settings: &'a Settings,
        ruff: &'a ruff_workspace::Settings,
        ruff_config: Option<&'a Path>,
        package: Option<PackageRoot<'a>>,
        roots: &SearchRoots,
        initializers: Option<&mut FxHashMap<&'a Path, bool>>,
    ) -> Self {
        let module_path = package.and_then(|package| match package.path().parent() {
            // A package in a namespace below a search root is named from that root, as `jaraco.functools` is.
            Some(parent) if !roots.is_root(parent) => roots.module_path(path),
            _ => to_module_path(package.path(), path),
        });
        let importable = if module_path.is_none() { roots.module_path(path) } else { None };
        let settings = FileSettings::new(settings, ruff, path);
        // A namespace package has no `__init__.py`, which a fingerprint and a rule read only when a rule asks.
        let sibling_init = settings.rules.overlaps(RuleSet::sibling_init()) && has_sibling_init(path, initializers);
        let nested = settings.project.nested.then(|| settings.project.root.clone());
        Self {
            path,
            // Ruff's walk and `check_stdin` hand over absolute paths, which only need normalizing.
            absolute: std::path::absolute(path).expect("a run's file paths are absolute"),
            settings,
            ruff,
            ruff_config,
            package,
            module_path,
            importable,
            sibling_init,
            first_parse: OnceLock::new(),
            at: 0,
            linted: true,
            nested,
        }
    }
}

fn has_sibling_init<'a>(path: &'a Path, initializers: Option<&mut FxHashMap<&'a Path, bool>>) -> bool {
    let probe = || path.with_file_name("__init__.py").is_file();
    match initializers {
        Some(directories) => *directories.entry(path.parent().unwrap_or(path)).or_insert_with(probe),
        None => probe(),
    }
}

pub(super) struct Plan {
    pub(super) rules: RuleSet,
    pub(super) parts: Parts,
}

impl Plan {
    pub(super) fn of(linted: &[&RunFile], resolved: &Resolved) -> Result<Self> {
        ensure_compatible(linted, resolved)?;
        let rules = rules_of(linted);
        let parts = wanted_parts(rules);
        let parts = if linted.iter().any(|file| requires_lazy_modules(&file.settings)) {
            parts.with(Parts::EVERY_IMPORT)
        } else {
            parts
        };
        let parts = if linted.iter().any(|file| checks_deferred(&file.settings)) {
            parts.with(Parts::DEFERRED_IMPORTS)
        } else {
            parts
        };
        Ok(Self { rules, parts })
    }
}

// `missing-lazy-module` may then list any module-level import of a file that defers nothing yet.
fn requires_lazy_modules(settings: &FileSettings) -> bool {
    lists_lazy_modules(settings) && settings.project.knobs.require_lazy_modules
}

// From Python 3.15 `missing-lazy-module` leaves `__lazy_modules__` to the `lazy` keyword.
fn lists_lazy_modules(settings: &FileSettings) -> bool {
    settings.rules.contains(Rule::MissingLazyModule) && settings.from_ruff.target_version < PythonVersion::PY315
}

// Whether a rule of the file checks what the file defers.
fn checks_deferred(settings: &FileSettings) -> bool {
    lists_lazy_modules(settings)
        || settings.rules.overlaps(RuleSet::from_rules([
            Rule::SideEffectLazyImport,
            Rule::UncertainLazyImport,
            Rule::OrderDependentLazyImport,
        ]))
}

// Whether a linted file gives the load-effect rules anything to look at: what it defers to the rules that check
// deferred imports, and the imports a `TYPE_CHECKING` test guards to `up-type-checking-lazy-import`. `deferral` reads
// the file, so it runs only when the settings alone do not decide.
pub(super) fn needs_load_facts(settings: &FileSettings, deferral: impl FnOnce() -> Option<Deferral>) -> bool {
    let checks_deferred = checks_deferred(settings);
    let makes_guarded_lazy = settings.rules.contains(Rule::TypeCheckingLazyImport);
    requires_lazy_modules(settings)
        || (checks_deferred || makes_guarded_lazy)
            && deferral().is_some_and(|deferral| deferral.needs_facts(checks_deferred, makes_guarded_lazy))
}

fn rules_of(files: &[&RunFile]) -> RuleSet {
    files.iter().fold(RuleSet::default(), |rules, file| rules.union(file.settings.rules))
}

fn ensure_compatible(files: &[&RunFile], resolved: &Resolved) -> Result<()> {
    let scopes = files
        .iter()
        .map(|file| Scope {
            path: file.path,
            settings: &file.settings,
            ruff: file.ruff,
            ruff_config: file.ruff_config,
            package: file.package,
        })
        .collect_vec();
    conflicts::ensure_compatible(&scopes, resolved.names_rules())
}

// The facts the run's rules read, which only those rules' runs need collected.
fn wanted_parts(rules: RuleSet) -> Parts {
    rules.iter().fold(Parts::default(), |parts, rule| parts.with(rule.fact_parts()))
}

// What the documentation of each project names, by the nested project its files are in (`None` for the run's project).
// A project reads the pages under its own roots, so a name one project's pages give does not count in another.
pub(super) type Documentation = FxHashMap<Option<PathBuf>, DocReferences>;

// What the documentation of each project with a `pyproject.toml` names, read only when a rule that asks is on. The
// run's project `main` leaves the nested projects' pages to them.
pub(super) fn documentation(
    files: &[&RunFile],
    main: &Path,
    rules: RuleSet,
    cache_dir: Option<&Path>,
) -> Documentation {
    if !rules.overlaps(RuleSet::documentation()) {
        return Documentation::default();
    }
    let mut roots: FxHashMap<Option<PathBuf>, Vec<(&Path, &ruff_workspace::Settings)>> = FxHashMap::default();
    for file in files.iter().filter(|file| file.settings.project.path.is_some()) {
        roots.entry(file.nested.clone()).or_default().push((file.settings.project.root.as_path(), file.ruff));
    }
    roots
        .into_iter()
        .map(|(project, roots)| {
            let roots = roots.into_iter().unique_by(|(root, _)| *root);
            (project, DocReferences::collect(roots, main, cache_dir))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use rustc_hash::FxHashMap;

    use super::has_sibling_init;

    #[test]
    fn siblings_share_package_status_only_within_their_directory() {
        let root = tempfile::tempdir().expect("temporary directory");
        let package = root.path().join("package");
        std::fs::create_dir(&package).expect("create package");
        std::fs::write(package.join("__init__.py"), "").expect("write initializer");
        let files = [package.join("a.py"), root.path().join("a.py"), package.join("b.py"), root.path().join("b.py")];
        let mut directories = FxHashMap::default();
        assert_eq!(
            files.each_ref().map(|path| has_sibling_init(path, Some(&mut directories))),
            [true, false, true, false]
        );
    }
}
