use std::path::{Path, PathBuf};

use rustc_hash::FxHashMap;

use crate::project::facts::{Binding, Callee};
use crate::project::{FileFacts, is_stub};

// Where a name a file calls is defined.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target<F> {
    // A dotted path below a module of the run, empty when the name is the module itself.
    Run(F, String),
    // A method of a class of the file, from the class itself or, for `super()`, from its bases.
    Member { file: F, class: String, name: String, bases_only: bool },
    // A name of a module outside the run, as the standard library's, in full.
    Outside(String),
}

// The targets of a file's names, in the order of the facts that name them.
pub(super) struct CallTargets<F> {
    // Those of the module-level statements' calls.
    pub(super) load: Vec<Target<F>>,
    // Those of the calls of the file's function bodies.
    pub(super) bodies: Vec<Target<F>>,
    // What the module-level names that hold no definition of the file hold.
    pub(super) bound: FxHashMap<String, Bound<F>>,
    // A stub, whose bodies are not the code that runs.
    pub(super) stub: bool,
}

pub(super) enum Bound<F> {
    // An imported name, at its origin.
    Imported(Target<F>),
    // The result of calling the target of this index of `bodies`.
    Made(u32),
    // `functools.partial` of a target, which calling the name calls.
    Partial(Target<F>),
    // Another name for a target, as `GETPID = os.getpid`.
    Alias(Target<F>),
}

impl CallTargets<PathBuf> {
    pub(super) fn resolve<'f>(
        facts: &'f FileFacts,
        own: &Path,
        resolved: &impl Fn(&'f str) -> Option<PathBuf>,
    ) -> Self {
        let bodies: Vec<Target<PathBuf>> =
            facts.bodies.callees.iter().map(|callee| Target::called(callee, own, resolved)).collect();
        let bound = facts
            .bodies
            .bound
            .iter()
            .map(|(name, binding)| {
                let bound = match binding {
                    Binding::Imported(origin) => Bound::Imported(named(origin, resolved)),
                    Binding::Made(callee) => Bound::Made(*callee),
                    Binding::Partial(callee) => Bound::Partial(bodies[*callee as usize].clone()),
                    Binding::Alias(callee) => Bound::Alias(bodies[*callee as usize].clone()),
                };
                (name.clone(), bound)
            })
            .collect();
        Self {
            load: facts.load_effects.calls.iter().map(|call| named(&call.name, resolved)).collect(),
            bodies,
            bound,
            stub: is_stub(own),
        }
    }
}

impl<F> Target<F> {
    pub(super) fn called<'f, O: ToOwned<Owned = F> + ?Sized>(
        callee: &'f Callee,
        own: &O,
        resolved: &impl Fn(&'f str) -> Option<F>,
    ) -> Self {
        match callee {
            Callee::Local(path) => Self::Run(own.to_owned(), path.clone()),
            Callee::Imported(name) => named(name, resolved),
            Callee::Member { class, name, bases_only } => {
                Self::Member { file: own.to_owned(), class: class.clone(), name: name.clone(), bases_only: *bases_only }
            }
        }
    }
}

impl<F> CallTargets<F> {
    pub(super) fn map_files<G>(self, mut to: impl FnMut(F) -> G) -> CallTargets<G> {
        CallTargets {
            load: self.load.into_iter().map(|target| target.map_file(&mut to)).collect(),
            bodies: self.bodies.into_iter().map(|target| target.map_file(&mut to)).collect(),
            bound: self
                .bound
                .into_iter()
                .map(|(name, bound)| {
                    let bound = match bound {
                        Bound::Imported(target) => Bound::Imported(target.map_file(&mut to)),
                        Bound::Made(callee) => Bound::Made(callee),
                        Bound::Partial(target) => Bound::Partial(target.map_file(&mut to)),
                        Bound::Alias(target) => Bound::Alias(target.map_file(&mut to)),
                    };
                    (name, bound)
                })
                .collect(),
            stub: self.stub,
        }
    }
}

impl<F> Target<F> {
    pub(super) fn map_file<G>(self, to: impl FnOnce(F) -> G) -> Target<G> {
        match self {
            Self::Run(file, path) => Target::Run(to(file), path),
            Self::Member { file, class, name, bases_only } => {
                Target::Member { file: to(file), class, name, bases_only }
            }
            Self::Outside(name) => Target::Outside(name),
        }
    }
}

// The longest leading part of `name` that names a module of the run holds the rest.
fn named<'f, F>(name: &'f str, resolved: &impl Fn(&'f str) -> Option<F>) -> Target<F> {
    let mut end = name.len();
    loop {
        if let Some(file) = resolved(&name[..end]) {
            return Target::Run(file, name.get(end + 1..).unwrap_or_default().to_owned());
        }
        let Some(dot) = name[..end].rfind('.') else {
            return Target::Outside(name.to_owned());
        };
        end = dot;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use test_case::test_case;

    use super::{Target, named};

    #[test_case(
        "pkg.registry.register", &Target::Run(PathBuf::from("pkg/registry.py"), "register".to_owned())
        ; "function"
    )]
    #[test_case(
        "pkg.registry.Plugin.hook", &Target::Run(PathBuf::from("pkg/registry.py"), "Plugin.hook".to_owned())
        ; "method"
    )]
    #[test_case("pkg.registry", &Target::Run(PathBuf::from("pkg/registry.py"), String::new()) ; "module")]
    #[test_case("pkg.helper", &Target::Run(PathBuf::from("pkg/__init__.py"), "helper".to_owned()) ; "package_name")]
    #[test_case("os.path.join", &Target::Outside("os.path.join".to_owned()) ; "outside")]
    fn name_resolves_at_its_longest_module(name: &str, expected: &Target<PathBuf>) {
        let resolved = |module: &str| match module {
            "pkg" => Some(PathBuf::from("pkg/__init__.py")),
            "pkg.registry" => Some(PathBuf::from("pkg/registry.py")),
            _ => None,
        };
        assert_eq!(&named(name, &resolved), expected);
    }
}
