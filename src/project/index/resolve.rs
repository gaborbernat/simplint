use itertools::Itertools;
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use rayon::prelude::*;
use ruff_db::Db as _;
use ruff_db::files::{File, system_path_to_file};
use ruff_db::system::{OsSystem, System, SystemPathBuf};
use ruff_graph::{ModuleDb, ResolverEnvironment, resolve_search_paths};
use ruff_python_ast::PythonVersion;
use ruff_text_size::TextRange;
use ty_module_resolver::{
    ImportingFile, Module, ModuleName, SearchPathSettings, SearchPaths, UseDefaultStrategy, resolve_module,
    resolve_module_confident, resolve_real_module, resolve_real_module_confident,
};

use crate::project::constructors::{NameUse, UseKind};
use crate::project::facts::{
    Callee, Channel, Channels, ImportBinding, ImportSite, LoadEffects, ModuleNames, Signature,
};
use crate::project::{Ending, FileFacts, Parts, is_stub};
use crate::syntax::{is_stdlib_root, last_dotted_segment, module_and_packages, top_level};

use super::call_targets::{CallTargets, Target};
use super::reach::last_name;
use super::{FileId, FileIds, SearchRoots};

// Fixes keep the file list intact, so only rewritten files need their imports resolved again.
pub struct ImportResolver {
    pub(super) search: SearchRoots,
    pub(super) db: ModuleDb,
    pub(super) paths: SearchPaths,
    // The search paths each entry point's project resolves its modules with, keyed by the project's directory. A flat
    // layout keeps its modules in that directory, which is not a source root unless `src` names it.
    pub(super) entry_paths: FxHashMap<PathBuf, SearchPaths>,
    // The search paths each coverage plugin's project resolves its plugin modules with, keyed by the project's
    // directory: its own, and the `pythonpath` and `extra-paths` its tools configure. Entry points do not search these.
    pub(super) coverage_paths: FxHashMap<PathBuf, SearchPaths>,
    // For each project root, the source roots with its environment's `site-packages`, if it found one. Only a module a
    // lazy import defers is looked up there, so what the other rules resolve stays the run's own.
    pub(super) environments: Vec<(PathBuf, Option<SearchPaths>)>,
    pub(super) python_version: PythonVersion,
    pub(super) names: FxHashSet<String>,
    // The module names the last round's files may import from the run, as `SearchRoots::module_names` gives them.
    candidates: Option<FxHashSet<String>>,
    pub(super) files: Arc<FileIds>,
    pub(super) modules: FxHashMap<FileId, ModuleFacts<FileId>>,
}

impl ImportResolver {
    pub fn new<'a>(
        cwd: &Path,
        roots: &SearchRoots,
        entry_roots: impl IntoIterator<Item = &'a Path>,
        coverage: impl IntoIterator<Item = (&'a Path, &'a Path)>,
        environments: impl IntoIterator<Item = (&'a Path, Option<&'a [SystemPathBuf]>)>,
    ) -> Result<Self> {
        let cwd = SystemPathBuf::from_path_buf(cwd.to_path_buf())
            .map_err(|path| anyhow::anyhow!("{} is not a UTF-8 path", path.display()))?;
        let system = OsSystem::new(cwd);
        let src_roots: Vec<SystemPathBuf> =
            roots.roots.iter().filter_map(|root| SystemPathBuf::from_path_buf(root.clone()).ok()).collect();
        let paths = search_paths(&system, src_roots.clone());
        // Like the source roots, a non-UTF-8 directory is no search path, so its entry points stay unresolved.
        let entry_paths: FxHashMap<_, _> = entry_roots
            .into_iter()
            .unique()
            .filter_map(|root| {
                SystemPathBuf::from_path_buf(root.to_path_buf()).ok().map(|system_root| {
                    let search_roots = src_roots.iter().cloned().chain([system_root]).collect();
                    (root.to_path_buf(), search_paths(&system, search_roots))
                })
            })
            .collect();
        let coverage_paths: FxHashMap<_, _> = coverage
            .into_iter()
            .into_group_map()
            .into_iter()
            .map(|(root, directories)| {
                let search_roots = src_roots
                    .iter()
                    .cloned()
                    .chain(
                        directories
                            .into_iter()
                            .filter_map(|directory| SystemPathBuf::from_path_buf(directory.to_path_buf()).ok()),
                    )
                    .collect();
                (root.to_path_buf(), search_paths(&system, search_roots))
            })
            .collect();
        let db = ModuleDb::new(system);
        // The `site-packages` directories were found as the run started; ty passes over one removed since.
        let environments: Vec<(PathBuf, Option<SearchPaths>)> = environments
            .into_iter()
            .map(|(root, site_packages)| {
                let paths = site_packages.map(|site_packages| {
                    let mut settings = SearchPathSettings::new(src_roots.clone());
                    settings.site_packages_paths = site_packages.to_vec();
                    let Ok(paths) = settings.to_search_paths(db.system(), db.vendored(), &UseDefaultStrategy);
                    paths
                });
                (root.to_path_buf(), paths)
            })
            .collect();
        paths.try_register_static_roots(&db);
        let registered = entry_paths
            .values()
            .chain(coverage_paths.values())
            .chain(environments.iter().filter_map(|(_, paths)| paths.as_ref()));
        for paths in registered {
            paths.try_register_static_roots(&db);
        }
        Ok(Self {
            search: roots.clone(),
            db,
            paths,
            entry_paths,
            coverage_paths,
            environments,
            python_version: roots.python_version,
            names: FxHashSet::default(),
            candidates: None,
            files: Arc::default(),
            modules: FxHashMap::default(),
        })
    }

    // Only a file with diagnostics gets fixed, and such a file parsed, so the index resolved it.
    pub fn forget(&mut self, path: &Path) {
        let id = self.files.get(path).expect("a fixed file was indexed");
        self.modules.remove(&id);
    }

    pub fn release(&mut self, ending: Ending) {
        ending.end(std::mem::take(&mut self.modules));
    }

    pub(super) fn resolve(&mut self, files: &[(&Path, &FileFacts)]) -> Vec<FileId> {
        const GROUP: usize = 64;
        // A `name-stubs` package provides the module `name`, so its stripped name counts too.
        for (path, _) in files {
            for part in *path {
                let name = Path::new(part).file_stem().and_then(|stem| stem.to_str());
                self.names.extend(name.map(|name| name.strip_suffix("-stubs").unwrap_or(name).to_owned()));
            }
        }
        let ids: Vec<FileId> = files.iter().map(|(path, _)| FileIds::intern(&mut self.files, path)).collect();
        // Files in one directory share the same ancestors for import resolution. Split large directories into several
        // jobs so one worker does not handle the whole directory.
        let mut directories: FxHashMap<&Path, Vec<usize>> = FxHashMap::default();
        for (index, (path, _)) in files.iter().enumerate() {
            if !self.modules.contains_key(&ids[index]) {
                let directory = path.parent().unwrap_or(Path::new(""));
                directories.entry(directory).or_default().push(index);
            }
        }
        let groups: Vec<&[usize]> = directories.values().flat_map(|group| group.chunks(GROUP)).collect();
        let (python_version, paths, names, environments) =
            (self.python_version, &self.paths, &self.names, &self.environments);
        let run_paths: FxHashSet<PathBuf> = files.iter().map(|(path, _)| path.to_path_buf()).collect();
        let mut namesakes: FxHashMap<&str, Vec<&PathBuf>> = FxHashMap::default();
        for path in &run_paths {
            if let Some(name) = last_name(path) {
                namesakes.entry(name).or_default().push(path);
            }
        }
        let candidates = self.search.module_names(files.iter().map(|(path, _)| *path));
        let run = RunFiles { names, paths: &run_paths, namesakes: &namesakes, candidates: candidates.as_ref() };
        // The database is not `Sync`, so each worker resolves with its own clone, which shares the cached results.
        let fresh: Vec<Vec<(FileId, ModuleFacts<PathBuf>)>> = groups
            .par_iter()
            .map_with(self.db.clone(), |db, group| {
                let environment = ResolverEnvironment::new(db, python_version, paths.clone());
                let installed: Vec<(&Path, Option<ResolverEnvironment>)> = environments
                    .iter()
                    .map(|(root, paths)| {
                        let found =
                            paths.as_ref().map(|paths| ResolverEnvironment::new(db, python_version, paths.clone()));
                        (root.as_path(), found)
                    })
                    .collect();
                let cache = RefCell::new(FxHashMap::default());
                group
                    .iter()
                    .map(|&index| {
                        let (path, facts) = files[index];
                        // A file's settings are those of the deepest project root above it.
                        let installed = installed
                            .iter()
                            .filter(|(root, _)| path.starts_with(root))
                            .max_by_key(|(root, _)| root.components().count())
                            .and_then(|(_, found)| *found);
                        let resolvers = Resolvers { run: environment, installed };
                        let facts = ModuleFacts::resolve(db, resolvers, python_version, path, facts, run, &cache);
                        (ids[index], facts)
                    })
                    .collect()
            })
            .collect();
        for (id, facts) in fresh.into_iter().flatten() {
            self.modules.insert(id, facts.map_files(|path| FileIds::intern(&mut self.files, &path)));
        }
        self.candidates = candidates;
        ids
    }

    // Where the names a file's function bodies call are defined, resolved as the file's own facts are.
    pub(super) fn body_targets(&self, path: &Path, callees: &[Callee]) -> Vec<Target<PathBuf>> {
        let environment = ResolverEnvironment::new(&self.db, self.python_version, self.paths.clone());
        let importing = SystemPathBuf::from_path_buf(path.to_path_buf())
            .ok()
            .and_then(|path| system_path_to_file(&self.db, path).ok());
        let resolved = |module: &str| {
            may_be_in_run(&self.names, self.candidates.as_ref(), module)
                .then(|| resolve(&self.db, environment, importing, module))
                .flatten()
        };
        callees.iter().map(|callee| Target::called(callee, path, &resolved)).collect()
    }
}

pub(super) struct UnreachedPath {
    pub(super) package: PathBuf,
    pub(super) last: String,
    pub(super) names: Vec<String>,
}

pub(super) struct Resolved<F> {
    pub(super) files: Vec<(F, Vec<String>)>,
    pub(super) unreached: Vec<UnreachedPath>,
}

pub(super) type ClassKey = (FileId, String);

pub(super) type ClassBase<F = FileId> = (Option<F>, String, String);

#[derive(Clone, Copy)]
pub(super) struct RunFiles<'a> {
    candidates: Option<&'a FxHashSet<String>>,
    names: &'a FxHashSet<String>,
    paths: &'a FxHashSet<PathBuf>,
    namesakes: &'a FxHashMap<&'a str, Vec<&'a PathBuf>>,
}

// Owns its names, since it outlives the facts of a round. `F` is a file's path, or its id once the id table knows it.
pub(super) struct ModuleFacts<F> {
    pub(super) constructors: Vec<(F, Vec<NameUse>)>,
    pub(super) names: Channels<Resolved<F>>,
    pub(super) bindings: Vec<(F, ImportBinding)>,
    pub(super) stars: Vec<F>,
    pub(super) unresolved_stars: Vec<String>,
    // The names the file imports or reads from modules that resolve to no file of the run, which may be definitions of
    // the run under a name simplint cannot resolve, as CPython's frozen `_frozen_importlib_external` is.
    pub(super) unresolved_names: Vec<String>,
    pub(super) modules: Vec<(String, String, F)>,
    pub(super) values: Vec<F>,
    pub(super) dynamic: Vec<F>,
    pub(super) caught: Vec<(F, String)>,
    pub(super) class_tuples: Vec<(String, Vec<(F, String)>)>,
    pub(super) classes: Vec<(String, Vec<ClassBase<F>>, Vec<String>)>,
    pub(super) functions: Vec<String>,
    pub(super) signatures: Vec<Signature>,
    pub(super) plain_modules: Vec<(String, String, F)>,
    pub(super) runtime: Vec<(F, TextRange)>,
    // The modules whose runtime import runs a file of the run.
    pub(super) runtime_modules: Vec<String>,
    pub(super) computed_writes: Vec<F>,
    pub(super) written: Vec<(F, Vec<String>)>,
    // The names of `written` set to anything but a literal of builtin values.
    pub(super) rebound: Vec<(F, Vec<String>)>,
    // The variables whose object the module fills with anything but literals, which then holds any object.
    pub(super) filled: Vec<(F, Vec<String>)>,
    pub(super) loading: LoadTargets<F>,
    pub(super) calls: CallTargets<F>,
}

// The files a module's load-time effects involve.
pub(super) struct LoadTargets<F> {
    // The run's modules, and their packages, that a module-level import of the file may defer.
    pub(super) deferrable: Vec<(String, F)>,
    // The installed modules, and their packages, a module-level import of the file may defer, which no file of the run
    // provides.
    pub(super) installed: Vec<(String, F)>,
    // Whether one of those imports names a module outside the run, which an environment may provide, found or not.
    pub(super) outside_run: bool,
    // The classes whose `__subclasses__()` the file calls.
    pub(super) walked: Vec<WalkedClass<F>>,
}

// A class whose `__subclasses__()` a file calls: the module the file names it from, the file that defines or re-exports
// it there, and its name in that module.
pub(super) struct WalkedClass<F> {
    pub(super) module: String,
    pub(super) file: F,
    pub(super) class: String,
}

impl LoadTargets<PathBuf> {
    fn resolve<'f, 'db>(
        effects: &'f LoadEffects,
        resolved: &impl Fn(&'f str) -> Option<PathBuf>,
        installed: Option<(&'db ModuleDb, ResolverEnvironment<'db>)>,
    ) -> Self {
        let mut targets = Self {
            deferrable: Vec::new(),
            installed: Vec::new(),
            outside_run: false,
            walked: effects
                .walked
                .iter()
                .filter_map(|(module, class)| {
                    Some(WalkedClass { module: module.clone(), file: resolved(module)?, class: class.clone() })
                })
                .collect(),
        };
        for module in with_packages(&effects.deferrable) {
            if is_stdlib_root(PythonVersion::latest().minor, module) {
                continue;
            }
            if let Some(file) = resolved(module) {
                targets.deferrable.push((module.to_owned(), file));
                continue;
            }
            targets.outside_run = true;
            if let Some(file) = installed.and_then(|(db, environment)| installed_file(db, environment, module)) {
                targets.installed.push((module.to_owned(), file));
            }
        }
        targets
    }
}

impl<F> LoadTargets<F> {
    fn map_files<G>(self, mut to: impl FnMut(F) -> G) -> LoadTargets<G> {
        LoadTargets {
            deferrable: self.deferrable.into_iter().map(|(module, file)| (module, to(file))).collect(),
            installed: self.installed.into_iter().map(|(module, file)| (module, to(file))).collect(),
            outside_run: self.outside_run,
            walked: self
                .walked
                .into_iter()
                .map(|WalkedClass { module, file, class }| WalkedClass { module, file: to(file), class })
                .collect(),
        }
    }
}

impl<F> Resolved<F> {
    fn map_files<G>(self, mut to: impl FnMut(F) -> G) -> Resolved<G> {
        Resolved {
            files: self.files.into_iter().map(|(file, names)| (to(file), names)).collect(),
            unreached: self.unreached,
        }
    }
}

impl<F> ModuleFacts<F> {
    fn map_files<G>(self, mut to: impl FnMut(F) -> G) -> ModuleFacts<G> {
        ModuleFacts {
            constructors: self.constructors.into_iter().map(|(file, uses)| (to(file), uses)).collect(),
            names: self.names.map(|resolved| resolved.map_files(&mut to)),
            bindings: self.bindings.into_iter().map(|(file, binding)| (to(file), binding)).collect(),
            stars: self.stars.into_iter().map(&mut to).collect(),
            unresolved_stars: self.unresolved_stars,
            unresolved_names: self.unresolved_names,
            modules: self.modules.into_iter().map(|(bound, module, file)| (bound, module, to(file))).collect(),
            values: self.values.into_iter().map(&mut to).collect(),
            dynamic: self.dynamic.into_iter().map(&mut to).collect(),
            caught: self.caught.into_iter().map(|(file, name)| (to(file), name)).collect(),
            class_tuples: self
                .class_tuples
                .into_iter()
                .map(|(name, classes)| (name, classes.into_iter().map(|(file, class)| (to(file), class)).collect()))
                .collect(),
            classes: self
                .classes
                .into_iter()
                .map(|(name, bases, methods)| {
                    let bases = bases.into_iter().map(|(file, module, base)| (file.map(&mut to), module, base));
                    (name, bases.collect(), methods)
                })
                .collect(),
            functions: self.functions,
            signatures: self.signatures,
            plain_modules: self
                .plain_modules
                .into_iter()
                .map(|(bound, module, file)| (bound, module, to(file)))
                .collect(),
            runtime: self.runtime.into_iter().map(|(file, range)| (to(file), range)).collect(),
            runtime_modules: self.runtime_modules,
            computed_writes: self.computed_writes.into_iter().map(&mut to).collect(),
            written: self.written.into_iter().map(|(file, names)| (to(file), names)).collect(),
            rebound: self.rebound.into_iter().map(|(file, names)| (to(file), names)).collect(),
            filled: self.filled.into_iter().map(|(file, names)| (to(file), names)).collect(),
            loading: self.loading.map_files(&mut to),
            calls: self.calls.map_files(&mut to),
        }
    }
}

impl RunFiles<'_> {
    fn found(self, db: &ModuleDb, environment: ResolverEnvironment<'_>, importing: Option<File>, module: &str) -> bool {
        is_stdlib_root(PythonVersion::latest().minor, module)
            || (is_candidate(self.candidates, module)
                && ModuleName::new(module).is_some_and(|name| locate(db, environment, importing, &name).is_some()))
    }
}

// Whether the module may be a file of the run, so that the resolver is worth asking: a file of the run is named after
// its top name, and the round's candidates, when it has them, list it.
fn may_be_in_run(names: &FxHashSet<String>, candidates: Option<&FxHashSet<String>>, module: &str) -> bool {
    names.contains(top_level(module)) && is_candidate(candidates, module)
}

fn is_candidate(candidates: Option<&FxHashSet<String>>, module: &str) -> bool {
    candidates.is_none_or(|names| names.contains(module))
}

// Where a file's imports resolve: the run's search paths, and for the modules a lazy import defers, those with the
// environment of the file's project, when it found one.
#[derive(Clone, Copy)]
struct Resolvers<'db> {
    run: ResolverEnvironment<'db>,
    installed: Option<ResolverEnvironment<'db>>,
}

impl ModuleFacts<PathBuf> {
    fn resolve<'f>(
        db: &ModuleDb,
        resolvers: Resolvers<'_>,
        python_version: PythonVersion,
        path: &Path,
        facts: &'f FileFacts,
        run: RunFiles,
        cache: &RefCell<FxHashMap<&'f str, Option<PathBuf>>>,
    ) -> Self {
        let Resolvers { run: environment, installed } = resolvers;
        let own = path.to_path_buf();
        let importing =
            SystemPathBuf::from_path_buf(own.clone()).ok().and_then(|path| system_path_to_file(db, path).ok());
        // The files of a directory name most modules several times, in imports, references and dataclass uses.
        let cached = |module: &'f str| -> Option<PathBuf> {
            if let Some(file) = cache.borrow().get(module) {
                return file.clone();
            }
            let file = resolve(db, environment, importing, module);
            cache.borrow_mut().insert(module, file.clone());
            file
        };
        let resolve_cached = |module: &'f str| is_candidate(run.candidates, module).then(|| cached(module)).flatten();
        // A module whose top name no file of the run is named after resolves outside the run, so the resolver is not
        // asked. A star import is the exception: it needs to tell an unresolved module from one outside the run.
        let found = |module: &str| run.found(db, environment, importing, module);
        let resolved = |module: &'f str| -> Option<PathBuf> {
            may_be_in_run(run.names, run.candidates, module).then(|| cached(module)).flatten()
        };
        let resolve_all = |modules: &'f [ModuleNames]| -> Vec<(PathBuf, Vec<String>)> {
            modules
                .iter()
                .filter_map(|(module, names)| Some((resolved(module)?, names.clone())))
                .filter(|(file, _)| *file != own)
                .collect()
        };
        let mut imports = resolve_all(&facts.names[Channel::Import]);
        let references = resolve_all(&facts.names[Channel::Reference]);
        let unresolved_names = facts
            .names
            .iter()
            .flatten()
            .filter(|(module, _)| resolved(module).is_none())
            .flat_map(|(_, names)| names.iter().cloned())
            .collect();
        let unreached_imports = unreached_names(&facts.names[Channel::Import], &resolved, run, &own);
        let unreached_references = unreached_names(&facts.names[Channel::Reference], &resolved, run, &own);
        let unreached_doctests = unreached_names(&facts.names[Channel::Doctest], &resolved, run, &own);
        if !facts.declared.is_empty() {
            imports.push((own.with_extension("py"), facts.declared.clone()));
        }
        let (stars, unresolved_stars) = star_targets(&facts.star_imports, &resolve_cached, &own);
        let constructors = facts
            .constructors
            .uses
            .iter()
            .flat_map(|(module, uses)| constructor_reads(module, uses, &resolved, &found, run))
            .filter(|(file, _)| *file != own)
            .collect();
        let bindings = facts
            .bindings
            .iter()
            .filter_map(|binding| Some((resolved(&binding.module)?, binding.clone())))
            .filter(|(file, _)| *file != own)
            .collect();
        let modules = named_modules(&facts.module_names, &resolved, &own);
        let values =
            facts.module_values.iter().filter_map(|module| resolved(module)).filter(|file| *file != own).collect();
        let dynamic = facts.dynamic.modules.iter().filter_map(|module| resolved(module)).collect();
        let caught = facts.caught.iter().filter_map(|(module, name)| Some((resolved(module)?, name.clone()))).collect();
        let (runtime, runtime_modules) = runtime_targets(&facts.runtime_imports, python_version, &resolved, &own);
        // A module may write its own names under a computed name too, so its own file stays.
        let computed_writes = facts.computed_writes.iter().filter_map(|module| resolved(module)).collect();
        Self {
            constructors,
            names: Channels([
                Resolved { files: imports, unreached: unreached_imports },
                Resolved { files: references, unreached: unreached_references },
                Resolved { files: resolve_all(&facts.names[Channel::Doctest]), unreached: unreached_doctests },
            ]),
            bindings,
            stars,
            unresolved_stars,
            unresolved_names,
            modules,
            values,
            dynamic,
            caught,
            class_tuples: class_tuples(&facts.class_tuples, &resolved),
            classes: class_bases(facts, &resolved),
            functions: facts.functions.clone(),
            signatures: facts.signatures.clone(),
            plain_modules: facts
                .plain_modules
                .iter()
                .filter_map(|root| Some((root.clone(), root.clone(), resolved(root)?)))
                .filter(|(_, _, file)| file != &own)
                .collect(),
            runtime,
            runtime_modules,
            computed_writes,
            written: written_names(&facts.module_writes, &resolved),
            rebound: written_names(&facts.module_rebinds, &resolved),
            filled: written_names(&facts.module_fills, &resolved),
            loading: LoadTargets::resolve(&facts.load_effects, &resolved, installed.map(|found| (db, found))),
            calls: CallTargets::resolve(facts, path, &resolved),
        }
    }
}

pub(super) fn with_packages(modules: &[String]) -> impl Iterator<Item = &str> {
    let named: BTreeSet<&str> = modules.iter().flat_map(|module| module_and_packages(module)).collect();
    named.into_iter()
}

// The source file a module name imports: the `.py` file even when a stub sits next to it, since that is where its names
// are defined; a module with only a stub counts as its `.py` path, which the stub declarations also use.
pub(super) fn resolve<'db>(
    db: &'db ModuleDb,
    environment: ResolverEnvironment<'db>,
    importing: Option<File>,
    module: &str,
) -> Option<PathBuf> {
    let name = ModuleName::new(module)?;
    let module = locate(db, environment, importing, &name)?;
    // Ruff's module database has no vendored standard library, so every file it resolves is on disk.
    let path =
        module.file(db)?.path(db).as_system_path().expect("a resolved module is on disk").as_std_path().to_path_buf();
    Some(normalized(&path.with_extension("py")))
}

// The source of an installed module: ty finds it in `site-packages` or a path an editable install adds there, and a
// module the project's own roots provide first is the project's.
fn installed_file<'db>(db: &'db ModuleDb, environment: ResolverEnvironment<'db>, module: &str) -> Option<PathBuf> {
    // The facts come only from files that parse, whose imports name modules by identifiers.
    let name = ModuleName::new(module).expect("an import names a valid module");
    let module = resolve_real_module_confident(db, environment, &name)?;
    // A namespace package has neither, and no source to run.
    let (Some(search_path), Some(file)) = (module.search_path(db), module.file(db)) else {
        return None;
    };
    // This environment has no extra paths, so only site-packages and editable installs remain.
    if search_path.is_first_party() || search_path.is_standard_library() {
        return None;
    }
    Some(normalized(file.path(db).as_system_path().expect("an installed module is on disk").as_std_path()))
}

fn locate<'db>(
    db: &'db ModuleDb,
    environment: ResolverEnvironment<'db>,
    importing: Option<File>,
    name: &ModuleName,
) -> Option<Module<'db>> {
    // ty looks for a module the roots do not hold in the directories above the importing file, where a vendored
    // namespace as `jaraco` holds `functools` beside `text`; the standard library's own module comes first there at run
    // time.
    match importing.filter(|_| !is_stdlib_root(PythonVersion::latest().minor, name.as_str())) {
        Some(file) => resolve_real_module(db, ImportingFile::File(file, environment), name)
            .or_else(|| resolve_module(db, ImportingFile::File(file, environment), name)),
        None => resolve_real_module_confident(db, environment, name)
            .or_else(|| resolve_module_confident(db, environment, name)),
    }
}

impl SearchRoots {
    // The project files outside the run whose code loading the modules the linted files may defer runs: those the
    // deferred modules import, and in turn those they import, which no file of the run provides. A load walk follows
    // calls into function bodies, so imports anywhere in a file count. `run` holds each file of the run with whether
    // it is linted and its facts, which hold load effects.
    pub fn load_dependencies<'r>(&self, run: &[(&'r Path, bool, Option<&'r FileFacts>)], parts: Parts) -> Vec<PathBuf> {
        // Few candidate files exist, so the set of the run's files is built only for one that does.
        let paths = std::cell::OnceCell::new();
        let in_run = |path: &Path| {
            paths.get_or_init(|| run.iter().map(|(path, ..)| *path).collect::<FxHashSet<&Path>>()).contains(path)
        };
        let mut modules: FxHashMap<&str, Vec<(&Path, &FileFacts)>> = FxHashMap::default();
        for (path, _, facts) in run {
            if let Some(facts) = facts {
                modules.entry(facts.load_effects.module.as_str()).or_default().push((path, facts));
            }
        }
        let mut looked: FxHashSet<Cow<'r, str>> = FxHashSet::default();
        let mut listing = Listing::default();
        let mut found: FxHashSet<PathBuf> = FxHashSet::default();
        let mut names: Vec<Cow<'r, str>> = Vec::new();
        for (.., facts) in run.iter().filter(|(_, linted, _)| *linted) {
            if let Some(facts) = facts {
                unlooked(&mut names, &mut looked, &facts.load_effects.deferrable, Cow::Borrowed);
            }
        }
        while !names.is_empty() {
            let mut level: Vec<PathBuf> = Vec::new();
            let mut next: Vec<Cow<'r, str>> = Vec::new();
            for name in names {
                if is_stdlib_root(PythonVersion::latest().minor, &name) {
                    continue;
                }
                let files = if let Some(provided) = modules.get(name.as_ref()) {
                    for (_, facts) in provided {
                        unlooked(&mut next, &mut looked, &facts.load_effects.imports, Cow::Borrowed);
                    }
                    // The run may hold a module's source without its stub, or its stub without its source.
                    provided
                        .iter()
                        .filter_map(|(path, _)| {
                            let other = if is_stub(path) { "py" } else { "pyi" };
                            let other = path.with_extension(other);
                            (listing.has(&other) && !in_run(&other)).then_some(other)
                        })
                        .collect()
                } else {
                    self.unprovided_files(&name, &modules, &mut listing)
                };
                level.extend(files.into_iter().filter(|file| !in_run(file) && !found.contains(file)));
            }
            level.sort_unstable();
            level.dedup();
            // A module that cannot be read or parsed imports nothing the walk can follow.
            let read: Vec<LoadEffects> = level
                .par_iter()
                .filter_map(|path| {
                    let source = std::fs::read_to_string(path).ok()?;
                    let importable = self.module_path(path);
                    FileFacts::collect(path, &source, None, importable.as_deref(), parts)
                        .map(|facts| facts.load_effects)
                })
                .collect();
            for effects in &read {
                unlooked(&mut next, &mut looked, &effects.imports, |name| Cow::Owned(name.to_owned()));
            }
            found.extend(level);
            names = next;
        }
        found.into_iter().sorted_unstable().collect()
    }

    // The files that provide `name` when no file of the run does. A module of the run that is no package holds no
    // submodule, and a name no search root holds at its top provides nothing to look up further.
    fn unprovided_files(
        &self,
        name: &str,
        modules: &FxHashMap<&str, Vec<(&Path, &FileFacts)>>,
        listing: &mut Listing,
    ) -> Vec<PathBuf> {
        let (parent, last) = name.rsplit_once('.').map_or((None, name), |(parent, last)| (Some(parent), last));
        if let Some(provided) = parent.and_then(|parent| modules.get(parent)) {
            return provided
                .iter()
                .find(|(path, _)| path.file_stem().is_some_and(|stem| stem == "__init__"))
                .map(|(path, _)| listing.module_files(path.parent().expect("a module file lies in a directory"), last))
                .unwrap_or_default();
        }
        if !listing.holds_top(&self.roots, name.split('.').next().expect("a split yields a first part")) {
            return Vec::new();
        }
        self.roots
            .iter()
            .flat_map(|root| {
                let directory =
                    parent.into_iter().flat_map(|parent| parent.split('.')).fold(root.clone(), |mut at, part| {
                        at.push(part);
                        at
                    });
                listing.module_files(&directory, last)
            })
            .collect()
    }
}

// Adds to `names` each of `modules` and its packages not looked at yet. The packages of a name looked at were too, so
// the climb stops at the first one.
fn unlooked<'a, 'r>(
    names: &mut Vec<Cow<'r, str>>,
    looked: &mut FxHashSet<Cow<'r, str>>,
    modules: &'a [String],
    keep: impl Fn(&'a str) -> Cow<'r, str>,
) {
    for module in modules {
        let mut name = module.as_str();
        while !looked.contains(name) {
            looked.insert(keep(name));
            names.push(keep(name));
            let Some((package, _)) = name.rsplit_once('.') else { break };
            name = package;
        }
    }
}

// The entries of each directory the walk looks in, read once: a project's modules share few directories, which one
// listing each answers faster than a lookup per candidate file.
#[derive(Default)]
struct Listing {
    entries: FxHashMap<PathBuf, FxHashSet<std::ffi::OsString>>,
    // Whether a search root holds each top-level name, as a package, a namespace package or a module.
    tops: FxHashMap<String, bool>,
}

impl Listing {
    fn read(directory: &Path) -> FxHashSet<std::ffi::OsString> {
        std::fs::read_dir(directory)
            .map(|entries| entries.flatten().map(|entry| entry.file_name()).collect())
            .unwrap_or_default()
    }

    fn holds_top(&mut self, roots: &[PathBuf], top: &str) -> bool {
        if let Some(held) = self.tops.get(top) {
            return *held;
        }
        let held = roots.iter().any(|root| {
            let base = root.join(top);
            self.has(&base) || self.has(&base.with_extension("py")) || self.has(&base.with_extension("pyi"))
        });
        self.tops.insert(top.to_owned(), held);
        held
    }

    fn has(&mut self, path: &Path) -> bool {
        let directory = path.parent().expect("a candidate lies in a directory");
        let name = path.file_name().expect("a candidate is named");
        if let Some(entries) = self.entries.get(directory) {
            return entries.contains(name);
        }
        self.entries.entry(directory.to_path_buf()).or_insert_with(|| Self::read(directory)).contains(name)
    }

    // The source and stub of module `last` in `directory`, as a package or a file.
    fn module_files(&mut self, directory: &Path, last: &str) -> Vec<PathBuf> {
        let base = directory.join(last);
        let mut candidates = vec![base.with_extension("py"), base.with_extension("pyi")];
        if self.has(&base) {
            candidates.extend([base.join("__init__.py"), base.join("__init__.pyi")]);
        }
        candidates.retain(|candidate| self.has(candidate));
        candidates
    }
}

// Resolving fails only for an empty path, and a module's path never is one.
pub(super) fn normalized(path: &Path) -> PathBuf {
    std::path::absolute(path).expect("a module path is not empty")
}

// Each root was a directory when the run listed it, and one removed since holds no module to find, so it is left out
// rather than failing the run.
fn search_paths(system: &OsSystem, roots: Vec<SystemPathBuf>) -> SearchPaths {
    let roots = roots.into_iter().filter(|root| system.is_directory(root)).collect();
    resolve_search_paths(system, roots, None).expect("directories are valid search roots")
}

fn written_names<'f>(
    writes: &'f [ModuleNames],
    resolved: &impl Fn(&'f str) -> Option<PathBuf>,
) -> Vec<(PathBuf, Vec<String>)> {
    writes
        .iter()
        .filter_map(|(module, names)| {
            if let Some(path) = resolved(module) {
                return Some((path, names.clone()));
            }
            // An attribute of a module's class, as `Cfg.NAME = ...`, by its path in the module.
            let (module, class) = module.rsplit_once('.')?;
            Some((resolved(module)?, names.iter().map(|name| format!("{class}.{name}")).collect()))
        })
        .collect()
}

fn unreached_names<'f>(
    modules: &'f [ModuleNames],
    resolved: &impl Fn(&'f str) -> Option<PathBuf>,
    run: RunFiles,
    own: &Path,
) -> Vec<UnreachedPath> {
    modules
        .iter()
        .filter_map(|(module, names)| {
            // A top-level import resolved outside the run can share a name with a project module. Exclude the importer's
            // own name because a backport can import the installed module it replaces.
            let Some((top, rest)) = module.split_once('.') else {
                let shadows = run.names.contains(module.as_str())
                    && !resolved(module).is_some_and(|file| run.paths.contains(&file))
                    && last_name(own) != Some(module.as_str());
                return shadows.then(|| UnreachedPath {
                    package: PathBuf::new(),
                    last: module.clone(),
                    names: names.clone(),
                });
            };
            let package = resolved(top)?;
            let directory = package.parent().filter(|_| package.ends_with("__init__.py"))?.to_path_buf();
            let last = last_dotted_segment(rest);
            resolved(module).is_none().then(|| UnreachedPath {
                package: directory,
                last: last.to_owned(),
                names: names.clone(),
            })
        })
        .collect()
}

fn star_targets<'f>(
    modules: &'f [String],
    resolve: &impl Fn(&'f str) -> Option<PathBuf>,
    own: &Path,
) -> (Vec<PathBuf>, Vec<String>) {
    let mut stars = Vec::new();
    let mut unresolved = Vec::new();
    for module in modules {
        match resolve(module) {
            Some(file) => stars.extend((file != own).then_some(file)),
            None => unresolved.push(last_dotted_segment(module).to_owned()),
        }
    }
    (stars, unresolved)
}

// An unresolved module can still refer to a local file with the same last path component, as in a distutils shim. Keep
// calls whose results are discarded because their arguments still count.
fn constructor_reads<'f>(
    module: &'f str,
    uses: &[NameUse],
    resolved: &impl Fn(&'f str) -> Option<PathBuf>,
    found: &impl Fn(&str) -> bool,
    run: RunFiles,
) -> Vec<(PathBuf, Vec<NameUse>)> {
    if let Some(file) = resolved(module) {
        return vec![(file, uses.to_vec())];
    }
    let reads: Vec<NameUse> = uses.iter().filter(|name| matches!(name.kind, UseKind::Call(_))).cloned().collect();
    if reads.is_empty() {
        return Vec::new();
    }
    let last = last_dotted_segment(module);
    match run.namesakes.get(last) {
        Some(namesakes) if !found(module) => namesakes.iter().map(|path| ((*path).clone(), reads.clone())).collect(),
        _ => Vec::new(),
    }
}

fn named_modules<'f>(
    names: &'f [(String, String)],
    resolved: &impl Fn(&'f str) -> Option<PathBuf>,
    own: &Path,
) -> Vec<(String, String, PathBuf)> {
    names
        .iter()
        .filter_map(|(bound, module)| Some((bound.clone(), module.clone(), resolved(module)?)))
        .filter(|(_, _, file)| file != own)
        .collect()
}

fn class_tuples<'f>(
    tuples: &'f [(String, Vec<(String, String)>)],
    resolved: &impl Fn(&'f str) -> Option<PathBuf>,
) -> Vec<(String, Vec<(PathBuf, String)>)> {
    tuples
        .iter()
        .map(|(name, classes)| {
            let classes = classes.iter().filter_map(|(module, class)| Some((resolved(module)?, class.clone())));
            (name.clone(), classes.collect())
        })
        .collect()
}

// The files each runtime import statement runs, with the statement's range, and the modules whose import runs one. A
// `from` import reads each name as a submodule when one exists, and from the module otherwise, as Python does. An
// import a version check keeps to Pythons older than the project's target never runs.
fn runtime_targets<'f>(
    sites: &'f [ImportSite],
    python_version: PythonVersion,
    resolved: &impl Fn(&'f str) -> Option<PathBuf>,
    own: &Path,
) -> (Vec<(PathBuf, TextRange)>, Vec<String>) {
    let version = (python_version.major, python_version.minor);
    let mut runtime = Vec::new();
    let mut modules = Vec::new();
    for site in sites.iter().filter(|site| site.below.is_none_or(|below| version < below)) {
        let mut targets = Vec::new();
        if site.submodules.is_empty() {
            targets.extend(resolved(&site.module));
        } else {
            let mut reads_module = false;
            for submodule in &site.submodules {
                match resolved(submodule) {
                    Some(file) => targets.push(file),
                    None => reads_module = true,
                }
            }
            if reads_module {
                targets.extend(resolved(&site.module));
            }
        }
        let before = runtime.len();
        runtime.extend(targets.into_iter().filter(|file| file != own).map(|file| (file, site.range())));
        if runtime.len() > before {
            modules.push(site.module.clone());
        }
    }
    (runtime, modules)
}

fn class_bases<'f>(
    facts: &'f FileFacts,
    resolved: &impl Fn(&'f str) -> Option<PathBuf>,
) -> Vec<(String, Vec<ClassBase<PathBuf>>, Vec<String>)> {
    facts
        .classes
        .iter()
        .map(|class| {
            let bases = class.bases.iter().map(|(module, name)| (resolved(module), module.clone(), name.clone()));
            (class.name.clone(), bases.collect(), class.methods.clone())
        })
        .collect()
}
