use std::collections::BTreeSet;

use ruff_python_ast::name::UnqualifiedName;
use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, PythonVersion, Stmt};
use ruff_python_stdlib::builtins::is_python_builtin;
use rustc_hash::{FxHashMap, FxHashSet};

use super::Callee;
use super::syntactic::{
    FRESH_CONSTRUCTORS, binds_name, holds_builtin_values, is_container_display, is_fresh, returns_of, sole_assignment,
};
use crate::project::facts::harmless_table::{changes_its_receiver, harmless_callable};
use crate::project::facts::rebinding::Rebinding;
use crate::project::facts::runtime::{self, Constants, branches, clauses, never_runs};
use crate::project::facts::values::{self, Lookup, Value};
use crate::project::facts::visitor::qualified;
use crate::syntax::{alias_root_binding, import_aliases, is_stdlib_root, last_segment, target_names, top_level};

// The standard-library callables whose result a module variable may hold, with the type that result has: a function
// calls the variable's methods as that type's.
pub(in crate::project::facts) const MADE_TYPES: [(&str, &str); 2] =
    [("logging.getLogger", "logging.Logger"), ("re.compile", "re.Pattern")];

#[derive(Clone, Copy)]
pub(super) enum Global<'a> {
    Defined,
    Class,
    Imported(&'a str),
    // A module variable, which any caller may share.
    Variable,
}

// The module-level names a body may call, with what each is bound to at the end of the module, as functions run later.
pub(super) struct Globals<'a> {
    pub(super) names: FxHashMap<&'a str, Global<'a>>,
    // The names the module's imports bind, by what each binds, which `names` keeps only for a name one import binds.
    pub(super) aliases: &'a FxHashMap<&'a str, String>,
    // The variables bound once, to the result of a call or of subscripting a name, with the callee or the subscripted
    // name, and the call.
    pub(super) made: Vec<(&'a str, &'a Expr, Option<&'a ast::ExprCall>)>,
    // The variables of `made` bound to attributes and methods read through what the call returned, as
    // `ROOT = Path(__file__).resolve().parent`: what the call made only when the call is outside the run and calls
    // nothing.
    pub(super) chains: FxHashSet<&'a str>,
    // The variables bound once to `functools.partial(function, ...)`, with what calling `function` calls, `None` when
    // that is unknown.
    pub(super) partials: FxHashMap<&'a str, Option<Callee>>,
    // The variables bound once to a dotted name of a definition or an import, as `GETPID = os.getpid`, with the name's
    // segments and what calling it calls, sorted.
    pub(super) renamed: Vec<(&'a str, Vec<&'a str>, Callee)>,
    // The variables every binding gives a literal or a display, sorted.
    pub(super) literals: Vec<&'a str>,
    // The variables every binding gives a list, dict or set display or comprehension, which an augmented assignment
    // changes in place, sorted.
    pub(super) displays: Vec<&'a str>,
    // The literals that hold only builtin values, sorted.
    pub(super) pure: Vec<&'a str>,
    // The variables bound once, and never filled, to a dict of strings, or a read-only view of one, as a table of
    // module names, with its items.
    pub(super) tables: FxHashMap<&'a str, Vec<(&'a str, &'a str)>>,
    // The functions the module defines once and binds no other way, whose calls give what they return.
    pub(super) functions: FxHashMap<&'a str, &'a ast::StmtFunctionDef>,
    pub(super) rebinding: Rebinding<'a>,
}

// What the module's live statements bind, before its imports and rebindings join it.
#[derive(Default)]
struct Bound<'a> {
    names: FxHashMap<&'a str, Global<'a>>,
    // Each variable with the callee of its only binding, `None` once a binding is no call or a second one comes.
    values: FxHashMap<&'a str, Option<(&'a Expr, Option<&'a ast::ExprCall>)>>,
    // Each variable with its bindings' values, every one of which must be a literal, a display, a builtin value or a
    // type alias of more than a name, which typing builds.
    bindings: Vec<(&'a str, Option<&'a Expr>, bool)>,
    functions: Vec<&'a ast::StmtFunctionDef>,
    chains: FxHashSet<&'a str>,
    annotated: Vec<&'a str>,
}

impl<'a> Bound<'a> {
    fn of(live: &[&'a Stmt]) -> Self {
        let mut bound = Self::default();
        for &stmt in live {
            let (targets, value): (&[Expr], Option<&Expr>) = match stmt {
                Stmt::FunctionDef(function) => {
                    bound.names.insert(function.name.as_str(), Global::Defined);
                    bound.bindings.push((function.name.as_str(), None, false));
                    bound.functions.push(function);
                    continue;
                }
                Stmt::ClassDef(ast::StmtClassDef { name, .. }) => {
                    bound.names.insert(name.as_str(), Global::Class);
                    bound.bindings.push((name.as_str(), None, false));
                    continue;
                }
                // A `type` statement binds a `typing.TypeAliasType`, which evaluates its value only when read.
                Stmt::TypeAlias(ast::StmtTypeAlias { name, .. }) => {
                    for name in target_names(name) {
                        bound.names.insert(name, Global::Variable);
                        bound.bindings.push((name, None, true));
                    }
                    continue;
                }
                Stmt::Assign(ast::StmtAssign { targets, value, .. }) => (targets, Some(value)),
                Stmt::AnnAssign(ast::StmtAnnAssign { target, annotation, value, .. }) => {
                    if let (Expr::Name(name), Some(_)) = (target.as_ref(), value)
                        && holds_builtin_values(annotation)
                    {
                        bound.annotated.push(name.id.as_str());
                    }
                    (std::slice::from_ref(target), value.as_deref())
                }
                Stmt::AugAssign(ast::StmtAugAssign { target, .. }) => (std::slice::from_ref(target), None),
                _ => continue,
            };
            let made = made_by(targets, value, &mut bound.chains);
            let single = if let [Expr::Name(_)] = targets { value } else { None };
            let alias = matches!(stmt, Stmt::AnnAssign(ast::StmtAnnAssign { annotation, value: Some(value), .. })
                if last_segment(annotation) == Some("TypeAlias") && UnqualifiedName::from_expr(value).is_none());
            for name in targets.iter().flat_map(target_names) {
                bound.names.insert(name, Global::Variable);
                bound.values.entry(name).and_modify(|value| *value = None).or_insert(made);
                bound.bindings.push((name, single, alias));
            }
        }
        bound
    }
}

impl<'a> Globals<'a> {
    pub(super) fn of(body: &'a [Stmt], aliases: &'a FxHashMap<&'a str, String>) -> Self {
        let mut live = Vec::new();
        live_statements(body, &mut live);
        let Bound { mut names, mut values, mut bindings, functions, mut chains, annotated } = Bound::of(&live);
        bind_imports(&live, aliases, &mut names, &mut bindings);
        for (bound, chosen) in branch_imports(&bindings, aliases) {
            names.insert(bound, Global::Imported(chosen));
        }
        let rebinding = Rebinding::of(body);
        rebind(&rebinding, &names, &mut bindings, &mut values);
        // An operator on builtin containers, as `frozenset(...) | {...}`, gives a new one.
        let literals = every_binding(&names, &bindings, |value, scope| {
            is_fresh(value)
                || match values::value(value, scope) {
                    Value::Builtin => true,
                    built => value.is_bin_op_expr() && built.is_built(),
                }
        });
        let displays = every_binding(&names, &bindings, |value, _| is_container_display(value));
        let single = bound_once(&bindings);
        let pure = pure_literals(&names, &bindings, annotated, &single, &rebinding);
        let tables = module_tables(&bindings, &single, &rebinding, aliases);
        let once = |name: &str| single.contains(name);
        let mut made: Vec<(&str, &Expr, Option<&ast::ExprCall>)> = values
            .into_iter()
            .filter(|(name, _)| !aliases.contains_key(name))
            .filter_map(|(name, made)| made.map(|(callee, call)| (name, callee, call)))
            .collect();
        made.sort_by_key(|(name, ..)| *name);
        built_through_hooks(&mut made, &chains, &live, once);
        chains.retain(|name| made.binary_search_by_key(name, |(made, ..)| *made).is_ok());
        let functions = functions
            .into_iter()
            .filter(|function| function.decorator_list.is_empty() && once(function.name.as_str()))
            .map(|function| (function.name.as_str(), function))
            .collect();
        let (partials, renamed) = (FxHashMap::default(), Vec::new());
        let mut globals = Self {
            names,
            aliases,
            made,
            chains,
            partials,
            renamed,
            literals,
            displays,
            pure,
            tables,
            functions,
            rebinding,
        };
        globals.renamed = globals.renamings(&bindings);
        globals.with_partials()
    }

    // A partial of a partial resolves a round after the one it holds.
    fn with_partials(mut self) -> Self {
        loop {
            let partials: FxHashMap<&str, Option<Callee>> = self
                .made
                .iter()
                .filter(|(name, ..)| !self.chains.contains(name))
                .filter_map(|(name, _, call)| Some((*name, (*call)?)))
                .filter(|(_, call)| self.is_partial(call))
                .map(|(name, call)| (name, call.arguments.args.first().and_then(|function| self.called(function))))
                .collect();
            if partials == self.partials {
                return self;
            }
            self.partials = partials;
        }
    }

    // Found before any is known, so an alias of an alias stays a variable. A builtin's attributes, as
    // `object.__setattr__`, are beyond any stub, so their aliases stay variables too. A capitalized name of another
    // module, as `LABEL = _impl.LABEL`, is also an import alias of the same name, which binds it no second time.
    fn renamings(&self, bindings: &[(&'a str, Option<&'a Expr>, bool)]) -> Vec<(&'a str, Vec<&'a str>, Callee)> {
        let mut renamed: Vec<(&str, Vec<&str>, Callee)> = bindings
            .iter()
            .filter(|(name, ..)| matches!(self.names.get(name), Some(Global::Variable)))
            .filter_map(|(name, value, _)| Some((*name, UnqualifiedName::from_expr((*value)?)?.segments().to_vec())))
            .filter(|(_, segments)| self.names.contains_key(segments[0]))
            .filter_map(|(name, segments)| Some((name, segments.clone(), self.callee(&segments)?)))
            .filter(|(name, _, callee)| {
                let imported = self.aliases.get(name).map(|path| Callee::Imported(path.clone()));
                let own = match imported {
                    Some(imported) if imported == *callee => 1,
                    Some(_) => return false,
                    None => 0,
                };
                bindings.iter().filter(|(bound, ..)| bound == name).count() == 1 + own
            })
            .collect();
        renamed.sort_by_key(|(name, ..)| *name);
        renamed
    }

    // The builtin constructors a module-level binding replaces, whose calls give what that binding returns.
    pub(super) fn shadowed(&self) -> Vec<&'static str> {
        FRESH_CONSTRUCTORS.into_iter().filter(|name| self.names.contains_key(name)).collect()
    }

    fn is_partial(&self, call: &ast::ExprCall) -> bool {
        self.called(&call.func) == Some(Callee::Imported("functools.partial".to_owned()))
    }

    // What calling the name `expr` runs, which module-level names resolve; `None` when it is no name or a variable.
    pub(super) fn called(&self, expr: &Expr) -> Option<Callee> {
        self.callee(UnqualifiedName::from_expr(expr)?.segments())
    }

    // The callee a dotted name starting at a module-level or builtin name calls; `None` for a module variable.
    pub(super) fn callee(&self, segments: &[&str]) -> Option<Callee> {
        let (first, rest) = segments.split_first().expect("a dotted name has a first segment");
        if let (Some(function), []) = (self.partials.get(first), rest) {
            return function.clone();
        }
        // Another name for a definition or an import calls what that name does.
        if let Ok(at) = self.renamed.binary_search_by_key(first, |(name, ..)| *name) {
            let segments: Vec<&str> = self.renamed[at].1.iter().chain(rest).copied().collect();
            return self.callee(&segments);
        }
        match self.names.get(first) {
            Some(Global::Defined | Global::Class) => Some(Callee::Local(segments.join("."))),
            Some(Global::Imported(target)) => Some(Callee::Imported(joined(target, rest))),
            Some(Global::Variable) if !rest.is_empty() => {
                self.made_type(first).map(|made| Callee::Imported(joined(made, rest)))
            }
            Some(Global::Variable) => None,
            None => Some(Callee::Imported(joined(&format!("builtins.{first}"), rest))),
        }
    }

    // The standard-library type of what a variable's only binding made, whose methods the variable's are.
    fn made_type(&self, variable: &str) -> Option<&'static str> {
        let found = self
            .made
            .binary_search_by_key(&variable, |(name, ..)| *name)
            .ok()
            .filter(|_| !self.chains.contains(variable))?;
        let Some(Callee::Imported(callee)) = self.called(self.made[found].1) else {
            return None;
        };
        MADE_TYPES.iter().find(|(made, _)| *made == callee).map(|(_, made)| *made)
    }

    // The variables `function` reads, its locals of the same name included, whose value the module's bindings tell.
    pub(super) fn trusted(&self, function: &'a ast::StmtFunctionDef) -> Vec<String> {
        let mut loads = Loads::default();
        loads.visit_body(&function.body);
        loads
            .0
            .into_iter()
            .filter(|name| {
                self.literals.binary_search(name).is_ok()
                    || self.made.binary_search_by_key(name, |(made, ..)| *made).is_ok()
            })
            .map(str::to_owned)
            .collect()
    }

    // A method of a variable bound once to an instance of a class of the module or what an imported name made, which
    // the index follows to the method of the class the call builds; a method known to change a builtin object is left
    // to the hazard it is, and what a function of the module returned is not followed.
    pub(super) fn instance_method(&self, segments: &[&str]) -> Option<Callee> {
        let [variable, method] = segments else {
            return None;
        };
        let found = self.made.binary_search_by_key(variable, |(made, ..)| *made).ok()?;
        let builds = match self.called(self.made[found].1)? {
            Callee::Local(path) => matches!(self.names.get(path.as_str()), Some(Global::Class)),
            callee => matches!(callee, Callee::Imported(name) if !name.starts_with("builtins.")),
        };
        (builds && !changes_its_receiver(method) && !self.chains.contains(variable))
            .then(|| Callee::Local(segments.join(".")))
    }

    // The method `method` of the class every `return` of the module's function `maker` builds: one the module defines,
    // or an imported name of the module's own top-level package, which the index resolves to its class.
    pub(super) fn method_of_returned(&self, maker: &Expr, method: &str, package: Option<&str>) -> Option<Callee> {
        let Some(Callee::Local(name)) = self.called(maker) else {
            return None;
        };
        let function = self.functions.get(name.as_str())?;
        let mut built = returns_of(function).into_iter().map(|statement| match statement.value.as_deref() {
            Some(Expr::Call(call)) => self.called(&call.func),
            _ => None,
        });
        let first = built.next()??;
        if !built.all(|other| other.as_ref() == Some(&first)) {
            return None;
        }
        match first {
            Callee::Local(class) if matches!(self.names.get(class.as_str()), Some(Global::Class)) => {
                Some(Callee::Local(format!("{class}.{method}")))
            }
            Callee::Imported(class) if package.is_some_and(|package| class.split('.').next() == Some(package)) => {
                Some(Callee::Imported(format!("{class}.{method}")))
            }
            _ => None,
        }
    }

    // What a dotted name starting at a module-level or builtin name names, a module variable included.
    pub(super) fn named(&self, segments: &[&str]) -> Option<Callee> {
        match self.names.get(segments[0]) {
            Some(Global::Variable) => Some(Callee::Local(segments.join("."))),
            _ => self.callee(segments),
        }
    }
}

// A variable code other than its module-level bindings sets gets one more binding, of a value nothing tells, which
// leaves it neither a literal nor what a call made.
fn rebind<'a>(
    rebinding: &Rebinding<'a>,
    names: &FxHashMap<&'a str, Global<'a>>,
    bindings: &mut Vec<(&'a str, Option<&'a Expr>, bool)>,
    values: &mut FxHashMap<&'a str, Option<(&'a Expr, Option<&'a ast::ExprCall>)>>,
) {
    for name in names.keys().copied().filter(|name| rebinding.any || rebinding.names.contains(name)) {
        bindings.push((name, None, false));
        values.insert(name, None);
    }
    // What a builtin constructor made, as `set()`, holds what filling it put in, which its callee does not tell.
    for name in names.keys().copied().filter(|name| rebinding.mutated.contains(name)) {
        values.insert(name, None);
    }
}

// The names a body loads, sorted.
#[derive(Default)]
struct Loads<'a>(BTreeSet<&'a str>);

impl<'a> Visitor<'a> for Loads<'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Name(ast::ExprName { id, ctx: ast::ExprContext::Load, .. }) = expr {
            self.0.insert(id.as_str());
        }
        visitor::walk_expr(self, expr);
    }
}

// The callee whose result a binding of one name holds, and the call when it is one; a chain of calls, as
// `re.compile("a").match`, adds the name to `chains`. Subscripting a name, as `Types = Union[int, str]`, returns what
// its `__getitem__` or `__class_getitem__` does.
fn made_by<'a>(
    targets: &'a [Expr],
    value: Option<&'a Expr>,
    chains: &mut FxHashSet<&'a str>,
) -> Option<(&'a Expr, Option<&'a ast::ExprCall>)> {
    match (targets, value) {
        // `C.__new__(C)` and `object.__new__(C)` make an instance of `C` without running its initializer, and
        // `C.__new__(*classes)` one of a subclass of `C`.
        ([Expr::Name(_)], Some(Expr::Call(call)))
            if let Expr::Attribute(ast::ExprAttribute { value: receiver, attr, .. }) = &*call.func
                && attr.as_str() == "__new__"
                && UnqualifiedName::from_expr(receiver).is_some() =>
        {
            let class = call.arguments.args.first().filter(|first| UnqualifiedName::from_expr(first).is_some());
            Some((class.unwrap_or(receiver), None))
        }
        ([Expr::Name(_)], Some(Expr::Call(call))) if UnqualifiedName::from_expr(&call.func).is_some() => {
            Some((&*call.func, Some(call)))
        }
        ([Expr::Name(name)], Some(chain @ (Expr::Call(_) | Expr::Attribute(_)))) => chain_root(chain).map(|root| {
            chains.insert(name.id.as_str());
            (&*root.func, Some(root))
        }),
        ([Expr::Name(_)], Some(Expr::Subscript(ast::ExprSubscript { value: subscripted, .. })))
            if UnqualifiedName::from_expr(subscripted).is_some() =>
        {
            Some((&**subscripted, None))
        }
        _ => None,
    }
}

// The variables `judge` passes every binding of, sorted: a `type` statement always passes, a `TypeAlias` passes when
// its value is a type expression of builtins, the typing modules and the classes they hold, and a value built from
// variables that pass, as `MB = KB * KB`, passes a round after they do.
fn every_binding<'a>(
    names: &FxHashMap<&'a str, Global<'a>>,
    bindings: &[(&'a str, Option<&Expr>, bool)],
    judge: impl Fn(&Expr, &ModuleNames) -> bool,
) -> Vec<&'a str> {
    let mut chosen: Vec<&str> = Vec::new();
    loop {
        let scope = ModuleNames { names, literals: &chosen };
        let mut every: FxHashMap<&str, bool> = FxHashMap::default();
        for (name, value, alias) in bindings {
            let passes = if *alias {
                value.is_none_or(|value| is_type_expression(value, names, false))
            } else {
                value.is_some_and(|value| judge(value, &scope))
            };
            every.entry(name).and_modify(|every| *every &= passes).or_insert(passes);
        }
        let mut found: Vec<&str> = every.into_iter().filter_map(|(name, passes)| passes.then_some(name)).collect();
        found.sort_unstable();
        if found == chosen {
            return chosen;
        }
        chosen = found;
    }
}

fn pure_literals<'a>(
    names: &FxHashMap<&'a str, Global<'a>>,
    bindings: &[(&'a str, Option<&Expr>, bool)],
    annotated: Vec<&'a str>,
    once: &FxHashSet<&str>,
    rebinding: &Rebinding,
) -> Vec<&'a str> {
    let mut pure = every_binding(names, bindings, |value, scope| values::holds_frozen(value, scope));
    // A variable bound once and annotated as a builtin container of builtin values holds one, as annotations are
    // trusted.
    pure.extend(annotated.into_iter().filter(|name| once.contains(name)));
    pure.sort_unstable();
    pure.dedup();
    // A filled object stays the builtin its binding made, but holds what the filling put in it.
    pure.retain(|name| !rebinding.mutated.contains(name) && !rebinding.impure.contains(name));
    pure
}

fn module_tables<'a>(
    bindings: &[(&'a str, Option<&'a Expr>, bool)],
    once: &FxHashSet<&str>,
    rebinding: &Rebinding,
    aliases: &FxHashMap<&str, String>,
) -> FxHashMap<&'a str, Vec<(&'a str, &'a str)>> {
    bindings
        .iter()
        .filter(|(name, ..)| once.contains(name) && !rebinding.mutated.contains(name))
        .filter_map(|(name, value, _)| Some((*name, string_items(value.as_ref()?, aliases)?)))
        .collect()
}

fn bound_once<'a>(bindings: &[(&'a str, Option<&Expr>, bool)]) -> FxHashSet<&'a str> {
    let mut counts: FxHashMap<&str, usize> = FxHashMap::default();
    for (name, ..) in bindings {
        *counts.entry(name).or_default() += 1;
    }
    counts.into_iter().filter_map(|(name, count)| (count == 1).then_some(name)).collect()
}

// The items of a dict display of strings, or of a read-only view of one.
fn string_items<'a>(value: &'a Expr, aliases: &FxHashMap<&str, String>) -> Option<Vec<(&'a str, &'a str)>> {
    let value = match value {
        Expr::Call(ast::ExprCall { func, arguments, .. })
            if UnqualifiedName::from_expr(func).and_then(|name| qualified(name.segments(), aliases)).as_deref()
                == Some("types.MappingProxyType") =>
        {
            let [dict] = &arguments.args[..] else {
                return None;
            };
            dict
        }
        value => value,
    };
    let Expr::Dict(ast::ExprDict { items, .. }) = value else {
        return None;
    };
    items
        .iter()
        .map(|item| {
            let key = item.key.as_ref()?.as_string_literal_expr()?.value.to_str();
            Some((key, item.value.as_string_literal_expr()?.value.to_str()))
        })
        .collect()
}

// Whether a `TypeAlias` value builds its object from builtins and the typing modules alone, as `int | None` or
// `Optional[list[str]] | Box`: subscripting a class of the project, or the alias being the class itself, holds whatever
// its hooks return, while a class a union or a subscript of the typing modules `holds` is kept as it is.
fn is_type_expression(value: &Expr, names: &FxHashMap<&str, Global>, held: bool) -> bool {
    match value {
        Expr::NoneLiteral(_)
        | Expr::StringLiteral(_)
        | Expr::EllipsisLiteral(_)
        | Expr::NumberLiteral(_)
        | Expr::BooleanLiteral(_) => true,
        Expr::Subscript(ast::ExprSubscript { value, slice, .. }) => {
            is_type_expression(value, names, false) && is_type_expression(slice, names, true)
        }
        Expr::BinOp(ast::ExprBinOp { left, op: ast::Operator::BitOr, right, .. }) => {
            is_type_expression(left, names, true) && is_type_expression(right, names, true)
        }
        Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
            elts.iter().all(|element| is_type_expression(element, names, held))
        }
        name => UnqualifiedName::from_expr(name).is_some_and(|qualified| {
            let segments = qualified.segments();
            match names.get(segments[0]) {
                Some(Global::Imported(target)) => {
                    let root = target.split('.').next().unwrap_or(target);
                    held || TYPING_MODULES.contains(&root) || target.starts_with("collections.abc")
                }
                Some(Global::Defined | Global::Class) => held,
                Some(Global::Variable) => false,
                None => segments.len() == 1 && is_python_builtin(segments[0], PythonVersion::PY315.minor, false),
            }
        }),
    }
}

// The modules whose names a type alias may build from without running code of the project.
const TYPING_MODULES: [&str; 3] = ["builtins", "typing", "typing_extensions"];

pub(super) fn postpones_annotations(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        matches!(stmt, Stmt::ImportFrom(ast::StmtImportFrom { module: Some(module), names, .. })
            if module.as_str() == "__future__" && names.iter().any(|alias| alias.name.as_str() == "annotations"))
    })
}

// A name the module both imports and binds otherwise, or binds by two imports as a fallback for a missing package does,
// may hold either at run time, unless the harmless callable it names covers what the others run.
fn bind_imports<'a>(
    live: &[&Stmt],
    aliases: &'a FxHashMap<&'a str, String>,
    names: &mut FxHashMap<&'a str, Global<'a>>,
    bindings: &mut Vec<(&'a str, Option<&'a Expr>, bool)>,
) {
    // Each imported name with what its imports bind it to, as written. A module Python 3.7's standard library has that
    // a Python with lazy imports lacks, as `_dummy_thread`, binds nothing, though setuptools still provides
    // `distutils`.
    let mut sources: FxHashMap<&str, FxHashSet<String>> = FxHashMap::default();
    for stmt in live {
        for alias in import_aliases(stmt) {
            let bound = alias_root_binding(alias);
            let source = import_source(stmt, alias);
            let dropped = top_level(&source) != "distutils"
                && is_stdlib_root(7, &source)
                && !is_stdlib_root(PythonVersion::PY315.minor, &source);
            if aliases.contains_key(bound) && !dropped {
                sources.entry(bound).or_default().insert(source);
            }
        }
    }
    for (bound, target) in aliases {
        let covers = |other: &String| {
            harmless_callable(target).zip(harmless_callable(other)).is_some_and(|(flags, other)| flags.covers(other))
        };
        let imports = sources.get(bound).filter(|found| found.len() > 1 && !found.iter().all(covers));
        let global = if imports.is_some() { Global::Variable } else { Global::Imported(target) };
        names.entry(*bound).and_modify(|global| *global = Global::Variable).or_insert(global);
        bindings.extend(std::iter::repeat_n((*bound, None, false), imports.map_or(1, FxHashSet::len)));
    }
}

// The imported names the module also binds whose every binding imports a harmless class or renames an imported one,
// as a version check picks `frozendict` from `builtins` or `types.MappingProxyType`, each with the class it stands for.
fn branch_imports<'a>(
    bindings: &[(&'a str, Option<&Expr>, bool)],
    aliases: &'a FxHashMap<&'a str, String>,
) -> Vec<(&'a str, &'a str)> {
    aliases
        .iter()
        .filter_map(|(bound, target)| {
            let values: Vec<Option<&Expr>> =
                bindings.iter().filter(|(name, ..)| name == bound).map(|(_, value, _)| *value).collect();
            // A branch binding the name to `None`, as a fallback for an older version, gives nothing a call or an
            // attribute read runs: either raises before any code runs. A rename holds the import it names only while
            // nothing else binds that name, as `Proxy = Evil` does after the import.
            let held: Vec<&str> = values
                .iter()
                .filter(|value| !matches!(value, Some(Expr::NoneLiteral(_))))
                .map(|value| match value {
                    None => Some(target.as_str()),
                    Some(Expr::Name(source))
                        if bindings.iter().filter(|(name, ..)| *name == source.id.as_str()).count() == 1 =>
                    {
                        aliases.get(source.id.as_str()).map(String::as_str)
                    }
                    Some(_) => None,
                })
                .collect::<Option<_>>()?;
            (values.len() > 1 && values.iter().filter(|value| value.is_none()).count() == 1)
                .then(|| if let [only] = held[..] { Some(only) } else { covering(&held) })
                .flatten()
                .map(|chosen| (*bound, chosen))
        })
        .collect()
}

// The harmless callable among those a name may hold whose flags cover every other's, if any.
fn covering<'a>(held: &[&'a str]) -> Option<&'a str> {
    let flags: Vec<_> = held.iter().map(|name| harmless_callable(name)).collect::<Option<_>>()?;
    held.iter().zip(&flags).find(|(_, chosen)| flags.iter().all(|other| chosen.covers(*other))).map(|(name, _)| *name)
}

// What an import binds its name to, as written: `import a.b` binds the top-level `a`, as `import a` does.
fn import_source(stmt: &Stmt, alias: &ast::Alias) -> String {
    match stmt {
        Stmt::ImportFrom(ast::StmtImportFrom { module, level, .. }) => {
            let module = module.as_ref().map_or("", ast::Identifier::as_str);
            format!("{}{module}.{}", ".".repeat(*level as usize), alias.name)
        }
        _ if alias.asname.is_some() => alias.name.to_string(),
        _ => top_level(&alias.name).to_string(),
    }
}

// The module's statements that may run on a Python with lazy imports, in its top-level `if`, `try` and `match` blocks
// too, less the branches only a type checker, the main module or an older Python runs.
fn live_statements<'a>(body: &'a [Stmt], found: &mut Vec<&'a Stmt>) {
    for stmt in body {
        match stmt {
            Stmt::If(statement) => {
                let mut reached = runtime::Runs::Always;
                for (test, body) in clauses(statement) {
                    let (holds, fails) = test.map_or((runtime::Runs::Always, runtime::Runs::Never), |test| {
                        branches(test, &Constants::default())
                    });
                    if !never_runs(reached.and(holds)) {
                        live_statements(body, found);
                    }
                    reached = reached.and(fails);
                }
            }
            Stmt::Match(ast::StmtMatch { cases, .. }) => {
                for case in cases {
                    live_statements(&case.body, found);
                }
            }
            Stmt::Try(ast::StmtTry { body, handlers, orelse, finalbody, .. }) => {
                live_statements(body, found);
                for ast::ExceptHandler::ExceptHandler(handler) in handlers {
                    live_statements(&handler.body, found);
                }
                live_statements(orelse, found);
                live_statements(finalbody, found);
            }
            _ => found.push(stmt),
        }
    }
}

// The module's names as a scope for the value of a module-level binding or of what a function returns: a definition or
// an imported name stands for itself, a variable every binding gives a literal holds a builtin value, as does an
// attribute of a standard library module, and a builtin is one while the module binds no such name.
pub(super) struct ModuleNames<'n, 'a> {
    pub(super) names: &'n FxHashMap<&'a str, Global<'a>>,
    pub(super) literals: &'n [&'a str],
}

// The attributes the import system or the module type gives every module, which no module `__getattr__` supplies.
pub(in crate::project) const MODULE_ATTRIBUTES: [&str; 12] = [
    "__annotations__",
    "__builtins__",
    "__cached__",
    "__class__",
    "__dict__",
    "__doc__",
    "__file__",
    "__loader__",
    "__name__",
    "__package__",
    "__path__",
    "__spec__",
];

// Those of `MODULE_ATTRIBUTES` the import system sets to a string or `None`.
pub(super) const STRING_MODULE_ATTRIBUTES: [&str; 5] = ["__cached__", "__doc__", "__file__", "__name__", "__package__"];

impl Lookup<Callee> for ModuleNames<'_, '_> {
    fn named(&self, expr: &Expr) -> Option<Value<Callee>> {
        if expr.as_name_expr().is_some_and(|name| {
            let name = name.id.as_str();
            self.literals.binary_search(&name).is_ok()
                || !self.names.contains_key(name) && STRING_MODULE_ATTRIBUTES.contains(&name)
        }) {
            return Some(Value::Builtin);
        }
        let callee = self.called(expr)?;
        Some(match &callee {
            Callee::Imported(name) if name.contains('.') && is_stdlib_root(PythonVersion::PY315.minor, name) => {
                Value::Builtin
            }
            _ => Value::Named(callee),
        })
    }

    fn binds(&self, name: &str) -> bool {
        self.names.contains_key(name)
    }

    // `Globals::callee` without what it adds from the finished table: this lookup runs while that table is built.
    fn called(&self, func: &Expr) -> Option<Callee> {
        let name = UnqualifiedName::from_expr(func)?;
        let segments = name.segments();
        let (first, rest) = segments.split_first().expect("a dotted name has a first segment");
        match self.names.get(first)? {
            Global::Defined | Global::Class => Some(Callee::Local(segments.join("."))),
            Global::Imported(target) => Some(Callee::Imported(joined(target, rest))),
            Global::Variable => None,
        }
    }
}

// Adds to `made` each variable read through the hooks of an instance the module made, as `Text = Token.Text`, with
// the class the last hook builds; a variable holding one is read through in turn, as `Whitespace = Text.Whitespace`.
// A dotted attribute the module stores, as `Token.String = String`, gives what was stored instead.
fn built_through_hooks<'a>(
    made: &mut Vec<(&'a str, &'a Expr, Option<&'a ast::ExprCall>)>,
    chains: &FxHashSet<&str>,
    live: &[&'a Stmt],
    once: impl Fn(&str) -> bool,
) {
    let mut classes: FxHashMap<&str, &ast::StmtClassDef> = FxHashMap::default();
    let mut reads: Vec<(&str, UnqualifiedName)> = Vec::new();
    let mut stored_attributes: FxHashSet<String> = FxHashSet::default();
    for stmt in live {
        match stmt {
            Stmt::ClassDef(class) if once(class.name.as_str()) => {
                classes.insert(class.name.as_str(), class);
            }
            Stmt::Assign(ast::StmtAssign { targets, value, .. }) => {
                stored_attributes.extend(targets.iter().filter_map(|target| match target {
                    Expr::Attribute(ast::ExprAttribute { value: object, attr, .. }) => {
                        Some(format!("{}.{attr}", UnqualifiedName::from_expr(object)?))
                    }
                    _ => None,
                }));
                if let ([Expr::Name(name)], read @ Expr::Attribute(_)) = (&targets[..], value.as_ref())
                    && once(name.id.as_str())
                    && let Some(read) = UnqualifiedName::from_expr(read)
                {
                    reads.push((name.id.as_str(), read));
                }
            }
            _ => {}
        }
    }
    reads.retain(|(_, read)| {
        let segments = read.segments();
        !(2..=segments.len()).any(|end| stored_attributes.contains(&segments[..end].join(".")))
    });
    let class_of = |made: &[(&'a str, &'a Expr, Option<&'a ast::ExprCall>)], name: &str| {
        let found = made.binary_search_by_key(&name, |(made, ..)| *made).ok().filter(|_| !chains.contains(name))?;
        classes.get(made[found].1.as_name_expr()?.id.as_str()).copied()
    };
    let through = |class: &'a ast::StmtClassDef, attribute: &str| {
        let callee = getattr_makes(class, attribute)?;
        let built = callee.as_name_expr().expect("the hook builds a named class").id.as_str();
        Some((callee, classes.get(built).copied()?))
    };
    loop {
        let found: Vec<(&str, &Expr)> = reads
            .iter()
            .filter(|(name, _)| made.binary_search_by_key(name, |(made, ..)| *made).is_err())
            .filter_map(|(name, read)| {
                let (first, attributes) = read.segments().split_first().expect("a dotted name has a first segment");
                let mut class = class_of(made, first)?;
                let mut built = None;
                for attribute in attributes {
                    let (callee, next) = through(class, attribute)?;
                    class = next;
                    built = Some(callee);
                }
                Some((*name, built.expect("a read names an attribute")))
            })
            .collect();
        if found.is_empty() {
            return;
        }
        made.extend(found.into_iter().map(|(name, callee)| (name, callee, None)));
        made.sort_by_key(|(name, ..)| *name);
    }
}

// The class whose call builds what reading `attribute` on an instance of `class` gives, when the read can only reach
// the class's `__getattr__` and every value the hook returns is built by calling that one class. Python looks the
// name up first, so the class must bind no such name, nor a `__getattribute__`, and have no decorator or metaclass;
// builtin types define no attribute that starts with an uppercase letter, so a builtin base defines none either. A
// `__getattribute__(receiver, name)` call in the hook repeats the lookup that just failed, and raises.
pub(in crate::project::facts) fn getattr_makes<'a>(class: &'a ast::StmtClassDef, attribute: &str) -> Option<&'a Expr> {
    let builtin_bases = class.bases().iter().all(|base| {
        base.as_name_expr().is_some_and(|base| is_python_builtin(base.id.as_str(), PythonVersion::PY315.minor, false))
    });
    let plain = class.decorator_list.is_empty() && class.keywords().is_empty() && builtin_bases;
    let binds = |name: &str| class.body.iter().any(|stmt| binds_name(stmt, name));
    if !plain || !attribute.starts_with(char::is_uppercase) || binds(attribute) || binds("__getattribute__") {
        return None;
    }
    let hook = class.body.iter().filter_map(Stmt::as_function_def_stmt).find(|method| &method.name == "__getattr__")?;
    let [receiver, name] = &hook.parameters.args[..] else {
        return None;
    };
    let (receiver, name) = (receiver.name().as_str(), name.name().as_str());
    let mut made: Option<&Expr> = None;
    for returned in returns_of(hook).into_iter().map(|statement| statement.value.as_deref()) {
        let returned = returned?;
        if repeats_the_lookup(returned, receiver, name) {
            continue;
        }
        let class = built_by(hook, returned)?;
        if made.is_some_and(|made| last_segment(made) != last_segment(class)) {
            return None;
        }
        made = Some(class);
    }
    made
}

// `tuple.__getattribute__(self, name)` or `object.__getattribute__(self, name)`.
fn repeats_the_lookup(returned: &Expr, receiver: &str, name: &str) -> bool {
    let Expr::Call(ast::ExprCall { func, arguments, .. }) = returned else {
        return false;
    };
    let is = |expr: &Expr, id: &str| expr.as_name_expr().is_some_and(|expr| expr.id == id);
    matches!(func.as_ref(), Expr::Attribute(ast::ExprAttribute { attr, .. }) if attr == "__getattribute__")
        && arguments.keywords.is_empty()
        && matches!(&arguments.args[..], [first, second] if is(first, receiver) && is(second, name))
}

// The callee of the call that built the returned value, directly or through a local the hook binds once.
fn built_by<'a>(hook: &'a ast::StmtFunctionDef, returned: &'a Expr) -> Option<&'a Expr> {
    let returned = match returned {
        Expr::Name(local) => sole_assignment(&hook.body, local.id.as_str())?,
        returned => returned,
    };
    Some(&*returned.as_call_expr()?.func).filter(|func| func.is_name_expr())
}

// The call a chain of attribute reads and method calls starts at, as `Path(__file__)` in
// `Path(__file__).resolve().parent`.
fn chain_root(expr: &Expr) -> Option<&ast::ExprCall> {
    match expr {
        Expr::Attribute(ast::ExprAttribute { value, .. }) => chain_root(value),
        Expr::Call(call) if UnqualifiedName::from_expr(&call.func).is_some() => Some(call),
        Expr::Call(ast::ExprCall { func, .. }) => match func.as_ref() {
            Expr::Attribute(ast::ExprAttribute { value, .. }) => chain_root(value),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn joined(start: &str, rest: &[&str]) -> String {
    std::iter::once(start).chain(rest.iter().copied()).collect::<Vec<_>>().join(".")
}
