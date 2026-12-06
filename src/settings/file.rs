use std::collections::BTreeSet;
use std::path::Path;

use ruff_linter::registry::{Rule as RuffRule, RuleSet as RuffRuleSet};
use ruff_linter::rules::flake8_tidy_imports::settings::{ApiBan, ImportSelection, ImportSelector};
use ruff_linter::rules::pep8_naming::settings::IgnoreNames;
use ruff_macros::CacheKey;
use ruff_python_ast::PythonVersion;
use ruff_python_semantic::NameImport;
use ruff_workspace::resolver::match_exclusion;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::lint::registry::RuleSet;
use crate::settings::Settings;
use crate::syntax::is_within;

#[derive(Clone)]
pub struct FileSettings<'a> {
    pub project: &'a Settings,
    pub(crate) from_ruff: FromRuff<'a>,
    pub rules: RuleSet,
    pub(crate) is_test: bool,
}

impl<'a> FileSettings<'a> {
    pub(crate) fn new(project: &'a Settings, ruff: &'a ruff_workspace::Settings, path: &Path) -> Self {
        let from_ruff = FromRuff::of(ruff, path, project.declared_python);
        let rules = project.rules_for(path).for_target(from_ruff.target_version);
        Self { project, from_ruff, rules, is_test: project.is_test_module(path) }
    }
}

// What the project's settings hold whole is borrowed, since every file of the project reads the same.
#[derive(Clone, CacheKey)]
#[expect(clippy::struct_excessive_bools, reason = "each flag is a Ruff setting that decides one rule's overlap")]
pub struct FromRuff<'a> {
    pub(crate) target_version: PythonVersion,
    pub(crate) magic_trailing_comma: bool,
    // The version Ruff parses the file as: the latest when the project names none, unlike `target_version`.
    pub(crate) parser_version: PythonVersion,
    pub(crate) line_width: usize,
    pub(crate) indent_width: usize,
    pub(crate) formatted: bool,
    pub(crate) comment_width: usize,
    // Whether Ruff's preview mode is on, which changes the reports of Ruff rules that simplint's rules work around.
    pub(crate) preview: bool,
    // Whether Ruff's `strictly-empty-init-modules` setting bans all code in an `__init__.py`, as RUF067 reads it.
    pub(crate) strictly_empty_init_modules: bool,
    // The names pep8-naming leaves alone, which Ruff's N816 skips.
    pub(crate) ignored_names: &'a IgnoreNames,
    // Whether Ruff's ISC003 leaves a concatenation across lines alone, and whether its ANN401 skips `*args` and
    // `**kwargs`, which decide what the rules that Ruff's checks overlap follow.
    pub(crate) allow_multiline: bool,
    pub(crate) allow_star_arg_any: bool,
    // The loggers beside the `logging` module that Ruff's logging rules look at, as its G003 does.
    pub(crate) logger_objects: &'a [String],
    // The calls beyond Ruff's own list that its B008 leaves alone in a parameter default.
    pub(crate) extend_immutable_calls: &'a [String],
    // The limits of Ruff's complexity and size rules, which an inlined helper can push a caller past.
    pub(crate) max_complexity: usize,
    pub(crate) max_branches: usize,
    pub(crate) max_statements: usize,
    pub(crate) max_returns: usize,
    pub(crate) max_args: usize,
    pub(crate) max_locals: usize,
    pub(crate) max_nested_blocks: usize,
    pub(crate) max_statements_in_try: usize,
    pub(crate) max_bool_expr: usize,
    // The modules and members Ruff's TID251 bans, by qualified name.
    pub(crate) banned_api: &'a FxHashMap<String, ApiBan>,
    // The imports Ruff's TID254 requires to stay eager.
    ban_lazy: &'a ImportSelector,
    // The builtin names Ruff's flake8-builtins rules, as its A004, let a binding shadow.
    pub(crate) builtins_ignorelist: &'a [String],
    // The imports Ruff's F401 never reports: those isort requires and those pyflakes allows unused.
    pub(crate) required_imports: &'a BTreeSet<NameImport>,
    pub(crate) allowed_unused_imports: &'a [String],
    // The decorators whose functions Ruff's pydocstyle rules skip.
    pub(crate) ignore_decorators: &'a BTreeSet<String>,
    // The aliases Ruff's flake8-import-conventions asks modules to be imported under, and the modules it bans
    // importing names from.
    pub(crate) import_aliases: &'a FxHashMap<String, String>,
    pub(crate) banned_from: &'a FxHashSet<String>,
    // The rules Ruff's settings enable, which decide whether a rule that Ruff covers is left to it. Per-file ignores
    // are not applied: a file that silences a Ruff rule is the project's choice, as a `noqa` for it is.
    ruff_rules: RuffRuleSet,
}

impl<'a> FromRuff<'a> {
    fn of(settings: &'a ruff_workspace::Settings, path: &Path, declared: Option<PythonVersion>) -> Self {
        let target_version = settings.linter.resolve_target_version(path);
        let formatter = &settings.formatter;
        let pycodestyle = &settings.linter.pycodestyle;
        Self {
            target_version: target_version.0.or(declared).unwrap_or_default(),
            magic_trailing_comma: !formatter.magic_trailing_comma.is_ignore(),
            parser_version: target_version.parser_version(),
            line_width: usize::from(formatter.line_width.value()),
            indent_width: formatter.indent_width.value() as usize,
            formatted: !match_exclusion(path, path.file_name().unwrap_or_default(), &formatter.exclude),
            comment_width: usize::from(pycodestyle.max_line_length.value())
                .min(pycodestyle.max_doc_length.map_or(usize::MAX, |length| usize::from(length.value()))),
            preview: settings.linter.preview.is_enabled(),
            strictly_empty_init_modules: settings.linter.ruff.strictly_empty_init_modules,
            ignored_names: &settings.linter.pep8_naming.ignore_names,
            allow_multiline: settings.linter.flake8_implicit_str_concat.allow_multiline,
            allow_star_arg_any: settings.linter.flake8_annotations.allow_star_arg_any,
            logger_objects: &settings.linter.logger_objects,
            extend_immutable_calls: &settings.linter.flake8_bugbear.extend_immutable_calls,
            max_complexity: settings.linter.mccabe.max_complexity,
            max_branches: settings.linter.pylint.max_branches,
            max_statements: settings.linter.pylint.max_statements,
            max_returns: settings.linter.pylint.max_returns,
            max_args: settings.linter.pylint.max_args,
            max_locals: settings.linter.pylint.max_locals,
            max_nested_blocks: settings.linter.pylint.max_nested_blocks,
            max_statements_in_try: settings.linter.pylint.max_statements_in_try,
            max_bool_expr: settings.linter.pylint.max_bool_expr,
            banned_api: &settings.linter.flake8_tidy_imports.banned_api,
            ban_lazy: &settings.linter.flake8_tidy_imports.ban_lazy,
            builtins_ignorelist: &settings.linter.flake8_builtins.ignorelist,
            required_imports: &settings.linter.isort.required_imports,
            allowed_unused_imports: &settings.linter.pyflakes.allowed_unused_imports,
            ignore_decorators: &settings.linter.pydocstyle.ignore_decorators,
            import_aliases: &settings.linter.flake8_import_conventions.aliases,
            banned_from: &settings.linter.flake8_import_conventions.banned_from,
            ruff_rules: settings.linter.rules.iter_enabled().collect(),
        }
    }

    // Whether Ruff runs `rule` in this project, so a rule that Ruff covers leaves the case to it.
    pub(crate) fn ruff_runs(&self, rule: RuffRule) -> bool {
        self.ruff_rules.contains(rule)
    }

    // Whether TID254 reports a lazy import of `module`, or of `member` from it, under `ban-lazy`. Ruff keeps its
    // matcher private, so this follows it: an `exclude` entry wins, the module matches an entry that is it or a package
    // of it, a member only the entry of its full name, and `"all"` checks a `from` import's module but none of its
    // members.
    pub(crate) fn bans_lazy(&self, module: &str, member: Option<&str>) -> bool {
        let names = |entry: &str, member: Option<&str>| match member {
            None => is_within(module, entry),
            Some(member) => {
                entry.strip_prefix(module).and_then(|rest| rest.strip_prefix('.')).is_some_and(|rest| rest == member)
            }
        };
        let selected = |member: Option<&str>| {
            !self.ban_lazy.exclude().iter().any(|entry| names(entry, member))
                && match self.ban_lazy.include() {
                    ImportSelection::All(_) => member.is_none(),
                    ImportSelection::Imports(entries) => entries.iter().any(|entry| names(entry, member)),
                }
        };
        selected(None) || member.is_some_and(|member| selected(Some(member)))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ruff_linter::rules::flake8_tidy_imports::settings::{
        AllImports, ImportSelection, ImportSelector, ImportSelectorSettings,
    };
    use test_case::test_case;

    use super::FromRuff;

    fn all_but(exclude: &[&str]) -> ImportSelector {
        let exclude = exclude.iter().map(ToString::to_string).collect();
        ImportSelector::Settings(ImportSelectorSettings { include: ImportSelection::All(AllImports::All), exclude })
    }

    fn only(include: &[&str], exclude: &[&str]) -> ImportSelector {
        let include = ImportSelection::Imports(include.iter().map(ToString::to_string).collect());
        ImportSelector::Settings(ImportSelectorSettings {
            include,
            exclude: exclude.iter().map(ToString::to_string).collect(),
        })
    }

    // The first cases follow Ruff's own TID254 tests: `lazy_import_mismatch_ban_lazy`, `_exclude` and `_dotted`.
    #[test_case(all_but(&["sitecustomize"]), "sitecustomize", None, false ; "all_excluded_module")]
    #[test_case(all_but(&["sitecustomize"]), "typing", None, true ; "all_module")]
    #[test_case(all_but(&["sitecustomize"]), "foo", Some("bar"), true ; "all_from_module")]
    #[test_case(only(&["foo.bar"], &[]), "foo", None, false ; "dotted_parent")]
    #[test_case(only(&["foo.bar"], &[]), "foo.bar", None, true ; "dotted_module")]
    #[test_case(only(&["foo.bar"], &[]), "foo", Some("bar"), true ; "dotted_member")]
    #[test_case(only(&["foo.bar"], &[]), "foo", Some("baz"), false ; "dotted_other_member")]
    #[test_case(all_but(&["pkg.target"]), "pkg.target", Some("Thing"), false ; "all_skips_excluded_module_members")]
    #[test_case(all_but(&["pkg.target.Thing"]), "pkg.target", Some("Thing"), true ; "all_member_exclude_keeps_module")]
    #[test_case(only(&["foo"], &[]), "foo.bar", None, true ; "package_entry")]
    #[test_case(only(&["foo"], &[]), "foobar", None, false ; "prefix_that_is_no_package")]
    #[test_case(only(&["foo"], &["foo.bar"]), "foo.bar", None, false ; "excluded_submodule")]
    #[test_case(only(&["foo.bar"], &["foo.bar"]), "foo", Some("bar"), false ; "excluded_member")]
    fn bans_lazy_matches_tid254(ban_lazy: ImportSelector, module: &str, member: Option<&str>, banned: bool) {
        let mut settings = ruff_workspace::Settings::default();
        settings.linter.flake8_tidy_imports.ban_lazy = ban_lazy;
        assert_eq!(FromRuff::of(&settings, Path::new("module.py"), None).bans_lazy(module, member), banned);
    }
}
