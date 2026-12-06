use ruff_python_ast::{self as ast, Expr, PythonVersion};
use ruff_python_stdlib::builtins::is_python_builtin;

// The builtins whose call builds a new container of the elements of their first argument.
const COPYING_CONSTRUCTORS: [&str; 8] =
    ["bytearray", "frozenset", "iter", "list", "reversed", "set", "sorted", "tuple"];

// The methods of a container that give one of the values it holds, or the default the call passes second.
const ELEMENT_METHODS: [&str; 4] = ["__getitem__", "get", "pop", "setdefault"];

// What an expression holds, as far as the scope it runs in tells. `N` names what the scope can resolve: a definition, a
// module or another module's variable.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Value<N> {
    // A value of a builtin type that holds no other object: a literal, or what an operator on such values gives.
    Builtin,
    // A container the scope built, with the values put into it.
    New(Vec<Value<N>>),
    // A dict the scope built, with the keys and the values put into it: iterating gives a key, indexing a value.
    Mapping(Vec<Value<N>>, Vec<Value<N>>),
    Named(N),
    // What calling the named object returned, with the arguments the call passed, which a callable outside the run may
    // return, as `contextlib.nullcontext(value)` does.
    Made(N, Vec<Value<N>>),
    // What an operator on the named object gave, which its class's code decides: a class's metaclass's, so `type`
    // gives `int | None` as a `types.UnionType`, and an instance's class's.
    Operated(N),
    // A value the named container holds.
    Element(N),
    // One of several values, none of them unknown.
    Either(Vec<Value<N>>),
    Unknown,
}

impl<N: Clone + PartialEq> Value<N> {
    // One of `values`: unknown when one is, else each distinct one.
    pub(super) fn either(values: impl IntoIterator<Item = Self>) -> Self {
        let mut found: Vec<Self> = Vec::new();
        for value in values {
            match value {
                Self::Unknown => return Self::Unknown,
                Self::Either(values) => {
                    for value in values {
                        if !found.contains(&value) {
                            found.push(value);
                        }
                    }
                }
                value if !found.contains(&value) => found.push(value),
                _ => {}
            }
        }
        match found.len() {
            0 => Self::Builtin,
            1 => found.pop().expect("one value"),
            _ => Self::Either(found),
        }
    }

    // What iterating or unpacking the value gives.
    pub(super) fn elements(&self) -> Self {
        match self {
            Self::Builtin => Self::Builtin,
            Self::New(held) | Self::Mapping(held, _) => Self::either(held.iter().cloned()),
            Self::Named(name) | Self::Made(name, _) | Self::Operated(name) | Self::Element(name) => {
                Self::Element(name.clone())
            }
            Self::Either(values) => Self::either(values.iter().map(Self::elements)),
            Self::Unknown => Self::Unknown,
        }
    }

    // What indexing the value gives: a dict's values, any other container's elements.
    pub(super) fn indexed(&self) -> Self {
        match self {
            Self::Mapping(_, held) => Self::either(held.iter().cloned()),
            Self::Either(values) => Self::either(values.iter().map(Self::indexed)),
            value => value.elements(),
        }
    }

    // What a method other than a container's gives on the value: a builtin value's is builtin, a container's a new
    // container of the same elements, and any other object's comes from that object's code.
    pub(super) fn derived(&self) -> Self {
        match self {
            Self::Named(name) | Self::Made(name, _) | Self::Element(name) => Self::Made(name.clone(), Vec::new()),
            Self::Either(values) => Self::either(values.iter().map(Self::derived)),
            value => value.clone(),
        }
    }

    // What an operator gives on the value: a named object's own class decides, a class's through its metaclass.
    pub(super) fn operated(&self) -> Self {
        match self {
            Self::Named(name) | Self::Operated(name) => Self::Operated(name.clone()),
            Self::Either(values) => Self::either(values.iter().map(Self::operated)),
            value => value.derived(),
        }
    }

    // What an attribute of the value holds, for a value the scope cannot name: a builtin value's is builtin, any other
    // object's is whatever its class put there.
    pub(super) fn attribute(&self) -> Self {
        match self {
            Self::Builtin | Self::New(_) | Self::Mapping(..) => Self::Builtin,
            _ => Self::Unknown,
        }
    }

    // Whether the object itself is one the scope built or of a builtin type, whatever it holds.
    pub(super) fn is_built(&self) -> bool {
        match self {
            Self::Builtin | Self::New(_) | Self::Mapping(..) => true,
            Self::Either(values) => values.iter().all(Self::is_built),
            Self::Named(_) | Self::Made(..) | Self::Operated(_) | Self::Element(_) | Self::Unknown => false,
        }
    }

    // Whether the value holds only what the scope made: builtin values and new containers of them.
    pub(super) fn is_own(&self) -> bool {
        match self {
            Self::Builtin => true,
            Self::New(held) => held.iter().all(Self::is_own),
            Self::Mapping(keys, held) => keys.iter().chain(held).all(Self::is_own),
            Self::Either(values) => values.iter().all(Self::is_own),
            Self::Named(_) | Self::Made(..) | Self::Operated(_) | Self::Element(_) | Self::Unknown => false,
        }
    }
}

// How a scope resolves the names an expression uses.
pub(super) trait Lookup<N: Clone + PartialEq> {
    // What a name or a dotted name holds; `None` when the scope cannot tell.
    fn named(&self, expr: &Expr) -> Option<Value<N>>;
    // Whether a binding of the scope shadows a builtin of that name.
    fn binds(&self, name: &str) -> bool;
    // The builtin a name calls, while no binding of the scope shadows it.
    fn builtin<'e>(&self, func: &'e Expr) -> Option<&'e str> {
        let name = func.as_name_expr()?.id.as_str();
        (!self.binds(name) && is_python_builtin(name, PythonVersion::PY315.minor, false)).then_some(name)
    }
    // What calling `func` gives, when it names something the scope resolves.
    fn called(&self, func: &Expr) -> Option<N>;
    // What a call returns when the scope knows it from the callee's body, as a function it defines.
    fn result(&self, _call: &ast::ExprCall) -> Option<Value<N>> {
        None
    }
    // What attribute `attr` of `object` holds.
    fn member(&self, object: Value<N>, _attr: &str) -> Value<N> {
        object.attribute()
    }
}

pub(super) fn value<N: Clone + PartialEq>(expr: &Expr, scope: &impl Lookup<N>) -> Value<N> {
    match expr {
        Expr::StringLiteral(_)
        | Expr::BytesLiteral(_)
        | Expr::FString(_)
        | Expr::TString(_)
        | Expr::NumberLiteral(_)
        | Expr::BooleanLiteral(_)
        | Expr::NoneLiteral(_)
        | Expr::EllipsisLiteral(_)
        | Expr::UnaryOp(_)
        | Expr::Compare(_) => Value::Builtin,
        // A literal's attribute, as `None.__class__`, is a builtin type or method.
        Expr::Attribute(ast::ExprAttribute { value: object, .. }) if object.is_literal_expr() => Value::Builtin,
        Expr::List(ast::ExprList { elts, .. })
        | Expr::Tuple(ast::ExprTuple { elts, .. })
        | Expr::Set(ast::ExprSet { elts, .. }) => Value::New(elts.iter().map(|element| item(element, scope)).collect()),
        Expr::Dict(dict) => {
            let (keys, held) = dict
                .items
                .iter()
                .map(|entry| {
                    let held = value(&entry.value, scope);
                    match &entry.key {
                        Some(key) => (value(key, scope), held),
                        None => (held.elements(), held.indexed()),
                    }
                })
                .unzip();
            Value::Mapping(keys, held)
        }
        Expr::ListComp(ast::ExprListComp { elt, .. })
        | Expr::SetComp(ast::ExprSetComp { elt, .. })
        | Expr::Generator(ast::ExprGenerator { elt, .. }) => Value::New(vec![value(elt, scope)]),
        Expr::DictComp(ast::ExprDictComp { key, value: held, .. }) => {
            let held = value(held, scope);
            match key {
                Some(key) => Value::Mapping(vec![value(key, scope)], vec![held]),
                None => Value::Mapping(vec![held.elements()], vec![held.indexed()]),
            }
        }
        Expr::Lambda(_) => Value::New(Vec::new()),
        Expr::Subscript(ast::ExprSubscript { value: container, slice, .. }) => match slice.as_ref() {
            Expr::Slice(_) => Value::New(vec![value(container, scope).elements()]),
            _ => value(container, scope).indexed(),
        },
        Expr::Call(call) => called(call, scope),
        Expr::BoolOp(ast::ExprBoolOp { values, .. }) => {
            Value::either(values.iter().map(|operand| value(operand, scope)))
        }
        Expr::If(ast::ExprIf { body, orelse, .. }) => Value::either([value(body, scope), value(orelse, scope)]),
        Expr::BinOp(ast::ExprBinOp { left, right, .. }) => {
            Value::either([value(left, scope).operated(), value(right, scope).operated()])
        }
        Expr::Named(ast::ExprNamed { value: held, .. }) | Expr::Starred(ast::ExprStarred { value: held, .. }) => {
            value(held, scope)
        }
        // A name or a dotted name holds what the scope tells; the scope tells nothing of any other expression.
        _ => scope.named(expr).unwrap_or(Value::Unknown),
    }
}

// Whether iterating or indexing what the expression builds gives only frozen values: builtin values and tuples of them.
// A read-only method hands back the element itself, so a nested list stays the one other modules change, as
// `REGISTRY.get("x").append(1)` does.
pub(super) fn holds_frozen<N: Clone + PartialEq>(expr: &Expr, scope: &impl Lookup<N>) -> bool {
    match expr {
        Expr::List(ast::ExprList { elts, .. })
        | Expr::Tuple(ast::ExprTuple { elts, .. })
        | Expr::Set(ast::ExprSet { elts, .. }) => elts.iter().all(|element| frozen(element, scope)),
        Expr::Dict(dict) => dict
            .items
            .iter()
            .all(|entry| entry.key.as_ref().is_some_and(|key| frozen(key, scope)) && frozen(&entry.value, scope)),
        Expr::ListComp(ast::ExprListComp { elt, .. })
        | Expr::SetComp(ast::ExprSetComp { elt, .. })
        | Expr::Generator(ast::ExprGenerator { elt, .. }) => frozen(elt, scope),
        Expr::DictComp(ast::ExprDictComp { key, value: held, .. }) => {
            key.as_ref().is_some_and(|key| frozen(key, scope)) && frozen(held, scope)
        }
        _ => {
            let held = value(expr, scope);
            held.is_own() && held.elements() == Value::Builtin && held.indexed() == Value::Builtin
        }
    }
}

fn frozen<N: Clone + PartialEq>(expr: &Expr, scope: &impl Lookup<N>) -> bool {
    match expr {
        Expr::Tuple(ast::ExprTuple { elts, .. }) => elts.iter().all(|element| frozen(element, scope)),
        _ => value(expr, scope) == Value::Builtin,
    }
}

// An element of a display: a `*` one spreads what it holds.
fn item<N: Clone + PartialEq>(element: &Expr, scope: &impl Lookup<N>) -> Value<N> {
    match element {
        Expr::Starred(ast::ExprStarred { value: spread, .. }) => value(spread, scope).elements(),
        _ => value(element, scope),
    }
}

fn builtin_called<N: Clone + PartialEq>(builtin: &str, arguments: &ast::Arguments, scope: &impl Lookup<N>) -> Value<N> {
    let first = || arguments.args.first().map(|argument| item(argument, scope));
    let each = || arguments.args.iter().map(|argument| item(argument, scope));
    match builtin {
        "next" => {
            let default = arguments.args.get(1).map(|default| value(default, scope));
            Value::either(first().map(|iterator| iterator.elements()).into_iter().chain(default))
        }
        // One argument is an iterable of the candidates, more are the candidates themselves.
        "max" | "min" if arguments.args.len() == 1 => first().map_or(Value::Unknown, |values| values.elements()),
        "max" | "min" => Value::either(each()),
        // The class of a named object is the object's `__class__`.
        "type" if arguments.args.len() == 1 => match first() {
            Some(Value::Made(class, _)) => Value::Named(class),
            Some(Value::Builtin | Value::New(_)) => Value::Builtin,
            Some(named @ Value::Named(_)) => scope.member(named, "__class__"),
            _ => Value::Unknown,
        },
        // An attribute a name picks at run time is some attribute of the object, which `*` stands for.
        "getattr" => {
            let attribute = match arguments.args.get(1) {
                Some(Expr::StringLiteral(name)) => name.value.to_str(),
                _ => "*",
            };
            arguments.args.first().map_or(Value::Unknown, |object| scope.member(value(object, scope), attribute))
        }
        "enumerate" => Value::New(vec![Value::New(vec![
            Value::Builtin,
            first().map_or(Value::Unknown, |values| values.elements()),
        ])]),
        "zip" => Value::New(vec![Value::New(each().map(|values| values.elements()).collect())]),
        "filter" => {
            Value::New(vec![arguments.args.get(1).map_or(Value::Unknown, |values| item(values, scope).elements())])
        }
        "map" => Value::New(vec![first().map_or(Value::Unknown, |function| function.derived())]),
        // A namespace dict maps names to whatever they hold.
        "globals" | "locals" | "vars" => Value::Mapping(vec![Value::Builtin], vec![Value::Unknown]),
        "super" => Value::Unknown,
        // A dict copies a mapping or pairs up the elements of an iterable of pairs, and maps each keyword's name.
        "dict" => {
            let (mut keys, mut held) = match first() {
                Some(Value::Mapping(keys, held)) => (keys, held),
                Some(pairs) => (vec![pairs.elements().elements()], vec![pairs.elements().elements()]),
                None => (Vec::new(), Vec::new()),
            };
            for keyword in &arguments.keywords {
                keys.push(Value::Builtin);
                held.push(value(&keyword.value, scope));
            }
            Value::Mapping(keys, held)
        }
        name if COPYING_CONSTRUCTORS.contains(&name) => {
            let mut held: Vec<Value<N>> = first().map(|copied| copied.elements()).into_iter().collect();
            held.extend(arguments.keywords.iter().map(|keyword| value(&keyword.value, scope)));
            Value::New(held)
        }
        _ => Value::Builtin,
    }
}

fn called<N: Clone + PartialEq>(call: &ast::ExprCall, scope: &impl Lookup<N>) -> Value<N> {
    if let Some(result) = scope.result(call) {
        return result;
    }
    let arguments = &call.arguments;
    if let Some(builtin) = scope.builtin(&call.func) {
        return builtin_called(builtin, arguments, scope);
    }
    if let Expr::Attribute(ast::ExprAttribute { value: receiver, attr, .. }) = call.func.as_ref() {
        let receiver = value(receiver, scope);
        // What a method of an object a call made returns is its class's to decide.
        let built = matches!(receiver, Value::New(_) | Value::Mapping(..));
        if built || !matches!(receiver, Value::Made(..)) && scope.called(&call.func).is_none() {
            return match attr.as_str() {
                method if ELEMENT_METHODS.contains(&method) => {
                    let default = arguments.args.get(1).map(|default| value(default, scope));
                    Value::either([receiver.indexed()].into_iter().chain(default))
                }
                "popitem" => Value::New(vec![receiver.elements(), receiver.indexed()]),
                "values" => Value::New(vec![receiver.indexed()]),
                "items" => Value::New(vec![Value::New(vec![receiver.elements(), receiver.indexed()])]),
                "keys" => Value::New(vec![receiver.elements()]),
                _ => receiver.derived(),
            };
        }
    }
    let passed = || {
        let passed = arguments.args.iter().map(|argument| item(argument, scope));
        passed
            .chain(arguments.keywords.iter().map(|keyword| value(&keyword.value, scope)))
            .filter(|argument| !argument.is_own())
            .collect()
    };
    match scope.called(&call.func) {
        Some(callee) => Value::Made(callee, passed()),
        // A name the scope binds to what it resolves, as a loop over imported functions, calls each.
        None => match value(&call.func, scope) {
            Value::Named(callee) => Value::Made(callee, passed()),
            Value::Either(callees) => callees
                .into_iter()
                .map(|callee| match callee {
                    Value::Named(callee) => Some(Value::Made(callee, passed())),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map_or(Value::Unknown, Value::either),
            _ => Value::Unknown,
        },
    }
}

// Each name a binding target stores, with the value it gets: a tuple or list target unpacks a display of as many values
// element by element, and anything else by its elements; a `*` part gets a new list of them.
pub(super) fn bind<'t, N: Clone + PartialEq>(
    target: &'t Expr,
    bound: &Value<N>,
    store: &mut impl FnMut(&'t str, Value<N>),
) {
    match target {
        Expr::Name(name) => store(name.id.as_str(), bound.clone()),
        Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
            let elements = bound.elements();
            for target in elts {
                match target {
                    Expr::Starred(ast::ExprStarred { value: rest, .. }) => {
                        bind(rest, &Value::New(vec![elements.clone()]), store);
                    }
                    target => bind(target, &elements, store),
                }
            }
        }
        _ => {}
    }
}

// Each name an assignment stores with the value it gets, a tuple target over a tuple display of as many values pairing
// them one by one.
pub(super) fn assigned<'t, N: Clone + PartialEq>(
    targets: &'t [Expr],
    assigned: &Expr,
    scope: &impl Lookup<N>,
) -> Vec<(&'t str, Value<N>)> {
    let mut found = Vec::new();
    let mut store = |name: &'t str, value: Value<N>| found.push((name, value));
    for target in targets {
        match (target, assigned) {
            (
                Expr::Tuple(ast::ExprTuple { elts: targets, .. }) | Expr::List(ast::ExprList { elts: targets, .. }),
                Expr::Tuple(ast::ExprTuple { elts: values, .. }) | Expr::List(ast::ExprList { elts: values, .. }),
            ) if targets.len() == values.len() && !targets.iter().chain(values).any(Expr::is_starred_expr) => {
                for (target, held) in targets.iter().zip(values) {
                    bind(target, &value(held, scope), &mut store);
                }
            }
            (target, held) => bind(target, &value(held, scope), &mut store),
        }
    }
    found
}
