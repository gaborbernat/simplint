// What a module-level statement of a loading module reaches and changes.
use std::ops::ControlFlow::{self, Break, Continue};
use std::rc::Rc;

use super::definitions::{Depth, container, registers};
use super::{
    Cause, Collected, Definition, Edges, FullBody, OwnCode, OwnRuns, PassedChange, Reached, ReachedBody, Summaries,
    Unknown, Verdict, components,
};
use crate::project::facts::changes_its_receiver;
use crate::project::facts::{Callee, LoadCall, Protocol, Reach, Returns, Shape};
use crate::project::index::FileId;
use crate::project::index::call_targets::Target;

impl<'r> Summaries<'r> {
    // What loading a module a function imports runs in the run, its own functions included.
    pub(super) fn load_edges(&self, module: FileId) -> Edges {
        let calls = &self.facts[&module].load_effects.calls;
        let mut load = Edges::empty(Verdict::Harmless);
        for (call, target) in calls.iter().zip(self.targets(module)) {
            let reached = self.reached(module, call, target, OwnCode::Runs);
            load.blocked = reached.unknown.iter().map(Unknown::verdict).fold(load.blocked, Verdict::join);
            for run in reached.runs {
                load.blocked = load.blocked.join(self.load_changes(module, call, target, &run));
                match self.applied(run.node, &call.reach) {
                    Some(applied) => {
                        load.callees.extend(applied.callees);
                        load.blocked = load.blocked.join(applied.blocked);
                    }
                    None => load.callees.push(run.node),
                }
            }
        }
        load
    }

    // What the changes a run makes to the objects a load-time statement of `module` passes it come to: a parameter's to
    // what a call passes, and the receiver's to the object the statement names, which outlives the statement. What the
    // statement builds, the definition a decorator or a hook is handed, and what a function of the module itself passes
    // on are changes the walk does not judge.
    pub(in crate::project::index) fn load_changes(
        &self,
        module: FileId,
        call: &LoadCall,
        target: &Target<FileId>,
        run: &ReachedBody,
    ) -> Verdict {
        let passed = |position: Option<u16>, name: &str, default: Option<&Shape>, method: bool| match (
            &call.reach,
            &call.arguments,
        ) {
            (Reach::Call, Some(arguments)) => {
                self.passed_to(module, arguments, position, name, default, method).verdict()
            }
            // A plain decorator's first parameter is the definition its statement has just made, which takes what is
            // stored on it as its own, as the decorator setting it directly does.
            (Reach::Decorator { called: false }, _) if position == Some(0) && !method => Verdict::Harmless,
            _ => Verdict::Unproven,
        };
        let changed = |object: &str| Verdict::Unsafe(Cause::Changes { subject: Rc::from(object), call: false });
        if let Some(sites) = &run.through_own {
            return sites.clone();
        }
        self.changes(run.node).iter().fold(Verdict::Harmless, |verdict, change| {
            verdict.join(match change {
                PassedChange::Parameter { position, name, call: method, default } => {
                    passed(*position, name, default.as_ref(), *method)
                }
                // An instance the statement builds in place is its own.
                PassedChange::Receiver { .. }
                    if matches!(call.reach, Reach::Member { .. } | Reach::Protocol(_)) && !call.held =>
                {
                    Verdict::Unproven
                }
                PassedChange::Receiver { .. } if matches!(call.reach, Reach::Member { .. } | Reach::Protocol(_)) => {
                    changed(&call.name)
                }
                // A method called through its class, as `Base.method(obj)`, takes its receiver first.
                PassedChange::Receiver { class: false } if self.names_a_class(target) => {
                    passed(Some(0), "", None, false)
                }
                PassedChange::Receiver { .. } => match call.name.rsplit_once('.') {
                    Some((object, _)) if matches!(call.reach, Reach::Call | Reach::Decorator { .. }) => changed(object),
                    _ => Verdict::Unproven,
                },
            })
        })
    }

    // What a load-time statement of `module` runs in other modules of the run, and of the module's own functions what
    // `own` says. A name the module binds to a value stays its own load effect either way.
    pub(in crate::project::index) fn reached(
        &self,
        module: FileId,
        call: &LoadCall,
        target: &Target<FileId>,
        own: OwnCode,
    ) -> Reached {
        if let Some(node) = self.module_member_read(call, target) {
            return self.runs_of(module, call, target, vec![ReachedBody::read(node)], own);
        }
        let definition = self.definition(target);
        let instance = matches!(definition, Definition::Instance(_)) || !call.held;
        let Some((reach, definition)) = self.held_reach(call, target, definition) else {
            return Reached::default();
        };
        let runs = match (reach, definition) {
            (Reach::Unproven { text, called: true }, Definition::Body(class))
                if self.aliases(class, text, &call.name) =>
            {
                Continue(self.alias_runs(class))
            }
            (Reach::Unproven { .. }, definition) if self.settles_unproven(&definition, target) => Continue(Vec::new()),
            (Reach::Unproven { text, .. }, _) => Break(unknown(Unknown::object(text.clone()))),
            // Calling or decorating with a property's value runs its getter once, which the read of the attribute
            // reports.
            (Reach::Call | Reach::Decorator { .. }, Definition::Body(node)) if self.is_property(node) => {
                Continue(Vec::new())
            }
            // `@factory(...)` decorates with the closure the factory returns, which runs on the decorated definition.
            (Reach::Decorator { called: true }, Definition::Body(node)) => Continue(
                std::iter::once(node).chain(self.closures(node, Depth::Direct)).map(ReachedBody::called).collect(),
            ),
            // Building such a class runs only its bases outside the run, as calling one of them does.
            (Reach::Call, Definition::Body(node)) if self.builds_outside(node) => Continue(Vec::new()),
            (Reach::Call | Reach::Decorator { .. } | Reach::Metaclass | Reach::Passed, Definition::Body(node)) => {
                Continue(vec![ReachedBody::called(node)])
            }
            (Reach::Base, Definition::Body(node)) => {
                Continue(self.subclass_hooks(node).into_iter().map(ReachedBody::called).collect())
            }
            (Reach::Member { attribute, called }, Definition::Body(class)) => {
                match self.member_runs(module, class, attribute, *called, instance) {
                    Ok(runs) => Continue(runs),
                    Err(callee) => Break(unknown(Unknown::code(callee, false))),
                }
            }
            (Reach::Protocol(protocol), Definition::Body(node)) => {
                match self.protocol_runs(module, node, *protocol, instance) {
                    Ok(runs) => Continue(runs),
                    Err(found) => Break(unknown(found)),
                }
            }
            (reach, definition) => self.value_runs(module, call, target, reach, definition),
        };
        match runs {
            Continue(runs) => self.runs_of(module, call, target, runs, own),
            Break(reached) => reached,
        }
    }

    // What a statement reaching a name that holds no function or class of the run runs, or what it comes to.
    fn value_runs(
        &self,
        module: FileId,
        call: &LoadCall,
        target: &Target<FileId>,
        reach: &Reach,
        definition: Definition<'_>,
    ) -> ControlFlow<Reached, Vec<ReachedBody>> {
        let holds = |named: &Callee| self.holds_builtin(module, named);
        Continue(match (reach, definition) {
            // A variable passed is data, unless it names a method of an object another module holds, which may change
            // the object. What a module the run does not read defines is unknown code.
            (Reach::Passed, Definition::Value(file)) => match target {
                Target::Run(_, path) if path.contains('.') && !self.reads_a_literal(file, path) => {
                    return Break(unknown(Unknown::object(call.name.clone())));
                }
                _ => Vec::new(),
            },
            // A builtin value's method that runs dunder methods of what it is passed is harmless only on builtin
            // values.
            (Reach::Call | Reach::Member { called: true, .. }, Definition::Returned) if passes_unknown(call, holds) => {
                return Break(match &call.reach {
                    Reach::Member { attribute, .. } => unknown(Unknown::object(format!("{}.{attribute}", call.name))),
                    _ => unknown(Unknown::object(call.name.clone())),
                });
            }
            // A method of a literal constant reads a builtin value.
            (Reach::Call, Definition::Value(file))
                if self.reads_a_literal(file, &call.name) && !passes_unknown(call, holds) =>
            {
                Vec::new()
            }
            // Advancing a generator another module made runs its function's body.
            (Reach::Protocol(Protocol::Iter | Protocol::Next), Definition::Value(_))
                if let Target::Run(file, variable) = target
                    && let Some(node) = self.generator_made(*file, variable) =>
            {
                vec![ReachedBody::called(node)]
            }
            // Calling what a function of another module returned, as `inc = counter()`, runs a closure it returns.
            (Reach::Call, Definition::Value(file))
                if let Target::Run(_, variable) = target
                    && let Some(closures) = self.closures_made(file, variable) =>
            {
                closures.into_iter().map(ReachedBody::called).collect()
            }
            // A form on a value another module holds runs what its class defines, unless a literal, a builtin type or a
            // callable outside the run made the value. One on what calling the value returned is left to the report of
            // the call, unless a literal's method gave one of the values it holds.
            (Reach::Protocol(protocol), Definition::Value(file))
                if (call.held || self.gives_an_element(file, &call.name)) && file != module && !protocol.optional() =>
            {
                match target {
                    Target::Run(origin, path) if self.holds_settled(file, *origin, path, *protocol) => Vec::new(),
                    _ => return Break(unknown(Unknown::object(protocol.on(&call.name)))),
                }
            }
            // A protocol on what a value made is left to the report of the call that made it.
            (
                reach @ (Reach::Call | Reach::Decorator { .. } | Reach::Member { .. }),
                Definition::Unread(file) | Definition::Value(file),
            )
            | (reach @ Reach::Passed, Definition::Unread(file))
            | (
                reach @ (Reach::Decorator { .. } | Reach::Member { .. } | Reach::Protocol(_)),
                Definition::CompiledClass(file),
            )
            // A base or metaclass held in a variable, as one a factory built, may run any hook.
            | (reach @ (Reach::Base | Reach::Metaclass), Definition::Value(file))
                if file != module =>
            {
                return Break(self.unread_reach(module, file, call, target, reach));
            }
            _ => Vec::new(),
        })
    }

    // What a statement reading a name of a module itself runs, the module's `__getattr__` for a name it does not bind.
    fn module_member_read(&self, call: &LoadCall, target: &Target<FileId>) -> Option<usize> {
        match (&call.reach, target) {
            (Reach::Member { attribute, .. }, Target::Run(file, path)) if path.is_empty() => {
                self.module_read(*file, attribute)
            }
            _ => None,
        }
    }

    // Whether the expression a call is on subscripts the class itself, as `Class[int]` makes a generic alias.
    fn aliases(&self, class: usize, text: &str, name: &str) -> bool {
        self.is_class(class) && text.strip_prefix(name).is_some_and(|rest| rest.starts_with('['))
    }

    // Calling a generic alias builds the class, then sets `__orig_class__` on the instance.
    fn alias_runs(&self, class: usize) -> Vec<ReachedBody> {
        let built = (!self.builds_outside(class)).then_some(class);
        let setattr = self.member(&self.key(class), "__setattr__");
        built.into_iter().chain(setattr).map(ReachedBody::called).collect()
    }

    // What reading or calling a member of a class or its instance runs, its read hooks included, else the unknown
    // callee.
    fn member_runs(
        &self,
        module: FileId,
        class: usize,
        attribute: &str,
        called: bool,
        instance: bool,
    ) -> Result<Vec<ReachedBody>, String> {
        let found = match self.member(&self.key(class), attribute) {
            None if called
                && self.calls_unknown(class, module)
                && !self.gives_harmlessly(&self.key(class), attribute) =>
            {
                return Err(format!("{}.{attribute}", self.dotted(class)));
            }
            None => None,
            Some(node) => {
                let property = instance && self.is_property(node);
                (called || property).then_some(ReachedBody { node, read: property || !called, through_own: None })
            }
        };
        let hooks = self.read_hooks(class, attribute, instance).into_iter().map(ReachedBody::read);
        Ok(found.into_iter().chain(hooks).collect())
    }

    // What a form on a class or its instance runs, or one on what a function returned, else the unknown callee.
    fn protocol_runs(
        &self,
        module: FileId,
        node: usize,
        protocol: Protocol,
        instance: bool,
    ) -> Result<Vec<ReachedBody>, Unknown> {
        if self.is_class(node) {
            let found = if instance { self.dunder(node, protocol) } else { self.class_dunder(node, protocol) };
            return match found {
                Ok(nodes) => Ok(nodes.into_iter().map(ReachedBody::called).collect()),
                Err(()) if protocol.optional() || self.file(node) == module => Ok(Vec::new()),
                Err(()) => Err(Unknown::code(protocol.on(&self.dotted(node)), false)),
            };
        }
        // Calling what a function returned that returns only closures runs one of them, or one they return in turn, as
        // a name a decorator replaced does; any other form is on a plain function, whose dunders are builtin.
        if self.returns(node, Returns::Closures) {
            let closures = self.closures(node, Depth::Nested).into_iter().map(ReachedBody::called);
            return Ok(if protocol == Protocol::Call { closures.collect() } else { Vec::new() });
        }
        // Iterating what a generator function returned runs the function's body; any other form runs the generator's
        // own methods.
        if self.returns(node, Returns::Generator) {
            return Ok(if matches!(protocol, Protocol::Iter | Protocol::Next) {
                vec![ReachedBody::called(node)]
            } else {
                Vec::new()
            });
        }
        // A form on what a function returned runs unknown code, unless the function returns only builtin values or
        // instances of classes outside the run.
        if protocol.optional() || self.returns(node, Returns::Builtin) || self.returns_outside_instances(node) {
            Ok(Vec::new())
        } else {
            Err(Unknown::object(protocol.on(&format!("{}()", self.dotted(node)))))
        }
    }

    // The bodies a load-time statement of `module` runs, each with whether a read runs it; a function of the module
    // itself stands for what it runs in other modules when `own` follows it.
    fn runs_of(
        &self,
        module: FileId,
        call: &LoadCall,
        target: &Target<FileId>,
        runs: Vec<ReachedBody>,
        own: OwnCode,
    ) -> Reached {
        let mut reached = Reached::default();
        for run in runs {
            let node = run.node;
            // What a load-time call passes is known only for a call, and a parameter of a module statement is none.
            let fits = match (&call.reach, &call.arguments) {
                (Reach::Call, Some(arguments)) => {
                    arguments.fit(&self.strict(node), |named| self.named_holds(module, named)).is_some()
                }
                // `@decorator` passes the function or class its statement has just made.
                (Reach::Decorator { called: false }, _) => self
                    .strict(node)
                    .iter()
                    .all(|parameter| parameter.annotated || parameter.described && parameter.position == Some(0)),
                _ => self.takes_anything(node),
            };
            // The module's own code, deferred along with it, runs on what the module passes it as its own, unless the
            // statement passes it another module's object.
            let passes_own = own == OwnCode::Followed
                && self.file(node) == module
                && !matches!((&call.reach, &call.arguments), (Reach::Call, Some(arguments))
                    if self.passes_another_modules(module, arguments));
            // A change the run makes to what the statement passes that outlives the statement decides it, whatever else
            // the run does with what it is passed.
            if !fits && !passes_own {
                if matches!(self.load_changes(module, call, target, &run), Verdict::Unsafe(_)) {
                    reached.runs.push(run);
                } else {
                    reached.unknown.push(Unknown::unfitted(self.dotted(node), run.read));
                }
                continue;
            }
            if own == OwnCode::Runs || self.file(node) != module {
                reached.runs.push(run);
                continue;
            }
            let found = self.runs_through_own(node);
            reached.runs.extend(found.bodies.iter().map(|node| {
                let sites = found.sites.iter().filter(|(site, _)| site == node);
                let sites = sites.fold(Verdict::Harmless, |verdict, (_, site)| verdict.join(site.clone()));
                ReachedBody { node: *node, read: false, through_own: Some(sites) }
            }));
            reached.unknown.extend(found.unknown.iter().cloned());
        }
        reached
    }

    // What the module's own function `start` runs in other modules, through the functions of the module it calls in
    // turn, each worked out once: the functions that call each other share what they run.
    fn runs_through_own(&self, start: usize) -> Rc<OwnRuns> {
        if let Some(found) = self.through_own.borrow().get(&start) {
            return Rc::clone(found);
        }
        let module = self.file(start);
        let mut direct = Vec::new();
        let Collected { order, edges, .. } = Collected::of(vec![start], |node| {
            let OwnStep { own, mut found } =
                self.full(node).map_or_else(OwnStep::default, |full| self.own_step(module, node, full));
            let mut callees = Vec::new();
            for callee in own {
                match self.through_own.borrow().get(&callee) {
                    Some(known) => found.extend(known),
                    None => callees.push(callee),
                }
            }
            direct.push(found);
            callees
        });
        let mut settled: Vec<Option<Rc<OwnRuns>>> = vec![None; order.len()];
        for component in components(&edges) {
            let mut found = OwnRuns::default();
            for member in &component {
                found.extend(&direct[*member]);
                for callee in edges[*member].iter().filter_map(|callee| settled[*callee].as_ref()) {
                    found.extend(callee);
                }
            }
            found.bodies.sort_unstable();
            found.bodies.dedup();
            found.unknown.sort_unstable();
            found.unknown.dedup();
            let found = Rc::new(found);
            for member in component {
                settled[member] = Some(Rc::clone(&found));
            }
        }
        let mut known = self.through_own.borrow_mut();
        for (node, found) in order.into_iter().zip(settled) {
            known.insert(node, found.expect("every body is in a component"));
        }
        Rc::clone(&known[&start])
    }

    // The functions of `module` that `node` calls, and what it calls of other modules: their bodies, and the names of
    // their values, whose code is unknown. The loads of the modules it imports are left out, as at the module level.
    fn own_step(&self, module: FileId, node: usize, full: FullBody<'_>) -> OwnStep {
        let FullBody { body, names, targets } = full;
        let mut own = Vec::new();
        let mut found = OwnRuns::default();
        let edges = self.body_edges(module, full);
        // Calling a class of the module runs its metaclass's `__call__`, which another module may define.
        let metaclass_call = match self.is_class(node).then(|| self.metaclass(&self.key(node))) {
            Some(Ok(Some(metaclass))) => self.member(&self.key(metaclass), "__call__"),
            _ => None,
        };
        let variants = self.variants.get(&node).into_iter().flatten().copied();
        for callee in edges.callees.into_iter().chain(variants).chain(metaclass_call) {
            if self.load_module(callee).is_some() {
                continue;
            }
            if self.file(callee) == module {
                own.push(callee);
            } else {
                found.bodies.push(callee);
            }
        }
        for call in &body.calls {
            let target = &targets[call.callee as usize];
            if let Definition::Body(callee) = self.definition(target) {
                // What the function passes on of its own parameters, the module's calls of it pass.
                let site = self.changes(callee).iter().fold(Verdict::Harmless, |verdict, change| {
                    verdict.join(self.at_call(module, call, target, change).verdict())
                });
                found.sites.push((callee, site));
            }
        }
        // A body reached other than by a call, as a property or a callback, is passed what the walk cannot tell.
        let uncalled: Vec<usize> = found
            .bodies
            .iter()
            .copied()
            .filter(|node| !found.sites.iter().any(|(site, _)| site == node) && !self.changes(*node).is_empty())
            .collect();
        found.sites.extend(uncalled.into_iter().map(|node| (node, Verdict::Unproven)));
        // A function that runs a form on what it is passed runs the passed object's code, unless its call already
        // changes that object for good, or the module's own code passes it only the module's own objects.
        let passes_another = |callee: usize| {
            body.calls.iter().any(|call| {
                matches!(self.definition(&targets[call.callee as usize]), Definition::Body(node) if node == callee)
                    && self.passes_another_modules(module, &call.arguments)
            })
        };
        let misfits = edges.misfits.iter().filter(|callee| {
            !found.sites.iter().any(|(site, verdict)| site == *callee && matches!(verdict, Verdict::Unsafe(_)))
                && passes_another(**callee)
        });
        found.unknown.extend(misfits.map(|callee| Unknown::unfitted(self.dotted(*callee), false)));
        for callee in &body.callees {
            if let Callee::Imported(name) = &names[*callee as usize]
                && let Definition::Unread(file) | Definition::Value(file) = self.definition(&targets[*callee as usize])
                && file != module
                && !matches!(&targets[*callee as usize],
                    Target::Run(origin, path) if self.fills_a_container(*origin, path))
            {
                found.unknown.push(Unknown::code(name.clone(), false));
            }
        }
        OwnStep { own, found }
    }

    // Whether a load-time statement calls, decorates with or passes a method that changes another module's container
    // or an item of it in place, a change of that module's state the load's own changes report.
    fn fills_through(&self, reach: &Reach, target: &Target<FileId>) -> bool {
        match (reach, target) {
            (Reach::Unproven { text, called: true }, Target::Run(origin, variable)) => text
                .rsplit_once('.')
                .is_some_and(|(_, method)| self.fills_a_container(*origin, &format!("{variable}[...].{method}"))),
            (
                Reach::Call | Reach::Decorator { .. } | Reach::Member { .. } | Reach::Passed,
                Target::Run(origin, path),
            ) => self.fills_a_container(*origin, path),
            _ => false,
        }
    }

    // Whether the callee is a method that changes in place a list, dict or set another module's variable holds, or an
    // item of one that holds only builtin values, which the module's own load reports as a change of that module's
    // state. A compiled module, which only a stub declares, has no source to tell.
    fn fills_a_container(&self, origin: FileId, path: &str) -> bool {
        let Some(facts) = self.facts.get(&origin) else {
            return false;
        };
        path.rsplit_once('.').is_some_and(|(receiver, method)| {
            if method == "register" {
                return registers(facts, receiver);
            }
            let (variable, item) = receiver.split_once('[').map_or((receiver, false), |(variable, _)| (variable, true));
            changes_its_receiver(method)
                && container(facts, variable).is_some_and(|literals| {
                    !item || literals && !self.rebound(origin, variable) && !self.filled.contains(&(origin, variable))
                })
        })
    }

    // A reach into code of `file` the run cannot read or follow, from `module`, by the name a star import takes from
    // that module or the one the statement spells.
    fn unread_reach(
        &self,
        module: FileId,
        file: FileId,
        call: &LoadCall,
        target: &Target<FileId>,
        reach: &Reach,
    ) -> Reached {
        let name = match target {
            Target::Run(origin, path) if *origin == module => self.spelled(file, path).to_string(),
            _ => call.name.clone(),
        };
        let unread = |callee: String, read: bool| unknown(Unknown::code(callee, read));
        match reach {
            // Without the class's code, a read may run a property as a call may run a method.
            Reach::Member { attribute, called } => unread(format!("{name}.{attribute}"), !called),
            Reach::Protocol(protocol) if protocol.optional() => Reached::default(),
            Reach::Protocol(protocol) => unread(protocol.on(&name), false),
            _ => unread(name, false),
        }
    }

    // Calling an instance runs its class's `__call__`, and its attributes are the class's; a name that may hold an
    // instance runs nothing when it holds anything else, which `None` tells. A reach on a class that no name holds is
    // on an instance the statement built. A method that changes another module's container in place is no code to
    // judge.
    fn held_reach<'c>(
        &self,
        call: &'c LoadCall,
        target: &Target<FileId>,
        definition: Definition<'r>,
    ) -> Option<(&'c Reach, Definition<'r>)> {
        Some(match (&call.reach, definition) {
            (Reach::Call | Reach::Decorator { .. } | Reach::Passed, Definition::Instance(class)) => {
                (&Reach::Protocol(Protocol::Call), Definition::Body(class))
            }
            (Reach::Base | Reach::Metaclass, Definition::Instance(class)) => {
                (&call.reach, Definition::Value(self.file(class)))
            }
            (reach, Definition::Instance(class)) => (reach, Definition::Body(class)),
            // A class a name holds runs its class-level hooks, as `__class_getitem__` or a descriptor's `__get__`.
            (reach @ (Reach::Protocol(_) | Reach::Member { called: false, .. }), Definition::Body(class))
                if call.held && self.is_class(class) =>
            {
                (reach, Definition::Body(class))
            }
            // A name that holds a value another module made may hold anything, though reading its data runs nothing; a
            // module holds its names.
            // A loop over an iterator another module holds advances it.
            (reach @ Reach::Protocol(protocol), Definition::Returned)
                if protocol.advances()
                    && let Target::Run(origin, path) = target
                    && self.holds_an_iterator(*origin, path) =>
            {
                (reach, Definition::Value(*origin))
            }
            (reach, Definition::Value(_)) if self.fills_through(reach, target) => return None,
            (reach, definition @ Definition::Value(_))
                if !matches!(reach, Reach::Member { called: false, .. })
                    && matches!(target, Target::Run(_, path) if !path.is_empty()) =>
            {
                (reach, definition)
            }
            _ if call.held => return None,
            (reach, definition) => (reach, definition),
        })
    }

    // Whether calling a member the definition does not define runs unknown code: one of another module's class, or of
    // what a function returned, wherever the function is, unless it returns only builtin values.
    fn calls_unknown(&self, definition: usize, module: FileId) -> bool {
        (self.file(definition) != module || !self.is_class(definition)) && !self.returns(definition, Returns::Builtin)
    }
}

// One step of the walk through a module's own functions: those of the module a body calls, and what it runs of other
// modules.
#[derive(Default)]
struct OwnStep {
    own: Vec<usize>,
    found: OwnRuns,
}

fn unknown(found: Unknown) -> Reached {
    Reached { runs: Vec::new(), unknown: vec![found] }
}

// Whether a load-time call of a builtin value's method may run a dunder method of the run on what it passes: given
// anything but builtin values, or arguments the walk could not tell, as `str.find()` takes its start's `__index__`.
fn passes_unknown(call: &LoadCall, builtin: impl Fn(&Callee) -> bool) -> bool {
    // `str.startswith()` and `str.endswith()` compare their prefix, a string or a tuple of them, in C.
    let compared = usize::from(call.name.ends_with(".startswith") || call.name.ends_with(".endswith"));
    call.arguments.as_ref().is_none_or(|arguments| {
        let keywords = arguments.keywords.iter().map(|(_, shape)| shape);
        arguments.spread
            || arguments.positional.iter().skip(compared).chain(keywords).any(|shape| match shape {
                Shape::Builtin => false,
                Shape::Named(named) => !builtin(named),
                _ => true,
            })
    })
}
