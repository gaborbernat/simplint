use std::hash::Hasher;

use ruff_cache::{CacheKey, CacheKeyHasher};
use ruff_python_ast::PythonVersion;
use rustc_hash::{FxHashMap, FxHashSet};

use super::FileId;
use super::files::FileIds;
use super::resolve::{ModuleFacts, with_packages};
use crate::project::FileFacts;
use crate::syntax::{is_stdlib_root, top_level};

// An import of `module` that expects it may be missing, by its file and line.
#[derive(Clone, PartialEq)]
pub(super) struct Guard {
    pub(super) module: String,
    pub(super) file: FileId,
    pub(super) line: u32,
}

// The guards a file's deferred imports bear on.
#[derive(PartialEq)]
pub(in crate::project) struct FileGuards {
    // The first guard of each module outside the project, or package of one, the file's module-level imports name.
    pub(super) imports: Vec<Guard>,
    // The modules the file itself imports guarded as it loads, by line.
    pub(super) handled: Vec<(String, u32)>,
    pub(super) module: Option<ModuleGuard>,
}

// The first guard another file holds on the file's own module, with the modules outside the run the file's module-level
// imports name.
#[derive(PartialEq)]
pub(super) struct ModuleGuard {
    pub(super) guard: Guard,
    pub(super) outside: Vec<String>,
}

impl FileGuards {
    // Hashed by each guard's file path, since file ids change from one run to the next.
    pub(super) fn digest(&self, files: &FileIds) -> u64 {
        let mut hasher = CacheKeyHasher::new();
        let module_guard = self.module.iter().map(|module| &module.guard);
        for Guard { module, file, line } in self.imports.iter().chain(module_guard) {
            module.cache_key(&mut hasher);
            files.path(*file).cache_key(&mut hasher);
            line.cache_key(&mut hasher);
        }
        self.handled.cache_key(&mut hasher);
        self.module.as_ref().map(|module| &module.outside).cache_key(&mut hasher);
        hasher.finish()
    }
}

pub(super) fn import_guards(
    indexed: &[(FileId, &FileFacts)],
    modules: &FxHashMap<FileId, ModuleFacts<FileId>>,
    files: &FileIds,
) -> FxHashMap<FileId, FileGuards> {
    let mut guards: Vec<Guard> = indexed
        .iter()
        .flat_map(|(file, facts)| {
            let guards = facts.import_guards.iter();
            guards.map(|guard| Guard { module: guard.module.clone(), file: *file, line: guard.line })
        })
        .collect();
    guards.sort_by(|left, right| (files.path(left.file), left.line).cmp(&(files.path(right.file), right.line)));
    // A guard on a package of the project expects its own optional parts, which only the module guard concerns.
    let roots: FxHashSet<&str> = indexed.iter().map(|(_, facts)| top_level(&facts.load_effects.module)).collect();
    let mut first: FxHashMap<&str, &Guard> = FxHashMap::default();
    for guard in guards.iter().filter(|guard| !roots.contains(top_level(&guard.module))) {
        first.entry(guard.module.as_str()).or_insert(guard);
    }
    indexed
        .iter()
        .filter(|(_, facts)| facts.load_effects.asks)
        .filter_map(|(file, facts)| {
            let loading = &facts.load_effects;
            let imports: Vec<Guard> = with_packages(&loading.deferrable)
                .filter_map(|module| first.get(module))
                .map(|guard| (*guard).clone())
                .collect();
            let handled: Vec<(String, u32)> = facts
                .import_guards
                .iter()
                .filter(|guard| guard.at_load && first.contains_key(guard.module.as_str()))
                .map(|guard| (guard.module.clone(), guard.line))
                .collect();
            let module =
                guards.iter().find(|guard| guard.module == loading.module && guard.file != *file).map(|guard| {
                    let run: FxHashSet<&str> =
                        modules[file].loading.deferrable.iter().map(|(name, _)| name.as_str()).collect();
                    let outside = loading
                        .deferrable
                        .iter()
                        .filter(|name| {
                            !run.contains(name.as_str()) && !is_stdlib_root(PythonVersion::latest().minor, name)
                        })
                        .cloned()
                        .collect();
                    ModuleGuard { guard: guard.clone(), outside }
                });
            (!imports.is_empty() || module.is_some()).then_some((*file, FileGuards { imports, handled, module }))
        })
        .collect()
}
