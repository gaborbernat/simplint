// What a load-time call, read or form runs: the module's own functions and methods, which the walk follows in place
// with a memo and cycle tracking, and other modules' code, which it records as a `LoadCall` for the index. Following
// and reaching share a file because each calls the other.
use ruff_python_ast::helpers::{any_over_body, map_subscript};
use ruff_python_ast::name::UnqualifiedName;
use ruff_python_ast::visitor::Visitor;
use ruff_python_ast::{self as ast, Expr, ExprContext, PythonVersion, Stmt};
use ruff_python_stdlib::builtins::is_python_builtin;
use ruff_text_size::{Ranged, TextRange, TextSize};
use rustc_hash::FxHashSet;

use super::{AtLoad, Base, BoundMethod, Changed, Code, Found, Frame, Held, Key, Names, OwnCall, OwnCallee, Visit};
use crate::project::facts::bodies::{self, Arguments, Shape};
use crate::project::facts::effects::{LoadCall, Reach};
use crate::project::facts::forms::{any_method, builtin_method_forms};
use crate::project::facts::harmless_table::{Calls, harmless_callable};
use crate::project::facts::protocols::Protocol;
use crate::project::facts::runtime::Runs;
use crate::project::facts::values::{Lookup, Value, value};
use crate::project::facts::visitor::qualified;
use crate::syntax::{decorator_callee, elements, is_property_decorator, is_stdlib_root, is_super_call, leading_name};

impl<'a> AtLoad<'a> {
    // What the body of the module's own function the call runs changes, through the call at the module level.
    pub(super) fn follow(&mut self, func: &'a Expr, at: TextSize) {
        for (callee, path) in self.own_callees(func) {
            self.follow_callee(callee, path, at);
        }
    }

    // What calling `func` runs of the module's own code: a class's `__new__` before its `__init__`, and a function or
    // class of the module that a container holds, or a loop took from one, as its name does. Kept apart from `follow`,
    // whose frame each nested call of a long chain stacks.
    fn own_callees(&self, func: &'a Expr) -> Vec<(OwnCallee<'a>, String)> {
        let new = func.as_name_expr().and_then(|class| self.method(class.id.as_str(), "__new__", None, false));
        let called = match self.own_callee(func) {
            Some(called) => vec![called],
            None => own_held(&value(func, self)).into_iter().filter_map(|own| self.own_named(own)).collect(),
        };
        new.into_iter().chain(called).collect()
    }

    // What calling a callable another one is given runs: a lambda's body, or what calling it by its name runs.
    pub(super) fn follow_passed(&mut self, passed: &'a Expr, at: TextSize) {
        match passed {
            Expr::Lambda(lambda) => {
                let callee = OwnCallee { function: Code::Lambda(lambda), receiver: None };
                self.follow_callee(callee, "<lambda>".to_owned(), at);
            }
            passed => self.follow(passed, at),
        }
    }

    // The argument a callable calls before it returns: the `key` of `sorted()`, `min()` and `max()`, and the function
    // `functools.reduce()` folds with.
    pub(super) fn callback<'c>(&self, call: &'c ast::ExprCall) -> Option<&'c Expr> {
        match self.called_in_full(&call.func)?.as_str() {
            "builtins.max" | "builtins.min" | "builtins.sorted" => Some(&call.arguments.find_keyword("key")?.value),
            "functools.reduce" => call.arguments.args.first(),
            _ => None,
        }
    }

    // The function `map()` and `filter()` call on each element, and the callable `iter(callable, sentinel)` calls until
    // it gives the sentinel, which only iterating what they made runs.
    fn lazy_callback<'c>(&self, made: &'c ast::ExprCall) -> Option<&'c Expr> {
        match (self.called_in_full(&made.func)?.as_str(), &made.arguments.args[..]) {
            ("builtins.filter" | "builtins.iter" | "builtins.map", [function, _, ..]) => Some(function),
            _ => None,
        }
    }

    pub(super) fn follow_callee(&mut self, callee: OwnCallee<'a>, path: String, at: TextSize) {
        // Each function of a chain that calls the next stacks its frames on the last, so a long chain outgrows any
        // fixed stack, sooner on Windows, whose frames are larger.
        let (mut found, low) = stacker::maybe_grow(STACK_RED_ZONE, STACK_GROWTH, || self.run(callee));
        found.retain(|changed| {
            changed.change.raised().is_none_or(|(exception, bare)| self.leaves_the_load(exception, bare))
        });
        if let Some(frame) = &mut self.frame {
            frame.low = frame.low.min(low);
            self.changes.extend(found.into_iter().map(|changed| Found { changed, through: None }));
            return;
        }
        // Within a followed body, the load-time call that led there is the one the change runs through.
        self.visits.clear();
        let through = OwnCall { function: path, at };
        self.changes.extend(found.into_iter().map(|changed| Found { changed, through: Some(through.clone()) }));
    }

    // A call of the module's own function, of a method of its own class through the class, an instance of it, a call
    // building one, a method's receiver or `super()`, or of the class itself, which runs its `__init__`.
    pub(super) fn own_callee(&self, func: &'a Expr) -> Option<(OwnCallee<'a>, String)> {
        match func {
            Expr::Name(name) => self.own_named(name.id.as_str()),
            Expr::Attribute(ast::ExprAttribute { value, attr, .. }) => {
                let receiver = self.frame.as_ref().and_then(|frame| frame.receiver);
                match value.as_ref() {
                    Expr::Name(name) => {
                        let name = name.id.as_str();
                        if let Some((_, method)) = receiver.filter(|(parameter, _)| *parameter == name) {
                            return self.method(method.class, attr, None, true);
                        }
                        match self.instance_of(name) {
                            Some(class) => self.method(class, attr, None, true),
                            None => self.method(name, attr, None, false),
                        }
                    }
                    Expr::Call(ast::ExprCall { arguments, .. }) if arguments.is_empty() && is_super_call(value) => {
                        let (_, method) = receiver?;
                        self.method(method.class, attr, Some(method.defining), true)
                    }
                    // A method of an instance the call builds.
                    Expr::Call(ast::ExprCall { func, .. }) => {
                        self.method(func.as_name_expr()?.id.as_str(), attr, None, true)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn own_named(&self, name: &'a str) -> Option<(OwnCallee<'a>, String)> {
        if let Some(function) = self.names(name).functions.get(name) {
            return Some((OwnCallee { function: *function, receiver: None }, name.to_owned()));
        }
        if let Some(class) = self.instance_of(name) {
            return self.method(class, "__call__", None, true);
        }
        // A dataclass's generated `__init__` calls `__post_init__`.
        self.method(name, "__init__", None, true).or_else(|| {
            let dataclass = is_dataclass(self.names(name).classes.get(name)?);
            dataclass.then(|| self.method(name, "__post_init__", None, true)).flatten()
        })
    }

    // The method `name` an instance of `class` runs, through the module's own classes in method resolution order, after
    // `after` for `super()`. A class of another module that comes first may define it, so then there is none. A method
    // called on the class itself is bound to it only as a `classmethod`, and a `staticmethod` never.
    pub(super) fn method(
        &self,
        class: &'a str,
        name: &str,
        after: Option<&'a str>,
        on_instance: bool,
    ) -> Option<(OwnCallee<'a>, String)> {
        let order = self.method_order(class, &mut Vec::new())?;
        let start =
            after.and_then(|after| order.iter().position(|base| *base == Base::Own(after))).map_or(0, |at| at + 1);
        for base in order.into_iter().skip(start) {
            let Base::Own(defining) = base else {
                return None;
            };
            let mut methods = self.names(defining).classes[defining].body.iter().filter_map(Stmt::as_function_def_stmt);
            if let Some(function) = methods.rfind(|method| method.name.as_str() == name) {
                let decorated = |decorator: &str| {
                    function.decorator_list.iter().any(|applied| {
                        applied.expression.as_name_expr().is_some_and(|applied| applied.id.as_str() == decorator)
                    })
                };
                let bound = !decorated("staticmethod") && (on_instance || decorated("classmethod"));
                let receiver = bound.then_some(BoundMethod { class, defining });
                return Some((
                    OwnCallee { function: Code::Function(function), receiver },
                    format!("{defining}.{name}"),
                ));
            }
        }
        None
    }

    // Every method an instance of `class` finds through the module's own classes, each as `method` resolves it.
    fn methods(&self, class: &'a str) -> Vec<(OwnCallee<'a>, String)> {
        let order = self.method_order(class, &mut Vec::new()).unwrap_or_default();
        let mut names: Vec<&str> = order
            .into_iter()
            .filter_map(|base| match base {
                Base::Own(defining) => Some(defining),
                Base::Other(_) => None,
            })
            .flat_map(|defining| {
                let body = self.names(defining).classes[defining].body.iter();
                body.filter_map(Stmt::as_function_def_stmt).map(|function| function.name.as_str())
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        names.into_iter().filter_map(|name| self.method(class, name, None, true)).collect()
    }

    // The C3 method resolution order of the module's own class, without `object`; none for a base that is no dotted
    // name, an order C3 cannot build, or a class that names itself through `within`.
    pub(super) fn method_order(&self, class: &'a str, within: &mut Vec<&'a str>) -> Option<Vec<Base<'a>>> {
        let definition = self.names(class).classes.get(class)?;
        if within.contains(&class) {
            return None;
        }
        within.push(class);
        let mut orders = Vec::new();
        let mut direct = Vec::new();
        for base in definition.bases().iter().map(map_subscript) {
            let base = match base {
                Expr::Name(name) if name.id.as_str() == "object" => continue,
                Expr::Name(name) if self.names(name.id.as_str()).classes.contains_key(name.id.as_str()) => {
                    Base::Own(name.id.as_str())
                }
                _ => Base::Other(UnqualifiedName::from_expr(base)?.to_string()),
            };
            orders.push(match &base {
                Base::Own(own) => self.method_order(own, within)?,
                Base::Other(_) => vec![base.clone()],
            });
            direct.push(base);
        }
        within.pop();
        orders.push(direct);
        let mut order = vec![Base::Own(class)];
        loop {
            orders.retain(|order| !order.is_empty());
            if orders.is_empty() {
                return Some(order);
            }
            let head = orders
                .iter()
                .map(|order| &order[0])
                .find(|head| orders.iter().all(|order| !order[1..].contains(head)))?
                .clone();
            for order in &mut orders {
                if order[0] == head {
                    order.remove(0);
                }
            }
            order.push(head);
        }
    }

    // What running `callee` changes, through the functions it calls in turn, and the depth of the outermost running
    // function it reached again, whose result its own waits for. A function body runs with the module's names as they
    // stand at the call, its parameters and the names it binds standing for themselves; branches that never run and
    // main guards are skipped as at the module level.
    fn run(&mut self, callee: OwnCallee<'a>) -> (Vec<Changed>, usize) {
        let key = Key {
            function: callee.function.start(),
            class: callee.receiver.map(|method| method.class),
            catching_warnings: self.catching_warnings,
            decorating: self.decorator.is_some(),
        };
        let mut visited = key;
        loop {
            if let Some(found) = self.memo.get(&visited) {
                return (found.clone(), usize::MAX);
            }
            match self.visits.get(&visited) {
                Some(Visit::Running(depth)) => return (Vec::new(), *depth),
                Some(Visit::InCycleOf(root)) => visited = *root,
                None => break,
            }
        }
        let depth = self.stack.len();
        self.stack.push(key);
        self.visits.insert(key, Visit::Running(depth));
        let parameters = callee.function.parameters();
        let first =
            parameters.and_then(|parameters| parameters.posonlyargs.first().or_else(|| parameters.args.first()));
        let named: FxHashSet<&str> =
            parameters.into_iter().flat_map(ast::Parameters::iter).map(|parameter| parameter.name().as_str()).collect();
        let mut frame = Frame {
            bound: named.clone(),
            parameters: named,
            names: Names::default(),
            receiver: callee.receiver.zip(first).map(|(method, first)| (first.name().as_str(), method)),
            building: matches!(callee.function, Code::Function(function) if function.name.as_str() == "__init__"),
            decorated: key
                .decorating
                .then(|| {
                    parameters
                        .into_iter()
                        .flat_map(|parameters| parameters.posonlyargs.iter().chain(&parameters.args))
                        .nth(usize::from(callee.receiver.is_some()))
                })
                .flatten()
                .map(|parameter| parameter.name().as_str()),
            low: usize::MAX,
        };
        // A parameter whose default names an imported object, as `os=os`, holds it when the call leaves it out.
        for parameter in parameters.into_iter().flat_map(ast::Parameters::iter_non_variadic_params) {
            if let Some(target) = parameter.default().and_then(|default| self.qualified(default)) {
                frame.names.aliases.insert(parameter.name().as_str(), target);
            }
        }
        let frame = self.frame.replace(frame);
        let changes = std::mem::take(&mut self.changes);
        let runs = std::mem::replace(&mut self.reached, Runs::Always);
        let in_class = std::mem::replace(&mut self.in_class, false);
        let decorator = self.decorator.take();
        // The body's result is kept for every call, so the handlers and platform branches around this one wait for
        // the call site.
        let handlers = std::mem::take(&mut self.handlers);
        let platform_branches = std::mem::take(&mut self.platform_branches);
        let conditional = std::mem::take(&mut self.conditional);
        // The index follows a function by its dotted name; a lambda has none, so what its body reaches is the load's.
        let reaches = match callee.function {
            Code::Function(function) => {
                let reaches = self.reaches.take();
                self.visit_body(&function.body);
                reaches
            }
            Code::Lambda(lambda) => {
                self.visit_expr(&lambda.body);
                self.reaches.take()
            }
        };
        self.conditional = conditional;
        self.platform_branches = platform_branches;
        self.handlers = handlers;
        self.reaches = reaches;
        self.in_class = in_class;
        self.decorator = decorator;
        self.reached = runs;
        let changes = std::mem::replace(&mut self.changes, changes);
        let low = std::mem::replace(&mut self.frame, frame).expect("the walk ran in its frame").low;
        self.stack.pop();
        let mut found: Vec<Changed> = changes.into_iter().map(|found| found.changed).collect();
        found.sort();
        found.dedup();
        if low >= depth {
            self.visits.remove(&key);
            self.memo.insert(key, found.clone());
        } else {
            self.visits.insert(key, Visit::InCycleOf(self.stack[low]));
        }
        (found, low)
    }

    pub(super) fn reach(&mut self, at: TextSize, reach: Reach, name: String) {
        self.reach_through(at, reach, name, false);
    }

    pub(super) fn reach_through(&mut self, at: TextSize, reach: Reach, name: String, held: bool) {
        if let Some(reaches) = &mut self.reaches {
            reaches.calls.push((at, LoadCall { line: 0, reach, name, held, arguments: None }));
        }
    }

    // A call with what each argument holds: a literal, a display or what an operator gives is of a builtin type.
    fn reach_called(&mut self, call: &ast::ExprCall, reach: Reach, name: String) {
        let arguments = Arguments::of(&call.arguments, |argument| self.load_shape(argument));
        let reached = LoadCall { line: 0, reach, name, held: false, arguments: Some(arguments) };
        self.reaches.as_mut().expect("calls are followed").calls.push((call.start(), reached));
    }

    // What a load-time argument holds: a literal, a builtin, what an operator gives, or a display of such values is of
    // a builtin type, and a name of the module or another holds what the index finds it bound to.
    fn load_shape(&self, argument: &Expr) -> Shape {
        let builtin = match elements(argument) {
            Some(elements) => elements.into_iter().all(|element| self.load_shape(element) == Shape::Builtin),
            None => {
                argument.is_literal_expr()
                    || self.builtin(argument).is_some()
                    // The class of a builtin value, as `type(None)`, is a builtin type.
                    || matches!(argument, Expr::Call(ast::ExprCall { func, arguments, .. })
                        if self.builtin(func) == Some("type")
                            && arguments.keywords.is_empty()
                            && matches!(&*arguments.args, [object] if self.load_shape(object) == Shape::Builtin))
                    || matches!(
                        argument,
                        Expr::BinOp(_) | Expr::BoolOp(_) | Expr::UnaryOp(_) | Expr::Compare(_) | Expr::FString(_)
                    )
            }
        };
        if builtin {
            return Shape::Builtin;
        }
        if let Expr::Call(ast::ExprCall { func, arguments, .. }) = argument
            && self.builtin(func) == Some("globals")
            && arguments.is_empty()
        {
            return Shape::Namespace;
        }
        if let Some(name) = self.reached_name(argument) {
            return Shape::Named(bodies::Callee::Imported(name));
        }
        match UnqualifiedName::from_expr(argument) {
            Some(name) if self.bound.contains(name.segments()[0]) => {
                Shape::Named(bodies::Callee::Local(name.to_string()))
            }
            _ => Shape::Other,
        }
    }

    // The dotted name of what `expr` names, through the module's imports and the names bound to imported names.
    fn reached_name(&self, expr: &Expr) -> Option<String> {
        if let Some(name) = self.dynamic(expr, |inner| self.reached_name(inner)) {
            return Some(name);
        }
        let name = UnqualifiedName::from_expr(expr)?;
        let segments = name.segments();
        qualified(segments, &self.names.aliases)
            .or_else(|| qualified(segments, &self.reaches.as_ref()?.renamed))
            .or_else(|| self.star_supplied(segments))
    }

    // A name a star import may supply stands as the module's own, which the index follows through the star import.
    // A lazily imported module runs on a Python with lazy imports, whose builtins a star import rarely shadows.
    fn star_supplied(&self, segments: &[&str]) -> Option<String> {
        let module = &self.reaches.as_ref()?.module;
        let head = segments[0];
        (self.unbound && !self.bound.contains(head) && !is_python_builtin(head, PythonVersion::PY315.minor, false))
            .then(|| format!("{module}.{}", segments.join(".")))
    }

    // The dotted name of what calling `expr` runs: what it names, the function a partial bound to it holds, or a
    // function or class of the module itself.
    pub(super) fn called_name(&self, expr: &Expr) -> Option<String> {
        self.reached_name(expr).or_else(|| {
            let Expr::Name(name) = expr else {
                return None;
            };
            let reaches = self.reaches.as_ref()?;
            let name = name.id.as_str();
            reaches
                .partials
                .get(name)
                .cloned()
                .or_else(|| reaches.defined.contains(name).then(|| format!("{}.{name}", reaches.module)))
        })
    }

    // The class whose instance `expr` holds: a name the class body or the module binds to one, or a call of the class.
    fn instance_class(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Name(name) => self.reaches.as_ref().and_then(|reaches| {
                let name = name.id.as_str();
                let in_class = reaches.class_instances.last().and_then(|scope| scope.get(name));
                in_class.or_else(|| reaches.instances.get(name)).cloned()
            }),
            Expr::Call(ast::ExprCall { func, .. }) => self.called_name(func),
            _ => None,
        }
    }

    // What a listed callable made, as an `ExitStack` or what `methodcaller()` returns, may call what it is passed, now
    // or later, and run any method of it, unless the table lists the method called.
    // So may a callable of the standard library the table does not list; the builtins it leaves out, as `setattr`, the
    // walk follows on their own.
    pub(super) fn library_call(&self, func: &Expr, listed: bool) -> bool {
        !listed
            && (self.made_by_library(func)
                || self.called_in_full(func).is_some_and(|name| {
                    !name.starts_with("builtins.") && is_stdlib_root(PythonVersion::PY315.minor, &name)
                }))
    }

    pub(super) fn reached_by_call(&mut self, call: &'a ast::ExprCall) {
        let Some(reaches) = &self.reaches else {
            return;
        };
        let reach =
            if reaches.decorating == Some(call.range()) { Reach::Decorator { called: true } } else { Reach::Call };
        // Both read the attribute as `object.name` does, which runs a `__getattr__` that supplies it.
        if matches!(self.builtin(&call.func), Some("getattr" | "hasattr"))
            && let [object, Expr::StringLiteral(name), ..] = &call.arguments.args[..]
        {
            self.read_member(call.start(), object, name.value.to_str());
        }
        let flags = self.called_in_full(&call.func).and_then(|name| harmless_callable(&name));
        let library = self.library_call(&call.func, flags.is_some());
        if library {
            for (argument, protocols) in any_method(call, false) {
                self.forms(argument, protocols);
            }
        }
        if let Expr::Attribute(ast::ExprAttribute { value: receiver, attr, .. }) = call.func.as_ref()
            && flags.is_none()
            && value(receiver, self).is_built()
        {
            for (argument, protocols) in builtin_method_forms(call, attr) {
                self.forms(argument, protocols);
            }
        }
        if library || flags.is_some_and(|flags| flags.calls == Calls::Now) {
            let passed = call.arguments.args.iter().chain(call.arguments.keywords.iter().map(|keyword| &keyword.value));
            let passed: Vec<(TextSize, String)> =
                passed.filter_map(|argument| Some((argument.start(), self.called_name(argument)?))).collect();
            for (at, name) in passed {
                self.reach(at, Reach::Passed, name);
            }
        }
        if let Expr::Name(name) = call.func.as_ref()
            && let Some(decorated @ Value::Made(Held::Dotted(_), _)) =
                self.names(name.id.as_str()).values.get(name.id.as_str())
        {
            // A function another module's decorator replaced runs what the decorator returned.
            let decorated = decorated.clone();
            self.dispatch(&call.func, &decorated, &Reach::Protocol(Protocol::Call));
        }
        if let Some(function) = self.partial_function(&call.func) {
            let held = value(function, self);
            self.dispatch(&call.func, &held, &Reach::Protocol(Protocol::Call));
        } else if let Some(name) = self.called_name(&call.func) {
            self.reach_called(call, reach, name);
        } else if let Expr::Attribute(ast::ExprAttribute { value, attr, range, .. }) = call.func.as_ref()
            && let Some(class) = self.instance_class(value)
        {
            let member = Reach::Member { attribute: attr.to_string(), called: true };
            self.reach_called(call, member, class);
            self.reaches.as_mut().expect("calls are followed").called = Some(*range);
        } else if self.holder(&call.func).is_some() {
            self.reached_by_protocol(&call.func, &[Protocol::Call]);
        } else if self.own_callee(&call.func).is_none() {
            self.unresolved_call(call);
        }
    }

    // The function a partial made where it is called holds, which calling the partial calls.
    pub(super) fn partial_function<'e>(&self, func: &'e Expr) -> Option<&'e Expr> {
        let Expr::Call(ast::ExprCall { func: maker, arguments, .. }) = func else {
            return None;
        };
        arguments.args.first().filter(|_| self.called_in_full(maker).as_deref() == Some("functools.partial"))
    }

    fn made_by_library(&self, func: &Expr) -> bool {
        let object = match func {
            Expr::Attribute(ast::ExprAttribute { value: object, .. }) => object,
            func => func,
        };
        matches!(value(object, self), Value::Made(Held::Dotted(made), _) if harmless_callable(&made).is_some())
    }

    // A call of no name the walk resolves: `getattr(object, "name")(...)` calls the method, a method of a value calls
    // into what the value holds, and any other value runs its `__call__`.
    fn unresolved_call(&mut self, call: &ast::ExprCall) {
        let func = call.func.as_ref();
        let (object, reach) = match func {
            Expr::Attribute(ast::ExprAttribute { value: object, attr, range, .. }) => {
                self.reaches.as_mut().expect("calls are followed").called = Some(*range);
                (object.as_ref(), Reach::Member { attribute: attr.to_string(), called: true })
            }
            Expr::Call(ast::ExprCall { func: getter, arguments, .. })
                if self.builtin(getter) == Some("getattr")
                    && let [object, Expr::StringLiteral(name)] = &arguments.args[..] =>
            {
                (object, Reach::Member { attribute: name.value.to_str().to_owned(), called: true })
            }
            _ => (func, Reach::Protocol(Protocol::Call)),
        };
        let held = value(object, self);
        self.dispatch(func, &held, &reach);
    }

    // What a call, read or form on a value runs where the walk names nothing for it: a builtin value, a container the
    // module built, and the module's own functions and instances, which the walk follows, run no other module's code; a
    // name or what calling one returned is the index's to follow; anything else is not proven harmless. What an
    // operator gave on a named object runs what the object's class runs, a class's its metaclass's, as forms on the
    // object do.
    pub(super) fn dispatch(&mut self, expr: &Expr, held: &Value<Held<'a>>, reach: &Reach) {
        let module = self.reaches.as_ref().expect("calls are followed").module.clone();
        let at = expr.start();
        match held {
            // A function or class of the module called through a container, which the index follows by its name.
            Value::Named(Held::Own(own))
                if *reach == Reach::Protocol(Protocol::Call)
                    && self.reaches.as_ref().expect("calls are followed").defined.contains(own) =>
            {
                self.reach(at, Reach::Call, format!("{module}.{own}"));
            }
            Value::Builtin
            | Value::New(_)
            | Value::Mapping(..)
            | Value::Named(Held::Own(_))
            | Value::Operated(Held::Own(_)) => {}
            Value::Either(values) => {
                for held in values {
                    self.dispatch(expr, held, reach);
                }
            }
            Value::Named(Held::Dotted(name)) | Value::Operated(Held::Dotted(name)) => match reach {
                Reach::Member { attribute, called: true } => self.reach(at, Reach::Call, format!("{name}.{attribute}")),
                Reach::Protocol(Protocol::Call) => self.reach(at, Reach::Call, name.clone()),
                reach => self.reach_through(at, reach.clone(), name.clone(), true),
            },
            Value::Made(Held::Dotted(name), _) => self.reach(at, reach.clone(), name.clone()),
            // What iterating or subscripting the module's own class gives, as an enum's members or a generic alias, is
            // the class's to make, by the hooks the walk follows on the class.
            Value::Made(Held::Own(own), _) | Value::Element(Held::Own(own))
                if self.names(own).classes.contains_key(own) => {}
            // What the module's own function returned is the index's to judge, by what the function returns.
            Value::Made(Held::Own(own), _) if self.names(own).functions.contains_key(own) => {
                self.reach(at, reach.clone(), format!("{module}.{own}"));
            }
            Value::Element(Held::Dotted(name)) => self.unproven(expr, reach, name.clone()),
            Value::Made(Held::Own(_), _) | Value::Element(Held::Own(_)) | Value::Unknown => {
                self.unproven(expr, reach, module);
            }
        }
    }

    // The reach names the expression by its text, the name it starts with dotted as the module or an import binds it.
    fn unproven(&mut self, expr: &Expr, reach: &Reach, name: String) {
        let dotted = leading_name(expr).and_then(|(lead, id)| Some((lead, self.dotted_name(lead, id)?)));
        let text = match dotted {
            Some((lead, dotted)) => format!("{dotted}{}", &self.source[TextRange::new(lead.end(), expr.end())]),
            None => self.source[expr.range()].to_owned(),
        };
        let text = text.lines().next().unwrap_or_default().to_owned();
        let called = matches!(reach, Reach::Protocol(Protocol::Call) | Reach::Member { called: true, .. });
        self.reach(expr.start(), Reach::Unproven { text, called }, name);
    }

    fn dotted_name(&self, name: &Expr, id: &str) -> Option<String> {
        if let Some(dotted) = self.reached_name(name) {
            return Some(dotted);
        }
        let module = &self.reaches.as_ref().expect("calls are followed").module;
        self.bound.contains(id).then(|| format!("{module}.{id}"))
    }

    // The module's own class a name holds an instance of, bound directly or through another name.
    pub(super) fn instance_of(&self, name: &str) -> Option<&'a str> {
        match self.names(name).values.get(name) {
            Some(Value::Made(Held::Own(class), _)) if self.names(class).classes.contains_key(class) => Some(*class),
            _ => None,
        }
    }

    // Reading a property of an instance of the module's own class runs its getter, and reading an attribute the
    // instance lacks its `__getattr__`.
    pub(super) fn follow_property(&mut self, attribute: &'a ast::ExprAttribute) {
        if attribute.ctx != ExprContext::Load {
            return;
        }
        let Some(class) = self.own_instance(&attribute.value) else {
            return;
        };
        if let Some((callee, path)) = self.method(class, &attribute.attr, None, true)
            && let Code::Function(function) = callee.function
            && function.decorator_list.iter().any(|decorator| is_property_decorator(&decorator.expression))
        {
            self.follow_callee(callee, path, attribute.start());
        } else if let Some((callee, path)) = self.method(class, "__getattr__", None, true)
            && !self.binds_attribute(class, &attribute.attr)
        {
            self.follow_callee(callee, path, attribute.start());
        }
    }

    // Whether an instance of the module's own class finds the attribute before its `__getattr__`: a class of its method
    // resolution order binds it, or a method of one stores it on an object, as `self.name = value` does. A class of
    // another module may bind any.
    fn binds_attribute(&self, class: &'a str, attribute: &str) -> bool {
        self.method_order(class, &mut Vec::new()).unwrap_or_default().into_iter().any(|base| match base {
            Base::Own(defining) => {
                let body = &self.names(defining).classes[defining].body;
                body.iter().any(|stmt| bodies::binds_name(stmt, attribute))
                    || any_over_body(body, |expr| {
                        matches!(expr, Expr::Attribute(ast::ExprAttribute { attr, ctx: ExprContext::Store, .. })
                            if attr == attribute)
                    })
            }
            Base::Other(_) => true,
        })
    }

    // The module's own class whose instance `expr` holds: a name bound to one, or a call building one.
    fn own_instance(&self, expr: &Expr) -> Option<&'a str> {
        match expr {
            Expr::Name(name) => self.instance_of(name.id.as_str()),
            Expr::Call(ast::ExprCall { func, .. }) => {
                let name = func.as_name_expr()?.id.as_str();
                self.names(name).classes.get_key_value(name).map(|(class, _)| *class)
            }
            _ => None,
        }
    }

    // A form runs the dunder method of the instance's class: one of the module's own classes runs in the walk, one of
    // another module's is what the module's load reaches there.
    pub(super) fn forms(&mut self, held: &'a Expr, protocols: &[Protocol]) {
        self.reached_by_protocol(held, protocols);
        if protocols.contains(&Protocol::Iter)
            && let Expr::Call(made) = held
            && let Some(function) = self.lazy_callback(made)
        {
            self.follow_passed(function, held.start());
        }
        let Some(class) = self.own_instance(held) else {
            return;
        };
        for protocol in protocols {
            if *protocol == Protocol::Any {
                for (callee, path) in self.methods(class) {
                    self.follow_callee(callee, path, held.start());
                }
                continue;
            }
            if protocol.unless().is_some_and(|other| self.method(class, other.method(), None, true).is_some()) {
                continue;
            }
            let found = std::iter::successors(Some(*protocol), |protocol| protocol.fallback())
                .find_map(|protocol| self.method(class, protocol.method(), None, true));
            if let Some((callee, path)) = found {
                self.follow_callee(callee, path, held.start());
            }
        }
    }

    // Once its body has run, building a class calls `__set_name__` on each attribute whose class defines it, the first
    // `__init_subclass__` of its bases, and its metaclass, whose `__prepare__` made the namespace the body ran in; a
    // base that is no class gave its `__mro_entries__` before. The index follows those of other modules' classes from
    // the class statement's bases and metaclass.
    pub(super) fn class_created(&mut self, class: &'a ast::StmtClassDef) {
        let at = class.name.start();
        for value in class.body.iter().filter_map(|stmt| match stmt {
            Stmt::Assign(ast::StmtAssign { value, .. }) => Some(&**value),
            Stmt::AnnAssign(ast::StmtAnnAssign { value, .. }) => value.as_deref(),
            _ => None,
        }) {
            // A dataclass reads each field's default from the class, through a descriptor's `__get__`.
            if value.is_call_expr() {
                self.forms(
                    value,
                    if is_dataclass(class) { &[Protocol::SetName, Protocol::Get] } else { &[Protocol::SetName] },
                );
            }
        }
        for (owner, hook) in self.creation_hooks(class) {
            if let Some((callee, path)) = self.method(owner, hook, None, true) {
                self.follow_callee(callee, path, at);
            }
        }
    }

    // The methods of the module's own classes that creating `class` runs, by owner, in order: the first own base's
    // `__init_subclass__`, an own metaclass's `__prepare__`, `__new__` and `__init__`, and the `__mro_entries__` of
    // each base that is an instance of an own class.
    fn creation_hooks(&self, class: &'a ast::StmtClassDef) -> Vec<(&'a str, &'static str)> {
        let own = |expr: &'a Expr| {
            expr.as_name_expr().map(|name| name.id.as_str()).filter(|name| self.names(name).classes.contains_key(name))
        };
        let mut hooks = Vec::new();
        hooks.extend(class.bases().iter().find_map(own).map(|base| (base, "__init_subclass__")));
        if let Some(metaclass) = class
            .arguments
            .as_ref()
            .and_then(|arguments| arguments.find_keyword("metaclass"))
            .and_then(|keyword| own(&keyword.value))
        {
            hooks.extend(["__prepare__", "__new__", "__init__"].map(|hook| (metaclass, hook)));
        }
        hooks.extend(
            class.bases().iter().filter_map(|base| self.own_instance(base)).map(|entry| (entry, "__mro_entries__")),
        );
        hooks
    }

    // The dunder methods a statement's form runs on an instance of a class of another module.
    pub(super) fn reached_by_protocol(&mut self, instance: &Expr, protocols: &[Protocol]) {
        if self.reaches.is_none() {
            return;
        }
        if let Some((name, held)) = self.holder(instance) {
            for protocol in protocols {
                self.reach_through(instance.start(), Reach::Protocol(*protocol), name.clone(), held);
            }
        } else {
            let held = value(instance, self);
            for protocol in protocols {
                self.dispatch(instance, &held, &Reach::Protocol(*protocol));
            }
        }
    }

    // The class whose instance `expr` holds, or else the imported name that may hold one.
    fn holder(&self, expr: &Expr) -> Option<(String, bool)> {
        match self.instance_class(expr) {
            Some(class) => Some((class, false)),
            None => Some((self.reached_name(expr)?, true)),
        }
    }

    pub(super) fn reached_by_class(&mut self, class: &ast::StmtClassDef) {
        let Some(module) = self.reaches.as_ref().map(|reaches| reaches.module.clone()) else {
            return;
        };
        let at = class.name.start();
        for base in class.bases().iter().map(map_subscript) {
            // A base the module defines may have bases in other modules, which the index follows.
            let own = || Some(format!("{module}.{}", UnqualifiedName::from_expr(base)?));
            if let Some(name) = self.reached_name(base).or_else(own) {
                self.reach(at, Reach::Base, name);
            }
        }
        let metaclass = class.arguments.as_ref().and_then(|arguments| arguments.find_keyword("metaclass"));
        if let Some(name) = metaclass.and_then(|keyword| self.reached_name(&keyword.value)) {
            self.reach(at, Reach::Metaclass, name);
        }
    }

    // A read through a chain of attributes of an unresolved value is reported at the first, which its own read reaches.
    pub(super) fn reached_by_read(&mut self, attribute: &ast::ExprAttribute) {
        let Some(reaches) = &self.reaches else {
            return;
        };
        if reaches.called == Some(attribute.range) || attribute.ctx != ExprContext::Load {
            return;
        }
        self.read_member(attribute.start(), &attribute.value, attribute.attr.as_str());
    }

    fn read_member(&mut self, at: TextSize, object: &Expr, attribute: &str) {
        let read = Reach::Member { attribute: attribute.to_owned(), called: false };
        if let Some((name, held)) = self.holder(object) {
            self.reach_through(at, read, name, held);
        } else if !object.is_attribute_expr() {
            let held = value(object, self);
            self.dispatch(object, &held, &read);
        }
    }

    // A module-level name bound to an imported name or to the module's own function or class stands for it, one bound
    // to a call of a class, imported or the module's own, holds an instance of it, and one bound to
    // `functools.partial(function, ...)` calls `function`.
    pub(super) fn bind_reached(&mut self, targets: &'a [Expr], value: &Expr) {
        let (renamed, class) = match value {
            Expr::Call(call) => (None, self.called_name(&call.func)),
            _ => (self.called_name(value), None),
        };
        let partial = match value {
            Expr::Call(call) if class.as_deref() == Some("functools.partial") => {
                call.arguments.args.first().and_then(|function| self.called_name(function))
            }
            _ => None,
        };
        let (Some(reaches), [Expr::Name(name)]) = (&mut self.reaches, targets) else {
            return;
        };
        let name = name.id.as_str();
        if let Some(scope) = reaches.class_instances.last_mut() {
            scope.extend(class.map(|class| (name, class)));
        } else {
            reaches.renamed.extend(renamed.map(|renamed| (name, renamed)));
            reaches.instances.extend(class.map(|class| (name, class)));
            reaches.partials.extend(partial.map(|partial| (name, partial)));
        }
    }
}

// The stack a followed body may use before the next call it follows checks again, and what each growth adds.
const STACK_RED_ZONE: usize = 1024 * 1024;
const STACK_GROWTH: usize = 16 * 1024 * 1024;

fn is_dataclass(class: &ast::StmtClassDef) -> bool {
    class.decorator_list.iter().any(|decorator| {
        UnqualifiedName::from_expr(decorator_callee(decorator))
            .is_some_and(|name| name.segments().last() == Some(&"dataclass"))
    })
}

// The functions and classes of the module a value may be.
fn own_held<'a>(held: &Value<Held<'a>>) -> Vec<&'a str> {
    match held {
        Value::Named(Held::Own(own)) => vec![*own],
        Value::Either(values) => values.iter().flat_map(own_held).collect(),
        _ => Vec::new(),
    }
}

// The functions a function defines in its body and returns by name.
pub(super) fn returned_functions(function: &ast::StmtFunctionDef) -> impl Iterator<Item = &ast::StmtFunctionDef> {
    let returned: FxHashSet<&str> = function
        .body
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Return(ast::StmtReturn { value: Some(value), .. }) => Some(value.as_name_expr()?.id.as_str()),
            _ => None,
        })
        .collect();
    let defined = function.body.iter().filter_map(Stmt::as_function_def_stmt);
    defined.filter(move |defined| returned.contains(defined.name.as_str()))
}
