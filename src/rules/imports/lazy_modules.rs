use std::fmt;

use ruff_diagnostics::Edit;
use ruff_python_ast::{self as ast, Expr, Stmt, StringFlags};
use ruff_python_trivia::has_leading_content;
use ruff_source_file::LineRanges;
use ruff_text_size::{Ranged, TextRange, TextSize};

use crate::lint::checker::Checker;
use crate::project::{lazy_modules_value, listed_entries, may_name};
use crate::rules::edits::above_comments;
use crate::semantic::future_import;
use crate::syntax::statement_index;
use crate::syntax::{alias_binding, alias_root_binding, is_lazy, is_type_checking_name};

// A normal CPython 3.15 startup already loads these modules. Use a fixed list independent of the linter's platform.
const LOADED_AT_STARTUP: [&str; 16] = [
    "abc",
    "builtins",
    "codecs",
    "encodings",
    "encodings.aliases",
    "encodings.utf_8",
    "errno",
    "genericpath",
    "marshal",
    "os",
    "os.path",
    "site",
    "stat",
    "sys",
    "time",
    "zipimport",
];

pub(super) use crate::project::{ListedEntry as Entry, ListedModule as Module};

impl Module {
    pub(super) fn is_loaded_at_startup(&self) -> bool {
        matches!(self, Self::Absolute(name) if LOADED_AT_STARTUP.contains(&name.as_str()))
    }

    // `__spec__.parent` keeps the entry valid if the enclosing package moves.
    pub(super) fn entry(&self, quote: char) -> String {
        let other = if quote == '"' { '\'' } else { '"' };
        match self {
            Self::Absolute(name) => format!("{quote}{name}{quote}"),
            Self::Relative { level, name } => {
                let parent = if *level == 1 {
                    "__spec__.parent".to_owned()
                } else {
                    format!("__spec__.parent.rsplit({other}.{other}, {})[0]", level - 1)
                };
                let suffix = if name.is_empty() { String::new() } else { format!(".{name}") };
                format!("f{quote}{{{parent}}}{suffix}{quote}")
            }
        }
    }
}

impl fmt::Display for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absolute(name) => f.write_str(name),
            Self::Relative { level, name } => write!(f, "{}{name}", ".".repeat(*level as usize)),
        }
    }
}

pub(super) enum Declaration<'a> {
    Absent,
    // Built at run time, or changed after its assignment, so the modules it holds are unknown.
    Unknown,
    Listed(LazyList<'a>),
}

pub(super) struct LazyList<'a> {
    pub(super) stmt: &'a Stmt,
    pub(super) value: &'a Expr,
    pub(super) entries: Vec<Entry<'a>>,
}

// A comment at the end of an item's line moves with the item.
pub(super) struct Item {
    pub(super) text: String,
    pub(super) comment: Option<String>,
}

pub(super) fn declaration<'c, 'a>(checker: &'c Checker<'a>) -> &'c Declaration<'a> {
    checker.state().lazy().declaration.get_or_init(|| declared(checker))
}

// Another reference to `__lazy_modules__` could mutate the collection.
fn declared<'a>(checker: &Checker<'a>) -> Declaration<'a> {
    // Counting the name's tokens maps every name of the file, which most files, never naming it, can skip.
    if !may_name(checker.source, "__lazy_modules__") {
        return Declaration::Absent;
    }
    let mentions = checker.name_token_count("__lazy_modules__");
    if mentions == 0 {
        return Declaration::Absent;
    }
    let Some((stmt, value)) = checker.body().iter().find_map(|stmt| Some((stmt, lazy_modules_value(stmt)?))) else {
        return Declaration::Unknown;
    };
    match listed_entries(value) {
        Some(entries) if mentions == 1 => Declaration::Listed(LazyList { stmt, value, entries }),
        _ => Declaration::Unknown,
    }
}

impl LazyList<'_> {
    pub(super) fn quote(&self, checker: &Checker) -> char {
        self.entries
            .iter()
            .find_map(|entry| entry.expr.as_string_literal_expr()?.value.iter().next())
            .map_or_else(|| checker.stylist.quote().as_char(), |part| part.flags.quote_style().as_char())
    }

    // Only a trailing comment on an entry's own line can reliably move with it.
    pub(super) fn items(&self, checker: &Checker) -> Option<Vec<Item>> {
        let source = checker.source;
        let items: Vec<Item> = self
            .entries
            .iter()
            .map(|entry| {
                let range = entry.expr.range();
                let comment = checker.trailing_comment(range).filter(|comment| {
                    !has_leading_content(range.start(), source)
                        && matches!(source[TextRange::new(range.end(), comment.start())].trim(), "" | ",")
                });
                Item {
                    text: checker.text(range).to_owned(),
                    comment: comment.map(|comment| checker.text(comment).to_owned()),
                }
            })
            .collect();
        let carried = items.iter().filter(|item| item.comment.is_some()).count();
        (checker.comment_ranges().comments_in_range(self.value.range()).len() == carried).then_some(items)
    }

    pub(super) fn replacement(&self, checker: &Checker, items: &[Item]) -> Option<Edit> {
        let brackets = match self.value {
            Expr::List(_) => ("[", "]"),
            Expr::Set(_) if !items.is_empty() => ("{", "}"),
            Expr::Tuple(tuple) if tuple.parenthesized => ("(", ")"),
            _ => return None,
        };
        let source = checker.source;
        let layout = Layout {
            brackets,
            single_tuple: self.value.is_tuple_expr() && items.len() == 1,
            base: checker.indentation(self.stmt),
            used: usize::from(self.value.start() - source.line_start(self.value.start()))
                + usize::from(source.line_end(self.value.end()) - self.value.end()),
            spans_lines: source.contains_line_break(self.value.range()),
        };
        Some(Edit::range_replacement(layout.text(checker, items), self.value.range()))
    }
}

pub(super) struct Layout<'a> {
    pub(super) brackets: (&'a str, &'a str),
    pub(super) single_tuple: bool,
    pub(super) base: &'a str,
    pub(super) used: usize,
    pub(super) spans_lines: bool,
}

impl Layout<'_> {
    // Keep a multiline layout for long lists and comments so `ruff format` can preserve it.
    pub(super) fn text(&self, checker: &Checker, items: &[Item]) -> String {
        let (open, close) = self.brackets;
        let inline = format!(
            "{open}{}{}{close}",
            items.iter().map(|item| item.text.as_str()).collect::<Vec<_>>().join(", "),
            if self.single_tuple { "," } else { "" }
        );
        if !self.spans_lines
            && items.iter().all(|item| item.comment.is_none())
            && self.used + inline.len() <= checker.settings.from_ruff.line_width
        {
            return inline;
        }
        let indent = checker.stylist.indentation().as_str();
        let eol = checker.line_ending();
        let lines = items.iter().fold(String::new(), |text, item| {
            let comment = item.comment.as_ref().map_or_else(String::new, |comment| format!("  {comment}"));
            text + self.base + indent + &item.text + "," + &comment + eol
        });
        format!("{open}{eol}{lines}{}{close}", self.base)
    }
}

// Plain names sort first, then the `__spec__.parent` entries, as a line sort in an editor puts `"` before `f"`.
pub(super) fn sort_key(text: &str) -> (bool, &str) {
    let body = text.trim_start_matches(|char: char| char.is_ascii_alphabetic());
    let fstring = text[..text.len() - body.len()].contains(['f', 'F']);
    let inner = ["\"\"\"", "'''", "\"", "'"]
        .into_iter()
        .find_map(|quote| body.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote)))
        .unwrap_or(body);
    (fstring, inner)
}

pub(super) struct ModuleImport<'a> {
    pub(super) stmt: &'a Stmt,
    pub(super) top: bool,
    // Imports in a `try` body or handler stay eager even when listed.
    pub(super) governed: bool,
    pub(super) dead: bool,
}

// Python restricts lazy imports to module scope. Class bodies execute during class creation but cannot defer imports.
pub(super) fn module_imports(body: &[Stmt]) -> Vec<ModuleImport<'_>> {
    let mut imports = Vec::new();
    collect_imports(body, true, true, false, &mut imports);
    imports
}

fn collect_imports<'a>(body: &'a [Stmt], top: bool, governed: bool, dead: bool, imports: &mut Vec<ModuleImport<'a>>) {
    for stmt in body {
        match stmt {
            Stmt::Import(_) | Stmt::ImportFrom(_) => imports.push(ModuleImport { stmt, top, governed, dead }),
            Stmt::If(ast::StmtIf { test, body, elif_else_clauses, .. }) => {
                collect_imports(body, false, governed, dead || is_type_checking_name(test) || is_false(test), imports);
                for clause in elif_else_clauses {
                    let never = clause.test.as_ref().is_some_and(is_false);
                    collect_imports(&clause.body, false, governed, dead || never, imports);
                }
            }
            Stmt::With(ast::StmtWith { body, .. }) => collect_imports(body, false, governed, dead, imports),
            Stmt::For(ast::StmtFor { body, orelse, .. }) | Stmt::While(ast::StmtWhile { body, orelse, .. }) => {
                collect_imports(body, false, governed, dead, imports);
                collect_imports(orelse, false, governed, dead, imports);
            }
            Stmt::Match(ast::StmtMatch { cases, .. }) => {
                for case in cases {
                    collect_imports(&case.body, false, governed, dead, imports);
                }
            }
            Stmt::Try(ast::StmtTry { body, handlers, orelse, finalbody, .. }) => {
                let start = imports.len();
                collect_imports(body, false, false, dead, imports);
                for handler in handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    collect_imports(&handler.body, false, false, dead, imports);
                }
                // The `else` of a `try` with a `finally` still runs inside the `try`.
                collect_imports(orelse, false, governed && finalbody.is_empty(), dead, imports);
                collect_imports(finalbody, false, governed, dead, imports);
                // Python rejects a lazy import anywhere inside a `try` statement, so the module never runs one.
                let kept: Vec<ModuleImport> = imports.drain(start..).filter(|import| !is_lazy(import.stmt)).collect();
                imports.extend(kept);
            }
            _ => {}
        }
    }
}

fn is_false(test: &Expr) -> bool {
    matches!(test, Expr::BooleanLiteral(ast::ExprBooleanLiteral { value: false, .. }))
}

pub(super) struct Imported<'a> {
    pub(super) module: Module,
    pub(super) binding: &'a str,
    pub(super) range: TextRange,
    pub(super) from_import: bool,
}

// Star imports and future imports have no lazy form.
pub(super) fn imported_modules(stmt: &Stmt) -> Vec<Imported<'_>> {
    match stmt {
        Stmt::Import(ast::StmtImport { names, .. }) => names
            .iter()
            .map(|alias| Imported {
                module: Module::Absolute(alias.name.to_string()),
                binding: alias_root_binding(alias),
                range: alias.range,
                from_import: false,
            })
            .collect(),
        Stmt::ImportFrom(ast::StmtImportFrom { module, names, level, range, .. })
            if future_import(stmt).is_none() && names.iter().all(|alias| alias.name.as_str() != "*") =>
        {
            let name = module.as_ref().map_or_else(String::new, ToString::to_string);
            let range = module.as_ref().map_or(*range, Ranged::range);
            let module = if *level == 0 { Module::Absolute(name) } else { Module::Relative { level: *level, name } };
            names
                .iter()
                .map(|alias| Imported {
                    module: module.clone(),
                    binding: alias_binding(alias),
                    range,
                    from_import: true,
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

// Line continuations and whitespace may separate `lazy` from the import keyword.
pub(super) fn lazy_keyword_removal(checker: &Checker, stmt: &Stmt) -> Edit {
    let rest = checker.text(stmt)["lazy".len()..].trim_start_matches([' ', '\t', '\x0c', '\\', '\r', '\n']);
    Edit::deletion(stmt.start(), stmt.end() - TextSize::of(rest))
}

// Keep leading comments attached to the import. Inserting above a shared line could put the list before a future import.
pub(super) fn list_position(checker: &Checker, first: &Stmt) -> Option<TextSize> {
    let position = above_comments(checker, first);
    let body = checker.body();
    let index = statement_index(body, first.start());
    index.checked_sub(1).is_none_or(|previous| body[previous].end() <= position).then_some(position)
}

// A single `from x import a, b` statement names the same module twice.
pub(super) fn distinct_modules(stmt: &Stmt) -> Vec<Imported<'_>> {
    let mut modules: Vec<Imported> = Vec::new();
    for imported in imported_modules(stmt) {
        if modules.iter().all(|seen| seen.module != imported.module) {
            modules.push(imported);
        }
    }
    modules
}

pub(super) fn enclosing_packages(module_path: Option<&[String]>) -> Vec<Module> {
    let parts = module_path.map_or(&[][..], |path| &path[..path.len().saturating_sub(1)]);
    (1..=parts.len()).map(|end| Module::Absolute(parts[..end].join("."))).collect()
}
