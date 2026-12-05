use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, Stmt};
use ruff_text_size::Ranged;

use super::Parts;
use crate::syntax::{IMPORT_ERROR_CATCHERS, Lines, handles_import_error, imported_module, last_segment};

// An import that expects the module it names may be missing: inside a `try` whose handler catches `ImportError`, or a
// `with contextlib.suppress(ImportError)`.
#[derive(Clone, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(in crate::project) struct ImportGuard {
    pub(in crate::project) module: String,
    pub(in crate::project) line: u32,
    pub(in crate::project) at_load: bool,
}

// Only the load-effect rules ask which imports a file guards.
pub(super) fn import_guards(
    parts: Parts,
    body: &[Stmt],
    source: &str,
    module_path: Option<&[String]>,
) -> Vec<ImportGuard> {
    if !parts.has(Parts::LOAD_EFFECTS) {
        return Vec::new();
    }
    let mut guards = Guards { lines: Lines::new(source), module_path, depth: 0, at_load: true, found: Vec::new() };
    guards.visit_body(body);
    guards.found
}

// The visitor meets the imports in source order, as `Lines` asks.
struct Guards<'s> {
    lines: Lines<'s>,
    module_path: Option<&'s [String]>,
    depth: usize,
    at_load: bool,
    found: Vec<ImportGuard>,
}

impl Guards<'_> {
    fn guarded(&mut self, body: &[Stmt]) {
        self.depth += 1;
        self.visit_body(body);
        self.depth -= 1;
    }

    fn found(&mut self, module: String, stmt: &Stmt) {
        let line = self.lines.at(stmt.start());
        self.found.push(ImportGuard { module, line, at_load: self.at_load });
    }
}

impl<'a> Visitor<'a> for Guards<'_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Try(ast::StmtTry { body, handlers, orelse, finalbody, .. }) if handles_import_error(handlers) => {
                self.guarded(body);
                for handler in handlers {
                    self.visit_except_handler(handler);
                }
                self.visit_body(orelse);
                self.visit_body(finalbody);
            }
            Stmt::With(ast::StmtWith { items, body, .. })
                if items.iter().any(|item| suppresses_missing_modules(&item.context_expr)) =>
            {
                self.guarded(body);
            }
            // A function's body runs when it is called, outside the `try` around its definition.
            Stmt::FunctionDef(_) => {
                let (depth, at_load) = (std::mem::take(&mut self.depth), std::mem::replace(&mut self.at_load, false));
                visitor::walk_stmt(self, stmt);
                (self.depth, self.at_load) = (depth, at_load);
            }
            Stmt::Import(ast::StmtImport { names, .. }) if self.depth > 0 => {
                for alias in names {
                    self.found(alias.name.to_string(), stmt);
                }
            }
            Stmt::ImportFrom(import) if self.depth > 0 => {
                if let Some(module) = imported_module(self.module_path, import) {
                    self.found(module, stmt);
                }
            }
            _ => visitor::walk_stmt(self, stmt),
        }
    }
}

// `suppress(...)` or `contextlib.suppress(...)` of a class that catches the `ImportError` a missing module raises.
fn suppresses_missing_modules(expr: &Expr) -> bool {
    let Expr::Call(ast::ExprCall { func, arguments, .. }) = expr else {
        return false;
    };
    let suppress = match func.as_ref() {
        Expr::Name(name) => name.id.as_str() == "suppress",
        Expr::Attribute(ast::ExprAttribute { value, attr, .. }) => {
            attr.as_str() == "suppress" && value.as_name_expr().is_some_and(|name| name.id.as_str() == "contextlib")
        }
        _ => false,
    };
    suppress
        && arguments
            .args
            .iter()
            .any(|argument| last_segment(argument).is_some_and(|name| IMPORT_ERROR_CATCHERS.contains(&name)))
}

// Whether an `except` clause names `ImportError` or `ModuleNotFoundError` itself, as the fallback for a missing module
// does, rather than a base that catches it among others.
pub(super) fn names_import_error(handled: &Expr) -> bool {
    let is_import_error =
        |expr: &Expr| last_segment(expr).is_some_and(|name| matches!(name, "ImportError" | "ModuleNotFoundError"));
    match handled {
        Expr::Tuple(ast::ExprTuple { elts, .. }) => elts.iter().any(is_import_error),
        _ => is_import_error(handled),
    }
}
