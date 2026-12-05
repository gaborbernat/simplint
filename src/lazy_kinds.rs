// The kinds of what `side-effect-lazy-import` (`SMP318`), `uncertain-lazy-import` (`SMP319`) and
// `order-dependent-lazy-import` (`SMP320`) report: the detector that found it, its family and, for `SMP319`, its tier,
// each by the name a message prints and a `filter-lazy-effects` entry gives.
use std::fmt::{Display, Formatter};

use ruff_macros::CacheKey;

// An enum with the name of each variant, in declaration order, which `name` indexes by.
macro_rules! named {
    ($(#[$meta:meta])* pub enum $kind:ident { $($variant:ident => $name:literal,)* }) => {
        $(#[$meta])*
        pub enum $kind {
            $($variant,)*
        }

        impl $kind {
            pub(crate) const NAMED: &[(Self, &str)] = &[$((Self::$variant, $name),)*];

            pub(crate) fn all() -> impl Iterator<Item = Self> {
                Self::NAMED.iter().map(|(kind, _)| *kind)
            }

            pub(crate) fn name(self) -> &'static str {
                Self::NAMED[self as usize].1
            }
        }

        impl Display for $kind {
            fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.name())
            }
        }
    };
}

named! {
    // A family of effects; each detector belongs to one.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, CacheKey)]
    pub enum LazyFamily {
        ModuleWrite => "module-write",
        ImportHook => "import-hook",
        SysModules => "sys-modules",
        Subclasses => "subclasses",
        ProcessState => "process-state",
        StubOnlyNames => "stub-only-names",
        HiddenCode => "hidden-code",
        Raises => "raises",
        Call => "call",
        Decorator => "decorator",
        SubclassHook => "subclass-hook",
        Method => "method",
        ImportOrder => "import-order",
    }
}

named! {
    // How sure `uncertain-lazy-import` (`SMP319`) is that code of another module changes state while it loads: it read
    // the code and found a change (`unsafe`), read it and could not prove it harmless (`unproven`), or could not read
    // it (`unknown`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum LazyTier {
        Unsafe => "unsafe",
        Unproven => "unproven",
        Unknown => "unknown",
    }
}

named! {
    // What found a load-time effect, finer than its family, so a project can accept one mechanism and keep its
    // siblings.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum LazyDetector {
        ImportedModuleAssignment => "imported-module-assignment",
        ImportedVarArgument => "imported-var-argument",
        BuiltinsImportOverride => "builtins-import-override",
        SysModulesAccess => "sys-modules-access",
        SubclassesAccess => "subclasses-access",
        SubclassRegistration => "subclass-registration",
        ProcessCall => "process-call",
        LoggerChange => "logger-change",
        ChrootCall => "chroot-call",
        SharedRandom => "shared-random",
        NamesOnlyInStub => "names-only-in-stub",
        ExecCall => "exec-call",
        CustomFinalizer => "custom-finalizer",
        ProhibitedCall => "prohibited-call",
        UnhandledException => "unhandled-exception",
        Assertion => "assertion",
        UnsafeFunctionCall => "unsafe-function-call",
        UnprovenFunctionCall => "unproven-function-call",
        UnknownFunctionCall => "unknown-function-call",
        UnsafeDecoratorCall => "unsafe-decorator-call",
        UnprovenDecoratorCall => "unproven-decorator-call",
        UnknownDecoratorCall => "unknown-decorator-call",
        InitSubclass => "init-subclass",
        Metaclass => "metaclass",
        UnprovenSubclassHook => "unproven-subclass-hook",
        UnknownBase => "unknown-base",
        UnsafeMethodCall => "unsafe-method-call",
        UnprovenMethodCall => "unproven-method-call",
        UnknownMethodCall => "unknown-method-call",
        AttributeRead => "attribute-read",
        ModuleGetattr => "module-getattr",
        UnknownObject => "unknown-object",
        NamespaceDictAccess => "namespace-dict-access",
        ShadowedSubmodule => "shadowed-submodule",
        ImplicitSubmodule => "implicit-submodule",
        SubmoduleNameCollision => "submodule-name-collision",
        DeferredImportError => "deferred-import-error",
    }
}

impl LazyDetector {
    pub(crate) fn family(self) -> LazyFamily {
        match self {
            Self::ImportedModuleAssignment | Self::ImportedVarArgument => LazyFamily::ModuleWrite,
            Self::BuiltinsImportOverride => LazyFamily::ImportHook,
            Self::SysModulesAccess => LazyFamily::SysModules,
            Self::SubclassesAccess | Self::SubclassRegistration => LazyFamily::Subclasses,
            Self::ProcessCall | Self::LoggerChange | Self::ChrootCall | Self::SharedRandom => LazyFamily::ProcessState,
            Self::NamesOnlyInStub => LazyFamily::StubOnlyNames,
            Self::ExecCall | Self::CustomFinalizer | Self::ProhibitedCall => LazyFamily::HiddenCode,
            Self::UnhandledException | Self::Assertion | Self::DeferredImportError => LazyFamily::Raises,
            Self::UnsafeFunctionCall | Self::UnprovenFunctionCall | Self::UnknownFunctionCall => LazyFamily::Call,
            Self::UnsafeDecoratorCall | Self::UnprovenDecoratorCall | Self::UnknownDecoratorCall => {
                LazyFamily::Decorator
            }
            Self::InitSubclass | Self::Metaclass | Self::UnprovenSubclassHook | Self::UnknownBase => {
                LazyFamily::SubclassHook
            }
            Self::UnsafeMethodCall
            | Self::UnprovenMethodCall
            | Self::UnknownMethodCall
            | Self::AttributeRead
            | Self::ModuleGetattr
            | Self::UnknownObject => LazyFamily::Method,
            Self::NamespaceDictAccess
            | Self::ShadowedSubmodule
            | Self::ImplicitSubmodule
            | Self::SubmoduleNameCollision => LazyFamily::ImportOrder,
        }
    }

    // The tier of an `uncertain-lazy-import` (`SMP319`) detector; the other rules' detectors have none.
    pub(crate) fn tier(self) -> Option<LazyTier> {
        match self {
            Self::UnsafeFunctionCall
            | Self::UnsafeDecoratorCall
            | Self::UnsafeMethodCall
            | Self::InitSubclass
            | Self::Metaclass => Some(LazyTier::Unsafe),
            Self::UnprovenFunctionCall
            | Self::UnprovenDecoratorCall
            | Self::UnprovenMethodCall
            | Self::UnprovenSubclassHook => Some(LazyTier::Unproven),
            Self::UnknownFunctionCall
            | Self::UnknownDecoratorCall
            | Self::UnknownMethodCall
            | Self::UnknownObject
            | Self::UnknownBase
            | Self::AttributeRead
            | Self::ModuleGetattr => Some(LazyTier::Unknown),
            Self::ImportedModuleAssignment
            | Self::ImportedVarArgument
            | Self::BuiltinsImportOverride
            | Self::SysModulesAccess
            | Self::SubclassesAccess
            | Self::SubclassRegistration
            | Self::ProcessCall
            | Self::LoggerChange
            | Self::ChrootCall
            | Self::SharedRandom
            | Self::NamesOnlyInStub
            | Self::ExecCall
            | Self::CustomFinalizer
            | Self::ProhibitedCall
            | Self::UnhandledException
            | Self::Assertion
            | Self::NamespaceDictAccess
            | Self::ShadowedSubmodule
            | Self::ImplicitSubmodule
            | Self::SubmoduleNameCollision
            | Self::DeferredImportError => None,
        }
    }

    // Whether its reports name what the effect acts on or what runs, which an entry's subject glob matches.
    pub(crate) fn has_subject(self) -> bool {
        !matches!(
            self,
            Self::BuiltinsImportOverride
                | Self::SysModulesAccess
                | Self::ChrootCall
                | Self::NamesOnlyInStub
                | Self::ExecCall
                | Self::Assertion
                | Self::NamespaceDictAccess
        )
    }
}

#[cfg(test)]
mod tests {
    use itertools::Itertools;

    use super::{LazyDetector, LazyFamily};

    #[test]
    fn every_family_has_a_detector() {
        let families: Vec<LazyFamily> = LazyDetector::all().map(LazyDetector::family).unique().sorted().collect();
        assert_eq!(families, LazyFamily::all().collect::<Vec<_>>());
    }
}
