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

// `LazyDetector` and every fact about each detector from one row: `Variant => "name", family, tier, [rules], default,
// subject;`. A row missing a field, or a field outside its choices, fails to compile.
macro_rules! detectors {
    (@tier None) => { None };
    (@tier $tier:ident) => { Some(LazyTier::$tier) };
    (@default on) => { true };
    (@default off) => { false };
    (@subject subject) => { true };
    (@subject none) => { false };
    (@rule SMP318) => { "SMP318" };
    (@rule SMP319) => { "SMP319" };
    (@rule SMP320) => { "SMP320" };
    ($(
        $variant:ident => $name:literal, $family:ident, $tier:ident, [$($rule:ident),+], $default:ident, $subject:ident;
    )*) => {
        named! {
            // What found a load-time effect, finer than its family, so a project can accept one mechanism and keep
            // its siblings.
            #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
            pub enum LazyDetector {
                $($variant => $name,)*
            }
        }

        impl LazyDetector {
            pub(crate) fn family(self) -> LazyFamily {
                match self { $(Self::$variant => LazyFamily::$family,)* }
            }

            // The tier of an `uncertain-lazy-import` (`SMP319`) detector; the other rules' detectors have none.
            pub(crate) fn tier(self) -> Option<LazyTier> {
                match self { $(Self::$variant => detectors!(@tier $tier),)* }
            }

            // Whether the built-in filter entries report what it finds.
            pub(crate) fn default_on(self) -> bool {
                match self { $(Self::$variant => detectors!(@default $default),)* }
            }

            // Whether its reports name what the effect acts on or what runs, which an entry's subject glob matches.
            pub(crate) fn has_subject(self) -> bool {
                match self { $(Self::$variant => detectors!(@subject $subject),)* }
            }

            #[cfg(test)]
            fn rules(self) -> &'static [&'static str] {
                match self { $(Self::$variant => &[$(detectors!(@rule $rule)),+],)* }
            }
        }
    };
}

// A detector of the `unproven` or `unknown` tier is off, as is `assertion`, since a module-level `assert` mostly checks
// what holds wherever the module loads, and `shared-random`, as libraries often draw a number at load where only a
// seeded program sees the difference.
detectors! {
    ImportedModuleAssignment => "imported-module-assignment", ModuleWrite,   None,     [SMP318],         on,  subject;
    ImportedVarArgument      => "imported-var-argument",      ModuleWrite,   None,     [SMP318],         on,  subject;
    BuiltinsImportOverride   => "builtins-import-override",   ImportHook,    None,     [SMP318, SMP320], on,  none;
    SysModulesAccess         => "sys-modules-access",         SysModules,    None,     [SMP318, SMP320], on,  none;
    SubclassesAccess         => "subclasses-access",          Subclasses,    None,     [SMP318, SMP320], on,  subject;
    SubclassRegistration     => "subclass-registration",      Subclasses,    None,     [SMP318],         on,  subject;
    ProcessCall              => "process-call",               ProcessState,  None,     [SMP318],         on,  subject;
    LoggerChange             => "logger-change",              ProcessState,  None,     [SMP318],         on,  subject;
    ChrootCall               => "chroot-call",                ProcessState,  None,     [SMP318, SMP320], on,  none;
    SharedRandom             => "shared-random",              ProcessState,  None,     [SMP318],         off, subject;
    NamesOnlyInStub          => "names-only-in-stub",         StubOnlyNames, None,     [SMP318],         on,  none;
    ExecCall                 => "exec-call",                  HiddenCode,    None,     [SMP318, SMP320], on,  none;
    CustomFinalizer          => "custom-finalizer",           HiddenCode,    None,     [SMP318, SMP320], on,  subject;
    ProhibitedCall           => "prohibited-call",            HiddenCode,    None,     [SMP318],         on,  subject;
    UnhandledException       => "unhandled-exception",        Raises,        None,     [SMP318],         on,  subject;
    Assertion                => "assertion",                  Raises,        None,     [SMP318],         off, none;
    UnsafeFunctionCall       => "unsafe-function-call",       Call,          Unsafe,   [SMP319],         on,  subject;
    UnprovenFunctionCall     => "unproven-function-call",     Call,          Unproven, [SMP319],         off, subject;
    UnknownFunctionCall      => "unknown-function-call",      Call,          Unknown,  [SMP319],         off, subject;
    UnsafeDecoratorCall      => "unsafe-decorator-call",      Decorator,     Unsafe,   [SMP319],         on,  subject;
    UnprovenDecoratorCall    => "unproven-decorator-call",    Decorator,     Unproven, [SMP319],         off, subject;
    UnknownDecoratorCall     => "unknown-decorator-call",     Decorator,     Unknown,  [SMP319],         off, subject;
    InitSubclass             => "init-subclass",              SubclassHook,  Unsafe,   [SMP319],         on,  subject;
    Metaclass                => "metaclass",                  SubclassHook,  Unsafe,   [SMP319],         on,  subject;
    UnprovenSubclassHook     => "unproven-subclass-hook",     SubclassHook,  Unproven, [SMP319],         off, subject;
    UnknownBase              => "unknown-base",               SubclassHook,  Unknown,  [SMP319],         off, subject;
    UnsafeMethodCall         => "unsafe-method-call",         Method,        Unsafe,   [SMP319],         on,  subject;
    UnprovenMethodCall       => "unproven-method-call",       Method,        Unproven, [SMP319],         off, subject;
    UnknownMethodCall        => "unknown-method-call",        Method,        Unknown,  [SMP319],         off, subject;
    AttributeRead            => "attribute-read",             Method,        Unknown,  [SMP319],         off, subject;
    ModuleGetattr            => "module-getattr",             Method,        Unknown,  [SMP319],         off, subject;
    UnknownObject            => "unknown-object",             Method,        Unknown,  [SMP319],         off, subject;
    NamespaceDictAccess      => "namespace-dict-access",      ImportOrder,   None,     [SMP320],         on,  none;
    ShadowedSubmodule        => "shadowed-submodule",         ImportOrder,   None,     [SMP320],         on,  subject;
    ImplicitSubmodule        => "implicit-submodule",         ImportOrder,   None,     [SMP320],         on,  subject;
    SubmoduleNameCollision   => "submodule-name-collision",   ImportOrder,   None,     [SMP320],         on,  subject;
    DeferredImportError      => "deferred-import-error",      Raises,        None,     [SMP320],         on,  subject;
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use itertools::Itertools;
    use test_case::test_case;

    use super::{LazyDetector, LazyFamily, LazyTier};

    #[test]
    fn every_family_has_a_detector() {
        let families: Vec<LazyFamily> = LazyDetector::all().map(LazyDetector::family).unique().sorted().collect();
        assert_eq!(families, LazyFamily::all().collect::<Vec<_>>());
    }

    // The `csv-table`s of the detectors page by caption, each row a list of cells without their literal markup; a
    // `~`-quoted cell spans lines.
    fn docs_tables() -> HashMap<String, Vec<Vec<String>>> {
        let page = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/explanation/how-it-works.rst"))
            .expect("the detectors page");
        page.split(".. csv-table:: ")
            .skip(1)
            .map(|table| {
                let mut lines = table.lines();
                let caption = lines.next().expect("a caption").to_owned();
                let body = lines
                    .skip_while(|line| line.trim_start().starts_with(':') || line.is_empty())
                    .take_while(|line| line.starts_with("    "))
                    .map(|line| &line[4..])
                    .join("\n");
                let mut rows = vec![vec![String::new()]];
                let mut quoted = false;
                for char in body.chars() {
                    match char {
                        '~' => quoted = !quoted,
                        '|' if !quoted => rows.last_mut().expect("a row").push(String::new()),
                        '\n' if !quoted => rows.push(vec![String::new()]),
                        '\n' => rows.last_mut().expect("a row").last_mut().expect("a cell").push(' '),
                        _ => rows.last_mut().expect("a row").last_mut().expect("a cell").push(char),
                    }
                }
                let rows =
                    rows.iter().map(|row| row.iter().map(|cell| cell.trim().trim_matches('`').to_owned()).collect());
                (caption, rows.collect())
            })
            .collect()
    }

    // Each rule's table lists its detectors with the family, tier and subject of their rows, and says which are off by
    // default: by the tier table for a tiered detector, else by a description that starts so.
    #[test_case("SMP318" ; "smp318")]
    #[test_case("SMP319" ; "smp319")]
    #[test_case("SMP320" ; "smp320")]
    fn the_docs_list_each_detector_as_its_row(rule: &str) {
        let tables = docs_tables();
        let tier_on: HashMap<&str, bool> =
            tables["uncertain-lazy-import tiers"][1..].iter().map(|row| (row[0].as_str(), row[1] == "✓")).collect();
        let suffix = format!("({rule})");
        let table = tables.iter().find(|(caption, _)| caption.ends_with(&suffix)).expect("a table of the rule").1;
        let (header, rows) = table.split_first().expect("a header row");
        let column = |name: &str| header.iter().position(|cell| cell == name);
        let [detector, family, reports] = ["Detector", "Family", "Reports"].map(|name| column(name).expect("a column"));
        let (tier, subject) = (column("Tier"), column("Subject"));
        let listed: Vec<(&str, &str, &str, bool, bool)> = rows
            .iter()
            .map(|row| {
                let tier = tier.map(|at| row[at].as_str());
                let on = tier.map_or_else(|| !row[reports].starts_with("off by default"), |tier| tier_on[tier]);
                let subject = subject.is_none_or(|at| row[at] != "none");
                (row[detector].as_str(), row[family].as_str(), tier.unwrap_or(""), subject, on)
            })
            .sorted()
            .collect();
        let expected: Vec<(&str, &str, &str, bool, bool)> = LazyDetector::all()
            .filter(|detector| detector.rules().contains(&rule))
            .map(|detector| {
                let tier = detector.tier().map_or("", LazyTier::name);
                (detector.name(), detector.family().name(), tier, detector.has_subject(), detector.default_on())
            })
            .sorted()
            .collect();
        assert_eq!(listed, expected);
    }
}
