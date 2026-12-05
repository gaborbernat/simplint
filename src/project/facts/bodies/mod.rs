mod collector;
mod globals;
mod returns;
mod scope;
mod syntactic;
mod walk;

use std::path::Path;

use ruff_python_ast::{self as ast, Expr, Stmt};
use ruff_python_parser::parse_module;
use rustc_hash::FxHashMap;

use self::collector::collected;
pub(in crate::project) use self::globals::MODULE_ATTRIBUTES;
pub(super) use self::globals::{MADE_TYPES, getattr_makes};
pub(super) use self::syntactic::{binds_name, holds_builtin_values, is_container_display};
pub(super) use self::walk::{ATTRIBUTE_SETTERS, Catching, Handlers};
use super::Parts;
use super::protocols::Protocol;
use crate::project::is_stub;

// What calling each function or constructing each class of a file runs, as far as the file shows: the hazards its own
// body has, and the calls whose harmlessness decides its own.
#[derive(Clone, Default, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Bodies {
    // Each name a body calls, once per file, so the index resolves it once.
    pub(in crate::project) callees: Vec<Callee>,
    pub(in crate::project) entries: Vec<Body>,
    // The module-level names that hold no definition of the file but tell what they hold, by name.
    pub(in crate::project) bound: Vec<(String, Binding)>,
    // The module-level variables every binding gives a literal or a display of a builtin type, sorted.
    pub(in crate::project) literals: Vec<String>,
    // The literals that hold only builtin values, all the way down, so what one gives runs no code of the run, sorted.
    pub(in crate::project) pure: Vec<String>,
    // The module-level variables the module sets an attribute of to anything but a literal, which reading then gives,
    // sorted.
    pub(in crate::project) attributed: Vec<String>,
    // Every attribute a class body binds, as `Class.name`, so a lookup through the bases stops at the nearest, sorted.
    pub(in crate::project) class_bound: Vec<String>,
    // What `full` reads beside the source: the names the module's imports bind, and its module path.
    aliases: Vec<(String, String)>,
    module_path: Option<Vec<String>>,
}

#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Binding {
    // An imported name, by its dotted origin.
    Imported(String),
    // A variable bound once, to what calling the callee of this index returned.
    Made(u32),
    // A variable bound once to `functools.partial` of the callee of this index, which calling the variable calls.
    Partial(u32),
    // A variable bound once to the dotted name of the callee of this index, which the variable holds.
    Alias(u32),
}

// What a definition's calls return, as far as its `return` statements tell.
#[derive(Clone, Copy, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Returns {
    // A plain function whose every `return` gives a builtin value, a container of them, or what a harmless callable
    // outside the run builds from literals, so a form on its result runs no code of the run.
    Builtin,
    // A generator function, whose result runs the function's body each time it is iterated.
    Generator,
    // A function whose every `return` gives one of its closures: a plain function, which only a call runs.
    Closures,
    // A function whose every `return` builds an instance of an imported class from builtin values, so a form on its
    // result runs only that class's code, outside the run when the class is.
    Instances,
    // A function whose every `return` gives back its first parameter, as a decorator that registers what it decorates:
    // the decorated name holds the definition itself.
    Argument,
    Unknown,
}

#[derive(Clone, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Body {
    // The definition's dotted path in its module: `function`, `Class` for its constructor, or `Class.method`.
    pub(in crate::project) path: String,
    // Each distinct hazard in source order, up to the first that changes state whatever the call passes, after which
    // the walk stops.
    pub(in crate::project) hazards: Vec<Hazard>,
    pub(in crate::project) callees: Vec<u32>,
    // The modules the body imports, which load the first time it runs; a name of one may be a submodule.
    pub(in crate::project) imports: Vec<u32>,
    // Attributes read and statement forms on an object the body names: a property or a dunder method may run.
    pub(in crate::project) uses: Vec<Use>,
    // The functions and classes of the module or others the body names as an argument, which the callee may call.
    pub(in crate::project) passed: Vec<u32>,
    pub(in crate::project) strict: Vec<Strict>,
    pub(in crate::project) calls: Vec<Call>,
    // The metaclass a class names, whose `__call__` runs when the class is called.
    pub(in crate::project) metaclass: Option<u32>,
    // A class's attributes its body binds to a call, which reading one runs when the call made a descriptor.
    pub(in crate::project) attributes: Vec<Attribute>,
    pub(in crate::project) property: bool,
    // An initializer that sets attributes on its receiver: harmless on the instance a call of the class builds, a
    // mutation when a statement calls it on an object it names, as `C.__init__(shared)`.
    pub(in crate::project) initializes: bool,
    // The decorator form in which the body's only hazard is setting attributes on the object it decorates and returns,
    // which the decorated statement has just made.
    pub(in crate::project) applied: Option<Applied>,
    pub(in crate::project) returns: Returns,
    // The paths of the functions the body defines only to return them, as a decorator's wrapper, each a body of its own
    // after this one: defining one runs nothing, and calling what the body returned runs it.
    pub(in crate::project) closures: Vec<String>,
    // The callee whose call every `return` gives and nothing else in the body makes, as a decorator's `return
    // _decorate(function)`: what that call returns, the body returns rather than calls.
    pub(in crate::project) forwards: Option<u32>,
    // The callees whose call only decorates a closure the body returns, as `@factory(name)`: the closure the call
    // returns runs on the definition, and what that gives the body returns rather than calls.
    pub(in crate::project) decorates: Vec<u32>,
    // The callees a class names as its decorators, which ran on the class when its statement did: calling the class
    // runs one only through what it put in the class's place.
    pub(in crate::project) decorators: Vec<u32>,
    // A function's body as first collected holds only its path and whether it is a property, since walking every
    // function of the run costs more than the rest of the facts; `Bodies::full` walks it once a lazy import reaches it.
    pub(in crate::project) outline: bool,
    // The module variables the body reads whose value the module's own bindings tell, as a literal or what a library
    // call made: the verdict holds only while no other module sets them.
    pub(in crate::project) trusted: Vec<String>,
    // The name a variant of a module `__getattr__` is asked for, which imports the module its table gives that name
    // beside what the hook runs for any; the first body of the path imports none of them, and runs every variant.
    pub(in crate::project) key: Option<String>,
}

// A class attribute bound to `callee(getter, setter, ...)`, as `x = Descriptor()` or `x = property(get_x, set_x)`.
#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Attribute {
    pub(in crate::project) name: String,
    pub(in crate::project) callee: u32,
    pub(in crate::project) getter: Option<u32>,
    pub(in crate::project) setter: Option<u32>,
}

// An object a body uses, by the callee that names it: a call of a class, whose instance it is, or with `held` a name
// that may hold an instance.
#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Use {
    pub(in crate::project) callee: u32,
    pub(in crate::project) held: bool,
    pub(in crate::project) form: Form,
}

// A parameter a form of the body runs on, which is harmless only when the call passes a value of a builtin type: by its
// position after the receiver, unless keyword-only, and its name. An argument left out takes the default, which counts
// only when it is a literal, or makes the call raise. One `annotated` with an immutable builtin type holds such a value
// by the function's contract wherever the caller passes nothing the analysis can tell, as a callback or a dunder method
// gets; an argument the caller does pass must still be one. One only `described` has nothing run on it but reads of
// the metadata every function and class carries, as `func.__name__`, which a decorator may run on what it decorates.
#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Strict {
    pub(in crate::project) position: Option<u16>,
    pub(in crate::project) name: String,
    pub(in crate::project) omissible: bool,
    pub(in crate::project) annotated: bool,
    pub(in crate::project) described: bool,
}

// What an argument holds: a value of a builtin type, a parameter of the calling body, a function or class the calling
// body defines, which no other object holds yet, a name of the calling module or another, which holds a builtin value
// when it is a literal of the run, the dict of the loading module's own names, as `globals()` gives at load, or
// anything else.
#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Shape {
    Builtin,
    Parameter(Strict),
    Fresh,
    Named(Callee),
    Namespace,
    Other,
}

// A call's arguments, up to a `*` or `**` one, after which any parameter may take anything.
#[derive(Clone, PartialEq, Eq, Debug, Default, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Arguments {
    pub(in crate::project) positional: Vec<Shape>,
    pub(in crate::project) keywords: Vec<(String, Shape)>,
    pub(in crate::project) spread: bool,
}

// What a variable an argument names holds, as far as the run can tell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::project) enum Holds {
    Builtin,
    // A value a module of the run binds, which a parameter's annotation binds the project to.
    Project,
    // A value of a module the run cannot read, which no annotation of the project vouches for.
    Outside,
}

impl Arguments {
    pub(in crate::project::facts) fn of(arguments: &ast::Arguments, shape: impl Fn(&Expr) -> Shape) -> Self {
        let positional = arguments.args.iter().take_while(|argument| !argument.is_starred_expr());
        let keywords = arguments.keywords.iter().map_while(|keyword| Some((keyword.arg.as_ref()?, &keyword.value)));
        Self {
            positional: positional.map(&shape).collect(),
            keywords: keywords.map(|(name, value)| (name.to_string(), shape(value))).collect(),
            spread: arguments.args.iter().any(Expr::is_starred_expr)
                || arguments.keywords.iter().any(|keyword| keyword.arg.is_none()),
        }
    }

    // The calling body's parameters the call passes to a strict parameter, or `None` when an argument may hold a value
    // a form runs project code on; `holds` tells what a named variable holds. An annotated parameter takes any value of
    // the project, which its annotation binds, but not one from beyond it.
    pub(in crate::project) fn fit(&self, strict: &[Strict], holds: impl Fn(&Callee) -> Holds) -> Option<Vec<Strict>> {
        let mut passed = Vec::new();
        for parameter in strict {
            let by_position = parameter.position.and_then(|position| self.positional.get(usize::from(position)));
            let by_name = || self.keywords.iter().find(|(name, _)| *name == parameter.name).map(|(_, shape)| shape);
            match by_position.or_else(by_name) {
                Some(Shape::Parameter(caller)) => {
                    passed.push(Strict {
                        annotated: caller.annotated || parameter.annotated,
                        described: parameter.described,
                        ..caller.clone()
                    });
                }
                Some(Shape::Named(name)) => match holds(name) {
                    Holds::Builtin => {}
                    Holds::Project if parameter.annotated => {}
                    Holds::Project | Holds::Outside => return None,
                },
                Some(Shape::Fresh | Shape::Other) if parameter.annotated => {}
                Some(Shape::Fresh | Shape::Other) => return None,
                None if self.spread || !parameter.omissible => return None,
                Some(Shape::Builtin | Shape::Namespace) | None => {}
            }
        }
        Some(passed)
    }
}

// A call of a callee the body names, with its arguments and the callees of those that name a function or an object
// beyond the body, which a callee that calls what it is given runs.
#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Call {
    pub(in crate::project) callee: u32,
    pub(in crate::project) arguments: Arguments,
    pub(in crate::project) references: Vec<u32>,
}

#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Form {
    // Reading the attribute, or with `None` one whose name the body computes, as `getattr(module, name)` reads.
    Read(Option<String>),
    Protocol(Protocol),
    // Setting the attribute, through the class's `__setattr__` unless `object.__setattr__` sets it.
    Store { attribute: String, hooked: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Applied {
    // `@function`: the function takes the decorated object.
    Plain,
    // `@function(...)`: the function returns a function of its own body that takes the decorated object.
    Factory,
}

#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Hazard {
    // A store, delete or method call, `call`, on an object the body did not create: a parameter, a module variable, an
    // object another call returned.
    Mutates { mutated: Mutated, call: bool },
    // A store to the name a `global` declaration, `global`, or a `nonlocal` one names.
    WritesOuterName { name: String, global: bool },
    // A store to a `global` name under a test that the name is still empty, as `if CACHE is None:`, which fills a cache
    // once whichever call comes first.
    CachesGlobal(String),
    // A `raise` or `assert` no enclosing handler of the body catches.
    Raises,
    // A call of something the file cannot name, as a parameter or what another call returns, or a `with` statement
    // over a context manager it did not build from a named class.
    CallsUnknown,
}

// What a change in a body is made to, by the name its target starts from: the object a decorator was handed, with
// the parameter that holds it when it is the body's own, which a call that passes it hands on to its caller, the
// method's receiver, a class for a classmethod's, a parameter of the function itself, a variable of the body's own
// module, by its name, or a name it imports, in full, or anything else, as what a call returned, a local the body did
// not build, a function it defines or a nested function's parameter. A parameter's default that names a module's
// object, as `into=HANDLERS`, is what a call that passes nothing changes.
#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Mutated {
    Decorated(Option<Strict>),
    Receiver { class: bool },
    Parameter { position: Option<u16>, name: String, default: Option<Callee> },
    Global(String),
    Imported(String),
    Other,
}

impl Hazard {
    // A change to state that outlives any call of the body, whatever the call passes it, after which the walk learns
    // nothing that matters.
    fn settled(&self) -> bool {
        matches!(
            self,
            Self::WritesOuterName { .. } | Self::Mutates { mutated: Mutated::Global(_) | Mutated::Imported(_), .. }
        )
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Callee {
    // A definition of the same file, by its dotted path.
    Local(String),
    // A dotted name that starts at an imported name, or a builtin as `builtins.<name>`.
    Imported(String),
    // A method of the class the calling method belongs to: through `self` or `cls`, from that class, and through
    // `super()`, from its bases.
    Member { class: String, name: String, bases_only: bool },
}

impl Bodies {
    // A stub's bodies are not the code that runs, so it gives none, and the names it provides stay unread.
    pub(super) fn collect(
        parts: Parts,
        body: &[Stmt],
        aliases: &FxHashMap<&str, String>,
        module_path: Option<&[String]>,
        path: &Path,
    ) -> Self {
        if !parts.has(Parts::LOAD_CALLS) || is_stub(path) {
            return Self::default();
        }
        Self {
            aliases: aliases.iter().map(|(bound, target)| ((*bound).to_owned(), target.clone())).collect(),
            module_path: module_path.map(<[String]>::to_vec),
            ..collected(body, aliases, module_path, true)
        }
    }

    // The bodies, each in full, from the file's source, in the order of `entries`; none when it no longer parses.
    pub(in crate::project) fn full(&self, source: &str) -> Self {
        let aliases: FxHashMap<&str, String> =
            self.aliases.iter().map(|(bound, target)| (bound.as_str(), target.clone())).collect();
        parse_module(source).ok().map_or_else(Self::default, |parsed| {
            collected(&parsed.syntax().body, &aliases, self.module_path.as_deref(), false)
        })
    }
}
