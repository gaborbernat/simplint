use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::collections::hash_map::Entry;
use std::path::Path;

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use super::classes::{ClassGraph, Classes};
use super::harmless::{Summaries, container, registers};
use super::resolve::{ClassKey, ModuleFacts, WalkedClass, with_packages};
use super::uncertain::{Imported, UncertainCall, uncertain_calls};
use super::{FileId, FileIds, ImportResolver, ModuleMaps, SourceOf};
use crate::project::installed::InstalledModules;
use crate::project::{Change, Effect, FileFacts, Parts};
use crate::syntax::module_and_packages;

#[derive(Default)]
pub(in crate::project) struct LoadTimeEffects {
    // What each module a lazy import may defer changes while it loads, by the file of each change; only modules that
    // change something are kept, and each once, however many files import it.
    pub(super) by_target: FxHashMap<FileId, Vec<(FileId, Effect)>>,
    // What each module a lazy import may defer runs in other modules of the run while it loads, not proven harmless, by
    // the file of each call, with the module whose import makes it unsafe.
    pub(super) uncertain: FxHashMap<FileId, Vec<FileCall>>,
    // The modules of each file's imports that a lazy import would defer, with the file each loads.
    pub(super) deferred: FxHashMap<FileId, Vec<(String, FileId)>>,
    // For each file, what reading the names its from-imports take from a module that binds them lazily loads.
    pub(super) behind: FxHashMap<FileId, Vec<Behind>>,
    // For each file, the files a module it defers loads, changing state or calling code there, that the file's own
    // load loads anyway, sorted.
    pub(super) preloaded: FxHashMap<FileId, Vec<FileId>>,
    // For each file, the classes whose `__subclasses__()` it calls, dotted as the file names them, with the modules of
    // the run that define a subclass of each.
    pub(super) walked: FxHashMap<FileId, Vec<(String, Vec<String>)>>,
}

// An uncertain call a load makes, by the file that makes it, with what it comes to through the modules it imports.
pub(super) struct FileCall {
    pub(super) file: FileId,
    pub(super) call: UncertainCall,
    pub(super) imported: Option<Imported>,
}

// A module that reading `read`, as `pkg.name`, loads, since `pkg` binds `name` with a `lazy from` import.
#[derive(PartialEq)]
pub(super) struct Behind {
    pub(super) read: String,
    pub(super) module: String,
    target: FileId,
    // Where the import of the module the name is read from sits.
    at: u32,
}

impl Behind {
    fn loaded(&self) -> (String, FileId, u32) {
        (self.module.clone(), self.target, self.at)
    }
}

// What one module's own load changes and runs in other modules of the run, not proven harmless.
struct ModuleLoad {
    effects: Vec<(FileId, Effect)>,
    calls: Vec<(UncertainCall, Option<Imported>)>,
}

struct LoadGraph<'r> {
    facts: &'r FxHashMap<FileId, &'r FileFacts>,
    // The run's modules by their dotted names.
    by_name: &'r FxHashMap<&'r str, FileId>,
    // For each class below one whose `__subclasses__()` some file calls: that class and the calling file.
    registered: FxHashMap<&'r ClassKey, Vec<(&'r ClassKey, FileId)>>,
    files: &'r FileIds,
    // What each file imports eagerly, with the packages that hold each, which every walk of the loads reads again.
    eager: FxHashMap<FileId, Vec<FileId>>,
}

// What the load effects read beside the index: the load effects of installed modules, the run's sources, and the
// run's parts.
pub(super) struct LoadInputs<'r> {
    pub(super) installed: &'r InstalledModules,
    pub(super) source: &'r SourceOf<'r>,
    pub(super) parts: Parts,
}

pub(super) fn load_time_effects<'r>(
    indexed: &[(FileId, &'r FileFacts)],
    resolver: &'r ImportResolver,
    classes: Classes<'r>,
    LoadInputs { installed, source, parts }: LoadInputs<'r>,
) -> LoadTimeEffects {
    let (modules, files) = (&resolver.modules, &*resolver.files);
    let maps = ModuleMaps::of(indexed, files);
    let mut found = LoadTimeEffects::default();
    let home = classes.graph.home_or_stub(classes.reexports, files);
    let walkers = found.record_walked(indexed, modules, &maps.facts, classes.graph, home);
    let mut registered: FxHashMap<&ClassKey, Vec<(&ClassKey, FileId)>> = FxHashMap::default();
    for (walked, callers) in &walkers {
        for subclass in classes.graph.subclasses(walked) {
            registered.entry(subclass).or_default().extend(callers.iter().map(|caller| (walked, *caller)));
        }
    }
    let eager = maps
        .facts
        .par_iter()
        .map(|(id, facts)| {
            let eager = with_packages(&facts.load_effects.eager).filter_map(|module| maps.by_name.get(module).copied());
            (*id, eager.collect())
        })
        .collect();
    let run = LoadGraph { facts: &maps.facts, by_name: &maps.by_name, registered, files, eager };
    let asking: Vec<(FileId, &FileFacts)> =
        indexed.iter().filter(|(_, facts)| facts.load_effects.asks).copied().collect();
    let targets: Vec<(FileId, &str)> = asking
        .iter()
        .flat_map(|(id, _)| &modules[id].loading.installed)
        .map(|(module, target)| (*target, module.as_str()))
        .collect::<FxHashMap<_, _>>()
        .into_iter()
        .collect();
    if asking.iter().any(|(id, _)| modules[id].loading.outside_run) {
        installed.defers_outside_run();
    }
    let sources: Vec<(&Path, &str)> = targets.iter().map(|(target, module)| (files.path(*target), *module)).collect();
    for ((target, _), effects) in targets.iter().zip(installed.read(&sources)) {
        if let Some(effects) = effects.filter(|effects| !effects.is_empty()) {
            found.by_target.insert(*target, effects.into_iter().map(|effect| (*target, effect)).collect());
        }
    }
    found.behind = asking
        .iter()
        .filter_map(|(id, facts)| {
            let behind = run.behind_lazy_names(modules, facts, &modules[id].loading.deferrable);
            (!behind.is_empty()).then_some((*id, behind))
        })
        .collect();
    let deferrable: FxHashSet<FileId> = asking
        .iter()
        .flat_map(|(id, _)| modules[id].loading.deferrable.iter())
        .map(|(_, target)| *target)
        .chain(found.behind.values().flatten().map(|behind| behind.target))
        .filter(|target| run.facts.contains_key(target))
        .collect();
    // A deferred module's load loads what it imports eagerly and what it reads that another module binds lazily, which
    // the lazy import defers too.
    let loaded_with: FxHashMap<FileId, Vec<FileId>> = deferrable
        .par_iter()
        .map(|target| (*target, run.loaded_with(modules, *target)))
        .filter(|(_, loaded)| !loaded.is_empty())
        .collect();
    // Only `uncertain-lazy-import` follows calls, and only its runs collect what function bodies do.
    let summaries = parts.has(Parts::LOAD_CALLS).then(|| {
        let deferred: FxHashSet<FileId> = deferrable.iter().chain(loaded_with.values().flatten()).copied().collect();
        let deferred: Vec<FileId> = deferred.into_iter().collect();
        Summaries::solve(indexed, &maps, classes, resolver, source, &deferred, |module| run.effects(module))
    });
    let mut known: FxHashSet<FileId> = found.by_target.keys().copied().collect();
    let mut per_module = FxHashMap::default();
    for (id, _) in &asking {
        let mut deferred = Vec::new();
        let facts = run.facts[id];
        let imported = imported(facts, &modules[id], found.behind.get(id).map_or(&[], Vec::as_slice), |target| {
            loaded_with.get(&target).is_some_and(|loaded| loaded.contains(id))
        });
        // What the file's own load has loaded before an import runs runs whether or not that import is lazy: what needs
        // no more of the file's settled imports than come before it.
        let ranks: OnceCell<FxHashMap<FileId, usize>> = OnceCell::new();
        let mut skipped = BTreeSet::new();
        for (module, target, at) in imported {
            let before = facts.load_effects.settled.partition_point(|(_, offset)| *offset < at);
            let preloaded =
                |file: &FileId| ranks.get_or_init(|| run.preloaded(*id)).get(file).is_some_and(|rank| *rank <= before);
            if known.insert(target) {
                let loads = std::iter::once(target).chain(loaded_with.get(&target).into_iter().flatten().copied());
                found.record(&run, summaries.as_ref(), &mut per_module, target, &loads.collect::<Vec<_>>());
            }
            let effects = found.by_target.get(&target).into_iter().flatten().map(|(file, _)| *file);
            let calls = found.uncertain.get(&target).into_iter().flatten();
            let files: FxHashSet<FileId> = effects.chain(calls.clone().map(|call| call.file)).collect();
            if files.iter().any(|file| *file == target || !preloaded(file)) {
                deferred.push((module, target));
                // Importing a module the file's own load has loaded changes nothing.
                let imports = calls.flat_map(|call| call.imported.iter().flat_map(Imported::modules));
                skipped.extend(files.into_iter().chain(imports).filter(|file| *file != target && preloaded(file)));
            }
        }
        if !deferred.is_empty() {
            found.deferred.insert(*id, deferred);
        }
        if !skipped.is_empty() {
            found.preloaded.insert(*id, skipped.into_iter().collect());
        }
    }
    found
}

// The modules the file's imports and its reads of names other modules bind lazily load, with the file each loads and
// the offset of the import. A lazy import whose names are read before the first step to run code after it defers
// nothing, nor what reading them loads, unless its module's load, which `loads_back` tells, imports the file back after
// a statement between bound a name.
fn imported(
    facts: &FileFacts,
    modules: &ModuleFacts<FileId>,
    behind: &[Behind],
    loads_back: impl Fn(FileId) -> bool,
) -> Vec<(String, FileId, u32)> {
    let prompt = &facts.load_effects.prompt;
    let loaded = behind.iter().filter(|behind| prompt.binary_search(&behind.read).is_err()).map(Behind::loaded);
    let imported = modules.loading.deferrable.iter().chain(&modules.loading.installed);
    let imported = imported.map(|(module, target)| (module.clone(), *target, imported_at(facts, module)));
    let past_bindings = &facts.load_effects.prompt_past_bindings;
    imported
        .chain(loaded)
        .filter(|(module, target, _)| {
            prompt.binary_search(module).is_err()
                || (past_bindings.binary_search(module).is_ok() && loads_back(*target))
        })
        .collect()
}

// Where the file first imports `module` at module level; each module the file defers was imported there.
fn imported_at(facts: &FileFacts, module: &str) -> u32 {
    let imported = &facts.load_effects.imported_at;
    let found = imported.binary_search_by(|(name, _)| name.as_str().cmp(module));
    imported[found.expect("the facts list where each module they defer is imported")].1
}

impl LoadTimeEffects {
    // Records the classes each file calls `__subclasses__()` on, with the modules of the run that define a subclass of
    // each, and gives the files that call it by each such class.
    fn record_walked(
        &mut self,
        indexed: &[(FileId, &FileFacts)],
        modules: &FxHashMap<FileId, ModuleFacts<FileId>>,
        facts: &FxHashMap<FileId, &FileFacts>,
        graph: &ClassGraph,
        home: impl Fn(FileId, &str) -> Option<ClassKey>,
    ) -> FxHashMap<ClassKey, Vec<FileId>> {
        let mut walkers: FxHashMap<ClassKey, Vec<FileId>> = FxHashMap::default();
        for (id, _) in indexed {
            let mut walked = Vec::new();
            for WalkedClass { module, file, class } in &modules[id].loading.walked {
                let Some(key) = home(*file, class) else {
                    continue;
                };
                let mut defining: Vec<String> = graph
                    .subclasses(&key)
                    .into_iter()
                    .map(|(file, _)| facts[file].load_effects.module.clone())
                    .collect();
                defining.sort_unstable();
                defining.dedup();
                walked.push((format!("{module}.{class}"), defining));
                walkers.entry(key).or_default().push(*id);
            }
            if !walked.is_empty() {
                self.walked.insert(*id, walked);
            }
        }
        walkers
    }

    // What loading `target` changes, and calls in other modules of the run, through each module in `loads` its load
    // loads.
    // The modules of one target's loads are mostly another's too, so `per_module` keeps what each one's load does.
    fn record(
        &mut self,
        run: &LoadGraph,
        summaries: Option<&Summaries>,
        per_module: &mut FxHashMap<FileId, ModuleLoad>,
        target: FileId,
        loads: &[FileId],
    ) {
        for load in loads {
            per_module.entry(*load).or_insert_with(|| ModuleLoad {
                effects: run.effects(*load),
                calls: summaries.map_or_else(Vec::new, |summaries| uncertain_calls(summaries, *load)),
            });
        }
        let effects: Vec<(FileId, Effect)> =
            loads.iter().flat_map(|load| per_module[load].effects.iter().cloned()).collect();
        if !effects.is_empty() {
            self.by_target.insert(target, effects);
        }
        // A module that has loaded before a call of the target's load runs, the target's packages' or one the load
        // loads, imports again as a no-op.
        let before: OnceCell<FxHashSet<FileId>> = OnceCell::new();
        let calls: Vec<FileCall> = loads
            .iter()
            .flat_map(|load| per_module[load].calls.iter().map(move |(call, imported)| (*load, call, imported)))
            .filter_map(|(file, call, imported)| {
                let Some(imported) = imported else {
                    return Some(FileCall { file, call: call.clone(), imported: None });
                };
                let before = before
                    .get_or_init(|| run.packages_loaded(target).into_iter().chain(loads.iter().copied()).collect());
                let left = imported.left(|module| before.contains(&module));
                Some(FileCall { file, call: left.resolve(|_| false)?.clone(), imported: Some(left) })
            })
            .collect();
        if !calls.is_empty() {
            self.uncertain.insert(target, calls);
        }
    }
}

impl LoadGraph<'_> {
    // What reading each name the file's from-imports take from a module of the run loads, when that module binds the
    // name with a `lazy from` import: that import's module and its submodule of the name, through each such module in
    // turn. The importing module's resolved imports name the module, which it binds the name from.
    fn behind_lazy_names(
        &self,
        modules: &FxHashMap<FileId, ModuleFacts<FileId>>,
        facts: &FileFacts,
        deferrable: &[(String, FileId)],
    ) -> Vec<Behind> {
        let mut found = Vec::new();
        for read in &facts.load_effects.deferrable {
            let Some((source, name)) = read.rsplit_once('.') else {
                continue;
            };
            let Some((_, start)) = deferrable.iter().find(|(module, _)| module == source) else {
                continue;
            };
            let at = imported_at(facts, source);
            found.extend(self.lazily_bound(modules, *start, name).into_iter().map(|(module, target)| Behind {
                read: read.clone(),
                module: module.to_owned(),
                target,
                at,
            }));
        }
        found
    }

    // The modules of the run a load of `target` loads along with it: those it imports eagerly, with their packages, and
    // those it loads by reading a name a lazy import binds: its own, as `heavy.x` after `lazy import heavy`, or another
    // module's, as `from other import name` when `other` holds `lazy from heavy import name`; and those their loads
    // load in turn.
    fn loaded_with(&self, modules: &FxHashMap<FileId, ModuleFacts<FileId>>, target: FileId) -> Vec<FileId> {
        let mut found = Vec::new();
        let mut seen = self.packages_loaded(target);
        seen.insert(target);
        let mut pending = vec![target];
        while let Some(file) = pending.pop() {
            let reified = self.facts[&file].load_effects.reified.iter();
            let reified = reified.filter_map(|module| self.by_name.get(module.as_str()).copied());
            for loaded in reified.chain(self.eager_imports(file)) {
                if seen.insert(loaded) {
                    found.push(loaded);
                    pending.push(loaded);
                }
            }
            for read in &self.facts[&file].load_effects.reads {
                let segments: Vec<&str> = read.split('.').collect();
                let source = (1..segments.len())
                    .rev()
                    .find_map(|at| Some((*self.by_name.get(segments[..at].join(".").as_str())?, segments[at])));
                let Some((source, name)) = source else {
                    continue;
                };
                for (_, loaded) in self.lazily_bound(modules, source, name) {
                    if self.facts.contains_key(&loaded) && seen.insert(loaded) {
                        found.push(loaded);
                        pending.push(loaded);
                    }
                }
            }
        }
        found
    }

    // What reading `name` of the module `file` loads when the module binds it with a lazy import: that import's module
    // and its submodule of the name, through each such module in turn.
    fn lazily_bound<'m, 'n>(
        &'n self,
        modules: &'m FxHashMap<FileId, ModuleFacts<FileId>>,
        mut file: FileId,
        mut name: &'n str,
    ) -> Vec<(&'m str, FileId)> {
        let mut found = Vec::new();
        let mut seen = FxHashSet::default();
        while seen.insert(file)
            && let Some(lazy) = self
                .facts
                .get(&file)
                .and_then(|facts| facts.load_effects.lazy_names.iter().find(|lazy| lazy.name == name))
        {
            let submodule = format!("{}.{}", lazy.module, lazy.member);
            let targets = &modules[&file].loading.deferrable;
            // A module being read from has loaded, and each package that holds it before it, as `lazy from pkg import
            // name` in `pkg/__init__.py` names.
            let loaded: Vec<&str> = module_and_packages(&self.facts[&file].load_effects.module).collect();
            found.extend(
                targets
                    .iter()
                    .filter(|(module, _)| *module == lazy.module || *module == submodule)
                    .filter(|(module, _)| !loaded.contains(&module.as_str()))
                    .map(|(module, target)| (module.as_str(), *target)),
            );
            let Some((_, next)) = targets.iter().find(|(module, _)| *module == lazy.module) else {
                break;
            };
            (file, name) = (*next, lazy.member.as_str());
        }
        found
    }

    // The modules of the run the load of `importer` loads whatever it defers, each with how many of its settled eager
    // imports must run first: none for it, the packages that hold it and what their eager imports load, else the
    // number up to the first settled import that loads it, through what that import's module imports eagerly.
    fn preloaded(&self, importer: FileId) -> FxHashMap<FileId, usize> {
        let mut loaded: FxHashMap<FileId, usize> =
            self.packages_loaded(importer).into_iter().map(|file| (file, 0)).collect();
        loaded.insert(importer, 0);
        for (count, (module, _)) in self.facts[&importer].load_effects.settled.iter().enumerate() {
            let mut pending: Vec<FileId> = self.packages_of(module).collect();
            while let Some(file) = pending.pop() {
                if let Entry::Vacant(slot) = loaded.entry(file) {
                    slot.insert(count + 1);
                    pending.extend(self.eager_imports(file));
                }
            }
        }
        loaded
    }

    // The packages that hold `target`, which have loaded before it runs, and what their eager imports load.
    fn packages_loaded(&self, target: FileId) -> FxHashSet<FileId> {
        let packages = self.packages_of(&self.facts[&target].load_effects.module).filter(|package| *package != target);
        self.eager_closure(packages.collect())
    }

    // The files of the run of the module and of the packages that hold it.
    fn packages_of<'m>(&'m self, module: &'m str) -> impl Iterator<Item = FileId> + 'm {
        module_and_packages(module).filter_map(|module| self.by_name.get(module).copied())
    }

    fn eager_closure(&self, mut seen: FxHashSet<FileId>) -> FxHashSet<FileId> {
        let mut pending: Vec<FileId> = seen.iter().copied().collect();
        while let Some(file) = pending.pop() {
            for loaded in self.eager_imports(file) {
                if seen.insert(loaded) {
                    pending.push(loaded);
                }
            }
        }
        seen
    }

    fn eager_imports(&self, file: FileId) -> impl Iterator<Item = FileId> + '_ {
        self.eager[&file].iter().copied()
    }

    fn effects(&self, target: FileId) -> Vec<(FileId, Effect)> {
        let Some(facts) = self.facts.get(&target) else {
            return Vec::new();
        };
        let loading = &facts.load_effects;
        let mut effects: Vec<(FileId, Effect)> = loading
            .effects
            .iter()
            .filter(|effect| match &effect.change {
                Change::Fill { method, place } if method == "register" => self.registers(place),
                // Changing an object's namespace changes its attributes, whatever the object is.
                Change::Fill { place, .. } => place.ends_with(".__dict__") || self.holds_a_container(place),
                _ => true,
            })
            .map(|effect| (target, effect.clone()))
            .collect();
        effects.extend(self.registrations(target).into_iter().map(|effect| (target, effect)));
        let stub = self.files.stub_of(target).filter(|stub| self.facts.contains_key(stub));
        // A module `__getattr__` supplies any name the stub declares.
        if let Some(stub) = stub
            && facts.star_imports.is_empty()
            && let Some((names, line)) = &self.facts[&stub].load_effects.stub
            && !loading.bound.iter().any(|name| name == "__getattr__" || names.contains(name))
        {
            effects.push((stub, Effect { line: *line, change: Change::StubOnlyNames, through: None }));
        }
        effects.sort_by(|(left_file, left), (right_file, right)| {
            (self.files.path(*left_file), left).cmp(&(self.files.path(*right_file), right))
        });
        effects.dedup();
        effects
    }

    // Whether the dotted place starts at a module of the run's variable that holds a list, dict or set; a module or an
    // object of another kind may define a method of the same name that changes nothing.
    fn registers(&self, place: &str) -> bool {
        place.rsplit_once('.').is_some_and(|(module, name)| {
            self.by_name.get(module).is_some_and(|file| registers(self.facts[file], name))
        })
    }

    fn holds_a_container(&self, place: &str) -> bool {
        place.split('[').next().and_then(|path| path.rsplit_once('.')).is_some_and(|(module, variable)| {
            self.by_name.get(module).is_some_and(|file| container(self.facts[file], variable).is_some())
        })
    }

    // Defining a subclass adds it to what `__subclasses__()` returns on each class above it, which another module may
    // read to register it.
    fn registrations(&self, target: FileId) -> Vec<Effect> {
        let loading = &self.facts[&target].load_effects;
        // Few targets define a class another module walks, so only those spell out their imports.
        let imports = OnceCell::new();
        let imports_caller = |caller: FileId| {
            imports
                .get_or_init(|| with_packages(&loading.imports).collect::<FxHashSet<&str>>())
                .contains(self.facts[&caller].load_effects.module.as_str())
        };
        let mut effects = Vec::new();
        for (class, line) in &loading.classes {
            let callers = self.registered.get(&(target, class.clone())).into_iter().flatten();
            for (walked, caller) in callers.filter(|(_, caller)| *caller != target && !imports_caller(*caller)) {
                let base = format!("{}.{}", self.facts[&walked.0].load_effects.module, walked.1);
                effects.push(Effect {
                    line: *line,
                    change: Change::Registers { base, caller: self.facts[caller].load_effects.module.clone() },
                    through: None,
                });
            }
        }
        effects
    }
}
