use std::cell::RefCell;

use rustc_hash::{FxHashMap, FxHashSet};

use super::reach::starred_by_importer;
use super::resolve::{ClassBase, ClassKey, ModuleFacts};
use super::{FileId, FileIds};
use crate::project::facts::ImportBinding;

type Node<'n> = (FileId, &'n str);

type Bound<'b> = FxHashMap<FileId, FxHashMap<&'b str, Vec<(FileId, &'b str)>>>;

pub(super) struct Reexports<'b> {
    bound: Bound<'b>,
    pub(super) starred: FxHashMap<FileId, Vec<FileId>>,
    acyclic: FxHashSet<FileId>,
    // The names a file binds by imports of different origins of the run that may each run, as a fallback for a
    // missing package does: which one a name holds depends on what imports at run time.
    pub(super) ambiguous: FxHashSet<(FileId, &'b str)>,
}

impl<'b> Reexports<'b> {
    pub(super) fn new(bindings: &[(FileId, FileId, &'b ImportBinding)], stars: &[(FileId, FileId)]) -> Self {
        let mut bound: Bound<'b> = FxHashMap::default();
        let mut live: FxHashMap<(FileId, &str), (FileId, &str)> = FxHashMap::default();
        let mut ambiguous = FxHashSet::default();
        for (importer, source, binding) in bindings {
            let origin = (*source, binding.name.as_str());
            let origins = bound.entry(*importer).or_default().entry(binding.bound.as_str()).or_default();
            // The walk tries the last origin first, which should be one a Python with lazy imports binds.
            if binding.live {
                origins.push(origin);
            } else {
                origins.insert(0, origin);
            }
            let key = (*importer, binding.bound.as_str());
            if binding.live && *live.entry(key).or_insert(origin) != origin {
                ambiguous.insert(key);
            }
        }
        let starred = starred_by_importer(stars);
        let acyclic = acyclic_order(
            bindings.iter().map(|(importer, source, _)| (*importer, *source)).chain(stars.iter().copied()),
        )
        .into_iter()
        .collect();
        Self { bound, starred, acyclic, ambiguous }
    }

    // Cache results per predicate. Different lookups can accept different definitions of the same name.
    pub(super) fn home<'s>(
        &'s self,
        is_class: impl Fn(&ClassKey) -> bool + 's,
    ) -> impl Fn(FileId, &str) -> Option<ClassKey> + 's {
        let Self { bound, starred, acyclic, .. } = self;
        let known: RefCell<FxHashMap<(FileId, String), Option<ClassKey>>> = RefCell::default();
        move |file: FileId, name: &str| -> Option<ClassKey> {
            let mut pending: Vec<(Node, Option<Node>)> = vec![((file, name), None)];
            let mut parents: FxHashMap<Node, Option<Node>> = FxHashMap::default();
            let mut found = None;
            while let Some((node, parent)) = pending.pop() {
                if parents.contains_key(&node) {
                    continue;
                }
                parents.insert(node, parent);
                let key = (node.0, node.1.to_owned());
                let cached = if acyclic.contains(&node.0) { known.borrow().get(&key).cloned() } else { None };
                match cached {
                    Some(Some(class)) => {
                        found = Some((node, class));
                        break;
                    }
                    Some(None) => continue,
                    None if is_class(&key) => {
                        found = Some((node, key));
                        break;
                    }
                    None => {}
                }
                let (file, name) = node;
                for (source, original) in bound.get(&file).and_then(|names| names.get(name)).into_iter().flatten() {
                    pending.push(((*source, *original), Some(node)));
                }
                pending.extend(starred.get(&file).into_iter().flatten().map(|source| ((*source, name), Some(node))));
            }
            match &found {
                Some((node, class)) => {
                    let mut known = known.borrow_mut();
                    let mut at = Some(*node);
                    while let Some(member) = at {
                        if acyclic.contains(&member.0) {
                            known.insert((member.0, member.1.to_owned()), Some(class.clone()));
                        }
                        at = parents[&member];
                    }
                }
                None => {
                    known.borrow_mut().extend(
                        parents
                            .keys()
                            .filter(|(file, _)| acyclic.contains(file))
                            .map(|&(file, name)| ((file, name.to_owned()), None)),
                    );
                }
            }
            found.map(|(_, class)| class)
        }
    }
}

// Cache only paths that cannot reach a cycle. Inside a cycle, the result depends on which files the current walk has
// already visited.
pub(super) fn acyclic_order(edges: impl IntoIterator<Item = (FileId, FileId)>) -> Vec<FileId> {
    let mut imports: FxHashMap<FileId, usize> = FxHashMap::default();
    let mut importers: FxHashMap<FileId, Vec<FileId>> = FxHashMap::default();
    for (importer, source) in edges {
        *imports.entry(importer).or_default() += 1;
        importers.entry(source).or_default().push(importer);
    }
    let mut ready: Vec<FileId> = importers.keys().filter(|file| !imports.contains_key(file)).copied().collect();
    let mut order = Vec::new();
    while let Some(file) = ready.pop() {
        order.push(file);
        for importer in importers.get(&file).into_iter().flatten() {
            let degree = imports.get_mut(importer).expect("an importer imports a file");
            *degree -= 1;
            if *degree == 0 {
                ready.push(*importer);
            }
        }
    }
    order
}

// The run's classes and the names that re-export them, which together tell what class a name holds.
#[derive(Clone, Copy)]
pub(super) struct Classes<'r> {
    pub(super) graph: &'r ClassGraph<'r>,
    pub(super) reexports: &'r Reexports<'r>,
}

pub(super) struct ClassGraph<'m> {
    pub(super) classes: FxHashMap<ClassKey, (&'m [ClassBase], &'m [String])>,
    pub(super) parents: FxHashMap<ClassKey, Vec<ClassKey>>,
    children: FxHashMap<ClassKey, Vec<ClassKey>>,
    outside: FxHashMap<ClassKey, Vec<(&'m str, &'m str)>>,
}

impl<'m> ClassGraph<'m> {
    pub(super) fn of(
        modules: &'m FxHashMap<FileId, ModuleFacts<FileId>>,
        reexports: &Reexports,
        files: &FileIds,
    ) -> Self {
        let mut classes: FxHashMap<ClassKey, (&'m [ClassBase], &'m [String])> = FxHashMap::default();
        for (id, module) in modules {
            for (name, bases, methods) in &module.classes {
                classes.insert((*id, name.clone()), (bases.as_slice(), methods.as_slice()));
            }
        }
        let mut parents: FxHashMap<ClassKey, Vec<ClassKey>> = FxHashMap::default();
        let mut children: FxHashMap<ClassKey, Vec<ClassKey>> = FxHashMap::default();
        let mut outside: FxHashMap<ClassKey, Vec<(&'m str, &'m str)>> = FxHashMap::default();
        let home = or_stub(reexports.home(|key| classes.contains_key(key)), files);
        for (key, (bases, _)) in &classes {
            for (file, module, name) in *bases {
                match file.and_then(|file| home(file, name)) {
                    Some(parent) => {
                        children.entry(parent.clone()).or_default().push(key.clone());
                        parents.entry(key.clone()).or_default().push(parent);
                    }
                    None => outside.entry(key.clone()).or_default().push((module.as_str(), name.as_str())),
                }
            }
        }
        drop(home);
        Self { classes, parents, children, outside }
    }

    pub(super) fn home<'s>(&'s self, reexports: &'s Reexports<'_>) -> impl Fn(FileId, &str) -> Option<ClassKey> + 's {
        reexports.home(|key| self.classes.contains_key(key))
    }

    pub(super) fn home_or_stub<'s>(
        &'s self,
        reexports: &'s Reexports<'_>,
        files: &'s FileIds,
    ) -> impl Fn(FileId, &str) -> Option<ClassKey> + 's {
        or_stub(self.home(reexports), files)
    }

    pub(super) fn descending_from(&self, is_root: impl Fn(&str, &str) -> bool) -> FxHashSet<&ClassKey> {
        self.closure(
            self.outside
                .iter()
                .filter(|(_, bases)| bases.iter().any(|&(module, name)| is_root(module, name)))
                .map(|(key, _)| key)
                .collect(),
        )
    }

    // The bases of `class` outside the run, by module and name.
    pub(super) fn outside(&self, class: &ClassKey) -> &[(&'m str, &'m str)] {
        self.outside.get(class).map_or(&[], Vec::as_slice)
    }

    // Every class below `class`, through any number of subclassings.
    pub(super) fn subclasses(&self, class: &ClassKey) -> FxHashSet<&ClassKey> {
        self.closure(self.children.get(class).into_iter().flatten().collect())
    }

    fn closure<'s>(&'s self, mut pending: Vec<&'s ClassKey>) -> FxHashSet<&'s ClassKey> {
        let mut found = FxHashSet::default();
        while let Some(key) = pending.pop() {
            if found.insert(key) {
                pending.extend(self.children.get(key).into_iter().flatten());
            }
        }
        found
    }
}

// A class only a stub declares, as one a compiled module defines, has its declaration in the `.pyi` beside the module.
fn or_stub<'s>(
    home: impl Fn(FileId, &str) -> Option<ClassKey> + 's,
    files: &'s FileIds,
) -> impl Fn(FileId, &str) -> Option<ClassKey> + 's {
    move |file, name| home(file, name).or_else(|| home(files.stub_of(file)?, name))
}
