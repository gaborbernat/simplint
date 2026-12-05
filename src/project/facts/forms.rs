// The dunder methods a statement's or an expression's form calls on an object, by the expression that holds it. The
// module-level walk and the function body walk both read forms through these, so they agree on what a form runs.
use ruff_python_ast::{
    self as ast, CmpOp, ConversionFlag, Expr, ExprContext, InterpolatedStringElement, Stmt, UnaryOp,
};

use super::protocols::{Comparison, Protocol, Side};
use crate::project::facts::harmless_table::harmless_callable;
use crate::syntax::{OPERATOR_DUNDERS, elements};

// Iterating an object calls its `__iter__`, then `__next__` on what that returns.
pub(in crate::project) const ITERATE: &[Protocol] = &[Protocol::Iter, Protocol::Next];
const ENTER: &[Protocol] = &[Protocol::Enter, Protocol::Exit];
pub(in crate::project) const TRUTH: &[Protocol] = &[Protocol::Bool];
pub(in crate::project) const HASH: &[Protocol] = &[Protocol::Hash];
const KEY: &[Protocol] = &[Protocol::Hash, Protocol::Index];
// Sorting, `max()` and `min()` compare, either side of each comparison asking its own or the reflected method.
pub(in crate::project) const ORDER: &[Protocol] =
    &[Protocol::Compare(Comparison::Lt), Protocol::Compare(Comparison::Gt)];
const EQUAL: &[Protocol] = &[Protocol::Compare(Comparison::Eq)];
pub(in crate::project) const INDEX: &[Protocol] = &[Protocol::Index];
const STR: &[Protocol] = &[Protocol::Str];
const GET_ITEM: &[Protocol] = &[Protocol::GetItem];
// Taking a mapping's items calls its `keys`, then reads each key.
pub(in crate::project) const MAPPING: &[Protocol] = &[Protocol::Keys, Protocol::GetItem];
const ANY: &[Protocol] = &[Protocol::Any];

// Callables outside the run, harmless or not, that run a dunder on what they are given: `print()` converts each
// argument as `str()` does, and the `copy` functions run an object's own copy hook.
const CONVERTING_CALLS: [(&str, &[Protocol]); 3] =
    [("builtins.print", STR), ("copy.copy", &[Protocol::Copy]), ("copy.deepcopy", &[Protocol::DeepCopy])];

// The methods of builtin containers and strings that iterate their first argument, as `",".join(items)` does, and those
// that format every argument.
const ITERATING_METHODS: [&str; 12] = [
    "difference",
    "extend",
    "fromkeys",
    "intersection",
    "isdisjoint",
    "issubset",
    "issuperset",
    "join",
    "symmetric_difference",
    "union",
    "update",
    "writelines",
];
const FORMATTING_METHODS: [&str; 2] = ["format", "format_map"];

// The methods of builtin containers that keep or give back the argument at a place as it is, when it is the last:
// `list.append()` and `list.insert()` the item, `dict.get()`, `dict.pop()` and `dict.setdefault()` the default.
const KEPT_ARGUMENTS: [(&str, usize); 5] = [("append", 0), ("get", 1), ("insert", 1), ("pop", 1), ("setdefault", 1)];

// `for` iterates, `with` enters and exits, assigning to several targets unpacks by iterating, a test asks the truth of
// its value, and an augmented assignment runs the target's in-place operator and the value's reflected one.
pub(super) fn statement_forms(stmt: &Stmt) -> Vec<(&Expr, &'static [Protocol])> {
    match stmt {
        Stmt::For(ast::StmtFor { iter, is_async: false, .. }) => vec![(iter, ITERATE)],
        Stmt::With(ast::StmtWith { items, is_async: false, .. }) => {
            items.iter().map(|item| (&item.context_expr, ENTER)).collect()
        }
        Stmt::Assign(ast::StmtAssign { targets, value, .. })
            if targets.iter().any(|target| matches!(target, Expr::Tuple(_) | Expr::List(_))) =>
        {
            vec![(value, ITERATE)]
        }
        Stmt::If(ast::StmtIf { test, elif_else_clauses, .. }) => std::iter::once(truth(test))
            .chain(elif_else_clauses.iter().filter_map(|clause| clause.test.as_ref().map(truth)))
            .collect(),
        Stmt::While(ast::StmtWhile { test, .. }) | Stmt::Assert(ast::StmtAssert { test, .. }) => vec![truth(test)],
        Stmt::AugAssign(ast::StmtAugAssign { target, op, value, .. }) => {
            vec![(target, operator(*op, Side::InPlace)), (value, operator(*op, Side::Right))]
        }
        _ => Vec::new(),
    }
}

// Every form an expression runs on the objects it holds, which `called` names in full for a call: an item read, set
// or deleted; `in`; comparisons, operators and truth; hashing a key; formatting; `*` unpacking; and a call of a builtin
// that iterates or converts its argument.
pub(super) fn expression_forms(
    expr: &Expr,
    called: impl Fn(&Expr) -> Option<String>,
) -> Vec<(&Expr, &'static [Protocol])> {
    match expr {
        Expr::Subscript(ast::ExprSubscript { value, slice, ctx, .. }) => {
            let item: &[Protocol] = match ctx {
                ExprContext::Store => &[Protocol::SetItem],
                ExprContext::Del => &[Protocol::DelItem],
                ExprContext::Load | ExprContext::Invalid => &[Protocol::GetItem],
            };
            // A mapping hashes the key and a sequence takes its index, whichever the subscripted object is.
            let key = (!slice.is_slice_expr()).then_some((slice.as_ref(), KEY));
            std::iter::once((value.as_ref(), item)).chain(key).collect()
        }
        Expr::Compare(ast::ExprCompare { ops, operands, .. }) => {
            ops.iter().zip(operands.windows(2)).flat_map(|(op, pair)| compared(*op, &pair[0], &pair[1])).collect()
        }
        Expr::BinOp(ast::ExprBinOp { left, op, right, .. }) => {
            let mut forms =
                vec![(left.as_ref(), operator(*op, Side::Left)), (right.as_ref(), operator(*op, Side::Right))];
            match (op, left.as_ref(), right.as_ref()) {
                // Repeating a sequence takes the count's `__index__`.
                (ast::Operator::Mult, sequence, count) | (ast::Operator::Mult, count, sequence)
                    if is_sequence(sequence) =>
                {
                    forms.push((count, INDEX));
                }
                (ast::Operator::Mod, Expr::StringLiteral(format), arguments) => {
                    forms.extend(percent_formatted(format.value.to_str(), arguments));
                }
                _ => {}
            }
            forms
        }
        Expr::UnaryOp(ast::ExprUnaryOp { op, operand, .. }) => match op {
            UnaryOp::Not => vec![truth(operand)],
            UnaryOp::USub => vec![(operand, &[Protocol::Neg][..])],
            UnaryOp::UAdd => vec![(operand, &[Protocol::Pos][..])],
            UnaryOp::Invert => vec![(operand, &[Protocol::Invert][..])],
        },
        // Every operand but the last decides whether the rest runs.
        Expr::BoolOp(ast::ExprBoolOp { values, .. }) => values.iter().rev().skip(1).map(truth).collect(),
        Expr::If(ast::ExprIf { test, .. }) => vec![truth(test)],
        Expr::Dict(ast::ExprDict { items, .. }) => {
            items.iter().map(|item| item.key.as_ref().map_or((&item.value, MAPPING), |key| (key, HASH))).collect()
        }
        Expr::Set(ast::ExprSet { elts, .. }) => elts.iter().map(|element| (element, HASH)).collect(),
        Expr::DictComp(ast::ExprDictComp { key: Some(key), .. }) => vec![(key, HASH)],
        Expr::SetComp(ast::ExprSetComp { elt, .. }) => vec![(elt, HASH)],
        Expr::FString(ast::ExprFString { value, .. }) => value
            .elements()
            .filter_map(InterpolatedStringElement::as_interpolation)
            .map(|interpolation| {
                let protocol: &[Protocol] = match interpolation.conversion {
                    ConversionFlag::Repr | ConversionFlag::Ascii => &[Protocol::Repr],
                    ConversionFlag::Str => &[Protocol::Str],
                    ConversionFlag::None => &[Protocol::Format],
                };
                (interpolation.expression.as_ref(), protocol)
            })
            .collect(),
        Expr::Starred(ast::ExprStarred { value, ctx: ExprContext::Load, .. }) => vec![(value, ITERATE)],
        Expr::Call(call) => {
            let unpacked = call.arguments.keywords.iter().filter(|keyword| keyword.arg.is_none());
            let mut forms = call_forms(call, called);
            forms.extend(unpacked.map(|keyword| (&keyword.value, MAPPING)));
            forms
        }
        _ => Vec::new(),
    }
}

// A sequence display or literal, which `*` repeats.
fn is_sequence(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::List(_)
            | Expr::ListComp(_)
            | Expr::Tuple(_)
            | Expr::StringLiteral(_)
            | Expr::BytesLiteral(_)
            | Expr::FString(_)
    )
}

// `%` on a string formats each argument by its specifier: the elements of a tuple display in turn, else the one
// operand; a format whose specifiers name their keys reads them from the operand as a mapping.
fn percent_formatted<'e>(format: &str, arguments: &'e Expr) -> Vec<(&'e Expr, &'static [Protocol])> {
    let (conversions, keyed) = specifiers(format);
    if keyed {
        return vec![(arguments, GET_ITEM)];
    }
    match arguments {
        Expr::Tuple(ast::ExprTuple { elts, .. }) => elts.iter().zip(conversions).collect(),
        arguments => conversions.into_iter().take(1).map(|conversion| (arguments, conversion)).collect(),
    }
}

// What each `%` specifier of a format runs on the argument it takes, a `*` width or precision taking one of its own
// by `__index__`, and whether any specifier names its key.
fn specifiers(format: &str) -> (Vec<&'static [Protocol]>, bool) {
    let mut conversions = Vec::new();
    let mut keyed = false;
    let mut chars = format.chars().peekable();
    while let Some(char) = chars.next() {
        if char != '%' {
            continue;
        }
        if chars.next_if_eq(&'(').is_some() {
            keyed = true;
            chars.by_ref().find(|char| *char == ')');
        }
        // Flags, digits, `.` and length modifiers come before the conversion, which ends the specifier.
        for char in chars.by_ref() {
            conversions.push(match char {
                's' => STR,
                'r' | 'a' => &[Protocol::Repr],
                'd' | 'i' | 'u' => &[Protocol::Int],
                '*' | 'o' | 'x' | 'X' | 'c' => INDEX,
                'e' | 'E' | 'f' | 'F' | 'g' | 'G' => &[Protocol::Float],
                '%' => break,
                _ => continue,
            });
            if char != '*' {
                break;
            }
        }
    }
    (conversions, keyed)
}

fn call_forms(call: &ast::ExprCall, called: impl Fn(&Expr) -> Option<String>) -> Vec<(&Expr, &'static [Protocol])> {
    let positional = || call.arguments.args.iter().filter(|argument| !argument.is_starred_expr());
    let name = called(&call.func).or_else(|| literal_type(&call.func, &called));
    // A listed function says what it runs, which a method of the same name, as `os.path.join` beside `str.join`, does
    // not.
    if let Some(flags) = name.as_deref().and_then(harmless_callable) {
        let declared = flags.runs.iter().filter(|runs| !runs.each).flat_map(|runs| {
            let count = if runs.rest { usize::MAX } else { 1 };
            positional().skip(runs.from).take(count).map(|argument| (argument, runs.protocols))
        });
        return declared.chain(any_method(call, flags.exhaustive)).collect();
    }
    if let Some(name) = name
        && let Some((_, protocols)) = CONVERTING_CALLS.iter().find(|(known, _)| *known == name)
    {
        return match name.as_str() {
            "builtins.print" => positional().map(|argument| (argument, *protocols)).collect(),
            // A deep copy copies what a display holds, down to each object that is no display.
            "copy.deepcopy" => positional().take(1).flat_map(copied).map(|argument| (argument, *protocols)).collect(),
            _ => positional().take(1).map(|argument| (argument, *protocols)).collect(),
        };
    }
    let Expr::Attribute(ast::ExprAttribute { value: object, attr, .. }) = call.func.as_ref() else {
        return Vec::new();
    };
    // A template substitutes each placeholder by reading its key from the mapping.
    if matches!(attr.as_str(), "substitute" | "safe_substitute")
        && matches!(object.as_ref(), Expr::Call(made) if called(&made.func).as_deref() == Some("string.Template"))
    {
        return positional().take(1).map(|argument| (argument, GET_ITEM)).collect();
    }
    // `dict.update()` reads a mapping through its `keys`, any other argument by iterating.
    if attr == "update" {
        return positional().take(1).map(|argument| (argument, MAPPING)).collect();
    }
    if ITERATING_METHODS.contains(&attr.as_str()) {
        return positional().take(1).map(|argument| (argument, ITERATE)).collect();
    }
    // A list compares the value it looks for with its elements, and a set hashes what it adds or drops.
    if let Some(protocols) = match attr.as_str() {
        "count" | "index" | "remove" => Some(&[Protocol::Compare(Comparison::Eq)][..]),
        "add" | "discard" => Some(HASH),
        _ => None,
    } {
        return positional().take(1).map(|argument| (argument, protocols)).collect();
    }
    if FORMATTING_METHODS.contains(&attr.as_str()) {
        let keywords = call.arguments.keywords.iter().map(|keyword| &keyword.value);
        return positional().chain(keywords).map(|argument| (argument, &[Protocol::Format][..])).collect();
    }
    Vec::new()
}

// `type(literal)` is the literal's builtin class.
fn literal_type(func: &Expr, called: impl Fn(&Expr) -> Option<String>) -> Option<String> {
    let Expr::Call(ast::ExprCall { func, arguments, .. }) = func else {
        return None;
    };
    let [literal] = &*arguments.args else {
        return None;
    };
    let class = literal_class(literal).filter(|_| called(func).as_deref() == Some("builtins.type"))?;
    Some(format!("builtins.{class}"))
}

// The builtin class of a literal or display, which `__class__` gives without running anything.
pub(super) fn literal_class(literal: &Expr) -> Option<&'static str> {
    Some(match literal {
        Expr::StringLiteral(_) | Expr::FString(_) => "str",
        Expr::BytesLiteral(_) => "bytes",
        Expr::BooleanLiteral(_) => "bool",
        Expr::NumberLiteral(ast::ExprNumberLiteral { value, .. }) => match value {
            ast::Number::Int(_) => "int",
            ast::Number::Float(_) => "float",
            ast::Number::Complex { .. } => "complex",
        },
        Expr::List(_) | Expr::ListComp(_) => "list",
        Expr::Tuple(_) => "tuple",
        Expr::Dict(_) | Expr::DictComp(_) => "dict",
        Expr::Set(_) | Expr::SetComp(_) => "set",
        _ => return None,
    })
}

// What a display holds, its own displays' elements in their place.
fn copied(expr: &Expr) -> Vec<&Expr> {
    elements(expr).map_or_else(|| vec![expr], |held| held.into_iter().flat_map(copied).collect())
}

// The dunder methods a call runs on each element of a container, by the expression that holds the container: a listed
// callable's on an argument, and a list's `sort()` comparing its own.
pub(super) fn element_forms(
    expr: &Expr,
    called: impl Fn(&Expr) -> Option<String>,
) -> Vec<(&Expr, &'static [Protocol])> {
    let Expr::Call(call) = expr else {
        return Vec::new();
    };
    let name = called(&call.func);
    if let Some(flags) = name.as_deref().and_then(harmless_callable) {
        let positional: Vec<&Expr> =
            call.arguments.args.iter().filter(|argument| !argument.is_starred_expr()).collect();
        // `map()` runs its function on each element, a listed one what it runs on its first argument.
        let mapped = match (name.as_deref(), &positional[..]) {
            (Some("builtins.map"), [function, iterable]) => called(function)
                .and_then(|function| harmless_callable(&function))
                .map(|function| (*iterable, function.runs)),
            _ => None,
        };
        let mapped = mapped.into_iter().flat_map(|(iterable, runs)| {
            runs.iter().filter(|runs| runs.from == 0 && !runs.each).map(move |runs| (iterable, runs.protocols))
        });
        let declared = flags
            .runs
            .iter()
            .filter(|runs| runs.each)
            .filter_map(|runs| Some((*positional.get(runs.from)?, runs.protocols)))
            .chain(mapped);
        // The elements of a display the call is given; a named container's are its variable's to settle.
        let any = any_method(call, flags.exhaustive)
            .filter(|(argument, _)| matches!(argument, Expr::List(_) | Expr::Tuple(_) | Expr::Set(_) | Expr::Dict(_)));
        return declared.chain(any).collect();
    }
    match call.func.as_ref() {
        Expr::Attribute(ast::ExprAttribute { value, attr, .. }) if attr == "sort" => vec![(value.as_ref(), ORDER)],
        _ => Vec::new(),
    }
}

// A listed callable written in Python may call any method of what it is passed, and of what that holds, by position,
// by keyword or unpacked.
pub(super) fn any_method(call: &ast::ExprCall, exhaustive: bool) -> impl Iterator<Item = (&Expr, &'static [Protocol])> {
    let keywords = call.arguments.keywords.iter().map(|keyword| &keyword.value);
    let arguments = call.arguments.args.iter().map(|argument| match argument {
        Expr::Starred(ast::ExprStarred { value, .. }) => value.as_ref(),
        argument => argument,
    });
    arguments.chain(keywords).filter(move |_| !exhaustive).map(|argument| (argument, ANY))
}

// A method of a builtin value may convert, hash or compare what it is passed, as `str.find()` takes its start's
// `__index__`, beyond the forms `call_forms` names for it, except on the value it keeps or gives back as it is.
pub(super) fn builtin_method_forms<'c>(call: &'c ast::ExprCall, attr: &str) -> Vec<(&'c Expr, &'static [Protocol])> {
    let mut known: Vec<&Expr> = call_forms(call, |_| None).into_iter().map(|(argument, _)| argument).collect();
    // `str.startswith()` and `str.endswith()` compare their prefix, a string or a tuple of them, in C.
    if matches!(attr, "startswith" | "endswith") {
        known.extend(call.arguments.args.first());
    }
    known.extend(
        KEPT_ARGUMENTS
            .iter()
            .find(|(method, at)| *method == attr && call.arguments.args.len() == at + 1)
            .and_then(|(_, at)| call.arguments.args.get(*at)),
    );
    any_method(call, false).filter(|(argument, _)| !known.iter().any(|known| std::ptr::eq(*known, *argument))).collect()
}

// Asking an object's truth runs its `__bool__`.
fn truth(test: &Expr) -> (&Expr, &'static [Protocol]) {
    (test, TRUTH)
}

// A comparison runs the left operand's method and, when that gives no answer, the right operand's reflected one; `in`
// runs the container's `__contains__`, which for a builtin one compares what it looks for with each element, a
// display's among them, and `is` runs nothing.
fn compared<'e>(op: CmpOp, left: &'e Expr, right: &'e Expr) -> Vec<(&'e Expr, &'static [Protocol])> {
    let (on_left, on_right): (&[Protocol], &[Protocol]) = match op {
        CmpOp::In | CmpOp::NotIn => {
            let held = match right {
                Expr::List(ast::ExprList { elts, .. })
                | Expr::Tuple(ast::ExprTuple { elts, .. })
                | Expr::Set(ast::ExprSet { elts, .. }) => &elts[..],
                _ => &[],
            };
            let compared = held.iter().map(|element| (element, EQUAL));
            return [(right, &[Protocol::Contains][..]), (left, EQUAL)].into_iter().chain(compared).collect();
        }
        CmpOp::Is | CmpOp::IsNot => return Vec::new(),
        CmpOp::Eq => (&[Protocol::Compare(Comparison::Eq)], &[Protocol::Compare(Comparison::Eq)]),
        CmpOp::NotEq => (&[Protocol::Compare(Comparison::Ne)], &[Protocol::Compare(Comparison::Ne)]),
        CmpOp::Lt => (&[Protocol::Compare(Comparison::Lt)], &[Protocol::Compare(Comparison::Gt)]),
        CmpOp::LtE => (&[Protocol::Compare(Comparison::Le)], &[Protocol::Compare(Comparison::Ge)]),
        CmpOp::Gt => (&[Protocol::Compare(Comparison::Gt)], &[Protocol::Compare(Comparison::Lt)]),
        CmpOp::GtE => (&[Protocol::Compare(Comparison::Ge)], &[Protocol::Compare(Comparison::Le)]),
    };
    vec![(left, on_left), (right, on_right)]
}

fn operator(op: ast::Operator, side: Side) -> &'static [Protocol] {
    // One slice per operator and side, so the forms stay borrowed for the whole run.
    static TABLE: std::sync::LazyLock<Vec<[Protocol; 1]>> = std::sync::LazyLock::new(|| {
        OPERATOR_DUNDERS
            .iter()
            .flat_map(|(op, _)| [Side::Left, Side::Right, Side::InPlace].map(|side| [Protocol::operator(*op, side)]))
            .collect()
    });
    let at = OPERATOR_DUNDERS.iter().position(|(known, _)| *known == op).expect("every operator is listed");
    &TABLE[at * 3 + side as usize]
}
