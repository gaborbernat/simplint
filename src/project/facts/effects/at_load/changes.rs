// Which load-time steps change state another module shares: process calls, writes, in-place fills, finalizers,
// loggers, threads, executors and `sys.modules`.
use ruff_python_ast::name::UnqualifiedName;
use ruff_python_ast::{self as ast, Expr, PythonVersion};
use ruff_text_size::{Ranged, TextSize};

use super::{AtLoad, Base};
use crate::project::facts::bodies::ATTRIBUTE_SETTERS;
use crate::project::facts::effects::Change;
use crate::project::facts::effects::tables::{
    ATTRIBUTE_BUILTINS, EXECUTORS, EXITS, FINALIZER, MARKING_FACTORIES, PROCESS_CALLS, PROCESS_LAST_NAMES,
    PROHIBITED_CALLS, SHARED_RANDOM, SYS_MODULES, THREAD_CLASSES, THREAD_START, runs_code,
};
use crate::project::facts::harmless_table::{Calls, changes_its_receiver, harmless_callable};
use crate::project::facts::values::Lookup;
use crate::project::facts::visitor::qualified;
use crate::syntax::is_stdlib_root;

impl<'a> AtLoad<'a> {
    // `getattr(module, "name")` and `importlib.import_module("module")` name what they give, as their call does.
    pub(super) fn process_call(&self, expr: &Expr) -> Option<String> {
        let name = match expr {
            Expr::Call(_) => self.qualified(expr).filter(|name| listed(&PROCESS_CALLS, name)),
            _ => self.table_call(expr, &PROCESS_CALLS, |last| PROCESS_LAST_NAMES.contains(last)),
        };
        name.filter(|name| !(self.catching_warnings && name.starts_with("warnings.")))
    }

    // A function of the `random` module, which draws from the generator every module shares, as a method of a
    // `random.Random` instance does not.
    fn shared_random(&self, expr: &Expr) -> Option<String> {
        self.table_call(expr, &SHARED_RANDOM, |last| {
            SHARED_RANDOM.iter().any(|draw| draw.strip_prefix("random.") == Some(last))
        })
    }

    // The entry of a sorted table a name or an attribute names. Nearly every call names something else, which an
    // attribute's last name, as `last` judges it, tells before the dotted name is built.
    fn table_call(&self, expr: &Expr, table: &[&str], last: impl Fn(&str) -> bool) -> Option<String> {
        match expr {
            Expr::Name(name) => self.aliased(name.id.as_str()).filter(|target| listed(table, target)).cloned(),
            Expr::Attribute(attribute) if last(attribute.attr.as_str()) => {
                self.qualified(expr).filter(|name| listed(table, name))
            }
            _ => None,
        }
    }

    // Whether `expr` names `sys.modules`, which only a name or a `modules` attribute can.
    pub(super) fn is_sys_modules(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Name(name) => self.aliased(name.id.as_str()).is_some_and(|target| target == SYS_MODULES),
            Expr::Attribute(attribute) if attribute.attr.as_str() == "modules" => {
                self.qualified(expr).as_deref() == Some(SYS_MODULES)
            }
            _ => false,
        }
    }

    pub(super) fn call(&mut self, call: &'a ast::ExprCall) {
        self.reached_by_call(call);
        let func = call.func.as_ref();
        self.follow(func, call.start());
        self.call_arguments(call);
        self.call_effects(call);
    }

    // What a call changes by itself, kept apart from `call`, whose frame each nested call of a long chain stacks.
    fn call_effects(&mut self, call: &'a ast::ExprCall) {
        let called = self.called_in_full(&call.func);
        self.call_changes(call, called.as_deref());
        if let Expr::Attribute(method) = call.func.as_ref() {
            self.method_changes(call, method);
        }
    }

    // What calling the callable of the dotted name `called` changes: the process, the shared random generator or the
    // load's success, what it is passed, or the module's own finalizer it schedules.
    fn call_changes(&mut self, call: &'a ast::ExprCall, called: Option<&str>) {
        let func = call.func.as_ref();
        // A finalizer of an object the call made is that object's bookkeeping, not a change to the process.
        if let Some(function) = self.process_call(func).or_else(|| self.shared_random(func))
            && !(function == "weakref.finalize"
                && call.arguments.args.first().is_some_and(|object| self.is_call_local(object)))
        {
            self.report(call.start(), Change::Call { function });
        }
        if called.is_some_and(|name| EXITS.contains(&name)) {
            self.raises(call.start(), Some("builtins.SystemExit".to_owned()), false);
        }
        let arguments = &call.arguments.args;
        let flags = called.and_then(harmless_callable);
        if self.library_call(func, flags.is_some()) || flags.is_some_and(|flags| flags.calls == Calls::Now) {
            for argument in arguments.iter().chain(call.arguments.keywords.iter().map(|keyword| &keyword.value)) {
                self.fill(argument.start(), argument);
            }
        }
        if let Some(function) = called.filter(|function| match *function {
            attribute if ATTRIBUTE_BUILTINS.contains(&attribute) => {
                !matches!(arguments.get(1), Some(Expr::StringLiteral(_)))
                    && !arguments.first().is_some_and(|object| {
                        self.is_own_object(object) || (attribute == "builtins.getattr" && self.reads_plainly(object))
                    })
            }
            "builtins.eval" => !matches!(arguments.first(), Some(Expr::StringLiteral(_))),
            function => PROHIBITED_CALLS.contains(&function) || runs_code(function),
        }) {
            self.report(call.start(), Change::Call { function: function.to_owned() });
        }
        if let Expr::Name(name) = func
            && self.names(name.id.as_str()).classes.contains_key(name.id.as_str())
            && self.method(name.id.as_str(), FINALIZER, None, true).is_some()
        {
            self.report(call.start(), Change::Finalizer { class: format!("{}.{}", self.module, name.id) });
        }
        if let (Some(setter), [object, Expr::StringLiteral(name), ..]) = (called, arguments.as_ref())
            && ATTRIBUTE_SETTERS.contains(&setter)
            && let Some(place) = self.written(object)
        {
            let place = format!("{place}.{}", name.value.to_str());
            self.report(call.start(), Change::Write { place, delete: setter.contains("delattr") });
        }
        if let Some(method) = called.and_then(receiver_method)
            && let Some(place) = arguments.first().and_then(|object| self.written(object))
        {
            self.report(call.start(), Change::Fill { method, place });
        }
        let mutator = match func {
            Expr::Call(ast::ExprCall { func: factory, .. }) => {
                self.called_in_full(factory).filter(|name| MARKING_FACTORIES.contains(&name.as_str()))
            }
            _ => called.filter(|name| harmless_callable(name).is_some_and(|flags| flags.mutates)).map(str::to_owned),
        };
        if let Some(function) = mutator
            && let Some(place) = arguments.first().and_then(|object| self.written(object))
        {
            self.report(call.start(), Change::Mutate { function, place });
        }
    }

    // What a method call changes by the method's name: a thread it starts, a task it submits, a shared logger it
    // configures, the subclasses it walks, a registry it adds to, or a container it fills.
    fn method_changes(&mut self, call: &ast::ExprCall, method: &ast::ExprAttribute) {
        let ast::ExprAttribute { value, attr, .. } = method;
        let arguments = &call.arguments.args;
        match attr.as_str() {
            "start" if self.is_thread(value) => {
                self.report(call.start(), Change::Call { function: THREAD_START.to_owned() });
            }
            "submit" if let Some(executor) = self.executor(value) => {
                self.report(call.start(), Change::Call { function: format!("{executor}.submit") });
            }
            // A library adds a `NullHandler` to its own logger so that its records reach no handler by default, which
            // changes nothing another module sees; on the root logger it silences the last-resort handler for all.
            "addHandler"
                if !self.is_root_logger(value)
                    && arguments.first().is_some_and(|handler| self.is_null_handler(handler)) => {}
            "setLevel" | "addHandler" | "removeHandler" | "addFilter" | "removeFilter" if self.is_logger(value) => {
                self.report(call.start(), Change::Call { function: format!("logging.Logger.{attr}") });
            }
            "__subclasses__" => {
                let receiver = UnqualifiedName::from_expr(value).map(|name| name.to_string());
                self.report(call.start(), Change::WalkSubclasses { receiver });
            }
            // A `functools.singledispatch` function's `register` adds to what it dispatches on, and an `abc.ABC`'s
            // to what `isinstance` counts as its subclass; the index keeps it for a function or class of the run. A
            // module's own `register`, as `atexit.register`, is a function the process tables judge.
            "register"
                if !self.reads_plainly(value)
                    && let Some(place) = self.written(value) =>
            {
                self.report(call.start(), Change::Fill { method: attr.to_string(), place });
            }
            _ => self.fill(call.start(), &call.func),
        }
    }

    // A callable the call is given that it calls before it returns, and a module it imports by name. Kept apart from
    // `call`, whose frame each nested call of a long chain stacks.
    fn call_arguments(&mut self, call: &'a ast::ExprCall) {
        if let Some(passed) = self.partial_function(&call.func).or_else(|| self.callback(call)) {
            self.follow_passed(passed, call.start());
        }
        if let Some(module) = self.imported_by(call) {
            self.eager.insert(module);
        }
    }

    // A method that changes a container in place, called on another module's variable or passed to a callable that
    // calls it.
    pub(super) fn fill(&mut self, at: TextSize, method: &Expr) {
        if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = method
            && changes_its_receiver(attr.as_str())
            && let Some(place) = self.written(value)
        {
            self.report(at, Change::Fill { method: attr.to_string(), place });
        }
    }

    // A logger `logging.getLogger` gives, which every module asking for its name shares, or the root logger.
    pub(super) fn is_logger(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Call(ast::ExprCall { func, .. }) => self.qualified(func).as_deref() == Some("logging.getLogger"),
            Expr::Name(name) if self.names(name.id.as_str()).loggers.contains(name.id.as_str()) => true,
            _ => self.is_root_logger(expr),
        }
    }

    // `logging.root`, which `logging.getLogger()` without a name gives, and a name bound to either.
    pub(super) fn is_root_logger(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Call(ast::ExprCall { func, arguments, .. }) => {
                arguments.is_empty() && self.qualified(func).as_deref() == Some("logging.getLogger")
            }
            _ => self.qualified(expr).as_deref() == Some("logging.root"),
        }
    }

    fn is_null_handler(&self, expr: &Expr) -> bool {
        expr.as_call_expr().is_some_and(|call| self.qualified(&call.func).as_deref() == Some("logging.NullHandler"))
    }

    pub(super) fn is_thread(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Call(ast::ExprCall { func, .. }) => self.is_thread_class(func),
            Expr::Name(name) => self.names(name.id.as_str()).threads.contains(name.id.as_str()),
            _ => false,
        }
    }

    // A class of `THREAD_CLASSES`, or the module's own class with one among its bases.
    fn is_thread_class(&self, class: &Expr) -> bool {
        if self.qualified(class).is_some_and(|name| THREAD_CLASSES.contains(&name.as_str())) {
            return true;
        }
        let own = class.as_name_expr().and_then(|name| self.names(name.id.as_str()).classes.get(name.id.as_str()));
        let order = own.and_then(|own| self.method_order(own.name.as_str(), &mut Vec::new()));
        order.into_iter().flatten().any(|base| match base {
            Base::Other(other) => {
                let segments: Vec<&str> = other.split('.').collect();
                let name = qualified(&segments, &self.names(segments[0]).aliases);
                name.is_some_and(|name| THREAD_CLASSES.contains(&name.as_str()))
            }
            Base::Own(_) => false,
        })
    }

    // The class of a new executor, or of the one a name holds.
    pub(super) fn executor(&self, expr: &Expr) -> Option<&'static str> {
        match expr {
            Expr::Call(ast::ExprCall { func, .. }) => {
                let class = self.qualified(func)?;
                EXECUTORS.into_iter().find(|executor| *executor == class)
            }
            Expr::Name(name) => self.names(name.id.as_str()).executors.get(name.id.as_str()).copied(),
            _ => None,
        }
    }

    pub(super) fn write(&mut self, target: &Expr, delete: bool) {
        match target {
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for element in elts {
                    self.write(element, delete);
                }
            }
            Expr::Starred(ast::ExprStarred { value, .. }) => self.write(value, delete),
            Expr::Attribute(ast::ExprAttribute { value, attr, .. }) if self.is_logger(value) => {
                self.report(target.start(), Change::Write { place: format!("logging.Logger.{attr}"), delete });
            }
            Expr::Attribute(_) | Expr::Subscript(_) => {
                // A use of `sys.modules` is a change of its own, which the walk over the target reports.
                if let Some(place) = self.written(target).filter(|place| {
                    !place.strip_prefix(SYS_MODULES).is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
                }) {
                    self.report(target.start(), Change::Write { place, delete });
                }
            }
            _ => {}
        }
    }

    // The written place as a dotted path from the imported name it starts at, with `[...]` for each item.
    // A class the module defines, an instance of one, or the receiver of the method a load-time call runs: an attribute
    // of any is the module's own state.
    fn is_own_object(&self, expr: &Expr) -> bool {
        let Expr::Name(name) = expr else {
            return false;
        };
        let name = name.id.as_str();
        self.frame.as_ref().and_then(|frame| frame.receiver).is_some_and(|(receiver, _)| receiver == name)
            || self.names(name).classes.contains_key(name)
            || self.instance_of(name).is_some()
    }

    // An object the load-time call made, through its attributes and items: one no name holds, as a call's result, one a
    // followed function binds itself, or the instance its `__init__` builds. A name of a module or a parameter may hold
    // one that outlives the call.
    fn is_call_local(&self, object: &Expr) -> bool {
        let mut root = object;
        while let Expr::Attribute(ast::ExprAttribute { value, .. })
        | Expr::Subscript(ast::ExprSubscript { value, .. }) = root
        {
            root = value;
        }
        let Expr::Name(name) = root else {
            return true;
        };
        let name = name.id.as_str();
        self.frame.as_ref().is_some_and(|frame| match frame.receiver {
            Some((receiver, _)) if receiver == name => frame.building,
            _ => frame.decorated == Some(name) || (frame.bound.contains(name) && !frame.parameters.contains(name)),
        })
    }

    // A module, or an object of the standard library or the builtins, whose attribute a `getattr` only reads.
    fn reads_plainly(&self, expr: &Expr) -> bool {
        let module = UnqualifiedName::from_expr(expr).is_some_and(|name| {
            let modules = &self.names(name.segments()[0]).modules;
            modules.contains(name.segments()[0]) && modules.contains(name.to_string().as_str())
        });
        module || self.called_in_full(expr).is_some_and(|name| is_stdlib_root(PythonVersion::PY315.minor, &name))
    }

    pub(super) fn written(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Name(_) if self.is_builtins_namespace(expr) => Some("builtins".to_owned()),
            Expr::Name(name) => self.aliased(name.id.as_str()).cloned(),
            Expr::Attribute(ast::ExprAttribute { value, attr, .. }) => Some(format!("{}.{attr}", self.written(value)?)),
            Expr::Named(ast::ExprNamed { value, .. }) => self.written(value),
            // `vars(module)` is the module's namespace, whose keys are its attributes.
            Expr::Subscript(ast::ExprSubscript { value, slice, .. }) if let Some(module) = self.namespace(value) => {
                let module = self.written(module)?;
                Some(match slice.as_string_literal_expr() {
                    Some(key) => format!("{module}.{}", key.value.to_str()),
                    None => format!("{module}[...]"),
                })
            }
            Expr::Subscript(ast::ExprSubscript { value, .. }) => Some(format!("{}[...]", self.written(value)?)),
            // The context `decimal.getcontext()` gives is the thread's, which every module running in it shares.
            Expr::Call(ast::ExprCall { func, arguments, .. })
                if arguments.is_empty() && self.qualified(func).as_deref() == Some("decimal.getcontext") =>
            {
                Some("decimal.getcontext()".to_owned())
            }
            Expr::Call(_) => self
                .dynamic(expr, |object| self.written(object))
                .or_else(|| Some(format!("{}.__dict__", self.written(self.namespace(expr)?)?))),
            _ => None,
        }
    }

    // `__builtins__` the module does not bind, which every module shares.
    fn is_builtins_namespace(&self, expr: &Expr) -> bool {
        expr.as_name_expr().is_some_and(|name| {
            let name = name.id.as_str();
            name == "__builtins__"
                && !self.bound.contains(name)
                && !self.frame.as_ref().is_some_and(|frame| frame.bound.contains(name))
        })
    }

    // The object `vars(object)` gives the namespace of, or `__builtins__`, which outside `__main__` is the namespace of
    // the builtins.
    fn namespace<'e>(&self, expr: &'e Expr) -> Option<&'e Expr> {
        if self.is_builtins_namespace(expr) {
            return Some(expr);
        }
        let Expr::Call(ast::ExprCall { func, arguments, .. }) = expr else {
            return None;
        };
        match &arguments.args[..] {
            [object] if self.builtin(func) == Some("vars") => Some(object),
            _ => None,
        }
    }
}

fn listed(table: &[&str], name: &str) -> bool {
    table.binary_search(&name).is_ok()
}

// The method a call of `function` runs on its first argument when that changes it in place: an unbound method of a
// builtin class, as `list.append(HANDLERS, f)`, or an `operator` function, as `operator.setitem(TABLE, key, f)`.
fn receiver_method(function: &str) -> Option<String> {
    let (owner, name) = function.rsplit_once('.').unwrap_or_default();
    let method = match (owner, name.trim_matches('_')) {
        ("operator", "iconcat") => "__iadd__".to_owned(),
        ("operator", operation) => format!("__{operation}__"),
        (
            "builtins.bytearray" | "builtins.dict" | "builtins.list" | "builtins.object" | "builtins.set"
            | "builtins.type",
            _,
        ) => name.to_owned(),
        _ => return None,
    };
    changes_its_receiver(&method).then_some(method)
}
