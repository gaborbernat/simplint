use std::cmp::Ordering;
use std::hash::Hash;
use std::iter;

use ruff_cache::{CacheKey, CacheKeyHasher};

use super::FileId;
use super::call_targets::Target;
use super::harmless::{Cause, OwnCode, Reached, Seen, Summaries, Verdict};
use crate::lazy_kinds::LazyFamily;
use crate::project::facts::{LoadCall, Reach};

// A statement that runs while a module loads and runs code another module of the run defines, which is not proven
// harmless; the rule words it and picks the detector that reports it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, ruff_macros::CacheKey)]
pub struct UncertainCall {
    pub(crate) line: u32,
    // How the statement runs the code: it calls it, decorates with it, defines a subclass whose hook runs it, or
    // reaches a method of an object.
    pub(crate) family: LazyFamily,
    // The dotted name of what runs, or of what the statement names when no definition of the run holds it.
    pub(crate) callee: String,
    // A property read rather than a call.
    pub(crate) read: bool,
    pub(crate) doubt: Doubt,
    pub(crate) cause: Option<CallCause>,
}

// Why the call is not proven harmless, in the order the rule's detectors list them: a change found, run by a metaclass
// or else by the class's own hooks; nothing found, though not all is proven; code simplint cannot read; a member read
// of such code; a module's `__getattr__`; an object of unknown value.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, ruff_macros::CacheKey)]
pub enum Doubt {
    Unsafe { metaclass: bool },
    Unproven,
    Unknown,
    UnknownRead,
    Getattr,
    Object,
}

// Why a call is not proven harmless: the change that makes it unsafe, or the global a call that is only unproven fills
// once.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CallCause {
    Unsafe(Cause<String>),
    Caches(String),
}

impl CallCause {
    fn of(verdict: &Verdict) -> Option<Self> {
        match verdict {
            Verdict::Unsafe(cause) => Some(Self::Unsafe(cause.owned())),
            Verdict::Caches(name) => Some(Self::Caches(name.to_string())),
            Verdict::Harmless | Verdict::Unproven | Verdict::Unknown => None,
        }
    }

    // The calls of one line that differ only in their cause keep the lowest of this precedence, which is the cause the
    // line shows: a process call, a method call on a shared object, a change to one, a filled cache, an import, an
    // initializer, a shared argument, a rebinding.
    fn precedence(&self) -> u8 {
        match self {
            Self::Unsafe(Cause::ProcessCall(_)) => 0,
            Self::Unsafe(Cause::Changes { call: true, .. }) => 1,
            Self::Unsafe(Cause::Changes { call: false, .. }) => 2,
            Self::Caches(_) => 3,
            Self::Unsafe(Cause::LoadEffect { .. }) => 4,
            Self::Unsafe(Cause::Initializer) => 5,
            Self::Unsafe(Cause::SharedArgument { .. }) => 6,
            Self::Unsafe(Cause::Rebinds(_)) => 7,
        }
    }

    // Between causes of equal precedence, the names they hold decide: what changes first, then what changes it. Each
    // compares as if a byte between `_` and `a` ended it, which puts the names that extend it by a `.`, a `_`, a `[` or
    // a capital before it, as the reports have always ordered them.
    fn names(&self) -> impl Iterator<Item = u8> + '_ {
        let (first, second) = match self {
            Self::Unsafe(Cause::ProcessCall(name)) => (*name, None),
            Self::Unsafe(Cause::Changes { subject: name, .. } | Cause::Rebinds(name)) | Self::Caches(name) => {
                (&**name, None)
            }
            Self::Unsafe(Cause::LoadEffect { module, changes }) => (&**module, changes.as_deref()),
            Self::Unsafe(Cause::SharedArgument { function, subject }) => (&**subject, Some(&**function)),
            Self::Unsafe(Cause::Initializer) => ("", None),
        };
        iter::once(first).chain(second).flat_map(|name| name.bytes().chain(iter::once(b'`')))
    }
}

impl CacheKey for CallCause {
    fn cache_key(&self, state: &mut CacheKeyHasher) {
        self.hash(state);
    }
}

impl Ord for CallCause {
    fn cmp(&self, other: &Self) -> Ordering {
        self.precedence().cmp(&other.precedence()).then(self.names().cmp(other.names()))
    }
}

impl PartialOrd for CallCause {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// A call unsafe through the loads of modules the bodies it runs import: what it comes to through each import, by the
// module and how sure, and when every one of those modules has loaded before, which makes each import a no-op, what
// it runs besides: nothing when that is harmless.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Imported {
    through: Vec<ThroughImport>,
    otherwise: Option<UncertainCall>,
}

// What a call comes to through one import, with the rank of its verdict, which tells how sure it is.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ThroughImport {
    module: FileId,
    rank: u8,
    call: UncertainCall,
}

impl Imported {
    // What the call comes to while the modules `loaded` tells have loaded before: the surest import left, the first of
    // equals, else what it runs besides.
    pub(super) fn resolve(&self, loaded: impl Fn(FileId) -> bool) -> Option<&UncertainCall> {
        let left = self.through.iter().filter(|through| !loaded(through.module));
        left.rev().max_by_key(|through| through.rank).map(|through| &through.call).or(self.otherwise.as_ref())
    }

    pub(super) fn modules(&self) -> impl Iterator<Item = FileId> + '_ {
        self.through.iter().map(|through| through.module)
    }

    // The imports whose modules `loaded` does not tell have loaded before.
    pub(super) fn left(&self, loaded: impl Fn(FileId) -> bool) -> Self {
        let through = self.through.iter().filter(|through| !loaded(through.module)).cloned().collect();
        Self { through, otherwise: self.otherwise.clone() }
    }
}

// What the module's load-time statements run in other modules of the run; nothing for a module outside the run.
pub(super) fn uncertain_calls(summaries: &Summaries, module: FileId) -> Vec<(UncertainCall, Option<Imported>)> {
    let Some(facts) = summaries.module_facts(module) else {
        return Vec::new();
    };
    let calls = facts.load_effects.calls.iter().zip(summaries.targets(module));
    let mut found: Vec<(UncertainCall, Option<Imported>)> =
        calls.flat_map(|(call, target)| statement_calls(summaries, module, call, target)).collect();
    found.sort();
    found.dedup();
    found
}

fn statement_calls(
    summaries: &Summaries,
    module: FileId,
    call: &LoadCall,
    target: &Target<FileId>,
) -> Vec<(UncertainCall, Option<Imported>)> {
    let family = family(&call.reach);
    // Reading a name a module does not bind runs the module's `__getattr__`.
    let getattr = matches!((&call.reach, target), (Reach::Member { .. }, Target::Run(_, path)) if path.is_empty());
    let uncertain = |callee: String, read: bool, verdict: Verdict, seen: Seen, metaclass: bool| UncertainCall {
        line: call.line,
        family,
        callee,
        read,
        doubt: doubt(&verdict, seen, metaclass),
        cause: CallCause::of(&verdict),
    };
    let Reached { runs, unknown } = summaries.reached(module, call, target, OwnCode::Followed);
    let runs = runs.into_iter().filter_map(|run| {
        let reach = if run.through_own.is_some() { &Reach::Call } else { &call.reach };
        // Subclassing a base runs its `__init_subclass__`, a function, and the metaclass it brings, a class.
        let metaclass = match &call.reach {
            Reach::Metaclass => true,
            Reach::Base => run.through_own.is_none() && summaries.is_class(run.node),
            _ => false,
        };
        let changes = || summaries.load_changes(module, call, target, &run);
        // Building an instance reaches its class, so a statement that reaches an initializer itself names it, as
        // `C.__init__(shared)`, on an object it did not build; through the module's own functions it may be the
        // `super().__init__()` of a class the statement builds.
        let verdict = if run.through_own.is_none() && summaries.initializes(run.node) {
            Verdict::Unsafe(Cause::Initializer)
        } else {
            summaries.verdict(run.node, reach).join(changes())
        };
        let seen = if !run.read {
            Seen::Code
        } else if getattr && run.through_own.is_none() {
            Seen::Getattr
        } else {
            Seen::Read
        };
        let found = |verdict: Verdict| {
            (verdict != Verdict::Harmless)
                .then(|| uncertain(summaries.dotted(run.node), run.read, verdict, seen, metaclass))
        };
        let imports = matches!(verdict, Verdict::Unsafe(Cause::LoadEffect { .. }));
        let call = found(verdict)?;
        if !imports {
            return Some((call, None));
        }
        let besides = summaries.verdict_unloaded(run.node, reach).join(changes());
        let through = summaries.imports(run.node, reach).into_iter().map(|(module, load)| {
            let verdict = load.join(besides.clone());
            let rank = verdict.rank();
            let call = uncertain(summaries.dotted(run.node), run.read, verdict, seen, metaclass);
            ThroughImport { module, rank, call }
        });
        Some((call, Some(Imported { through: through.collect(), otherwise: found(besides) })))
    });
    let unknown = unknown.into_iter().map(|found| {
        let verdict = found.verdict();
        (uncertain(found.callee, found.seen == Seen::Read, verdict, found.seen, false), None)
    });
    runs.chain(unknown).collect()
}

fn family(reach: &Reach) -> LazyFamily {
    match reach {
        Reach::Call | Reach::Passed | Reach::Unproven { called: true, .. } => LazyFamily::Call,
        Reach::Decorator { .. } => LazyFamily::Decorator,
        Reach::Base | Reach::Metaclass => LazyFamily::SubclassHook,
        Reach::Member { .. } | Reach::Protocol(_) | Reach::Unproven { called: false, .. } => LazyFamily::Method,
    }
}

// A change found outweighs how the walk reached it; below that, an unknown object, a module `__getattr__` and an
// unknown member read stand apart from code simplint cannot read. Only what is not harmless gets here, so what is
// neither unsafe nor unknown is unproven.
fn doubt(verdict: &Verdict, seen: Seen, metaclass: bool) -> Doubt {
    match (verdict, seen) {
        (Verdict::Unsafe(_), _) => Doubt::Unsafe { metaclass },
        (_, Seen::Object) => Doubt::Object,
        (_, Seen::Getattr) => Doubt::Getattr,
        (Verdict::Unknown, Seen::Read) => Doubt::UnknownRead,
        (Verdict::Unknown, _) => Doubt::Unknown,
        _ => Doubt::Unproven,
    }
}

#[cfg(test)]
mod tests {
    use super::{CallCause, Cause};

    fn sorted(mut causes: Vec<CallCause>) -> Vec<CallCause> {
        causes.sort();
        causes
    }

    #[test]
    fn causes_sort_by_their_precedence_first() {
        let name = || "a".to_owned();
        let precedence = vec![
            CallCause::Unsafe(Cause::ProcessCall("z")),
            CallCause::Unsafe(Cause::Changes { subject: "z".to_owned(), call: true }),
            CallCause::Unsafe(Cause::Changes { subject: name(), call: false }),
            CallCause::Caches("z".to_owned()),
            CallCause::Unsafe(Cause::LoadEffect { module: name(), changes: None }),
            CallCause::Unsafe(Cause::Initializer),
            CallCause::Unsafe(Cause::SharedArgument { function: name(), subject: name() }),
            CallCause::Unsafe(Cause::Rebinds(name())),
        ];
        assert_eq!(sorted(precedence.iter().rev().cloned().collect()), precedence);
    }

    #[test]
    fn causes_of_equal_precedence_sort_by_names_ending_above_an_underscore() {
        let shared = |subject: &str, function: &str| {
            CallCause::Unsafe(Cause::SharedArgument { function: function.to_owned(), subject: subject.to_owned() })
        };
        let imports = |changes: Option<&str>| {
            CallCause::Unsafe(Cause::LoadEffect { module: "m".to_owned(), changes: changes.map(str::to_owned) })
        };
        let order = vec![
            shared("a.b", "f"),
            shared("a_b", "f"),
            shared("a", "g.h"),
            shared("a", "g"),
            shared("ab", "f"),
            shared("b", "f"),
        ];
        assert_eq!(sorted(order.iter().rev().cloned().collect()), order);
        let order = vec![imports(None), imports(Some("x.y")), imports(Some("x"))];
        assert_eq!(sorted(order.iter().rev().cloned().collect()), order);
    }
}
