// The load-time walk: its state, how it resolves what a name holds, the visitor that dispatches each statement and
// expression to the steps its children define, and the `LoadEffects` it assembles.
mod calls;
mod changes;
mod prompt;
mod raising;
mod statements;

use std::collections::BTreeSet;
use std::path::Path;

use ruff_python_ast::name::UnqualifiedName;
use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, ExprContext, ModModule, Stmt};
use ruff_python_parser::Parsed;
use ruff_text_size::{Ranged, TextRange, TextSize};
use rustc_hash::{FxHashMap, FxHashSet};

use self::prompt::loaded_by;
use self::statements::raised;
use super::tables::ASSERTION_ERROR;
use super::{
    Change, Effect, LoadCall, LoadEffects, Reach, ThroughCall, WholeFile, containers, dispatching, is_own_entry,
    stub_names,
};
use crate::project::facts::Parts;
use crate::project::facts::bodies::{self, Catching, Handlers, MADE_TYPES};
use crate::project::facts::defers::listed_modules;
use crate::project::facts::forms::{element_forms, expression_forms, literal_class, statement_forms};
use crate::project::facts::import_module_arguments;
use crate::project::facts::runtime::{Constants, Runs, branches, never_runs};
use crate::project::facts::values::{Lookup, Value, assigned, value};
use crate::project::facts::visitor::qualified;
use crate::project::is_stub;
use crate::syntax::{Lines, absolute_module, module_statements, top_level};

impl LoadEffects {
    // What the file's scan gathered over the whole file, since an import or `__subclasses__()` call inside a function
    // still names a module or class, and a walk over only what runs while the module loads, which follows bindings in
    // order. The scan gathers nothing when the parts ask for no load effects.
    pub(in crate::project::facts) fn collect(
        parts: Parts,
        parsed: &Parsed<ModModule>,
        source: &str,
        path: &Path,
        module_path: Option<&[String]>,
        whole: Option<WholeFile>,
    ) -> Self {
        let Some(mut whole) = whole else {
            return Self::default();
        };
        let asks = whole.asks();
        let (deferrable, imported_at) = whole.deferrable();
        let walked = whole.walked();
        let body = &parsed.syntax().body;
        let module = whole.module;
        let mut loading = AtLoad {
            module_path,
            module: module.clone(),
            source,
            names: Names::default(),
            changes: Vec::new(),
            classes: Vec::new(),
            written: whole.globals.iter().map(|name| (*name).to_owned()).collect(),
            bound: whole.globals.iter().map(|name| (*name).to_owned()).collect(),
            unbound: false,
            in_class: false,
            catching_warnings: false,
            decorator: None,
            handlers: Handlers::default(),
            platform_branches: 0,
            conditional: 0,
            reached: Runs::Always,
            frame: None,
            memo: FxHashMap::default(),
            stack: Vec::new(),
            visits: FxHashMap::default(),
            reads: BTreeSet::new(),
            reified: BTreeSet::new(),
            eager: BTreeSet::new(),
            listed: FxHashSet::default(),
            reaches: parts.has(Parts::LOAD_CALLS).then(|| Reaches {
                module: module.clone(),
                defined: module_statements(body)
                    .filter_map(|stmt| match stmt {
                        Stmt::FunctionDef(ast::StmtFunctionDef { name, .. })
                        | Stmt::ClassDef(ast::StmtClassDef { name, .. }) => Some(name.as_str()),
                        _ => None,
                    })
                    .collect(),
                ..Reaches::default()
            }),
        };
        let (prompt, prompt_past_bindings, settled) = loading.walk_module(body);
        let calls = loading.reaches.map(|reaches| reaches.calls).unwrap_or_default();
        let (effects, calls, classes) = located(loading.changes, calls, loading.classes, source);
        Self {
            effects,
            calls,
            classes,
            walked,
            imports: whole.imports.into_iter().collect(),
            eager: loading.eager.into_iter().collect(),
            settled,
            deferrable,
            asks,
            imported_at,
            bound: loading.bound.into_iter().collect(),
            stub: if is_stub(path) { stub_names(body, source) } else { None },
            module,
            lazy_names: whole.lazy_names.into_iter().collect(),
            reads: loading.reads.into_iter().collect(),
            reified: loading.reified.into_iter().collect(),
            prompt: prompt.into_iter().collect(),
            prompt_past_bindings: prompt_past_bindings.into_iter().collect(),
            containers: containers(body),
            dispatching: dispatching(body),
        }
    }
}

// The changes, calls and classes the walk found, each at the line of `source` its offset falls on, which one pass over
// the sorted offsets counts.
fn located(
    changes: Vec<Found>,
    mut calls: Vec<(TextSize, LoadCall)>,
    classes: Vec<(String, TextSize)>,
    source: &str,
) -> (Vec<Effect>, Vec<LoadCall>, Vec<(String, u32)>) {
    calls.sort_by_key(|(at, _)| *at);
    let mut offsets: Vec<TextSize> = (changes.iter())
        .flat_map(|found| std::iter::once(found.changed.at).chain(found.through.as_ref().map(|call| call.at)))
        .chain(calls.iter().map(|(at, _)| *at))
        .chain(classes.iter().map(|(_, at)| *at))
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    let mut lines = Lines::new(source);
    let line: FxHashMap<TextSize, u32> = offsets.into_iter().map(|at| (at, lines.at(at))).collect();
    let mut effects: Vec<Effect> = changes
        .into_iter()
        .map(|Found { changed: Changed { at, change }, through }| Effect {
            line: line[&at],
            change,
            through: through.map(|OwnCall { function, at }| ThroughCall { function, line: line[&at] }),
        })
        .collect();
    effects.sort();
    // A function the module calls at several places makes the same change each time; its first call tells it.
    effects.dedup_by(|later, first| {
        (later.line, &later.change, later.through.as_ref().map(|through| &through.function))
            == (first.line, &first.change, first.through.as_ref().map(|through| &through.function))
    });
    let calls = calls.into_iter().map(|(at, call)| LoadCall { line: line[&at], ..call }).collect();
    let classes = classes.into_iter().map(|(name, at)| (name, line[&at])).collect();
    (effects, calls, classes)
}

// The statements that run while the module loads: those at module and class level, outside branches that never run on
// a Python with lazy imports.
struct AtLoad<'a> {
    module_path: Option<&'a [String]>,
    module: String,
    source: &'a str,
    // What the module's names hold as the walk passes its statements.
    names: Names<'a>,
    changes: Vec<Found>,
    classes: Vec<(String, TextSize)>,
    // The names a `global` declaration of a function names, which any call may rebind to anything.
    written: FxHashSet<String>,
    bound: BTreeSet<String>,
    unbound: bool,
    in_class: bool,
    // Inside `with warnings.catch_warnings():`, which restores the filters on exit.
    catching_warnings: bool,
    // The decorator the walk follows, whose parameter holds the function the `def` statement has just made.
    decorator: Option<TextSize>,
    handlers: Handlers<String>,
    // How many branches on the platform or the Python version the walk is in, whose `raise` refuses an unsupported one.
    platform_branches: usize,
    // The branch, loop, `match` and `except` bodies the walk is in, which may not run.
    conditional: usize,
    reached: Runs,
    // The function body a load-time call runs, which the walk is in; `None` at module and class level.
    frame: Option<Frame<'a>>,
    // What each function a load-time call runs changes, through the functions it calls in turn, valid while the
    // module's names hold what they held when it was walked.
    memo: FxHashMap<Key<'a>, Vec<Changed>>,
    // The functions a load-time call is running, the innermost last, and those of a cycle not yet finished.
    stack: Vec<Key<'a>>,
    visits: FxHashMap<Key<'a>, Visit<'a>>,
    reads: BTreeSet<String>,
    reified: BTreeSet<String>,
    eager: BTreeSet<String>,
    // The modules `__lazy_modules__` lists, whose imports below the list wait as a `lazy` one does.
    listed: FxHashSet<String>,
    // Kept only when a rule follows the code a load-time statement reaches in other modules.
    reaches: Option<Reaches<'a>>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Changed {
    at: TextSize,
    change: Change,
}

// A change, with the load-time call that ran the function of the module whose body made it.
struct Found {
    changed: Changed,
    through: Option<OwnCall>,
}

// The dotted path in the module a load-time call runs, and the call's offset.
#[derive(Clone)]
struct OwnCall {
    function: String,
    at: TextSize,
}

// What names hold: an imported name's dotted path, a `threading.Thread`, or a function, class or instance of a class of
// the module, whose bodies a load-time call runs.
#[derive(Default)]
struct Names<'a> {
    aliases: FxHashMap<&'a str, String>,
    // Names a plain `import` binds, which hold a module, and the dotted modules it loads under them.
    modules: FxHashSet<&'a str>,
    threads: FxHashSet<&'a str>,
    // Names bound to a new executor, by its class's dotted name.
    executors: FxHashMap<&'a str, &'static str>,
    // Names bound to `logging.getLogger(...)`, a logger every module shares.
    loggers: FxHashSet<&'a str>,
    // Names a lazy import binds, with the modules their first read loads: `lazy from pkg import sub` loads `pkg`, and
    // `pkg.sub` when it is a submodule.
    lazy: FxHashMap<&'a str, Vec<String>>,
    functions: FxHashMap<&'a str, Code<'a>>,
    classes: FxHashMap<&'a str, &'a ast::StmtClassDef>,
    // What every other binding gave its name, as far as the walk resolves it.
    values: FxHashMap<&'a str, Value<Held<'a>>>,
    // Generator expressions bound to a name and not read since, whose code past the first iterable has not run.
    generators: FxHashMap<&'a str, &'a ast::ExprGenerator>,
}

impl Names<'_> {
    // Whether the name held anything.
    fn forget(&mut self, name: &str) -> bool {
        let held = [
            self.aliases.remove(name).is_some(),
            self.modules.remove(name),
            self.threads.remove(name),
            self.executors.remove(name).is_some(),
            self.loggers.remove(name),
            self.lazy.remove(name).is_some(),
            self.functions.remove(name).is_some(),
            self.classes.remove(name).is_some(),
            self.values.remove(name).is_some(),
            self.generators.remove(name).is_some(),
        ];
        held.contains(&true)
    }
}

// What the walk resolves a value to: a dotted name the index follows, or a function or class of the module.
#[derive(Clone, PartialEq, Debug)]
enum Held<'a> {
    Dotted(String),
    Own(&'a str),
}

// A function body a load-time call runs: the names it binds, which hide the module's, and what they hold; the
// parameter that holds the instance a method runs on; and the depth of the outermost running function a call in it
// reached again, below which its result stays incomplete.
struct Frame<'a> {
    bound: FxHashSet<&'a str>,
    // What the call passes, which the body's result, kept for every call, cannot tell apart.
    parameters: FxHashSet<&'a str>,
    names: Names<'a>,
    receiver: Option<(&'a str, BoundMethod<'a>)>,
    // An `__init__`, whose receiver is the instance its class's call has just built.
    building: bool,
    // The parameter of a decorator that holds the function it decorates.
    decorated: Option<&'a str>,
    low: usize,
}

// A method of the module's own class, bound to an instance: the instance's class and the class that defines it.
#[derive(Clone, Copy)]
struct BoundMethod<'a> {
    class: &'a str,
    defining: &'a str,
}

// A function a load-time call runs, with the instance a method runs on.
#[derive(Clone, Copy)]
struct OwnCallee<'a> {
    function: Code<'a>,
    receiver: Option<BoundMethod<'a>>,
}

// What a function a load-time call runs is: a `def` statement, or a lambda, whose body is one expression.
#[derive(Clone, Copy)]
enum Code<'a> {
    Function(&'a ast::StmtFunctionDef),
    Lambda(&'a ast::ExprLambda),
}

impl<'a> Code<'a> {
    fn start(self) -> TextSize {
        match self {
            Self::Function(function) => function.start(),
            Self::Lambda(lambda) => lambda.start(),
        }
    }

    fn parameters(self) -> Option<&'a ast::Parameters> {
        match self {
            Self::Function(function) => Some(&function.parameters),
            Self::Lambda(lambda) => lambda.parameters.as_deref(),
        }
    }
}

// What a followed body changes depends on the instance its method runs on and on whether warnings filters come back.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key<'a> {
    function: TextSize,
    class: Option<&'a str>,
    catching_warnings: bool,
    decorating: bool,
}

#[derive(Clone, Copy)]
enum Visit<'a> {
    // At this depth of the stack.
    Running(usize),
    // Finished inside a cycle through the function this key runs, which holds the whole result.
    InCycleOf(Key<'a>),
}

// An entry of a class's method resolution order: one of the module's classes, or another named by its dotted name.
#[derive(Clone, PartialEq)]
enum Base<'a> {
    Own(&'a str),
    Other(String),
}

#[derive(Default)]
struct Reaches<'a> {
    // The module's own name, which a class statement's base defined in the module starts with.
    module: String,
    // The functions and classes the module defines, whose calls run the module's own code when another module's
    // function imports it.
    defined: FxHashSet<&'a str>,
    // Each with where it starts, its line set once the walk ends.
    calls: Vec<(TextSize, LoadCall)>,
    // Module-level names bound to the result of calling a class, by the class's dotted name.
    instances: FxHashMap<&'a str, String>,
    // The same for the names each enclosing class body binds, the innermost last.
    class_instances: Vec<FxHashMap<&'a str, String>>,
    // Module-level names bound to an imported name or its attribute, as `Name = other.Name`, by its dotted name.
    renamed: FxHashMap<&'a str, String>,
    // Module-level names bound to `functools.partial(function, ...)`, by the dotted name of what calling them calls.
    partials: FxHashMap<&'a str, String>,
    // The call a decorator makes, as `@register(name)`, which counts as the decorator's.
    decorating: Option<TextRange>,
    // The method a call reads, which counts as called rather than read.
    called: Option<TextRange>,
}

impl<'a> AtLoad<'a> {
    // The module `importlib.import_module()` or `__import__()` of a literal name loads, as an import statement of it
    // would.
    fn imported_by(&self, call: &ast::ExprCall) -> Option<String> {
        let (name, package) = match self.called_in_full(&call.func)?.as_str() {
            "importlib.import_module" => self.import_module_arguments(&call.arguments)?,
            "builtins.__import__" => match (&call.arguments.args[..], &call.arguments.keywords[..]) {
                ([name], []) => (name, None),
                _ => return None,
            },
            _ => return None,
        };
        absolute_module(name.as_string_literal_expr()?.value.to_str(), package)
    }

    fn import_module_arguments<'c>(&self, arguments: &'c ast::Arguments) -> Option<(&'c Expr, Option<&'a [String]>)> {
        import_module_arguments(arguments, self.module_path, |name| self.binds(name))
    }

    fn report(&mut self, at: TextSize, change: Change) {
        self.changes.push(Found { changed: Changed { at, change }, through: None });
    }

    // What a name holds where the walk is: one the followed body binds hides the module's.
    fn names(&self, name: &str) -> &Names<'a> {
        match &self.frame {
            Some(frame) if frame.bound.contains(name) => &frame.names,
            _ => &self.names,
        }
    }

    // Where a binding goes: the followed body's names, or the module's, whose change leaves followed bodies stale.
    fn names_mut(&mut self) -> &mut Names<'a> {
        if let Some(frame) = &mut self.frame {
            return &mut frame.names;
        }
        self.memo.clear();
        &mut self.names
    }

    // The dotted name of what calling `expr` runs, a name the module does not bind being a builtin.
    fn called_in_full(&self, expr: &Expr) -> Option<String> {
        if let Expr::Attribute(ast::ExprAttribute { value: object, attr, .. }) = expr {
            if attr == "__class__"
                && let Some(class) = literal_class(object)
            {
                return Some(format!("builtins.{class}"));
            }
            if let Value::Made(Held::Dotted(made), _) = value(object, self)
                && let Some((_, made)) = MADE_TYPES.iter().find(|(callee, _)| *callee == made)
            {
                return Some(format!("{made}.{attr}"));
            }
        }
        self.qualified(expr).or_else(|| {
            let name = UnqualifiedName::from_expr(expr)?;
            (!self.bound.contains(name.segments()[0])).then(|| format!("builtins.{name}"))
        })
    }

    fn qualified(&self, expr: &Expr) -> Option<String> {
        if let Some(name) = self.dynamic(expr, |inner| self.qualified(inner)) {
            return Some(name);
        }
        let name = UnqualifiedName::from_expr(expr)?;
        qualified(name.segments(), &self.names(name.segments()[0]).aliases)
    }

    // What `getattr(object, "name")` or `importlib.import_module("module")` gives, named as the attribute or module it
    // reads, and attributes of it; `resolve` names the object.
    fn dynamic(&self, expr: &Expr, resolve: impl Fn(&Expr) -> Option<String>) -> Option<String> {
        match expr {
            Expr::Attribute(ast::ExprAttribute { value, attr, .. }) if value.is_call_expr() => {
                Some(format!("{}.{attr}", self.dynamic(value, resolve)?))
            }
            Expr::Call(ast::ExprCall { func, arguments, .. }) => {
                match (self.called_in_full(func)?.as_str(), &arguments.args[..], &arguments.keywords[..]) {
                    ("builtins.getattr", [object, Expr::StringLiteral(name)], []) => {
                        Some(format!("{}.{}", resolve(object)?, name.value.to_str()))
                    }
                    ("importlib.import_module", ..) => {
                        let (module, package) = self.import_module_arguments(arguments)?;
                        absolute_module(module.as_string_literal_expr()?.value.to_str(), package)
                    }
                    // Without a `fromlist`, `__import__("package.module")` gives the top package.
                    ("builtins.__import__", [Expr::StringLiteral(module)], []) => {
                        Some(top_level(module.value.to_str()).to_owned())
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn aliased(&self, name: &str) -> Option<&String> {
        self.names(name).aliases.get(name)
    }

    // Whether `__lazy_modules__` makes an import of `module` here wait: only one at module level outside a `try` body.
    fn waits(&self, module: &str) -> bool {
        self.frame.is_none() && !self.in_class && !self.handlers.in_body() && self.listed.contains(module)
    }
}

impl<'a> Lookup<Held<'a>> for AtLoad<'a> {
    // A name the module or the followed body binds holds what its binding gave; another name, or a dotted name, names
    // an imported object, a builtin, or an attribute of what its first name holds.
    fn named(&self, expr: &Expr) -> Option<Value<Held<'a>>> {
        if let Expr::Name(name) = expr {
            let name = name.id.as_str();
            if self.frame.is_none() && self.written.contains(name) {
                return Some(Value::Unknown);
            }
            let names = self.names(name);
            if let Some(held) = names.values.get(name) {
                return Some(held.clone());
            }
            if let Some((own, _)) = names.functions.get_key_value(name) {
                return Some(Value::Named(Held::Own(own)));
            }
            if let Some((own, _)) = names.classes.get_key_value(name) {
                return Some(Value::Named(Held::Own(own)));
            }
        }
        if let Some(name) = self.called_name(expr).or_else(|| self.called_in_full(expr)) {
            return Some(Value::Named(Held::Dotted(name)));
        }
        let Expr::Attribute(ast::ExprAttribute { value: object, attr, .. }) = expr else {
            return None;
        };
        Some(self.member(value(object, self), attr))
    }

    // An attribute of what another module's callable made, or of an element of it, is judged as that callable's.
    fn member(&self, object: Value<Held<'a>>, attr: &str) -> Value<Held<'a>> {
        match object {
            // Without calls to follow, no form runs on what the walk stores.
            Value::Named(Held::Own(own)) | Value::Operated(Held::Own(own)) => {
                self.reaches.as_ref().map_or(Value::Unknown, |reaches| {
                    Value::Named(Held::Dotted(format!("{}.{own}.{attr}", reaches.module)))
                })
            }
            Value::Named(Held::Dotted(name))
            | Value::Operated(Held::Dotted(name))
            | Value::Made(Held::Dotted(name), _)
            | Value::Element(Held::Dotted(name)) => Value::Named(Held::Dotted(format!("{name}.{attr}"))),
            Value::Made(Held::Own(own), _) => {
                let classes = &self.names(own).classes;
                let built = classes.get(own).and_then(|class| bodies::getattr_makes(class, attr)).and_then(|callee| {
                    classes.get_key_value(callee.as_name_expr().expect("the hook builds a named class").id.as_str())
                });
                built.map_or(Value::Unknown, |(built, _)| Value::Made(Held::Own(built), Vec::new()))
            }
            object => object.attribute(),
        }
    }

    fn binds(&self, name: &str) -> bool {
        self.bound.contains(name) || self.frame.as_ref().is_some_and(|frame| frame.bound.contains(name))
    }

    fn called(&self, func: &Expr) -> Option<Held<'a>> {
        if let Some(Value::Named(Held::Own(own))) = func.as_name_expr().and_then(|_| self.named(func)) {
            return Some(Held::Own(own));
        }
        self.called_name(func).or_else(|| self.called_in_full(func)).map(Held::Dotted)
    }
}

impl<'a> Visitor<'a> for AtLoad<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        for (held, protocols) in statement_forms(stmt) {
            self.forms(held, protocols);
        }
        if self.frame.is_none()
            && !self.in_class
            && let Some(listed) = listed_modules(stmt, self.module_path)
        {
            self.listed.extend(listed);
        }
        let branching = usize::from(matches!(stmt, Stmt::If(_) | Stmt::For(_) | Stmt::While(_) | Stmt::Match(_)));
        self.conditional += branching;
        match stmt {
            Stmt::FunctionDef(function) => self.function_statement(function),
            Stmt::ClassDef(class) => self.class_statement(class),
            Stmt::Import(ast::StmtImport { names, is_lazy, .. }) => self.import(names, *is_lazy),
            Stmt::ImportFrom(import) => self.import_from(import),
            Stmt::If(branch) => self.if_statement(branch),
            Stmt::Assign(ast::StmtAssign { targets, value: assigned_value, .. }) => {
                self.assign_statement(targets, assigned_value);
            }
            Stmt::AugAssign(ast::StmtAugAssign { target, op, value: operand, .. }) => {
                self.visit_expr(operand);
                let changed = Value::either([value(target, self).operated(), value(operand, self).operated()]);
                self.write(target, false);
                // `+=` and its kin change a list, dict or set in place before rebinding the name to it.
                if let Expr::Name(_) = target.as_ref()
                    && let Some(place) = self.written(target)
                {
                    self.report(target.start(), Change::Fill { method: op.in_place_dunder().to_owned(), place });
                }
                self.visit_expr(target);
                self.store_bound(target, &changed);
            }
            Stmt::AnnAssign(ast::StmtAnnAssign { target, annotation, value: annotated, .. }) => {
                if let Some(annotated) = annotated {
                    self.visit_expr(annotated);
                    // An annotation of builtin values is trusted, as `version: Final[str] = native_version()`.
                    let stored = match target.as_ref() {
                        Expr::Name(name) if bodies::holds_builtin_values(annotation) => {
                            vec![(name.id.as_str(), Value::Builtin)]
                        }
                        _ => assigned(std::slice::from_ref(target), annotated, self),
                    };
                    self.write(target, false);
                    self.visit_expr(target);
                    self.store(stored);
                }
            }
            // A `type` statement binds a `TypeAliasType` and leaves its value for the first read of `__value__`.
            Stmt::TypeAlias(ast::StmtTypeAlias { name, .. }) => {
                self.write(name, false);
                self.visit_expr(name);
                self.store(name.as_name_expr().map(|alias| (alias.id.as_str(), Value::Builtin)).into_iter().collect());
            }
            Stmt::Match(statement) => self.match_statement(statement),
            Stmt::Delete(ast::StmtDelete { targets, .. }) => {
                for target in targets {
                    self.write(target, true);
                    self.visit_expr(target);
                }
            }
            Stmt::For(ast::StmtFor { target, iter, body, orelse, .. }) => {
                self.write(target, false);
                self.visit_expr(iter);
                let elements = value(iter, self).elements();
                self.visit_expr(target);
                self.store_bound(target, &elements);
                self.visit_body(body);
                self.visit_body(orelse);
            }
            Stmt::With(statement) => self.with_statement(statement),
            Stmt::Try(statement) => self.try_statement(statement),
            Stmt::Raise(raise) => {
                visitor::walk_stmt(self, stmt);
                self.raise_statement(raise);
            }
            Stmt::Assert(ast::StmtAssert { test, .. }) => {
                visitor::walk_stmt(self, stmt);
                // A test that always holds cannot fail, and one of the platform or the Python version checks where the
                // module runs, as a platform branch's `raise` does.
                if !never_runs(branches(test, &Constants::default()).1)
                    && !self.is_platform_test(test)
                    && self.leaves_the_load(Some(ASSERTION_ERROR), false)
                {
                    self.report(stmt.start(), Change::Asserts);
                }
            }
            _ => visitor::walk_stmt(self, stmt),
        }
        self.conditional -= branching;
    }

    fn visit_comprehension(&mut self, comprehension: &'a ast::Comprehension) {
        self.start_iterating(&comprehension.iter);
        self.take_each(comprehension);
    }

    // `except Error as error` binds the instance of the class the handler names.
    fn visit_except_handler(&mut self, handler: &'a ast::ExceptHandler) {
        let ast::ExceptHandler::ExceptHandler(ast::ExceptHandlerExceptHandler { type_, name, body, .. }) = handler;
        if let Some(caught) = type_ {
            self.visit_expr(caught);
        }
        if let Some(name) = name {
            let caught = type_.as_deref().map_or(Value::Unknown, |caught| raised(value(caught, self)));
            self.bind(name.as_str());
            self.store(vec![(name.as_str(), caught)]);
        }
        self.visit_body(body);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Name(name) = expr
            && name.ctx == ExprContext::Load
            && self.frame.as_ref().is_none_or(|frame| !frame.bound.contains(name.id.as_str()))
            && let Some(generator) = self.names.generators.remove(name.id.as_str())
        {
            self.consume(generator);
        }
        // Reading a name a lazy import binds loads its module then, and reads the name from it.
        if let Expr::Name(name) = expr
            && name.ctx == ExprContext::Load
            && let Some(loads) = self.names(name.id.as_str()).lazy.get(name.id.as_str())
        {
            self.reified.extend(loaded_by(loads, &[name.id.as_str()]));
            self.reads.extend(self.qualified(expr));
        }
        if let Expr::Attribute(attribute) = expr {
            if attribute.ctx == ExprContext::Load
                && let Some(read) = self.qualified(expr)
            {
                self.reads.insert(read);
            }
            if let Some(dotted) = UnqualifiedName::from_expr(expr)
                && let Some(loads) = self.names(dotted.segments()[0]).lazy.get(dotted.segments()[0])
            {
                self.reified.extend(loaded_by(loads, dotted.segments()));
            }
            self.reached_by_read(attribute);
            self.follow_property(attribute);
        }
        // Subscripting a class of the module, as `Registry[int]`, runs its `__class_getitem__`.
        if let Expr::Subscript(ast::ExprSubscript { value: class, ctx: ExprContext::Load, .. }) = expr
            && let Expr::Name(class) = class.as_ref()
            && let Some((callee, path)) = self.method(class.id.as_str(), "__class_getitem__", None, false)
        {
            self.follow_callee(callee, path, expr.start());
        }
        for (held, protocols) in expression_forms(expr, |func| self.called_in_full(func)) {
            self.forms(held, protocols);
        }
        if self.reaches.is_some() {
            for (container, protocols) in element_forms(expr, |func| self.called_in_full(func)) {
                let elements = value(container, self).elements();
                for protocol in protocols {
                    self.dispatch(container, &elements, &Reach::Protocol(*protocol));
                }
            }
        }
        match expr {
            // A lambda's defaults are evaluated where it is defined, its body when it is called, which the walk follows
            // where the lambda is called at once, through a name bound to it, or by a callable it is passed to.
            Expr::Lambda(ast::ExprLambda { parameters, .. }) => {
                let parameters = parameters.iter().flat_map(|parameters| parameters.iter_non_variadic_params());
                for default in parameters.filter_map(|parameter| parameter.default()) {
                    self.visit_expr(default);
                }
                return;
            }
            Expr::Call(ast::ExprCall { func, .. })
                if let Expr::Lambda(ast::ExprLambda { parameters: None, body, .. }) = func.as_ref() =>
            {
                self.visit_expr(body);
            }
            Expr::Name(ast::ExprName { id, ctx: ExprContext::Store, .. }) => self.bind(id.as_str()),
            Expr::Named(ast::ExprNamed { target, value: named, .. }) => {
                self.visit_expr(named);
                let held = value(named, self);
                self.visit_expr(target);
                if !self.in_class
                    && let Expr::Name(name) = target.as_ref()
                {
                    self.bind_instance(name.id.as_str(), named);
                }
                self.store_bound(target, &held);
                return;
            }
            Expr::Call(call) => self.call(call),
            Expr::Subscript(ast::ExprSubscript { value, slice, .. })
                if is_own_entry(slice) && self.is_sys_modules(value) =>
            {
                self.visit_expr(slice);
                return;
            }
            _ if self.is_sys_modules(expr) => {
                self.report(expr.start(), Change::SysModules);
                return;
            }
            _ => {}
        }
        visitor::walk_expr(self, expr);
    }
}
