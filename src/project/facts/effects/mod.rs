// The load-effect facts of a file as the cache and the index keep them, and the module summaries beside the load-time
// walk: what it dispatches on, its containers and its stub's names.
mod at_load;
mod tables;
mod whole_file;

use std::collections::BTreeMap;

use ruff_macros::CacheKey;
use ruff_python_ast::{self as ast, Expr, Stmt};
use ruff_text_size::Ranged;

pub(in crate::project) use self::tables::process_call;
use self::tables::{ASSERTION_ERROR, PROHIBITED_CALLS, SHARED_RANDOM, runs_code};
pub(crate) use self::tables::{CHROOTS, CODE_RUNNERS, FINALIZER, IMPORT_HOOK, SYS_MODULES};
pub(super) use self::whole_file::WholeFile;
use super::bodies::{self, Arguments};
use super::declared_names;
use super::protocols::Protocol;
use crate::lazy_kinds::LazyDetector;
use crate::syntax::{Lines, holds_literals, imported_module, module_statements, target_names};

// What a module changes while it loads; the rule words it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, CacheKey, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Change {
    // A store or delete at an attribute or item of an imported name, as a dotted path with `[...]` for each item.
    Write { place: String, delete: bool },
    // A call that sets attributes on the object it is given, as `functools.total_ordering`, of an imported name.
    Mutate { function: String, place: String },
    // A call of a method that changes a list, dict or set in place, as `append`, on another module's variable that
    // holds one.
    Fill { method: String, place: String },
    SysModules,
    // A `__subclasses__()` call, with the dotted name it is called on.
    WalkSubclasses { receiver: Option<String> },
    Call { function: String },
    // A class that subclasses `base`, whose `__subclasses__()` the module `caller` calls.
    Registers { base: String, caller: String },
    // An instance of the module's own class that defines `__del__`, by the class's dotted name.
    Finalizer { class: String },
    // A companion stub declares public names, none of which the module binds.
    StubOnlyNames,
    // A `raise` no enclosing `try` catches, with the class it names when the walk can tell; `bare` for a re-raise.
    Raises { exception: Option<String>, bare: bool },
    // An `assert` whose test may fail, which no enclosing `try` catches.
    Asserts,
}

impl Change {
    const LOGGER: &str = "logging.Logger.";

    // What found the change, finer than its variant where the callable a call runs or the place a write changes
    // decides it.
    pub fn detector(&self) -> LazyDetector {
        match self {
            Self::Write { place, .. } if place == IMPORT_HOOK => LazyDetector::BuiltinsImportOverride,
            Self::Write { place, .. } if place.starts_with(Self::LOGGER) => LazyDetector::LoggerChange,
            Self::Call { function } if function.starts_with(Self::LOGGER) => LazyDetector::LoggerChange,
            Self::Call { function } if PROHIBITED_CALLS.contains(&function.as_str()) => LazyDetector::ProhibitedCall,
            Self::Call { function } if runs_code(function) => LazyDetector::ExecCall,
            Self::Call { function } if CHROOTS.contains(&function.as_str()) => LazyDetector::ChrootCall,
            Self::Call { function } if SHARED_RANDOM.binary_search(&function.as_str()).is_ok() => {
                LazyDetector::SharedRandom
            }
            Self::Finalizer { .. } => LazyDetector::CustomFinalizer,
            Self::Write { .. } | Self::Fill { .. } => LazyDetector::ImportedModuleAssignment,
            Self::Mutate { .. } => LazyDetector::ImportedVarArgument,
            Self::SysModules => LazyDetector::SysModulesAccess,
            Self::WalkSubclasses { .. } => LazyDetector::SubclassesAccess,
            Self::Registers { .. } => LazyDetector::SubclassRegistration,
            Self::Call { .. } => LazyDetector::ProcessCall,
            Self::StubOnlyNames => LazyDetector::NamesOnlyInStub,
            Self::Raises { .. } => LazyDetector::UnhandledException,
            Self::Asserts => LazyDetector::Assertion,
        }
    }

    // The exception the change raises out of the load, with whether it re-raises one, for a raise or an `assert`.
    fn raised(&self) -> Option<(Option<&str>, bool)> {
        match self {
            Self::Raises { exception, bare } => Some((exception.as_deref(), *bare)),
            Self::Asserts => Some((Some(ASSERTION_ERROR), false)),
            _ => None,
        }
    }

    // What a subject glob of the settings matches, for a detector whose reports name one. A write stops before its
    // first item, whose `[` a glob would read as a class.
    pub fn subject(&self) -> Option<&str> {
        let subject = match self {
            Self::Write { place, .. } | Self::Fill { place, .. } => place.split('[').next(),
            Self::Mutate { place, .. } => Some(place.as_str()),
            Self::WalkSubclasses { receiver } => receiver.as_deref(),
            Self::Registers { base, .. } => Some(base.as_str()),
            Self::Finalizer { class } => Some(class.as_str()),
            Self::Call { function } => Some(function.as_str()),
            Self::Raises { exception, .. } => exception.as_deref(),
            Self::SysModules | Self::StubOnlyNames | Self::Asserts => None,
        };
        subject.filter(|_| self.detector().has_subject())
    }

    // The shared object the change changes, when it changes one rather than running something.
    pub fn changed(&self) -> Option<&str> {
        match self {
            Self::Write { place, .. } | Self::Fill { place, .. } => place.split('[').next(),
            Self::Mutate { place, .. } => Some(place),
            Self::SysModules => Some(SYS_MODULES),
            Self::Registers { base, .. } => Some(base),
            Self::WalkSubclasses { .. }
            | Self::Call { .. }
            | Self::Finalizer { .. }
            | Self::StubOnlyNames
            | Self::Raises { .. }
            | Self::Asserts => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, CacheKey, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Effect {
    pub(crate) line: u32,
    pub(crate) change: Change,
    pub(crate) through: Option<ThroughCall>,
}

// The load-time call of the module's own function or method whose body makes a change, by the dotted path the call runs
// in the module and the call's line.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, CacheKey, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct ThroughCall {
    pub(crate) function: String,
    pub(crate) line: u32,
}

// How a statement that runs while the module loads reaches code a name of another module holds.
#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Reach {
    Call,
    // An argument of a callable that calls what it is given, as `key=` or `map`'s function, which runs when a function
    // or a callable instance and is data when a variable.
    Passed,
    // `called` for `@name(...)`, whose result decorates, rather than `@name`.
    Decorator { called: bool },
    // A class statement names the class as a base, whose `__init_subclass__` and metaclass run.
    Base,
    Metaclass,
    // A method call or attribute read on a module-level name bound to an instance of the class.
    Member { attribute: String, called: bool },
    // A statement whose form calls a dunder method on an instance of the class, as `with` does `__enter__`.
    Protocol(Protocol),
    // A call, or a method call, read or form, on a value the walk cannot resolve, by the expression's text: an element
    // of the named container, what the named callable returned, or, named by the module itself, anything else.
    Unproven { text: String, called: bool },
}

#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct LoadCall {
    pub(in crate::project) line: u32,
    pub(in crate::project) reach: Reach,
    // The dotted name as the module's imports spell it in full.
    pub(in crate::project) name: String,
    // A name that may hold an instance, which runs its class's methods only if it does, rather than a class whose
    // instance the statement holds.
    pub(in crate::project) held: bool,
    // What a call passes, which a function's forms on its parameters run on; none for any other reach.
    pub(in crate::project) arguments: Option<Arguments>,
}

#[derive(Clone, Default, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct LoadEffects {
    pub(in crate::project) module: String,
    pub(in crate::project) effects: Vec<Effect>,
    // Kept only when a rule that follows them runs.
    pub(in crate::project) calls: Vec<LoadCall>,
    pub(in crate::project) classes: Vec<(String, u32)>,
    // The classes whose `__subclasses__()` the file calls anywhere, as module and class name.
    pub(in crate::project) walked: Vec<(String, String)>,
    pub(in crate::project) imports: Vec<String>,
    // The modules the load imports eagerly, each a candidate a `from` import may name, which load along with it.
    pub(in crate::project) eager: Vec<String>,
    // The modules each eager import directly in the module's body loads, with its offset, up to the first statement
    // that can stop the load; one inside a block or after such a statement may not run before a later lazy import.
    pub(in crate::project) settled: Vec<(String, u32)>,
    // The modules a module-level import names, kept only when the file has a `lazy` import or `__lazy_modules__`, or
    // when it asks.
    pub(in crate::project) deferrable: Vec<String>,
    // Whether a rule of the run asks what the file's imports would defer, which only then the index works out.
    pub(in crate::project) asks: bool,
    // The offset of the module-level import whose deferral of each module counts, sorted by module: its first lazy
    // import, else the first import naming it, else one of a module in its package.
    pub(in crate::project) imported_at: Vec<(String, u32)>,
    // The names the module's own statements bind; a star import may supply others.
    pub(in crate::project) bound: Vec<String>,
    // The public names a stub declares, with the line of the first.
    pub(in crate::project) stub: Option<(Vec<String>, u32)>,
    pub(in crate::project) lazy_names: Vec<LazyName>,
    // The dotted names the load reads from modules it imports, as the modules' imports spell them in full: each name an
    // eager from-import takes and each attribute read through an imported name, which loads what another module binds
    // the name lazily from.
    pub(in crate::project) reads: Vec<String>,
    // The modules the load's reads of names its own lazy imports bind load, as `heavy.x` after `lazy import heavy`,
    // which leaves that import eager in effect.
    pub(in crate::project) reified: Vec<String>,
    // Of those, the modules a lazy import defers no further than an eager one would, since the first step to run code
    // after it comes after a read of its names.
    pub(in crate::project) prompt: Vec<String>,
    // Of those, the modules read after a statement that binds a name, which a module whose load imports this one back
    // would see bound, where an eager import would not: prompt only when no such load does.
    pub(in crate::project) prompt_past_bindings: Vec<String>,
    // The module-level variables every assignment of which gives a list, dict or set display or comprehension, sorted,
    // each with whether every one gives a display of literals only.
    pub(in crate::project) containers: Vec<(String, bool)>,
    // The module-level functions a decorator wraps and the classes whose body defines no `register`, sorted: their
    // `register`, as a `functools.singledispatch` function's or an `abc.ABC`'s, comes from outside the run.
    pub(in crate::project) dispatching: Vec<String>,
}

// A name a module-level lazy import binds. Reading it from the module, as `from module import name` does, loads
// `module.member`'s source then, or `module`'s for a `lazy import`, whose `member` is empty.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(in crate::project) struct LazyName {
    pub(in crate::project) name: String,
    pub(in crate::project) module: String,
    pub(in crate::project) member: String,
}

fn dispatching(body: &[Stmt]) -> Vec<String> {
    let mut found: Vec<String> = module_statements(body)
        .filter_map(|stmt| match stmt {
            Stmt::FunctionDef(function) if !function.decorator_list.is_empty() => Some(function.name.to_string()),
            Stmt::ClassDef(class) if !class.body.iter().any(|stmt| bodies::binds_name(stmt, "register")) => {
                Some(class.name.to_string())
            }
            _ => None,
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

fn containers(body: &[Stmt]) -> Vec<(String, bool)> {
    let mut held: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    for stmt in module_statements(body) {
        let (targets, value) = match stmt {
            Stmt::Assign(ast::StmtAssign { targets, value, .. }) => (&targets[..], value.as_ref()),
            Stmt::AnnAssign(ast::StmtAnnAssign { target, value: Some(value), .. }) => {
                (std::slice::from_ref(target.as_ref()), value.as_ref())
            }
            _ => continue,
        };
        let display = bodies::is_container_display(value);
        let literals = holds_literals(value);
        for name in targets.iter().flat_map(target_names) {
            let (all_displays, all_literals) = held.entry(name).or_insert((true, true));
            *all_displays &= display;
            *all_literals &= literals;
        }
    }
    held.into_iter()
        .filter(|(_, (display, _))| *display)
        .map(|(name, (_, literals))| (name.to_owned(), literals))
        .collect()
}

fn stub_names(body: &[Stmt], source: &str) -> Option<(Vec<String>, u32)> {
    let mut first = None;
    let mut names = Vec::new();
    for stmt in module_statements(body) {
        let public: Vec<String> = declared_names(stmt).into_iter().filter(|name| !name.starts_with('_')).collect();
        if !public.is_empty() {
            first.get_or_insert(stmt.start());
            names.extend(public);
        }
    }
    first.map(|start| (names, Lines::new(source).at(start)))
}

// The source of a `from` import with each of its names, any of which may be a submodule.
fn from_modules(module_path: Option<&[String]>, import: &ast::StmtImportFrom) -> Vec<String> {
    imported_module(module_path, import)
        .map(|module| {
            let submodules = import
                .names
                .iter()
                .filter(|alias| alias.name.as_str() != "*")
                .map(|alias| format!("{module}.{}", alias.name));
            submodules.chain([module.clone()]).collect()
        })
        .unwrap_or_default()
}

// `sys.modules[__name__]` and `sys.modules[module.__name__]` are the module's own entry, which replacing itself
// changes.
pub(crate) fn is_own_entry(slice: &Expr) -> bool {
    match slice {
        Expr::Name(name) => name.id.as_str() == "__name__",
        Expr::Attribute(ast::ExprAttribute { value, attr, .. }) => attr.as_str() == "__name__" && value.is_name_expr(),
        _ => false,
    }
}
