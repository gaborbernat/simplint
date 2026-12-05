use ruff_python_ast::helpers::any_over_body;
use ruff_python_ast::name::UnqualifiedName;
use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, Stmt};
use ruff_text_size::{Ranged, TextRange};

use super::globals::{Globals, ModuleNames};
use super::syntactic::{NameUses, is_immutable_annotation, returns_of, sole_assignment};
use super::{Applied, Callee, Returns};
use crate::project::facts::harmless_table::harmless_callable;
use crate::project::facts::values;

// A coroutine's or a generator's result runs the function's body when awaited or iterated. An annotation of an
// immutable builtin type tells what the function returns, as a parameter's does inside its body.
pub(super) fn returns(function: &ast::StmtFunctionDef, globals: &Globals) -> Returns {
    if function.is_async {
        return Returns::Unknown;
    }
    if any_over_body(&function.body, |expr| expr.is_yield_expr() || expr.is_yield_from_expr()) {
        return Returns::Generator;
    }
    if function.returns.as_deref().is_some_and(is_immutable_annotation) {
        return Returns::Builtin;
    }
    let statements = returns_of(function);
    if let Some(first) = function.parameters.posonlyargs.iter().chain(&function.parameters.args).next()
        && !statements.is_empty()
        && statements.iter().all(|statement| {
            statement
                .value
                .as_deref()
                .and_then(Expr::as_name_expr)
                .is_some_and(|returned| returned.id == first.name().id)
        })
        && NameUses::of(&function.body, first.name()).stores == 0
    {
        return Returns::Argument;
    }
    // A module variable the function returns is shared, so a method on the result may change it.
    let scope = ModuleNames { names: &globals.names, literals: &[] };
    let builtin = statements.iter().all(|statement| {
        statement.value.as_deref().is_none_or(|returned| {
            values::value(returned, &scope).is_own() || builds_outside(function, returned, globals)
        })
    });
    if builtin {
        return Returns::Builtin;
    }
    let instances = statements.iter().all(|statement| {
        statement
            .value
            .as_deref()
            .and_then(Expr::as_call_expr)
            .is_some_and(|call| builds_an_instance(call, &scope, globals))
    });
    if instances && !statements.is_empty() { Returns::Instances } else { Returns::Unknown }
}

// Whether the call builds an instance of an imported class, named in CapWords, from builtin values only, which a method
// of the instance can then hand back.
fn builds_an_instance(call: &ast::ExprCall, scope: &ModuleNames, globals: &Globals) -> bool {
    let class = |name: &str| {
        name.rsplit('.').next().is_some_and(|last| last.starts_with(|first: char| first.is_ascii_uppercase()))
    };
    matches!(globals.called(&call.func), Some(Callee::Imported(name)) if class(&name))
        && call.arguments.args.iter().all(|argument| values::value(argument, scope).is_own())
        && call.arguments.keywords.iter().all(|keyword| values::value(&keyword.value, scope).is_own())
}

// Whether the returned value, or the call a local the function binds once holds, is what a harmless callable outside
// the run builds from keyword literals and immutable parameters, as `functools.lru_cache(maxsize=maxsize)` builds a
// decorator: no positional argument it could hand back, and no keyword value of the run.
fn builds_outside(function: &ast::StmtFunctionDef, returned: &Expr, globals: &Globals) -> bool {
    let stores = |name: &str| NameUses::of(&function.body, name).stores;
    let returned = match returned {
        Expr::Name(name) => sole_assignment(&function.body, name.id.as_str()),
        returned => Some(returned),
    };
    let immutable = |name: &str| {
        stores(name) == 0
            && function.parameters.iter().any(|parameter| {
                parameter.name().as_str() == name && parameter.annotation().is_some_and(is_immutable_annotation)
            })
    };
    returned.and_then(Expr::as_call_expr).is_some_and(|call| {
        matches!(globals.called(&call.func), Some(Callee::Imported(callee)) if harmless_callable(&callee).is_some())
            && call.arguments.args.is_empty()
            && call.arguments.keywords.iter().all(|keyword| {
                keyword.arg.is_some()
                    && (keyword.value.is_literal_expr()
                        || keyword.value.as_name_expr().is_some_and(|name| immutable(name.id.as_str())))
            })
    })
}

// The form a module-level function may decorate in, with the parameter that takes the decorated object and the
// function whose body sets its attributes.
#[derive(Clone, Copy)]
pub(super) struct Decorates<'f> {
    pub(super) form: Applied,
    pub(super) parameter: &'f str,
    pub(super) function: TextRange,
}

// The form a function decorates in: it gives back the parameter that takes the decorated object, or a function of its
// own body that does.
pub(super) fn decorated<'f>(function: &'f ast::StmtFunctionDef, globals: &Globals) -> Option<Decorates<'f>> {
    if let Some(parameter) = returned_parameter(function, globals) {
        return Some(Decorates { form: Applied::Plain, parameter, function: function.range() });
    }
    let returned = returned_name(function, globals)?;
    let inner =
        function.body.iter().filter_map(Stmt::as_function_def_stmt).find(|inner| inner.name.as_str() == returned)?;
    Some(Decorates { form: Applied::Factory, parameter: returned_parameter(inner, globals)?, function: inner.range() })
}

// The only parameter of a function that each `return` statement of its own gives back.
fn returned_parameter<'f>(function: &'f ast::StmtFunctionDef, globals: &Globals) -> Option<&'f str> {
    let parameters = &function.parameters;
    let (([parameter], []) | ([], [parameter])) = (&parameters.posonlyargs[..], &parameters.args[..]) else {
        return None;
    };
    let alone = parameters.vararg.is_none() && parameters.kwonlyargs.is_empty() && parameters.kwarg.is_none();
    let name = parameter.name().as_str();
    (alone && returned_name(function, globals)? == name).then_some(name)
}

// The name every `return` statement of a function's own gives back.
fn returned_name<'f>(function: &'f ast::StmtFunctionDef, globals: &Globals) -> Option<&'f str> {
    let mut names = returns_of(function)
        .into_iter()
        .map(|statement| returned_value(statement, globals)?.as_name_expr().map(|name| name.id.as_str()));
    let first = names.next()??;
    names.all(|name| name == Some(first)).then_some(first)
}

// What a `return` statement gives back, also as `typing.cast(type, value)` or `functools.wraps(wrapped)(value)`, which
// return `value` itself.
fn returned_value<'f>(statement: &'f ast::StmtReturn, globals: &Globals) -> Option<&'f Expr> {
    Some(match statement.value.as_deref()? {
        Expr::Call(call) if globals.called(&call.func) == Some(Callee::Imported("typing.cast".to_owned())) => {
            match (&call.arguments.args[..], &call.arguments.keywords[..]) {
                ([_, value], []) => value,
                _ => return None,
            }
        }
        // `staticmethod` and `classmethod` hold the function, which calling what they built calls.
        Expr::Call(call)
            if is_wraps(&call.func, globals)
                || matches!(globals.called(&call.func), Some(Callee::Imported(name))
                    if matches!(name.as_str(), "builtins.staticmethod" | "builtins.classmethod")) =>
        {
            match (&call.arguments.args[..], &call.arguments.keywords[..]) {
                ([value], []) => value,
                _ => return None,
            }
        }
        value => value,
    })
}

// Whether `func` is a call of `functools.wraps`, whose result copies the wrapped function's attributes onto the
// function it is called with and returns that function.
pub(super) fn is_wraps(func: &Expr, globals: &Globals) -> bool {
    func.as_call_expr()
        .is_some_and(|call| globals.called(&call.func) == Some(Callee::Imported("functools.wraps".to_owned())))
}

// The closures a function returns, and those they return in turn, each by its path below the function's, in the order
// the bodies follow the function's; `inner` is a factory's inner function, which its factory's walk keeps.
pub(super) fn closures<'f>(
    function: &'f ast::StmtFunctionDef,
    path: &str,
    inner: Option<TextRange>,
    globals: &Globals,
) -> Vec<(String, &'f ast::StmtFunctionDef)> {
    let mut found = Vec::new();
    for closure in returned_closures(function, globals).into_iter().filter(|closure| Some(closure.range()) != inner) {
        let closure_path = format!("{path}.<locals>.{}", closure.name);
        let nested = closures(closure, &closure_path, None, globals);
        found.push((closure_path, closure));
        found.extend(nested);
    }
    found
}

// Whether every `return` of a function's own gives one of the closures it returns, by their paths, so the function is
// not async and returns a plain function each time.
pub(super) fn returns_closures(function: &ast::StmtFunctionDef, closures: &[String], globals: &Globals) -> bool {
    let own = |name: &str| {
        closures.iter().any(|closure| closure.rsplit_once(".<locals>.").is_some_and(|(_, own)| own == name))
    };
    !function.is_async
        && !closures.is_empty()
        && returns_of(function).into_iter().all(|statement| {
            returned_value(statement, globals).and_then(Expr::as_name_expr).is_some_and(|name| own(name.id.as_str()))
        })
}

// The function of the module or one it imports whose call each `return` of `function` gives, when nothing else in the
// body calls it.
pub(super) fn forwarded(function: &ast::StmtFunctionDef, globals: &Globals) -> Option<Callee> {
    if function.is_async || any_over_body(&function.body, |expr| expr.is_yield_expr() || expr.is_yield_from_expr()) {
        return None;
    }
    let statements = returns_of(function);
    let first = statements.first()?.value.as_deref()?.as_call_expr()?;
    let name = UnqualifiedName::from_expr(&first.func)?;
    let mut calls = CallsOf { segments: name.segments(), found: 0 };
    calls.visit_body(&function.body);
    (calls.found == statements.len()
        && statements.iter().all(|statement| {
            statement.value.as_deref().and_then(Expr::as_call_expr).is_some_and(|call| {
                UnqualifiedName::from_expr(&call.func).is_some_and(|called| called.segments() == name.segments())
            })
        }))
    .then(|| globals.called(&first.func))
    .flatten()
}

struct CallsOf<'s> {
    segments: &'s [&'s str],
    found: usize,
}

impl<'a> Visitor<'a> for CallsOf<'_> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Call(call) = expr
            && UnqualifiedName::from_expr(&call.func).is_some_and(|called| called.segments() == self.segments)
        {
            self.found += 1;
        }
        visitor::walk_expr(self, expr);
    }
}

// The closures `path` itself returns, of all `closures`.
pub(super) fn direct(closures: &[(String, &ast::StmtFunctionDef)], path: &str) -> Vec<String> {
    let prefix = format!("{path}.<locals>.");
    let own = |closure: &&String| closure.strip_prefix(&prefix).is_some_and(|name| !name.contains(".<locals>."));
    closures.iter().map(|(closure, _)| closure).filter(own).cloned().collect()
}

// The functions a function's own statements define whose name it reads only in `return` statements, as a decorator
// returns its wrapper, or to store as an attribute or an item, as `cls.__repr__ = auto_repr`: defining one runs
// nothing, and only a call of what the function returned or of what holds it runs it.
fn returned_closures<'f>(function: &'f ast::StmtFunctionDef, globals: &Globals) -> Vec<&'f ast::StmtFunctionDef> {
    let statements = returns_of(function);
    function
        .body
        .iter()
        .filter_map(Stmt::as_function_def_stmt)
        .filter(|closure| {
            let name = closure.name.as_str();
            let returned = statements
                .iter()
                .filter(|statement| {
                    returned_value(statement, globals)
                        .and_then(Expr::as_name_expr)
                        .is_some_and(|value| value.id == name)
                })
                .count();
            let defined =
                function.body.iter().filter_map(Stmt::as_function_def_stmt).filter(|other| other.name.as_str() == name);
            let uses = NameUses::of(&function.body, name);
            returned + uses.kept > 0 && uses.loads == returned + uses.kept && uses.stores == 0 && defined.count() == 1
        })
        .collect()
}
