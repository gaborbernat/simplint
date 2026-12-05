use std::fs;
use std::path::{Path, PathBuf};

use test_case::test_case;

use super::fixtures::{REGISTRATION, SELECTOR_LIB, SIX, SIX_MAIN, SUBCLASS, installed_project};
use super::{
    AT_MAIN, LAZY_MAIN, LAZY_PYPROJECT, deferred, deferred_target, lazy_reports, printed_lazy_reports, side_effects,
    side_effects_of, uncertain_target,
};
use crate::common;

// A package whose modules change shared state in each way SMP318 tells apart, with one effect marked `# noqa`.
const EFFECTS_FIXTURE: &[(&str, &str)] = &[
    ("pkg/__init__.py", ""),
    (
        "pkg/main.py",
        "__lazy_modules__ = [\"pkg.plugin\"]\n\nlazy import json\nlazy import pkg.safe\nlazy import pkg.plugin\n\
         lazy from pkg import wrapper\nlazy from . import plugin\nlazy import pkg.plugin  # noqa: SMP318\n\
         import pkg.plugin\nlazy import missing_module\nlazy import pkg.version\nlazy import pkg.plugins.loader\n\
         lazy import pkg.handlers\nlazy import pkg.subclassed\nlazy import pkg.selfreplace\nlazy import pkg.compat\n\
         lazy import pkg.timeout\nlazy import pkg.vendored\n\ntry:\n    import pkg.plugin\nexcept ImportError:\n    \
         pass\n",
    ),
    ("pkg/safe.py", "FLAG = False\n"),
    ("pkg/plugin.py", "from pkg import safe\n\nsafe.FLAG = True\n"),
    ("pkg/wrapper.py", "import pkg.plugin\n\nVALUE = pkg.plugin\n"),
    (
        "pkg/version.py",
        "from importlib import resources\n\nVERSION = resources.files(\"pkg\").joinpath(\"V\").read_text()\n",
    ),
    ("pkg/plugins/__init__.py", "import pkg.safe\n\n\npkg.safe.FLAG = True\n\nlazy from . import hooks\n"),
    ("pkg/plugins/loader.py", "VALUE = 1\n"),
    ("pkg/plugins/hooks.py", "import atexit\n\natexit.register(print)\n"),
    (
        "pkg/registry.py",
        "def register(f):\n    return f\n\n\nclass Plugin:\n    def __init_subclass__(cls):\n        pass\n",
    ),
    ("pkg/handlers.py", "from pkg.registry import register\n\n\n@register\ndef handle():\n    pass\n"),
    ("pkg/subclassed.py", "from pkg.registry import Plugin\n\n\nclass Mine(Plugin):\n    pass\n"),
    (
        "pkg/selfreplace.py",
        "import sys\nimport types\n\nmodule = types.ModuleType(\"x\")\nsys.modules[module.__name__] = module\n",
    ),
    ("pkg/compat.py", "import sys\n\nsys.modules[__name__ + \".compat\"] = sys.modules[__name__]\n"),
    ("pkg/timeout.py", "import socket\n\nsocket.setdefaulttimeout(5)\n"),
    ("pkg/vendored.py", "import os\nimport sys\n\nsys.path.insert(0, os.path.dirname(__file__))\n"),
];

// A stub beside a module leaves its source the module's file, whose load and functions run.
#[test]
fn side_effect_lazy_import_reads_the_source_beside_a_stub() {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/target.py", "import atexit\n\natexit.register(print)\n"),
        ("pkg/target.pyi", ""),
    ];
    assert_eq!(side_effects_of(&files), [deferred_target("`pkg/target.py:3` process-call: calls `atexit.register`")]);
}

#[test]
fn uncertain_lazy_import_reads_the_source_beside_a_stub() {
    let files = [
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/helper.py", "STATE = []\n\n\ndef install():\n    STATE.append(1)\n"),
        ("pkg/helper.pyi", "def install() -> None: ...\n"),
        ("pkg/target.py", "from pkg.helper import install\n\ninstall()\n"),
    ];
    let root = common::project(&files);
    assert_eq!(
        printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]),
        [uncertain_target(
            "`pkg.helper.install` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`) \
             `ignore:pkg.helper.install:unsafe-function-call:pkg.target`"
        )]
    );
}

#[test]
fn side_effect_lazy_import_effects_fixture_unsafe() {
    let plugin = "`pkg/plugin.py:3` imported-module-assignment: sets `pkg.safe.FLAG`";
    assert_eq!(
        side_effects_of(EFFECTS_FIXTURE),
        [
            deferred("pkg/main.py:5:13-5:23", "pkg.plugin", plugin),
            deferred("pkg/main.py:6:22-6:29", "pkg.wrapper", plugin),
            deferred("pkg/main.py:7:20-7:26", "pkg.plugin", plugin),
            deferred("pkg/main.py:9:8-9:18", "pkg.plugin", plugin),
            deferred(
                "pkg/main.py:12:13-12:31",
                "pkg.plugins",
                "`pkg/plugins/__init__.py:4` imported-module-assignment: sets `pkg.safe.FLAG`",
            ),
            deferred(
                "pkg/main.py:16:13-16:23",
                "pkg.compat",
                "`pkg/compat.py:3` sys-modules-access: uses `sys.modules`"
            ),
            deferred(
                "pkg/main.py:17:13-17:24",
                "pkg.timeout",
                "`pkg/timeout.py:3` process-call: calls `socket.setdefaulttimeout`",
            ),
            deferred(
                "pkg/main.py:18:13-18:25",
                "pkg.vendored",
                "`pkg/vendored.py:4` process-call: calls `sys.path.insert`",
            ),
            deferred(
                "pkg/plugins/__init__.py:6:20-6:25",
                "pkg.plugins.hooks",
                "`pkg/plugins/hooks.py:3` process-call: calls `atexit.register`",
            ),
        ]
    );
}

#[test]
fn side_effect_lazy_import_effects_fixture_src_layout() {
    let files = [
        ("src/app/__init__.py", ""),
        ("src/app/main.py", "lazy import app.plugin\n"),
        ("src/app/plugin.py", "import atexit\n\natexit.register(print)\n"),
    ];
    assert_eq!(
        side_effects_of(&files),
        [deferred(
            "src/app/main.py:1:13-1:23",
            "app.plugin",
            "`src/app/plugin.py:3` process-call: calls `atexit.register`"
        )]
    );
}

// What the module imports eagerly loads with it, so the lazy import defers its changes too, unless the importer's own
// load loads that module anyway.
#[test_case(
    "lazy import pkg.target\n", "import pkg.writer\n",
    AT_MAIN, "`pkg/writer.py:3` process-call: calls `atexit.register`"
    ; "effects_of_what_it_imports"
)]
#[test_case(
    "import pkg.writer\n\nlazy import pkg.target\n", "import atexit\n\nimport pkg.writer\n\natexit.register(len)\n",
    "pkg/main.py:3:13-3:23", "`pkg/target.py:5` process-call: calls `atexit.register`"
    ; "own_effects_beside_what_the_importer_loads"
)]
fn side_effect_lazy_import_reports_effects_of_what_it_imports(main: &str, target: &str, at: &str, effects: &str) {
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/main.py", main),
        ("pkg/target.py", target),
        ("pkg/writer.py", "import atexit\n\natexit.register(print)\n"),
    ];
    assert_eq!(side_effects_of(&files), [deferred(at, "pkg.target", effects)]);
}

const WRITES: &str = "`pkg/writer.py:3` process-call: calls `atexit.register`";

// An import `__lazy_modules__` names waits as a `lazy` one does, so the importer's own load does not load the module.
#[test]
fn side_effect_lazy_import_reports_what_it_imports_that_the_importer_defers_too() {
    let files = [
        ("pkg/__init__.py", ""),
        (
            "pkg/main.py",
            "__lazy_modules__ = [\"pkg.target\", \"pkg.writer\"]\n\nimport pkg.writer\nimport pkg.target\n",
        ),
        ("pkg/target.py", "import pkg.writer\n"),
        ("pkg/writer.py", "import atexit\n\natexit.register(print)\n"),
    ];
    assert_eq!(
        side_effects_of(&files),
        [
            deferred("pkg/main.py:3:8-3:18", "pkg.writer", WRITES),
            deferred("pkg/main.py:4:8-4:18", "pkg.target", WRITES)
        ]
    );
}

// The package loads `pkg.writer` before the importer runs, which leaves it out of what the target's import defers, but
// a lazy import of `pkg.writer` itself still reports its own change.
#[test]
fn side_effect_lazy_import_reports_the_own_effects_of_a_module_the_importer_loads() {
    let files = [
        ("pkg/__init__.py", "import pkg.writer\n"),
        ("pkg/main.py", "lazy import pkg.target\nlazy import pkg.writer\n"),
        ("pkg/target.py", "import atexit\n\nimport pkg.writer\n\natexit.register(len)\n"),
        ("pkg/writer.py", "import atexit\n\natexit.register(print)\n"),
    ];
    let own = "`pkg/target.py:5` process-call: calls `atexit.register`";
    assert_eq!(
        side_effects_of(&files),
        [deferred_target(own), deferred("pkg/main.py:2:13-2:23", "pkg.writer", WRITES)]
    );
}

// The package that holds the target loads `pkg.writer` before the target runs, so the change is blamed on the package.
#[test]
fn side_effect_lazy_import_blames_the_package_for_what_it_loads() {
    let files = [
        ("pkg/__init__.py", ""),
        ("main.py", "lazy import pkg.sub.target\n"),
        ("pkg/sub/__init__.py", "import pkg.writer\n"),
        ("pkg/sub/target.py", "import pkg.writer\n"),
        ("pkg/writer.py", "import atexit\n\natexit.register(print)\n"),
    ];
    assert_eq!(side_effects_of(&files), [deferred("main.py:1:13-1:27", "pkg.sub", WRITES)]);
}

// An excluded module still runs when imported, so the run reads it, though it lints only what the excludes leave.
#[test_case(
    "pkg/target.py",
    &[LAZY_MAIN, ("pkg/target.py", "import atexit\n\natexit.register(print)\n")],
    &deferred_target("`pkg/target.py:3` process-call: calls `atexit.register`") ;
    "module"
)]
#[test_case(
    "pkg/target.pyi",
    &[
        LAZY_MAIN,
        ("pkg/target.py", "globals().update(make=lambda: 1)\n"),
        ("pkg/target.pyi", "def make() -> int: ...\n"),
    ],
    &deferred_target("`pkg/target.pyi:1` names-only-in-stub: declares public names the module never binds") ;
    "stub"
)]
#[test_case(
    "tools",
    &[
        ("pkg/main.py", "lazy import tools.target\n"),
        ("tools/__init__.py", ""),
        ("tools/target.py", "import atexit\n\natexit.register(print)\n"),
    ],
    &deferred("pkg/main.py:1:13-1:25", "tools.target", "`tools/target.py:3` process-call: calls `atexit.register`") ;
    "package"
)]
fn side_effect_lazy_import_reads_an_excluded_module(excluded: &str, files: &[(&str, &str)], expected: &str) {
    let pyproject = format!("{LAZY_PYPROJECT}\n[tool.ruff]\nextend-exclude = [\"{excluded}\"]\n");
    let root = common::project(&[&[("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", "")], files].concat());
    assert_eq!(side_effects(root.path(), &["--no-cache"]), [expected]);
}

// A run on one file reads the modules its lazy imports reach, not the file that walks `__subclasses__()`, so only a run
// that holds that file reports the registration.
#[test]
fn side_effect_lazy_import_registration_needs_the_walking_file() {
    let files = [("pyproject.toml", LAZY_PYPROJECT), ("pkg/__init__.py", ""), LAZY_MAIN];
    let root = common::project(&[&files[..], &[SELECTOR_LIB], REGISTRATION].concat());
    assert_eq!(
        (side_effects(root.path(), &["--no-cache", "pkg/main.py"]), side_effects(root.path(), &["--no-cache"]).len()),
        (vec![], 1)
    );
}

#[test]
fn side_effect_lazy_import_skips_the_package_of_the_importer() {
    let files = [
        ("pkg/__init__.py", "import atexit\n\natexit.register(print)\n"),
        ("pkg/sub/__init__.py", "import random\n\nrandom.seed(1)\n"),
        ("pkg/sub/main.py", "lazy import pkg.sub.leaf\n"),
        ("pkg/sub/leaf.py", "VALUE = 1\n"),
    ];
    assert_eq!(side_effects_of(&files), Vec::<String>::new());
}

#[test]
fn side_effect_lazy_import_reports_each_loaded_module() {
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "lazy import pkg.sub.leaf\nlazy from pkg.sub import leaf, other\n"),
        ("pkg/sub/__init__.py", "import random\n\nrandom.seed(1)\n"),
        ("pkg/sub/leaf.py", "import atexit\n\natexit.register(print)\n"),
        ("pkg/sub/other.py", "import os\n\nos.chdir(\"/\")\n"),
    ];
    let leaf = "`pkg/sub/leaf.py:3` process-call: calls `atexit.register`";
    let sub = "`pkg/sub/__init__.py:3` process-call: calls `random.seed`";
    assert_eq!(
        side_effects_of(&files),
        [
            deferred("pkg/main.py:1:13-1:25", "pkg.sub.leaf", leaf),
            deferred("pkg/main.py:1:13-1:25", "pkg.sub", sub),
            deferred("pkg/main.py:2:26-2:30", "pkg.sub.leaf", leaf),
            deferred("pkg/main.py:2:26-2:30", "pkg.sub", sub),
            deferred("pkg/main.py:2:32-2:37", "pkg.sub.other", "`pkg/sub/other.py:3` process-call: calls `os.chdir`"),
        ]
    );
}

// A run without a lazy import collects no load effects, so the cache must notice the first one added, keep it on a
// warm run, and drop it once the last one goes.
#[test]
fn side_effect_lazy_import_follows_lazy_imports_through_the_cache() {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/plugin.py", "import os\n\nos.environ[\"PLUGIN\"] = \"1\"\n"),
        ("pkg/main.py", "import pkg.plugin\n"),
    ]);
    let main = root.path().join("pkg/main.py");
    let mut runs = vec![lazy_reports(root.path(), "SMP318,SMP319", &[]).len()];
    std::fs::write(&main, "lazy import pkg.plugin\n").expect("write main");
    runs.push(lazy_reports(root.path(), "SMP318,SMP319", &[]).len());
    runs.push(lazy_reports(root.path(), "SMP318,SMP319", &[]).len());
    std::fs::write(&main, "import pkg.plugin  # eager\n").expect("write main");
    runs.push(lazy_reports(root.path(), "SMP318,SMP319", &[]).len());
    assert_eq!(runs, [0, 1, 1, 0]);
}

#[test_case(
    &[("pkg/loader.py", "from pkg.registry import Plugin\n\n\ndef load():\n    return Plugin.__subclasses__()\n")],
    SUBCLASS,
    "subclasses `pkg.registry.Plugin`, whose `__subclasses__()` `pkg.loader` calls"
    ; "walked_by_another_module"
)]
#[test_case(
    &[
        ("pkg/registry.py", "class Plugin:\n    @classmethod\n    def every(cls):\n        return cls.__subclasses__()\n"),
        ("pkg/__init__.py", "from pkg.registry import Plugin\n"),
    ],
    "from pkg import Plugin\n\n\nclass Mine(Plugin):\n    pass\n",
    "subclasses `pkg.registry.Plugin`, whose `__subclasses__()` `pkg.registry` calls"
    ; "walked_by_its_class_through_a_reexport"
)]
fn side_effect_lazy_import_reports_registration(extra: &[(&str, &str)], target: &str, detail: &str) {
    let files = [
        &[
            ("pkg/__init__.py", ""),
            LAZY_MAIN,
            ("pkg/registry.py", "class Plugin:\n    pass\n"),
            ("pkg/target.py", target),
        ][..],
        extra,
    ]
    .concat();
    let effect = format!("`pkg/target.py:4` subclass-registration: {detail}");
    assert_eq!(side_effects_of(&files), [deferred_target(&effect)]);
}

// The middle class registers too, as the target's load loads its module.
#[test]
fn side_effect_lazy_import_reports_registration_walked_on_a_grandparent() {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/registry.py", "class Plugin:\n    pass\n"),
        ("pkg/loader.py", "from pkg.registry import Plugin\n\n\ndef load():\n    return Plugin.__subclasses__()\n"),
        ("pkg/middle.py", "from pkg.registry import Plugin\n\n\nclass Middle(Plugin):\n    pass\n"),
        ("pkg/target.py", "from pkg.middle import Middle\n\n\nclass Mine(Middle):\n    pass\n"),
    ];
    let detail = "subclass-registration: subclasses `pkg.registry.Plugin`, whose `__subclasses__()` `pkg.loader` calls";
    let effects = format!("`pkg/target.py:4` {detail}; `pkg/middle.py:4` {detail}");
    assert_eq!(side_effects_of(&files), [deferred_target(&effects)]);
}

// numpy's scalar types live in C and only `numpy/__init__.pyi` declares them, as `float64` below `floating`.
#[test]
fn side_effect_lazy_import_reports_registration_through_stub_declared_classes() {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/native.py", ""),
        (
            "pkg/native.pyi",
            "from typing import Generic, TypeVar\n\nT = TypeVar(\"T\")\n\nclass Floating(Generic[T]): ...\n\n\
             class Float64(Floating[int], float): ...\n",
        ),
        ("pkg/loader.py", "import pkg.native\n\n\ndef load():\n    return pkg.native.Floating.__subclasses__()\n"),
        (
            "pkg/target.py",
            "import pkg.native\n\n\nclass A:\n    pass\n\n\nclass B(A, pkg.native.Float64):\n    pass\n\n\n\
             class C(B):\n    pass\n\n\nclass D(C, B):\n    pass\n",
        ),
    ];
    let effect = |line: u32| {
        format!(
            "`pkg/target.py:{line}` subclass-registration: subclasses `pkg.native.Floating`, whose `__subclasses__()` `pkg.loader` calls"
        )
    };
    assert_eq!(
        side_effects_of(&files),
        [deferred_target(
            &[
                effect(8),
                effect(12),
                effect(16),
                "`pkg/native.pyi:3` names-only-in-stub: declares public names the module never binds".to_owned()
            ]
            .join("; ")
        )]
    );
}

#[test_case(
    "class Plugin:\n    @classmethod\n    def every(cls):\n        return cls.__subclasses__()\n",
    SUBCLASS
    ; "walker_imported_by_the_subclass"
)]
#[test_case(
    "class Plugin:\n    pass\n",
    "class Base:\n    pass\n\n\nclass Mine(Base):\n    pass\n\n\ndef every():\n    return Base.__subclasses__()\n"
    ; "walked_by_the_defining_module"
)]
#[test_case(
    "class Plugin:\n    @staticmethod\n    def every(other):\n        return other.__subclasses__()\n\n\ndef helper(cls):\n    return cls.__subclasses__()\n",
    "from pkg import Plugin\n\n\nclass Mine(Plugin):\n    pass\n"
    ; "receiver_not_the_class"
)]
#[test_case(
    "import missing\n\n\nclass Plugin:\n    pass\n\n\ndef every():\n    return missing.Plugin.__subclasses__()\n",
    "from pkg import Plugin\n\n\nclass Mine(Plugin):\n    pass\n"
    ; "walked_class_of_an_unresolved_module"
)]
fn side_effect_lazy_import_leaves_registration(registry: &str, target: &str) {
    let files = [
        ("pkg/__init__.py", "from pkg.registry import Plugin\n"),
        LAZY_MAIN,
        ("pkg/registry.py", registry),
        ("pkg/target.py", target),
    ];
    assert_eq!(side_effects_of(&files), Vec::<String>::new());
}

#[test]
fn side_effect_lazy_import_reports_names_only_in_the_stub() {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/target.py", "globals().update(make=lambda: 1)\n"),
        ("pkg/target.pyi", "_PRIVATE: int\n\n\ndef make() -> int: ...\n"),
    ];
    assert_eq!(
        side_effects_of(&files),
        [deferred_target("`pkg/target.pyi:4` names-only-in-stub: declares public names the module never binds")]
    );
}

#[test_case("def make():\n    return 1\n" ; "bound")]
#[test_case("def build():\n    global make\n    make = 1\n" ; "bound_through_global")]
#[test_case("from ....... import make\n" ; "bound_through_an_unresolved_import")]
#[test_case("from json import *\n" ; "star_import")]
#[test_case("def __getattr__(name):\n    return name\n" ; "module_getattr")]
fn side_effect_lazy_import_leaves_stub_names(source: &str) {
    let files =
        [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/target.py", source), ("pkg/target.pyi", "def make() -> int: ...\n")];
    assert_eq!(side_effects_of(&files), Vec::<String>::new());
}

#[test]
fn side_effect_lazy_import_follows_an_edited_target_through_the_cache() {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/target.py", "import atexit\n\natexit.register(print)\n"),
    ]);
    let first = side_effects(root.path(), &[]);
    let repeated = side_effects(root.path(), &[]);
    fs::write(root.path().join("pkg/target.py"), "import atexit\n\n\natexit.register(print)\n").expect("edit");
    let edited = side_effects(root.path(), &[]);
    let effect = |line: u32| deferred_target(&format!("`pkg/target.py:{line}` process-call: calls `atexit.register`"));
    assert_eq!((first, repeated, edited), (vec![effect(3)], vec![effect(3)], vec![effect(4)]));
}

// How a report names an installed file, relative to the project.
fn installed_at(file: &str, line: u32) -> String {
    format!("{}/{file}:{line}", common::site_packages(Path::new(".venv")).display()).replace('\\', "/")
}

fn six_effect(line: u32) -> String {
    deferred(
        "pkg/main.py:1:13-1:16",
        "six",
        &format!("`{}` sys-modules-access: uses `sys.modules`", installed_at("six.py", line)),
    )
}

#[test]
fn side_effect_lazy_import_effects_fixture_third_party() {
    let root = installed_project("", SIX_MAIN, &[("six.py", SIX)]);
    assert_eq!(side_effects(root.path(), &["--no-cache"]), [six_effect(3)]);
}

#[test]
fn side_effect_lazy_import_effects_fixture_third_party_package() {
    let installed =
        [("extlib/__init__.py", "import atexit\n\natexit.register(print)\n"), ("extlib/client.py", "VALUE = 1\n")];
    let root =
        installed_project("", &[("pkg/__init__.py", ""), ("pkg/main.py", "lazy import extlib.client\n")], &installed);
    let effect = format!("`{}` process-call: calls `atexit.register`", installed_at("extlib/__init__.py", 3));
    assert_eq!(side_effects(root.path(), &["--no-cache"]), [deferred("pkg/main.py:1:13-1:26", "extlib", &effect)]);
}

#[test]
fn side_effect_lazy_import_reports_an_installed_modules_cache_it_cannot_write() {
    let root = installed_project("", &[SIX_MAIN, &[("blocked", "")]].concat(), &[("six.py", SIX)]);
    let (_, _, stderr) = common::simplint(root.path(), &["check", "--select", "SMP318", "--cache-dir", "blocked"]);
    assert!(stderr.contains("Failed to write the installed modules cache"), "{stderr}");
}

// A report names a file relative to the working directory when it lies below it, and by its absolute path otherwise.
#[test_case(
    |root, _| root.join(".venv/src"), |_| ".venv/src/edit.py".to_owned()
    ; "source_in_the_project"
)]
#[test_case(
    |_, outside| common::canonical(outside), |source| source.join("edit.py").display().to_string()
    ; "source_outside_the_project"
)]
fn side_effect_lazy_import_reads_an_editable_install(placed: fn(&Path, &Path) -> PathBuf, named: fn(&Path) -> String) {
    let root =
        common::project(&[("pyproject.toml", LAZY_PYPROJECT), SIX_MAIN[0], ("pkg/main.py", "lazy import edit\n")]);
    let outside = tempfile::TempDir::new().expect("temporary directory");
    let source = placed(root.path(), outside.path());
    common::write_files(&source, &[("edit.py", "import atexit\n\natexit.register(print)\n")]);
    common::python_environment(&root.path().join(".venv"), &[("_edit.pth", &format!("{}\n", source.display()))]);
    let named = named(&source).replace('\\', "/");
    assert_eq!(
        side_effects(root.path(), &["--no-cache"]),
        [deferred("pkg/main.py:1:13-1:17", "edit", &format!("`{named}:3` process-call: calls `atexit.register`"))]
    );
}

#[test_case("", &[("pkg/main.py", "lazy import json\n")], &[("json.py", SIX)] ; "standard_library")]
#[test_case("", &[("pkg/main.py", "lazy import six\n"), ("six.py", "VALUE = 1\n")], &[("six.py", SIX)] ; "project_module_shadows")]
#[test_case("[tool.simplint.imports]\npython = false\n", SIX_MAIN, &[("six.py", SIX)] ; "python_off")]
#[test_case("", SIX_MAIN, &[("six.py", "def (\n")] ; "unparsable")]
#[test_case(
    "[tool.ruff]\nextend-exclude = [\"extra\"]\n",
    &[
        ("pkg/main.py", "lazy import json\n"),
        ("tools/__init__.py", ""),
        ("tools/user.pyi", "lazy import extra.target\n"),
        ("extra/__init__.py", ""),
        ("extra/target.py", "import atexit\n\natexit.register(print)\n"),
    ],
    &[]
    ; "unlinted_importer"
)]
#[test_case(
    "",
    &[("pkg/main.py", "lazy import space.module\n")],
    &[("space/module.py", "VALUE = 1\n")]
    ; "namespace_package"
)]
fn side_effect_lazy_import_leaves_installed(settings: &str, files: &[(&str, &str)], installed: &[(&str, &str)]) {
    let root = installed_project(settings, &[&[("pkg/__init__.py", "")], files].concat(), installed);
    assert_eq!(side_effects(root.path(), &[]), Vec::<String>::new());
}

#[test]
fn side_effect_lazy_import_follows_an_installed_module_through_the_cache() {
    let root = installed_project("[tool.simplint.imports]\npython = \".venv\"\n", SIX_MAIN, &[]);
    let missing = side_effects(root.path(), &[]);
    let six = common::site_packages(&root.path().join(".venv")).join("six.py");
    fs::write(&six, SIX).expect("install");
    let installed = side_effects(root.path(), &[]);
    let repeated = side_effects(root.path(), &[]);
    fs::write(&six, format!("\n{SIX}")).expect("upgrade");
    let upgraded = side_effects(root.path(), &[]);
    assert_eq!(
        (missing, installed, repeated, upgraded),
        (vec![], vec![six_effect(3)], vec![six_effect(3)], vec![six_effect(4)])
    );
}

// Installing a package rebuilds the index only for a project with a lazy import of a module outside the run.
#[test_case("import six\n", false ; "no_lazy_import")]
#[test_case("lazy import json\n", false ; "lazy_import_of_the_standard_library")]
#[test_case("lazy import six\n", true ; "lazy_import_of_an_installed_module")]
fn side_effect_lazy_import_rebuilds_after_an_install_only_for_a_lazy_import(main: &str, rebuilt: bool) {
    let root = installed_project("", &[SIX_MAIN[0], ("pkg/main.py", main)], &[("six.py", SIX)]);
    let indexed = || common::simplint(root.path(), &["check", "--select", "SMP318", "-v"]).2.contains("Indexed ");
    let (cold, warm) = (indexed(), indexed());
    common::write_files(&common::site_packages(&root.path().join(".venv")), &[("idna.py", "")]);
    assert_eq!((cold, warm, indexed()), (true, false, rebuilt));
}

// A run without an environment still depends on one: a lazy import of a module outside the run may find it later.
#[test]
fn side_effect_lazy_import_reads_an_environment_activated_after_a_run() {
    let root = common::project(&[&[("pyproject.toml", LAZY_PYPROJECT)], SIX_MAIN].concat());
    let elsewhere = tempfile::TempDir::new().expect("temporary directory");
    let environment = common::python_environment(&elsewhere.path().join("venv"), &[("six.py", SIX)]);
    let reported = |variables: &[(&str, &str)]| {
        let stdout = common::simplint_with(root.path(), &["check", "--select", "SMP318"], "", variables).1;
        stdout.contains("`six` changes shared state")
    };
    let before = (reported(&[]), reported(&[]));
    let activated = reported(&[("VIRTUAL_ENV", &environment.display().to_string())]);
    assert_eq!((before, activated), ((false, false), true));
}

// The cold run stores its results under the installed modules it read, so the next run finds them without an index.
#[test_case(SIX_MAIN, true ; "installed_module_read")]
#[test_case(&[("pkg/__init__.py", ""), ("pkg/main.py", "lazy import json\n")], false ; "none_read")]
fn side_effect_lazy_import_warm_run_builds_no_index(files: &[(&str, &str)], reported: bool) {
    let root = installed_project("", files, &[("six.py", SIX)]);
    let run = || {
        let (_, stdout, stderr) = common::simplint(root.path(), &["check", "--select", "SMP318", "-v"]);
        (stdout.contains("`six` changes shared state"), stderr.contains("Indexed "))
    };
    assert_eq!((run(), run()), ((reported, true), (reported, false)));
}

// A directory with settings of its own reads the environment those name, not the one of the project around it.
#[test_case("\"../other\"", 2 ; "its_own")]
#[test_case("false", 1 ; "none")]
fn side_effect_lazy_import_reads_the_environment_of_each_settings_root(python: &str, reports: usize) {
    let settings = format!("[tool.simplint.imports]\npython = {python}\n");
    let root = installed_project(
        "",
        &[
            ("pkg/__init__.py", ""),
            ("pkg/main.py", "lazy import six\n"),
            ("tools/pyproject.toml", settings.as_str()),
            ("tools/run.py", "lazy import six\n"),
        ],
        &[("six.py", SIX)],
    );
    common::python_environment(&root.path().join("other"), &[("six.py", &format!("\n{SIX}"))]);
    let other = format!("{}/six.py:4", common::site_packages(Path::new("other")).display()).replace('\\', "/");
    let tools = deferred("tools/run.py:1:13-1:16", "six", &format!("`{other}` sys-modules-access: uses `sys.modules`"));
    assert_eq!(side_effects(root.path(), &["--no-cache"]), [six_effect(3), tools][..reports]);
}

// The project changed, so the run builds its index again, but the installed module did not, so it is not read.
#[cfg(unix)]
#[test]
fn side_effect_lazy_import_warm_run_reads_no_installed_source() {
    let root = installed_project("", SIX_MAIN, &[("six.py", SIX)]);
    let cold = side_effects(root.path(), &[]);
    fs::write(root.path().join("pkg/main.py"), "lazy import six\n\n").expect("edit");
    common::set_mode(&common::site_packages(&root.path().join(".venv")).join("six.py"), 0o000);
    let warm = side_effects(root.path(), &[]);
    assert_eq!((cold, warm), (vec![six_effect(3)], vec![six_effect(3)]));
}
