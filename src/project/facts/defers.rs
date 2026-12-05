use std::borrow::Cow;

use memchr::memmem;
use ruff_python_ast::helpers::resolve_imported_module_path;
use ruff_python_ast::{self as ast, ConversionFlag, Expr, InterpolatedStringElement, Stmt};
use unicode_normalization::UnicodeNormalization;

// What a source may make lazy, which decides whether a run needs load facts: an import it defers, or one a
// `TYPE_CHECKING` test guards, which `up-type-checking-lazy-import` makes lazy.
#[derive(Clone, Copy, Default, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(crate) struct Deferral {
    pub(crate) defers: bool,
    pub(crate) guards: bool,
}

impl Deferral {
    pub(crate) fn of(source: &str) -> Self {
        Self { defers: may_defer(source), guards: may_name(source, "TYPE_CHECKING") }
    }

    pub(crate) fn needs_facts(self, checks_deferred: bool, makes_guarded_lazy: bool) -> bool {
        checks_deferred && self.defers || makes_guarded_lazy && self.guards
    }
}

// Whether the source may defer an import: it names `__lazy_modules__`, or holds `lazy` as a word on its own followed by
// `import` or `from`. A run whose files all fail this check has no lazy import for the load-effect rules to look at.
// The check may pass a file without one, which only costs collecting facts nobody reads, but never fails one with one:
// Python separates `lazy` from the keyword after it only by spaces, tabs, form feeds and backslash continuations, and
// the statement may sit after a `;`, at any indentation or after a byte order mark, none of which the check looks at.
// Soft keywords match as written, not NFKC-normalized as names are.
fn may_defer(source: &str) -> bool {
    let bytes = source.as_bytes();
    may_name(source, "__lazy_modules__")
        || memmem::find_iter(bytes, b"lazy").any(|at| {
            let word_start = at == 0 || !is_word(bytes[at - 1]);
            word_start && !in_comment_line(bytes, at) && keyword_follows(&bytes[at + b"lazy".len()..])
        })
}

// Whether the source may hold the ASCII identifier `name`: Python reads an identifier NFKC-normalized, so one spelled
// with other characters, such as fullwidth letters, is the same name. NFKC deletes no character and turns an ASCII one
// only into one that is not, by composing it with a mark, so the normalized source can hold the name where the bytes
// do not only through a character whose own normal form gives one of the name's characters. Normalizing just then
// keeps files with other text, such as accents or an ellipsis, from paying for it.
pub(crate) fn may_name(source: &str, name: &str) -> bool {
    memmem::find(source.as_bytes(), name.as_bytes()).is_some()
        || !source.is_ascii()
            && source.chars().any(|character| gives_name_character(character, name))
            && source.nfkc().collect::<String>().contains(name)
}

fn gives_name_character(character: char, name: &str) -> bool {
    !character.is_ascii() && std::iter::once(character).nfkc().any(|normal| normal.is_ascii() && name.contains(normal))
}

// A physical line whose first character past the indentation is `#` is a comment to its end, and a backslash there
// continues nothing. A `#` later in a line may sit in a string, so it proves nothing.
fn in_comment_line(bytes: &[u8], at: usize) -> bool {
    let start = memchr::memrchr2(b'\n', b'\r', &bytes[..at]).map_or(0, |end| end + 1);
    bytes[start..at].iter().find(|byte| !matches!(byte, b' ' | b'\t' | b'\x0c')) == Some(&b'#')
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn keyword_follows(rest: &[u8]) -> bool {
    let mut at = 0;
    loop {
        match rest.get(at..) {
            Some([b' ' | b'\t' | b'\x0c', ..]) => at += 1,
            Some([b'\\', b'\r', b'\n', ..]) => at += 3,
            Some([b'\\', b'\r' | b'\n', ..]) => at += 2,
            _ => break,
        }
    }
    at > 0 && (rest[at..].starts_with(b"import") || rest[at..].starts_with(b"from"))
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum ListedModule {
    Absolute(String),
    // `level` packages up from the file, as `from ..name import x` or `f"{__spec__.parent}.name"` spell it.
    Relative { level: u32, name: String },
}

impl ListedModule {
    // CPython compares `__lazy_modules__` with absolute names, so a relative module resolves against the file's package
    // when the file has one.
    pub(crate) fn resolve(self, module_path: Option<&[String]>) -> Self {
        let Self::Relative { level, name } = self else {
            return self;
        };
        let resolved = resolve_imported_module_path(level, (!name.is_empty()).then_some(name.as_str()), module_path)
            .map(Cow::into_owned);
        resolved.map_or(Self::Relative { level, name }, Self::Absolute)
    }
}

pub(crate) struct ListedEntry<'a> {
    pub(crate) expr: &'a Expr,
    pub(crate) module: ListedModule,
    // Written as a relative name such as `".helper"`, which no import's absolute name equals.
    pub(crate) written_relative: bool,
}

// The modules a module-level `__lazy_modules__` assignment lists by their absolute names, which CPython compares each
// import with.
pub(crate) fn listed_modules(stmt: &Stmt, module_path: Option<&[String]>) -> Option<Vec<String>> {
    let entries = listed_entries(lazy_modules_value(stmt)?)?;
    let absolute = entries.into_iter().filter(|entry| !entry.written_relative).filter_map(|entry| {
        match entry.module.resolve(module_path) {
            ListedModule::Absolute(name) => Some(name),
            ListedModule::Relative { .. } => None,
        }
    });
    Some(absolute.collect())
}

// The entries of a list, tuple or set literal, when each is a module name simplint can read.
pub(crate) fn listed_entries(value: &Expr) -> Option<Vec<ListedEntry<'_>>> {
    let (Expr::List(ast::ExprList { elts, .. })
    | Expr::Tuple(ast::ExprTuple { elts, .. })
    | Expr::Set(ast::ExprSet { elts, .. })) = value
    else {
        return None;
    };
    elts.iter().map(entry).collect()
}

pub(crate) fn lazy_modules_value(stmt: &Stmt) -> Option<&Expr> {
    let (target, value) = match stmt {
        Stmt::Assign(ast::StmtAssign { targets, value, .. }) => match targets.as_slice() {
            [target] => (target, value),
            _ => return None,
        },
        Stmt::AnnAssign(ast::StmtAnnAssign { target, value: Some(value), .. }) => (target.as_ref(), value),
        _ => return None,
    };
    target.as_name_expr().filter(|name| name.id.as_str() == "__lazy_modules__").map(|_| value.as_ref())
}

fn entry(expr: &Expr) -> Option<ListedEntry<'_>> {
    match expr {
        Expr::StringLiteral(literal) => {
            let value = literal.value.to_str();
            let name = value.trim_start_matches('.');
            let level = u32::try_from(value.len() - name.len()).unwrap_or(u32::MAX);
            let written_relative = level > 0;
            let module = if written_relative {
                ListedModule::Relative { level, name: name.to_owned() }
            } else {
                ListedModule::Absolute(value.to_owned())
            };
            Some(ListedEntry { expr, module, written_relative })
        }
        Expr::FString(fstring) => Some(ListedEntry { expr, module: spec_module(fstring)?, written_relative: false }),
        _ => None,
    }
}

// `f"{__spec__.parent}.name"`, the spelling flake8-lazy gives a relative import, or `f"{__spec__.parent}"` for the
// package itself.
fn spec_module(fstring: &ast::ExprFString) -> Option<ListedModule> {
    let mut parts = fstring.value.iter();
    let (Some(ast::FStringPartRef::FString(part)), None) = (parts.next(), parts.next()) else {
        return None;
    };
    let (parent, name) = match &*part.elements {
        [InterpolatedStringElement::Interpolation(parent)] => (parent, ""),
        [InterpolatedStringElement::Interpolation(parent), InterpolatedStringElement::Literal(rest)] => {
            (parent, rest.value.strip_prefix('.').filter(|name| !name.is_empty())?)
        }
        _ => return None,
    };
    if parent.debug_text.is_some() || parent.conversion != ConversionFlag::None || parent.format_spec.is_some() {
        return None;
    }
    Some(ListedModule::Relative { level: spec_parent_level(&parent.expression)?, name: name.to_owned() })
}

// `__spec__.parent` names the containing package. Splitting off `n` trailing components names an ancestor.
fn spec_parent_level(expr: &Expr) -> Option<u32> {
    if is_spec_parent(expr) {
        return Some(1);
    }
    let Expr::Subscript(ast::ExprSubscript { value, slice, .. }) = expr else {
        return None;
    };
    let Expr::Call(ast::ExprCall { func, arguments, .. }) = value.as_ref() else {
        return None;
    };
    let Expr::Attribute(ast::ExprAttribute { value: receiver, attr, .. }) = func.as_ref() else {
        return None;
    };
    let [Expr::StringLiteral(separator), Expr::NumberLiteral(ast::ExprNumberLiteral { value: count, .. })] =
        &*arguments.args
    else {
        return None;
    };
    let guarded = matches!(receiver.as_ref(), Expr::BoolOp(ast::ExprBoolOp { op: ast::BoolOp::Or, values, .. })
        if matches!(values.as_slice(), [parent, Expr::StringLiteral(empty)]
            if is_spec_parent(parent) && empty.value.is_empty()));
    let first = slice.as_number_literal_expr().and_then(|index| index.value.as_int()).and_then(ast::Int::as_u8);
    if attr.as_str() != "rsplit"
        || !arguments.keywords.is_empty()
        || separator.value.to_str() != "."
        || first != Some(0)
        || !(guarded || is_spec_parent(receiver))
    {
        return None;
    }
    count.as_int().and_then(ast::Int::as_u8).map(|count| u32::from(count) + 1)
}

fn is_spec_parent(expr: &Expr) -> bool {
    matches!(expr, Expr::Attribute(ast::ExprAttribute { value, attr, .. })
        if attr.as_str() == "parent" && value.as_name_expr().is_some_and(|name| name.id.as_str() == "__spec__"))
}

#[cfg(test)]
mod tests {
    use test_case::test_case;

    use super::may_defer;

    #[test_case("lazy import json\n", true ; "statement")]
    #[test_case("lazy from json import dumps\n", true ; "from_statement")]
    #[test_case("lazy\timport json\n", true ; "tab")]
    #[test_case("lazy\x0cimport json\n", true ; "form_feed")]
    #[test_case("lazy \\\nimport json\n", true ; "continuation")]
    #[test_case("lazy\\\r\nimport json\n", true ; "continuation_crlf")]
    #[test_case("lazy\\\rimport json\n", true ; "continuation_cr")]
    #[test_case("x = 1; lazy import json\n", true ; "after_a_semicolon")]
    #[test_case("try:\n    lazy import json\nexcept ImportError:\n    pass\n", true ; "indented")]
    #[test_case("\u{feff}lazy import json\n", true ; "byte_order_mark")]
    #[test_case("__lazy_modules__ = [\"json\"]\n", true ; "declaration")]
    #[test_case("import json\n", false ; "eager_import")]
    #[test_case("lazy = 1\nimport json\n", false ; "lazy_as_a_name")]
    #[test_case("lazyimport = 1\n", false ; "no_separator")]
    #[test_case("is_lazy import_name\n", false ; "inside_a_word")]
    #[test_case("lazy", false ; "at_the_end")]
    #[test_case("__\u{ff4c}azy_modules__ = [\"json\"]\n", true ; "declaration_spelled_fullwidth")]
    #[test_case("x = \"\u{e9}\u{2026}\"\nimport json\n", false ; "other_text_not_ascii")]
    #[test_case("x = \"\u{ff4c}\"\nimport json\n", false ; "fullwidth_letter_elsewhere")]
    #[test_case("def f():\n    # lazy import to keep startup fast\n    import json\n", false ; "comment_line")]
    #[test_case("x = \"#\"; lazy import json\n", true ; "after_a_hash_in_a_string")]
    #[test_case("x = 1  # comment\nlazy import json\n", true ; "after_a_comment_line")]
    fn may_defer_finds_every_lazy_import(source: &str, expected: bool) {
        assert_eq!(may_defer(source), expected);
    }
}
