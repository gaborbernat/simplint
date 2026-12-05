// Which `raise` and `assert` no enclosing handler catches: what each `except` clause of a `try` catches, and whether
// one of them catches a class, the same for a function body's walk and the load-time walk.
use ruff_python_ast::visitor::Visitor;
use ruff_python_ast::{self as ast, Expr};

use super::BodyWalk;
use crate::project::facts::bodies::{Callee, Hazard};

// `BaseException` and the builtin exceptions that derive from it alone, which `except Exception` does not catch.
const NOT_EXCEPTIONS: [&str; 5] =
    ["BaseException", "BaseExceptionGroup", "GeneratorExit", "KeyboardInterrupt", "SystemExit"];

// What an `except` clause catches: everything, a class by the name the walk gives it, or a class the walk cannot name,
// which catches nothing the walk can tell.
enum Handler<T> {
    All,
    Class(T),
    Unnamed,
}

// A class as a walk names it, which names a builtin by what follows `builtins.`.
pub(in crate::project::facts) trait ExceptionName {
    fn builtin(&self) -> Option<&str>;
}

impl ExceptionName for str {
    fn builtin(&self) -> Option<&str> {
        self.strip_prefix("builtins.")
    }
}

impl ExceptionName for String {
    fn builtin(&self) -> Option<&str> {
        self.as_str().builtin()
    }
}

impl ExceptionName for Callee {
    fn builtin(&self) -> Option<&str> {
        match self {
            Self::Imported(name) => name.builtin(),
            Self::Local(_) | Self::Member { .. } => None,
        }
    }
}

// A `try` statement the walk is in, with what each `except` clause catches by the clause's index: in its body, its
// clauses catch what is raised; in one of its clauses, a bare `raise` raises again what that clause caught.
struct Try<T> {
    caught: Vec<(usize, Handler<T>)>,
    clause: Option<usize>,
}

// The `try` statements a walk is in, the innermost last.
pub(in crate::project::facts) struct Handlers<T>(Vec<Try<T>>);

impl<T> Default for Handlers<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: ExceptionName> Handlers<T> {
    // Handlers that catch `class` around the whole walk.
    pub(in crate::project::facts) fn catching(class: T) -> Self {
        Self(vec![Try { caught: vec![(0, Handler::Class(class))], clause: None }])
    }

    pub(in crate::project::facts) fn in_body(&self) -> bool {
        self.0.iter().any(|statement| statement.clause.is_none())
    }

    // Whether a clause around the walk catches `raised`: a class the walk cannot name only a bare `except` or
    // `BaseException` catches.
    pub(in crate::project::facts) fn catches<R>(&self, raised: Option<&R>) -> bool
    where
        T: PartialEq<R>,
        R: ExceptionName + ?Sized,
    {
        let around = self.0.iter().filter(|statement| statement.clause.is_none());
        around.flat_map(|statement| &statement.caught).any(|(_, handler)| match handler {
            Handler::All => true,
            Handler::Class(handled) => match handled.builtin() {
                Some("BaseException") => true,
                Some("Exception") => {
                    raised.is_some_and(|raised| raised.builtin().is_none_or(|name| !NOT_EXCEPTIONS.contains(&name)))
                }
                _ => raised.is_some_and(|raised| handled == raised),
            },
            Handler::Unnamed => false,
        })
    }

    // Whether a clause around the walk catches what a bare `raise` raises again: what the innermost clause the walk is
    // in caught, of one of the classes it names. Outside a clause, it is the exception the caller is handling, or a
    // `RuntimeError` when there is none, which the walk cannot name either.
    pub(in crate::project::facts) fn catches_again(&self) -> bool
    where
        T: PartialEq,
    {
        let Some(Try { caught, clause: Some(clause) }) =
            self.0.iter().rev().find(|statement| statement.clause.is_some())
        else {
            return self.catches::<T>(None);
        };
        caught.iter().filter(|(index, _)| index == clause).all(|(_, handler)| match handler {
            Handler::Class(class) => self.catches(Some(class)),
            Handler::All | Handler::Unnamed => self.catches::<T>(None),
        })
    }
}

// A walk that tells which `try` statements catch what it raises, naming each class its own way.
pub(in crate::project::facts) trait Catching<'a>: Visitor<'a> {
    type Class: ExceptionName;

    fn class(&self, expr: &Expr) -> Option<Self::Class>;

    fn handlers(&mut self) -> &mut Handlers<Self::Class>;

    fn visit_clause(&mut self, handler: &'a ast::ExceptHandler) {
        self.visit_except_handler(handler);
    }

    // The class a handled or raised expression names, through the call that builds it.
    fn exception(&self, expr: &Expr) -> Option<Self::Class> {
        match expr {
            Expr::Call(ast::ExprCall { func, .. }) => self.exception(func),
            _ => self.class(expr),
        }
    }

    fn try_statement(&mut self, statement: &'a ast::StmtTry) {
        let class = |handled: &Expr| self.exception(handled);
        let mut caught = Vec::new();
        for (index, ast::ExceptHandler::ExceptHandler(handler)) in statement.handlers.iter().enumerate() {
            match handler.type_.as_deref() {
                Some(handled) => caught_by(index, handled, &class, &mut caught),
                None => caught.push((index, Handler::All)),
            }
        }
        self.handlers().0.push(Try { caught, clause: None });
        self.visit_body(&statement.body);
        for (index, handler) in statement.handlers.iter().enumerate() {
            self.handlers().0.last_mut().expect("the walk is in the `try` statement").clause = Some(index);
            self.visit_clause(handler);
        }
        self.handlers().0.pop();
        self.visit_body(&statement.orelse);
        self.visit_body(&statement.finalbody);
    }
}

// What the clause at `index` catches by `handled`, each class of a tuple apart.
fn caught_by<T>(
    index: usize,
    handled: &Expr,
    class: &impl Fn(&Expr) -> Option<T>,
    found: &mut Vec<(usize, Handler<T>)>,
) {
    match handled {
        Expr::Tuple(ast::ExprTuple { elts, .. }) => {
            for handled in elts {
                caught_by(index, handled, class, found);
            }
        }
        _ => found.push((index, class(handled).map_or(Handler::Unnamed, Handler::Class))),
    }
}

impl<'a> Catching<'a> for BodyWalk<'a, '_> {
    type Class = Callee;

    fn class(&self, expr: &Expr) -> Option<Callee> {
        self.reference(expr)
    }

    fn handlers(&mut self) -> &mut Handlers<Callee> {
        &mut self.handlers
    }
}

impl BodyWalk<'_, '_> {
    // A `raise` of the exception `raised` builds, or a bare one, which raises again what a clause caught.
    pub(super) fn raise(&mut self, raised: Option<&Expr>) {
        let caught = match raised {
            Some(raised) => self.handlers.catches(self.exception(raised).as_ref()),
            None => self.handlers.catches_again(),
        };
        if !caught {
            self.found(Hazard::Raises);
        }
    }

    pub(super) fn assertion(&mut self) {
        if !self.handlers.catches(Some(&Callee::Imported("builtins.AssertionError".to_owned()))) {
            self.found(Hazard::Raises);
        }
    }
}
