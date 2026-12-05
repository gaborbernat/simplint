use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, Stmt};
use rustc_hash::FxHashSet;

use crate::lint::checker::Checker;
use crate::syntax::{
    NamespaceKey, ScopedWalk, is_namespace_call, namespace_key, visit_class_header, visit_function_header,
};

// The names a module writes through `globals()`, or through `vars()` and `locals()` with no argument at module level.
// A computed key, or an `update`, `setdefault` or `pop` of that dict, may set any name, so the module's names cannot be
// listed.
pub(super) struct GlobalsWrites<'a, 'c> {
    checker: &'c Checker<'a>,
    names: FxHashSet<&'a str>,
    any: bool,
    scopes: u32,
}

impl<'a, 'c> GlobalsWrites<'a, 'c> {
    pub(super) fn of(checker: &'c Checker<'a>) -> Self {
        let mut writes = Self { checker, names: FxHashSet::default(), any: false, scopes: 0 };
        writes.visit_body(checker.body());
        writes
    }

    pub(super) fn writes(&self, name: &str) -> bool {
        self.any || self.names.contains(name)
    }

    fn is_builtin(&self, func: &Expr, name: &str) -> bool {
        self.checker.semantic().is_builtin(func, name)
    }
}

impl<'a> ScopedWalk<'a> for GlobalsWrites<'a, '_> {
    fn scopes(&mut self) -> &mut u32 {
        &mut self.scopes
    }
}

impl<'a> Visitor<'a> for GlobalsWrites<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                if let Some(type_params) = &function.type_params {
                    self.visit_type_params(type_params);
                }
                visit_function_header(self, function);
                self.scoped_body(&function.body);
            }
            Stmt::ClassDef(class) => {
                if let Some(type_params) = &class.type_params {
                    self.visit_type_params(type_params);
                }
                visit_class_header(self, class);
                self.scoped_body(&class.body);
            }
            _ => visitor::walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        let is_builtin = |func: &Expr, name: &str| self.is_builtin(func, name);
        match expr {
            Expr::Lambda(lambda) => return self.visit_lambda(lambda),
            _ if let Some(key) = namespace_key(expr, self.scopes == 0, is_builtin) => match key {
                NamespaceKey::Name(name) => _ = self.names.insert(name),
                NamespaceKey::Computed(_) => self.any = true,
            },
            Expr::Call(ast::ExprCall { func, .. }) => {
                if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = func.as_ref()
                    && matches!(attr.as_str(), "update" | "setdefault" | "pop")
                    && is_namespace_call(value, self.scopes == 0, is_builtin)
                {
                    self.any = true;
                }
            }
            _ => {}
        }
        visitor::walk_expr(self, expr);
    }
}
