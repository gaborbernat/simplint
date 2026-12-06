// How each binding and control-flow statement changes what the module's names hold as the walk passes it: imports,
// assignments, definitions, decorators, iteration, and `if`, `match` and `with` statements.
use ruff_python_ast::visitor::Visitor;
use ruff_python_ast::{self as ast, Expr};
use ruff_text_size::Ranged;
use rustc_hash::FxHashMap;

use super::calls::returned_functions;
use super::{AtLoad, Code, Held, OwnCallee};
use crate::project::facts::effects::{Change, Reach, from_modules};
use crate::project::facts::forms::ITERATE;
use crate::project::facts::runtime::{Constants, Runs, branches, clauses, never_runs};
use crate::project::facts::values::{Value, assigned, bind, value};
use crate::syntax::{
    alias_binding, alias_root_binding, catches_warnings, decorator_callee, imported_module, is_main_test,
};

impl<'a> AtLoad<'a> {
    pub(super) fn bind(&mut self, name: &'a str) {
        if let Some(scope) = self.reaches.as_mut().and_then(|reaches| reaches.class_instances.last_mut()) {
            scope.remove(name);
        }
        if self.in_class {
            return;
        }
        if let Some(frame) = &mut self.frame {
            frame.bound.insert(name);
            frame.names.forget(name);
            return;
        }
        if self.names.forget(name) {
            self.memo.clear();
        }
        if let Some(reaches) = &mut self.reaches {
            reaches.instances.remove(name);
            reaches.renamed.remove(name);
            reaches.partials.remove(name);
        }
        self.bound.insert(name.to_owned());
    }

    // What each name a binding stores holds from here on; a class body's names are attributes, which the walk reads
    // through the class.
    pub(super) fn store(&mut self, stored: Vec<(&'a str, Value<Held<'a>>)>) {
        if self.in_class {
            return;
        }
        for (name, held) in stored {
            self.names_mut().values.insert(name, held);
        }
    }

    pub(super) fn store_bound(&mut self, target: &'a Expr, held: &Value<Held<'a>>) {
        let mut stored = Vec::new();
        bind(target, held, &mut |name, held| stored.push((name, held)));
        self.store(stored);
    }

    // A name bound to a new `threading.Thread`, a shared logger, or another name for an imported object or the module's
    // own function, whose changes and calls are the object's.
    pub(super) fn bind_instance(&mut self, name: &'a str, value: &'a Expr) {
        if self.is_thread(value) {
            self.names_mut().threads.insert(name);
        }
        if let Some(executor) = self.executor(value) {
            self.names_mut().executors.insert(name, executor);
        }
        if self.is_logger(value) {
            self.names_mut().loggers.insert(name);
        }
        let root = || self.is_root_logger(value).then(|| "logging.root".to_owned());
        if let Some(target) = self.qualified(value).or_else(root) {
            self.names_mut().aliases.insert(name, target);
        }
        // Calling a `functools.partial` calls the function it holds.
        let value = self.partial_function(value).unwrap_or(value);
        if let Expr::Name(function) = value
            && let Some(function) = self.names(function.id.as_str()).functions.get(function.id.as_str()).copied()
        {
            self.names_mut().functions.insert(name, function);
        }
        if let Expr::Lambda(lambda) = value {
            self.names_mut().functions.insert(name, Code::Lambda(lambda));
        }
    }

    pub(super) fn import(&mut self, names: &'a [ast::Alias], lazy: bool) {
        for alias in names {
            let target =
                if alias.asname.is_some() { alias.name.to_string() } else { alias_root_binding(alias).to_owned() };
            self.alias(alias_root_binding(alias), Some(target));
            if lazy {
                self.names_mut().lazy.insert(alias_root_binding(alias), vec![alias.name.to_string()]);
            } else if !self.waits(alias.name.as_str()) {
                self.eager.insert(alias.name.to_string());
            }
            if !self.in_class {
                let modules = &mut self.names_mut().modules;
                modules.insert(alias_root_binding(alias));
                modules.insert(alias.name.as_str());
            }
        }
    }

    pub(super) fn import_from(&mut self, import: &'a ast::StmtImportFrom) {
        let module = imported_module(self.module_path, import);
        if !import.is_lazy && module.as_ref().is_none_or(|module| !self.waits(module)) {
            self.eager.extend(from_modules(self.module_path, import));
        }
        for alias in &import.names {
            if alias.name.as_str() == "*" {
                self.unbound = true;
            } else {
                let target = module.as_ref().map(|module| format!("{module}.{}", alias.name));
                self.alias(alias_binding(alias), target);
                // Importing a name reads it from the module, which runs a module `__getattr__` that supplies it.
                if let Some(module) = &module {
                    // A lazy one reads the name at its first use instead.
                    if import.is_lazy {
                        let loads = vec![module.clone(), format!("{module}.{}", alias.name)];
                        self.names_mut().lazy.insert(alias_binding(alias), loads);
                    } else {
                        self.reads.insert(format!("{module}.{}", alias.name));
                    }
                    let read = Reach::Member { attribute: alias.name.to_string(), called: false };
                    self.reach_through(alias.start(), read, module.clone(), true);
                }
            }
        }
    }

    // A name whose source module is unknown still binds it, but holds no module to follow.
    fn alias(&mut self, bound: &'a str, target: Option<String>) {
        self.bind(bound);
        if !self.in_class
            && let Some(target) = target
        {
            self.names_mut().aliases.insert(bound, target);
        }
    }

    fn decorator(&mut self, expr: &'a Expr) {
        if !expr.is_call_expr() {
            self.decorator = Some(expr.start());
            self.follow(expr, expr.start());
            self.decorator = None;
            if let Some(function) = self.process_call(expr) {
                self.report(expr.start(), Change::Call { function });
            }
            if let Some(name) = self.called_name(expr) {
                self.reach(expr.start(), Reach::Decorator { called: false }, name);
            }
            self.fill(expr.start(), expr);
        }
        if let Some(reaches) = &mut self.reaches {
            reaches.decorating = Some(expr.range());
        }
        self.visit_expr(expr);
        // A decorator factory returns the decorator its nested function defines, which then runs on the definition.
        if let Expr::Call(call) = expr
            && let Some((factory, path)) = self.own_callee(&call.func)
            && let Code::Function(factory) = factory.function
        {
            self.decorator = Some(expr.start());
            for decorator in returned_functions(factory) {
                let callee = OwnCallee { function: Code::Function(decorator), receiver: None };
                self.follow_callee(callee, format!("{path}.{}", decorator.name), expr.start());
            }
            self.decorator = None;
        }
    }

    pub(super) fn start_iterating(&mut self, iterated: &'a Expr) {
        self.reached_by_protocol(iterated, ITERATE);
        self.visit_expr(iterated);
    }

    // What a `for` clause runs for each element: the binding of its target and its conditions.
    pub(super) fn take_each(&mut self, comprehension: &'a ast::Comprehension) {
        let elements = value(&comprehension.iter, self).elements();
        self.visit_expr(&comprehension.target);
        self.store_bound(&comprehension.target, &elements);
        for condition in &comprehension.ifs {
            self.visit_expr(condition);
        }
    }

    // The rest of a generator expression the walk saw made, which a read of the name holding it may consume.
    pub(super) fn consume(&mut self, generator: &'a ast::ExprGenerator) {
        let (first, rest) = generator.generators.split_first().expect("a generator expression has a `for` clause");
        self.take_each(first);
        for comprehension in rest {
            self.visit_comprehension(comprehension);
        }
        self.visit_expr(&generator.elt);
    }

    pub(super) fn function_statement(&mut self, function: &'a ast::StmtFunctionDef) {
        for decorator in &function.decorator_list {
            self.decorator(&decorator.expression);
        }
        for default in function.parameters.iter_non_variadic_params().filter_map(|parameter| parameter.default()) {
            self.visit_expr(default);
        }
        self.bind(function.name.as_str());
        if !self.in_class {
            self.names_mut().functions.insert(function.name.as_str(), Code::Function(function));
            // Another module's decorator puts what it returns in the function's place.
            let replaced = function.decorator_list.iter().find_map(|decorator| {
                let decorator = decorator_callee(decorator);
                self.called_name(decorator).filter(|_| self.own_callee(decorator).is_none())
            });
            if let Some(decorator) = replaced {
                let made = Value::Made(Held::Dotted(decorator), Vec::new());
                self.names_mut().values.insert(function.name.as_str(), made);
            }
        }
    }

    pub(super) fn class_statement(&mut self, class: &'a ast::StmtClassDef) {
        for decorator in &class.decorator_list {
            self.decorator(&decorator.expression);
        }
        self.reached_by_class(class);
        if let Some(arguments) = &class.arguments {
            self.visit_arguments(arguments);
        }
        if !self.in_class && self.frame.is_none() {
            self.classes.push((class.name.to_string(), class.start()));
        }
        self.bind(class.name.as_str());
        let in_class = std::mem::replace(&mut self.in_class, true);
        if let Some(reaches) = &mut self.reaches {
            reaches.class_instances.push(FxHashMap::default());
        }
        self.visit_body(&class.body);
        if let Some(reaches) = &mut self.reaches {
            reaches.class_instances.pop();
        }
        self.in_class = in_class;
        if !in_class {
            self.names_mut().classes.insert(class.name.as_str(), class);
        }
        self.class_created(class);
    }

    pub(super) fn match_statement(&mut self, statement: &'a ast::StmtMatch) {
        self.visit_expr(&statement.subject);
        let held = value(&statement.subject, self);
        for case in &statement.cases {
            self.visit_pattern(&case.pattern);
            let mut stored = Vec::new();
            captures(&case.pattern, &held, &mut stored);
            for (name, _) in &stored {
                self.bind(name);
            }
            self.store(stored);
            if let Some(guard) = &case.guard {
                self.visit_expr(guard);
            }
            self.visit_body(&case.body);
        }
    }

    pub(super) fn with_statement(&mut self, statement: &'a ast::StmtWith) {
        for variable in statement.items.iter().filter_map(|item| item.optional_vars.as_deref()) {
            self.write(variable, false);
        }
        let outer = self.catching_warnings;
        self.catching_warnings |=
            catches_warnings(&statement.items, |func, name| self.qualified(func).as_deref() == Some(name));
        for item in &statement.items {
            self.visit_expr(&item.context_expr);
            let entered = entered(value(&item.context_expr, self));
            if let Some(variable) = &item.optional_vars {
                self.visit_expr(variable);
                self.store_bound(variable, &entered);
                // An executor's `__enter__` gives the executor.
                if let Expr::Name(name) = variable.as_ref()
                    && !self.in_class
                    && let Some(executor) = self.executor(&item.context_expr)
                {
                    self.names_mut().executors.insert(name.id.as_str(), executor);
                }
            }
        }
        self.visit_body(&statement.body);
        self.catching_warnings = outer;
    }

    pub(super) fn assign_statement(&mut self, targets: &'a [Expr], assigned_value: &'a Expr) {
        // A generator expression runs its first iterable when made, and the rest only as something consumes it.
        let made = match (targets, assigned_value) {
            ([Expr::Name(name)], Expr::Generator(generator)) if self.frame.is_none() && !self.in_class => {
                Some((name.id.as_str(), generator))
            }
            _ => None,
        };
        match made {
            Some((_, generator)) => self.start_iterating(&generator.generators[0].iter),
            None => self.visit_expr(assigned_value),
        }
        let stored = assigned(targets, assigned_value, self);
        for target in targets {
            self.write(target, false);
            self.visit_expr(target);
        }
        if !self.in_class {
            for (name, value) in paired(targets, assigned_value) {
                self.bind_instance(name, value);
            }
        }
        self.bind_reached(targets, assigned_value);
        self.store(stored);
        if let Some((name, generator)) = made {
            self.names.generators.insert(name, generator);
        }
    }

    pub(super) fn if_statement(&mut self, stmt: &'a ast::StmtIf) {
        let mut reached = self.reached;
        // What each name holds after the statement is what it holds after any branch that may run; a test runs on what
        // the tests before it, which failed, left.
        let mut failing = self.names_mut().values.clone();
        let mut after = Vec::new();
        // Whether every test so far reads only the platform or the Python version, so the next clause runs on some
        // platforms or versions alone.
        let mut platform_chain = true;
        for (test, body) in clauses(stmt) {
            if never_runs(reached) {
                break;
            }
            platform_chain &= test.is_none_or(|test| self.is_platform_test(test));
            self.names_mut().values.clone_from(&failing);
            let (holds, fails) = test.map_or((Runs::Always, Runs::Never), |test| {
                self.visit_expr(test);
                // A module flag can change before the branch runs, so only literal tests count as constant.
                if requires_main(test) { (Runs::Never, Runs::Always) } else { branches(test, &Constants::default()) }
            });
            failing.clone_from(&self.names_mut().values);
            let runs = reached.and(holds);
            if !never_runs(runs) {
                let outer = std::mem::replace(&mut self.reached, runs);
                // A clause that only a platform or Python version runs may raise where it does not apply.
                let platform = usize::from(platform_chain);
                self.platform_branches += platform;
                self.visit_body(body);
                self.platform_branches -= platform;
                after.push(std::mem::take(&mut self.names_mut().values));
                self.reached = outer;
            }
            reached = reached.and(fails);
        }
        if !never_runs(reached) {
            after.push(failing);
        }
        let mut joined: FxHashMap<&'a str, Vec<Value<Held<'a>>>> = FxHashMap::default();
        for (name, held) in after.into_iter().flatten() {
            joined.entry(name).or_default().push(held);
        }
        self.names_mut().values = joined.into_iter().map(|(name, held)| (name, Value::either(held))).collect();
    }
}

// What `with` binds to its target: what the context manager's `__enter__` returns, which is commonly the manager
// itself or, for a manager outside the run as `contextlib.nullcontext(value)`, what the call was given.
fn entered(manager: Value<Held<'_>>) -> Value<Held<'_>> {
    match manager {
        Value::Made(held, passed) => Value::either(std::iter::once(Value::Made(held, Vec::new())).chain(passed)),
        Value::Builtin | Value::New(_) | Value::Mapping(..) => Value::Builtin,
        manager => manager.derived(),
    }
}

// The instance an `except` clause catches of the class, or each of the classes of a tuple, it names.
pub(super) fn raised(caught: Value<Held<'_>>) -> Value<Held<'_>> {
    match caught {
        Value::Named(class) => Value::Made(class, Vec::new()),
        Value::New(classes) | Value::Either(classes) => Value::either(classes.into_iter().map(raised)),
        caught => caught.derived(),
    }
}

// The names a `match` pattern captures, each with what it holds of the subject.
fn captures<'p, 'a>(pattern: &'p ast::Pattern, subject: &Value<Held<'a>>, found: &mut Vec<(&'p str, Value<Held<'a>>)>) {
    match pattern {
        ast::Pattern::MatchAs(ast::PatternMatchAs { pattern, name, .. }) => {
            if let Some(name) = name {
                found.push((name.as_str(), subject.clone()));
            }
            if let Some(pattern) = pattern {
                captures(pattern, subject, found);
            }
        }
        ast::Pattern::MatchOr(ast::PatternMatchOr { patterns, .. }) => {
            for pattern in patterns {
                captures(pattern, subject, found);
            }
        }
        // A `*rest` capture gets a new list of the elements it matched.
        ast::Pattern::MatchSequence(ast::PatternMatchSequence { patterns, .. }) => {
            let elements = subject.elements();
            for pattern in patterns {
                match pattern {
                    ast::Pattern::MatchStar(ast::PatternMatchStar { name: Some(name), .. }) => {
                        found.push((name.as_str(), Value::New(vec![elements.clone()])));
                    }
                    pattern => captures(pattern, &elements, found),
                }
            }
        }
        ast::Pattern::MatchMapping(ast::PatternMatchMapping { patterns, rest, .. }) => {
            for pattern in patterns {
                captures(pattern, &subject.indexed(), found);
            }
            if let Some(rest) = rest {
                found.push((rest.as_str(), Value::Mapping(vec![subject.elements()], vec![subject.indexed()])));
            }
        }
        ast::Pattern::MatchClass(ast::PatternMatchClass { arguments, .. }) => {
            let attributes = subject.derived();
            let keywords = arguments.keywords.iter().map(|keyword| &keyword.pattern);
            for pattern in arguments.patterns.iter().chain(keywords) {
                captures(pattern, &attributes, found);
            }
        }
        _ => {}
    }
}

// Each name an assignment binds with the value it binds: one name, or each of a tuple unpacked from a tuple display
// of as many values.
fn paired<'e>(targets: &'e [Expr], value: &'e Expr) -> Vec<(&'e str, &'e Expr)> {
    match (targets, value) {
        ([Expr::Name(name)], _) => vec![(name.id.as_str(), value)],
        ([Expr::Tuple(ast::ExprTuple { elts: targets, .. })], Expr::Tuple(ast::ExprTuple { elts: values, .. }))
            if targets.len() == values.len() =>
        {
            let pairs = targets.iter().zip(values).filter_map(|(target, value)| Some((target.as_name_expr()?, value)));
            pairs.map(|(target, value)| (target.id.as_str(), value)).collect()
        }
        _ => Vec::new(),
    }
}

// A test such as `__name__ == "__main__" and not __package__` holds only when the module runs as a script.
fn requires_main(test: &Expr) -> bool {
    match test {
        Expr::BoolOp(ast::ExprBoolOp { op: ast::BoolOp::And, values, .. }) => values.iter().any(requires_main),
        _ => is_main_test(test),
    }
}
