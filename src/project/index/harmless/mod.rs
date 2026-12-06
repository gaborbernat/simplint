// Which function and class bodies run harmlessly; `uncertain_lazy_import.md` lists what a harmless body may do. The
// invariants: a body's own statements decide its hazard alone, in `facts::bodies`; what it runs beyond them are edges
// here, so a body is harmless only when it has no hazard, nothing blocks it, and every body it reaches is harmless; a
// body that reaches itself never is; and a path several bodies define is harmless only when each is.
mod definitions;
mod edges;
mod load;

pub(super) use definitions::{container, registers};

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use super::call_targets::Target;
use super::classes::{ClassGraph, Classes};
use super::resolve::ClassKey;
use super::{FileId, FileIds, ImportResolver, ModuleMaps, SourceOf};
use crate::project::facts::{Bodies, Body, Callee, Reach, Shape, Strict};
use crate::project::{Effect, FileFacts};

// The re-exports a name is followed through before it counts as unknown, which only an import cycle reaches.
const REEXPORT_HOPS: usize = 32;

// The functions and classes of the run, and whether calling each that a lazily imported module's load reaches is
// proven harmless: its body changes nothing outside its own locals and the instance it builds, raises nothing it does
// not catch, is not recursive, and calls only harmless code of the run or of the table. The loads of the run's modules
// follow the bodies as nodes, as a function's import runs them.
pub(super) struct Summaries<'r> {
    // The first body of each path, which stands for every body the path has.
    nodes: Rc<FxHashMap<ClassKey, usize>>,
    // The other bodies of a path, by its first: a function each arm of a branch defines, or a property's setter. The
    // path is harmless only when each is, and a property when any is.
    variants: FxHashMap<usize, Vec<usize>>,
    // Each body with its place among its file's, as first collected: a function's only outlined.
    bodies: Vec<(FileId, usize, &'r Body)>,
    // The function bodies of each file that has some, in full, collected the first time a reached function needs them.
    full: FxHashMap<FileId, OnceCell<Full>>,
    // The bodies in full of files parsed ahead of the walk, which takes each the first time it needs it.
    parsed: RefCell<FxHashMap<FileId, Bodies>>,
    // The run's modules, sorted, whose loads are the nodes after the bodies.
    loads: Vec<FileId>,
    // The verdict of each body and load the lazily imported modules' loads reach.
    verdicts: Verdicts,
    // The verdict of each body when each module a function imports has loaded already.
    unloaded: Verdicts,
    // What each settled body and load runs, the loads of the modules it imports among them.
    settled: Collected,
    // What each function a module's load runs of its own runs in other modules, once worked out.
    through_own: RefCell<FxHashMap<usize, Rc<OwnRuns>>>,
    // The parameters of each body that must hold values of builtin types, through the calls passing them on.
    strict: RefCell<FxHashMap<usize, Rc<[Strict]>>>,
    // The changes each body makes to the objects its call passes, through the calls passing them on.
    changes: RefCell<FxHashMap<usize, Rc<[PassedChange]>>>,
    // Whether building each class runs only code outside the run, which every load-time call of the class asks.
    outside_built: RefCell<FxHashMap<usize, bool>>,
    // The run's modules by their dotted names, which a name an argument holds resolves through.
    modules: &'r FxHashMap<&'r str, FileId>,
    facts: &'r FxHashMap<FileId, &'r FileFacts>,
    graph: &'r ClassGraph<'r>,
    resolver: &'r ImportResolver,
    // The run's files, and those a function's call resolves to outside it, as a module only a stub of the run gives.
    files: RefCell<Arc<FileIds>>,
    source: &'r SourceOf<'r>,
    home: Home<'r>,
    // The names each file binds by imports of different origins, which may hold either.
    ambiguous: &'r FxHashSet<(FileId, &'r str)>,
    // The modules each file star-imports, which supply the names it does not bind.
    starred: &'r FxHashMap<FileId, Vec<FileId>>,
    // The module variables some file of the run sets as attributes, as `other.VERSION = ...`, which then hold anything.
    written: FxHashSet<(FileId, &'r str)>,
    // The module variables whose object some file of the run fills, as `other.HANDLERS["a"] = handler`, which then
    // holds anything though it stays the builtin its binding made.
    filled: FxHashSet<(FileId, &'r str)>,
    // The modules some file of the run sets an attribute of under a computed name, which may be any of their variables.
    computed_written: FxHashSet<FileId>,
}

// A file's bodies in full, the names they call, and where those are defined.
struct Full {
    bodies: Vec<Body>,
    callees: Vec<Callee>,
    targets: Vec<Target<FileId>>,
}

// A file's bodies in full, parsed ahead of the walk, with where the names they call are defined, when the run's files
// tell.
struct Ahead {
    bodies: Bodies,
    targets: Vec<Option<Target<FileId>>>,
}

// A body with the names its file's bodies call and where each is defined.
#[derive(Clone, Copy)]
struct FullBody<'b> {
    body: &'b Body,
    names: &'b [Callee],
    targets: &'b [Target<FileId>],
}

// What a module's own function runs in other modules of the run through the module's functions it calls in turn: the
// bodies, what each call site of a body comes to for the objects it passes, and the names whose code is unknown.
#[derive(Default)]
struct OwnRuns {
    bodies: Vec<usize>,
    sites: Vec<(usize, Verdict)>,
    unknown: Vec<Unknown>,
}

impl OwnRuns {
    fn extend(&mut self, other: &Self) {
        self.bodies.extend(&other.bodies);
        self.sites.extend(other.sites.iter().cloned());
        self.unknown.extend(other.unknown.iter().cloned());
    }
}

// The file and name a name re-exported from another module of the run is defined at, when a body defines it.
type Home<'r> = Box<dyn Fn(FileId, &str) -> Option<ClassKey> + 'r>;

type Verdicts = FxHashMap<usize, Verdict>;

// What `settle` works out: each node's verdict, the verdict when every module a function imports has loaded already,
// and the walk the verdicts come from.
struct Settled {
    verdicts: Verdicts,
    unloaded: Verdicts,
    collected: Collected,
}

// The nodes a walk reached in the order it met them, each node's place in that order, and what each runs, by place.
#[derive(Default)]
struct Collected {
    dense: FxHashMap<usize, usize>,
    order: Vec<usize>,
    edges: Vec<Vec<usize>>,
}

impl Collected {
    // The walk from `pending` through what `step` gives each node it meets runs, which it asks once per node.
    fn of(mut pending: Vec<usize>, mut step: impl FnMut(usize) -> Vec<usize>) -> Self {
        let mut dense: FxHashMap<usize, usize> = FxHashMap::default();
        let (mut order, mut edges) = (Vec::new(), Vec::new());
        while let Some(node) = pending.pop() {
            let Entry::Vacant(slot) = dense.entry(node) else {
                continue;
            };
            slot.insert(order.len());
            order.push(node);
            let callees = step(node);
            pending.extend(&callees);
            edges.push(callees);
        }
        let edges =
            edges.into_iter().map(|callees: Vec<usize>| callees.iter().map(|callee| dense[callee]).collect()).collect();
        Self { dense, order, edges }
    }
}

// What a name a statement calls holds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Definition<'t> {
    Body(usize),
    // A module variable of the run bound to a call of a class of the run: an instance of that class.
    Instance(usize),
    // A name of a stub-only module of the run, as a compiled module has: simplint reads none of its code.
    Unread(FileId),
    // A class of a stub-only module: its code is unread too, but building an instance is taken to change only that
    // instance.
    CompiledClass(FileId),
    // A module variable of the run, or an attribute no class of the run defines, whose value is unknown.
    Value(FileId),
    // What a callable outside the run returned, as `impl = pluggy.HookimplMarker(NAME)`, whose methods are outside too.
    Returned,
    Outside(Cow<'t, str>),
}

// What a statement that runs while a module loads runs in other modules of the run.
#[derive(Default)]
pub(super) struct Reached {
    pub(super) runs: Vec<ReachedBody>,
    pub(super) unknown: Vec<Unknown>,
}

// A definition a load-time statement runs, whether reading a property runs it, and when a function of the module
// itself calls it, which judges it as a plain call, what its call sites there come to for the objects they pass.
pub(super) struct ReachedBody {
    pub(super) node: usize,
    pub(super) read: bool,
    pub(super) through_own: Option<Verdict>,
}

impl ReachedBody {
    fn called(node: usize) -> Self {
        Self { node, read: false, through_own: None }
    }

    fn read(node: usize) -> Self {
        Self { node, read: true, through_own: None }
    }
}

// What the walk from a load-time statement makes of a function of the loading module: a body it runs, as when loading
// a module a function imports runs it, or what the function runs in other modules in turn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OwnCode {
    Runs,
    Followed,
}

// A name of another module whose code simplint cannot read, or whose code it read but cannot follow with what the
// statement passes, which is unproven rather than unknown, with what the walk met there.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Unknown {
    pub(super) callee: String,
    pub(super) seen: Seen,
    unproven: bool,
}

// What the walk met: code it calls, a member read that may run a property, a module's `__getattr__`, or an object of
// unknown value.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Seen {
    Code,
    Read,
    Getattr,
    Object,
}

impl Seen {
    fn of(read: bool) -> Self {
        if read { Self::Read } else { Self::Code }
    }
}

impl Unknown {
    fn code(callee: String, read: bool) -> Self {
        Self { callee, seen: Seen::of(read), unproven: false }
    }

    fn object(callee: String) -> Self {
        Self { callee, seen: Seen::Object, unproven: false }
    }

    fn unfitted(callee: String, read: bool) -> Self {
        Self { callee, seen: Seen::of(read), unproven: true }
    }

    pub(super) fn verdict(&self) -> Verdict {
        if self.unproven { Verdict::Unproven } else { Verdict::Unknown }
    }
}

// How sure the walk is about what running a body does, in rising order: a change found anywhere outweighs what the
// walk could not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Harmless,
    // No change found to state that outlives the call, though not all it runs is proven harmless: a change to an object
    // the call built or the walk cannot tell, an exception it raises, what it is passed, or a callee it cannot name.
    Unproven,
    // Unproven because it fills the named global of its module once, under a test that the global is still empty.
    Caches(Rc<str>),
    // Some of what it runs is code simplint does not read.
    Unknown,
    // It changes state that outlives the call.
    Unsafe(Cause),
}

impl Verdict {
    // Running both: the first change found, so that the cause does not depend on which kind of change it is, else the
    // less sure; a filled cache names why a body is unproven, which a bare unproven does not.
    pub(super) fn join(self, other: Self) -> Self {
        match (&self, &other) {
            (Self::Unproven, Self::Caches(_)) => other,
            _ if self.rank() >= other.rank() => self,
            _ => other,
        }
    }

    pub(super) fn rank(&self) -> u8 {
        match self {
            Self::Harmless => 0,
            Self::Unproven | Self::Caches(_) => 1,
            Self::Unknown => 2,
            Self::Unsafe(_) => 3,
        }
    }
}

// The change that makes a body unsafe, its own or one of a callee it reaches, by what it changes: the walk shares the
// names it holds, an uncertain call the index keeps owns them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Cause<N = Rc<str>> {
    // A store to, or a method call on, `call`, the object the dotted name holds.
    Changes { subject: N, call: bool },
    // A store to the name a `global` or `nonlocal` declaration names.
    Rebinds(N),
    // A call of the named function, which changes the process.
    ProcessCall(&'static str),
    // A builtin that changes what it is passed, given the object the dotted name holds.
    SharedArgument { function: N, subject: N },
    // Importing the module, whose load changes shared state: the object it changes, when the change has one.
    LoadEffect { module: N, changes: Option<N> },
    // An initializer run on an object the statement did not build.
    Initializer,
}

impl Cause {
    fn changed(&self) -> Option<Rc<str>> {
        match self {
            Self::Changes { subject, .. } | Self::SharedArgument { subject, .. } | Self::Rebinds(subject) => {
                Some(Rc::clone(subject))
            }
            Self::LoadEffect { changes, .. } => changes.clone(),
            // Only what a module's load comes to asks, and a load is never an initializer run.
            _ => None,
        }
    }

    pub(super) fn owned(&self) -> Cause<String> {
        match self {
            Self::Changes { subject, call } => Cause::Changes { subject: subject.to_string(), call: *call },
            Self::Rebinds(name) => Cause::Rebinds(name.to_string()),
            Self::ProcessCall(function) => Cause::ProcessCall(function),
            Self::SharedArgument { function, subject } => {
                Cause::SharedArgument { function: function.to_string(), subject: subject.to_string() }
            }
            Self::LoadEffect { module, changes } => {
                Cause::LoadEffect { module: module.to_string(), changes: changes.as_deref().map(str::to_owned) }
            }
            Self::Initializer => Cause::Initializer,
        }
    }
}

// A change a body makes to an object its call passes, a method call, `call`, or a store: unsafe only when the call
// passes an object that outlives it. A classmethod's receiver is a class. A method that changes its receiver changes
// the object it is called on, whichever way its body does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PassedChange {
    Receiver { class: bool },
    Parameter { position: Option<u16>, name: String, call: bool, default: Option<Shape> },
}

// What a change to an object a call passes comes to at the call: nothing, for a method of a builtin value the caller
// built; unproven, for an object the call built or the walk cannot tell; unsafe, for one that outlives the call; or a
// change to what the caller is passed in turn.
enum AtCall {
    Harmless,
    Unproven,
    Unsafe(Cause),
    Passes(PassedChange),
}

impl AtCall {
    // What the change comes to where what the caller is passed in turn is not followed, which leaves it unproven.
    fn verdict(self) -> Verdict {
        match self {
            Self::Harmless => Verdict::Harmless,
            Self::Unsafe(cause) => Verdict::Unsafe(cause),
            Self::Unproven | Self::Passes(_) => Verdict::Unproven,
        }
    }
}

// What a body runs: the definitions it calls, how sure the walk is about what else it runs on its own, and about its
// own statements, which a decorator applied in the form that leaves them out disregards.
struct Edges {
    callees: Vec<usize>,
    blocked: Verdict,
    hazard: Verdict,
    // The callees the body passes, or may pass, an argument their forms may run project code on.
    misfits: Vec<usize>,
}

impl Edges {
    fn empty(verdict: Verdict) -> Self {
        Self { callees: Vec::new(), blocked: verdict.clone(), hazard: verdict, misfits: Vec::new() }
    }
}

impl<'r> Summaries<'r> {
    // Only what the load-time statements of `targets` reach is settled. `changes` gives what a module changes in
    // shared state while it loads, as `side-effect-lazy-import` reports.
    pub(super) fn solve(
        indexed: &[(FileId, &'r FileFacts)],
        maps: &'r ModuleMaps<'r>,
        Classes { graph, reexports }: Classes<'r>,
        resolver: &'r ImportResolver,
        source: &'r SourceOf<'r>,
        targets: &[FileId],
        changes: impl Fn(FileId) -> Vec<(FileId, Effect)>,
    ) -> Self {
        let bodies: Vec<(FileId, usize, &Body)> = indexed
            .iter()
            .flat_map(|(id, facts)| facts.bodies.entries.iter().enumerate().map(|(at, body)| (*id, at, body)))
            .collect();
        let mut nodes: FxHashMap<ClassKey, usize> = FxHashMap::default();
        let mut variants: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
        for (node, (file, _, body)) in bodies.iter().enumerate() {
            match nodes.entry((*file, body.path.clone())) {
                Entry::Occupied(first) => variants.entry(*first.get()).or_default().push(node),
                Entry::Vacant(slot) => _ = slot.insert(node),
            }
        }
        let full =
            bodies.iter().filter(|(_, _, body)| body.outline).map(|(file, _, _)| (*file, OnceCell::new())).collect();
        let mut loads: Vec<FileId> = indexed.iter().map(|(id, _)| *id).collect();
        loads.sort_unstable();
        let mut written: FxHashSet<(FileId, &str)> = FxHashSet::default();
        let mut filled: FxHashSet<(FileId, &str)> = FxHashSet::default();
        let mut computed_written: FxHashSet<FileId> = FxHashSet::default();
        for module in indexed.iter().filter_map(|(id, _)| resolver.modules.get(id)) {
            written.extend(file_names(&module.rebound));
            filled.extend(file_names(&module.filled));
            computed_written.extend(module.computed_writes.iter().copied());
        }
        let nodes = Rc::new(nodes);
        let known = Rc::clone(&nodes);
        let mut summaries = Self {
            nodes,
            variants,
            bodies,
            full,
            parsed: RefCell::default(),
            loads,
            verdicts: FxHashMap::default(),
            unloaded: FxHashMap::default(),
            settled: Collected::default(),
            through_own: RefCell::default(),
            strict: RefCell::default(),
            changes: RefCell::default(),
            outside_built: RefCell::default(),
            modules: &maps.by_name,
            facts: &maps.facts,
            graph,
            resolver,
            files: RefCell::new(Arc::clone(&resolver.files)),
            source,
            home: Box::new(reexports.home(move |key| known.contains_key(key))),
            ambiguous: &reexports.ambiguous,
            starred: &reexports.starred,
            written,
            filled,
            computed_written,
        };
        summaries.parse_ahead(targets);
        let mut reached = Vec::new();
        for module in targets {
            for (call, target) in summaries.facts[module].load_effects.calls.iter().zip(summaries.targets(*module)) {
                reached.extend(
                    summaries.reached(*module, call, target, OwnCode::Followed).runs.into_iter().map(|run| run.node),
                );
            }
        }
        let Settled { verdicts, unloaded, collected } = summaries.settle(reached, changes);
        (summaries.verdicts, summaries.unloaded, summaries.settled) = (verdicts, unloaded, collected);
        summaries
    }

    // The verdicts of the nodes `reached` leads to, each node's edges collected once, and what they come to when every
    // module a function imports has loaded already, which makes each import a no-op.
    fn settle(&self, pending: Vec<usize>, changes: impl Fn(FileId) -> Vec<(FileId, Effect)>) -> Settled {
        let mut blocked = Vec::new();
        let settled = Collected::of(pending, |node| {
            // A body's own hazard blocks it, as does any body that shares its path.
            let (callees, stopped) = if let Some(module) = self.load_module(node) {
                let load = self.load_edges(module);
                let effects = changes(module);
                let own = match effects.first() {
                    Some(_) => Verdict::Unsafe(Cause::LoadEffect {
                        module: Rc::from(self.facts[&module].load_effects.module.as_str()),
                        changes: effects.iter().find_map(|(_, effect)| effect.change.changed()).map(Rc::from),
                    }),
                    None => Verdict::Harmless,
                };
                (load.callees, own.join(load.blocked))
            } else {
                let Edges { mut callees, blocked, hazard, .. } = self.callee_edges(node);
                callees.extend(self.variants.get(&node).into_iter().flatten());
                (callees, hazard.join(blocked))
            };
            blocked.push(stopped);
            callees
        });
        let Collected { order, edges, .. } = &settled;
        let loads: Vec<Option<FileId>> = order.iter().map(|node| self.load_module(*node)).collect();
        let once: Vec<bool> = loads.iter().map(Option::is_some).collect();
        // What a load comes to, its own change or one of what it runs, is the import's, worded by the module.
        let imported = |member: usize, verdict: Verdict| match (loads[member], verdict) {
            (Some(file), Verdict::Unsafe(cause)) => Verdict::Unsafe(Cause::LoadEffect {
                module: Rc::from(self.facts[&file].load_effects.module.as_str()),
                changes: cause.changed(),
            }),
            (_, verdict) => verdict,
        };
        let unloaded: Vec<Vec<usize>> =
            edges.iter().map(|callees| callees.iter().copied().filter(|callee| !once[*callee]).collect()).collect();
        let no_op = |member: usize, verdict: Verdict| if once[member] { Verdict::Harmless } else { verdict };
        Settled {
            verdicts: order.iter().copied().zip(component_verdicts(edges, &blocked, &once, imported)).collect(),
            unloaded: order.iter().copied().zip(component_verdicts(&unloaded, &blocked, &once, no_op)).collect(),
            collected: settled,
        }
    }

    fn node(&self, key: &ClassKey) -> Option<usize> {
        self.nodes.get(key).copied()
    }

    // How sure the walk is that what a load-time statement reaches runs harmlessly: a decorator in the form whose only
    // hazard is setting attributes on what it decorates, which the decorated statement has just made, by what it calls.
    pub(super) fn verdict(&self, node: usize, reach: &Reach) -> Verdict {
        self.judged(&self.verdicts, node, reach)
    }

    // The verdict when each module a function imports has loaded before, so that importing it changes nothing.
    pub(super) fn verdict_unloaded(&self, node: usize, reach: &Reach) -> Verdict {
        self.judged(&self.unloaded, node, reach)
    }

    // The modules the body, or a body it runs, imports whose loads are not harmless, each with what its load comes
    // to: each counts only while its module has not loaded before.
    pub(super) fn imports(&self, node: usize, reach: &Reach) -> Vec<(FileId, Verdict)> {
        let Collected { dense, order, edges } = &self.settled;
        let start = self.applied(node, reach).map_or_else(|| vec![node], |applied| applied.callees);
        let mut pending: Vec<usize> = start.iter().map(|node| dense[node]).collect();
        let mut seen = FxHashSet::default();
        let mut found = Vec::new();
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            let node = order[next];
            match self.load_module(node) {
                Some(file) if self.verdicts[&node] != Verdict::Harmless => {
                    found.push((file, self.verdicts[&node].clone()));
                }
                Some(_) => {}
                None => pending.extend(&edges[next]),
            }
        }
        found
    }

    fn judged(&self, verdicts: &Verdicts, node: usize, reach: &Reach) -> Verdict {
        match self.applied(node, reach) {
            Some(applied) => {
                applied.callees.iter().map(|callee| verdicts[callee].clone()).fold(applied.blocked, Verdict::join)
            }
            None => verdicts[&node].clone(),
        }
    }

    // An initializer that sets attributes on its receiver, which a statement naming it runs on the object it passes.
    pub(super) fn initializes(&self, node: usize) -> bool {
        self.full(node).is_some_and(|full| full.body.initializes)
    }

    // A body in full, with the names of its file's bodies call and their targets: a class's as first collected, a
    // function's once its file's are. A source that changed since its facts gives none.
    fn full(&self, node: usize) -> Option<FullBody<'_>> {
        let (file, at, body) = self.bodies[node];
        if !body.outline {
            let (names, targets) = (&self.facts[&file].bodies.callees, &self.resolver.modules[&file].calls.bodies);
            return Some(FullBody { body, names, targets });
        }
        let full = self.full[&file].get_or_init(|| self.collect(file));
        let found = full.bodies.get(at).filter(|full| full.path == body.path);
        found.map(|body| FullBody { body, names: &full.callees, targets: &full.targets })
    }

    // Parsing a file for its bodies in full is most of what the walk costs. The walk reads the bodies the load-time
    // statements of `targets` name, and those their calls and initializers reach in turn, as it works out what each
    // must be passed, so those files are parsed side by side, a round per step of calls. The walk still resolves each
    // file's names when it first needs them, which keeps the order files outside the run are numbered in.
    fn parse_ahead(&self, targets: &[FileId]) {
        let mut parsed: FxHashMap<FileId, Ahead> = FxHashMap::default();
        let mut seen: FxHashSet<usize> = FxHashSet::default();
        let mut pending: Vec<usize> = targets
            .iter()
            .flat_map(|module| self.targets(*module))
            .filter_map(|target| match self.definition(target) {
                Definition::Body(node) => Some(node),
                _ => None,
            })
            .collect();
        while !pending.is_empty() {
            pending.retain(|node| seen.insert(*node));
            let mut outlined: Vec<FileId> = pending
                .iter()
                .filter(|node| self.body(**node).outline)
                .map(|node| self.file(*node))
                .filter(|file| !parsed.contains_key(file))
                .collect();
            outlined.sort_unstable();
            outlined.dedup();
            let paths: Vec<(FileId, PathBuf)> = {
                let files = self.files.borrow();
                outlined.into_iter().map(|file| (file, files.path(file).to_path_buf())).collect()
            };
            let (facts, source) = (self.facts, self.source);
            let found: Vec<(FileId, PathBuf, Bodies)> = paths
                .into_par_iter()
                .map(|(file, path)| {
                    let bodies = full_bodies(source, facts[&file], &path);
                    (file, path, bodies)
                })
                .collect();
            for (file, path, bodies) in found {
                let targets = self.known_targets(&path, &bodies.callees);
                parsed.insert(file, Ahead { bodies, targets });
            }
            pending = pending.iter().flat_map(|node| self.called_ahead(*node, &parsed)).collect();
        }
        *self.parsed.borrow_mut() = parsed.into_iter().map(|(file, ahead)| (file, ahead.bodies)).collect();
    }

    // Where the names a file's bodies call are defined, as far as the run's files tell without numbering another.
    fn known_targets(&self, path: &Path, callees: &[Callee]) -> Vec<Option<Target<FileId>>> {
        let files = self.files.borrow();
        let known = |path: &Path| files.get(path);
        let targets = self.resolver.body_targets(path, callees).into_iter();
        targets
            .map(|target| match target {
                Target::Outside(name) => Some(Target::Outside(name)),
                Target::Run(path, at) => known(&path).map(|file| Target::Run(file, at)),
                Target::Member { file, class, name, bases_only } => {
                    known(&file).map(|file| Target::Member { file, class, name, bases_only })
                }
            })
            .collect()
    }

    // The bodies a function's calls run, from its file parsed ahead, and those a class's initializers are: only
    // functions are outlined, and a class body makes no calls of its own.
    fn called_ahead(&self, node: usize, parsed: &FxHashMap<FileId, Ahead>) -> Vec<usize> {
        let (file, at, first) = self.bodies[node];
        if !first.outline {
            return self.initializers(node).collect();
        }
        let Ahead { bodies, targets } = &parsed[&file];
        let body = bodies.entries.get(at).filter(|body| body.path == first.path);
        let calls = body.into_iter().flat_map(|body| &body.calls);
        calls
            .filter_map(|call| targets[call.callee as usize].as_ref())
            .filter_map(|target| match self.definition(target) {
                Definition::Body(body) => Some(body),
                _ => None,
            })
            .collect()
    }

    fn collect(&self, file: FileId) -> Full {
        let path = self.files.borrow().path(file).to_path_buf();
        let parsed = self.parsed.borrow_mut().remove(&file);
        let bodies = parsed.unwrap_or_else(|| full_bodies(self.source, self.facts[&file], &path));
        let targets = self
            .resolver
            .body_targets(&path, &bodies.callees)
            .into_iter()
            .map(|target| target.map_file(|path| FileIds::intern(&mut self.files.borrow_mut(), &path)))
            .collect();
        Full { bodies: bodies.entries, callees: bodies.callees, targets }
    }

    fn file(&self, node: usize) -> FileId {
        self.bodies[node].0
    }

    // The body as first collected, whose path, property and metaclass hold even for a function only outlined.
    fn body(&self, node: usize) -> &'r Body {
        self.bodies[node].2
    }

    pub(super) fn module_facts(&self, module: FileId) -> Option<&'r FileFacts> {
        self.facts.get(&module).copied()
    }

    pub(super) fn targets(&self, module: FileId) -> &'r [Target<FileId>] {
        &self.resolver.modules[&module].calls.load
    }

    pub(super) fn dotted(&self, node: usize) -> String {
        format!("{}.{}", self.facts[&self.file(node)].load_effects.module, self.body(node).path)
    }

    fn load_node(&self, module: FileId) -> Option<usize> {
        self.loads.binary_search(&module).ok().map(|position| self.bodies.len() + position)
    }

    fn load_module(&self, node: usize) -> Option<FileId> {
        node.checked_sub(self.bodies.len()).map(|position| self.loads[position])
    }

    // A name of the module of `file`, in full.
    fn spelled(&self, file: FileId, path: &str) -> Rc<str> {
        Rc::from(format!("{}.{path}", self.facts[&file].load_effects.module))
    }

    fn key(&self, node: usize) -> ClassKey {
        (self.file(node), self.body(node).path.clone())
    }
}

fn full_bodies(source: &SourceOf, facts: &FileFacts, path: &Path) -> Bodies {
    source(path).map_or_else(Default::default, |source| facts.bodies.full(&source))
}

fn file_names(lists: &[(FileId, Vec<String>)]) -> impl Iterator<Item = (FileId, &str)> {
    lists.iter().flat_map(|(file, names)| names.iter().map(|name| (*file, name.as_str())))
}

// A component of more than one body, or one that calls itself, is recursive; any other is harmless when it is not
// blocked and all it calls is.
// What each member comes to passes through `relabel` before its callers take it in.
fn component_verdicts(
    edges: &[Vec<usize>],
    blocked: &[Verdict],
    once: &[bool],
    relabel: impl Fn(usize, Verdict) -> Verdict,
) -> Vec<Verdict> {
    // Recursion the walk does not unroll may run without end, though it changes nothing the walk can see. A module's
    // load runs once, as importing it again while it loads gives the module as it stands, so only a cycle through no
    // load is recursion.
    let unbounded: Vec<Vec<usize>> =
        edges.iter().map(|callees| callees.iter().copied().filter(|callee| !once[*callee]).collect()).collect();
    let mut endless = vec![false; edges.len()];
    for component in components(&unbounded) {
        if component.len() > 1 || unbounded[component[0]].contains(&component[0]) {
            for member in component {
                endless[member] = true;
            }
        }
    }
    let mut verdicts = vec![Verdict::Harmless; edges.len()];
    for component in components(edges) {
        let recursive = component.iter().any(|member| endless[*member]);
        let start = if recursive { Verdict::Unproven } else { Verdict::Harmless };
        let verdict = component
            .iter()
            .flat_map(|member| {
                std::iter::once(&blocked[*member]).chain(edges[*member].iter().map(|callee| &verdicts[*callee]))
            })
            .cloned()
            .fold(start, Verdict::join);
        for member in component {
            verdicts[member] = relabel(member, verdict.clone());
        }
    }
    verdicts
}

// Tarjan's strongly connected components, each callee's before its callers'.
fn components(edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let unvisited = usize::MAX;
    let mut index = vec![unvisited; edges.len()];
    let mut low = vec![0; edges.len()];
    let mut on_stack = vec![false; edges.len()];
    let mut stack = Vec::new();
    let mut found = Vec::new();
    let mut counter = 0;
    for root in 0..edges.len() {
        if index[root] != unvisited {
            continue;
        }
        let mut work = vec![(root, 0)];
        while let Some((node, child)) = work.pop() {
            if child == 0 {
                (index[node], low[node]) = (counter, counter);
                counter += 1;
                stack.push(node);
                on_stack[node] = true;
            }
            if let Some(&callee) = edges[node].get(child) {
                work.push((node, child + 1));
                if index[callee] == unvisited {
                    work.push((callee, 0));
                } else if on_stack[callee] {
                    low[node] = low[node].min(index[callee]);
                }
                continue;
            }
            if let Some(&(caller, _)) = work.last() {
                low[caller] = low[caller].min(low[node]);
            }
            if low[node] == index[node] {
                let start = stack.iter().rposition(|member| *member == node).expect("a node is on the stack");
                let component = stack.split_off(start);
                for member in &component {
                    on_stack[*member] = false;
                }
                found.push(component);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use test_case::test_case;

    use super::Verdict::{Harmless, Unknown, Unproven};
    use super::{Cause, Verdict, component_verdicts};

    const CHDIR: Verdict = Verdict::Unsafe(Cause::ProcessCall("os.chdir"));
    const INITIALIZER: Verdict = Verdict::Unsafe(Cause::Initializer);

    #[test_case(&[vec![1], vec![]], &[Harmless, Harmless], &[], &[Harmless, Harmless] ; "chain")]
    #[test_case(&[vec![1], vec![]], &[Harmless, Unknown], &[], &[Unknown, Unknown] ; "unknown_callee")]
    #[test_case(&[vec![1], vec![]], &[Unproven, CHDIR], &[], &[CHDIR, CHDIR] ; "unsafe_callee_outweighs_unproven")]
    #[test_case(
        &[vec![1, 2], vec![], vec![]], &[Harmless, Unknown, CHDIR], &[], &[CHDIR, Unknown, CHDIR]
        ; "unsafe_outweighs_unknown"
    )]
    #[test_case(
        &[vec![1, 2], vec![], vec![]], &[Harmless, INITIALIZER, CHDIR], &[], &[INITIALIZER, INITIALIZER, CHDIR]
        ; "first_unsafe_callee_wins"
    )]
    #[test_case(&[vec![1], vec![]], &[CHDIR, INITIALIZER], &[], &[CHDIR, INITIALIZER] ; "own_change_before_callee")]
    #[test_case(&[vec![0]], &[Harmless], &[], &[Unproven] ; "calls_itself")]
    #[test_case(
        &[vec![1], vec![0], vec![]], &[Harmless, Harmless, Harmless], &[], &[Unproven, Unproven, Harmless]
        ; "cycle"
    )]
    #[test_case(
        &[vec![1], vec![0, 2], vec![]], &[Harmless, Harmless, CHDIR], &[], &[CHDIR, CHDIR, CHDIR]
        ; "cycle_reaching_unsafe"
    )]
    #[test_case(
        &[vec![1, 2], vec![2], vec![]], &[Harmless, Harmless, Harmless], &[], &[Harmless, Harmless, Harmless]
        ; "diamond"
    )]
    #[test_case(&[vec![1], vec![0]], &[Harmless, Harmless], &[0], &[Harmless, Harmless] ; "cycle_through_a_load")]
    #[test_case(&[vec![0]], &[Harmless], &[0], &[Harmless] ; "load_importing_itself")]
    #[test_case(
        &[vec![1], vec![0, 2], vec![2]], &[Harmless, Harmless, Harmless], &[0], &[Unproven, Unproven, Unproven]
        ; "load_cycle_reaching_recursion"
    )]
    #[test_case(
        &[vec![1, 2], vec![0], vec![1]], &[Harmless, Harmless, Harmless], &[0], &[Harmless, Harmless, Harmless]
        ; "cycles_all_through_a_load"
    )]
    #[test_case(
        &[vec![1], vec![0, 2], vec![1]], &[Harmless, Harmless, Harmless], &[0], &[Unproven, Unproven, Unproven]
        ; "recursion_inside_a_load_cycle"
    )]
    fn components_settle_callees_first(
        edges: &[Vec<usize>],
        blocked: &[Verdict],
        loads: &[usize],
        expected: &[Verdict],
    ) {
        let once: Vec<bool> = (0..edges.len()).map(|node| loads.contains(&node)).collect();
        assert_eq!(component_verdicts(edges, blocked, &once, |_, verdict| verdict), expected);
    }
}
