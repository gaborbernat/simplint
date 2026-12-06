// What a name the walk meets holds: a body, an instance, a value, code outside the run; what module variables and
// function results hold; the class model.
use std::borrow::Cow;

use ruff_python_ast::PythonVersion;
use ruff_python_stdlib::builtins::is_python_builtin;
use rustc_hash::FxHashSet;

use super::{Definition, FullBody, REEXPORT_HOPS, Summaries};
use crate::project::FileFacts;
use crate::project::facts::{
    ABSTRACT_BASE_MODULES, CONTAINERS, ENUM_HOOKS, HARMLESS_METACLASSES, NAMED_TUPLE_HELPERS, NAMED_TUPLE_HOOKS,
    PLAIN_BASES, PROPERTIES, READ_ONLY_METHODS, changes_its_receiver,
};
use crate::project::facts::{Arguments, Bodies, Body, Callee, Holds, MODULE_ATTRIBUTES, Protocol, Returns, Shape};
use crate::project::index::FileId;
use crate::project::index::call_targets::{Bound, Target};
use crate::project::index::enums::is_enum_base;
use crate::project::index::resolve::{ClassKey, ModuleFacts};

impl<'r> Summaries<'r> {
    pub(super) fn is_property(&self, node: usize) -> bool {
        std::iter::once(&node)
            .chain(self.variants.get(&node).into_iter().flatten())
            .any(|node| self.body(*node).property)
    }

    // Whether a load-time call names a read-only method of a variable its module binds only to literals and displays.
    // A module variable iterating leaves as it was: a literal or display, or what a builtin container type built, as
    // opposed to an iterator another module holds, which each loop over it advances.
    pub(super) fn is_container(&self, file: FileId, variable: &str, hops: usize) -> bool {
        if self.rebound(file, variable) {
            return false;
        }
        if self.facts.get(&file).is_some_and(|facts| lists(&facts.bodies.literals, variable)) {
            return true;
        }
        match self.bound(file, variable) {
            Some((Bound::Made(callee), bodies))
                if matches!(&bodies[*callee as usize],
                    Target::Outside(name) if CONTAINERS.contains(&name.as_str())) =>
            {
                true
            }
            Some((Bound::Imported(Target::Run(origin, at)) | Bound::Alias(Target::Run(origin, at)), _)) => {
                hops.checked_sub(1).is_some_and(|hops| self.is_container(*origin, at, hops))
            }
            // A name the module does not bind comes from the module a star import takes it from.
            None => hops.checked_sub(1).is_some_and(|hops| {
                self.star_source(file, variable).is_some_and(|source| self.is_container(source, variable, hops))
            }),
            _ => false,
        }
    }

    // Whether the variable `path` names in `origin`, or the attribute it names of a variable of `file`, holds a value a
    // literal, a builtin type or a callable outside the run made. Iterating one only a container type made leaves it as
    // it was, since a loop over an iterator advances it.
    pub(super) fn holds_settled(&self, file: FileId, origin: FileId, path: &str, protocol: Protocol) -> bool {
        let (file, variable) = match path.rsplit_once('.') {
            None => (origin, path),
            Some((_, attribute)) => (file, attribute),
        };
        // Code that may call any method may call those of what a container holds, which must be builtin values too.
        if protocol == Protocol::Any {
            return self.is_pure(file, variable) || MODULE_ATTRIBUTES.contains(&variable);
        }
        self.is_settled(file, variable, protocol.advances())
    }

    // Whether a module variable holds what a callable outside the run made other than a container, as `iter()` makes.
    pub(super) fn holds_an_iterator(&self, file: FileId, variable: &str) -> bool {
        self.made_outside(file, variable) && !self.is_container(file, variable, REEXPORT_HOPS)
    }

    // The generator function whose call made the module variable.
    pub(super) fn generator_made(&self, file: FileId, variable: &str) -> Option<usize> {
        self.made_by(file, variable).filter(|node| self.returns(*node, Returns::Generator))
    }

    // The closures returned by the function whose call made the variable of `file`, if it returns any; a star import
    // names the variable in the importing module.
    pub(super) fn closures_made(&self, file: FileId, variable: &str) -> Option<Vec<usize>> {
        let closures = self.closures(self.made_by(file, variable)?, Depth::Direct);
        (!closures.is_empty()).then_some(closures)
    }

    // The function of the run whose call made the module variable, unless another file may have set it since.
    fn made_by(&self, file: FileId, variable: &str) -> Option<usize> {
        let (Bound::Made(callee), bodies) = self.bound(file, variable)? else {
            return None;
        };
        match self.resolved(&bodies[*callee as usize], REEXPORT_HOPS) {
            Definition::Body(node) if !self.rebound(file, variable) => Some(node),
            _ => None,
        }
    }

    fn made_outside(&self, file: FileId, variable: &str) -> bool {
        !self.rebound(file, variable)
            && matches!(self.bound(file, variable),
                Some((Bound::Made(callee), bodies)) if matches!(bodies[*callee as usize], Target::Outside(_)))
    }

    // What the module binds the variable to, with the targets of the names its file calls, which a bound call indexes.
    fn bound(&self, file: FileId, variable: &str) -> Option<(&'r Bound<FileId>, &'r [Target<FileId>])> {
        let calls = &self.resolver.modules.get(&file)?.calls;
        Some((calls.bound.get(variable)?, &calls.bodies))
    }

    // Whether the function's calls return what `returns` says, as far as its `return` statements tell.
    pub(super) fn returns(&self, node: usize, returns: Returns) -> bool {
        self.full(node).is_some_and(|full| full.body.returns == returns)
    }

    // Whether the function builds only instances of classes outside the run, whose code is judged where it is defined:
    // every callee of its body is outside the run.
    pub(super) fn returns_outside_instances(&self, node: usize) -> bool {
        self.full(node).is_some_and(|FullBody { body, targets, .. }| {
            body.returns == Returns::Instances
                && body.callees.iter().all(|callee| {
                    matches!(
                        self.definition(&targets[*callee as usize]),
                        Definition::Outside(_) | Definition::CompiledClass(_)
                    )
                })
        })
    }

    // Whether building an instance of the class runs only code outside the run, as one that only sets class attributes
    // on an installed base does: no class of the run in its order defines a method, names a metaclass of the run or
    // declares fields a base may build the instance from, as a settings class reads them from the environment, and
    // each names only its bases and code outside the run, since a decorator of the run decides what the name holds.
    pub(super) fn builds_outside(&self, node: usize) -> bool {
        if let Some(known) = self.outside_built.borrow().get(&node) {
            return *known;
        }
        let built = self.collect_builds_outside(node);
        self.outside_built.borrow_mut().insert(node, built);
        built
    }

    fn collect_builds_outside(&self, node: usize) -> bool {
        let key = self.key(node);
        let ancestors: Vec<usize> = self.ancestor_nodes(&key).collect();
        self.is_class(node)
            && self.methods(&key).is_empty()
            && !matches!(self.metaclass(&key), Ok(Some(_)))
            && ancestors.iter().all(|ancestor| {
                let (file, path) = self.key(*ancestor);
                let annotations = format!("{path}.__annotations__");
                self.facts.get(&file).is_none_or(|facts| facts.bodies.class_bound.binary_search(&annotations).is_err())
                    && self.full(*ancestor).is_some_and(|FullBody { body, targets, .. }| {
                        body.hazards.is_empty()
                            && body.callees.iter().all(|callee| match self.definition(&targets[*callee as usize]) {
                                Definition::Outside(_) | Definition::CompiledClass(_) => true,
                                Definition::Body(base) => ancestors.contains(&base),
                                _ => false,
                            })
                    })
            })
    }

    // What a name an argument holds, of the calling `file` or another module of the run: a builtin value when `defined`
    // finds a new one, as an enum member's `value`. A module's own literal is no such value, since a parameter's forms
    // may change it, as `+=` changes a list. A builtin, as `str`, is a builtin value; a name of another module outside
    // the run holds anything.
    pub(super) fn named_holds(&self, file: FileId, named: &Callee) -> Holds {
        match self.called(named, file) {
            Target::Outside(name) if name.starts_with("builtins.") => Holds::Builtin,
            Target::Outside(_) => Holds::Outside,
            Target::Run(file, path)
                if !path.is_empty() && matches!(self.defined(file, &path, REEXPORT_HOPS), Definition::Returned) =>
            {
                Holds::Builtin
            }
            _ => Holds::Project,
        }
    }

    // Whether arguments a body of `module` passes may hold an object another module of the run binds, whose dunder
    // methods are that module's code: a name of one, or what a `*` or `**` argument spreads.
    pub(super) fn passes_another_modules(&self, module: FileId, arguments: &Arguments) -> bool {
        let keywords = arguments.keywords.iter().map(|(_, shape)| shape);
        arguments.spread
            || arguments.positional.iter().chain(keywords).any(|shape| {
                matches!(shape, Shape::Named(named)
                    if matches!(self.called(named, module), Target::Run(file, _) if file != module))
            })
    }

    // Whether a name a builtin value's method is passed holds a builtin value: one `named_holds` finds, or a variable
    // whose every binding gives a literal of builtin values, which the method only reads.
    pub(super) fn holds_builtin(&self, file: FileId, named: &Callee) -> bool {
        self.named_holds(file, named) == Holds::Builtin
            || matches!(
                self.called(named, file),
                Target::Run(origin, path) if !path.is_empty() && !path.contains('.') && self.is_pure(origin, &path)
            )
    }

    // Where a name a body of `file` names is defined, in the run or outside it.
    fn called(&self, named: &Callee, file: FileId) -> Target<FileId> {
        Target::called(named, &file, &|module| self.modules.get(module).copied())
    }

    // The closures a function returns, and with `Depth::Nested` those they return in turn. A closure a decorator
    // factory's call decorates is replaced by what the closure that call returns gives, which the function returns
    // instead.
    pub(super) fn closures(&self, node: usize, depth: Depth) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        let mut seen = FxHashSet::default();
        // With `applied`, the closures the function returns run on a definition rather than being returned.
        let mut pending = vec![(node, false)];
        while let Some((next, applied)) = pending.pop() {
            if !seen.insert((next, applied)) {
                continue;
            }
            let file = self.file(next);
            let closures = self.body(next).closures.iter();
            let closures: Vec<usize> =
                closures.filter_map(|path| self.nodes.get(&(file, path.clone())).copied()).collect();
            // The closures a forwarded call returns are what the function returns too.
            pending.extend(self.forwarded(next).map(|forwarded| (forwarded, applied)));
            if applied {
                pending.extend(closures.iter().map(|closure| (*closure, false)));
                continue;
            }
            pending.extend(self.decorating(next).into_iter().map(|factory| (factory, true)));
            if depth == Depth::Nested {
                pending.extend(closures.iter().map(|closure| (*closure, false)));
            }
            found.extend(closures);
        }
        found
    }

    fn decorating(&self, node: usize) -> Vec<usize> {
        self.full(node).map_or_else(Vec::new, |FullBody { body, targets, .. }| {
            body.decorates
                .iter()
                .filter_map(|index| match self.definition(&targets[*index as usize]) {
                    Definition::Body(factory) => Some(factory),
                    _ => None,
                })
                .collect()
        })
    }

    // What a callee returns a closure of may be called next, which the body's verdict counts as running it, unless the
    // body only returns it as its own result; one whose call only decorates a closure the body returns runs that
    // closure on the definition, and the body returns what it gives.
    pub(super) fn called_closures(&self, body: &Body, index: u32, callee: usize) -> Vec<usize> {
        if body.forwards == Some(index) {
            return Vec::new();
        }
        self.closures(callee, if body.decorates.contains(&index) { Depth::Direct } else { Depth::Nested })
    }

    // The function of the run whose call `node` returns as its own result.
    fn forwarded(&self, node: usize) -> Option<usize> {
        self.full(node).and_then(|FullBody { body, targets, .. }| {
            match self.definition(&targets[body.forwards? as usize]) {
                Definition::Body(forwarded) => Some(forwarded),
                _ => None,
            }
        })
    }

    // What the import system or the module type gives every module, as `__file__`, holds no object of the run.
    fn is_settled(&self, file: FileId, variable: &str, advances: bool) -> bool {
        if self.is_container(file, variable, REEXPORT_HOPS) || MODULE_ATTRIBUTES.contains(&variable) {
            return true;
        }
        !advances && self.made_outside(file, variable)
    }

    // Whether a call of `called` is a literal's `get`, which gives what the literal holds: code of the run unless the
    // literal holds only builtin values.
    pub(super) fn gives_an_element(&self, file: FileId, called: &str) -> bool {
        called.rsplit_once('.').is_some_and(|(owner, method)| {
            let variable = owner.rsplit('.').next().unwrap_or(owner);
            method == "get" && self.reads_a_literal(file, called) && !self.is_pure(file, variable)
        })
    }

    // What the walk could not resolve is unknown code, unless it came from outside the run, from iterating or
    // subscripting a class, as an enum's members or a generic alias, whose hooks the class's own reach reports, or from
    // an element of a literal of builtin values.
    pub(super) fn settles_unproven(&self, definition: &Definition, target: &Target<FileId>) -> bool {
        match definition {
            Definition::Outside(_) | Definition::Returned => true,
            Definition::Body(class) => self.is_class(*class),
            definition => matches!(
                (definition, target), (Definition::Value(file), Target::Run(_, path)) if self.is_pure(*file, path)
            ),
        }
    }

    // Whether every binding of the module's variable gives a literal of builtin values only.
    fn is_pure(&self, file: FileId, variable: &str) -> bool {
        lists(&self.facts[&file].bodies.pure, variable)
            && !self.rebound(file, variable)
            && !self.filled.contains(&(file, variable))
    }

    fn attributed(&self, file: FileId, variable: &str) -> bool {
        lists(&self.facts[&file].bodies.attributed, variable)
    }

    pub(super) fn reads_a_literal(&self, file: FileId, called: &str) -> bool {
        called.rsplit_once('.').is_some_and(|(owner, method)| {
            let variable = owner.rsplit('.').next().unwrap_or(owner);
            READ_ONLY_METHODS.contains(&method)
                && lists(&self.facts[&file].bodies.literals, variable)
                && !self.rebound(file, variable)
        })
    }

    // Whether another file may have set the module variable or class attribute to anything, which the module's own
    // bindings then do not tell.
    pub(super) fn rebound(&self, file: FileId, variable: &str) -> bool {
        self.written.contains(&(file, variable)) || !variable.contains('.') && self.computed_written.contains(&file)
    }

    // The method a form runs on an instance of `class`, through the fallbacks Python takes when the class defines none.
    // Without any, Python runs `object`'s, which runs no code of the project, or raises, or a plain base's, which runs
    // the hooks of the class it calls; any other base outside the run may define one, which is unknown.
    pub(super) fn dunder(&self, class: usize, protocol: Protocol) -> Result<Vec<usize>, ()> {
        let key = self.key(class);
        if protocol == Protocol::Any {
            return self.has_plain_bases(&key).then(|| self.methods(&key)).ok_or(());
        }
        if protocol.unless().is_some_and(|other| self.member(&key, other.method()).is_some()) {
            return Ok(Vec::new());
        }
        // A `dict` subclass reading a key it lacks asks its `__missing__`.
        if protocol == Protocol::GetItem
            && self.member(&key, "__getitem__").is_none()
            && let Some(node) = self.member(&key, "__missing__")
        {
            return Ok(vec![node]);
        }
        let mut next = Some(protocol);
        while let Some(protocol) = next {
            if let Some(node) = self.member(&key, protocol.method()) {
                return Ok(vec![node]);
            }
            next = protocol.fallback();
        }
        self.has_plain_bases(&key).then(|| self.inherited_hooks(&key, protocol.method())).ok_or(())
    }

    // What code that may call any method runs on an instance: every method the class and its bases of the run define.
    fn methods(&self, class: &ClassKey) -> Vec<usize> {
        let mut methods: Vec<usize> = self
            .ancestors(class)
            .iter()
            .flat_map(|ancestor| {
                let methods = self.graph.classes.get(ancestor).map_or(&[][..], |(_, methods)| methods);
                methods.iter().filter_map(|name| self.member(class, name))
            })
            .collect();
        methods.sort_unstable();
        methods.dedup();
        methods
    }

    // A form on the class object itself runs its metaclass's dunder, and subscripting it the class's own
    // `__class_getitem__` first. A metaclass outside the run is `type` only when every base outside the run is plain.
    pub(super) fn class_dunder(&self, class: usize, protocol: Protocol) -> Result<Vec<usize>, ()> {
        let key = self.key(class);
        if protocol == Protocol::GetItem
            && let Some(node) = self.member(&key, "__class_getitem__")
        {
            return Ok(vec![node]);
        }
        match self.metaclass(&key)? {
            Some(metaclass) => self.dunder(metaclass, protocol),
            None if self.has_plain_bases(&key) => Ok(Vec::new()),
            // The abstract bases Python ships are built by `ABCMeta` or `type`, whose dunders but the instance and
            // subclass checks, which call the class's `__subclasshook__`, are `type`'s own.
            None if !matches!(protocol, Protocol::InstanceCheck | Protocol::SubclassCheck)
                && self.has_abstract_bases(&key) =>
            {
                Ok(Vec::new())
            }
            None => Err(()),
        }
    }

    fn has_abstract_bases(&self, class: &ClassKey) -> bool {
        self.outside_bases(class).all(|(_, (module, _))| ABSTRACT_BASE_MODULES.contains(&module))
    }

    // The bases outside the run of the class and of its bases of the run, by module and name, each with the file of
    // the class that names it.
    fn outside_bases(&self, class: &ClassKey) -> impl Iterator<Item = (FileId, (&'r str, &'r str))> {
        self.ancestors(class)
            .into_iter()
            .flat_map(|ancestor| self.graph.outside(&ancestor).iter().map(move |base| (ancestor.0, *base)))
    }

    // The metaclass of the run the class or a base of the run names; `None` for one outside the run Python ships,
    // unknown for any other.
    pub(super) fn metaclass(&self, class: &ClassKey) -> Result<Option<usize>, ()> {
        let Some(metaclass) = self.ancestor_nodes(class).find_map(|node| self.named_metaclass(node)) else {
            return Ok(None);
        };
        match metaclass {
            Definition::Body(metaclass) => Ok(Some(metaclass)),
            Definition::Outside(name) if HARMLESS_METACLASSES.binary_search(&name.as_ref()).is_ok() => Ok(None),
            _ => Err(()),
        }
    }

    // What the metaclass a class body names holds, when it names one.
    fn named_metaclass(&self, node: usize) -> Option<Definition<'r>> {
        Some(self.definition(&self.body_targets(node)[self.body(node).metaclass? as usize]))
    }

    // The targets of the names the bodies of the file of `node` call, as first collected, which its body indexes.
    fn body_targets(&self, node: usize) -> &'r [Target<FileId>] {
        &self.resolver.modules[&self.file(node)].calls.bodies
    }

    // The bodies of the class and of its bases of the run, in the order Python looks an attribute up.
    pub(super) fn ancestor_nodes(&self, class: &ClassKey) -> impl Iterator<Item = usize> {
        self.ancestors(class).into_iter().filter_map(|ancestor| self.node(&ancestor))
    }

    // What reading `name` on `class`, or with `instance` on an instance of it, runs beside a method the class defines:
    // an instance's `__getattribute__` on every read, and for a name no method defines, a descriptor's getter or the
    // instance's `__getattr__`.
    pub(super) fn read_hooks(&self, class: usize, name: &str, instance: bool) -> Vec<usize> {
        let key = self.key(class);
        let hook = |method: &str| self.member(&key, method).filter(|_| instance);
        let fallback = || self.descriptor(&key, name, Access::Read { instance }).or_else(|| hook("__getattr__"));
        let missing = self.member(&key, name).is_none();
        hook("__getattribute__").into_iter().chain(missing.then(fallback).flatten()).collect()
    }

    // What reading or setting a class attribute runs through what the class body binds it to: `__get__` or `__set__`
    // of the class of the run whose instance it binds, or the getter or setter `property(getter, setter)` holds, which
    // a read on an instance or a store runs; read on the class, a property is itself.
    pub(super) fn descriptor(&self, class: &ClassKey, name: &str, access: Access) -> Option<usize> {
        let (node, attribute) = self
            .ancestor_nodes(class)
            .find_map(|node| Some((node, self.body(node).attributes.iter().find(|bound| bound.name == name)?)))?;
        let targets = self.body_targets(node);
        let (hook, accessor, runs_accessor) = match access {
            Access::Read { instance } => ("__get__", attribute.getter, instance),
            Access::Store => ("__set__", attribute.setter, true),
        };
        match self.definition(&targets[attribute.callee as usize]) {
            Definition::Body(made) if self.is_class(made) => self.member(&self.key(made), hook),
            Definition::Outside(name) if runs_accessor && PROPERTIES.contains(&name.as_ref()) => {
                match self.definition(&targets[accessor? as usize]) {
                    Definition::Body(accessor) => Some(accessor),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // Whether every base of the class outside the run is a builtin or a listed plain base, so that what the class
    // does not define behaves as on `object`.
    pub(super) fn has_plain_bases(&self, class: &ClassKey) -> bool {
        self.outside_bases(class).all(|(file, (module, name))| {
            let builtin = (module == "builtins" || module == self.facts[&file].load_effects.module)
                && is_python_builtin(name, PythonVersion::PY315.minor, false);
            builtin || is_enum_base(module, name) || PLAIN_BASES.contains(&format!("{module}.{name}").as_str())
        })
    }

    // Subclassing a class runs the first `__init_subclass__` of its bases and the metaclass any of them names.
    pub(super) fn subclass_hooks(&self, base: usize) -> Vec<usize> {
        let class = self.key(base);
        let hook = self.member(&class, "__init_subclass__");
        let mut metaclasses: Vec<usize> = self
            .ancestor_nodes(&class)
            .filter_map(|node| match self.named_metaclass(node)? {
                Definition::Body(metaclass) => Some(metaclass),
                _ => None,
            })
            .collect();
        // Only the most derived metaclass builds the class, and the hooks it inherits from the others are its own.
        let derived: Vec<usize> = metaclasses
            .iter()
            .flat_map(|metaclass| {
                self.ancestor_nodes(&self.key(*metaclass)).filter(|base| base != metaclass).collect::<Vec<_>>()
            })
            .collect();
        metaclasses.retain(|metaclass| !derived.contains(metaclass));
        metaclasses.dedup();
        hook.into_iter().chain(metaclasses).collect()
    }

    pub(super) fn definition<'t>(&self, target: &'t Target<FileId>) -> Definition<'t> {
        self.resolved(target, REEXPORT_HOPS)
    }

    // Every name the resolution follows, through a re-export, an import or a value a call made, spends one of `hops`,
    // so names that lead to each other end as unknown values.
    fn resolved<'t>(&self, target: &'t Target<FileId>, hops: usize) -> Definition<'t> {
        match target {
            Target::Outside(name) => Definition::Outside(Cow::Borrowed(name)),
            Target::Member { file, class, name, bases_only } => {
                let class = (*file, class.clone());
                let member = if *bases_only { self.base_member(&class, name) } else { self.member(&class, name) };
                member.map_or(Definition::Value(*file), Definition::Body)
            }
            Target::Run(file, path) => self.defined(*file, path, hops),
        }
    }

    // A re-exported name leads to the module that defines it, an imported one to its origin, and a method a class does
    // not define to its bases'.
    fn defined<'t>(&self, file: FileId, path: &str, hops: usize) -> Definition<'t> {
        let modules = &self.resolver.modules;
        let Some(calls) = modules.get(&file).map(|module| &module.calls).filter(|calls| !calls.stub) else {
            // Imports resolve to the module's source path, which a stub-only module lacks; its stub sits beside it.
            let stub = self.stub(file).unwrap_or(file);
            return if is_compiled_class(modules.get(&stub), path) {
                Definition::CompiledClass(file)
            } else {
                Definition::Unread(file)
            };
        };
        if let Some(node) = self.nodes.get(&(file, path.to_owned())) {
            return Definition::Body(*node);
        }
        let (head, rest) = path.split_once('.').map_or((path, None), |(head, rest)| (head, Some(rest)));
        if self.ambiguous.contains(&(file, head)) {
            return Definition::Value(file);
        }
        if let Some(class) = (self.home)(file, head) {
            let node = match rest {
                None => self.nodes.get(&class).copied(),
                Some(rest) => self
                    .nodes
                    .get(&(class.0, format!("{}.{rest}", class.1)))
                    .copied()
                    .or_else(|| self.member(&class, rest)),
            };
            return match node {
                Some(node) => Definition::Body(node),
                // A property's `setter`, `getter` or `deleter`, read through its class, builds another property.
                None if rest.is_some_and(|rest| self.copies_a_property(&class, rest)) => {
                    Definition::Outside(Cow::Borrowed("builtins.property"))
                }
                None => rest.and_then(|rest| self.attribute_of(&class, rest)).unwrap_or(Definition::Value(file)),
            };
        }
        if self.rebound(file, head) {
            return Definition::Value(file);
        }
        if let Some(rest) = rest
            && let Some(literal) = self.literal_chain(file, head, Some(rest))
        {
            return literal;
        }
        let joined = |start: &str| rest.map_or_else(|| start.to_owned(), |rest| format!("{start}.{rest}"));
        match calls.bound.get(head) {
            Some(Bound::Imported(Target::Outside(origin)) | Bound::Alias(Target::Outside(origin))) => {
                Definition::Outside(Cow::Owned(joined(origin)))
            }
            Some(Bound::Imported(Target::Run(origin, at)) | Bound::Alias(Target::Run(origin, at))) if hops > 0 => {
                self.defined(*origin, &joined(at), hops - 1)
            }
            // Calling a partial calls the function it holds; its attributes are the partial's own.
            Some(Bound::Partial(Target::Outside(origin))) if rest.is_none() => {
                Definition::Outside(Cow::Owned(origin.clone()))
            }
            Some(Bound::Partial(Target::Run(origin, at))) if rest.is_none() && hops > 0 => {
                self.defined(*origin, at, hops - 1)
            }
            Some(Bound::Partial(_)) => Definition::Returned,
            // What another module filled holds what it put in, which the callee that made it does not tell.
            Some(Bound::Made(callee)) if hops > 0 && !self.filled.contains(&(file, head)) => {
                match self.resolved(&calls.bodies[*callee as usize], hops - 1) {
                    // An attribute the module set on what code outside made holds what it put there.
                    Definition::Outside(_) | Definition::Returned => {
                        if rest.is_some() && self.attributed(file, head) {
                            Definition::Value(file)
                        } else {
                            Definition::Returned
                        }
                    }
                    // An instance of a class of the run, whose attributes are the class's.
                    Definition::Body(class) if self.is_class(class) => match rest {
                        None => Definition::Instance(class),
                        Some(rest) => {
                            self.member(&self.key(class), rest).map_or(Definition::Value(file), Definition::Body)
                        }
                    },
                    _ => Definition::Value(file),
                }
            }
            None if hops > 0 => match self.star_source(file, head) {
                Some(source) => self.defined(source, path, hops - 1),
                None => Definition::Value(file),
            },
            _ => Definition::Value(file),
        }
    }

    // What a path through a class's attributes gives that no definition of the run holds: an enum member is an instance
    // of its class, whose `name` and `value` are builtin values, as is a literal attribute of any class; a method a
    // plain base outside the run gives a member, as `str.upper` a `StrEnum`'s, or a `NamedTuple`'s helper, is code
    // outside the run.
    fn attribute_of<'t>(&self, class: &ClassKey, rest: &str) -> Option<Definition<'t>> {
        let (attribute, after) =
            rest.split_once('.').map_or((rest, None), |(attribute, after)| (attribute, Some(after)));
        let binds = |ancestor: &ClassKey, list: fn(&Bodies) -> &Vec<String>| {
            let path = format!("{}.{attribute}", ancestor.1);
            self.facts.get(&ancestor.0).is_some_and(|facts| lists(list(&facts.bodies), &path))
        };
        // A metaclass of the run that defines the attribute, as a property, or `__getattribute__` decides what reading
        // it through the class gives.
        if let Ok(Some(metaclass)) = self.metaclass(class) {
            let key = self.key(metaclass);
            if [attribute, "__getattribute__"].into_iter().any(|name| self.member(&key, name).is_some()) {
                return None;
            }
        }
        let ancestors = self.ancestors(class);
        // A `TypedDict` merges the annotations of its bases, which each base's `__annotate__` may evaluate, and a base
        // outside the run may build them any way.
        if attribute == "__annotations__"
            && !(self.has_plain_bases(class)
                && ancestors.iter().all(|ancestor| {
                    !binds(ancestor, |bodies| &bodies.class_bound) || binds(ancestor, |bodies| &bodies.literals)
                }))
        {
            return None;
        }
        // A class inherits the attribute from the nearest of its bases whose body binds it.
        let owner = ancestors.into_iter().find(|ancestor| binds(ancestor, |bodies| &bodies.class_bound));
        let owner = owner.unwrap_or_else(|| class.clone());
        let path = format!("{}.{attribute}", owner.1);
        let literal = binds(&owner, |bodies| &bodies.literals) && !self.rebound(owner.0, &path);
        if !literal || owner != *class || !self.is_enum(class) {
            if after.is_none() && self.gives_harmlessly(class, attribute) {
                return Some(Definition::Returned);
            }
            return literal.then(|| self.literal_chain(owner.0, &path, after)).flatten();
        }
        let Some(after) = after else {
            return Some(Definition::Instance(self.nodes[class]));
        };
        let (attribute, after) =
            after.split_once('.').map_or((after, None), |(attribute, after)| (attribute, Some(after)));
        match attribute {
            "name" | "_name_" => read_only(after, true),
            "value" | "_value_" => read_only(after, self.is_pure(class.0, &path)),
            method => match self.member(class, method) {
                Some(node) if after.is_none() => Some(Definition::Body(node)),
                None if self.has_plain_bases(class) && self.inherited_hooks(class, method).is_empty() => {
                    Some(Definition::Returned)
                }
                _ => None,
            },
        }
    }

    // Whether an instance of the class gets `attribute` from a plain base outside the run, which runs no code of the
    // run: any attribute an enum's class body binds is a member, so an enum member's method no class of the run
    // defines is its base's, as is a `NamedTuple`'s helper, unless it calls a hook the class defines.
    pub(super) fn gives_harmlessly(&self, class: &ClassKey, attribute: &str) -> bool {
        let inherited = self.is_enum(class) || (NAMED_TUPLE_HELPERS.contains(&attribute) && self.is_named_tuple(class));
        inherited
            && self.member(class, attribute).is_none()
            && self.has_plain_bases(class)
            && self.inherited_hooks(class, attribute).is_empty()
    }

    // The methods of the class an inherited enum or `NamedTuple` method calls: such a method runs no code of the
    // project only when the class defines none of them.
    fn inherited_hooks(&self, class: &ClassKey, method: &str) -> Vec<usize> {
        let table: &[(&str, &[&str])] = if self.is_enum(class) {
            &ENUM_HOOKS
        } else if self.is_named_tuple(class) {
            &NAMED_TUPLE_HOOKS
        } else {
            &[]
        };
        table
            .iter()
            .filter(|(inherited, _)| *inherited == method)
            .flat_map(|(_, hooks)| *hooks)
            .filter_map(|hook| self.member(class, hook))
            .collect()
    }

    fn is_named_tuple(&self, class: &ClassKey) -> bool {
        self.outside_bases(class).any(|(_, base)| matches!(base, ("typing" | "typing_extensions", "NamedTuple")))
    }

    fn is_enum(&self, class: &ClassKey) -> bool {
        self.outside_bases(class).any(|(_, (module, name))| is_enum_base(module, name))
    }

    // A path that starts at a literal of the module, a variable or a class attribute, and goes on through methods of
    // builtin values that only read: what its value holds is builtin when the literal holds only builtin values.
    fn literal_chain<'t>(&self, file: FileId, variable: &str, methods: Option<&str>) -> Option<Definition<'t>> {
        self.is_literal(file, variable).then(|| read_only(methods, self.is_pure(file, variable))).flatten()
    }

    // A module variable every binding of its own module gives a literal or a display of a builtin type, which no other
    // module sets.
    // The object of `module` a method known to change its receiver changes: a literal the module binds, which its own
    // bindings make a builtin container, an attribute of a class it defines, which the class holds for every user, as
    // `Collect.seen` in `Collect.seen.append`, or a function or class whose `register` comes from outside the run.
    pub(super) fn changed_value<'p>(&self, module: FileId, path: &'p str) -> Option<&'p str> {
        let (object, method) = path.rsplit_once('.')?;
        let changed = match object.split_once('.') {
            _ if method == "register" => registers(self.facts[&module], object),
            _ if !changes_its_receiver(method) => false,
            None => self.is_literal(module, object),
            Some((class, _)) => {
                matches!(self.definition(&Target::Run(module, class.to_owned())),
                    Definition::Body(node) if self.is_class(node))
            }
        };
        changed.then_some(object)
    }

    pub(super) fn is_literal(&self, file: FileId, variable: &str) -> bool {
        lists(&self.facts[&file].bodies.literals, variable) && !self.rebound(file, variable)
    }

    // The module a star import of `file` takes `name` from: the first that binds it, else the first that can supply
    // any name, as a compiled module's, one that star-imports in turn or one with a module `__getattr__`.
    fn star_source(&self, file: FileId, name: &str) -> Option<FileId> {
        let sources = self.starred.get(&file)?;
        let facts = |source: &FileId| self.facts.get(source);
        sources
            .iter()
            .find(|source| {
                facts(source).is_some_and(|facts| facts.load_effects.bound.iter().any(|bound| bound == name))
            })
            .or_else(|| {
                sources.iter().find(|source| {
                    facts(source).is_none_or(|facts| !facts.star_imports.is_empty())
                        || self.module_getattr(**source).is_some()
                })
            })
            .copied()
    }

    // The module's own `__getattr__`, which reading a name the module does not bind runs.
    pub(super) fn module_getattr(&self, module: FileId) -> Option<usize> {
        self.nodes.get(&(module, "__getattr__".to_owned())).copied()
    }

    // What reading `attribute` of the module runs: its `__getattr__`, which Python calls only when the module binds no
    // such name, in the variant that imports what its table gives the name. A module defining the hook more than once
    // may run any definition; of keys a table repeats, the last holds.
    pub(super) fn module_read(&self, module: FileId, attribute: &str) -> Option<usize> {
        let getattr = self.module_getattr(module)?;
        let variants = self.variants.get(&getattr).map_or(&[][..], Vec::as_slice);
        let keyed = variants
            .iter()
            .all(|variant| self.body(*variant).key.is_some())
            .then(|| variants.iter().rfind(|variant| self.body(**variant).key.as_deref() == Some(attribute)))
            .flatten();
        (!self.binds(module, attribute, REEXPORT_HOPS)).then_some(keyed.copied().unwrap_or(getattr))
    }

    // Whether the module holds `name` once loaded: a binding of its own, a submodule, which importing it binds on the
    // package, or a name a star import supplies. A star import of a module the run cannot list the names of may supply
    // any name; the doubt leaves the read unreported, as reporting it would report every import from such a package.
    fn binds(&self, module: FileId, name: &str, hops: usize) -> bool {
        MODULE_ATTRIBUTES.contains(&name)
            || self.facts[&module].load_effects.bound.iter().any(|bound| bound == name)
            || self.has_submodule(module, name)
            || self.resolver.modules.get(&module).is_some_and(|found| !found.unresolved_stars.is_empty())
            || self.starred.get(&module).into_iter().flatten().any(|source| self.star_supplies(*source, name, hops))
    }

    // A star import takes the names `__all__` lists, else every public name the module holds.
    fn star_supplies(&self, source: FileId, name: &str, hops: usize) -> bool {
        self.facts.get(&source).is_none_or(|facts| match &facts.exports {
            Some(exports) => exports.iter().any(|export| export == name),
            None => !name.starts_with('_') && hops.checked_sub(1).is_none_or(|hops| self.binds(source, name, hops)),
        })
    }

    fn has_submodule(&self, package: FileId, name: &str) -> bool {
        let files = self.files.borrow();
        let path = files.path(package);
        if path.file_stem().is_none_or(|stem| stem != "__init__") {
            return false;
        }
        let entries = path.parent().and_then(|directory| std::fs::read_dir(directory).ok());
        entries.into_iter().flatten().flatten().any(|entry| {
            let file = entry.file_name();
            let rest = file.to_str().and_then(|file| file.strip_prefix(name));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
    }

    fn copies_a_property(&self, class: &ClassKey, rest: &str) -> bool {
        rest.rsplit_once('.').is_some_and(|(name, copier)| {
            matches!(copier, "setter" | "getter" | "deleter")
                && self.member(class, name).is_some_and(|node| self.is_property(node))
        })
    }

    fn stub(&self, file: FileId) -> Option<FileId> {
        self.files.borrow().stub_of(file).filter(|stub| self.facts.contains_key(stub))
    }

    // The method `name` as the class's attribute finds it: the class's own, else the first of its bases' in order.
    pub(super) fn member(&self, class: &ClassKey, name: &str) -> Option<usize> {
        self.member_of(self.ancestors(class), name)
    }

    // The member `super()` finds in the bases of the class, past the class itself.
    fn base_member(&self, class: &ClassKey, name: &str) -> Option<usize> {
        self.member_of(self.ancestors(class).into_iter().skip(1), name)
    }

    fn member_of(&self, classes: impl IntoIterator<Item = ClassKey>, name: &str) -> Option<usize> {
        classes.into_iter().find_map(|(file, class)| self.nodes.get(&(file, format!("{class}.{name}"))).copied())
    }

    pub(in crate::project::index) fn is_class(&self, node: usize) -> bool {
        self.graph.classes.contains_key(&self.key(node))
    }

    // The property `name` reads on an instance of the class `class` builds; a plain attribute runs nothing.
    pub(super) fn property(&self, class: usize, name: &str) -> Option<usize> {
        self.member(&self.key(class), name).filter(|node| self.is_property(*node))
    }

    // The definitions of `name` in the run's classes below `class`. A call through `self` or `cls` runs one of them
    // when the instance is of that subclass, which the method cannot know.
    pub(super) fn overrides(&self, class: &ClassKey, name: &str) -> Vec<usize> {
        self.graph
            .subclasses(class)
            .into_iter()
            .filter_map(|(file, subclass)| self.nodes.get(&(*file, format!("{subclass}.{name}"))).copied())
            .collect()
    }

    // The class, unless left out, then its bases depth first, each once: the run's part of its method resolution order.
    fn ancestors(&self, class: &ClassKey) -> Vec<ClassKey> {
        let mut seen: FxHashSet<&ClassKey> = FxHashSet::default();
        let mut order: Vec<ClassKey> = Vec::new();
        let mut pending = vec![class];
        while let Some(next) = pending.pop() {
            if seen.insert(next) {
                pending.extend(self.graph.parents.get(next).into_iter().flatten().rev());
                order.push(next.clone());
            }
        }
        order
    }
}

// What reading methods of a builtin value through `methods` gives: a builtin value, unless the value holds others,
// whose elements a method may give.
fn read_only<'t>(methods: Option<&str>, pure: bool) -> Option<Definition<'t>> {
    let read_only = methods.is_none_or(|methods| methods.split('.').all(|method| READ_ONLY_METHODS.contains(&method)));
    (pure && read_only).then_some(Definition::Returned)
}

// Whether a sorted list of names the facts give holds `name`.
fn lists(list: &[String], name: &str) -> bool {
    list.binary_search_by(|listed| listed.as_str().cmp(name)).is_ok()
}

// Whether `name` is a function or class of the module whose `register` comes from outside the run, as a
// `functools.singledispatch` function's or an `abc.ABC` subclass's does, which adds to what the object dispatches on or
// counts as its subclass.
pub(in crate::project::index) fn registers(facts: &FileFacts, name: &str) -> bool {
    lists(&facts.load_effects.dispatching, name)
}

// Whether the module's variable holds a list, dict or set, and if so whether only of literals.
pub(in crate::project::index) fn container(facts: &FileFacts, variable: &str) -> Option<bool> {
    let containers = &facts.load_effects.containers;
    containers.binary_search_by(|(name, _)| name.as_str().cmp(variable)).ok().map(|at| containers[at].1)
}

// Whether a name of a stub-only module is a class: as the stub defines it, else by a CapWords name. Of the 1,255
// classes and functions the corpus's stub-only modules define, the rule reads no function as a class; the 33 classes it
// reads as functions are all capitals, as `HMAC`, and stay reported.
fn is_compiled_class(stub: Option<&ModuleFacts<FileId>>, path: &str) -> bool {
    if stub.is_some_and(|stub| stub.classes.iter().any(|(name, _, _)| name == path)) {
        return true;
    }
    let bare = path.trim_start_matches('_');
    !path.contains('.')
        && !stub.is_some_and(|stub| stub.functions.iter().any(|name| name == path))
        && bare.starts_with(char::is_uppercase)
        && bare.contains(char::is_lowercase)
}

// How far `closures` follows: the closures a function returns, or those they return in turn too.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Depth {
    Direct,
    Nested,
}

// How a class attribute is reached: read, on an instance or on the class, or set.
#[derive(Clone, Copy)]
pub(super) enum Access {
    Read { instance: bool },
    Store,
}
