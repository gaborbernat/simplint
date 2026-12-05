// What one function or class body runs, and what it changes in what it is passed.
use std::cell::RefCell;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::definitions::Access;
use super::{AtCall, Cause, Definition, Edges, FullBody, PassedChange, REEXPORT_HOPS, Summaries, Verdict};
use crate::project::facts::{
    Applied, Arguments, Body, Call, Callee, Calls, Form, HARMLESS_CONTEXT_MANAGERS, HARMLESS_METACLASSES, Hazard,
    Mutated, Protocol, Reach, Returns, Shape, Strict, Use, harmless_callable, process_call,
};
use crate::project::index::FileId;
use crate::project::index::call_targets::Target;
use crate::project::index::resolve::ClassKey;
use crate::syntax::is_within;

impl Summaries<'_> {
    // What a decorator runs when the reach applies it in the form its body sets attributes only on what it decorates.
    pub(super) fn applied(&self, node: usize, reach: &Reach) -> Option<Edges> {
        let Reach::Decorator { called } = reach else {
            return None;
        };
        let form = if *called { Applied::Factory } else { Applied::Plain };
        (!self.variants.contains_key(&node) && self.full(node).is_some_and(|full| full.body.applied == Some(form)))
            .then(|| self.callee_edges(node))
    }

    // The callees a body runs, blocked by a name whose code is unknown or a callee outside the run the table does not
    // list; a body whose source no longer matches its facts is blocked.
    pub(super) fn callee_edges(&self, node: usize) -> Edges {
        let mut edges =
            self.full(node).map_or(Edges::empty(Verdict::Unknown), |full| self.body_edges(self.file(node), full));
        if let Some(ancestors) = self.overridden_bases(node) {
            edges.callees.retain(|callee| !ancestors.contains(callee));
            edges.callees.extend(self.member(&self.key(node), "__new__"));
        }
        edges
    }

    // The bases of the run whose initializers calling a class that defines `__init__` does not run: they run only when
    // that `__init__` calls them, as through `super()`, which its own edges hold; their `__new__` still runs. A
    // metaclass of the run, a base outside the run that is not a plain one, or a base the walk cannot read may run any.
    fn overridden_bases(&self, node: usize) -> Option<Vec<usize>> {
        let key = self.key(node);
        self.member(&key, "__init__")
            .filter(|init| self.is_class(node) && self.body(*init).path == format!("{}.__init__", key.1))?;
        let ancestors: Vec<usize> = self.ancestor_nodes(&key).filter(|ancestor| *ancestor != node).collect();
        (matches!(self.metaclass(&key), Ok(None))
            && self.has_plain_bases(&key)
            && !self.variants.contains_key(&node)
            && ancestors.iter().all(|ancestor| self.full(*ancestor).is_some_and(|full| full.body.hazards.is_empty())))
        .then_some(ancestors)
    }

    // What a form a body uses on an object runs, added to `edges`; whether what it runs is unknown.
    fn use_edges(&self, used: &Use, target: &Target<FileId>, edges: &mut Vec<usize>) -> bool {
        // A name that holds a class, rather than an instance of it, runs the class's own hooks.
        let (class, instance) = match (self.definition(target), used.held) {
            (Definition::Body(class), false) | (Definition::Instance(class), true) => (Some(class), true),
            (Definition::Body(class), true) => (Some(class).filter(|class| self.is_class(*class)), false),
            _ => (None, false),
        };
        match (&used.form, class) {
            (Form::Read(Some(name)), Some(class)) => {
                if instance {
                    edges.extend(self.property(class, name));
                    let overrides = self.overrides(&self.key(class), name).into_iter();
                    edges.extend(overrides.filter(|node| self.is_property(*node)));
                }
                edges.extend(self.read_hooks(class, name, instance));
                false
            }
            (Form::Read(None), Some(_)) => true,
            (Form::Read(name), None) => {
                if let Target::Run(module, path) = target
                    && path.is_empty()
                {
                    // A computed name may be any the module does not bind.
                    let getattr = || self.module_getattr(*module);
                    edges.extend(name.as_ref().map_or_else(getattr, |name| self.module_read(*module, name)));
                }
                false
            }
            (Form::Protocol(protocol), Some(class)) if self.is_class(class) => {
                let found = if instance { self.dunder(class, *protocol) } else { self.class_dunder(class, *protocol) };
                found.map(|node| edges.extend(node)).is_err() && !protocol.optional()
            }
            // What `with` runs on an object the index cannot name is unknown.
            (Form::Protocol(Protocol::Enter | Protocol::Exit), None) => used.held,
            // A form on a module variable runs what its value's class defines, unless a literal, a builtin type or a
            // callable outside the run made the value, as at load time.
            (Form::Protocol(protocol), None) if used.held && !protocol.optional() && !protocol.advances() => matches!(
                (self.definition(target), target),
                (Definition::Value(file), Target::Run(origin, path))
                    if !path.is_empty() && !self.holds_settled(file, *origin, path, *protocol)
            ),
            (Form::Protocol(protocol), None) if protocol.advances() => {
                used.held
                    && matches!(target, Target::Run(module, variable)
                        if !variable.is_empty()
                            && !variable.contains('.')
                            && !self.is_container(*module, variable, REEXPORT_HOPS))
            }
            // Setting an attribute of an instance runs the class's `__setattr__`, then a data descriptor's setter.
            (Form::Store { attribute, hooked }, Some(class)) if instance => {
                let key = self.key(class);
                edges.extend(hooked.then(|| self.member(&key, "__setattr__")).flatten());
                edges.extend(self.setters(&key, attribute));
                false
            }
            // Setting an attribute of a class runs its metaclass's `__setattr__`, then a data descriptor's setter
            // there.
            (Form::Store { attribute, .. }, Some(class)) => {
                let key = self.key(class);
                match self.metaclass(&key) {
                    Ok(Some(metaclass)) => {
                        let metaclass = self.key(metaclass);
                        edges.extend(self.member(&metaclass, "__setattr__"));
                        edges.extend(self.setters(&metaclass, attribute));
                        false
                    }
                    Ok(None) => !self.has_plain_bases(&key),
                    Err(()) => true,
                }
            }
            _ => false,
        }
    }

    // What setting `name` on an instance runs: a property's setter, whose definitions under the property's name the
    // index tells apart only as variants, the setter `property(getter, setter)` holds, or `__set__` of the class of the
    // run whose instance the class body binds.
    fn setters(&self, class: &ClassKey, name: &str) -> Vec<usize> {
        if let Some(node) = self.member(class, name).filter(|node| self.is_property(*node)) {
            return std::iter::once(node).chain(self.variants.get(&node).into_iter().flatten().copied()).collect();
        }
        self.descriptor(class, name, Access::Store).into_iter().collect()
    }

    pub(super) fn body_edges(&self, file: FileId, FullBody { body, targets, .. }: FullBody<'_>) -> Edges {
        let mut edges = Vec::new();
        let mut blocked = Verdict::Harmless;
        let mut block = |verdict: Verdict| blocked = std::mem::replace(&mut blocked, Verdict::Harmless).join(verdict);
        for index in &body.callees {
            let target = &targets[*index as usize];
            match self.definition(target) {
                Definition::Body(callee) if self.hands_back(body, *index, callee) => {}
                Definition::Body(callee) => {
                    edges.push(callee);
                    edges.extend(self.called_closures(body, *index, callee));
                }
                Definition::Outside(name) => match process_call(&name) {
                    Some(call) => block(Verdict::Unsafe(Cause::ProcessCall(call))),
                    None if !is_harmless_outside(&name) => block(Verdict::Unknown),
                    None => {}
                },
                // Building an instance of a compiled class changes only that instance, as at load time.
                Definition::CompiledClass(_) => {}
                Definition::Instance(class) => match self.member(&self.key(class), "__call__") {
                    Some(call) => edges.push(call),
                    None => block(Verdict::Unproven),
                },
                // `super().method()` that no base of the run defines runs a builtin base's, as `object.__init__`.
                Definition::Value(_)
                    if matches!(target, Target::Member { file, class, bases_only: true, .. }
                        if self.has_plain_bases(&(*file, class.clone()))) => {}
                Definition::Unread(_) | Definition::Value(_) | Definition::Returned => block(Verdict::Unknown),
            }
            if let Target::Member { file, class, name, bases_only: false } = target {
                edges.extend(self.overrides(&(*file, class.clone()), name));
            }
        }
        edges.extend(self.import_edges(file, body, targets));
        for used in &body.uses {
            if self.use_edges(used, &targets[used.callee as usize], &mut edges) {
                block(Verdict::Unproven);
            }
        }
        // A function or class passed as an argument counts as called.
        edges.extend(body.passed.iter().filter_map(|passed| match self.definition(&targets[*passed as usize]) {
            Definition::Body(node) => Some(node),
            _ => None,
        }));
        if let Some(metaclass) = body.metaclass {
            match self.definition(&targets[metaclass as usize]) {
                Definition::Outside(name) if HARMLESS_METACLASSES.binary_search(&name.as_ref()).is_ok() => {}
                Definition::Body(_) => block(Verdict::Unproven),
                _ => block(Verdict::Unknown),
            }
        }
        let CallEdges { blocked: by_calls, fitted, mut misfits, through_calls } = self.call_edges(file, body, targets);
        block(by_calls);
        for node in edges.iter().filter(|node| !through_calls.contains(*node) && self.load_module(**node).is_none()) {
            if !self.changes(*node).is_empty() {
                block(Verdict::Unproven);
            }
        }
        // A callee the body reaches without passing arguments it can tell, as a property or a dunder method, gets
        // anything the parameter's annotation allows. A class's own initializers take the arguments of the class's
        // call, which the class's strict parameters stand for.
        if !self.graph.classes.contains_key(&(file, body.path.clone())) {
            let unfitted = edges.iter().filter(|node| !fitted.contains(*node) && !self.takes_anything(**node));
            misfits.extend(unfitted);
        }
        if !misfits.is_empty() || body.trusted.iter().any(|variable| self.rebound(file, variable)) {
            block(Verdict::Unproven);
        }
        Edges { callees: edges, blocked, hazard: self.own_verdict(file, body), misfits }
    }

    fn call_edges(&self, file: FileId, body: &Body, targets: &[Target<FileId>]) -> CallEdges {
        let mut blocked = Verdict::Harmless;
        let mut block = |verdict: Verdict| blocked = std::mem::replace(&mut blocked, Verdict::Harmless).join(verdict);
        let (mut fitted, mut misfits, mut through_calls) = (FxHashSet::default(), Vec::new(), FxHashSet::default());
        let holds = |named: &Callee| self.named_holds(file, named);
        for call in &body.calls {
            let target = &targets[call.callee as usize];
            match self.definition(target) {
                Definition::Body(callee) => {
                    through_calls.insert(callee);
                    // A change to what the body is passed in turn is for the body's callers to judge.
                    for change in self.changes(callee).iter() {
                        match self.at_call(file, call, target, change) {
                            AtCall::Harmless | AtCall::Passes(_) => {}
                            resolved => block(resolved.verdict()),
                        }
                    }
                    if call.arguments.fit(&self.strict(callee), holds).is_some() {
                        fitted.insert(callee);
                    } else {
                        misfits.push(callee);
                    }
                }
                Definition::Outside(name) => block(self.library_call(file, call, &name, targets)),
                Definition::Value(_) | Definition::Unread(_) => {
                    if let Target::Run(module, path) = target
                        && let Some(object) = self.changed_value(*module, path)
                    {
                        let subject = Rc::from(format!("{}.{object}", self.facts[module].load_effects.module));
                        block(Verdict::Unsafe(Cause::Changes { subject, call: false }));
                    }
                }
                _ => {}
            }
        }
        CallEdges { blocked, fitted, misfits, through_calls }
    }

    // What a body's own statements change: a name of its module or one it imports, or one an outer scope binds, which
    // outlive any call. A change to what the call passes, the definition a decorator is handed through a parameter
    // included, is the call's to judge; one to a definition handed otherwise, to what a call returned or to an object
    // the walk cannot tell, and an exception, are not proven harmless.
    fn own_verdict(&self, file: FileId, body: &Body) -> Verdict {
        let module = &self.facts[&file].load_effects.module;
        body.hazards.iter().fold(Verdict::Harmless, |verdict, hazard| {
            verdict.join(match hazard {
                // A method that changes a builtin literal the module binds is a known change, not some method's.
                Hazard::Mutates { mutated: Mutated::Global(name), call } => Verdict::Unsafe(Cause::Changes {
                    subject: Rc::from(format!("{module}.{name}")),
                    call: *call && !self.is_literal(file, name),
                }),
                Hazard::Mutates { mutated: Mutated::Imported(name), call } => {
                    Verdict::Unsafe(Cause::Changes { subject: Rc::from(name.as_str()), call: *call })
                }
                Hazard::WritesOuterName { name, global: true } => {
                    Verdict::Unsafe(Cause::Rebinds(Rc::from(format!("{module}.{name}"))))
                }
                Hazard::WritesOuterName { name, global: false } => {
                    Verdict::Unsafe(Cause::Rebinds(Rc::from(name.as_str())))
                }
                Hazard::Mutates {
                    mutated: Mutated::Receiver { .. } | Mutated::Parameter { .. } | Mutated::Decorated(Some(_)),
                    ..
                } => Verdict::Harmless,
                // A cache the module fills once holds what the first call computes, whichever call that is.
                Hazard::CachesGlobal(name) => Verdict::Caches(Rc::from(format!("{module}.{name}"))),
                Hazard::Mutates { mutated: Mutated::Decorated(None) | Mutated::Other, .. }
                | Hazard::Raises
                | Hazard::CallsUnknown => Verdict::Unproven,
            })
        })
    }

    // A call of a library callable the table lists: one that changes what it is passed changes a name of a module it is
    // given, and may change what the walk cannot tell; one that calls what it is passed runs it.
    fn library_call(&self, file: FileId, call: &Call, name: &str, targets: &[Target<FileId>]) -> Verdict {
        let Some(flags) = harmless_callable(name) else {
            return Verdict::Harmless;
        };
        let mut references = call.references.iter().map(|reference| &targets[*reference as usize]);
        let function = || Rc::from(name);
        match call.arguments.positional.first() {
            Some(Shape::Named(Callee::Imported(passed))) if flags.mutates => {
                Verdict::Unsafe(Cause::SharedArgument { function: function(), subject: Rc::from(passed.as_str()) })
            }
            Some(Shape::Named(Callee::Local(path))) if flags.mutates => {
                Verdict::Unsafe(Cause::SharedArgument { function: function(), subject: self.spelled(file, path) })
            }
            Some(Shape::Other) if flags.mutates => Verdict::Unproven,
            _ if flags.calls != Calls::Never && !references.all(|reference| self.is_harmless_callback(reference)) => {
                Verdict::Unproven
            }
            _ => Verdict::Harmless,
        }
    }

    // The changes `node` makes to the objects its call passes: its own statements', those it passes on to a callee's
    // through what it passes, and for a class, those of the `__init__` and `__new__` that take the call's arguments.
    pub(super) fn changes(&self, node: usize) -> Rc<[PassedChange]> {
        let callees = |node| {
            let mut callees = self.called_bodies(node);
            callees.extend(self.variants.get(&node).into_iter().flatten());
            callees
        };
        memo(&self.changes, node, callees, |node| self.collect_changes(node))
    }

    // The bodies the calls of `node` run, and for a class, the `__init__` and `__new__` that take the call's arguments.
    fn called_bodies(&self, node: usize) -> Vec<usize> {
        let full = self.full(node);
        let called = full.iter().flat_map(|FullBody { body, targets, .. }| {
            body.calls.iter().filter_map(|call| match self.definition(&targets[call.callee as usize]) {
                Definition::Body(callee) => Some(callee),
                _ => None,
            })
        });
        called.chain(self.initializers(node)).collect()
    }

    fn collect_changes(&self, node: usize) -> Vec<PassedChange> {
        let mut found: Vec<PassedChange> =
            self.full(node).map_or_else(Vec::new, |FullBody { body, targets, .. }| {
                let file = self.file(node);
                let own = body.hazards.iter().filter_map(|hazard| match hazard {
                    Hazard::Mutates { mutated: Mutated::Receiver { class }, .. } => {
                        Some(PassedChange::Receiver { class: *class })
                    }
                    Hazard::Mutates { mutated: Mutated::Parameter { position, name, default }, call } => {
                        // The default's name is spelled in full, as the caller that omits the argument is in another
                        // file.
                        let default = default.as_ref().map(|default| match default {
                            Callee::Local(path) => Shape::Named(Callee::Imported(self.spelled(file, path).to_string())),
                            imported => Shape::Named(imported.clone()),
                        });
                        Some(PassedChange::Parameter { position: *position, name: name.clone(), call: *call, default })
                    }
                    Hazard::Mutates { mutated: Mutated::Decorated(Some(Strict { position, name, .. })), call } => {
                        Some(PassedChange::Parameter {
                            position: *position,
                            name: name.clone(),
                            call: *call,
                            default: None,
                        })
                    }
                    _ => None,
                });
                let passed = body.calls.iter().flat_map(|call| {
                    let target = &targets[call.callee as usize];
                    match self.definition(target) {
                        Definition::Body(callee) => self
                            .changes(callee)
                            .iter()
                            .filter_map(|change| match self.at_call(file, call, target, change) {
                                AtCall::Passes(passed) => Some(passed),
                                _ => None,
                            })
                            .collect(),
                        // A builtin that changes what it is passed, given a parameter, changes what the caller passes.
                        Definition::Outside(name) if harmless_callable(&name).is_some_and(|flags| flags.mutates) => {
                            match call.arguments.positional.first() {
                                Some(Shape::Parameter(Strict { position, name, .. })) => {
                                    vec![PassedChange::Parameter {
                                        position: *position,
                                        name: name.clone(),
                                        call: true,
                                        default: None,
                                    }]
                                }
                                _ => Vec::new(),
                            }
                        }
                        _ => Vec::new(),
                    }
                });
                own.chain(passed).collect()
            });
        for initializer in self.initializers(node) {
            found.extend(
                self.changes(initializer)
                    .iter()
                    .filter(|change| matches!(change, PassedChange::Parameter { .. }))
                    .cloned(),
            );
        }
        for variant in self.variants.get(&node).into_iter().flatten() {
            found.extend(self.changes(*variant).iter().cloned());
        }
        let mut seen = Vec::new();
        found.retain(|change| {
            let first = !seen.contains(change);
            if first {
                seen.push(change.clone());
            }
            first
        });
        found
    }

    // The `__init__` and `__new__` that take the arguments of a call of the class `node`; none for a function.
    pub(super) fn initializers(&self, node: usize) -> impl Iterator<Item = usize> {
        let class = self.is_class(node).then(|| self.key(node));
        class.into_iter().flat_map(move |class| {
            ["__init__", "__new__"].into_iter().filter_map(move |name| self.member(&class, name))
        })
    }

    // What the change of `callee` to an object its call passes comes to at a call a body of `file` makes: a parameter's
    // to what the call passes it, and the receiver's to the caller's own receiver for a call through it, or else to the
    // class or object the method is reached through, which outlives the call.
    pub(super) fn at_call(&self, file: FileId, call: &Call, target: &Target<FileId>, change: &PassedChange) -> AtCall {
        match (change, target) {
            (PassedChange::Parameter { position, name, call: method, default }, _) => {
                self.passed_to(file, &call.arguments, *position, name, default.as_ref(), *method)
            }
            // A body's definition is the run's, so only a method of its own class reaches it otherwise.
            (PassedChange::Receiver { .. }, Target::Member { .. } | Target::Outside(_)) => {
                AtCall::Passes(change.clone())
            }
            // A method called through its class, as `Base.__init__(self)`, takes its receiver first.
            (PassedChange::Receiver { class: false }, _) if self.names_a_class(target) => {
                self.passed_to(file, &call.arguments, Some(0), "", None, false)
            }
            // The object is the one the call names, as `REGISTRY` in `REGISTRY.register(x)`, not the method's class.
            (PassedChange::Receiver { .. }, Target::Run(file, path)) => {
                let object = path.rsplit_once('.').map_or(path.as_str(), |(object, _)| object);
                AtCall::Unsafe(Cause::Changes { subject: self.spelled(*file, object), call: false })
            }
        }
    }

    // Whether a call's dotted name reaches its method through a class rather than an instance.
    pub(super) fn names_a_class(&self, target: &Target<FileId>) -> bool {
        matches!(target, Target::Run(file, path) if path.rsplit_once('.').is_some_and(|(object, _)| {
            matches!(self.definition(&Target::Run(*file, object.to_owned())),
                Definition::Body(node) if self.is_class(node))
        }))
    }

    // What a change to the parameter at `position` or of `name` comes to for what `arguments` pass it, or its default
    // when they pass nothing: a name of a module holds an object that outlives the call, and a parameter of the caller
    // what its own call passes.
    pub(super) fn passed_to(
        &self,
        file: FileId,
        arguments: &Arguments,
        position: Option<u16>,
        name: &str,
        default: Option<&Shape>,
        method: bool,
    ) -> AtCall {
        let by_position = position.and_then(|position| arguments.positional.get(usize::from(position)));
        let by_name = || arguments.keywords.iter().find(|(keyword, _)| keyword == name).map(|(_, shape)| shape);
        let by_default = || default.filter(|_| !arguments.spread);
        match by_position.or_else(by_name).or_else(by_default) {
            Some(Shape::Named(Callee::Imported(name))) => {
                AtCall::Unsafe(Cause::Changes { subject: Rc::from(name.as_str()), call: method })
            }
            Some(Shape::Named(Callee::Local(path))) => {
                AtCall::Unsafe(Cause::Changes { subject: self.spelled(file, path), call: method })
            }
            Some(Shape::Parameter(Strict { position, name, .. })) => AtCall::Passes(PassedChange::Parameter {
                position: *position,
                name: name.clone(),
                call: method,
                default: None,
            }),
            // A method of a builtin value the caller built is the caller's own business, and the loading module's own
            // names are its own to bind, however the call binds them.
            Some(Shape::Builtin | Shape::Fresh) if method => AtCall::Harmless,
            Some(Shape::Namespace) => AtCall::Harmless,
            _ => AtCall::Unproven,
        }
    }

    // The parameters of `node` that must hold values of builtin types: those its forms run on, those it passes on to a
    // callee's, and for a class, those of the `__init__` and `__new__` that take the call's arguments.
    pub(super) fn strict(&self, node: usize) -> Rc<[Strict]> {
        // A module's load, which a body's import runs, takes no arguments.
        if self.load_module(node).is_some() {
            return Rc::from([]);
        }
        let callees = |node| {
            let mut callees = self.called_bodies(node);
            callees.retain(|callee| self.load_module(*callee).is_none());
            callees
        };
        memo(&self.strict, node, callees, |node| self.collect_strict(node))
    }

    fn collect_strict(&self, node: usize) -> Vec<Strict> {
        // A body whose source changed since its facts is blocked whatever it is passed.
        let mut found: Vec<Strict> = self.full(node).map_or_else(Vec::new, |FullBody { body, targets, .. }| {
            let holds = |named: &Callee| self.named_holds(self.file(node), named);
            let passed = body.calls.iter().filter_map(|call| match self.definition(&targets[call.callee as usize]) {
                Definition::Body(callee) => call.arguments.fit(&self.strict(callee), holds),
                _ => None,
            });
            body.strict.iter().cloned().chain(passed.flatten()).collect()
        });
        for initializer in self.initializers(node) {
            found.extend(self.strict(initializer).iter().cloned());
        }
        found.sort_by(|left, right| left.name.cmp(&right.name));
        // A parameter two forms demand something of keeps the stricter demand of each kind.
        found.dedup_by(|removed, kept| {
            let same = removed.name == kept.name;
            if same {
                kept.annotated &= removed.annotated;
                kept.described &= removed.described;
                kept.omissible &= removed.omissible;
            }
            same
        });
        found
    }

    // The loads of the run's modules a body imports, but for those that have loaded before the body's file runs.
    fn import_edges(&self, file: FileId, body: &Body, targets: &[Target<FileId>]) -> Vec<usize> {
        body.imports
            .iter()
            .filter_map(|import| match &targets[*import as usize] {
                Target::Run(module, path) if path.is_empty() => {
                    self.load_node(*module).filter(|_| !self.loaded_with(*module, file))
                }
                _ => None,
            })
            .collect()
    }

    // A class decorator that hands back the class it is given left the class in place when the class statement ran it,
    // so calling the class runs the class alone.
    fn hands_back(&self, body: &Body, index: u32, callee: usize) -> bool {
        body.decorators.contains(&index) && self.returns(callee, Returns::Argument)
    }

    // Whether `module` is the file itself or a package that holds it, which has loaded before the file runs.
    fn loaded_with(&self, module: FileId, file: FileId) -> bool {
        is_within(&self.facts[&file].load_effects.module, &self.facts[&module].load_effects.module)
    }

    // Whether calling what a body passes to a callee that calls its arguments is harmless: a function of the run, whose
    // edge the passing adds; a harmless callable outside the run; a module variable, taken as data; or a read-only
    // method of a literal constant. A method of any other object a module holds may change it, as `SEEN.setdefault`,
    // and what a module the run does not read defines is unknown code.
    fn is_harmless_callback(&self, reference: &Target<FileId>) -> bool {
        match (self.definition(reference), reference) {
            (Definition::Outside(name), _) => is_harmless_outside(&name),
            (Definition::Instance(class), _) => self.member(&self.key(class), "__call__").is_none(),
            (Definition::Unread(_), _) => false,
            (Definition::Value(file), Target::Run(_, path)) if path.contains('.') => self.reads_a_literal(file, path),
            _ => true,
        }
    }

    // Whether a body is harmless whatever it is passed beyond what its parameters' annotations allow.
    pub(super) fn takes_anything(&self, node: usize) -> bool {
        self.strict(node).iter().all(|parameter| parameter.annotated)
    }
}

// What a body's calls of definitions come to: what the callees change in what the calls pass them, the callees given
// arguments their forms fit, and those given ones they may not, which are harmless only for arguments of builtin types.
// A change a callee makes to what a call passes it comes to what the call passes, so `through_calls` holds each callee
// a call reaches; any other way of reaching it, as a property, a hook or a callback, passes what the walk cannot tell.
struct CallEdges {
    blocked: Verdict,
    fitted: FxHashSet<usize>,
    misfits: Vec<usize>,
    through_calls: FxHashSet<usize>,
}

// What `compute` finds for `node`, worked out once. A body that reaches itself again is recursive, which no verdict
// proves harmless, so while `compute` runs, the cycle finds nothing. Each body `callees` lists, which `compute` reads,
// is worked out first, in order and depth first as calling `compute` there would, from a work list rather than the
// stack, which a long chain of calls outgrows.
fn memo<T>(
    known: &RefCell<FxHashMap<usize, Rc<[T]>>>,
    node: usize,
    callees: impl Fn(usize) -> Vec<usize>,
    compute: impl Fn(usize) -> Vec<T>,
) -> Rc<[T]> {
    if let Some(found) = known.borrow().get(&node) {
        return Rc::clone(found);
    }
    known.borrow_mut().insert(node, Rc::from([]));
    let mut pending = vec![(node, callees(node).into_iter())];
    while let Some((current, waiting)) = pending.last_mut() {
        if let Some(callee) = waiting.find(|callee| !known.borrow().contains_key(callee)) {
            known.borrow_mut().insert(callee, Rc::from([]));
            pending.push((callee, callees(callee).into_iter()));
        } else {
            let current = *current;
            pending.pop();
            let found: Rc<[T]> = compute(current).into();
            known.borrow_mut().insert(current, found);
        }
    }
    Rc::clone(&known.borrow()[&node])
}

// A listed callable, or a listed context manager: built, or its `__enter__` and `__exit__` that a `with` runs.
fn is_harmless_outside(name: &str) -> bool {
    let manager = name.strip_suffix(".__enter__").or_else(|| name.strip_suffix(".__exit__")).unwrap_or(name);
    harmless_callable(name).is_some() || HARMLESS_CONTEXT_MANAGERS.binary_search(&manager).is_ok()
}
