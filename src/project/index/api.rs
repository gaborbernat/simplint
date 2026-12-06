use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ruff_cache::{CacheKey, CacheKeyHasher};

use crate::project::computed_reads::ComputedReads;
use crate::project::constructors::FileCalls;
use crate::project::facts::{PYTEST_PLUGINS_REQUEST, Signature, source_digest};
use crate::project::receivers::UNRESOLVED_CLASS;
use crate::project::{AutoclassContent, Effect, FileFacts, UncertainCall};
use crate::settings::ModuleRole;
use crate::syntax::Visibility;

use super::cycles::Cycle;
use super::duplicates::DuplicateRun;
use super::import_guards::{FileGuards, ModuleGuard};
use super::load_effects::{Behind, FileCall};
use super::prefixes::PrefixSiblings;
use super::run_imports::Members;
use super::{FileId, FileIds, Project, RunReads};
use crate::syntax::last_dotted_segment;

#[derive(PartialEq)]
pub struct ModuleUse {
    pub bound: String,
    pub module: String,
    // Importing the value directly could bypass a later write or patch to the module attribute.
    pub patched: FxHashSet<String>,
    pub defined: FxHashSet<String>,
    // A function can rebind a module global after an importer has taken its original value.
    pub rebound: FxHashSet<String>,
    // A write under a computed name may set the module's names, so an import would miss that write.
    pub computed_written: bool,
    pub top_level_package: bool,
    // A from-import in a cycle can read an attribute before the source module defines it.
    pub cyclic: bool,
}

impl CacheKey for ModuleUse {
    fn cache_key(&self, state: &mut CacheKeyHasher) {
        self.bound.cache_key(state);
        self.module.cache_key(state);
        self.patched.cache_key(state);
        self.defined.cache_key(state);
        self.rebound.cache_key(state);
        self.computed_written.cache_key(state);
        self.top_level_package.cache_key(state);
        self.cyclic.cache_key(state);
    }
}

// Docstring checks apply to offered and re-exported names. A type reachable only through a signature is exempt.
#[derive(Clone, Copy)]
pub enum Exposure<'a> {
    Offered,
    Reexported(&'a Path),
    ReachedBySignature,
}

impl<'a> Exposure<'a> {
    pub fn reexporter(self) -> Option<&'a Path> {
        match self {
            Self::Offered | Self::ReachedBySignature => None,
            Self::Reexported(path) => Some(path),
        }
    }

    pub fn is_offered(self) -> bool {
        !matches!(self, Self::ReachedBySignature)
    }
}

#[derive(Clone, Copy)]
pub struct FileIndex<'a> {
    pub(super) project: &'a Project,
    pub(super) source: Option<u64>,
    pub(super) answers: FileAnswers<'a>,
}

// Build the alias-to-members map only when comparing or hashing. Ordinary lookups can use the file ids directly.
#[derive(Clone, Copy)]
pub(super) struct RunModules<'a> {
    pub(super) modules: &'a FxHashMap<String, FileId>,
    pub(super) members: &'a FxHashMap<FileId, Members>,
}

impl PartialEq for RunModules<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.by_alias() == other.by_alias()
    }
}

impl<'a> RunModules<'a> {
    fn by_alias(&self) -> BTreeMap<&'a str, &'a Members> {
        self.modules.iter().map(|(alias, target)| (alias.as_str(), &self.members[target])).collect()
    }
}

// RunWide::changed checks shared facts separately. The project digest also covers reads and computed attribute names.
#[derive(Clone, Copy, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "each flag answers a question about the file")]
pub(super) struct FileAnswers<'a> {
    pub(super) imported: Option<&'a FxHashSet<String>>,
    pub(super) entry_only: Option<&'a FxHashSet<String>>,
    pub(super) referenced: Option<&'a FxHashSet<String>>,
    pub(super) star_imported: bool,
    pub(super) package_star_imported: bool,
    pub(super) star_source: bool,
    pub(super) computed_written: bool,
    pub(super) written: Option<&'a FxHashSet<String>>,
    pub(super) role: ModuleRole,
    pub(super) library_api: Option<&'a FxHashMap<String, Option<PathBuf>>>,
    pub(super) modules: &'a [ModuleUse],
    pub(super) test_only: Option<&'a FxHashSet<String>>,
    pub(super) loaded_as_value: bool,
    pub(super) read_whole: bool,
    pub(super) uncaught_exceptions: Option<&'a FxHashSet<String>>,
    pub(super) exception_types: Option<&'a FxHashSet<String>>,
    pub(super) enum_types: Option<&'a FxHashSet<String>>,
    pub(super) hook_classes: Option<&'a FxHashSet<String>>,
    pub(super) run_imports: Option<&'a FxHashMap<String, bool>>,
    pub(super) run_modules: RunModules<'a>,
    pub(super) run_signatures: Option<&'a FxHashMap<String, Signature>>,
    pub(super) api_reached: Option<&'a FxHashSet<String>>,
    pub(super) library_reached: Option<&'a FxHashSet<String>>,
    pub(super) inherited: Option<&'a FxHashMap<String, FxHashSet<String>>>,
    pub(super) overridden: Option<&'a FxHashMap<String, FxHashSet<String>>>,
    pub(super) package_loaded: bool,
    pub(super) private_package_exports: Option<&'a FxHashSet<String>>,
    pub(super) resolved_imports: Option<&'a FxHashSet<String>>,
    pub(super) imported_modules: Option<&'a FxHashSet<String>>,
    pub(super) cycle: Option<&'a Cycle>,
    pub(super) deferred: &'a [(String, FileId)],
    pub(super) preloaded: &'a [FileId],
    pub(super) behind: &'a [Behind],
    pub(super) walked_subclasses: &'a [(String, Vec<String>)],
    pub(super) import_guards: Option<&'a FileGuards>,
    pub(super) duplicates: &'a [DuplicateRun],
    pub(super) prefix_siblings: Option<&'a PrefixSiblings>,
    pub(super) directory_modules: &'a [String],
    pub(super) calls: FileCalls<'a>,
    pub(super) reads: &'a RunReads,
    pub(super) computed_reads: &'a ComputedReads,
}

impl PartialEq for FileIndex<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.answers == other.answers
    }
}

// Per-file cached diagnostics depend on these answers. The project digest already covers shared name and attribute
// reads.
impl CacheKey for FileIndex<'_> {
    fn cache_key(&self, state: &mut CacheKeyHasher) {
        let FileAnswers {
            imported,
            entry_only,
            referenced,
            star_imported,
            package_star_imported,
            star_source,
            computed_written,
            written,
            role,
            library_api,
            modules,
            test_only,
            loaded_as_value,
            read_whole,
            uncaught_exceptions,
            exception_types,
            enum_types,
            hook_classes,
            run_imports,
            run_modules,
            run_signatures,
            api_reached,
            library_reached,
            inherited,
            overridden,
            package_loaded,
            private_package_exports,
            resolved_imports,
            imported_modules,
            cycle,
            deferred,
            preloaded: _,
            behind,
            walked_subclasses,
            import_guards,
            duplicates,
            prefix_siblings,
            directory_modules,
            calls,
            reads: _,
            computed_reads: _,
        } = self.answers;
        self.project.digest.cache_key(state);
        self.project.probed.cache_key(state);
        imported.cache_key(state);
        entry_only.cache_key(state);
        referenced.cache_key(state);
        star_imported.cache_key(state);
        package_star_imported.cache_key(state);
        star_source.cache_key(state);
        computed_written.cache_key(state);
        written.cache_key(state);
        role.cache_key(state);
        library_api.cache_key(state);
        for module in modules {
            module.cache_key(state);
        }
        test_only.cache_key(state);
        loaded_as_value.cache_key(state);
        read_whole.cache_key(state);
        uncaught_exceptions.cache_key(state);
        exception_types.cache_key(state);
        enum_types.cache_key(state);
        hook_classes.cache_key(state);
        run_imports.cache_key(state);
        run_modules.by_alias().cache_key(state);
        run_signatures.cache_key(state);
        api_reached.cache_key(state);
        library_reached.cache_key(state);
        inherited.cache_key(state);
        overridden.cache_key(state);
        package_loaded.cache_key(state);
        private_package_exports.cache_key(state);
        resolved_imports.cache_key(state);
        imported_modules.cache_key(state);
        cycle.is_some().cache_key(state);
        if let Some(cycle) = cycle {
            cycle.cache_key_with(&self.project.files, state);
        }
        for (module, _) in deferred {
            module.cache_key(state);
            self.load_effects(module).cache_key(state);
            self.uncertain_calls(module).cache_key(state);
        }
        for Behind { read, module, .. } in behind {
            read.cache_key(state);
            module.cache_key(state);
        }
        walked_subclasses.cache_key(state);
        import_guards.map(|guards| guards.digest(&self.project.files)).cache_key(state);
        duplicates.cache_key(state);
        prefix_siblings.cache_key(state);
        directory_modules.cache_key(state);
        calls.cache_key(state);
    }
}

impl<'a> FileIndex<'a> {
    // An entry point alone does not count as an import from another module.
    pub fn is_imported_by_others(&self, name: &str) -> bool {
        self.is_imported(name) && !self.answers.entry_only.is_some_and(|names| names.contains(name))
    }

    pub fn is_imported(&self, name: &str) -> bool {
        self.answers.imported.is_some_and(|names| names.contains(name))
    }

    pub fn string_word_count(&self, word: &str) -> u32 {
        self.project.wide.reads.string_words.get(word).copied().unwrap_or_default()
    }

    pub fn library_exposure(&self, name: &str) -> Option<Exposure<'a>> {
        exposure(self.answers.library_api, self.answers.library_reached, name)
    }

    pub fn is_library_api(&self, name: &str) -> bool {
        self.library_exposure(name).is_some()
    }

    pub fn role(&self) -> ModuleRole {
        self.answers.role
    }

    pub fn modules(&self) -> &'a [ModuleUse] {
        self.answers.modules
    }

    pub fn prefix_siblings(&self) -> Option<PrefixSiblings> {
        self.answers.prefix_siblings.copied()
    }

    pub fn directory_modules(&self) -> &'a [String] {
        self.answers.directory_modules
    }

    pub fn is_uncaught_exception(&self, name: &str) -> bool {
        self.answers.uncaught_exceptions.is_some_and(|names| names.contains(name))
    }

    pub fn is_exception_type(&self, name: &str) -> bool {
        self.answers.exception_types.is_some_and(|names| names.contains(name))
    }

    pub fn is_enum_class(&self, name: &str) -> bool {
        self.answers.enum_types.is_some_and(|names| names.contains(name))
    }

    pub fn is_run_module_enum(&self, module: &str, name: &str) -> bool {
        let Some(target) = self.answers.run_modules.modules.get(module) else {
            return false;
        };
        self.project.enum_types.get(target).is_some_and(|names| names.contains(name))
    }

    pub fn is_hatch_hook_class(&self, name: &str) -> bool {
        self.answers.hook_classes.is_some_and(|names| names.contains(name))
    }

    pub fn run_import_class(&self, name: &str) -> Option<bool> {
        self.answers.run_imports.and_then(|names| names.get(name).copied())
    }

    pub fn imported_signature(&self, name: &str) -> Option<&'a Signature> {
        self.answers.run_signatures.and_then(|signatures| signatures.get(name))
    }

    pub fn run_module_member(&self, module: &str, name: &str) -> Option<bool> {
        let target = self.answers.run_modules.modules.get(module)?;
        self.answers.run_modules.members[target].get(name).copied()
    }

    pub fn is_api_reached(&self, name: &str) -> bool {
        self.answers.api_reached.is_some_and(|names| names.contains(name))
    }

    // Users reach the member through the public class that inherits it, so it is part of the API.
    pub fn is_inherited_api(&self, class: &str, member: &str) -> bool {
        self.answers.inherited.and_then(|classes| classes.get(class)).is_some_and(|members| members.contains(member))
    }

    pub fn is_override(&self, class: &str, method: &str) -> bool {
        self.answers.overridden.and_then(|classes| classes.get(class)).is_some_and(|methods| methods.contains(method))
    }

    // An import from a top-level package initializer or a __main__.py can make this file a runtime dependency.
    pub fn is_package_loaded(&self) -> bool {
        self.answers.package_loaded
    }

    pub fn imports_private_package_export(&self, module: &str, name: &str) -> bool {
        self.answers.private_package_exports.is_some_and(|exports| exports.contains(&format!("{module}.{name}")))
    }

    pub fn imports_run_file(&self, module: &str) -> bool {
        self.answers.resolved_imports.is_some_and(|modules| modules.contains(module))
    }

    // The modules the run's files outside the tests import, given only to the file `unused-dependency` reports in.
    pub fn imported_modules(&self) -> Option<&'a FxHashSet<String>> {
        self.answers.imported_modules
    }

    pub fn is_loaded_as_value(&self) -> bool {
        self.answers.loaded_as_value
    }

    // A production file loads the module as a value, or a star import binds it, so any of its names may be read.
    pub fn is_read_whole(&self) -> bool {
        self.answers.read_whole
    }

    // An `import *` or a computed module read may use a public name from anywhere, so it is not test-only.
    pub fn is_used_only_by_tests(&self, name: &str) -> bool {
        self.answers.test_only.is_some_and(|names| names.contains(name)) && !self.is_read_unnamed(name)
    }

    fn is_read_unnamed(&self, name: &str) -> bool {
        (self.answers.star_imported && Visibility::of(name) == Visibility::Public)
            || self.project.wide.module_reads.contains(name)
    }

    pub fn is_star_import_source(&self) -> bool {
        self.answers.star_source
    }

    // A computed write such as setattr(module, name, value) can break if a variable moves or changes name.
    pub fn is_computed_written(&self) -> bool {
        self.answers.computed_written
    }

    pub fn is_module_written(&self, name: &str) -> bool {
        self.answers.written.is_some_and(|names| names.contains(name))
    }

    // Cycle and duplicate reports store offsets. After a fix changes the source, those offsets must be rebuilt.
    pub fn at(self, source: &str) -> Self {
        if self.source == Some(source_digest(source)) {
            self
        } else {
            Self { answers: FileAnswers { cycle: None, duplicates: &[], ..self.answers }, ..self }
        }
    }

    pub fn import_cycle(&self) -> Option<&'a Cycle> {
        self.answers.cycle
    }

    // What a module of the run that an import of this file names changes while it loads, by the file and line of each
    // change: the module's own, or one its load loads, unless this file's own load loads that one anyway.
    pub fn load_effects(&self, module: &str) -> Vec<(&'a Path, &'a Effect)> {
        let Some(target) = self.deferred_target(module) else {
            return Vec::new();
        };
        let effects = self.project.load_effects.by_target.get(&target).into_iter().flatten();
        effects
            .filter(|(file, _)| self.defers(target, *file))
            .map(|(file, effect)| (self.project.files.path(*file), effect))
            .collect()
    }

    // The calls the module makes while it loads into code of other modules of the run, each by the file that makes it:
    // the module's own, or one its load loads, unless this file's own load loads that one anyway. A call unsafe for the
    // modules it imports counts only the imports of those this file's own load does not load.
    pub fn uncertain_calls(&self, module: &str) -> Vec<(&'a Path, &'a UncertainCall)> {
        let Some(target) = self.deferred_target(module) else {
            return Vec::new();
        };
        let calls = self.project.load_effects.uncertain.get(&target).into_iter().flatten();
        calls
            .filter(|found| self.defers(target, found.file))
            .filter_map(|FileCall { file, call, imported }| {
                let call = match imported {
                    Some(imported) => imported.resolve(|module| !self.defers(target, module))?,
                    None => call,
                };
                Some((self.project.files.path(*file), call))
            })
            .collect()
    }

    // The import of `target` defers its own load, and each module it loads that this file's own load does not.
    fn defers(&self, target: FileId, file: FileId) -> bool {
        file == target || self.answers.preloaded.binary_search(&file).is_err()
    }

    // The modules reading `read`, as `pkg.name`, loads because `pkg` binds the name with a `lazy from` import.
    pub fn loaded_by_reading(&self, read: &str) -> Vec<&'a str> {
        self.answers.behind.iter().filter(|behind| behind.read == read).map(|behind| behind.module.as_str()).collect()
    }

    // The modules of the run that define a subclass of `class`, dotted as this file names it where it calls the class's
    // `__subclasses__()`; none when the run does not define the class.
    pub fn subclass_modules(&self, class: &str) -> Option<&'a [String]> {
        let walked = self.answers.walked_subclasses.iter().find(|(walked, _)| walked == class);
        walked.map(|(_, modules)| modules.as_slice())
    }

    // Where a file of the run first imports `module` expecting it may be missing, when a module-level import of this
    // file names `module` or a submodule of it.
    pub fn import_guard(&self, module: &str) -> Option<(&'a Path, u32)> {
        let guard = self.answers.import_guards?.imports.iter().find(|guard| guard.module == module)?;
        Some((self.project.files.path(guard.file), guard.line))
    }

    // Whether this file imports `module` expecting it may be missing as it loads, before `line`.
    pub fn handles_import_error(&self, module: &str, line: u32) -> bool {
        let handled = self.answers.import_guards.map_or(&[][..], |guards| guards.handled.as_slice());
        handled.iter().any(|(guarded, at)| guarded == module && *at < line)
    }

    // Where another file first imports this module expecting it may be missing, when `module`, which a module-level
    // import of this file names, is outside the run.
    pub fn module_guard(&self, module: &str) -> Option<(&'a Path, u32)> {
        let ModuleGuard { guard, outside } = self.answers.import_guards?.module.as_ref()?;
        outside.iter().any(|name| name == module).then(|| (self.project.files.path(guard.file), guard.line))
    }

    fn deferred_target(&self, module: &str) -> Option<FileId> {
        self.answers.deferred.iter().find(|(deferred, _)| deferred == module).map(|(_, target)| *target)
    }

    pub fn path_of(&self, id: FileId) -> &'a Path {
        self.project.files.path(id)
    }

    pub fn duplicate_runs(&self) -> &'a [DuplicateRun] {
        self.answers.duplicates
    }

    pub fn is_referenced(&self, name: &str) -> bool {
        self.is_imported(name)
            || self.answers.referenced.is_some_and(|names| names.contains(name))
            || self.is_read_unnamed(name)
    }

    pub fn is_used_elsewhere(&self, name: &str) -> bool {
        self.is_referenced(name) || self.is_api_reached(name)
    }

    pub fn tests_read_all(&self) -> bool {
        self.project.wide.reads.all.in_tests
    }

    pub fn reads_unknown_all(&self) -> bool {
        self.project.wide.reads.all.dynamic_in_production
    }

    pub fn is_all_read(&self) -> bool {
        self.is_imported("__all__") || self.answers.referenced.is_some_and(|names| names.contains("__all__"))
    }

    pub fn is_star_imported(&self) -> bool {
        self.answers.star_imported
    }

    pub fn is_package_star_imported(&self) -> bool {
        self.answers.package_star_imported
    }

    // Whether a string or store of the run reaches `module.name`, as a test patching it does.
    pub fn is_path_referenced(&self, module: &str, name: &str) -> bool {
        self.project.wide.referenced_paths.contains(&format!("{module}.{name}"))
    }

    pub fn is_attribute_assigned(&self, name: &str) -> bool {
        self.project.wide.assigned_attributes.contains(name)
    }

    pub fn is_base_class(&self, name: &str) -> bool {
        self.project.wide.base_classes.contains(name)
    }

    pub fn is_mixin(&self, name: &str) -> bool {
        self.project.wide.mixins.contains(name)
    }

    pub fn computed_reads(&self) -> &'a ComputedReads {
        self.answers.computed_reads
    }

    // A doctest or unresolved import can use the name outside the known call sites. Such a use can make a fix unsafe.
    pub fn is_read_opaquely(&self, name: &str) -> bool {
        self.project.wide.opaque_names.contains(name)
    }

    pub fn is_documented(&self, qualified: &str, anchored: bool) -> bool {
        self.project.docs.covers(qualified, anchored)
    }

    pub fn class_doc_from(&self, root: &Path, qualified: &str) -> Option<AutoclassContent> {
        let namesake = self.project.wide.class_namesakes.contains(last_dotted_segment(qualified));
        self.project.docs.class_doc_from(root, qualified, namesake)
    }

    pub fn is_mark_bound(&self, name: &str) -> bool {
        self.project.wide.bound_marks.contains(name)
    }

    pub fn is_fixture_requested(&self, name: &str) -> bool {
        self.project.wide.fixture_requests.contains(name)
    }

    // A plugin's fixtures may request a fixture that overrides one of the run's, so the requests count.
    pub fn loads_pytest_plugins(&self) -> bool {
        self.project.wide.fixture_requests.contains(PYTEST_PLUGINS_REQUEST)
    }

    pub fn reads_docstrings(&self) -> bool {
        self.project.wide.reads.docstrings
    }

    // Renaming a function or class changes what a read of its `__name__` or `__qualname__` returns.
    pub fn reads_name_of(&self, name: &str) -> bool {
        self.project.wide.reads.reflected.contains(name)
    }

    pub fn reads_class_names(&self) -> bool {
        self.project.wide.reads.class_names
    }

    pub fn calls(&self) -> FileCalls<'a> {
        self.answers.calls
    }

    pub fn attributes_written_on(&self, class: &str) -> impl Iterator<Item = &str> {
        self.project.wide.writes.on_class.get(class).into_iter().flatten().map(String::as_str)
    }

    // A re-export can hide which class a name is, so a namesake of this class may be the one written to.
    pub fn has_namesake_hazards(&self, class: &str) -> bool {
        let writes = &self.project.wide.writes;
        let own =
            usize::from(writes.on_class.contains_key(class)) + usize::from(writes.unslottable_bases.contains(class));
        writes.namesakes.get(last_dotted_segment(class)).is_some_and(|count| *count > own)
    }

    // Storing `__dict__` fails on a frozen instance, unlike reading it through `vars(obj)`.
    pub fn dict_stored_on(&self, class: &str) -> bool {
        self.project.wide.writes.dict_stores.contains(class)
    }

    // Known mocks do not count as writes to real instances.
    pub fn is_attribute_written(&self, name: &str) -> bool {
        self.project.wide.writes.untyped.contains(name)
    }

    // Code sets an attribute no class of the run declares on an object of unknown class, which may be a dataclass.
    pub fn writes_strangers(&self) -> bool {
        self.project.wide.writes.strangers
    }

    pub fn reaches_untyped_storage(&self) -> bool {
        self.project.wide.writes.reaches_untyped_storage()
    }

    pub fn is_class_attribute_accessed(&self, class: &str, name: &str) -> bool {
        let accessed = |class: &str| {
            self.project.wide.writes.class_attributes.get(class).is_some_and(|names| names.contains(name))
        };
        accessed(class) || accessed(UNRESOLVED_CLASS)
    }

    pub fn has_unslottable_subclass(&self, name: &str) -> bool {
        self.project.wide.writes.unslottable_bases.contains(name)
    }

    pub fn has_stateful_subclass(&self, name: &str) -> bool {
        self.project.wide.writes.stateful_bases.contains(name)
    }

    pub fn pickles_low_protocol(&self) -> bool {
        self.project.wide.writes.pickles_low_protocol
    }
}

// Only modules that resolve to a file of the run count, so a third-party or standard-library module never does.
pub(super) fn module_uses(
    names: Vec<(FileId, String, String, FileId)>,
    sources: &FxHashMap<FileId, &FileFacts>,
    referenced: &FxHashMap<FileId, FxHashSet<String>>,
    computed_writes: &FxHashSet<FileId>,
    cycles: &FxHashMap<FileId, Cycle>,
    files: &FileIds,
) -> FxHashMap<FileId, Vec<ModuleUse>> {
    let mut uses: FxHashMap<FileId, Vec<ModuleUse>> = FxHashMap::default();
    for (importer, bound, module, target) in names {
        let Some(facts) = sources.get(&target) else {
            continue;
        };
        uses.entry(importer).or_default().push(ModuleUse {
            bound,
            patched: referenced.get(&target).cloned().unwrap_or_default(),
            defined: facts.defined.iter().cloned().collect(),
            rebound: facts.global_names.iter().cloned().collect(),
            computed_written: computed_writes.contains(&target),
            top_level_package: !module.contains('.') && files.path(target).ends_with("__init__.py"),
            cyclic: cycles
                .get(&importer)
                .zip(cycles.get(&target))
                .is_some_and(|(from, to)| from.component == to.component),
            module,
        });
    }
    uses
}

pub(super) fn exposure<'a>(
    offered: Option<&'a FxHashMap<String, Option<PathBuf>>>,
    signatures: Option<&FxHashSet<String>>,
    name: &str,
) -> Option<Exposure<'a>> {
    match offered.and_then(|names| names.get(name)) {
        Some(importer) => Some(importer.as_deref().map_or(Exposure::Offered, Exposure::Reexported)),
        None => signatures.is_some_and(|names| names.contains(name)).then_some(Exposure::ReachedBySignature),
    }
}
