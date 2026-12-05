use ruff_python_ast::helpers::ReturnStatementVisitor;
use ruff_python_ast::statement_visitor::StatementVisitor;
use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, Expr, Stmt};

use crate::syntax::{last_segment, target_names};

// The builtins whose call returns a new object, which a function may change without changing anything shared. Each is
// harmless to call; `sorted` is not, since it calls the key function it is given.
pub(super) const FRESH_CONSTRUCTORS: [&str; 7] = ["bytearray", "bytes", "dict", "frozenset", "list", "set", "tuple"];

pub(in crate::project::facts) fn binds_name(stmt: &Stmt, name: &str) -> bool {
    match stmt {
        Stmt::FunctionDef(ast::StmtFunctionDef { name: bound, .. })
        | Stmt::ClassDef(ast::StmtClassDef { name: bound, .. }) => bound == name,
        Stmt::Assign(ast::StmtAssign { targets, .. }) => {
            targets.iter().flat_map(target_names).any(|bound| bound == name)
        }
        Stmt::AnnAssign(ast::StmtAnnAssign { target, .. }) | Stmt::AugAssign(ast::StmtAugAssign { target, .. }) => {
            target_names(target).contains(&name)
        }
        _ => false,
    }
}

pub(in crate::project::facts) fn is_container_display(value: &Expr) -> bool {
    matches!(
        value,
        Expr::List(_) | Expr::Dict(_) | Expr::Set(_) | Expr::ListComp(_) | Expr::DictComp(_) | Expr::SetComp(_)
    )
}

const IMMUTABLE_TYPES: [&str; 5] = ["bool", "bytes", "float", "int", "str"];

// `str`, `None`, a `tuple` or `frozenset` of such values, as `tuple[int, ...]`, and unions of them, as `str | None`: a
// bare `tuple` may hold any object.
pub(super) fn is_immutable_annotation(annotation: &Expr) -> bool {
    match annotation {
        Expr::NoneLiteral(_) => true,
        Expr::Name(name) => IMMUTABLE_TYPES.contains(&name.id.as_str()),
        Expr::Subscript(ast::ExprSubscript { value, slice, .. })
            if value.as_name_expr().is_some_and(|name| matches!(name.id.as_str(), "tuple" | "frozenset")) =>
        {
            immutable_elements(slice)
        }
        Expr::BinOp(ast::ExprBinOp { left, op: ast::Operator::BitOr, right, .. }) => {
            is_immutable_annotation(left) && is_immutable_annotation(right)
        }
        _ => false,
    }
}

// A `dict`, `list`, `set`, `frozenset` or `tuple` of immutable values, or an immutable value, as
// `Final[dict[str, str]]`.
pub(in crate::project::facts) fn holds_builtin_values(annotation: &Expr) -> bool {
    let Expr::Subscript(ast::ExprSubscript { value, slice, .. }) = annotation else {
        return is_immutable_annotation(annotation);
    };
    match last_segment(value) {
        Some("Final") => holds_builtin_values(slice),
        Some("dict" | "list" | "set" | "frozenset" | "tuple") => immutable_elements(slice),
        _ => false,
    }
}

// The type arguments of a container annotation, each immutable, with `...` for a tuple's repeated element.
fn immutable_elements(slice: &Expr) -> bool {
    match slice {
        Expr::Tuple(ast::ExprTuple { elts, .. }) => {
            elts.iter().all(|element| element.is_ellipsis_literal_expr() || is_immutable_annotation(element))
        }
        element => is_immutable_annotation(element),
    }
}

// A value no other object holds yet: a display, a comprehension or a literal, or a builtin that copies.
pub(super) fn is_fresh(value: &Expr) -> bool {
    match value {
        Expr::ListComp(_)
        | Expr::DictComp(_)
        | Expr::SetComp(_)
        | Expr::NumberLiteral(_)
        | Expr::BooleanLiteral(_)
        | Expr::NoneLiteral(_) => true,
        Expr::Call(ast::ExprCall { func, .. }) => {
            func.as_name_expr().is_some_and(|name| FRESH_CONSTRUCTORS.contains(&name.id.as_str()))
        }
        _ => is_display(value),
    }
}

// How often a body reads and binds a name other than by a `def`, in its own statements and nested ones, and how often
// it reads the name only to store it as an attribute or an item.
pub(super) struct NameUses<'n> {
    name: &'n str,
    pub(super) loads: usize,
    pub(super) stores: usize,
    pub(super) kept: usize,
}

impl<'n> NameUses<'n> {
    pub(super) fn of(body: &[Stmt], name: &'n str) -> Self {
        let mut uses = Self { name, loads: 0, stores: 0, kept: 0 };
        uses.visit_body(body);
        uses
    }
}

impl<'a> Visitor<'a> for NameUses<'_> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        // Setting an attribute on the function, as its `__name__`, lets nothing else hold it.
        if let Expr::Attribute(ast::ExprAttribute { value, ctx, .. }) = expr
            && !ctx.is_load()
            && value.as_name_expr().is_some_and(|value| value.id == self.name)
        {
            return;
        }
        if let Expr::Name(name) = expr
            && name.id == self.name
        {
            if name.ctx.is_load() {
                self.loads += 1;
            } else {
                self.stores += 1;
            }
        }
        visitor::walk_expr(self, expr);
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Global(ast::StmtGlobal { names, .. }) | Stmt::Nonlocal(ast::StmtNonlocal { names, .. }) = stmt
            && names.iter().any(|name| name == self.name)
        {
            self.stores += 1;
        }
        if let Stmt::Assign(ast::StmtAssign { targets, value, .. }) = stmt
            && value.as_name_expr().is_some_and(|value| value.id == self.name)
            && targets.iter().all(|target| target.is_attribute_expr() || target.is_subscript_expr())
        {
            self.kept += 1;
        }
        visitor::walk_stmt(self, stmt);
    }
}

// What the one assignment of a body's own statements gives `name`, when the body binds it nowhere else.
pub(super) fn sole_assignment<'b>(body: &'b [Stmt], name: &str) -> Option<&'b Expr> {
    (NameUses::of(body, name).stores == 1).then_some(())?;
    body.iter().find_map(|statement| match statement {
        Stmt::Assign(ast::StmtAssign { targets, value, .. })
            if matches!(&targets[..], [Expr::Name(target)] if target.id == name) =>
        {
            Some(&**value)
        }
        _ => None,
    })
}

// The `return` statements of a function's own body, outside the functions and classes it defines.
pub(super) fn returns_of(function: &ast::StmtFunctionDef) -> Vec<&ast::StmtReturn> {
    let mut visitor = ReturnStatementVisitor::default();
    visitor.visit_body(&function.body);
    visitor.returns
}

pub(super) fn is_display(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::StringLiteral(_)
            | Expr::BytesLiteral(_)
            | Expr::FString(_)
            | Expr::List(_)
            | Expr::Dict(_)
            | Expr::Set(_)
            | Expr::Tuple(_)
    )
}
