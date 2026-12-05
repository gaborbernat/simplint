// Whether an exception raised where the walk is leaves the load: the handlers of the enclosing `try` statements, and
// the branches on the platform or the Python version, whose `raise` refuses an unsupported one.
use ruff_python_ast::visitor::Visitor;
use ruff_python_ast::{self as ast, Expr};
use ruff_text_size::{Ranged, TextSize};

use super::AtLoad;
use crate::project::facts::bodies::{Catching, Handlers};
use crate::project::facts::effects::Change;
use crate::project::facts::effects::tables::PLATFORM_TESTS;
use crate::syntax::holds_literals;

impl<'a> AtLoad<'a> {
    // Whether the test reads nothing but the platform or the Python version, and literals, as
    // `sys.platform == "win32" or sys.version_info < (3, 11)`, whose branch refuses what the module does not support.
    pub(super) fn is_platform_test(&self, test: &Expr) -> bool {
        match test {
            Expr::BoolOp(ast::ExprBoolOp { values, .. }) => values.iter().all(|value| self.is_platform_test(value)),
            Expr::UnaryOp(ast::ExprUnaryOp { operand, .. }) => self.is_platform_test(operand),
            Expr::Compare(ast::ExprCompare { operands, .. }) => {
                operands.iter().all(|operand| self.is_platform_value(operand) || holds_literals(operand))
                    && operands.iter().any(|operand| self.is_platform_value(operand))
            }
            _ => self.is_platform_value(test),
        }
    }

    // A value read from the platform or the Python version, as `sys.version_info[:2]` or
    // `platform.system().lower()`.
    fn is_platform_value(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Attribute(ast::ExprAttribute { value, .. }) | Expr::Subscript(ast::ExprSubscript { value, .. }) => {
                self.called_in_full(expr).is_some_and(|name| PLATFORM_TESTS.contains(&name.as_str()))
                    || self.is_platform_value(value)
            }
            Expr::Call(ast::ExprCall { func, arguments, .. }) => {
                self.is_platform_value(func)
                    && arguments.args.iter().all(holds_literals)
                    && arguments.keywords.is_empty()
            }
            _ => false,
        }
    }

    pub(super) fn raise_statement(&mut self, raise: &'a ast::StmtRaise) {
        let exception = raise.exc.as_deref().and_then(|raised| self.exception(raised));
        self.raises(raise.start(), exception, raise.exc.is_none());
    }

    // An exception that leaves the module's load fails the import, which a lazy import moves to the first use: a
    // `raise`, a failing `assert`, or `sys.exit()`, also in a function of the module the load calls, whose call site's
    // handlers and platform branches decide when the walk returns there.
    pub(super) fn raises(&mut self, at: TextSize, exception: Option<String>, bare: bool) {
        if self.leaves_the_load(exception.as_deref(), bare) {
            self.report(at, Change::Raises { exception, bare });
        }
    }

    // Whether an exception raised where the walk is leaves the load: outside a platform branch and any handler that
    // catches it, and, in a function of the module, outside a branch, which mostly checks what the call passes.
    pub(super) fn leaves_the_load(&self, exception: Option<&str>, bare: bool) -> bool {
        self.platform_branches == 0
            && (self.frame.is_none() || self.conditional == 0)
            && !if bare { self.handlers.catches_again() } else { self.handlers.catches(exception) }
    }
}

impl<'a> Catching<'a> for AtLoad<'a> {
    type Class = String;

    fn class(&self, expr: &Expr) -> Option<String> {
        self.called_in_full(expr)
    }

    fn handlers(&mut self) -> &mut Handlers<String> {
        &mut self.handlers
    }

    fn visit_clause(&mut self, handler: &'a ast::ExceptHandler) {
        self.conditional += 1;
        self.visit_except_handler(handler);
        self.conditional -= 1;
    }
}
