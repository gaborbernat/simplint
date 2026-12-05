use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, ExprContext, Stmt};
use rustc_hash::FxHashSet;

use crate::syntax::{
    NamespaceKey, ScopedWalk, holds_literals, is_name, is_namespace_call, leading_name, namespace_key, pattern_capture,
    target_names, visit_class_header, visit_function_header,
};

const NAMESPACE_READS: [&str; 6] = ["__contains__", "copy", "get", "items", "keys", "values"];

// The methods of the builtin containers that put their arguments in the object.
pub(super) const FILLING_METHODS: [&str; 9] =
    ["__setitem__", "add", "append", "appendleft", "extend", "extendleft", "insert", "setdefault", "update"];

// What code other than a module's own bindings may set: a module variable through a function's `global` statement, a
// write through `globals()`, or one through `vars()` and `locals()` with no argument at module level, where a computed
// key, a method that sets keys, or the dict passed on, as `exec(code, globals())` does, may set any; an attribute of a
// name, as `Cls.ATTR = ...`, `setattr(Cls, "ATTR", ...)` or `cls.ATTR = ...` in one of the class's classmethods.
#[derive(Default)]
pub(super) struct Rebinding<'a> {
    pub(super) names: FxHashSet<&'a str>,
    pub(super) any: bool,
    // Each name with an attribute set on it.
    pub(super) attributes: FxHashSet<(&'a str, &'a str)>,
    // The names `setattr` sets an attribute of under a computed name, which may be any.
    pub(super) objects: FxHashSet<&'a str>,
    // The names whose object code fills with something other than a literal of builtin values: an item store, a method
    // that adds to it, as `HANDLERS.setdefault(key, []).append(handler)`, or the name passed to a
    // function of the module, as `fill(HANDLERS)`; also through a module-level alias of it.
    pub(super) mutated: FxHashSet<&'a str>,
    // The names whose object gets an attribute set to something other than a literal of builtin values.
    pub(super) impure: FxHashSet<&'a str>,
    // The module-level `alias = name` bindings, whose filling fills `name`.
    aliases: Vec<(&'a str, &'a str)>,
    // The module's own functions, and each name passed to a function by its name, with the function.
    functions: FxHashSet<&'a str>,
    passed: Vec<(&'a str, &'a str)>,
    // The value the statement being visited stores, which a store of its targets writes.
    stored: Option<&'a Expr>,
    // The bodies of the functions, classes and lambdas the walk is in, whose `vars()` and `locals()` are not the
    // module's.
    scopes: u32,
    // The module-level class whose body the walk is in.
    class: Option<&'a str>,
    // The parameter of the classmethod the walk is in that holds its class, with the class.
    receiver: Option<(&'a str, &'a str)>,
    // The name the module's `__getattr__` the walk is in takes, which Python passes only when the module lacks it, so
    // a write under it binds no name the module binds.
    missing: Option<&'a str>,
}

impl<'a> Rebinding<'a> {
    pub(super) fn of(body: &'a [Stmt]) -> Self {
        let mut rebinding = Self::default();
        rebinding.visit_body(body);
        let passed = rebinding.passed.iter().filter(|(function, _)| rebinding.functions.contains(function));
        rebinding.mutated.extend(passed.map(|(_, name)| *name));
        while let Some(source) = rebinding
            .aliases
            .iter()
            .find(|(alias, source)| rebinding.mutated.contains(alias) && !rebinding.mutated.contains(source))
            .map(|(_, source)| *source)
        {
            rebinding.mutated.insert(source);
        }
        rebinding
    }

    pub(super) fn sets(&self, object: &str, attribute: &str) -> bool {
        self.objects.contains(object) || self.attributes.contains(&(object, attribute))
    }

    fn is_namespace(&self, expr: &Expr) -> bool {
        is_namespace_call(expr, self.scopes == 0, is_name)
    }

    // The name an attribute store sets on: the class a classmethod's receiver holds, else the name itself.
    fn object(&self, expr: &'a Expr) -> Option<&'a str> {
        let name = expr.as_name_expr()?.id.as_str();
        Some(self.receiver.filter(|(receiver, _)| *receiver == name).map_or(name, |(_, class)| class))
    }

    // A store into `container`, which fills the name it is reached through unless the statement stores literals, as
    // `HANDLERS` in `HANDLERS["a"].items[key] = value`.
    fn fill(&mut self, container: &'a Expr) {
        if let Some((_, root)) = leading_name(container)
            && !self.stored.is_some_and(holds_literals)
        {
            self.mutated.insert(root);
        }
    }

    // A method that adds its arguments to the object, or a function the module may define, which may fill a name
    // passed to it.
    fn fill_by_call(&mut self, func: &'a Expr, arguments: &'a ast::Arguments) {
        if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = func
            && FILLING_METHODS.contains(&attr.as_str())
            && let Some((_, root)) = leading_name(value)
            && !arguments.iter_source_order().all(|argument| holds_literals(argument.value()))
        {
            self.mutated.insert(root);
        }
        if let Expr::Name(function) = func {
            let names = arguments.iter_source_order().filter_map(|argument| argument.value().as_name_expr());
            self.passed.extend(names.map(|name| (function.id.as_str(), name.id.as_str())));
        }
    }
}

impl<'a> ScopedWalk<'a> for Rebinding<'a> {
    fn scopes(&mut self) -> &mut u32 {
        &mut self.scopes
    }
}

impl<'a> Visitor<'a> for Rebinding<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        self.stored = match stmt {
            Stmt::Assign(ast::StmtAssign { value, .. })
            | Stmt::AnnAssign(ast::StmtAnnAssign { value: Some(value), .. })
            | Stmt::AugAssign(ast::StmtAugAssign { value, .. }) => Some(value),
            _ => None,
        };
        if self.scopes == 0
            && let Stmt::Assign(ast::StmtAssign { targets, value, .. }) = stmt
            && let ([Expr::Name(alias)], Expr::Name(source)) = (&targets[..], &**value)
        {
            self.aliases.push((alias.id.as_str(), source.id.as_str()));
        }
        match stmt {
            Stmt::Global(ast::StmtGlobal { names, .. }) => {
                self.names.extend(names.iter().map(ast::Identifier::as_str));
            }
            Stmt::FunctionDef(function) => {
                let ast::StmtFunctionDef { name, parameters, body, decorator_list, .. } = function;
                if self.scopes == 0 {
                    self.functions.insert(name.as_str());
                }
                visit_function_header(self, function);
                let classmethod = matches!(name.as_str(), "__init_subclass__" | "__class_getitem__")
                    || decorator_list.iter().any(|decorator| {
                        decorator.expression.as_name_expr().is_some_and(|name| name.id.as_str() == "classmethod")
                    });
                let outer = self.receiver;
                let first = parameters.posonlyargs.iter().chain(&parameters.args).next();
                if let Some(class) = self.class.filter(|_| classmethod && self.scopes == 1)
                    && let Some(receiver) = first
                {
                    self.receiver = Some((receiver.parameter.name.as_str(), class));
                }
                let hook = self.scopes == 0 && name == "__getattr__";
                let missing = std::mem::replace(
                    &mut self.missing,
                    first.filter(|_| hook).map(|parameter| parameter.parameter.name.as_str()),
                );
                self.scoped_body(body);
                self.receiver = outer;
                self.missing = missing;
            }
            Stmt::ClassDef(class) => {
                visit_class_header(self, class);
                let outer = self.class;
                self.class = (self.scopes == 0).then_some(class.name.as_str());
                self.scoped_body(&class.body);
                self.class = outer;
            }
            // A loop and a `with` bind their targets in the module as an assignment does.
            Stmt::For(ast::StmtFor { target, .. }) if self.scopes == 0 => {
                self.names.extend(target_names(target));
                visitor::walk_stmt(self, stmt);
            }
            Stmt::With(ast::StmtWith { items, .. }) if self.scopes == 0 => {
                self.names.extend(items.iter().filter_map(|item| item.optional_vars.as_deref()).flat_map(target_names));
                visitor::walk_stmt(self, stmt);
            }
            _ => visitor::walk_stmt(self, stmt),
        }
    }

    fn visit_pattern(&mut self, pattern: &'a ast::Pattern) {
        if self.scopes == 0 {
            self.names.extend(pattern_capture(pattern).map(ast::Identifier::as_str));
        }
        visitor::walk_pattern(self, pattern);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Lambda(lambda) => return self.visit_lambda(lambda),
            _ if let Some(key) = namespace_key(expr, self.scopes == 0, is_name) => match key {
                NamespaceKey::Name(name) => _ = self.names.insert(name),
                NamespaceKey::Computed(key) => {
                    self.any |= key.as_name_expr().is_none_or(|key| self.missing != Some(key.id.as_str()));
                }
            },
            Expr::Subscript(ast::ExprSubscript { value, ctx: ExprContext::Store, .. }) => self.fill(value),
            // An assignment expression binds its name in the module, from a comprehension too.
            Expr::Named(ast::ExprNamed { target, .. }) if self.scopes == 0 => self.names.extend(target_names(target)),
            Expr::Attribute(ast::ExprAttribute {
                value,
                attr,
                ctx: ctx @ (ExprContext::Store | ExprContext::Del),
                ..
            }) => {
                if let Some(object) = self.object(value) {
                    self.attributes.insert((object, attr.as_str()));
                }
                // An attribute set on an object leaves it what its binding made, but its attributes hold anything.
                if *ctx == ExprContext::Store
                    && let Some((_, root)) = leading_name(value)
                    && !self.stored.is_some_and(holds_literals)
                {
                    self.impure.insert(root);
                }
            }
            // Unpacking the dict, as `f(**globals())`, passes a copy.
            Expr::Call(ast::ExprCall { func, arguments, .. }) => {
                self.fill_by_call(func, arguments);
                let named = arguments.keywords.iter().filter(|keyword| keyword.arg.is_some());
                self.any |= matches!(func.as_ref(), Expr::Attribute(ast::ExprAttribute { value, attr, .. })
                    if self.is_namespace(value) && !NAMESPACE_READS.contains(&attr.as_str()))
                    || arguments
                        .args
                        .iter()
                        .chain(named.map(|keyword| &keyword.value))
                        .any(|argument| self.is_namespace(argument));
                if func.as_name_expr().is_some_and(|name| matches!(name.id.as_str(), "setattr" | "delattr"))
                    && let [object, key, ..] = &*arguments.args
                    && let Some(object) = self.object(object)
                {
                    match key.as_string_literal_expr() {
                        Some(key) => _ = self.attributes.insert((object, key.value.to_str())),
                        None => _ = self.objects.insert(object),
                    }
                }
            }
            _ => {}
        }
        visitor::walk_expr(self, expr);
    }
}
