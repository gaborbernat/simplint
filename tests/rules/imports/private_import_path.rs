use test_case::test_case;

use crate::common;

#[test_case("from ._api import API\n", 0 ; "direct_private_sibling")]
#[test_case("from . import _api\n", 1 ; "direct_private_module_object")]
#[test_case("from .public import _helper\n", 1 ; "private_symbol_from_public_module")]
#[test_case("from .public.deep import API\n", 0 ; "deep_public_path")]
#[test_case("from package import API\n", 0 ; "public_import")]
#[test_case("from package import __version__\n", 0 ; "dunder_import")]
#[test_case("from os import _exit\n", 0 ; "public_underscore_name")]
#[test_case("from ._api import _\n", 0 ; "gettext_alias")]
#[test_case("from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from _typeshed import StrPath\n", 0 ; "typeshed_types")]
#[test_case("from ._api import helper\nVALUE = helper\n", 0 ; "public_name_from_private_module")]
#[test_case("from ._api import helper as _helper\nVALUE = _helper\n", 1 ; "private_binding_from_private_child")]
#[test_case("from .public import helper as _helper\nVALUE = _helper\n", 1 ; "private_binding_from_public_sibling")]
#[test_case("from package import helper as _helper\nVALUE = _helper\n", 1 ; "private_binding_from_project_package")]
#[test_case("from external import helper as _helper\nVALUE = _helper\n", 1 ; "third_party_private_binding")]
#[test_case("from ._api import _helper\nVALUE = _helper\n", 1 ; "direct_private_symbol_from_private_module")]
#[test_case("from ._api import _helper as helper\nVALUE = helper\n", 1 ; "aliased_direct_private_symbol")]
#[test_case("from ._api import API, _helper\nVALUE = _helper\n", 1 ; "mixed_public_private_symbols")]
#[test_case("from ._api._helpers import API\n", 1 ; "two_private_modules")]
#[test_case("from ._api._helpers import _helper\n", 1 ; "deep_private_symbol")]
#[test_case("from ._api.helpers import API\n", 1 ; "private_module_below_sibling")]
#[test_case("from ._api.helpers import _helper\n", 1 ; "private_symbol_below_sibling")]
#[test_case("from .._api import API\n", 1 ; "private_parent_module")]
#[test_case("from .._api import _helper\n", 1 ; "private_parent_symbol")]
#[test_case("from .. import _api\n", 1 ; "private_parent_member")]
#[test_case("from package._api import API, Other\n", 1 ; "absolute_private_module_names")]
#[test_case("from package._api import _helper\n", 1 ; "absolute_private_module_and_name")]
#[test_case("from package._api.helpers import API\n", 1 ; "absolute_private_parent_module")]
#[test_case("from package import _api\n", 1 ; "absolute_private_member")]
#[test_case("import package._api\n", 1 ; "absolute_private_import")]
#[test_case("import package._api as api\nprint(api.make())\n", 1 ; "aliased_private_module")]
#[test_case("def load():\n    from .._api import API\n    return API\n", 1 ; "function_import")]
#[test_case("def load():\n    from ._api import _helper\n    return _helper\n", 1 ; "function_direct_private_symbol")]
fn private_import_path(source: &str, expected: usize) {
    let root = common::project(&[("package/__init__.py", ""), ("package/module.py", source)]);
    common::assert_report_count(root.path(), "SMP310", expected);
}

#[test_case("import package.public as _helper\nVALUE = _helper\n", 1 ; "private_binding_of_project_module")]
#[test_case("import package as _helper\nVALUE = _helper\n", 1 ; "private_binding_of_project_package")]
#[test_case("import external as _helper\nVALUE = _helper\n", 1 ; "third_party_private_module_binding")]
#[test_case("import package.public as public\nVALUE = public\n", 0 ; "public_binding_of_project_module")]
fn private_import_path_module_alias(source: &str, expected: usize) {
    let root =
        common::project(&[("package/__init__.py", ""), ("package/public.py", ""), ("package/module.py", source)]);
    common::assert_report_count(root.path(), "SMP310", expected);
}

#[test_case("package/public.pyi", "package/module.py", "package/__init__.py" ; "stub_module")]
#[test_case("package/public/__init__.py", "package/module.py", "package/__init__.py" ; "package")]
#[test_case("package/public/__init__.pyi", "package/module.py", "package/__init__.py" ; "stub_package")]
#[test_case("src/package/public.py", "src/package/module.py", "src/package/__init__.py" ; "src_module")]
#[test_case("src/package/public.pyi", "src/package/module.py", "src/package/__init__.py" ; "src_stub_module")]
#[test_case("src/package/public/__init__.py", "src/package/module.py", "src/package/__init__.py" ; "src_package")]
#[test_case("src/package/public/__init__.pyi", "src/package/module.py", "src/package/__init__.py" ; "src_stub_package")]
fn private_import_path_project_module_alias(target: &str, consumer: &str, package: &str) {
    let root = common::project(&[(package, ""), (target, ""), (consumer, "import package.public as helper\n")]);
    common::assert_report_count(root.path(), "SMP310", 0);
}

#[test_case("from ._api import _helper\nVALUE = _helper\n", 1 ; "nested_direct_child")]
#[test_case("from .._api import _helper\n", 1 ; "nested_parent_relative")]
#[test_case("from ._api._helpers import _helper\n", 1 ; "nested_deep_private_path")]
#[test_case("from package.sub._api import _helper\n", 1 ; "nested_absolute_private_path")]
#[test_case("from . import _api\n", 1 ; "nested_module_object")]
fn private_import_path_nested(source: &str, expected: usize) {
    let root = common::project(&[
        ("package/__init__.py", ""),
        ("package/_api.py", "_helper = object()\n"),
        ("package/sub/__init__.py", ""),
        ("package/sub/_api.py", "_helper = object()\n"),
        ("package/sub/consumer.py", source),
    ]);
    common::assert_report_count(root.path(), "SMP310", expected);
}

// A hint that quotes an import should match a line in the corrected source, and the corrected files should pass SMP310.
fn hinted_imports(message: &str) -> Vec<&str> {
    message
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|item| item.starts_with("from ") || item.starts_with("lazy from ") || item.starts_with("import "))
        .collect()
}

#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_internal/_helpers.py", "API = 1\n"),
        ("package/consumer.py", "from ._internal._helpers import API\n\nVALUE = API\n"),
    ],
    &[
        ("package/_internal/__init__.py", "from ._helpers import API\n"),
        ("package/consumer.py", "from ._internal import API\n\nVALUE = API\n"),
    ],
    "Private import `._internal._helpers`; re-export `API` in `_internal/__init__.py` and import it with `from ._internal import API`"
    ; "re_export_from_private_package"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_internal/_helpers.py", "API = 1\nmake = 2\n"),
        ("package/consumer.py", "from ._internal._helpers import API, make\n\nVALUE = API\n"),
    ],
    &[
        ("package/_internal/__init__.py", "from ._helpers import API, make\n"),
        ("package/consumer.py", "from ._internal import API, make\n\nVALUE = API\n"),
    ],
    "Private import `._internal._helpers`; re-export `API, make` in `_internal/__init__.py` and import them with \
     `from ._internal import API, make`"
    ; "re_export_of_several_names"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_internal.py", "_helper = 1\n"),
        ("package/consumer.py", "from ._internal import _helper\n\nVALUE = _helper\n"),
    ],
    &[
        ("package/_internal.py", "helper = 1\n"),
        ("package/consumer.py", "from ._internal import helper\n\nVALUE = helper\n"),
    ],
    "Private import `_helper`; rename it to a public name in `._internal` and import it under that name"
    ; "private_name_from_private_module"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api.py", "API = 1\n"),
        ("package/module.py", "from package._api import API\n\nVALUE = API\n"),
    ],
    &[
        ("package/_api.py", "API = 1\n"),
        ("package/module.py", "from ._api import API\n\nVALUE = API\n"),
    ],
    "Private import `package._api`; inside `package` import it with `from ._api import API`; elsewhere import it from a \
     public module that re-exports it"
    ; "absolute_private_module_inside_package"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api.py", "def _h() -> None: ...\n"),
        ("package/module.py", "from package._api import _h\n\n_h()\n"),
    ],
    &[
        ("package/_api.py", "def h() -> None: ...\n"),
        ("package/module.py", "from ._api import h\n\nh()\n"),
    ],
    "Private import `package._api`; rename `_h` to public names in `package._api`; inside `package` import it from \
     `._api`, elsewhere from a public module that re-exports it"
    ; "absolute_private_name_inside_package"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api/__init__.py", ""),
        ("package/_api/helpers.py", "def _h() -> None: ...\n"),
        ("package/module.py", "from package._api.helpers import _h\n\n_h()\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import h\n"),
        ("package/_api/__init__.py", "from .helpers import h\n"),
        ("package/_api/helpers.py", "def h() -> None: ...\n"),
        ("package/module.py", "from package import h\n\nh()\n"),
    ],
    "Private import `package._api.helpers`; rename `_h` to public names in `package._api.helpers`, and import it from a \
     public module that re-exports it"
    ; "absolute_private_name_below_sibling"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api/__init__.py", ""),
        ("package/_api/helpers.py", "API = 1\n"),
        ("package/module.py", "from package._api.helpers import API\n\nVALUE = API\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import API\n"),
        ("package/_api/__init__.py", "from .helpers import API\n"),
        ("package/module.py", "from package import API\n\nVALUE = API\n"),
    ],
    "Private import `package._api.helpers`; import it from a public module that re-exports it"
    ; "absolute_private_parent_module"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/sub/__init__.py", ""),
        ("package/_api.py", "API = 1\n"),
        ("package/sub/module.py", "from .._api import API\n\nVALUE = API\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import API\n"),
        ("package/sub/module.py", "from .. import API\n\nVALUE = API\n"),
    ],
    "Private import `.._api`; re-export `API` in the `__init__.py` of the package that holds it, and import it from there"
    ; "parent_relative_private_module"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/sub/__init__.py", ""),
        ("package/_api.py", "def _h() -> None: ...\n"),
        ("package/sub/module.py", "from .._api import _h\n\n_h()\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import h\n"),
        ("package/_api.py", "def h() -> None: ...\n"),
        ("package/sub/module.py", "from .. import h\n\nh()\n"),
    ],
    "Private import `.._api`; rename `_h` to public names in `.._api`, re-export it in the `__init__.py` of the package \
     that holds it, and import it from there"
    ; "parent_relative_private_name"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/_x.py", "def what() -> None: ...\n"),
        ("package/b.py", "from ._a._x import what\n\nwhat()\n"),
    ],
    &[
        ("package/_a/__init__.py", "from ._x import what\n"),
        ("package/b.py", "from ._a import what\n\nwhat()\n"),
    ],
    "Private import `._a._x`; re-export `what` in `_a/__init__.py` and import it with `from ._a import what`"
    ; "re_export_of_two_private_layers"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/b/__init__.py", ""),
        ("package/_a/b/_c.py", "def what() -> None: ...\n"),
        ("package/m3.py", "from ._a.b._c import what\n\nwhat()\n"),
    ],
    &[
        ("package/_a/__init__.py", "from .b import what\n"),
        ("package/_a/b/__init__.py", "from ._c import what\n"),
        ("package/m3.py", "from ._a import what\n\nwhat()\n"),
    ],
    "Private import `._a.b._c`; re-export `what` in every package along `._a.b._c`: `_a/b/__init__.py`, \
     `_a/__init__.py` and import it with `from ._a import what`"
    ; "re_export_through_every_package"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/_b.py", "def _c() -> None: ...\n"),
        ("package/b.py", "from ._a._b import _c\n\n_c()\n"),
    ],
    &[
        ("package/_a/__init__.py", "from ._b import c\n"),
        ("package/_a/_b.py", "def c() -> None: ...\n"),
        ("package/b.py", "from ._a import c\n\nc()\n"),
    ],
    "Private import `._a._b`; rename `_c` to public names in `._a._b`, re-export it in `_a/__init__.py` and import it from \
     `._a`"
    ; "rename_private_name_of_two_private_layers"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/_b.py", "def _c() -> None: ...\n"),
        ("package/b.py", "from ._a._b import _c as c\n\nc()\n"),
    ],
    &[
        ("package/_a/__init__.py", "from ._b import c\n"),
        ("package/_a/_b.py", "def c() -> None: ...\n"),
        ("package/b.py", "from ._a import c\n\nc()\n"),
    ],
    "Private import `._a._b`; rename `_c` to public names in `._a._b`, re-export it in `_a/__init__.py` and import it from \
     `._a`"
    ; "private_name_with_alias"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/_b.py", "def _c() -> None: ...\ndef _d() -> None: ...\n"),
        ("package/b.py", "from ._a._b import _c, _d\n\n_c()\n"),
    ],
    &[
        ("package/_a/__init__.py", "from ._b import c, d\n"),
        ("package/_a/_b.py", "def c() -> None: ...\ndef d() -> None: ...\n"),
        ("package/b.py", "from ._a import c, d\n\nc()\n"),
    ],
    "Private import `._a._b`; rename `_c, _d` to public names in `._a._b`, re-export them in `_a/__init__.py` and import \
     them from `._a`"
    ; "private_names_of_several"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/_x.py", "def what() -> None: ...\ndef _priv() -> None: ...\n"),
        ("package/m1.py", "from ._a._x import what, _priv\n\nwhat()\n_priv()\n"),
    ],
    &[
        ("package/_a/_x.py", "def what() -> None: ...\ndef priv() -> None: ...\n"),
        ("package/_a/__init__.py", "from ._x import what, priv\n"),
        ("package/m1.py", "from ._a import what, priv\n\nwhat()\npriv()\n"),
    ],
    "Private import `._a._x`; rename `_priv` to public names in `._a._x`, re-export them in `_a/__init__.py` and import \
     them from `._a`"
    ; "mixed_public_and_private_names"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/_x.py", "def what() -> None: ...\n"),
        ("package/b.py", "from ._a import _x\n\n_x.what()\n"),
    ],
    &[
        ("package/_a/__init__.py", "from ._x import what\n"),
        ("package/b.py", "from ._a import what\n\nwhat()\n"),
    ],
    "Private import `_x`; re-export the names you use in `_a/__init__.py` and import them from `._a`"
    ; "submodule_of_private_package"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api.py", "def make() -> None: ...\n"),
        ("package/sub/__init__.py", ""),
        ("package/sub/m2.py", "from package._api import make\n\nmake()\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import make\n"),
        ("package/sub/m2.py", "from package import make\n\nmake()\n"),
    ],
    "Private import `package._api`; re-export `make` in `package/__init__.py` and import it with `from package import make`"
    ; "absolute_import_from_subpackage"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api.py", "def make() -> None: ...\n"),
        ("package/sub/__init__.py", ""),
        ("package/sub/m2.py", "import package._api as api\n\napi.make()\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import make\n"),
        ("package/sub/m2.py", "from package import make\n\nmake()\n"),
    ],
    "Private import `package._api`; re-export the names you use in `package/__init__.py` and import them from `package`"
    ; "module_object_from_subpackage"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/_x.py", "def what() -> None: ...\n"),
        ("package/m5.py", "from ._a._x import *\n"),
    ],
    &[
        ("package/_a/__init__.py", "from ._x import *\n"),
        ("package/m5.py", "from ._a import *\n"),
    ],
    "Private import `._a._x`; re-export the names you use in `_a/__init__.py` and import them from `._a`"
    ; "star_of_private_module"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/sub/__init__.py", ""),
        ("package/_api.py", "def make() -> None: ...\n"),
        ("package/sub/module.py", "from .._api import *\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import *\n"),
        ("package/sub/module.py", "from .. import *\n"),
    ],
    "Private import `.._api`; re-export the names you use in the `__init__.py` of the package that holds them, and import \
     them from there"
    ; "star_of_parent_module"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api.py", "def make() -> object:\n    return object()\n"),
        ("package/module.py", "from . import _api\n\nVALUE = _api.make()\n"),
    ],
    &[
        ("package/_api.py", "def make() -> object:\n    return object()\n"),
        ("package/module.py", "from ._api import make\n\nVALUE = make()\n"),
    ],
    "Private import `_api`; import the names you use from `._api`"
    ; "module_object_of_private_sibling"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api.py", "def make() -> object:\n    return object()\n"),
        ("package/module.py", "import package._api as api\n\nVALUE = api.make()\n"),
    ],
    &[
        ("package/_api.py", "def make() -> object:\n    return object()\n"),
        ("package/module.py", "from ._api import make\n\nVALUE = make()\n"),
    ],
    "Private import `package._api`; import the names you use from `._api` inside `package`, or from a public module \
     that re-exports them elsewhere"
    ; "module_object_absolute_import"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api/__init__.py", ""),
        ("package/_api/helpers.py", "def make() -> object:\n    return object()\n"),
        ("package/module.py", "import package._api.helpers as helpers\n\nVALUE = helpers.make()\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import make\n"),
        ("package/_api/__init__.py", "from .helpers import make\n"),
        ("package/module.py", "from package import make\n\nVALUE = make()\n"),
    ],
    "Private import `package._api.helpers`; import the names you use from a public module that re-exports them"
    ; "module_object_absolute_deep_import"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/sub/__init__.py", ""),
        ("package/_api.py", "def make() -> object:\n    return object()\n"),
        ("package/sub/module.py", "from .. import _api\n\nVALUE = _api.make()\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import make\n"),
        ("package/sub/module.py", "from .. import make\n\nVALUE = make()\n"),
    ],
    "Private import `_api`; re-export the names you use in the `__init__.py` of the package that holds them, and import \
     them from there"
    ; "module_object_parent_relative"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/sub/__init__.py", ""),
        ("package/public.py", "_helper = 1\n"),
        ("package/sub/module.py", "from ..public import _helper\n\nVALUE = _helper\n"),
    ],
    &[
        ("package/public.py", "helper = 1\n"),
        ("package/sub/module.py", "from ..public import helper\n\nVALUE = helper\n"),
    ],
    "Private import `_helper`; rename it to a public name in `..public` and import it under that name"
    ; "private_name_from_public_module"
)]
#[test_case(
    &[
        ("package/__init__.py", ""),
        ("package/_api.py", "def _h() -> None: ...\n"),
        ("package/sub/__init__.py", ""),
        ("package/sub/m.py", "from package._api import _h\n\n_h()\n"),
    ],
    &[
        ("package/__init__.py", "from ._api import h\n"),
        ("package/_api.py", "def h() -> None: ...\n"),
        ("package/sub/m.py", "from package import h\n\nh()\n"),
    ],
    "Private import `package._api`; rename `_h` to public names in `package._api`, re-export it in `package/__init__.py` \
     and import it from `package`"
    ; "absolute_private_name_from_subpackage"
)]
fn private_import_path_hint(report: &[(&str, &str)], fixed: &[(&str, &str)], hint: &str) {
    let root = common::project(report);
    let stdout = common::check(root.path(), &["--no-cache", "--select", "SMP310"]).1;
    let written: Vec<&str> = fixed.iter().flat_map(|(_, content)| content.lines()).collect();
    let unwritten: Vec<&str> = hinted_imports(hint).into_iter().filter(|import| !written.contains(import)).collect();
    let fixed_root = common::project(&[report, fixed].concat());
    let after = common::check(fixed_root.path(), &["--no-cache", "--select", "SMP310"]).1;
    assert_eq!(
        (stdout.contains(hint), unwritten, common::reports(&after, "SMP310")),
        (true, Vec::<&str>::new(), Vec::<&str>::new()),
        "{stdout}"
    );
}

#[test]
fn lazy_private_name_hint_applies_its_import() {
    let report: &[(&str, &str)] = &[
        ("package/__init__.py", ""),
        ("package/_a/__init__.py", ""),
        ("package/_a/_x.py", "def what() -> None: ...\n"),
        ("package/b.py", "lazy from ._a._x import what as w\n\nw()\n"),
    ];
    let fixed: &[(&str, &str)] = &[
        ("package/_a/__init__.py", "from ._x import what\n"),
        ("package/b.py", "lazy from ._a import what as w\n\nw()\n"),
    ];
    let args = ["--no-cache", "--select", "SMP310", "--target-version", "py315"];
    let hint = "re-export `what` in `_a/__init__.py` and import it with `lazy from ._a import what as w`";
    let stdout = common::check(common::project(report).path(), &args).1;
    let after = common::check(common::project(&[report, fixed].concat()).path(), &args).1;
    assert_eq!((stdout.contains(hint), common::reports(&after, "SMP310")), (true, Vec::<&str>::new()), "{stdout}");
}

#[test]
fn private_package_with_reexport_is_clean() {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/_a/__init__.py", "from ._x import what\n"),
        ("pkg/_a/_x.py", "def what() -> None: ...\n"),
        ("pkg/b.py", "from ._a import what\n\nwhat()\n"),
    ]);
    common::assert_report_count(root.path(), "SMP310", 0);
    common::assert_report_count(root.path(), "SMP311", 0);
}

#[test_case(&[("pkg/_html_a.py", ""), ("pkg/_html_b.py", ""), ("pkg/_html_c.py", "")], 3 ; "three_modules")]
#[test_case(&[("pkg/_html_a.py", ""), ("pkg/_html_b.py", "")], 0 ; "two_modules")]
#[test_case(
    &[("pkg/_html_a.py", ""), ("pkg/_html_b.py", ""), ("pkg/_html_c.py", ""), ("pkg/_html/__init__.py", "")],
    0
    ; "package_exists"
)]
#[test_case(&[("pkg/_html_a.py", ""), ("pkg/_html_b.py", ""), ("pkg/_html.py", "")], 0 ; "module_without_rest")]
#[test_case(&[("pkg/_html_a.py", ""), ("pkg/_html_b.py", ""), ("pkg/html_c.py", "")], 0 ; "public_module")]
#[test_case(&[("pkg/_html_a.py", ""), ("pkg/_html_b.py", ""), ("pkg/_htmlx_c.py", "")], 0 ; "other_prefix")]
#[test_case(
    &[("pkg/__html_a.py", ""), ("pkg/__html_b.py", ""), ("pkg/__html_c.py", "")],
    0
    ; "leading_double_underscore"
)]
#[test_case(&[("pkg/__init__.py", ""), ("pkg/_html_a.py", ""), ("pkg/_html_b.py", "")], 0 ; "dunder_init")]
#[test_case(
    &[("pkg/_html_a.py", ""), ("pkg/_html_b.py", ""), ("pkg/_html_c.pyi", "")],
    2
    ; "stub_counts_toward_prefix"
)]
#[test_case(
    &[("pkg/_html_a.py", ""), ("pkg/_html_b.py", ""), ("pkg/_html_c.py", ""), ("pkg/_html_c.pyi", "")],
    3
    ; "stub_beside_module_counts_once"
)]
#[test_case(
    &[("pkg/_io_a.py", ""), ("pkg/_io_b.py", ""), ("pkg/_io_c.py", ""), ("pkg/_io/data.txt", "x\n")],
    3
    ; "data_directory_is_not_a_package"
)]
fn flattened_package(files: &[(&str, &str)], expected: usize) {
    let root = common::project(files);
    common::assert_report_count(root.path(), "SMP311", expected);
}

#[test]
fn flattened_package_message_names_the_prefix_and_its_siblings() {
    let root = common::project(&[("pkg/_html_url.py", ""), ("pkg/_html_parse.py", ""), ("pkg/_html_css.py", "")]);
    let stdout = common::check(root.path(), &["--no-cache", "--select", "SMP311"]).1;
    assert!(
        stdout.contains(
            "SMP311 `_html_css.py` shares the `_html_` prefix with 2 other modules; group them in a `_html` package \
             that re-exports their names from its `__init__.py`"
        ),
        "{stdout}"
    );
}

#[test_case("py" ; "module")]
#[test_case("pyi" ; "stub")]
fn flattened_package_moves_a_conflicting_prefix_module_into_the_package(extension: &str) {
    let module = format!("pkg/_csv.{extension}");
    let root =
        common::project(&[(module.as_str(), ""), ("pkg/_csv_a.py", ""), ("pkg/_csv_b.py", ""), ("pkg/_csv_c.py", "")]);
    let stdout = common::check(root.path(), &["--no-cache", "--select", "SMP311"]).1;
    let message = format!(
        "SMP311 `_csv_a.py` shares the `_csv_` prefix with 2 other modules; move `_csv.{extension}` into a `_csv` \
         package as its `__init__.py`, which re-exports their names"
    );
    assert_eq!((stdout.contains(&message), common::reports(&stdout, "SMP311").len()), (true, 3), "{stdout}");
}

#[test]
fn flattened_package_counts_a_package_the_run_leaves_out() {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/_h/__init__.py", ""),
        ("pkg/_h_a.py", ""),
        ("pkg/_h_b.py", ""),
        ("pkg/_h_c.py", ""),
    ]);
    let files = ["--no-cache", "--select", "SMP311", "pkg/_h_a.py", "pkg/_h_b.py", "pkg/_h_c.py"];
    let stdout = common::check(root.path(), &files).1;
    assert!(common::reports(&stdout, "SMP311").is_empty(), "{stdout}");
}

#[test_case("tests/a/b/test_x.py", "from a.b._x import Name\nVALUE: Name\n", 0 ; "paired_mirrored")]
#[test_case("tests/test_x.py", "from _x import Name\nVALUE: Name\n", 0 ; "paired_root")]
#[test_case("a/b/test_x.py", "from a.b._x import Name\nVALUE: Name\n", 0 ; "paired_colocated")]
#[test_case("a/b/test_x.py", "from ._x import Name\nVALUE: Name\n", 0 ; "paired_colocated_relative")]
#[test_case("tests/a/b/test_x.py", "from ._x import Name\nVALUE: Name\n", 1 ; "mirrored_relative")]
#[test_case("tests/a/b/test_x.py", "from a.b._x import _Name\nVALUE: _Name\n", 1 ; "paired_private_name")]
#[test_case("tests/a/b/test_x.py", "from a.b._other import Name\nVALUE: Name\n", 1 ; "other_private_module")]
#[test_case("tests/a/b/test_x.py", "from ._other import Name\nVALUE: Name\n", 1 ; "other_relative_module")]
#[test_case("tests/a/b/test_x.py", "from a.c._x import Name\nVALUE: Name\n", 1 ; "other_package")]
#[test_case("tests/a/b/test_x.py", "from .._x import Name\nVALUE: Name\n", 1 ; "parent_relative")]
#[test_case("tests/a/b/test_x.py", "from a.b._x.deep import Name\nVALUE: Name\n", 1 ; "nested_private_module")]
#[test_case("tests/a/b/test_x.py", "from a.b import _x\nVALUE: _x\n", 1 ; "private_module_object")]
#[test_case("tests/a/b/test_x.py", "import a.b._x\n", 1 ; "absolute_module_object")]
#[test_case("tests/a/b/test_y.py", "from a.b._x import Name\nVALUE: Name\n", 1 ; "unpaired_test")]
#[test_case("tests/a/b/conftest.py", "from a.b._x import Name\nVALUE: Name\n", 1 ; "fixture_module")]
#[test_case("a/b/consumer.py", "from a.b._x import Name\nVALUE: Name\n", 1 ; "production_absolute")]
fn private_import_path_in_tests(file: &str, source: &str, expected: usize) {
    let root = common::project(&[("a/b/_x.py", "Name = object()\n"), ("_x.py", "Name = object()\n"), (file, source)]);
    common::assert_report_count(root.path(), "SMP310", expected);
}

#[test_case(
    "tests/_render/test_intersphinx.py", "pkg._render.intersphinx", "src/pkg/_render/intersphinx.py", 0
    ; "private_parent_with_omitted_package"
)]
#[test_case(
    "tests/_resolve/guards/test_run.py", "pkg._resolve.guards.run", "src/pkg/_resolve/guards/run.py", 0
    ; "nested_private_parent"
)]
#[test_case(
    "tests/pkg/_render/test_intersphinx.py", "pkg._render.intersphinx", "src/pkg/_render/intersphinx.py", 0
    ; "private_parent_with_package"
)]
#[test_case("tests/_html/test_url.py", "pkg._html", "src/pkg/_html.pyi", 0 ; "paired_extension_suite")]
#[test_case("tests/test__objects.py", "pkg._objects", "src/pkg/_objects.py", 0 ; "private_root_module")]
#[test_case("tests/_html/url/test_url.py", "pkg._html", "src/pkg/_html.pyi", 0 ; "nested_extension_suite")]
#[test_case("tests/pkg/_html/url/test_url.py", "pkg._html", "src/pkg/_html.pyi", 0 ; "extension_suite_with_package")]
#[test_case("tests/_html/test_url.py", "pkg._other", "src/pkg/_other.py", 1 ; "different_suite_module")]
#[test_case("tests/_other/test_url.py", "pkg._html", "src/pkg/_html.pyi", 1 ; "different_suite_path")]
#[test_case("tests/_htmlish/test_url.py", "pkg._html", "src/pkg/_html.pyi", 1 ; "suite_path_prefix")]
#[test_case("tests/_render/test_intersphinx.py", "pkg._render.other", "src/pkg/_render/other.py", 1 ; "different_stem")]
#[test_case(
    "tests/_resolve/guards/test_run.py", "pkg._resolve.other.run", "src/pkg/_resolve/other/run.py", 1
    ; "different_package"
)]
#[test_case(
    "tests/_render/test_intersphinx.py", "pkg._render.intersphinx", "src/other/_render/intersphinx.py", 1
    ; "missing_imported_module"
)]
fn private_import_path_in_mirrored_tests(file: &str, module: &str, source_file: &str, expected: usize) {
    let root = common::project(&[
        (source_file, "Name = object()\n"),
        (file, &format!("from {module} import Name\nVALUE: Name\n")),
    ]);
    common::assert_report_count(root.path(), "SMP310", expected);
}

#[test_case("src/pkg/_consumer/module.py", "from pkg._family import Ready\nvalue: Ready\n", 0 ; "absolute sibling")]
#[test_case("src/pkg/_consumer/module.py", "from .._family import Ready\nvalue: Ready\n", 0 ; "relative sibling")]
#[test_case("src/pkg/_consumer/module.py", "from pkg._family import Ready as Export\nvalue: Export\n", 0 ; "public alias")]
#[test_case("src/pkg/_consumer/module.py", "from pkg._family import Hidden\nvalue: Hidden\n", 1 ; "unlisted name")]
#[test_case("src/pkg/_consumer/module.py", "from pkg._family import Ready, Hidden\nvalue: Ready | Hidden\n", 1 ; "mixed exports")]
#[test_case("src/pkg/_consumer/module.py", "from pkg._family import _private\nvalue: _private\n", 1 ; "listed private name")]
#[test_case("src/pkg/_consumer/module.py", "from pkg._family import *\n", 1 ; "star import")]
#[test_case("src/pkg/_consumer/module.py", "from pkg._family._impl import Ready\nvalue: Ready\n", 1 ; "private leaf")]
#[test_case("src/other/consumer.py", "from pkg._family import Ready\nvalue: Ready\n", 1 ; "another top level package")]
#[test_case("src/pkg/_consumer/module.py", "def make():\n    from .._family import Ready\n    return Ready()\n", 0 ; "function local")]
#[test_case("tests/consumer/test_work.py", "from pkg._family import Ready\nvalue: Ready\n", 0 ; "project tests")]
fn private_package_exports_are_shared_within_the_package(file: &str, source: &str, expected: usize) {
    let root = common::project(&[
        ("src/pkg/__init__.py", ""),
        ("src/pkg/_consumer/__init__.py", ""),
        (
            "src/pkg/_family/__init__.py",
            "from ._impl import Ready\nHidden = 1\n_private = 0\n__all__ = ['Ready', '_private']\n",
        ),
        ("src/pkg/_family/_impl.py", "class Ready: pass\n__all__ = ['Ready']\n"),
        ("src/other/__init__.py", ""),
        (file, source),
    ]);
    common::assert_report_count(root.path(), "SMP310", expected);
}

#[test_case("pkg/_consumer/module.py", "pkg._family._nested" ; "private parent")]
#[test_case("pkg/_consumer/module.py", ".._family._nested" ; "relative private parent")]
#[test_case("pkg/_consumer/module.py", "pkg.public._family" ; "public parent")]
#[test_case("pkg/_consumer/module.py", "..public._family" ; "relative public parent")]
#[test_case("tests/test_consumer.py", "pkg._family._nested" ; "project test")]
#[test_case("pkg/tests/test_consumer.py", "..public._family" ; "package test")]
fn nested_packages_do_not_share_private_exports(caller: &str, module: &str) {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/_consumer/__init__.py", ""),
        ("pkg/_family/__init__.py", ""),
        ("pkg/_family/_nested/__init__.py", "Ready = 1\n__all__ = ['Ready']\n"),
        ("pkg/public/__init__.py", ""),
        ("pkg/public/_family/__init__.py", "Ready = 1\n__all__ = ['Ready']\n"),
        ("pkg/tests/__init__.py", ""),
        (caller, &format!("from {module} import Ready\nvalue: Ready\n")),
    ]);
    common::assert_report_count(root.path(), "SMP310", 1);
}

#[test_case("if win:\n    if x64:\n        __all__ = ['Ready']\n", 0 ; "nested platform export")]
#[test_case("if win:\n    __all__ = ['Ready']\nelse:\n    fallback = True\n", 0 ; "other platform has no export list")]
#[test_case("if win:\n    __all__ = ['Ready']\nelse:\n    __all__ = []\n", 0 ; "platform export")]
#[test_case("if win:\n    __all__ = []\nelif mac:\n    __all__ = ('Ready',)\n", 0 ; "elif export")]
#[test_case("if win:\n    __all__ = ['Other']\nelse:\n    __all__ = []\n", 1 ; "unlisted on every platform")]
#[test_case("if win:\n    __all__ = ['Ready']\nelse:\n    __all__ = build()\n", 1 ; "dynamic branch")]
#[test_case("if win:\n    __all__ = ['Ready']\n__all__ = []\n", 1 ; "overwritten")]
#[test_case("__all__ = build()\n", 1 ; "dynamic initializer")]
#[test_case("", 1 ; "no export list")]
fn private_package_exports_on_alternative_platforms(listing: &str, expected: usize) {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/_family/__init__.py", &format!("Ready = 1\n{listing}")),
        ("pkg/_consumer.py", "from pkg._family import Ready\nvalue: Ready\n"),
    ]);
    common::assert_report_count(root.path(), "SMP310", expected);
}

#[test]
fn another_distributions_tests_cannot_use_private_package_exports() {
    let root = common::project(&[
        ("pyproject.toml", "[project]\nname = 'library'\n"),
        ("src/library/__init__.py", ""),
        ("src/library/_family/__init__.py", "class Ready: pass\n__all__ = ['Ready']\n"),
        ("consumer/pyproject.toml", "[project]\nname = 'consumer'\n"),
        ("consumer/tests/test_boundary.py", "from library._family import Ready\nvalue: Ready\n"),
    ]);
    common::assert_report_count(root.path(), "SMP310", 1);
}

#[test]
fn private_module_object_remains_disallowed_in_paired_suite() {
    let root = common::project(&[
        ("src/pkg/_html.pyi", "Name: object\n"),
        ("tests/_html/test_url.py", "from pkg import _html\nVALUE: _html\n"),
    ]);
    common::assert_report_count(root.path(), "SMP310", 1);
}

#[test]
fn private_module_object_import_reports_both_import_and_attribute() {
    let root = common::project(&[
        ("package/__init__.py", ""),
        ("package/_api.py", "def make() -> object:\n    return object()\n"),
        ("package/consumer.py", "import package._api as api\n\nvalue = api.make()\n"),
    ]);
    let stdout = common::check(root.path(), &["--no-cache", "--unsafe-fixes", "--select", "SMP304,SMP310"]).1;
    assert_eq!(
        (
            stdout.contains("SMP310 Private import `package._api`"),
            stdout.contains("SMP304 Import `make` from `package._api`"),
            stdout.contains("unsafe fix available"),
        ),
        (true, true, false),
        "{stdout}"
    );
}

// The overlap with PLC2701 depends on where the import is used. A use only in an annotation differs from a runtime use.
#[test_case("consumer.py", "from pkg._api import make\n\nVALUE = make()\n", false ; "runtime_use")]
#[test_case("consumer.py", "from pkg._api import make\n\nVALUE = 1\n", false ; "unused_import")]
#[test_case("consumer.py", "import pkg._api as api\n\nVALUE = api.make()\n", false ; "runtime_module_alias")]
#[test_case("consumer.py", "import os._exit as exit_now\n\nexit_now(0)\n", true ; "os_exit")]
#[test_case(
    "consumer.py", "def run() -> object:\n    from pkg._api import make\n\n    return make()\n", false
    ; "function_scope"
)]
#[test_case(
    "consumer.py", "class Consumer:\n    from pkg._api import make\n\n    VALUE = make()\n", true
    ; "class_body"
)]
#[test_case(
    "consumer.py", "from pkg._api import API\n\n\ndef use(value: API) -> None:\n    return None\n", true
    ; "annotation_only_use"
)]
#[test_case("consumer.py", "import pkg._api\n\nVALUE = pkg._api.make()\n", true ; "import_without_alias")]
#[test_case("consumer.py", "from pkg._api import __version__\n\nVALUE = __version__\n", true ; "dunder_member")]
#[test_case("consumer.py", "from pkg import make\n\nVALUE = make()\n", false ; "public_import")]
#[test_case("pkg/consumer.py", "from .._api import make\n\nVALUE = make()\n", true ; "relative")]
#[test_case("pkg/module.py", "from pkg._api import make\n\nVALUE = make()\n", true ; "own_package")]
#[test_case("tests/test_consumer.py", "from pkg._api import make\n\nVALUE = make()\n", false ; "unpaired_test_module")]
#[test_case(
    "tests/test_consumer.py",
    "from pkg._api import API, make\n\n\ndef use(value: API) -> object:\n    return make()\n",
    false
    ; "unpaired_test_module_any_alias"
)]
#[test_case(
    "consumer.py", "from pkg._api import API\n\n\ndef run(value: \"API\") -> None:\n    return None\n", true
    ; "string_annotation"
)]
#[test_case(
    "consumer.py", "from typing import cast\n\nfrom pkg._api import API\n\nVALUE = cast(\"API\", 1)\n", true
    ; "string_cast"
)]
#[test_case(
    "consumer.py",
    "from typing import cast\n\nfrom pkg._api import API\n\nVALUE = cast(\"API\", 1)\nKNOWN = isinstance(VALUE, API)\n",
    false
    ; "string_cast_with_runtime_use"
)]
#[test_case(
    "consumer.py", "from pkg._api import API\n\nVALUE: \"list[API]\" = []\n", true
    ; "string_variable_annotation"
)]
#[test_case(
    "consumer.py",
    "from pkg._api import API\n\n__all__ = [\"API\"]\n\n\ndef run(value: API) -> None:\n    return None\n",
    false
    ; "listed_in_all"
)]
#[test_case(
    "consumer.py",
    "from pkg._api import API\n\n__all__ = (\"API\",)\n\n\ndef run(value: API) -> None:\n    return None\n",
    false
    ; "listed_in_a_tuple_all"
)]
#[test_case(
    "consumer.py", "\"\"\"Uses API.\"\"\"\nfrom pkg._api import API\n\nVALUE = 1\n", false
    ; "docstring_mention"
)]
#[test_case(
    "consumer.py", "from pkg._api import API\n\n\nclass Consumer:\n    attr: \"API | None\" = None\n", true
    ; "string_class_annotation"
)]
#[test_case(
    "consumer.py", "from typing import TypeAlias\n\nfrom pkg._api import API\n\nAlias: TypeAlias = \"API\"\n", true
    ; "string_type_alias"
)]
#[test_case(
    "consumer.py",
    "from __future__ import annotations\n\nfrom pkg._api import API\n\n__all__ = []\n__all__.append(\"API\")\n\n\ndef \
        run(value: API) -> None:\n    return None\n",
    true
    ; "appended_to_all_typing_only"
)]
#[test_case(
    "consumer.py",
    "from pkg._api import API\n\nNAME = \"API\"\n\n\ndef run(value: object) -> None:\n    return None\n",
    false
    ; "plain_string_not_a_read"
)]
fn private_import_path_follows_ruff_import_private_name(file: &str, source: &str, reported: bool) {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/_api.py", "def make() -> object:\n    return object()\n\n\nclass API:\n    pass\n"),
        (file, source),
    ]);
    let stdout = common::check(root.path(), &["--no-cache", "--select", "SMP310"]).1;
    assert_eq!(stdout.contains("Private import `"), reported, "{stdout}");
}

#[test_case("from ._api import canonical as _canonical\n\nVALUE = _canonical\n", Some("from ._api import canonical\n\nVALUE = canonical\n") ; "from_import")]
#[test_case("import os as _os\n\nVALUE = _os.sep\n", Some("import os\n\nVALUE = os.sep\n") ; "module_import")]
#[test_case("import os.path as _path\n\nVALUE = _path.sep\n", None ; "dotted_import")]
#[test_case("from ._api import canonical as _canonical\n\ncanonical = 1\nVALUE = _canonical\n", None ; "public_name_taken")]
#[test_case("def read() -> str:\n    from ._api import canonical as _canonical\n\n    return _canonical\n", None ; "function_import")]
#[test_case("from ._api import canonical as _canonical\n\nVALUE = _canonical\nNAME = \"_canonical\"\n", None ; "alias_in_string")]
#[test_case("from ._api import canonical as _canonical\n\nVALUE = t\"{_canonical}\"\n", None ; "alias_in_template")]
#[test_case("from ._api import canonical as _canonical\n\nVALUE = f\"{f'{_canonical=}'=}\"\n", None ; "alias_in_nested_debug_field")]
fn private_import_path_drops_private_aliases_of_public_names(source: &str, fixed: Option<&str>) {
    let root = common::project(&[
        ("pyproject.toml", "[project]\nname = \"package\"\nrequires-python = \">=3.14\"\n"),
        ("package/__init__.py", ""),
        ("package/_api.py", "def canonical() -> str:\n    return \"\"\n"),
        ("package/consumer.py", source),
    ]);
    let (_, stdout, _) = common::check(root.path(), &["--no-cache", "--select", "SMP310"]);
    common::check(root.path(), &["--no-cache", "--select", "SMP310", "--unsafe-fixes", "--fix"]);
    assert_eq!(
        (stdout.contains("imported as private"), common::read(root.path(), "package/consumer.py")),
        (true, fixed.unwrap_or(source).to_owned()),
        "{stdout}"
    );
}

#[test_case("import numpy as _np\n" ; "default_convention")]
#[test_case("import plotly.graph_objects as _go\n" ; "preview_convention")]
#[test_case("from gettext import gettext as _\n" ; "gettext")]
#[test_case("from ._api import canonical as __canonical__\n" ; "dunder_alias")]
fn private_import_path_leaves_aliases_ruff_or_convention_owns(source: &str) {
    let root = common::project(&[("package/__init__.py", ""), ("package/consumer.py", source)]);
    let (_, stdout, _) = common::check(root.path(), &["--no-cache", "--select", "SMP310"]);
    assert!(!stdout.contains("imported as private"), "{stdout}");
}
