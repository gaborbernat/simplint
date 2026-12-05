// What the file's single scan gathers wherever it runs, not only at load: imports, `__subclasses__()` calls, `global`
// names and the names lazy imports bind.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ruff_python_ast::{self as ast, Expr, ExprContext, Stmt};
use ruff_text_size::Ranged;
use rustc_hash::FxHashMap;

use super::{LazyName, from_modules, imported_module};
use crate::project::facts::Parts;
use crate::project::facts::visitor::class_path;
use crate::project::receivers::module_name;
use crate::syntax::{alias_root_binding, is_lazy, module_and_packages, receiver, subclasses_receiver};

// Every import, `__subclasses__()` call and `global` declaration of the file, wherever it runs, which the file's scan
// gathers as it passes each statement and expression.
pub(in crate::project::facts) struct WholeFile<'a, 'v> {
    module_path: Option<&'v [String]>,
    // The module's imported names as they stand at its end, which the calls in its functions see.
    aliases: &'v FxHashMap<&'v str, String>,
    pub(super) module: String,
    pub(super) imports: BTreeSet<String>,
    deferrable: BTreeSet<String>,
    // Where each module is first imported: a lazy import before an eager one, one naming it before one loading it as a
    // package.
    imported_at: BTreeMap<String, (bool, bool, u32)>,
    parts: Parts,
    // Whether the file has a `lazy` import or assigns `__lazy_modules__`, without which it defers nothing.
    defers: bool,
    // Whether a module-level `if` without `elif` or `else` holds only imports, as one a `TYPE_CHECKING` test guards.
    guards: bool,
    pub(super) lazy_names: BTreeSet<LazyName>,
    walked: BTreeSet<(String, String)>,
    // The names bound to a class's `__subclasses__`, with the class, and the names the file calls.
    walkers: Vec<(&'a str, (String, String))>,
    called: Vec<&'a str>,
    pub(super) globals: Vec<&'a str>,
    place: Place<'a>,
    // The place of each enclosing class or function, restored when the walk leaves it.
    outer: Vec<Place<'a>>,
}

// Where in the file the walk is.
#[derive(Clone, Copy, Default)]
struct Place<'a> {
    nested: bool,
    // The module-level class whose body the walk is directly in.
    class: Option<&'a str>,
    // A method's class and first parameter, which names the class when it calls `__subclasses__()`.
    receiver: Option<(&'a str, &'a str)>,
}

impl<'a, 'v> WholeFile<'a, 'v> {
    // Only runs that ask for load effects gather them.
    pub(in crate::project::facts) fn for_parts(
        parts: Parts,
        path: &Path,
        module_path: Option<&'v [String]>,
        aliases: &'v FxHashMap<&'v str, String>,
    ) -> Option<Self> {
        parts.has(Parts::LOAD_EFFECTS).then(|| Self {
            module_path,
            aliases,
            module: module_name(module_path, path),
            imports: BTreeSet::new(),
            deferrable: BTreeSet::new(),
            imported_at: BTreeMap::new(),
            parts,
            defers: false,
            guards: false,
            lazy_names: BTreeSet::new(),
            walked: BTreeSet::new(),
            walkers: Vec::new(),
            called: Vec::new(),
            globals: Vec::new(),
            place: Place::default(),
            outer: Vec::new(),
        })
    }

    // Before a statement's children.
    pub(in crate::project::facts) fn open(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Import(ast::StmtImport { names, .. }) => {
                self.imported(stmt, names.iter().map(|alias| alias.name.to_string()).collect());
            }
            Stmt::ImportFrom(import) => self.imported(stmt, from_modules(self.module_path, import)),
            Stmt::Global(ast::StmtGlobal { names, .. }) => {
                self.globals.extend(names.iter().map(ast::Identifier::as_str));
            }
            Stmt::If(ast::StmtIf { body, elif_else_clauses, .. }) if !self.place.nested => {
                self.guards |= elif_else_clauses.is_empty()
                    && body.iter().all(|stmt| matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_)));
            }
            Stmt::Assign(ast::StmtAssign { targets, value, .. }) => {
                if let [Expr::Name(name)] = &targets[..]
                    && let Some(class) = self.subclasses_of(value).and_then(|class| self.walked_class(class))
                {
                    self.walkers.push((name.id.as_str(), class));
                }
            }
            Stmt::ClassDef(class) => {
                self.outer.push(self.place);
                self.place.class = (!self.place.nested).then_some(class.name.as_str());
                self.place.nested = true;
            }
            Stmt::FunctionDef(function) => {
                self.outer.push(self.place);
                if let Some(class) = self.place.class.take() {
                    self.place.receiver = receiver(function).map(|receiver| (class, receiver));
                }
                self.place.nested = true;
            }
            _ => {}
        }
    }

    // After a statement's children.
    pub(in crate::project::facts) fn close(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::ClassDef(_) | Stmt::FunctionDef(_) => {
                self.place = self.outer.pop().expect("each close follows its open");
            }
            _ => {}
        }
    }

    // Whether a rule of the run asks what the file's imports would defer: one that checks what a file defers, one that
    // reads every import, or one that reads the imports a module-level `if` guards.
    pub(super) fn asks(&self) -> bool {
        self.defers && self.parts.has(Parts::DEFERRED_IMPORTS)
            || self.parts.has(Parts::EVERY_IMPORT)
            || self.guards && self.parts.has(Parts::GUARDED_IMPORTS)
    }

    // The module-level imports whose load effects the run's rules read, with where each is first imported: those of a
    // file that asks, whose answers depend on all its imports, and those of a file that defers one, which name the
    // modules its lazy imports bind names from.
    pub(super) fn deferrable(&mut self) -> (Vec<String>, Vec<(String, u32)>) {
        if self.defers || self.asks() {
            (
                std::mem::take(&mut self.deferrable).into_iter().collect(),
                std::mem::take(&mut self.imported_at).into_iter().map(|(module, (.., at))| (module, at)).collect(),
            )
        } else {
            (Vec::new(), Vec::new())
        }
    }

    pub(in crate::project::facts) fn expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(ast::ExprName { id, ctx: ExprContext::Store, .. }) if !self.place.nested => {
                self.defers |= id.as_str() == "__lazy_modules__";
            }
            Expr::Call(ast::ExprCall { func, .. }) => match func.as_ref() {
                Expr::Name(name) => self.called.push(name.id.as_str()),
                func => {
                    let walked = self.subclasses_of(func).and_then(|class| self.walked_class(class));
                    self.walked.extend(walked);
                }
            },
            _ => {}
        }
    }

    // The class whose `__subclasses__` `expr` reads, as `cls.__subclasses__` or `getattr(cls, "__subclasses__")`.
    fn subclasses_of<'e>(&self, expr: &'e Expr) -> Option<&'e Expr> {
        subclasses_receiver(expr, |callee| {
            matches!(callee, Expr::Name(name) if name.id.as_str() == "getattr") && !self.aliases.contains_key("getattr")
        })
    }

    // The class `value` names as module and class name: the method's own class for its first parameter.
    fn walked_class(&self, value: &Expr) -> Option<(String, String)> {
        match (value, self.place.receiver) {
            (Expr::Name(name), Some((class, receiver))) if name.id.as_str() == receiver => {
                Some((self.module.clone(), class.to_owned()))
            }
            _ => class_path(value, self.aliases, &self.module),
        }
    }

    // The classes whose `__subclasses__()` the file calls, also through a name bound to the method, wherever the call
    // sits relative to the binding.
    pub(super) fn walked(&mut self) -> Vec<(String, String)> {
        let mut walked = std::mem::take(&mut self.walked);
        for name in &self.called {
            walked.extend(self.walkers.iter().filter(|(walker, _)| walker == name).map(|(_, class)| class.clone()));
        }
        walked.into_iter().collect()
    }

    fn imported(&mut self, stmt: &Stmt, modules: Vec<String>) {
        if !self.place.nested {
            self.defers |= is_lazy(stmt);
            // A lazy import of a module places it, since that is the import whose deferral counts, else an import
            // naming it, even after one that loads it only as a package of another.
            for module in &modules {
                let packages = std::iter::once(false).chain(std::iter::repeat(true));
                for (place, package) in module_and_packages(module).zip(packages) {
                    let at = (!is_lazy(stmt), package, stmt.start().to_u32());
                    self.imported_at
                        .entry(place.to_owned())
                        .and_modify(|first| *first = (*first).min(at))
                        .or_insert(at);
                }
            }
            self.deferrable.extend(modules.iter().cloned());
            if let Stmt::ImportFrom(import) = stmt
                && is_lazy(stmt)
                && let Some(module) = imported_module(self.module_path, import)
            {
                self.lazy_names.extend(import.names.iter().filter(|alias| alias.name.as_str() != "*").map(|alias| {
                    LazyName {
                        name: alias.asname.as_ref().unwrap_or(&alias.name).to_string(),
                        module: module.clone(),
                        member: alias.name.to_string(),
                    }
                }));
            }
            // `lazy import a.b` binds `a`, whose first read loads `a.b`; with `as c`, `c` is `a.b` itself.
            if let Stmt::Import(ast::StmtImport { names, .. }) = stmt
                && is_lazy(stmt)
            {
                self.lazy_names.extend(names.iter().map(|alias| LazyName {
                    name: alias_root_binding(alias).to_owned(),
                    module: alias.name.to_string(),
                    member: String::new(),
                }));
            }
        }
        self.imports.extend(modules);
    }
}
