// Which lazy imports defer no further than an eager one would: the first step after each import, in Python's order of
// evaluation, and the modules each eager import settles before the load can stop.
use std::collections::BTreeSet;

use ruff_python_ast::name::UnqualifiedName;
use ruff_python_ast::visitor::Visitor;
use ruff_python_ast::{self as ast, Expr, Stmt};
use ruff_text_size::Ranged;

use super::{AtLoad, Code};
use crate::project::facts::effects::from_modules;
use crate::syntax::{alias_binding, alias_root_binding, holds_literals, imported_module};

impl<'a> AtLoad<'a> {
    // Walks the module's statements and gives the modules its lazy imports defer no further than eager ones would: the
    // first step after the import that runs code, on every load, comes after a read of a name of that import, the first
    // of those pending, so its module loads before anything else could observe the difference. Of those, also gives the
    // ones read after a statement that binds a name, which a load importing this module back would see. Also gives the
    // modules each eager import in the body loads, with its offset, until a statement whose uncaught `raise` can stop
    // the load.
    pub(super) fn walk_module(&mut self, body: &'a [Stmt]) -> (BTreeSet<String>, BTreeSet<String>, Vec<(String, u32)>) {
        let mut prompt = BTreeSet::new();
        let mut past_bindings = BTreeSet::new();
        let mut settled = Vec::new();
        let mut stopped = false;
        // The names each lazy import since the last statement that ran code binds, and whether a statement after the
        // first of them bound a name.
        let mut pending: Vec<Vec<&str>> = Vec::new();
        let mut bound_between = false;
        for stmt in body {
            // A later pending import binding the name read takes the read.
            let read = if pending.is_empty() {
                None
            } else {
                match self.first_in_stmt(stmt, None) {
                    Some(First::Read(name, loads))
                        if pending.iter().rposition(|bound| bound.contains(&name)) == Some(0) =>
                    {
                        Some(loads)
                    }
                    _ => None,
                }
            };
            let found = self.changes.len();
            self.visit_stmt(stmt);
            if !stopped {
                settled.extend(self.settles(stmt).into_iter().map(|module| (module, stmt.start().to_u32())));
                stopped = self.changes[found..].iter().any(|found| found.changed.change.raised().is_some());
            }
            if let Some(bound) = lazy_bindings(stmt) {
                bound_between |= !pending.is_empty();
                pending.push(bound);
                continue;
            }
            if runs_nothing(stmt) || defines_only(stmt) {
                bound_between |= !pending.is_empty();
                continue;
            }
            if let Some(loads) = read {
                // The walk reads no parameter default of a lambda, which the read may be.
                self.reified.extend(loads.iter().cloned());
                // Loading a module loads its packages first.
                let loads: Vec<String> = (loads.iter())
                    .flat_map(|module| module.match_indices('.').map(|(at, _)| module[..at].to_owned()))
                    .chain(loads.iter().cloned())
                    .collect();
                if bound_between {
                    past_bindings.extend(loads.iter().cloned());
                }
                prompt.extend(loads);
            }
            pending.clear();
            bound_between = false;
        }
        (prompt, past_bindings, settled)
    }

    // The first step of a statement's run, in Python's order of evaluation: a function definition evaluates its
    // decorators, then its defaults; a class its decorators, then its arguments, and its body only without them, since
    // a metaclass may run code before it; a branch or loop its test or iterable, `with` its first manager, and an
    // augmented assignment reads its target first. `parameters` are those of the module's own function a call runs,
    // whose names hide the module's. `None` when nothing it evaluates first can tell.
    fn first_in_stmt(&self, stmt: &'a Stmt, parameters: Option<&'a ast::Parameters>) -> Option<First<'a>> {
        let first = |expr| self.first_in(expr, parameters);
        match stmt {
            Stmt::Expr(ast::StmtExpr { value, .. })
            | Stmt::Assign(ast::StmtAssign { value, .. })
            | Stmt::AnnAssign(ast::StmtAnnAssign { value: Some(value), .. })
            | Stmt::Return(ast::StmtReturn { value: Some(value), .. })
            | Stmt::If(ast::StmtIf { test: value, .. })
            | Stmt::While(ast::StmtWhile { test: value, .. })
            | Stmt::For(ast::StmtFor { iter: value, .. }) => first(value),
            Stmt::AugAssign(ast::StmtAugAssign { target, value, .. }) => first(target).or_else(|| first(value)),
            Stmt::With(ast::StmtWith { items, .. }) => first(&items[0].context_expr),
            Stmt::FunctionDef(function) => (function.decorator_list.iter().map(|decorator| &decorator.expression))
                .chain(function.parameters.iter_non_variadic_params().filter_map(ast::ParameterWithDefault::default))
                .find_map(first),
            Stmt::ClassDef(class) => {
                let decorators = class.decorator_list.iter().find_map(|decorator| first(&decorator.expression));
                decorators.or_else(|| match &class.arguments {
                    Some(arguments) => self.first_in_arguments(arguments, parameters).or(Some(First::Code)),
                    None => self.first_in_class_body(&class.body, parameters),
                })
            }
            _ => None,
        }
    }

    // A statement of a class body that binds a name may hide a module name a later one reads, so only expressions pass.
    fn first_in_class_body(&self, body: &'a [Stmt], parameters: Option<&'a ast::Parameters>) -> Option<First<'a>> {
        body.iter().find_map(|stmt| match self.first_in_stmt(stmt, parameters) {
            None if stmt.is_expr_stmt() => None,
            first => Some(first.unwrap_or(First::Code)),
        })
    }

    // Unpacking an argument runs code before the arguments after it.
    fn first_in_arguments(
        &self,
        arguments: &'a ast::Arguments,
        parameters: Option<&'a ast::Parameters>,
    ) -> Option<First<'a>> {
        arguments.iter_source_order().find_map(|argument| {
            if argument.is_variadic() { Some(First::Code) } else { self.first_in(argument.value(), parameters) }
        })
    }

    // Names and literals run nothing, nor does making a lambda; a display, a call, an operator or an item read
    // evaluates its operands in turn, then runs code.
    fn first_in(&self, expr: &'a Expr, parameters: Option<&'a ast::Parameters>) -> Option<First<'a>> {
        let first = |expr| self.first_in(expr, parameters);
        let then_code = |found: Option<First<'a>>| found.or(Some(First::Code));
        match expr {
            Expr::Name(name) => {
                let name = name.id.as_str();
                self.names.lazy.contains_key(name).then(|| {
                    if parameters.is_some_and(|parameters| parameters.includes(name)) {
                        First::Code
                    } else {
                        First::Read(name, loaded_by(&self.names.lazy[name], &[name]))
                    }
                })
            }
            _ if expr.is_literal_expr() => None,
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                elts.iter().find_map(first)
            }
            Expr::Dict(ast::ExprDict { items, .. }) => items.iter().find_map(|item| match &item.key {
                Some(key) => first(key).or_else(|| first(&item.value)),
                None => Some(First::Code),
            }),
            Expr::Lambda(ast::ExprLambda { parameters: lambda, .. }) => (lambda.iter())
                .flat_map(|lambda| lambda.iter_non_variadic_params().filter_map(ast::ParameterWithDefault::default))
                .find_map(first),
            Expr::FString(ast::ExprFString { value, .. }) => value
                .elements()
                .find_map(ast::InterpolatedStringElement::as_interpolation)
                .and_then(|interpolation| then_code(first(&interpolation.expression))),
            Expr::Attribute(ast::ExprAttribute { value, .. }) => match (first(value), UnqualifiedName::from_expr(expr))
            {
                (Some(First::Read(name, _)), Some(dotted)) => {
                    Some(First::Read(name, loaded_by(&self.names.lazy[name], dotted.segments())))
                }
                (found, _) => then_code(found),
            },
            Expr::Subscript(ast::ExprSubscript { value, slice, .. }) => {
                then_code(first(value).or_else(|| first(slice)))
            }
            Expr::BinOp(ast::ExprBinOp { left, right, .. }) => then_code(first(left).or_else(|| first(right))),
            Expr::Compare(ast::ExprCompare { operands, .. }) => {
                then_code(first(&operands[0]).or_else(|| first(&operands[1])))
            }
            Expr::BoolOp(ast::ExprBoolOp { values, .. }) => then_code(first(&values[0])),
            Expr::If(ast::ExprIf { test, .. }) => then_code(first(test)),
            Expr::Call(ast::ExprCall { func, arguments, .. }) => then_code(
                first(func)
                    .or_else(|| self.first_in_arguments(arguments, parameters))
                    .or_else(|| self.first_in_own_call(func, parameters)),
            ),
            _ => Some(First::Code),
        }
    }

    // A call of the module's own function with no decorator runs its body, whose only statement may read first; a
    // function it calls in turn is not followed.
    fn first_in_own_call(&self, func: &Expr, parameters: Option<&'a ast::Parameters>) -> Option<First<'a>> {
        let Expr::Name(name) = func else {
            return None;
        };
        let Some(Code::Function(function)) = self.names.functions.get(name.id.as_str()) else {
            return None;
        };
        match (parameters, function.decorator_list.as_slice(), function.body.as_slice()) {
            (None, [], [stmt]) => self.first_in_stmt(stmt, Some(&function.parameters)),
            _ => None,
        }
    }

    // The modules an eager import statement loads where it stands; `__lazy_modules__` makes one it lists wait.
    fn settles(&self, stmt: &Stmt) -> Vec<String> {
        match stmt {
            Stmt::Import(ast::StmtImport { names, is_lazy: false, .. }) => {
                names.iter().map(|alias| alias.name.to_string()).filter(|module| !self.waits(module)).collect()
            }
            Stmt::ImportFrom(import)
                if !import.is_lazy
                    && imported_module(self.module_path, import).is_none_or(|module| !self.waits(&module)) =>
            {
                from_modules(self.module_path, import)
            }
            Stmt::Expr(ast::StmtExpr { value, .. }) | Stmt::Assign(ast::StmtAssign { value, .. }) => {
                value.as_call_expr().and_then(|call| self.imported_by(call)).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }
}

fn lazy_bindings(stmt: &Stmt) -> Option<Vec<&str>> {
    match stmt {
        Stmt::Import(ast::StmtImport { names, is_lazy: true, .. }) => {
            Some(names.iter().map(alias_root_binding).collect())
        }
        Stmt::ImportFrom(ast::StmtImportFrom { names, is_lazy: true, .. }) => {
            Some(names.iter().map(alias_binding).collect())
        }
        _ => None,
    }
}

// A statement no other module could observe: a docstring, `pass`, a binding of literals, whose annotation a module of
// Python 3.14 and later evaluates only when asked, a `__future__` import, or an `if TYPE_CHECKING:` block.
fn runs_nothing(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Pass(_) => true,
        Stmt::Expr(ast::StmtExpr { value, .. }) => value.is_string_literal_expr(),
        Stmt::Assign(ast::StmtAssign { targets, value, .. }) => {
            targets.iter().all(Expr::is_name_expr) && holds_literals(value)
        }
        Stmt::AnnAssign(ast::StmtAnnAssign { target, value, .. }) => {
            target.is_name_expr() && value.as_deref().is_none_or(holds_literals)
        }
        Stmt::ImportFrom(ast::StmtImportFrom { module: Some(module), .. }) => module.as_str() == "__future__",
        Stmt::If(ast::StmtIf { test, elif_else_clauses, .. }) => {
            elif_else_clauses.is_empty()
                && UnqualifiedName::from_expr(test).is_some_and(|name| name.segments().last() == Some(&"TYPE_CHECKING"))
        }
        _ => false,
    }
}

// What reading the dotted name `segments` loads, its first a name a lazy import binds to load `loads`. `lazy import
// a.b` binds `a` to the load of `a` alone, which binds `b` to the load of `a.b`: reading `a` or `a.other` leaves `a.b`
// unloaded.
pub(super) fn loaded_by(loads: &[String], segments: &[&str]) -> Vec<String> {
    match loads {
        [module] if module.split('.').next() == Some(segments[0]) => {
            let depth = module.split('.').zip(segments).take_while(|(part, read)| part == *read).count();
            vec![module.split('.').take(depth).collect::<Vec<_>>().join(".")]
        }
        _ => loads.to_vec(),
    }
}

// A function definition that runs nothing until called: no decorator to apply and no default to evaluate, and its
// annotations wait until asked for.
fn defines_only(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::FunctionDef(function) if function.decorator_list.is_empty()
        && function.parameters.iter_non_variadic_params().all(|parameter| parameter.default.is_none()))
}

// The first step of a statement's run that tells when a lazy import's module loads: a read of a name a lazy import
// binds, with the modules it loads, or code, which could observe whether it has.
enum First<'a> {
    Read(&'a str, Vec<String>),
    Code,
}
