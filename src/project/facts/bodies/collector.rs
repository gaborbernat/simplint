use std::collections::BTreeSet;

use ruff_python_ast::helpers::map_subscript;
use ruff_python_ast::statement_visitor::StatementVisitor;
use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, Stmt};
use rustc_hash::{FxHashMap, FxHashSet};

use super::globals::{Global, Globals, ModuleNames, postpones_annotations};
use super::returns::{closures, decorated, direct, forwarded, returns, returns_closures};
use super::syntactic::{is_fresh, is_immutable_annotation};
use super::walk::{BodyRuns, BodyWalk};
use super::{Applied, Attribute, Binding, Bodies, Body, Call, Callee, Hazard, Returns, Use};
use crate::project::facts::harmless_table::{Calls, HARMLESS_METACLASSES, harmless_callable};
use crate::project::facts::values;
use crate::syntax::{
    ENUM_BASES, decorator_callee, is_property_accessor, is_property_decorator, last_segment, module_and_packages,
    module_statements, receiver, target_names,
};

// The methods constructing an instance calls, beside those of the class's bases.
const INITIALIZER_HOOKS: [&str; 5] =
    ["__attrs_post_init__", "__attrs_pre_init__", "__init__", "__new__", "__post_init__"];

// The methods of a metaclass that building a class runs beside its initializers: `__prepare__` makes the namespace and
// `mro` the lookup order.
const CREATION_HOOKS: [&str; 2] = ["__prepare__", "mro"];

// Decorators that give a class an `__init__` built from its fields.
const DATACLASS_DECORATORS: [&str; 9] = [
    "attr.attrs",
    "attr.define",
    "attr.frozen",
    "attr.mutable",
    "attr.s",
    "attrs.define",
    "attrs.frozen",
    "attrs.mutable",
    "dataclasses.dataclass",
];

// The arguments of a field that its class's generated `__init__` calls.
const FIELD_FACTORIES: [&str; 4] = ["converter", "default_factory", "factory", "validator"];

pub(super) fn collected<'a>(
    body: &'a [Stmt],
    aliases: &'a FxHashMap<&'a str, String>,
    module_path: Option<&'a [String]>,
    outline: bool,
) -> Bodies {
    let mut collector = Collector {
        globals: Globals::of(body, aliases),
        postponed: postpones_annotations(body),
        module_path,
        outline,
        callees: FxHashMap::default(),
        typed: FxHashMap::default(),
        found: Bodies::default(),
    };
    for stmt in module_statements(body) {
        collector.definition(stmt, None);
    }
    for stmt in module_statements(body) {
        collector.attached(stmt);
    }
    collector.bindings();
    collector.found
}

struct Collector<'a> {
    globals: Globals<'a>,
    // Whether `from __future__ import annotations` keeps the module's annotations as their source text.
    postponed: bool,
    module_path: Option<&'a [String]>,
    // Whether functions are only outlined, which `Body::outline` tells.
    outline: bool,
    callees: FxHashMap<Callee, u32>,
    // The instance attributes of each class, by its path, that hold a value of an immutable builtin type.
    typed: FxHashMap<String, Vec<&'a str>>,
    found: Bodies,
}

impl<'a> Collector<'a> {
    fn definition(&mut self, stmt: &'a Stmt, class: Option<&str>) {
        match stmt {
            Stmt::FunctionDef(function) => self.function(function, class),
            Stmt::ClassDef(class_def) => self.class(class_def, class),
            _ => {}
        }
    }

    // An attribute the module sets on its own class after the class body, as `Class.attr = Descriptor()`, which reading
    // it runs as one the body binds.
    fn attached(&mut self, stmt: &'a Stmt) {
        let Stmt::Assign(ast::StmtAssign { targets, value, .. }) = stmt else {
            return;
        };
        let ([Expr::Attribute(ast::ExprAttribute { value: owner, attr, .. })], Expr::Call(call)) =
            (targets.as_slice(), value.as_ref())
        else {
            return;
        };
        let Expr::Name(owner) = owner.as_ref() else {
            return;
        };
        if !matches!(self.globals.names.get(owner.id.as_str()), Some(Global::Class)) {
            return;
        }
        let (Some(class), Some(callee)) = (
            self.found.entries.iter().position(|entry| entry.path == owner.id.as_str()),
            self.globals.called(&call.func),
        ) else {
            return;
        };
        let callee = self.index(callee);
        self.found.entries[class].attributes.push(Attribute {
            name: attr.to_string(),
            callee,
            getter: None,
            setter: None,
        });
    }

    fn index(&mut self, callee: Callee) -> u32 {
        let next = u32::try_from(self.found.callees.len()).expect("a file calls fewer names than a u32 counts");
        *self.callees.entry(callee).or_insert_with_key(|callee| {
            self.found.callees.push(callee.clone());
            next
        })
    }

    // A body that changes state whatever its call passes keeps what it runs only for the decorator form that leaves the
    // change out; any other keeps it, as a change found there may decide the body's verdict.
    fn push(&mut self, path: String, hazards: Vec<Hazard>, runs: BodyRuns, property: bool, applied: Option<Applied>) {
        let BodyRuns { callees, imports, uses, passed, metaclass, strict, calls } =
            if hazards.iter().any(Hazard::settled) && applied.is_none() { BodyRuns::default() } else { runs };
        let callees = callees.into_iter().map(|callee| self.index(callee)).collect();
        let calls = calls
            .into_iter()
            .map(|(callee, arguments, references)| Call {
                callee: self.index(callee),
                arguments,
                references: references.into_iter().map(|reference| self.index(reference)).collect(),
            })
            .collect();
        // Importing a module loads each package that holds it first.
        let modules: BTreeSet<&str> = imports.iter().flat_map(|module| module_and_packages(module)).collect();
        let imports = modules.into_iter().map(|module| self.index(Callee::Imported(module.to_owned()))).collect();
        let uses =
            uses.into_iter().map(|(callee, held, form)| Use { callee: self.index(callee), held, form }).collect();
        let passed = passed.into_iter().map(|callee| self.index(callee)).collect();
        let metaclass = metaclass.map(|callee| self.index(callee));
        self.found.entries.push(Body {
            path,
            hazards,
            callees,
            imports,
            uses,
            passed,
            strict,
            calls,
            metaclass,
            attributes: Vec::new(),
            property,
            initializes: false,
            applied,
            returns: Returns::Unknown,
            closures: Vec::new(),
            forwards: None,
            decorates: Vec::new(),
            decorators: Vec::new(),
            outline: false,
            trusted: Vec::new(),
            key: None,
        });
    }

    fn bindings(&mut self) {
        let mut bound: Vec<(String, Binding)> = self
            .globals
            .names
            .iter()
            .filter_map(|(name, global)| match global {
                Global::Imported(target) => Some(((*name).to_owned(), Binding::Imported((*target).to_owned()))),
                Global::Defined | Global::Class | Global::Variable => None,
            })
            .collect();
        let scope = ModuleNames { names: &self.globals.names, literals: &self.globals.literals };
        let made: Vec<(&str, Callee, bool)> = self
            .globals
            .made
            .iter()
            // A partial of an unknown function stays a plain variable.
            .filter_map(|(name, callee, root)| match self.globals.partials.get(name) {
                Some(function) => Some((*name, function.clone()?, true)),
                None if self.globals.chains.contains(name) => match self.globals.called(callee)? {
                    Callee::Imported(callee) if chain_runs_nothing(&callee, *root, &scope) => {
                        Some((*name, Callee::Imported(callee), false))
                    }
                    _ => None,
                },
                None => Some((*name, self.globals.called(callee)?, false)),
            })
            .collect();
        for (name, callee, partial) in made {
            let callee = self.index(callee);
            bound.push((name.to_owned(), if partial { Binding::Partial(callee) } else { Binding::Made(callee) }));
        }
        let renamed: Vec<(&str, Callee)> =
            self.globals.renamed.iter().map(|(name, _, callee)| (*name, callee.clone())).collect();
        for (name, callee) in renamed {
            let callee = self.index(callee);
            bound.push((name.to_owned(), Binding::Alias(callee)));
        }
        bound.sort_by(|left, right| left.0.cmp(&right.0));
        self.found.bound = bound;
        self.found.literals.extend(self.globals.literals.iter().map(|name| (*name).to_owned()));
        self.found.literals.sort_unstable();
        self.found.pure.extend(self.globals.pure.iter().map(|name| (*name).to_owned()));
        self.found.pure.sort_unstable();
        self.found.attributed.extend(self.globals.rebinding.impure.iter().map(|name| (*name).to_owned()));
        self.found.attributed.sort_unstable();
        self.found.class_bound.sort_unstable();
    }

    // A class attribute every binding of the class body gives a literal or a display, by its dotted path, as an enum's
    // members; `auto()` gives an enum member a builtin value too.
    fn class_literals(&mut self, body: &'a [Stmt], class: &str) {
        let mut bindings: Vec<(&str, Option<&Expr>)> = Vec::new();
        for stmt in body {
            match stmt {
                Stmt::Assign(ast::StmtAssign { targets, value, .. }) => {
                    let single = if let [Expr::Name(_)] = targets.as_slice() { Some(&**value) } else { None };
                    bindings.extend(targets.iter().flat_map(target_names).map(|name| (name, single)));
                }
                Stmt::AnnAssign(ast::StmtAnnAssign { target, value, .. }) => {
                    bindings.extend(target_names(target).into_iter().map(|name| (name, value.as_deref())));
                }
                Stmt::AugAssign(ast::StmtAugAssign { target, .. }) => {
                    bindings.extend(target_names(target).into_iter().map(|name| (name, None)));
                }
                Stmt::FunctionDef(ast::StmtFunctionDef { name, .. })
                | Stmt::ClassDef(ast::StmtClassDef { name, .. }) => bindings.push((name.as_str(), None)),
                _ => {}
            }
        }
        let set: Vec<&str> =
            bindings.iter().map(|(name, _)| *name).filter(|name| self.globals.rebinding.sets(class, name)).collect();
        bindings.extend(set.into_iter().map(|name| (name, None)));
        let auto = |value: &Expr| {
            matches!(value, Expr::Call(call) if self.globals.called(&call.func)
                == Some(Callee::Imported("enum.auto".to_owned())))
        };
        // A pure attribute holds builtin values for the bindings after it, as `_names` does in `set(_names)`, which
        // the next round judges.
        let mut own: Vec<&str> = Vec::new();
        let judged = loop {
            let mut literals = [self.globals.literals.as_slice(), &own].concat();
            literals.sort_unstable();
            let scope = ModuleNames { names: &self.globals.names, literals: &literals };
            let mut judged: FxHashMap<&str, (bool, bool)> = FxHashMap::default();
            for (name, value) in &bindings {
                let literal = value
                    .is_some_and(|value| auto(value) || is_fresh(value) || values::value(value, &scope).is_built());
                let pure = value.is_some_and(|value| auto(value) || values::holds_frozen(value, &scope));
                let entry = judged.entry(name).or_insert((true, true));
                *entry = (entry.0 && literal, entry.1 && pure);
            }
            let mut pure: Vec<&str> = judged.iter().filter(|(_, (_, pure))| *pure).map(|(name, _)| *name).collect();
            pure.sort_unstable();
            if pure == own {
                break judged;
            }
            own = pure;
        };
        // Annotations bind the class's `__annotations__`: a dict of their source text when the module postpones them,
        // else what its `__annotate__` evaluates on the first read, which may run any code.
        if !judged.contains_key("__annotations__") && body.iter().any(Stmt::is_ann_assign_stmt) {
            let path = format!("{class}.__annotations__");
            if self.postponed {
                self.found.literals.push(path.clone());
                self.found.pure.push(path.clone());
            }
            self.found.class_bound.push(path);
        }
        for (name, (literal, pure)) in judged {
            self.found.class_bound.push(format!("{class}.{name}"));
            if literal {
                self.found.literals.push(format!("{class}.{name}"));
            }
            if literal && pure {
                self.found.pure.push(format!("{class}.{name}"));
            }
        }
    }

    fn function(&mut self, function: &'a ast::StmtFunctionDef, class: Option<&str>) {
        let property = function.decorator_list.iter().any(|decorator| is_property_decorator(&decorator.expression));
        let path = path(class, &function.name);
        // The inner function a decorator factory returns sets attributes on what it decorates, which the factory's own
        // walk follows.
        let factory = class.is_none().then(|| decorated(function, &self.globals)).flatten();
        let inner = factory.filter(|decorates| decorates.form == Applied::Factory).map(|decorates| decorates.function);
        let closures = closures(function, &path, inner, &self.globals);
        // A module's `__getattr__` is walked at once, as the variants its walk may add come first in both passes.
        if self.outline && path != "__getattr__" {
            self.outlined(path.clone(), property, &closures, &path);
            for (closure, _) in &closures {
                self.outlined(closure.clone(), false, &closures, closure);
            }
            return;
        }
        let typed = class.and_then(|class| self.typed.get(class)).map_or(&[][..], Vec::as_slice);
        let mut walk = BodyWalk::new(&self.globals, function, class, typed, self.module_path);
        walk.closures = closures.iter().map(|(closure, _)| (closure.clone(), None)).collect();
        walk.path.clone_from(&path);
        // A decorator's result replaces the function, so calling the function calls what the decorator returned.
        for decorator in function.decorator_list.iter().filter(|decorator| !is_property_accessor(&decorator.expression))
        {
            walk.call(decorator_callee(decorator));
        }
        walk.run(function);
        walk.runs.imports = std::mem::take(&mut walk.scope.modules);
        let applied = walk.applied();
        let initializes = walk.stores_receiver;
        let mut found = std::mem::take(&mut walk.closures);
        let keyed = std::mem::take(&mut walk.getattr.keyed);
        let trusted = self.globals.trusted(function);
        let first = self.found.entries.len();
        self.push(path.clone(), walk.hazards, walk.runs, property, applied);
        self.found.entries[first].initializes = initializes;
        self.finish(function, &closures, &path, &trusted);
        for (closure, defined) in &closures {
            // A closure the walk did not reach, after a hazard that stops it, runs unknown code.
            let (hazards, runs) =
                found.remove(closure).flatten().unwrap_or_else(|| (vec![Hazard::CallsUnknown], BodyRuns::default()));
            self.push(closure.clone(), hazards, runs, false, None);
            self.finish(defined, &closures, closure, &trusted);
        }
        self.push_variants(first, keyed);
    }

    // What the body just pushed for `defined` returns, forwards and decorates, and the module variables it trusts.
    fn finish(
        &mut self,
        defined: &ast::StmtFunctionDef,
        closures: &[(String, &ast::StmtFunctionDef)],
        path: &str,
        trusted: &[String],
    ) {
        let forwards = forwarded(defined, &self.globals).map(|callee| self.index(callee));
        let decorates = self.decorates(defined, closures, path);
        let entry = self.found.entries.last_mut().expect("the body was pushed");
        entry.trusted = trusted.to_vec();
        entry.forwards = forwards;
        entry.decorates = decorates;
        entry.closures = direct(closures, path);
        entry.returns = if returns_closures(defined, &entry.closures, &self.globals) {
            Returns::Closures
        } else {
            returns(defined, &self.globals)
        };
    }

    // A variant of the body at `first`, a module `__getattr__`, for each name its table gives a module under, which
    // imports that module too.
    fn push_variants(&mut self, first: usize, keyed: Vec<(&str, String)>) {
        for (key, module) in keyed {
            let mut variant = self.found.entries[first].clone();
            variant.key = Some(key.to_owned());
            let imports = module_and_packages(&module).map(|module| self.index(Callee::Imported(module.to_owned())));
            variant.imports.extend(imports);
            variant.imports.sort_unstable();
            variant.imports.dedup();
            self.found.entries.push(variant);
        }
    }

    // A callee the function calls anywhere but in a decorator of a closure it returns may have its result called.
    fn decorates(
        &mut self,
        function: &ast::StmtFunctionDef,
        closures: &[(String, &ast::StmtFunctionDef)],
        of: &str,
    ) -> Vec<u32> {
        struct Called<'g, 'a> {
            globals: &'g Globals<'a>,
            found: Vec<Callee>,
        }
        impl<'b> Visitor<'b> for Called<'_, '_> {
            fn visit_expr(&mut self, expr: &'b Expr) {
                if let Expr::Call(call) = expr {
                    self.found.extend(self.globals.called(&call.func));
                }
                visitor::walk_expr(self, expr);
            }
        }
        let returned = direct(closures, of);
        let decorating: Vec<Callee> = closures
            .iter()
            .filter(|(path, _)| returned.contains(path))
            .flat_map(|(_, defined)| &defined.decorator_list)
            .filter_map(|decorator| self.globals.called(&decorator.expression.as_call_expr()?.func))
            .collect();
        let mut called = Called { globals: &self.globals, found: Vec::new() };
        called.visit_body(&function.body);
        let only = |callee: &&Callee| {
            called.found.iter().filter(|found| found == callee).count()
                == decorating.iter().filter(|found| found == callee).count()
        };
        let mut indexes: Vec<u32> = decorating
            .iter()
            .filter(only)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .map(|callee| self.index(callee))
            .collect();
        indexes.sort_unstable();
        indexes.dedup();
        indexes
    }

    // A body as first collected, whose walk waits until a lazy import reaches it.
    fn outlined(&mut self, path: String, property: bool, closures: &[(String, &ast::StmtFunctionDef)], of: &str) {
        let closures = direct(closures, of);
        self.found.entries.push(Body {
            path,
            hazards: Vec::new(),
            callees: Vec::new(),
            imports: Vec::new(),
            uses: Vec::new(),
            passed: Vec::new(),
            strict: Vec::new(),
            calls: Vec::new(),
            metaclass: None,
            attributes: Vec::new(),
            property,
            initializes: false,
            applied: None,
            returns: Returns::Unknown,
            closures,
            forwards: None,
            decorates: Vec::new(),
            decorators: Vec::new(),
            outline: true,
            trusted: Vec::new(),
            key: None,
        });
    }

    // Calling a class runs its metaclass's `__call__`, its own and its bases' initializers, and whatever its
    // decorators put in its place. A dataclass-style decorator puts the class back with an `__init__` that calls only
    // the default factories, converters and validators of its fields.
    fn class(&mut self, class: &'a ast::StmtClassDef, outer: Option<&str>) {
        let path = path(outer, &class.name);
        let mut callees: Vec<Callee> = class
            .body
            .iter()
            .filter_map(Stmt::as_function_def_stmt)
            .filter(|method| {
                INITIALIZER_HOOKS.contains(&method.name.as_str()) || CREATION_HOOKS.contains(&method.name.as_str())
            })
            .map(|method| Callee::Local(format!("{path}.{}", method.name)))
            .collect();
        let decorators: Option<Vec<Callee>> =
            class.decorator_list.iter().map(|decorator| self.globals.called(decorator_callee(decorator))).collect();
        let (generated, decorators): (Vec<Callee>, Vec<Callee>) = decorators.into_iter().flatten().partition(
            |callee| matches!(callee, Callee::Imported(name) if DATACLASS_DECORATORS.contains(&name.as_str())),
        );
        let fields = if generated.is_empty() { Some(Vec::new()) } else { self.field_callees(&class.body) };
        let named: Option<Vec<Callee>> =
            class.bases().iter().map(|base| self.globals.called(map_subscript(base))).collect();
        let metaclass = class
            .arguments
            .as_ref()
            .and_then(|arguments| arguments.find_keyword("metaclass"))
            .map(|keyword| self.globals.called(&keyword.value));
        let unnamed = class.decorator_list.len() != generated.len() + decorators.len();
        let hazards =
            (unnamed || named.is_none() || fields.is_none() || metaclass.as_ref().is_some_and(Option::is_none))
                .then_some(Hazard::CallsUnknown)
                .into_iter()
                .collect();
        // A metaclass's base Python ships builds the class it is called for, which runs only that class's
        // `__init_subclass__` and `__set_name__` hooks, which subclassing reaches on its own.
        let named = named.into_iter().flatten().filter(|base| {
            !matches!(base, Callee::Imported(name) if HARMLESS_METACLASSES.binary_search(&name.as_str()).is_ok())
        });
        let decorated: Vec<u32> = decorators.iter().map(|decorator| self.index(decorator.clone())).collect();
        callees.extend(named.chain(decorators).chain(fields.into_iter().flatten()));
        let runs = BodyRuns { callees, metaclass: metaclass.flatten(), ..BodyRuns::default() };
        self.push(path.clone(), hazards, runs, false, None);
        let attributes = self.attributes(&class.body, &path);
        let entry = self.found.entries.last_mut().expect("the class was pushed");
        entry.attributes = attributes;
        entry.decorators = decorated;
        self.class_literals(&class.body, &path);
        let typed = self.typed_attributes(class);
        self.typed.insert(path.clone(), typed);
        let first = self.found.entries.len();
        for stmt in &class.body {
            self.definition(stmt, Some(&path));
        }
        // A method the class body also binds by assignment, as `go = other`, may hold anything by the time it is read.
        let assigned: FxHashSet<String> = class
            .body
            .iter()
            .flat_map(|stmt| match stmt {
                Stmt::Assign(ast::StmtAssign { targets, .. }) => targets.iter().flat_map(target_names).collect(),
                Stmt::AnnAssign(ast::StmtAnnAssign { target, value: Some(_), .. })
                | Stmt::AugAssign(ast::StmtAugAssign { target, .. }) => target_names(target),
                _ => Vec::new(),
            })
            .map(|name| format!("{path}.{name}"))
            .collect();
        for method in self.found.entries[first..].iter_mut().filter(|method| assigned.contains(&method.path)) {
            method.hazards = vec![Hazard::CallsUnknown];
        }
    }

    // The instance attributes that hold a value of an immutable builtin type, as an annotation of the class's contract
    // says, which a caller breaking it breaks: a field annotated so, an enum member's name, and an attribute every
    // method sets only from one of its parameters annotated so.
    fn typed_attributes(&self, class: &'a ast::StmtClassDef) -> Vec<&'a str> {
        let mut typed: Vec<&str> = class
            .body
            .iter()
            .filter_map(|stmt| match stmt {
                Stmt::AnnAssign(ast::StmtAnnAssign { target, annotation, .. })
                    if is_immutable_annotation(annotation) =>
                {
                    Some(target.as_name_expr()?.id.as_str())
                }
                _ => None,
            })
            .collect();
        let enumeration = class.bases().iter().any(|base| {
            matches!(self.globals.called(base), Some(Callee::Imported(name)) if ENUM_BASES.contains(&name.as_str()))
        });
        if enumeration {
            typed.extend(["name", "_name_"]);
        }
        let mut stores = ReceiverStores::default();
        for method in class.body.iter().filter_map(Stmt::as_function_def_stmt) {
            if let Some(receiver) = receiver(method) {
                stores.method(method, receiver);
            }
        }
        typed.extend(stores.kept.into_iter().filter(|(_, kept)| *kept).map(|(name, _)| name));
        // A method or property of the same name is what reading it gives.
        typed.retain(|name| {
            !class.body.iter().filter_map(Stmt::as_function_def_stmt).any(|method| method.name.as_str() == *name)
        });
        typed
    }

    fn attributes(&mut self, body: &[Stmt], class: &str) -> Vec<Attribute> {
        let methods: FxHashSet<&str> =
            body.iter().filter_map(Stmt::as_function_def_stmt).map(|method| method.name.as_str()).collect();
        let bound = body.iter().filter_map(|stmt| match stmt {
            Stmt::Assign(ast::StmtAssign { targets, value, .. }) => match (targets.as_slice(), value.as_ref()) {
                ([Expr::Name(name)], Expr::Call(call)) => Some((name, call)),
                _ => None,
            },
            Stmt::AnnAssign(ast::StmtAnnAssign { target, value: Some(value), .. }) => {
                match (target.as_ref(), value.as_ref()) {
                    (Expr::Name(name), Expr::Call(call)) => Some((name, call)),
                    _ => None,
                }
            }
            _ => None,
        });
        // `property(fget, fset)` takes its accessors by position or by keyword.
        let accessor = |call: &ast::ExprCall, position: usize, keyword: &str| {
            let passed = call
                .arguments
                .args
                .get(position)
                .or_else(|| call.arguments.find_keyword(keyword).map(|found| &found.value));
            passed.and_then(|accessor| match accessor {
                Expr::Name(accessor) if methods.contains(accessor.id.as_str()) => {
                    Some(Callee::Local(format!("{class}.{}", accessor.id)))
                }
                accessor => self.globals.called(accessor),
            })
        };
        let found: Vec<(String, Callee, Option<Callee>, Option<Callee>)> = bound
            .filter_map(|(name, call)| {
                let callee = self.globals.called(&call.func)?;
                Some((name.id.to_string(), callee, accessor(call, 0, "fget"), accessor(call, 1, "fset")))
            })
            .collect();
        found
            .into_iter()
            .map(|(name, callee, getter, setter)| Attribute {
                name,
                callee: self.index(callee),
                getter: getter.map(|getter| self.index(getter)),
                setter: setter.map(|setter| self.index(setter)),
            })
            .collect()
    }

    // What the fields' default factories, converters and validators name, as `field(default_factory=list)` or
    // `attrs.Factory(list)`; `None` when one is no name. A lambda that builds a display runs nothing else.
    fn field_callees(&self, body: &[Stmt]) -> Option<Vec<Callee>> {
        let values = body.iter().filter_map(|stmt| match stmt {
            Stmt::Assign(ast::StmtAssign { value, .. }) => Some(&**value),
            Stmt::AnnAssign(ast::StmtAnnAssign { value, .. }) => value.as_deref(),
            _ => None,
        });
        let mut callees = Vec::new();
        for call in values.filter_map(Expr::as_call_expr) {
            let keywords = call.arguments.keywords.iter();
            let factories = keywords
                .filter(|keyword| keyword.arg.as_ref().is_some_and(|arg| FIELD_FACTORIES.contains(&arg.as_str())))
                .map(|keyword| &keyword.value);
            let wrapped = call.arguments.args.first().filter(|_| last_segment(&call.func) == Some("Factory"));
            for factory in factories.chain(wrapped) {
                if !matches!(factory, Expr::Lambda(ast::ExprLambda { body, .. }) if is_fresh(body)) {
                    callees.push(self.globals.called(factory)?);
                }
            }
        }
        Some(callees)
    }
}

fn path(class: Option<&str>, name: &ast::Identifier) -> String {
    class.map_or_else(|| name.to_string(), |class| format!("{class}.{name}"))
}

// Whether a method chain ending in the listed callable `callee` runs nothing: a method down the chain may hand back
// what the root call was given, as `dict(a=E()).get("a")`, so the root call may be passed only the module's own values.
fn chain_runs_nothing(callee: &str, root: Option<&ast::ExprCall>, scope: &ModuleNames) -> bool {
    harmless_callable(callee).is_some_and(|flags| flags.calls == Calls::Never)
        && root.is_some_and(|root| {
            let keywords = root.arguments.keywords.iter().map(|keyword| &keyword.value);
            root.arguments.args.iter().chain(keywords).all(|passed| values::value(passed, scope).is_own())
        })
}

// The attributes a class's methods store on their receiver, each kept while every store is annotated with an immutable
// builtin type or gives a parameter annotated so that the method never rebinds.
#[derive(Default)]
struct ReceiverStores<'a> {
    receiver: &'a str,
    immutable: Vec<&'a str>,
    // A nested function's names are its own, so none of its stores gives a parameter of the method.
    nested: u32,
    kept: FxHashMap<&'a str, bool>,
    // The method's stores that give a parameter, by attribute, and the names the method rebinds anywhere, as in a loop
    // after the store.
    given: Vec<(&'a str, &'a str)>,
    rebound: FxHashSet<&'a str>,
}

impl<'a> ReceiverStores<'a> {
    fn method(&mut self, method: &'a ast::StmtFunctionDef, receiver: &'a str) {
        self.receiver = receiver;
        self.immutable = method
            .parameters
            .iter()
            .filter(|parameter| parameter.annotation().is_some_and(is_immutable_annotation))
            .map(|parameter| parameter.name().as_str())
            .collect();
        self.visit_body(&method.body);
        for (attribute, parameter) in std::mem::take(&mut self.given) {
            if self.rebound.contains(parameter) {
                self.kept.insert(attribute, false);
            }
        }
        self.rebound.clear();
    }

    fn stored(&mut self, target: &'a Expr, given: Option<&'a str>, kept: bool) {
        if self.nested == 0 {
            self.rebound.extend(target_names(target));
        }
        if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = target
            && value.as_name_expr().is_some_and(|name| name.id.as_str() == self.receiver)
        {
            let entry = self.kept.entry(attr.as_str()).or_insert(true);
            *entry = *entry && (kept || given.is_some());
            self.given.extend(given.map(|parameter| (attr.as_str(), parameter)));
        }
    }
}

impl<'a> StatementVisitor<'a> for ReceiverStores<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Assign(ast::StmtAssign { targets, value, .. }) => {
                let given = value
                    .as_name_expr()
                    .map(|name| name.id.as_str())
                    .filter(|name| self.nested == 0 && targets.len() == 1 && self.immutable.contains(name));
                for target in targets {
                    self.stored(target, given, false);
                }
            }
            Stmt::AnnAssign(ast::StmtAnnAssign { target, annotation, .. }) => {
                self.stored(target, None, is_immutable_annotation(annotation));
            }
            Stmt::AugAssign(ast::StmtAugAssign { target, .. }) => self.stored(target, None, false),
            Stmt::For(ast::StmtFor { target, body, orelse, .. }) => {
                self.stored(target, None, false);
                self.visit_body(body);
                self.visit_body(orelse);
            }
            Stmt::With(ast::StmtWith { items, body, .. }) => {
                for target in items.iter().filter_map(|item| item.optional_vars.as_deref()) {
                    self.stored(target, None, false);
                }
                self.visit_body(body);
            }
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => {
                self.nested += 1;
                ruff_python_ast::statement_visitor::walk_stmt(self, stmt);
                self.nested -= 1;
            }
            _ => ruff_python_ast::statement_visitor::walk_stmt(self, stmt),
        }
    }
}
