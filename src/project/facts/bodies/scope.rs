use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, Stmt};
use rustc_hash::{FxHashMap, FxHashSet};

use super::syntactic::{is_fresh, is_immutable_annotation};
use crate::syntax::{
    alias_binding, alias_root_binding, imported_module, last_segment, pattern_capture, target_names,
    visit_class_header, visit_function_header,
};

const ATTRIBUTE_HOOKS: [&str; 4] = ["__delattr__", "__getattr__", "__getattribute__", "__setattr__"];

// The names a function or class body binds, which its calls and stores tell apart from the module's.
#[derive(Default)]
pub(super) struct Scope<'a> {
    pub(super) parameters: FxHashSet<&'a str>,
    // Locals every assignment binds to a new object.
    pub(super) fresh: FxHashSet<&'a str>,
    // What each binding of a fresh local gives it.
    pub(super) bound: FxHashMap<&'a str, Vec<&'a Expr>>,
    // What each plain assignment gives a local that may hold a shared object, and the locals bound some other way too,
    // whose value the assignments do not tell.
    pub(super) assigned: FxHashMap<&'a str, Vec<&'a Expr>>,
    pub(super) opaque: FxHashSet<&'a str>,
    // The `*args` and `**kwargs` parameters, fresh, with whether each is the dict: a new tuple or dict each call
    // packs, whose elements are the caller's.
    pub(super) packed: FxHashMap<&'a str, bool>,
    // Locals only loops and comprehensions bind, with what each iterates: an element of it.
    pub(super) iterated: FxHashMap<&'a str, Vec<&'a Expr>>,
    // Locals some binding gives a value the function did not create.
    shared: FxHashSet<&'a str>,
    pub(super) nested: FxHashSet<&'a str>,
    pub(super) functions: FxHashMap<&'a str, &'a ast::StmtFunctionDef>,
    pub(super) imported: FxHashMap<&'a str, String>,
    // The modules the body's imports name, absolute.
    pub(super) modules: Vec<String>,
    // The names `global` and `nonlocal` declarations name, and of them those `global` names, which the module binds.
    pub(super) outer: FxHashSet<&'a str>,
    pub(super) globals: FxHashSet<&'a str>,
    // Names bound to different kinds of thing, or imported from different places: which binding a use sees depends on
    // the order the statements run in, so each is a local of unknown value.
    pub(super) ambiguous: FxHashSet<&'a str>,
    pub(super) module_path: Option<&'a [String]>,
    shadowed: Vec<&'static str>,
}

impl<'a> Scope<'a> {
    pub(super) fn of(
        parameters: FxHashSet<&'a str>,
        body: &'a [Stmt],
        module_path: Option<&'a [String]>,
        shadowed: Vec<&'static str>,
    ) -> Self {
        let mut scope = Self { parameters, module_path, shadowed, ..Self::default() };
        scope.visit_body(body);
        let assigned: FxHashSet<&str> = scope.fresh.union(&scope.shared).copied().collect();
        let iterated: FxHashSet<&str> = scope.iterated.keys().copied().collect();
        let kinds = [&scope.parameters, &assigned, &scope.nested, &iterated];
        let named = kinds.iter().flat_map(|kind| kind.iter()).chain(scope.imported.keys()).copied();
        let mut seen = FxHashSet::default();
        let twice: Vec<&str> = named.filter(|name| !seen.insert(*name)).collect();
        scope.ambiguous.extend(twice);
        for name in &scope.ambiguous {
            scope.nested.remove(name);
            scope.iterated.remove(name);
            scope.functions.remove(name);
            scope.imported.remove(name);
            if !scope.parameters.contains(name) {
                scope.shared.insert(name);
            }
        }
        let shared = std::mem::take(&mut scope.shared);
        scope.fresh.retain(|name| !shared.contains(name) && !scope.parameters.contains(name));
        scope.shared = shared;
        scope
    }

    // A parameter annotated with a builtin immutable type, which the body never rebinds, holds a value no form runs
    // project code on; a caller that breaks the annotation breaks the function's contract. A form on a walked
    // function's own parameter still makes it strict, so a call that passes a value the analysis can tell is judged by
    // it.
    pub(super) fn with_immutable(mut self, parameters: &'a ast::Parameters) -> Self {
        let immutable = parameters.iter().filter_map(|parameter| {
            let name = parameter.name().as_str();
            let kept = !self.shared.contains(name) && !self.ambiguous.contains(name);
            (kept && parameter.annotation().is_some_and(is_immutable_annotation)).then_some(name)
        });
        let immutable: Vec<&str> = immutable.collect();
        self.fresh.extend(immutable);
        let packed =
            [(&parameters.vararg, false), (&parameters.kwarg, true)].into_iter().filter_map(|(packed, dict)| {
                let name = packed.as_ref()?.name.as_str();
                (!self.shared.contains(name) && !self.ambiguous.contains(name)).then_some((name, dict))
            });
        let packed: Vec<(&str, bool)> = packed.collect();
        self.fresh.extend(packed.iter().map(|(name, _)| *name));
        self.packed.extend(packed);
        self
    }

    // Python passes the attribute hooks the name as a `str`: a module's `__getattr__` first, a class's after the
    // receiver.
    pub(super) fn with_attribute_name(mut self, function: &'a ast::StmtFunctionDef, method: bool) -> Self {
        if ATTRIBUTE_HOOKS.contains(&function.name.as_str()) {
            let positional = function.parameters.posonlyargs.iter().chain(&function.parameters.args);
            let name = positional.map(|parameter| parameter.name().as_str()).nth(usize::from(method));
            self.fresh.extend(name.filter(|name| !self.shared.contains(name) && !self.ambiguous.contains(name)));
        }
        self
    }

    // A class body's names are attributes the methods do not see, so none counts as the body's own fresh object.
    pub(super) fn of_class(body: &'a [Stmt], module_path: Option<&'a [String]>) -> Self {
        let mut scope = Self::of(FxHashSet::default(), body, module_path, Vec::new());
        scope.shared.extend(scope.fresh.drain());
        scope
    }

    // A call of a builtin constructor makes a new object only while its name means the builtin.
    fn is_fresh(&self, value: &Expr) -> bool {
        let rebound = |name: &str| self.shadowed.contains(&name) || self.binds(name);
        is_fresh(value)
            && !value
                .as_call_expr()
                .and_then(|call| call.func.as_name_expr())
                .is_some_and(|name| rebound(name.id.as_str()))
    }

    pub(super) fn binds(&self, name: &str) -> bool {
        self.is_local(name)
            || self.nested.contains(name)
            || self.imported.contains_key(name)
            || self.globals.contains(name)
    }

    // A nested body sees the enclosing function's names it does not bind itself or declare `global`; what the
    // enclosing function holds as a parameter it may call or change only as unknown code would.
    pub(super) fn within(mut self, enclosing: &Self) -> Self {
        let binds = |name: &&str| self.binds(name);
        let shared: Vec<&'a str> =
            enclosing.parameters.iter().chain(&enclosing.shared).copied().filter(|name| !binds(name)).collect();
        let fresh: Vec<&'a str> = enclosing.fresh.iter().copied().filter(|name| !binds(name)).collect();
        let packed: Vec<(&'a str, bool)> =
            enclosing.packed.iter().filter(|(name, _)| !binds(name)).map(|(name, dict)| (*name, *dict)).collect();
        let bound: Vec<(&'a str, Vec<&'a Expr>)> =
            enclosing.bound.iter().filter(|(name, _)| !binds(name)).map(|(name, held)| (*name, held.clone())).collect();
        let iterated: Vec<(&'a str, Vec<&'a Expr>)> = enclosing
            .iterated
            .iter()
            .filter(|(name, _)| !binds(name))
            .map(|(name, iterated)| (*name, iterated.clone()))
            .collect();
        let functions: Vec<(&'a str, &'a ast::StmtFunctionDef)> =
            enclosing.functions.iter().filter(|(name, _)| !binds(name)).map(|(name, def)| (*name, *def)).collect();
        let nested: Vec<&'a str> = enclosing.nested.iter().copied().filter(|name| !binds(name)).collect();
        let imported: Vec<(&'a str, String)> = enclosing
            .imported
            .iter()
            .filter(|(name, _)| !binds(name))
            .map(|(name, target)| (*name, target.clone()))
            .collect();
        self.shared.extend(shared);
        self.fresh.extend(fresh);
        self.packed.extend(packed);
        self.bound.extend(bound);
        self.iterated.extend(iterated);
        self.functions.extend(functions);
        self.nested.extend(nested);
        self.imported.extend(imported);
        self
    }

    fn import(&mut self, bound: &'a str, target: String) {
        if let Some(earlier) = self.imported.insert(bound, target)
            && earlier != self.imported[bound]
        {
            self.ambiguous.insert(bound);
        }
    }

    pub(super) fn is_local(&self, name: &str) -> bool {
        self.parameters.contains(name)
            || self.fresh.contains(name)
            || self.shared.contains(name)
            || self.iterated.contains_key(name)
    }

    // An `async for` takes its elements from `__anext__`, and a tuple target unpacks each, which the walk does not
    // follow, but for the key of a pair `items()` gives, which iterating the mapping gives too.
    fn iterate(&mut self, target: &'a Expr, iterated: &'a Expr, is_async: bool) {
        match target {
            Expr::Name(name) if !is_async => self.iterated.entry(name.id.as_str()).or_default().push(iterated),
            Expr::Tuple(ast::ExprTuple { elts, .. }) if !is_async => match (elts.as_slice(), items_of(iterated)) {
                ([Expr::Name(key), value], Some(mapping)) => {
                    self.iterated.entry(key.id.as_str()).or_default().push(mapping);
                    self.share(value);
                }
                _ => self.share(target),
            },
            target => self.share(target),
        }
    }

    // An unpacking of a display of as many elements binds each name to the element at its place; a `*` element may
    // spread to any number of places, which leaves the places unknown.
    fn assign(&mut self, target: &'a Expr, value: &'a Expr) {
        match (target, value) {
            (
                Expr::Tuple(ast::ExprTuple { elts: targets, .. }) | Expr::List(ast::ExprList { elts: targets, .. }),
                Expr::Tuple(ast::ExprTuple { elts: values, .. }) | Expr::List(ast::ExprList { elts: values, .. }),
            ) if !values.iter().any(Expr::is_starred_expr) => self.unpack(target, targets, values),
            (Expr::Name(name), value) if self.is_fresh(value) => {
                self.fresh.insert(name.id.as_str());
                self.bound.entry(name.id.as_str()).or_default().push(value);
            }
            (Expr::Name(name), value) => {
                self.shared.insert(name.id.as_str());
                self.assigned.entry(name.id.as_str()).or_default().push(value);
            }
            (target, _) => self.share(target),
        }
    }

    // The targets before a `*` one take the first values and those after it the last, while the starred one takes
    // what they leave, as a new list; without one, the lengths must agree.
    fn unpack(&mut self, target: &'a Expr, targets: &'a [Expr], values: &'a [Expr]) {
        let star = targets.iter().position(Expr::is_starred_expr);
        let fixed = targets.len() - usize::from(star.is_some());
        if values.len() < fixed || (star.is_none() && values.len() != fixed) {
            self.share(target);
            return;
        }
        for (target, value) in targets[..star.unwrap_or(fixed)].iter().zip(values) {
            self.assign(target, value);
        }
        if let Some(star) = star {
            for (target, value) in targets[star + 1..].iter().rev().zip(values.iter().rev()) {
                self.assign(target, value);
            }
            self.share(&targets[star]);
        }
    }

    fn share(&mut self, target: &'a Expr) {
        for name in target_names(target) {
            self.opaque.insert(name);
            self.shared.insert(name);
        }
    }

    // What a local may hold: what its plain assignments give, either branch of a conditional, and each element of a
    // display a loop takes it from.
    pub(super) fn held(&self, name: &str) -> Vec<&'a Expr> {
        let elements = self.iterated.get(name).into_iter().flatten().flat_map(|iterated| match iterated {
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => &elts[..],
            _ => &[],
        });
        self.assigned.get(name).into_iter().flatten().copied().chain(elements).flat_map(if_branches).collect()
    }
}

fn if_branches(expr: &Expr) -> Vec<&Expr> {
    match expr {
        Expr::If(ast::ExprIf { body, orelse, .. }) => {
            if_branches(body).into_iter().chain(if_branches(orelse)).collect()
        }
        _ => vec![expr],
    }
}

// The object `contextlib.nullcontext(value)` gives its `with` target.
fn nullcontext_value(context: &Expr) -> Option<&Expr> {
    let ast::ExprCall { func, arguments, .. } = context.as_call_expr()?;
    (last_segment(func) == Some("nullcontext")).then(|| arguments.args.first()).flatten()
}

// The mapping `mapping.items()` reads.
fn items_of(expr: &Expr) -> Option<&Expr> {
    let Expr::Call(ast::ExprCall { func, arguments, .. }) = expr else {
        return None;
    };
    match func.as_ref() {
        Expr::Attribute(ast::ExprAttribute { value, attr, .. }) if attr == "items" && arguments.is_empty() => {
            Some(value)
        }
        _ => None,
    }
}

pub(super) fn parameter_names(parameters: &ast::Parameters) -> FxHashSet<&str> {
    parameters.iter().map(|parameter| parameter.name().as_str()).collect()
}

impl<'a> Visitor<'a> for Scope<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            // A nested function or class binds its body's names in a scope of its own, which the walk reads when it
            // reaches the body; only what the statement evaluates belongs to this one.
            Stmt::FunctionDef(function) => {
                self.nested.insert(function.name.as_str());
                if function.decorator_list.is_empty() {
                    self.functions.insert(function.name.as_str(), function);
                }
                return visit_function_header(self, function);
            }
            Stmt::ClassDef(class) => {
                self.nested.insert(class.name.as_str());
                return visit_class_header(self, class);
            }
            Stmt::Assign(ast::StmtAssign { targets, value, .. }) => {
                for target in targets {
                    self.assign(target, value);
                }
            }
            Stmt::AnnAssign(ast::StmtAnnAssign { target, value: Some(value), .. }) => self.assign(target, value),
            Stmt::AugAssign(ast::StmtAugAssign { target, .. }) => self.opaque.extend(target_names(target)),
            Stmt::For(ast::StmtFor { target, iter, is_async, .. }) => self.iterate(target, iter, *is_async),
            Stmt::With(ast::StmtWith { items, .. }) => {
                for item in items {
                    match (item.optional_vars.as_deref(), nullcontext_value(&item.context_expr)) {
                        (Some(variable @ Expr::Name(_)), Some(value)) => self.assign(variable, value),
                        (Some(variable), _) => self.share(variable),
                        (None, _) => {}
                    }
                }
            }
            // A capture of the whole subject, as `case list() as handlers`, binds the subject itself.
            Stmt::Match(ast::StmtMatch { subject, cases, .. }) => {
                for case in cases {
                    if let ast::Pattern::MatchAs(ast::PatternMatchAs { name: Some(name), .. }) = &case.pattern {
                        self.shared.insert(name.as_str());
                        self.assigned.entry(name.as_str()).or_default().push(subject);
                    }
                }
            }
            Stmt::Global(ast::StmtGlobal { names, .. }) => {
                self.outer.extend(names.iter().map(ast::Identifier::as_str));
                self.globals.extend(names.iter().map(ast::Identifier::as_str));
            }
            Stmt::Nonlocal(ast::StmtNonlocal { names, .. }) => {
                self.outer.extend(names.iter().map(ast::Identifier::as_str));
            }
            Stmt::Import(ast::StmtImport { names, .. }) => {
                for alias in names {
                    let bound = alias_root_binding(alias);
                    let target = if alias.asname.is_some() { alias.name.as_str() } else { bound };
                    self.import(bound, target.to_owned());
                    self.modules.push(alias.name.to_string());
                }
            }
            // A relative import outside a package names no module, which leaves its names unknown.
            Stmt::ImportFrom(import) => {
                if let Some(module) = imported_module(self.module_path, import) {
                    for alias in import.names.iter().filter(|alias| alias.name.as_str() != "*") {
                        let name = format!("{module}.{}", alias.name);
                        self.import(alias_binding(alias), name.clone());
                        self.modules.push(name);
                    }
                    self.modules.push(module);
                }
            }
            _ => {}
        }
        visitor::walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Named(ast::ExprNamed { target, value, .. }) => {
                for name in target_names(target) {
                    self.shared.insert(name);
                    self.assigned.entry(name).or_default().push(value);
                }
            }
            Expr::Lambda(ast::ExprLambda { parameters: Some(parameters), .. }) => {
                self.opaque.extend(parameter_names(parameters));
                self.shared.extend(parameter_names(parameters));
            }
            _ => {}
        }
        visitor::walk_expr(self, expr);
    }

    fn visit_comprehension(&mut self, comprehension: &'a ast::Comprehension) {
        self.iterate(&comprehension.target, &comprehension.iter, comprehension.is_async);
        visitor::walk_comprehension(self, comprehension);
    }

    fn visit_except_handler(&mut self, handler: &'a ast::ExceptHandler) {
        let ast::ExceptHandler::ExceptHandler(handler_def) = handler;
        if let Some(name) = &handler_def.name {
            self.opaque.insert(name.as_str());
            self.shared.insert(name.as_str());
        }
        visitor::walk_except_handler(self, handler);
    }

    fn visit_pattern(&mut self, pattern: &'a ast::Pattern) {
        if let Some(name) = pattern_capture(pattern) {
            self.opaque.insert(name.as_str());
            self.shared.insert(name.as_str());
        }
        visitor::walk_pattern(self, pattern);
    }
}
