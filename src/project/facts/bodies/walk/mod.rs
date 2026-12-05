mod raises;
mod steps;

use ruff_python_ast::name::UnqualifiedName;
use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, Stmt};
use ruff_text_size::{Ranged, TextRange};
use rustc_hash::FxHashMap;

pub(in crate::project::facts) use self::raises::{Catching, Handlers};
pub(in crate::project::facts) use self::steps::ATTRIBUTE_SETTERS;
use self::steps::{BodyNames, TableRead, guarded_stores, hook, memo};
use super::globals::{Global, Globals, joined};
use super::returns::{Decorates, decorated, is_wraps};
use super::scope::{Scope, parameter_names};
use super::syntactic::{is_display, is_fresh, is_immutable_annotation};
use super::{Applied, Arguments, Callee, Form, Hazard, Mutated, Strict};
use crate::project::facts::forms::{ITERATE, builtin_method_forms, element_forms, expression_forms, statement_forms};
use crate::project::facts::harmless_table::{Calls, changes_its_receiver, harmless_callable, reads_only};
use crate::project::facts::values;
use crate::syntax::{
    alias_binding, alias_root_binding, has_decorator, is_property_accessor, is_super_call, pattern_capture, receiver,
    visit_class_header, visit_function_header,
};

// The methods during which a method may set attributes of the instance it builds.
const INITIALIZERS: [&str; 2] = ["__init__", "__post_init__"];

// What running a body may run beyond its own statements.
#[derive(Default)]
pub(super) struct BodyRuns {
    pub(super) callees: Vec<Callee>,
    pub(super) imports: Vec<String>,
    pub(super) uses: Vec<(Callee, bool, Form)>,
    pub(super) passed: Vec<Callee>,
    pub(super) metaclass: Option<Callee>,
    pub(super) strict: Vec<Strict>,
    pub(super) calls: Vec<(Callee, Arguments, Vec<Callee>)>,
}

// Whether the chain reads an element of a container, as `TABLE["a"].handlers` does.
fn gives_an_element(mut expr: &Expr) -> bool {
    loop {
        match expr {
            Expr::Attribute(ast::ExprAttribute { value, .. }) | Expr::Named(ast::ExprNamed { value, .. }) => {
                expr = value;
            }
            Expr::Subscript(_) => return true,
            Expr::Call(ast::ExprCall { func, .. }) => {
                return func.as_attribute_expr().is_some_and(|attribute| attribute.attr.as_str() == "get");
            }
            _ => return false,
        }
    }
}

// One function's body, with the functions and classes defined in it, which run only if it runs.
pub(super) struct BodyWalk<'a, 'g> {
    globals: &'g Globals<'a>,
    pub(super) scope: Scope<'a>,
    // The function or class whose own body the walk is in.
    function: TextRange,
    class: Option<String>,
    receiver: Option<&'a str>,
    // The receiver's attributes that hold a value of an immutable builtin type.
    typed: &'g [&'a str],
    method: Method,
    pub(super) stores_receiver: bool,
    // Inside `with warnings.catch_warnings():`, which restores the filters on exit.
    catching_warnings: bool,
    handlers: Handlers<Callee>,
    pub(super) hazards: Vec<Hazard>,
    decorated: Option<Decorates<'a>>,
    // Whether a hazard other than a store on an attribute of the decorated object has been found.
    undecorated: bool,
    pub(super) runs: BodyRuns,
    // The walked function's own definition and parameters, the receiver left out; a nested function's are its own.
    top: TextRange,
    parameters: FxHashMap<&'a str, Strict>,
    // The walked function's parameters whose default names an object, as `into=HANDLERS`, which a call that passes none
    // changes.
    defaults: FxHashMap<&'a str, &'a Expr>,
    // The closures of the walked function, by path, with the hazard and what each runs once the walk has been through
    // it: neither belongs to the function that defines it.
    pub(super) closures: FxHashMap<String, Option<(Vec<Hazard>, BodyRuns)>>,
    // The path of the function whose own statements the walk is in, the walked one or a closure of it; empty in any
    // other nested definition, whose functions are no closures of the walked function.
    pub(super) path: String,
    pub(super) getattr: GetattrTable<'a>,
    // The targets of the walked function's stores under a test that the name is still empty.
    guarded: Vec<TextRange>,
}

// How a module `__getattr__` picks the modules it imports from a table of module names.
pub(super) struct GetattrTable<'a> {
    // The locals bound to a value a module table of module names holds.
    loading: FxHashMap<&'a str, TableRead<'a>>,
    // The parameter of a module `__getattr__`, which holds the name the hook is asked for.
    hook: Option<&'a str>,
    // The modules a module `__getattr__` imports only when asked for the name the table gives each under.
    pub(super) keyed: Vec<(&'a str, String)>,
    // The statement of a module `__getattr__` that keeps in the module's namespace what it then returns, with the
    // function it calls for the namespace.
    memo: Option<(&'a Stmt, &'a Expr)>,
}

// What the walked function is to Python, which calls some methods of a class itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    // `__init__` or `__post_init__`, which sets attributes on the instance construction built.
    Initializer,
    // `__new__`, which returns the instance.
    Constructor,
    // A `@classmethod`, whose receiver is the class.
    Class,
    // `__init_subclass__`, whose receiver is the subclass the class statement has just made.
    SubclassHook,
    Other,
}

impl Method {
    fn of(function: &ast::StmtFunctionDef, class: Option<&str>) -> Self {
        match function.name.as_str() {
            _ if class.is_none() => Self::Other,
            name if INITIALIZERS.contains(&name) => Self::Initializer,
            "__new__" => Self::Constructor,
            "__init_subclass__" => Self::SubclassHook,
            _ if has_decorator(&function.decorator_list, &["classmethod"]) => Self::Class,
            _ => Self::Other,
        }
    }
}

impl<'a, 'g> BodyWalk<'a, 'g> {
    pub(super) fn new(
        globals: &'g Globals<'a>,
        function: &'a ast::StmtFunctionDef,
        class: Option<&str>,
        typed: &'g [&'a str],
        module_path: Option<&'a [String]>,
    ) -> Self {
        let receiver = class.and_then(|_| receiver(function));
        let arguments = &function.parameters;
        let positional = arguments.posonlyargs.iter().chain(&arguments.args).skip(usize::from(receiver.is_some()));
        let positional = positional.enumerate().map(|(at, parameter)| (u16::try_from(at).ok(), parameter));
        let keyword = arguments.kwonlyargs.iter().map(|parameter| (None, parameter));
        let scope = Scope::of(parameter_names(&function.parameters), &function.body, module_path, globals.shadowed())
            .with_immutable(&function.parameters)
            .with_attribute_name(function, class.is_some());
        // The name Python passes an attribute hook is a `str` whoever reads the attribute, so it demands nothing.
        let parameters = positional
            .chain(keyword)
            .map(|(position, parameter)| {
                let name = parameter.name().as_str();
                let omissible = parameter.default().is_none_or(is_fresh);
                let annotated = parameter.annotation().is_some_and(is_immutable_annotation);
                (name, Strict { position, name: name.to_owned(), omissible, annotated, described: false })
            })
            .filter(|(name, parameter)| parameter.annotated || !scope.fresh.contains(name))
            .collect();
        let defaults = arguments
            .iter_non_variadic_params()
            .filter_map(|parameter| Some((parameter.name().as_str(), parameter.default()?)))
            .filter(|(_, default)| matches!(default, Expr::Name(_) | Expr::Attribute(_) | Expr::Subscript(_)))
            .collect();
        // A receiver the body rebinds, as `self = SHARED`, holds another object from there on.
        let receiver = receiver.filter(|name| !scope.ambiguous.contains(name));
        let hook = class.is_none().then(|| hook(function)).flatten().filter(|name| !scope.ambiguous.contains(name));
        Self {
            globals,
            scope,
            function: function.range(),
            top: function.range(),
            parameters,
            defaults,
            method: Method::of(function, class),
            class: class.map(str::to_owned),
            receiver,
            typed,
            stores_receiver: false,
            catching_warnings: false,
            // Raising `AttributeError` is how `__getattr__` says a name is missing: the read that ran it raises it.
            handlers: matches!(function.name.as_str(), "__getattr__" | "__getattribute__")
                .then(|| Handlers::catching(Callee::Imported("builtins.AttributeError".to_owned())))
                .unwrap_or_default(),
            hazards: Vec::new(),
            decorated: class.is_none().then(|| decorated(function, globals)).flatten(),
            undecorated: false,
            runs: BodyRuns::default(),
            closures: FxHashMap::default(),
            path: String::new(),
            getattr: GetattrTable {
                loading: FxHashMap::default(),
                hook,
                keyed: Vec::new(),
                memo: class.is_none().then(|| memo(function)).flatten(),
            },
            guarded: {
                let mut guarded = Vec::new();
                guarded_stores(&function.body, &[], &mut guarded);
                guarded
            },
        }
    }

    pub(super) fn run(&mut self, function: &'a ast::StmtFunctionDef) {
        for default in function.parameters.iter_non_variadic_params().filter_map(|parameter| parameter.default()) {
            self.visit_expr(default);
        }
        self.visit_body(&function.body);
    }

    fn found(&mut self, hazard: Hazard) {
        self.undecorated = true;
        self.decorated_found(hazard);
    }

    // A change to the decorated object, which the decorator form that sets attributes only on it leaves out.
    fn decorated_found(&mut self, hazard: Hazard) {
        if !self.hazards.contains(&hazard) {
            self.hazards.push(hazard);
        }
    }

    pub(super) fn applied(&self) -> Option<Applied> {
        let form = self.decorated?.form;
        (!self.hazards.is_empty() && !self.undecorated).then_some(form)
    }

    // The decorated object is the parameter of the decorating function's own body, never rebound: a nested function
    // may take a parameter of the same name, and a rebound one holds something else.
    fn is_decorated(&self, value: &Expr) -> bool {
        self.decorated.is_some_and(|Decorates { parameter, function, .. }| {
            function == self.function
                && !self.scope.ambiguous.contains(parameter)
                && value.as_name_expr().is_some_and(|name| name.id.as_str() == parameter)
        })
    }

    // What calling `func` runs: a callee to follow, `None` for a harmless call the body decides alone, or the hazard.
    fn callee(&self, func: &Expr) -> Result<Option<Callee>, Hazard> {
        if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = func {
            if let Some(class) = &self.class
                && is_super_call(value)
            {
                return Ok(Some(Callee::Member { class: class.clone(), name: attr.to_string(), bases_only: true }));
            }
            if is_display(value) {
                return Ok(None);
            }
        }
        // A method of what a function of the module returns, when every `return` of it builds the same class, is that
        // class's method, as `_event_key(...).listen()` runs `_EventKey.listen`.
        if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = func
            && let Expr::Call(ast::ExprCall { func: maker, .. }) = value.as_ref()
            && maker.as_name_expr().is_some_and(|name| !self.scope.is_local(name.id.as_str()))
            && !changes_its_receiver(attr)
        {
            let package = self.scope.module_path.and_then(<[String]>::first).map(String::as_str);
            if let Some(method) = self.globals.method_of_returned(maker, attr, package) {
                return Ok(Some(method));
            }
        }
        let Some(name) = UnqualifiedName::from_expr(func) else {
            return Err(match func {
                Expr::Attribute(ast::ExprAttribute { value, attr, .. }) if changes_its_receiver(attr) => {
                    Hazard::Mutates { mutated: self.mutated(value), call: true }
                }
                _ => Hazard::CallsUnknown,
            });
        };
        let segments = name.segments();
        let (first, rest) = segments.split_first().expect("a dotted name has a first segment");
        if let (Some(class), Some(receiver), [name]) = (&self.class, self.receiver, rest)
            && *first == receiver
        {
            return Ok(Some(Callee::Member { class: class.clone(), name: (*name).to_owned(), bases_only: false }));
        }
        // A classmethod's `cls(...)` builds the class, or a subclass whose initializers the index follows too.
        if let (Some(class), Some(receiver), []) = (&self.class, self.receiver, rest)
            && *first == receiver
            && self.method == Method::Class
        {
            return Ok(Some(Callee::Local(class.clone())));
        }
        if self.scope.nested.contains(first) && rest.is_empty() {
            return Ok(None);
        }
        if let Some(target) = self.scope.imported.get(first) {
            return Ok(Some(Callee::Imported(joined(target, rest))));
        }
        if self.scope.fresh.contains(first) && rest.len() == 1 {
            return Ok(None);
        }
        // A method known to change a builtin object changes the object the body did not create; any other method, and
        // calling a value, runs code the walk cannot tell.
        let unknown = match func {
            Expr::Attribute(ast::ExprAttribute { value, attr, .. }) if changes_its_receiver(attr) => {
                Hazard::Mutates { mutated: self.mutated(value), call: true }
            }
            _ => Hazard::CallsUnknown,
        };
        if self.scope.is_local(first) {
            return Err(unknown);
        }
        if self.reads_a_pure_literal(segments) {
            return Ok(None);
        }
        self.globals.callee(segments).or_else(|| self.globals.instance_method(segments)).map(Some).ok_or(unknown)
    }

    // A read-only method of a module literal of builtin values, as `VERSION.split`, or of a table of module names,
    // changes nothing and gives builtin values.
    fn reads_a_pure_literal(&self, segments: &[&str]) -> bool {
        matches!(segments, [variable, method]
            if !self.scope.binds(variable)
                && reads_only(method)
                && (self.globals.pure.binary_search(variable).is_ok() || self.globals.tables.contains_key(variable)))
    }

    // What a change to `object` is made to, by the name it starts from and the attributes read from there up to the
    // nearest item, as `REGISTRY.handlers` in `REGISTRY.handlers[key].name`; what a call returned is no name's.
    fn mutated(&self, object: &Expr) -> Mutated {
        self.mutated_at(object, 0)
    }

    // An augmented assignment to a local rebinds the local, and changes in place only what supports the operator so,
    // as a list, dict or set the module binds; a number or string another module holds stays as it was.
    fn augmented(&self, target: &Expr) -> Mutated {
        match (target, self.mutated(target)) {
            (Expr::Name(name), Mutated::Global(path)) if self.scope.is_local(name.id.as_str()) => {
                if self.globals.displays.binary_search(&path.as_str()).is_ok() {
                    Mutated::Global(path)
                } else {
                    Mutated::Other
                }
            }
            (Expr::Name(name), Mutated::Imported(_)) if self.scope.is_local(name.id.as_str()) => Mutated::Other,
            (_, mutated) => mutated,
        }
    }

    // `depth` counts the local aliases followed, which may bind each other in a cycle.
    fn mutated_at(&self, object: &Expr, depth: u8) -> Mutated {
        let (mut root, mut attributes) = (object, Vec::new());
        loop {
            match root {
                Expr::Attribute(ast::ExprAttribute { value, attr, .. }) => {
                    attributes.push(attr.as_str());
                    root = value;
                }
                // An element of a container, as `HANDLERS[key]` or `HANDLERS.get(key)` gives, is shared with it.
                Expr::Subscript(ast::ExprSubscript { value, .. }) => {
                    attributes.clear();
                    root = value;
                }
                Expr::Call(ast::ExprCall { func, .. })
                    if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = func.as_ref()
                        && attr == "get" =>
                {
                    attributes.clear();
                    root = value;
                }
                Expr::Named(ast::ExprNamed { value, .. }) => root = value,
                _ => break,
            }
        }
        attributes.reverse();
        let Some(name) = root.as_name_expr().map(|name| name.id.as_str()) else {
            return Mutated::Other;
        };
        // A local bound to a module's name, as `h = HANDLERS`, changes what that name holds.
        if self.scope.is_local(name) && !self.scope.parameters.contains(name) && depth < 3 {
            for held in self.scope.held(name) {
                // An attribute of an element the alias holds is the element's, which changes its container.
                let attributes = if gives_an_element(held) { &[][..] } else { &attributes[..] };
                match self.mutated_at(held, depth + 1) {
                    Mutated::Global(path) => return Mutated::Global(joined(&path, attributes)),
                    Mutated::Imported(path) => return Mutated::Imported(joined(&path, attributes)),
                    _ => {}
                }
            }
        }
        if self.is_decorated(root) {
            Mutated::Decorated(self.own_parameter(root))
        } else if self.is_receiver(root) {
            Mutated::Receiver { class: self.method == Method::Class }
        } else if let Some(Strict { position, name, .. }) = self.own_parameter(root) {
            // A default that names its own parameter, as `os=os`, reads the module's name, which the body's scope
            // hides.
            let default = self.defaults.get(name.as_str()).filter(|_| depth < 3);
            let default = match default.map(|default| self.mutated_at(default, depth + 1)) {
                Some(Mutated::Global(path)) => Some(Callee::Local(joined(&path, &attributes))),
                Some(Mutated::Imported(path)) => Some(Callee::Imported(joined(&path, &attributes))),
                _ => None,
            };
            Mutated::Parameter { position, name, default }
        } else if let Some(target) = self.scope.imported.get(name) {
            Mutated::Imported(joined(target, &attributes))
        } else if self.scope.is_local(name) || self.scope.nested.contains(name) {
            Mutated::Other
        } else if let Some(Global::Imported(target)) = self.globals.names.get(name) {
            Mutated::Imported(joined(target, &attributes))
        } else if self.globals.aliases.contains_key(name) {
            // A name two imports bind, or an import and an assignment, may hold another module.
            Mutated::Other
        } else {
            Mutated::Global(joined(name, &attributes))
        }
    }

    // Whether calling `func` calls the imported or builtin callable of the dotted name `name`.
    fn calls_imported(&self, func: &Expr, name: &str) -> bool {
        matches!(self.callee(func), Ok(Some(Callee::Imported(called))) if called == name)
    }

    fn is_receiver(&self, expr: &Expr) -> bool {
        expr.as_name_expr().is_some_and(|name| Some(name.id.as_str()) == self.receiver)
    }

    // A nested function's body runs only when it is called, which the walk counts as running it.
    fn nested_function(&mut self, function: &'a ast::StmtFunctionDef) {
        self.bind(function.name.as_str());
        self.decorators(&function.decorator_list);
        visit_function_header(self, function);
        let parameters = parameter_names(&function.parameters);
        let scope = Scope::of(parameters, &function.body, self.scope.module_path, self.globals.shadowed())
            .with_immutable(&function.parameters);
        // The function runs when called, outside the `try` that defines it.
        let handlers = std::mem::take(&mut self.handlers);
        let closure = format!("{}.<locals>.{}", self.path, function.name);
        let path = if self.closures.contains_key(&closure) { closure } else { String::new() };
        let path = std::mem::replace(&mut self.path, path);
        // A closure's hazard and what it runs are its own body's, which runs only when what returned it is called.
        let outer = (!self.path.is_empty()).then(|| {
            let undecorated = std::mem::take(&mut self.undecorated);
            (std::mem::take(&mut self.hazards), undecorated, std::mem::take(&mut self.runs))
        });
        self.nested(scope, function.range(), &function.body);
        if let Some((hazards, undecorated, runs)) = outer {
            let found = (std::mem::replace(&mut self.hazards, hazards), std::mem::replace(&mut self.runs, runs));
            self.undecorated = undecorated;
            self.closures.insert(self.path.clone(), Some(found));
        }
        self.path = path;
        self.handlers = handlers;
    }

    // A call no other arm of `visit_expr` claims: what it runs, what it passes on to be called, and how it uses its
    // arguments.
    fn call_expression(&mut self, call: &'a ast::ExprCall) {
        let ast::ExprCall { func, arguments, .. } = call;
        self.call(func);
        if let Expr::Attribute(ast::ExprAttribute { value: receiver, attr, .. }) = func.as_ref()
            && matches!(self.callee(func), Ok(None))
            && self.is_builtin_value(receiver)
        {
            for (argument, protocols) in builtin_method_forms(call, attr) {
                self.uses(argument, protocols);
            }
        }
        if let Some(name) = UnqualifiedName::from_expr(func)
            && let [_, method] = name.segments()
            && reads_only(method)
            && self.reads_a_pure_literal(name.segments())
        {
            // `str.startswith()` and `str.endswith()` compare their prefix, a string or a tuple of them, in C.
            let compared = usize::from(matches!(*method, "startswith" | "endswith"));
            self.literal_arguments(arguments, compared);
        }
        // A function or class passed as an argument may be called by what it is passed to, as `key=` is, unless that
        // is a listed callable that never calls what it is given, as `isinstance` or `len`.
        let passed = arguments.args.iter().chain(arguments.keywords.iter().map(|keyword| &keyword.value));
        let passed: Vec<Callee> = passed.filter_map(|argument| self.reference(argument)).collect();
        let callee = self.callee(func);
        let calls = !matches!(&callee, Ok(Some(Callee::Imported(name)))
            if harmless_callable(name).is_some_and(|flags| flags.calls == Calls::Never));
        if let Ok(Some(callee)) = callee {
            self.runs.calls.push((callee, self.arguments(arguments), passed.clone()));
        }
        if calls {
            self.runs.passed.extend(passed);
        }
    }
}

impl<'a> Visitor<'a> for BodyWalk<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if self.hazards.last().is_some_and(Hazard::settled) || self.memoizes(stmt) {
            return;
        }
        for (object, protocols) in statement_forms(stmt) {
            self.uses(object, protocols);
        }
        match stmt {
            // What `__new__` returns is the instance `__init__` then sets attributes on: an object the body did not
            // build, as a cached singleton, is shared.
            Stmt::Return(ast::StmtReturn { value: Some(value), .. })
                if self.method == Method::Constructor
                    && self.function == self.top
                    && !value.is_call_expr()
                    && !self.is_builtin_value(value) =>
            {
                self.found(Hazard::Mutates { mutated: self.mutated(value), call: false });
            }
            Stmt::Assign(ast::StmtAssign { targets, value, .. }) => {
                if let [target] = targets.as_slice() {
                    self.loads(target, value);
                }
                for target in targets {
                    self.store(target);
                }
            }
            Stmt::Delete(ast::StmtDelete { targets, .. }) => {
                for target in targets {
                    self.store(target);
                }
            }
            // An augmented assignment changes in place the object its target holds, for a type with the operator.
            Stmt::AugAssign(ast::StmtAugAssign { target, .. }) => {
                self.store(target);
                self.judged(target, Hazard::Mutates { mutated: self.augmented(target), call: false });
            }
            Stmt::AnnAssign(ast::StmtAnnAssign { target, value: Some(_), .. })
            | Stmt::For(ast::StmtFor { target, .. }) => self.store(target),
            Stmt::With(statement) => return self.with_statement(stmt, statement),
            Stmt::Raise(ast::StmtRaise { exc, .. }) => self.raise(exc.as_deref()),
            Stmt::Assert(_) => self.assertion(),
            Stmt::Try(statement) => return self.try_statement(statement),
            Stmt::FunctionDef(function) => return self.nested_function(function),
            Stmt::ClassDef(class) => {
                self.bind(class.name.as_str());
                self.decorators(&class.decorator_list);
                // A base's `__init_subclass__` and a metaclass, or any other class keyword, run when the class is
                // defined.
                if class.arguments.as_ref().is_some_and(|arguments| !arguments.is_empty()) {
                    self.found(Hazard::CallsUnknown);
                }
                visit_class_header(self, class);
                return self.nested(Scope::of_class(&class.body, self.scope.module_path), class.range(), &class.body);
            }
            Stmt::Import(ast::StmtImport { names, .. }) => {
                for alias in names {
                    self.bind(alias_root_binding(alias));
                }
            }
            Stmt::ImportFrom(ast::StmtImportFrom { names, .. }) => {
                for alias in names {
                    self.bind(alias_binding(alias));
                }
            }
            Stmt::TypeAlias(ast::StmtTypeAlias { name, .. }) => self.store(name),
            _ => {}
        }
        visitor::walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Call(call) if let Some((receiver, form)) = self.receiver_store(call) => {
                self.stores_receiver = true;
                self.used(receiver, &form);
            }
            Expr::Call(call) if let Some(object) = self.attribute_store(call) => self.stored_on(object),
            // What `functools.wraps(wrapped)` returns sets attributes on the function it is called with: the decorated
            // one, as setting them directly does, or one the body defines.
            Expr::Call(ast::ExprCall { func, arguments, .. }) if is_wraps(func, self.globals) => {
                match arguments.args.first() {
                    Some(wrapper) if self.is_decorated(wrapper) => {
                        let mutated = Mutated::Decorated(self.own_parameter(wrapper));
                        self.decorated_found(Hazard::Mutates { mutated, call: false });
                    }
                    Some(Expr::Name(wrapper)) if self.scope.nested.contains(wrapper.id.as_str()) => {}
                    Some(wrapper) => self.found(Hazard::Mutates { mutated: self.mutated(wrapper), call: true }),
                    None => self.found(Hazard::Mutates { mutated: Mutated::Other, call: true }),
                }
            }
            // `weakref.finalize(obj, ...)` arranges a call for when `obj` is collected: a change to the process for an
            // object that outlives the call, and that object's own bookkeeping for one the body made, the function a
            // decorator is handed or the instance an initializer sets up; what the call passes counts as a change to
            // it. The callback runs at collection, not now.
            Expr::Call(ast::ExprCall { func, arguments, .. }) if self.calls_imported(func, "weakref.finalize") => {
                match arguments.args.first().map(|object| self.mutated(object)) {
                    Some(Mutated::Global(_) | Mutated::Imported(_)) => self.call(func),
                    Some(Mutated::Receiver { .. }) if self.method == Method::Initializer => {}
                    Some(mutated @ (Mutated::Receiver { .. } | Mutated::Parameter { .. })) => {
                        self.found(Hazard::Mutates { mutated, call: false });
                    }
                    Some(Mutated::Decorated(_) | Mutated::Other) | None => {}
                }
            }
            Expr::Call(call) if let Some(modules) = self.module_attribute(call) => {
                let uses = modules.into_iter().map(|(_, module)| (Callee::Imported(module), false, Form::Read(None)));
                self.runs.uses.extend(uses);
            }
            Expr::Call(call) if let Some(modules) = self.imported_modules(call) => {
                for (key, module) in modules {
                    match key {
                        Some(key) => self.getattr.keyed.push((key, module)),
                        None => self.scope.modules.push(module),
                    }
                }
            }
            Expr::Call(call) => self.call_expression(call),
            Expr::Attribute(attribute) if attribute.ctx.is_load() => self.read(attribute),
            Expr::Named(ast::ExprNamed { target, value, .. }) => {
                self.loads(target, value);
                self.store(target);
            }
            _ => {}
        }
        let called = |func: &Expr| match self.callee(func) {
            Ok(Some(Callee::Imported(name))) => Some(name),
            _ => None,
        };
        let (forms, element_forms) = (expression_forms(expr, called), element_forms(expr, called));
        for (object, protocols) in forms {
            self.uses(object, protocols);
        }
        for (container, protocols) in element_forms {
            let elements = values::value(container, &BodyNames { walk: self, reading: Vec::new() }).elements();
            self.elements_use(container, elements, protocols);
        }
        visitor::walk_expr(self, expr);
    }

    fn visit_comprehension(&mut self, comprehension: &'a ast::Comprehension) {
        self.uses(&comprehension.iter, ITERATE);
        visitor::walk_comprehension(self, comprehension);
    }

    fn visit_except_handler(&mut self, handler: &'a ast::ExceptHandler) {
        let ast::ExceptHandler::ExceptHandler(handler_def) = handler;
        if let Some(name) = &handler_def.name {
            self.bind(name.as_str());
        }
        visitor::walk_except_handler(self, handler);
    }

    fn visit_pattern(&mut self, pattern: &'a ast::Pattern) {
        if let Some(name) = pattern_capture(pattern) {
            self.bind(name.as_str());
        }
        visitor::walk_pattern(self, pattern);
    }
}

impl<'a> BodyWalk<'a, '_> {
    fn nested(&mut self, scope: Scope<'a>, definition: TextRange, body: &'a [Stmt]) {
        // A nested definition that binds the receiver's name, as a parameter `self`, holds another object by it.
        let receiver = self.receiver.filter(|name| !scope.binds(name));
        let receiver = std::mem::replace(&mut self.receiver, receiver);
        let scope = scope.within(&self.scope);
        let enclosing = std::mem::replace(&mut self.scope, scope);
        let function = std::mem::replace(&mut self.function, definition);
        self.visit_body(body);
        self.function = function;
        self.receiver = receiver;
        let nested = std::mem::replace(&mut self.scope, enclosing);
        self.scope.modules.extend(nested.modules);
    }

    // A decorator named without a call is called with what it decorates; a called one is a call the walk sees.
    fn decorators(&mut self, decorators: &'a [ast::Decorator]) {
        for decorator in decorators.iter().map(|decorator| &decorator.expression) {
            if !decorator.is_call_expr() && !is_property_accessor(decorator) {
                self.call(decorator);
            }
        }
    }
}

impl BodyWalk<'_, '_> {
    // A parameter of the walked function itself that it never rebinds, which holds what the call passed.
    fn own_parameter(&self, value: &Expr) -> Option<Strict> {
        let name = value.as_name_expr()?.id.as_str();
        if self.function != self.top || self.scope.ambiguous.contains(name) {
            return None;
        }
        self.parameters.get(name).cloned()
    }

    // What a name of the module or another, or a builtin, names; none for a local or a function the body defines.
    fn reference(&self, expr: &Expr) -> Option<Callee> {
        let name = UnqualifiedName::from_expr(expr)?;
        let segments = name.segments();
        let (first, rest) = segments.split_first().expect("a dotted name has a first segment");
        if self.scope.is_local(first) || self.scope.nested.contains(first) {
            return None;
        }
        match self.scope.imported.get(first) {
            Some(target) => Some(Callee::Imported(joined(target, rest))),
            None => self.globals.named(segments),
        }
    }
}
