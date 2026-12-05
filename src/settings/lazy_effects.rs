use std::borrow::Cow;
use std::fmt::{Display, Formatter};

use globset::{GlobBuilder, GlobMatcher};
use itertools::Itertools;
use ruff_cache::{CacheKey, CacheKeyHasher};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;

use crate::lazy_kinds::{LazyDetector, LazyFamily, LazyTier};
use crate::lint::registry::Rule;

// Whether the built-in filter entries report what `detector` finds: every detector but those of the `unproven` and
// `unknown` tiers, `assertion`, since a module-level `assert` mostly checks what holds wherever the module loads, and
// `shared-random`, as libraries often draw a number at load where only a seeded program sees the difference.
fn default_on(detector: LazyDetector) -> bool {
    !matches!(detector, LazyDetector::Assertion | LazyDetector::SharedRandom)
        && detector.tier().is_none_or(|tier| tier == LazyTier::Unsafe)
}

// The rules whose reports `imports.filter-lazy-effects` filters.
const RULES: [Rule; 3] = [Rule::SideEffectLazyImport, Rule::UncertainLazyImport, Rule::OrderDependentLazyImport];

const SETTING: &str = "imports.filter-lazy-effects";

// One entry of `imports.filter-lazy-effects`, `action:subject:kind:module`, with trailing fields left out and an empty
// field matching anything.
#[derive(Clone, Deserialize)]
#[serde(try_from = "String")]
pub struct LazyFilterEntry {
    text: String,
    report: bool,
    subject: Option<GlobMatcher>,
    kind: Option<Kind>,
    module: Option<GlobMatcher>,
}

#[derive(Clone, Copy)]
enum Kind {
    Rule(Rule),
    Tier(LazyTier),
    Family(LazyFamily),
    Detector(LazyDetector),
}

impl Kind {
    fn named(name: &str) -> Result<Self, String> {
        if let Some(rule) = RULES.into_iter().find(|rule| rule.code() == name || rule.name() == name) {
            return Ok(Self::Rule(rule));
        }
        let tier = LazyTier::all().find(|tier| tier.name() == name).map(Self::Tier);
        let family = || LazyFamily::all().find(|family| family.name() == name).map(Self::Family);
        let detector = || LazyDetector::all().find(|detector| detector.name() == name).map(Self::Detector);
        tier.or_else(family).or_else(detector).ok_or_else(|| {
            format!(
                "unknown kind `{name}` in `{SETTING}`; expected a rule ({}), a tier ({}), a family ({}) or a detector \
                 ({})",
                RULES.iter().map(|rule| format!("{}, {}", rule.code(), rule.name())).join(", "),
                LazyTier::all().join(", "),
                LazyFamily::all().join(", "),
                LazyDetector::all().join(", "),
            )
        })
    }

    // Whether a detector it covers in some rule names a subject, which a subject glob can then match.
    fn has_subject(self) -> bool {
        RULES
            .into_iter()
            .any(|rule| LazyDetector::all().any(|detector| self.covers(rule, detector) && detector.has_subject()))
    }

    fn covers(self, rule: Rule, detector: LazyDetector) -> bool {
        match self {
            Self::Rule(named) => named == rule,
            Self::Tier(tier) => detector.tier() == Some(tier),
            Self::Family(family) => detector.family() == family,
            Self::Detector(named) => named == detector,
        }
    }
}

impl LazyFilterEntry {
    // Whether the entry can match a report of `detector` by `rule`, whatever it names: a subject glob never matches a
    // detector whose reports name no subject.
    fn may_match(&self, rule: Rule, detector: LazyDetector) -> bool {
        self.kind.is_none_or(|kind| kind.covers(rule, detector)) && (self.subject.is_none() || detector.has_subject())
    }

    fn matches(&self, subject: Option<&str>, module: &str) -> bool {
        self.subject.as_ref().is_none_or(|glob| subject.is_some_and(|subject| glob.is_match(subject)))
            && self.module.as_ref().is_none_or(|glob| glob.is_match(module))
    }
}

impl TryFrom<String> for LazyFilterEntry {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let fields: Vec<&str> = text.split(':').collect();
        let [action, subject, kind, module] = match fields[..] {
            [action] => [action, "", "", ""],
            [action, subject] => [action, subject, "", ""],
            [action, subject, kind] => [action, subject, kind, ""],
            [action, subject, kind, module] => [action, subject, kind, module],
            _ => return Err(format!("`{text}` in `{SETTING}` has more than four fields: action:subject:kind:module")),
        };
        let report = match action {
            "error" => true,
            "ignore" => false,
            _ => return Err(format!("unknown action `{action}` in `{SETTING}`; expected `error` or `ignore`")),
        };
        let named = (!kind.is_empty()).then(|| Kind::named(kind)).transpose()?;
        if !subject.is_empty() && named.is_some_and(|named| !named.has_subject()) {
            return Err(format!("`{kind}` has no subject, so `{text}` in `{SETTING}` takes no subject glob"));
        }
        let subject = compile("subject", subject)?;
        let module = compile("module", module)?;
        Ok(Self { text, report, subject, kind: named, module })
    }
}

// With `fnmatch.fnmatchcase`'s meaning on every platform: `*` crosses dots, case counts, and a backslash is literal,
// where globset would escape with it on Unix only. Globset reads `{a,b}` as alternatives, which fnmatch does not.
fn compile(field: &str, glob: &str) -> Result<Option<GlobMatcher>, String> {
    if glob.is_empty() {
        return Ok(None);
    }
    // A subject or a module is a dotted name, so a glob with surrounding whitespace would never match.
    if glob.trim() != glob {
        return Err(format!("{field} glob `{glob}` in `{SETTING}` starts or ends with whitespace"));
    }
    if glob.contains(['{', '}']) {
        return Err(format!("{field} glob `{glob}` in `{SETTING}` has a brace; list each alternative as an entry"));
    }
    GlobBuilder::new(glob)
        .literal_separator(false)
        .backslash_escape(false)
        .build()
        .map(|glob| Some(glob.compile_matcher()))
        .map_err(|error| format!("invalid {field} glob in `{SETTING}`: {error}"))
}

impl Display for LazyFilterEntry {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl JsonSchema for LazyFilterEntry {
    fn schema_name() -> Cow<'static, str> {
        "LazyFilterEntry".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "`action:subject:kind:module`, as `ignore:atexit.register:process-call:app.*`: the action \
                `error` or `ignore`, a glob on the subject, a rule, tier, family or detector, and a glob on the \
                module; trailing fields may be left out, and an empty one matches anything.",
            "type": "string",
            "pattern": "^(error|ignore)(:[^:]*){0,3}$",
        })
    }
}

// The entries of `imports.filter-lazy-effects` after the built-in ones, the last that matches a report deciding it.
// Each rule and detector keeps the entries that can match it, latest first, so most reports check none.
pub struct LazyFilter {
    entries: Vec<LazyFilterEntry>,
    candidates: Vec<Vec<usize>>,
}

impl LazyFilter {
    pub(crate) fn new(entries: Vec<LazyFilterEntry>) -> Self {
        let candidates = RULES
            .into_iter()
            .flat_map(|rule| LazyDetector::all().map(move |detector| (rule, detector)))
            .map(|(rule, detector)| {
                (0..entries.len()).rev().filter(|&at| entries[at].may_match(rule, detector)).collect()
            })
            .collect();
        Self { entries, candidates }
    }

    // Whether `rule` reports what `detector` found, which names `subject` and blames `module`.
    pub(crate) fn reports(&self, rule: Rule, detector: LazyDetector, subject: Option<&str>, module: &str) -> bool {
        let slot = RULES.iter().position(|named| *named == rule).expect("a rule the filter covers")
            * LazyDetector::NAMED.len()
            + detector as usize;
        self.candidates[slot]
            .iter()
            .map(|&at| &self.entries[at])
            .find(|entry| entry.matches(subject, module))
            .map_or_else(|| default_on(detector), |entry| entry.report)
    }

    pub(crate) fn entries(&self) -> &[LazyFilterEntry] {
        &self.entries
    }

    // The entry that ignores what `rule` reports of `module`, to paste into the setting.
    pub(crate) fn ignoring(rule: Rule, module: &str) -> String {
        format!("ignore::{}:{module}", rule.code())
    }
}

impl CacheKey for LazyFilter {
    fn cache_key(&self, state: &mut CacheKeyHasher) {
        self.entries.iter().map(|entry| entry.text.as_str()).collect_vec().cache_key(state);
    }
}

#[cfg(test)]
mod tests {
    use test_case::test_case;

    use super::*;

    fn filter(entries: &[&str]) -> LazyFilter {
        LazyFilter::new(
            entries.iter().map(|text| LazyFilterEntry::try_from((*text).to_owned()).expect("a valid entry")).collect(),
        )
    }

    const SMP318: Rule = Rule::SideEffectLazyImport;
    const SMP319: Rule = Rule::UncertainLazyImport;
    const SMP320: Rule = Rule::OrderDependentLazyImport;

    #[test]
    fn kind_names_are_unique() {
        let names: Vec<&str> = RULES
            .iter()
            .flat_map(|rule| [rule.code(), rule.name()])
            .chain(LazyTier::all().map(LazyTier::name))
            .chain(LazyFamily::all().map(LazyFamily::name))
            .chain(LazyDetector::all().map(LazyDetector::name))
            .collect();
        assert_eq!(names.iter().unique().count(), names.len());
    }

    #[test]
    fn the_defaults_report_all_but_the_unproven_and_unknown_tiers_shared_random_and_assertion() {
        const OFF: [&str; 13] = [
            "shared-random",
            "assertion",
            "unproven-function-call",
            "unknown-function-call",
            "unproven-decorator-call",
            "unknown-decorator-call",
            "unproven-subclass-hook",
            "unknown-base",
            "unproven-method-call",
            "unknown-method-call",
            "attribute-read",
            "module-getattr",
            "unknown-object",
        ];
        let filter = filter(&[]);
        let pairs = RULES.into_iter().flat_map(|rule| LazyDetector::all().map(move |detector| (rule, detector)));
        let (reported, off): (Vec<_>, Vec<_>) =
            pairs.partition(|(rule, detector)| filter.reports(*rule, *detector, Some("x"), "pkg"));
        let off: Vec<&str> = off.iter().map(|(_, detector)| detector.name()).unique().collect();
        assert_eq!((reported.len(), off), (RULES.len() * (LazyDetector::NAMED.len() - OFF.len()), OFF.to_vec()));
    }

    #[test_case(&["ignore::process-call", "error:os.chdir:process-call"], "os.chdir", true ; "later_error_wins")]
    #[test_case(&["ignore::process-call", "error:os.chdir:process-call"], "atexit.register", false ; "earlier_holds")]
    #[test_case(&["error:os.chdir:process-call", "ignore::process-call"], "os.chdir", false ; "later_ignore_wins")]
    #[test_case(&["ignore:atexit.*"], "atexit.register", false ; "subject_only")]
    #[test_case(&["ignore:atexit.*"], "os.chdir", true ; "default_otherwise")]
    fn the_last_matching_entry_wins(entries: &[&str], subject: &str, reported: bool) {
        assert_eq!(filter(entries).reports(SMP318, LazyDetector::ProcessCall, Some(subject), "pkg.a"), reported);
    }

    #[test_case("ignore::SMP318", SMP318, LazyDetector::SysModulesAccess, false ; "rule_code")]
    #[test_case("ignore::side-effect-lazy-import", SMP318, LazyDetector::SysModulesAccess, false ; "rule_name")]
    #[test_case("ignore::SMP318", SMP320, LazyDetector::SysModulesAccess, true ; "other_rule")]
    #[test_case("ignore::unsafe", SMP319, LazyDetector::UnsafeMethodCall, false ; "tier")]
    #[test_case("ignore::unsafe", SMP318, LazyDetector::ProcessCall, true ; "tier_of_no_detector")]
    #[test_case("error::unproven", SMP319, LazyDetector::UnprovenMethodCall, true ; "tier_on")]
    #[test_case("error::unproven", SMP319, LazyDetector::UnknownMethodCall, false ; "tier_leaves_others")]
    #[test_case("ignore::process-state", SMP318, LazyDetector::LoggerChange, false ; "family")]
    #[test_case("ignore::process-state", SMP318, LazyDetector::SysModulesAccess, true ; "other_family")]
    #[test_case("ignore::logger-change", SMP318, LazyDetector::LoggerChange, false ; "detector")]
    #[test_case("ignore::logger-change", SMP318, LazyDetector::ProcessCall, true ; "other_detector")]
    #[test_case("ignore", SMP320, LazyDetector::DeferredImportError, false ; "action_only")]
    fn each_kind_level_selects_its_detectors(entry: &str, rule: Rule, detector: LazyDetector, reported: bool) {
        assert_eq!(filter(&[entry]).reports(rule, detector, Some("x"), "pkg"), reported);
    }

    #[test_case("ignore:*", LazyDetector::SysModulesAccess, None, true ; "no_subject_detector")]
    #[test_case("ignore:*", LazyDetector::SubclassesAccess, None, true ; "no_subject_this_time")]
    #[test_case("ignore:*", LazyDetector::ProcessCall, Some("atexit.register"), false ; "any_subject")]
    #[test_case("ignore:logging.*", LazyDetector::ProcessCall, Some("logging.config.dictConfig"), false ; "dots")]
    #[test_case("ignore:logging.*", LazyDetector::ProcessCall, Some("logging"), true ; "needs_the_dot")]
    #[test_case("ignore:Atexit.*", LazyDetector::ProcessCall, Some("atexit.register"), true ; "case")]
    fn a_subject_glob_matches_the_whole_subject(entry: &str, detector: LazyDetector, subject: Option<&str>, on: bool) {
        assert_eq!(filter(&[entry]).reports(SMP318, detector, subject, "pkg"), on);
    }

    #[test_case("ignore:::app.plugins.*", "app.plugins.audio.hooks", false ; "star_crosses_dots")]
    #[test_case("ignore:::app.plugins.*", "app.plugins", true ; "star_needs_the_dot")]
    #[test_case("ignore:::app.plugins.*", "other.app.plugins.audio", true ; "whole_string")]
    #[test_case("ignore:::pkg.P*", "pkg.plugin", true ; "case_sensitive")]
    #[test_case("ignore:::pkg.?", "pkg.a", false ; "question_mark_one_character")]
    #[test_case("ignore:::pkg.[pq]lugin", "pkg.plugin", false ; "character_set")]
    #[test_case("ignore:::pkg.[!p]*", "pkg.plugin", true ; "negated_set_excludes")]
    #[test_case("ignore:::pkg.[!p]*", "pkg.loader", false ; "negated_set_matches")]
    fn a_module_glob_matches_the_whole_module(entry: &str, module: &str, reported: bool) {
        assert_eq!(filter(&[entry]).reports(SMP318, LazyDetector::ProcessCall, None, module), reported);
    }

    const EXPECTED_KINDS: &str = "expected a rule (SMP318, side-effect-lazy-import, SMP319, uncertain-lazy-import, \
        SMP320, order-dependent-lazy-import), a tier (unsafe, unproven, unknown), a family (module-write, import-hook, \
        sys-modules, subclasses, process-state, stub-only-names, hidden-code, raises, call, decorator, subclass-hook, \
        method, import-order) or a detector (imported-module-assignment, imported-var-argument, \
        builtins-import-override, sys-modules-access, subclasses-access, subclass-registration, process-call, \
        logger-change, chroot-call, shared-random, names-only-in-stub, exec-call, custom-finalizer, prohibited-call, \
        unhandled-exception, assertion, unsafe-function-call, unproven-function-call, unknown-function-call, \
        unsafe-decorator-call, unproven-decorator-call, unknown-decorator-call, init-subclass, metaclass, \
        unproven-subclass-hook, unknown-base, unsafe-method-call, unproven-method-call, unknown-method-call, \
        attribute-read, module-getattr, unknown-object, namespace-dict-access, shadowed-submodule, implicit-submodule, \
        submodule-name-collision, deferred-import-error)";

    #[test_case(
        "ignore:a:process-call:b:c",
        "`ignore:a:process-call:b:c` in `imports.filter-lazy-effects` has more than four fields: \
         action:subject:kind:module"
        ; "five_fields"
    )]
    #[test_case(
        "default::process-call",
        "unknown action `default` in `imports.filter-lazy-effects`; expected `error` or `ignore`"
        ; "python_action"
    )]
    #[test_case("", "unknown action `` in `imports.filter-lazy-effects`; expected `error` or `ignore`" ; "empty")]
    #[test_case(
        "ignore::process-calls",
        &format!("unknown kind `process-calls` in `imports.filter-lazy-effects`; {EXPECTED_KINDS}")
        ; "unknown_kind"
    )]
    #[test_case(
        "ignore::SMP101",
        &format!("unknown kind `SMP101` in `imports.filter-lazy-effects`; {EXPECTED_KINDS}")
        ; "other_rule"
    )]
    #[test_case(
        "ignore:x:sys-modules-access",
        "`sys-modules-access` has no subject, so `ignore:x:sys-modules-access` in `imports.filter-lazy-effects` takes \
         no subject glob"
        ; "subject_without_one"
    )]
    #[test_case(
        "ignore: atexit.register",
        "subject glob ` atexit.register` in `imports.filter-lazy-effects` starts or ends with whitespace"
        ; "whitespace"
    )]
    #[test_case(
        "ignore:a.[b",
        "invalid subject glob in `imports.filter-lazy-effects`: error parsing glob 'a.[b': unclosed character class; \
         missing ']'"
        ; "invalid_subject"
    )]
    #[test_case(
        "ignore:::a.[b",
        "invalid module glob in `imports.filter-lazy-effects`: error parsing glob 'a.[b': unclosed character class; \
         missing ']'"
        ; "invalid_module"
    )]
    fn an_invalid_entry_is_rejected(text: &str, error: &str) {
        assert_eq!(LazyFilterEntry::try_from(text.to_owned()).err().as_deref(), Some(error));
    }

    #[test_case("ignore:x:SMP318", LazyDetector::SysModulesAccess ; "rule")]
    #[test_case("ignore:x:process-state", LazyDetector::ChrootCall ; "family")]
    #[test_case("ignore:x", LazyDetector::SysModulesAccess ; "no_kind")]
    fn a_subject_glob_with_a_broad_kind_skips_detectors_without_a_subject(entry: &str, detector: LazyDetector) {
        assert!(filter(&[entry]).reports(SMP318, detector, None, "pkg"));
    }

    #[test_case("sys-modules" ; "family_of_one")]
    #[test_case("import-hook" ; "other_family_of_one")]
    #[test_case("stub-only-names" ; "stub_family")]
    #[test_case("chroot-call" ; "detector")]
    fn a_subject_glob_on_a_kind_without_one_is_rejected(kind: &str) {
        let text = format!("ignore:x:{kind}");
        let error =
            format!("`{kind}` has no subject, so `{text}` in `imports.filter-lazy-effects` takes no subject glob");
        assert_eq!(LazyFilterEntry::try_from(text).err(), Some(error));
    }

    #[test_case("ignore:::pkg\\a", "pkg\\a", false ; "backslash_is_literal")]
    #[test_case("ignore:::pkg\\a", "pkga", true ; "backslash_escapes_nothing")]
    #[test_case("ignore:::pkg.**", "pkg.a.b", false ; "double_star_is_a_star")]
    fn a_glob_means_the_same_on_every_platform(entry: &str, module: &str, reported: bool) {
        assert_eq!(filter(&[entry]).reports(SMP318, LazyDetector::ProcessCall, None, module), reported);
    }

    #[test]
    fn a_brace_in_a_glob_is_rejected() {
        assert_eq!(
            LazyFilterEntry::try_from("ignore:::pkg.{a,b}".to_owned()).err().as_deref(),
            Some(
                "module glob `pkg.{a,b}` in `imports.filter-lazy-effects` has a brace; list each alternative as an \
                 entry"
            )
        );
    }

    #[test_case(&["ignore::process-call"], &["ignore::process-call"], true ; "same_entries")]
    #[test_case(&["ignore::process-call"], &["ignore::process-state"], false ; "other_entry")]
    #[test_case(
        &["ignore::process-call", "error::metaclass"],
        &["error::metaclass", "ignore::process-call"],
        false
        ; "other_order"
    )]
    fn the_cache_key_follows_the_entries(left: &[&str], right: &[&str], equal: bool) {
        let key = |entries: &[&str]| {
            let mut hasher = CacheKeyHasher::new();
            filter(entries).cache_key(&mut hasher);
            std::hash::Hasher::finish(&hasher)
        };
        assert_eq!(key(left) == key(right), equal);
    }

    #[test]
    fn an_entry_shows_as_written() {
        let filter = filter(&["ignore:atexit.register:process-call", "error::unproven"]);
        let shown: Vec<String> = filter.entries().iter().map(ToString::to_string).collect();
        assert_eq!(shown, ["ignore:atexit.register:process-call", "error::unproven"]);
    }

    #[test]
    fn the_printed_entry_ignores_the_module_under_the_rule() {
        let entry = LazyFilter::ignoring(SMP320, "pkg.a");
        let filter = filter(&[&entry]);
        assert_eq!(
            (
                entry.as_str(),
                filter.reports(SMP320, LazyDetector::ExecCall, None, "pkg.a"),
                filter.reports(SMP320, LazyDetector::ExecCall, None, "pkg.b"),
                filter.reports(SMP318, LazyDetector::ProcessCall, None, "pkg.a"),
            ),
            ("ignore::SMP320:pkg.a", false, true, true)
        );
    }

    #[test]
    fn the_schema_describes_an_entry() {
        let schema = LazyFilterEntry::json_schema(&mut SchemaGenerator::default());
        assert_eq!(schema.get("pattern"), Some(&serde_json::json!("^(error|ignore)(:[^:]*){0,3}$")));
    }
}
