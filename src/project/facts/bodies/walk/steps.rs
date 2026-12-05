use ruff_python_ast::name::UnqualifiedName;
use ruff_python_ast::visitor;
use ruff_python_ast::{self as ast, CmpOp, Expr, Stmt};
use ruff_text_size::{Ranged, TextRange};

use super::{BodyWalk, Method};
use crate::project::facts::bodies::globals::STRING_MODULE_ATTRIBUTES;
use crate::project::facts::bodies::returns::returns;
use crate::project::facts::bodies::{Arguments, Callee, Form, Hazard, Mutated, Returns, Shape, Strict};
use crate::project::facts::harmless_table::changes_its_receiver;
use crate::project::facts::import_module_arguments;
use crate::project::facts::protocols::Protocol;
use crate::project::facts::values::{self, Lookup, Value};
use crate::syntax::{absolute_module, catches_warnings, elements};

// The attributes every function and class carries as plain data, which reading runs no code of the project; a class's
// come from `type`, whose data descriptors win over anything but a metaclass of the run that defines the same name.
// `__annotations__` is left out: reading it may evaluate the annotations.
const DEFINITION_METADATA: [&str; 4] = ["__doc__", "__module__", "__name__", "__qualname__"];

// The attributes `type` itself holds for a class, which a class body cannot rebind.
const CLASS_DATA: [&str; 5] = ["__bases__", "__dict__", "__mro__", "__name__", "__qualname__"];

// `setattr`, `delattr` and the unbound `__setattr__` and `__delattr__` of `object` and `type`, which store on or delete
// from their first argument.
pub(in crate::project::facts) const ATTRIBUTE_SETTERS: [&str; 6] = [
    "builtins.setattr",
    "builtins.delattr",
    "builtins.object.__setattr__",
    "builtins.object.__delattr__",
    "builtins.type.__setattr__",
    "builtins.type.__delattr__",
];

// The names stored under a test that they are still empty: inside `if X is None:`, `if not X:` or `if X is SENTINEL:`,
// or after `if X is not None: return X` in the same block, through `with` and `try` blocks.
pub(super) fn guarded_stores<'a>(body: &'a [Stmt], guards: &[&'a str], found: &mut Vec<TextRange>) {
    let mut guards = guards.to_vec();
    for stmt in body {
        match stmt {
            Stmt::If(ast::StmtIf { test, body: then, elif_else_clauses, .. }) => {
                let inner: Vec<&str> = guards.iter().copied().chain(emptied(test)).collect();
                guarded_stores(then, &inner, found);
                for clause in elif_else_clauses {
                    guarded_stores(&clause.body, &guards, found);
                }
                if let (Some((name, false)), [Stmt::Return(_)], []) =
                    (emptiness(test), &then[..], &elif_else_clauses[..])
                {
                    guards.push(name);
                }
            }
            Stmt::Assign(ast::StmtAssign { targets, .. }) => found.extend(
                targets
                    .iter()
                    .filter(|target| target.as_name_expr().is_some_and(|name| guards.contains(&name.id.as_str())))
                    .map(Ranged::range),
            ),
            Stmt::With(ast::StmtWith { body, .. }) | Stmt::Try(ast::StmtTry { body, .. }) => {
                guarded_stores(body, &guards, found);
            }
            _ => {}
        }
    }
}

// The names a test checks are still empty, each of an `or` of such tests, as `if PKG is None or TESTS is None:`.
fn emptied(test: &Expr) -> Vec<&str> {
    match test {
        Expr::BoolOp(ast::ExprBoolOp { op: ast::BoolOp::Or, values, .. }) => values.iter().flat_map(emptied).collect(),
        test => emptiness(test).filter(|(_, empty)| *empty).map(|(name, _)| name).into_iter().collect(),
    }
}

// The name a test reads and whether it holds when the name is empty: `X is None`, `X is SENTINEL` and `not X` do, while
// `X is not None`, `X is not SENTINEL` and `X` itself hold when it is filled.
fn emptiness(test: &Expr) -> Option<(&str, bool)> {
    let (tested, empty) = match test {
        Expr::UnaryOp(ast::ExprUnaryOp { op: ast::UnaryOp::Not, operand, .. }) => (operand.as_ref(), true),
        Expr::Compare(ast::ExprCompare { ops, operands, .. })
            if let [left, Expr::NoneLiteral(_) | Expr::Name(_)] = &operands[..] =>
        {
            match &ops[..] {
                [CmpOp::Is] => (left, true),
                [CmpOp::IsNot] => (left, false),
                _ => return None,
            }
        }
        tested => (tested, false),
    };
    Some((tested.as_name_expr()?.id.as_str(), empty))
}

// The items of a table of module names a read of it may give, and whether the hook's own parameter picks the item.
#[derive(Clone)]
pub(super) struct TableRead<'a> {
    items: Vec<(&'a str, &'a str)>,
    keyed: bool,
}

impl<'a> BodyWalk<'a, '_> {
    // A method of a parameter runs on what the call passes: harmless for a value of a builtin type the caller made,
    // which the method may change as its own, and a change to what it passes when it holds one others share and the
    // method is one known to change it.
    pub(in crate::project::facts::bodies) fn call(&mut self, func: &'a Expr) {
        if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = func
            && let Some(parameter) = self.own_parameter(value)
        {
            if changes_its_receiver(attr) {
                self.found(Hazard::Mutates { mutated: self.mutated(value), call: true });
            }
            if !self.runs.strict.contains(&parameter) {
                self.runs.strict.push(parameter);
            }
            return;
        }
        match self.callee(func) {
            // `warnings.catch_warnings` puts back on exit the filters a call inside it changes.
            Ok(Some(Callee::Imported(name))) if self.catching_warnings && name.starts_with("warnings.") => {}
            Ok(Some(callee)) => self.runs.callees.push(callee),
            Ok(None) => {}
            Err(hazard) => match func.as_attribute_expr().map(|method| self.origin(&method.value)) {
                Some(Origin::Parameter(parameter)) if !self.runs.strict.contains(&parameter) => {
                    self.runs.strict.push(parameter);
                }
                Some(Origin::Parameter(_) | Origin::Fresh) => {}
                Some(Origin::Unknown) | None => self.found(hazard),
            },
        }
    }

    pub(super) fn loads(&mut self, target: &'a Expr, value: &Expr) {
        if let Expr::Name(name) = target
            && let Some(read) = self.table_read(value)
        {
            self.getattr.loading.insert(name.id.as_str(), read);
        }
    }

    // A read of a table of module names, as `MODULES[name]` or `MODULES.get(name)`, or what a local bound to one holds.
    fn table_read(&self, value: &Expr) -> Option<TableRead<'a>> {
        let (table, key) = match value {
            Expr::Name(name) if !self.scope.ambiguous.contains(name.id.as_str()) => {
                return self.getattr.loading.get(name.id.as_str()).cloned();
            }
            Expr::Subscript(ast::ExprSubscript { value, slice, .. }) => (value.as_ref(), slice.as_ref()),
            Expr::Call(ast::ExprCall { func, arguments, .. }) if arguments.keywords.is_empty() => {
                match (func.as_ref(), &arguments.args[..]) {
                    (Expr::Attribute(ast::ExprAttribute { value, attr, .. }), [key]) if attr == "get" => {
                        (value.as_ref(), key)
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        let Expr::Name(table) = table else {
            return None;
        };
        let items = self.globals.tables.get(table.id.as_str()).filter(|_| !self.scope.binds(table.id.as_str()))?;
        let keyed = key.as_name_expr().is_some_and(|key| self.getattr.hook == Some(key.id.as_str()));
        Some(TableRead { items: items.clone(), keyed })
    }

    // A module `__getattr__` keeping under a name what it returns for it memoizes: a later read of the name finds what
    // the hook would give.
    pub(super) fn memoizes(&self, stmt: &Stmt) -> bool {
        self.getattr.memo.is_some_and(|(memo, namespace)| {
            std::ptr::eq(memo, stmt) && self.calls_imported(namespace, "builtins.globals")
        })
    }

    // The modules `getattr(importlib.import_module(...), name)` reads an attribute of, which runs no more than the
    // module's own `__getattr__`.
    pub(super) fn module_attribute(&self, call: &ast::ExprCall) -> Option<Vec<(Option<&'a str>, String)>> {
        let [Expr::Call(module), _] = &call.arguments.args[..] else {
            return None;
        };
        (self.calls_imported(&call.func, "builtins.getattr") && call.arguments.keywords.is_empty())
            .then(|| self.imported_modules(module))
            .flatten()
    }

    // `importlib.import_module` of a literal, or of what a table of module names holds, as a PEP 562 `__getattr__`
    // imports what it exports, runs no more than an import statement of each module would. A module the hook's
    // parameter picks from the table comes with the name it is picked by.
    pub(super) fn imported_modules(&self, call: &ast::ExprCall) -> Option<Vec<(Option<&'a str>, String)>> {
        if !self.calls_imported(&call.func, "importlib.import_module") {
            return None;
        }
        let (module, package) =
            import_module_arguments(&call.arguments, self.scope.module_path, |name| self.scope.binds(name))?;
        let TableRead { items, keyed } = match module {
            Expr::StringLiteral(module) => return Some(vec![(None, absolute_module(module.value.to_str(), package)?)]),
            _ => self.table_read(module)?,
        };
        items.into_iter().map(|(key, module)| Some((keyed.then_some(key), absolute_module(module, package)?))).collect()
    }

    // A literal's method that runs dunder methods of what it is passed, as `format` runs `__format__`, runs no code of
    // the run on builtin values: a parameter passed must hold one, and anything else may run unknown code.
    pub(super) fn literal_arguments(&mut self, arguments: &'a ast::Arguments, compared: usize) {
        let keywords = arguments.keywords.iter().map(|keyword| keyword.arg.as_ref().map(|_| &keyword.value));
        for argument in arguments.args.iter().skip(compared).map(Some).chain(keywords) {
            match argument.map(|argument| self.shape(argument)) {
                Some(Shape::Parameter(parameter)) if !self.runs.strict.contains(&parameter) => {
                    self.runs.strict.push(parameter);
                }
                Some(Shape::Builtin | Shape::Parameter(_)) => {}
                _ => self.found(Hazard::CallsUnknown),
            }
        }
    }

    // A `with` body runs inside what its context managers set up, which `warnings.catch_warnings` undoes on exit.
    pub(super) fn with_statement(&mut self, stmt: &'a Stmt, statement: &'a ast::StmtWith) {
        self.context_managers(statement);
        let outer = self.catching_warnings;
        self.catching_warnings |= catches_warnings(&statement.items, |func, name| self.calls_imported(func, name));
        visitor::walk_stmt(self, stmt);
        self.catching_warnings = outer;
    }

    // `with Class(...)` runs the class's `__enter__` and `__exit__`, which resolve as its methods do. What any other
    // context manager runs is unknown: a value held in a name, what a function returns, and an `async with`, whose
    // methods run on the event loop.
    fn context_managers(&mut self, statement: &'a ast::StmtWith) {
        for item in &statement.items {
            if let Some(variable) = &item.optional_vars {
                self.store(variable);
            }
            let built = match (&item.context_expr, statement.is_async) {
                (Expr::Call(call), false) => self.callee(&call.func).ok().flatten(),
                _ => None,
            };
            let methods = ["__enter__", "__exit__"];
            match built {
                Some(Callee::Local(path)) => {
                    self.runs.callees.extend(methods.map(|method| Callee::Local(format!("{path}.{method}"))));
                }
                Some(Callee::Imported(name)) => {
                    self.runs.callees.extend(methods.map(|method| Callee::Imported(format!("{name}.{method}"))));
                }
                // A name of the module or another holds an object whose `__enter__` and `__exit__` the statement's
                // form runs, as `statement_forms` gives them, which the index follows when it holds an instance.
                Some(Callee::Member { .. }) | None
                    if statement.is_async || self.reference(&item.context_expr).is_none() =>
                {
                    self.found(Hazard::CallsUnknown);
                }
                Some(Callee::Member { .. }) | None => {}
            }
        }
    }

    // Binding a name a `global` or `nonlocal` declaration names changes the outer scope, whatever statement binds it.
    pub(super) fn bind(&mut self, name: &str) {
        if self.scope.outer.contains(name) {
            self.found(Hazard::WritesOuterName { name: name.to_owned(), global: self.scope.globals.contains(name) });
        }
    }

    pub(super) fn store(&mut self, target: &'a Expr) {
        match target {
            Expr::Name(name) if self.scope.globals.contains(name.id.as_str()) && self.guarded.contains(&name.range) => {
                self.found(Hazard::CachesGlobal(name.id.to_string()));
            }
            Expr::Name(name) => self.bind(name.id.as_str()),
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for element in elts {
                    self.store(element);
                }
            }
            Expr::Starred(ast::ExprStarred { value, .. }) => self.store(value),
            // Rebinding `__dict__` or `__class__` swaps in state another object may share, as `REG.__dict__`.
            Expr::Attribute(ast::ExprAttribute { value, attr, .. })
                if self.method == Method::Initializer
                    && self.is_receiver(value)
                    && !matches!(attr.as_str(), "__dict__" | "__class__") =>
            {
                self.stores_receiver = true;
                self.used(value, &Form::Store { attribute: attr.to_string(), hooked: true });
            }
            // The subclass is the class statement's own, though storing on it runs its metaclass's `__setattr__`.
            Expr::Attribute(ast::ExprAttribute { value, attr, .. })
                if self.method == Method::SubclassHook
                    && self.is_receiver(value)
                    && !matches!(attr.as_str(), "__dict__" | "__class__") =>
            {
                self.used(value, &Form::Store { attribute: attr.to_string(), hooked: true });
            }
            Expr::Attribute(ast::ExprAttribute { value, .. }) => self.stored_on(value),
            Expr::Subscript(ast::ExprSubscript { value, .. }) if !self.is_fresh_object(value) => {
                self.found(Hazard::Mutates { mutated: self.mutated(value), call: false });
            }
            _ => {}
        }
    }

    // An attribute stored on `object`, by a statement or by `setattr`.
    pub(super) fn stored_on(&mut self, object: &Expr) {
        if self.is_decorated(object) {
            self.decorated_found(Hazard::Mutates {
                mutated: Mutated::Decorated(self.own_parameter(object)),
                call: false,
            });
        // A function or class the body defines is a new object each call, as its `__name__` is its own, whether the
        // body returns it or wraps it first.
        } else if !object.as_name_expr().is_some_and(|name| {
            self.closures.contains_key(&format!("{}.<locals>.{}", self.path, name.id))
                || self.scope.nested.contains(name.id.as_str())
        }) && !self.is_fresh_object(object)
        {
            self.found(Hazard::Mutates { mutated: self.mutated(object), call: false });
        }
    }

    // Only the fresh object itself is the body's own: one reached through it, as `holder[0]`, may be shared.
    fn is_fresh_object(&self, object: &Expr) -> bool {
        object.as_name_expr().is_some_and(|name| self.scope.fresh.contains(name.id.as_str()))
    }

    // The object an attribute setter stores on.
    pub(super) fn attribute_store(&self, call: &'a ast::ExprCall) -> Option<&'a Expr> {
        let Ok(Some(Callee::Imported(name))) = self.callee(&call.func) else {
            return None;
        };
        let stores = ATTRIBUTE_SETTERS.contains(&name.as_str());
        call.arguments.args.first().filter(|object| stores && !object.is_starred_expr())
    }

    // `setattr(self, "name", value)` and `object.__setattr__(self, "name", value)` in an initializer set an attribute
    // of the instance it builds, as `self.name = value` does; a frozen dataclass can set its fields only the second
    // way, which skips the class's `__setattr__`.
    pub(super) fn receiver_store(&self, call: &'a ast::ExprCall) -> Option<(&'a Expr, Form)> {
        let hooked = match self.callee(&call.func) {
            Ok(Some(Callee::Imported(name))) if name == "builtins.setattr" => true,
            Ok(Some(Callee::Imported(name))) if name == "builtins.object.__setattr__" => false,
            _ => return None,
        };
        match &call.arguments.args[..] {
            [receiver, Expr::StringLiteral(name), _]
                if self.method == Method::Initializer
                    && call.arguments.keywords.is_empty()
                    && self.is_receiver(receiver)
                    && !matches!(name.value.to_str(), "__dict__" | "__class__") =>
            {
                Some((receiver, Form::Store { attribute: name.value.to_string(), hooked }))
            }
            _ => None,
        }
    }
}

enum Origin {
    Fresh,
    Parameter(Strict),
    Unknown,
}

// The `globals()[name] = value` right before the closing `return value` of a module `__getattr__`, keyed by the name it
// takes, with what it calls as `globals`.
pub(super) fn memo(function: &ast::StmtFunctionDef) -> Option<(&Stmt, &Expr)> {
    let parameter = hook(function)?;
    let [.., store, Stmt::Return(ast::StmtReturn { value: Some(returned), .. })] = &function.body[..] else {
        return None;
    };
    let Stmt::Assign(ast::StmtAssign { targets, value, .. }) = store else {
        return None;
    };
    let [Expr::Subscript(ast::ExprSubscript { value: namespace, slice, .. })] = &targets[..] else {
        return None;
    };
    let (Expr::Name(key), Expr::Name(kept), Expr::Name(returned)) = (slice.as_ref(), value.as_ref(), returned.as_ref())
    else {
        return None;
    };
    let Expr::Call(ast::ExprCall { func, arguments, .. }) = namespace.as_ref() else {
        return None;
    };
    (key.id.as_str() == parameter && kept.id == returned.id && arguments.is_empty()).then_some((store, &**func))
}

// The parameter a module `__getattr__` takes the name it is asked for in.
pub(super) fn hook(function: &ast::StmtFunctionDef) -> Option<&str> {
    let mut positional = function.parameters.posonlyargs.iter().chain(&function.parameters.args);
    let (Some(parameter), None) = (positional.next(), positional.next()) else {
        return None;
    };
    (function.name.as_str() == "__getattr__").then(|| parameter.name().as_str())
}

impl BodyWalk<'_, '_> {
    // Reading an attribute of an object may run a property.
    pub(super) fn read(&mut self, attribute: &ast::ExprAttribute) {
        if DEFINITION_METADATA.contains(&attribute.attr.as_str())
            && let Some(parameter) = self.own_parameter(&attribute.value)
        {
            if !self.runs.strict.iter().any(|strict| strict.name == parameter.name) {
                self.runs.strict.push(Strict { described: true, ..parameter });
            }
            return;
        }
        self.used(&attribute.value, &Form::Read(Some(attribute.attr.to_string())));
    }

    // A form on the method's own instance, one a call of a class builds, or one a name of the module or another holds,
    // which the index tells from what the name holds; a local of the body holds nothing it follows. What an operator
    // gave on a name runs what the named object's class runs, a class's its metaclass's.
    pub(super) fn used(&mut self, object: &Expr, form: &Form) {
        let holders = match object {
            // What `type` keeps for a subclass, as its `__dict__` or `__mro__`, is a builtin value whatever the
            // subclass binds, and reading it is a use of its own.
            Expr::Attribute(ast::ExprAttribute { value, attr, .. })
                if self.method == Method::SubclassHook
                    && self.is_receiver(value)
                    && CLASS_DATA.contains(&attr.as_str()) =>
            {
                return;
            }
            // A subclass hook's receiver is a class, whose forms run its metaclass's hooks.
            value if self.is_receiver(value) => {
                self.class.clone().map(|class| vec![(Callee::Local(class), self.method == Method::SubclassHook)])
            }
            Expr::Call(ast::ExprCall { func, .. }) => {
                self.callee(func).ok().flatten().map(|class| vec![(class, false)])
            }
            _ => holders(&values::value(object, &BodyNames { walk: self, reading: Vec::new() })),
        };
        match holders {
            Some(holders) => {
                self.runs.uses.extend(holders.into_iter().map(|(callee, held)| (callee, held, form.clone())));
            }
            // The object a decorator decorates is the function or class its statement has just made.
            None if self.is_decorated(object) => {}
            None if self.own_parameter(object).is_some() => self.judged(object, Hazard::CallsUnknown),
            None if self.is_builtin_value(object) => {}
            None => self.judged(object, Hazard::CallsUnknown),
        }
    }

    // A form on each element of a container: harmless on a builtin value, and on an element of a module literal of
    // builtin values; the index's on a module's or another's object; the caller's when the container is a parameter.
    pub(super) fn elements_use(&mut self, container: &Expr, elements: Value<Callee>, protocols: &[Protocol]) {
        if self.own_parameter(container).is_some() {
            return self.judged(container, Hazard::CallsUnknown);
        }
        match elements {
            Value::Either(values) => {
                for value in values {
                    self.elements_use(container, value, protocols);
                }
            }
            value if value.is_built() => {}
            Value::Element(Callee::Local(name)) if self.globals.pure.binary_search(&name.as_str()).is_ok() => {}
            Value::Named(callee) => {
                self.runs
                    .uses
                    .extend(protocols.iter().map(|protocol| (callee.clone(), true, Form::Protocol(*protocol))));
            }
            Value::Made(callee, _) => {
                self.runs
                    .uses
                    .extend(protocols.iter().map(|protocol| (callee.clone(), false, Form::Protocol(*protocol))));
            }
            _ => self.judged(container, Hazard::CallsUnknown),
        }
    }

    // What runs on an object is the caller's for a parameter, harmless for one the body built, else the hazard.
    pub(super) fn judged(&mut self, object: &Expr, hazard: Hazard) {
        match self.origin(object) {
            Origin::Parameter(parameter) if !self.runs.strict.contains(&parameter) => self.runs.strict.push(parameter),
            Origin::Parameter(_) | Origin::Fresh => {}
            Origin::Unknown => self.found(hazard),
        }
    }

    // Where a method's receiver comes from, through a chain of method calls as `name.lower().replace(...)`: what a
    // builtin's method returns is of a builtin type when its receiver is.
    fn origin(&self, receiver: &Expr) -> Origin {
        if let Some(parameter) = self.own_parameter(receiver) {
            return Origin::Parameter(parameter);
        }
        if let Expr::Call(ast::ExprCall { func, .. }) = receiver
            && let Expr::Attribute(ast::ExprAttribute { value, .. }) = func.as_ref()
            && self.callee(func).is_err()
            && let parameter @ Origin::Parameter(_) = self.origin(value)
        {
            return parameter;
        }
        if self.is_builtin_value(receiver) { Origin::Fresh } else { Origin::Unknown }
    }

    // Whether `value` calls a method of a parameter, or of what such a call gave, as `raw.strip().lower()`.
    fn calls_on_parameter(&self, value: &Expr) -> bool {
        let Expr::Call(ast::ExprCall { func, .. }) = value else {
            return false;
        };
        let Expr::Attribute(ast::ExprAttribute { value: receiver, .. }) = func.as_ref() else {
            return false;
        };
        self.callee(func).is_err() && (self.own_parameter(receiver).is_some() || self.calls_on_parameter(receiver))
    }

    fn shape(&self, argument: &Expr) -> Shape {
        if let Some(parameter) = self.own_parameter(argument) {
            return Shape::Parameter(parameter);
        }
        let builtin = match (argument, elements(argument)) {
            (_, Some(elements)) => elements.into_iter().all(|element| self.shape(element) == Shape::Builtin),
            (Expr::Call(ast::ExprCall { func, .. }), None) => matches!(self.callee(func), Ok(None)),
            (Expr::Name(_), None) => self.reference(argument).is_none() && self.is_builtin_value(argument),
            (_, None) => self.is_builtin_value(argument),
        };
        if builtin {
            return Shape::Builtin;
        }
        if argument.as_name_expr().is_some_and(|name| self.scope.nested.contains(name.id.as_str())) {
            return Shape::Fresh;
        }
        self.reference(argument).map_or(Shape::Other, Shape::Named)
    }

    pub(super) fn arguments(&self, arguments: &ast::Arguments) -> Arguments {
        Arguments::of(arguments, |argument| self.shape(argument))
    }

    // An object of a builtin type the body made, whatever it holds: an element taken from it, what an operator on
    // another object gives, or what a function the body defines returns, is that code's to decide.
    pub(super) fn is_builtin_value(&self, value: &Expr) -> bool {
        values::value(value, &BodyNames { walk: self, reading: Vec::new() }).is_built()
    }

    pub(super) fn uses(&mut self, object: &Expr, protocols: &[Protocol]) {
        for protocol in protocols {
            self.used(object, &Form::Protocol(*protocol));
        }
    }
}

// The objects a value holds whose forms the index tells, each with whether it is the named object itself: one of
// several values is each that is not a builtin value or a container the body built.
fn holders(value: &Value<Callee>) -> Option<Vec<(Callee, bool)>> {
    match value {
        Value::Named(name) | Value::Operated(name) => Some(vec![(name.clone(), true)]),
        Value::Made(made, _) => Some(vec![(made.clone(), false)]),
        Value::Either(values) => {
            let found: Option<Vec<Vec<(Callee, bool)>>> =
                values.iter().filter(|value| !value.is_built()).map(holders).collect();
            found.map(|found| found.concat())
        }
        _ => None,
    }
}

// The walked body's names as a scope for what its expressions hold: a local every binding makes fresh holds what those
// bindings built, the instance a method runs on is its class's, a name of the module or another stands for itself, and
// a parameter or any other local is unknown.
pub(super) struct BodyNames<'w, 'a, 'g> {
    pub(super) walk: &'w BodyWalk<'a, 'g>,
    // The locals whose bindings are being read: one a binding refers back to is unknown there.
    pub(super) reading: Vec<&'a str>,
}

impl Lookup<Callee> for BodyNames<'_, '_, '_> {
    fn named(&self, expr: &Expr) -> Option<Value<Callee>> {
        let walk = self.walk;
        if walk.is_receiver(expr) {
            let class = walk.class.clone().expect("a method's receiver is of its class");
            return Some(Value::Made(Callee::Local(class), Vec::new()));
        }
        if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = expr
            && (walk.is_receiver(value) && walk.typed.contains(&attr.as_str())
                || DEFINITION_METADATA.contains(&attr.as_str()) && walk.own_parameter(value).is_some())
        {
            return Some(Value::Builtin);
        }
        // A builtin, as `str`, and a module's string attribute, as `__file__`, are builtin values unless rebound.
        if self.builtin(expr).is_some()
            || expr.as_name_expr().is_some_and(|name| {
                let name = name.id.as_str();
                STRING_MODULE_ATTRIBUTES.contains(&name)
                    && !walk.scope.binds(name)
                    && !walk.globals.names.contains_key(name)
            })
        {
            return Some(Value::Builtin);
        }
        if let Some(&dict) = expr.as_name_expr().and_then(|name| walk.scope.packed.get(name.id.as_str())) {
            return Some(if dict {
                Value::Mapping(vec![Value::Builtin], vec![Value::Unknown])
            } else {
                Value::New(vec![Value::Unknown])
            });
        }
        if let Some(&name) = expr.as_name_expr().and_then(|name| walk.scope.fresh.get(name.id.as_str())) {
            if self.reading.contains(&name) {
                return None;
            }
            let reading = BodyNames { walk, reading: [self.reading.as_slice(), &[name]].concat() };
            let bound = walk.scope.bound.get(name).into_iter().flatten();
            return Some(Value::either(bound.map(|value| values::value(value, &reading))));
        }
        if let Some((&name, iterated)) =
            expr.as_name_expr().and_then(|name| walk.scope.iterated.get_key_value(name.id.as_str()))
        {
            if self.reading.contains(&name) {
                return None;
            }
            let reading = BodyNames { walk, reading: [self.reading.as_slice(), &[name]].concat() };
            return Some(Value::either(iterated.iter().map(|iterated| values::value(iterated, &reading).elements())));
        }
        // A local only plain assignments bind holds a builtin value when each gives one, as `stripped = raw.strip()`;
        // a method called on a parameter, which makes the parameter strict, gives one wherever the call passes one.
        if let Some((&name, assigned)) =
            expr.as_name_expr().and_then(|name| walk.scope.assigned.get_key_value(name.id.as_str()))
            && ![&walk.scope.opaque, &walk.scope.ambiguous, &walk.scope.outer].iter().any(|names| names.contains(name))
            && !self.reading.contains(&name)
        {
            let reading = BodyNames { walk, reading: [self.reading.as_slice(), &[name]].concat() };
            let builtin = |value: &Expr| {
                matches!(values::value(value, &reading), Value::Builtin) || walk.calls_on_parameter(value)
            };
            if assigned.iter().all(|value| builtin(value)) {
                return Some(Value::Builtin);
            }
        }
        // A module variable, even a literal, is shared: changing it through the body changes it for every caller.
        walk.reference(expr).map(Value::Named)
    }

    fn binds(&self, name: &str) -> bool {
        self.walk.scope.binds(name) || self.walk.globals.names.contains_key(name)
    }

    fn called(&self, func: &Expr) -> Option<Callee> {
        self.walk.callee(func).ok().flatten()
    }

    // A function the body defines returns what its return statements give, which the module's names resolve. What
    // one of the module's own functions returns is the index's to judge, unless it returns builtin values only, as a
    // read-only method of a module literal of builtin values does.
    fn result(&self, call: &ast::ExprCall) -> Option<Value<Callee>> {
        if UnqualifiedName::from_expr(&call.func).is_some_and(|name| self.walk.reads_a_pure_literal(name.segments())) {
            return Some(Value::Builtin);
        }
        let name = call.func.as_name_expr()?.id.as_str();
        let scope = &self.walk.scope;
        if let Some(function) = scope.functions.get(name) {
            return Some(match returns(function, self.walk.globals) {
                Returns::Builtin => Value::Builtin,
                Returns::Generator | Returns::Closures | Returns::Instances | Returns::Argument | Returns::Unknown => {
                    Value::Unknown
                }
            });
        }
        let function = self.walk.globals.functions.get(name).filter(|_| !scope.binds(name))?;
        (returns(function, self.walk.globals) == Returns::Builtin).then_some(Value::Builtin)
    }
}
