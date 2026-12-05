use std::fmt::Write as _;

use test_case::test_case;

use super::fixtures::CONTAINERS;
use super::{
    LAZY_MAIN, LAZY_PYPROJECT, deferred, deferred_target, every_tier, lazy_reports, lazy_rows, side_effects_of,
    uncertain, uncertain_of,
};
use crate::common;

#[test_case("from pkg import safe\n\nsafe.FLAG = True\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.FLAG`" ; "attribute_write")]
#[test_case("import os\n\nos.environ[\"K\"] = \"v\"\n", "`pkg/target.py:3` imported-module-assignment: sets `os.environ[...]`" ; "item_write")]
#[test_case("import os\n\ndel os.environ[\"K\"]\n", "`pkg/target.py:3` imported-module-assignment: deletes `os.environ[...]`" ; "item_delete")]
#[test_case("import pkg.safe\n\npkg.safe.COUNT += 1\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.COUNT`" ; "augmented_write")]
#[test_case("import pkg.safe\n\npkg.safe.COUNT: int = 1\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.COUNT`" ; "annotated_write")]
#[test_case("import pkg.safe as s\n\nfor s.ITEM in range(2):\n    pass\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.ITEM`" ; "loop_target")]
#[test_case(
    "import contextlib\nimport pkg.safe\n\nwith contextlib.nullcontext() as pkg.safe.ITEM:\n    pass\n",
    "`pkg/target.py:4` imported-module-assignment: sets `pkg.safe.ITEM`"
    ; "with_target"
)]
#[test_case(
    "import pkg.safe\n\npkg.safe.A, *pkg.safe.B = 1, 2\n",
    "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.A`; `pkg/target.py:3` imported-module-assignment: sets `pkg.safe.B`"
    ; "unpacked_targets"
)]
#[test_case("import pkg.safe\n\npkg.safe.ITEMS[0].name = 1\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.ITEMS[...].name`" ; "attribute_of_item")]
#[test_case("import pkg.safe\n\n\nclass Config:\n    pkg.safe.FLAG = True\n", "`pkg/target.py:5` imported-module-assignment: sets `pkg.safe.FLAG`" ; "class_body_write")]
#[test_case("import sys\n\nsys.modules_seen = True\n", "`pkg/target.py:3` imported-module-assignment: sets `sys.modules_seen`" ; "attribute_named_like_sys_modules")]
#[test_case("import sys\n\nsys.modules[\"other\"] = sys\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_other_entry")]
#[test_case("from sys import modules\n\nLOADED = list(modules)\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_imported_name")]
#[test_case("import sys\n\nsys.modules = {}\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_replaced")]
#[test_case("import sys\n\nsys.modules.pop(\"other\").x = 1\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_attribute_write")]
#[test_case("class Base:\n    pass\n\n\nKNOWN = Base.__subclasses__()\n", "`pkg/target.py:5` subclasses-access: calls `Base.__subclasses__()`" ; "subclasses_call")]
#[test_case("KNOWN = [].__class__.__subclasses__()\n", "`pkg/target.py:1` subclasses-access: calls `__subclasses__()`" ; "subclasses_call_on_expression")]
#[test_case("import builtins\n\nbuiltins.__import__ = print\n", "`pkg/target.py:3` builtins-import-override: sets `builtins.__import__`" ; "import_hook")]
#[test_case("import atexit\n\n\n@atexit.register\ndef bye():\n    pass\n", "`pkg/target.py:4` process-call: calls `atexit.register`" ; "bare_decorator")]
#[test_case("import atexit\n\n\n@atexit.register\nclass Bye:\n    pass\n", "`pkg/target.py:4` process-call: calls `atexit.register`" ; "class_decorator")]
#[test_case("import random\n\n\ndef roll(seed=random.seed(1)):\n    pass\n", "`pkg/target.py:4` process-call: calls `random.seed`" ; "default_value")]
#[test_case("import atexit\n\n\nclass Meta(type, hook=atexit.register(print)):\n    pass\n", "`pkg/target.py:4` process-call: calls `atexit.register`" ; "class_keyword")]
#[test_case("from os import environ\n\nenviron.update(A=\"1\")\n", "`pkg/target.py:3` process-call: calls `os.environ.update`" ; "imported_name_call")]
#[test_case("import logging.config as config\n\nconfig.dictConfig({})\n", "`pkg/target.py:3` process-call: calls `logging.config.dictConfig`" ; "aliased_module_call")]
#[test_case("import threading\n\nthreading.Thread(target=print).start()\n", "`pkg/target.py:3` process-call: calls `threading.Thread.start`" ; "thread_started")]
#[test_case("import warnings\n\nwarnings.filterwarnings(\"ignore\")\n", "`pkg/target.py:3` process-call: calls `warnings.filterwarnings`" ; "warnings_filter")]
#[test_case("import sys\n\nsys.path.pop(0)\n", "`pkg/target.py:3` process-call: calls `sys.path.pop`" ; "sys_path_popped")]
#[test_case("from sys import path\n\npath.extend([\"lib\"])\n", "`pkg/target.py:3` process-call: calls `sys.path.extend`" ; "sys_path_extended_through_its_name")]
#[test_case("import sys\n\nsys.meta_path.insert(0, object())\n", "`pkg/target.py:3` process-call: calls `sys.meta_path.insert`" ; "meta_path_hook_added")]
#[test_case("import sys\n\nsys.path_hooks.append(print)\n", "`pkg/target.py:3` process-call: calls `sys.path_hooks.append`" ; "path_hook_added")]
#[test_case("import warnings\n\nwarnings.filters.clear()\n", "`pkg/target.py:3` process-call: calls `warnings.filters.clear`" ; "warnings_filters_cleared")]
#[test_case("import os\n\nos.environ.pop(\"X\", None)\n", "`pkg/target.py:3` process-call: calls `os.environ.pop`" ; "environment_variable_popped")]
#[test_case("import os\n\nos.environ.__setitem__(\"X\", \"1\")\n", "`pkg/target.py:3` process-call: calls `os.environ.__setitem__`" ; "environment_variable_set_by_call")]
#[test_case("import logging\n\nlogging.basicConfig(level=logging.INFO)\n", "`pkg/target.py:3` process-call: calls `logging.basicConfig`" ; "logging_configured")]
#[test_case("import logging\n\nlogging.disable()\n", "`pkg/target.py:3` process-call: calls `logging.disable`" ; "logging_disabled")]
#[test_case(
    "import warnings\n\nwith warnings.catch_warnings():\n    pass\nwarnings.resetwarnings()\n",
    "`pkg/target.py:5` process-call: calls `warnings.resetwarnings`"
    ; "warnings_filter_after_catch_warnings"
)]
#[test_case(
    "import warnings\n\nwith open(__file__):\n    warnings.simplefilter(\"error\")\n",
    "`pkg/target.py:3` prohibited-call: calls `builtins.open`; `pkg/target.py:4` process-call: calls `warnings.simplefilter`"
    ; "warnings_filter_in_another_with"
)]
#[test_case("CONFIG = open(__file__).read()\n", "`pkg/target.py:1` prohibited-call: calls `builtins.open`" ; "file_opened")]
#[test_case("ANSWER = input()\n", "`pkg/target.py:1` prohibited-call: calls `builtins.input`" ; "terminal_read")]
#[test_case("breakpoint()\n", "`pkg/target.py:1` prohibited-call: calls `builtins.breakpoint`" ; "debugger_entered")]
#[test_case("JSON = __import__(\"json\")\n", "`pkg/target.py:1` prohibited-call: calls `builtins.__import__`" ; "import_called")]
#[test_case(
    "from pkg.box import BOX\n\nNAME = \"path\"\nVALUE = getattr(BOX, NAME)\n",
    "`pkg/target.py:4` prohibited-call: calls `builtins.getattr`"
    ; "computed_getattr"
)]
#[test_case(
    "from pkg.box import Box\n\nfor name in (\"a\", \"b\"):\n    setattr(Box, name, 1)\n",
    "`pkg/target.py:4` prohibited-call: calls `builtins.setattr`"
    ; "computed_setattr"
)]
#[test_case(
    "import json\n\nNAME = \"a\"\ndelattr(json, NAME)\n",
    "`pkg/target.py:4` prohibited-call: calls `builtins.delattr`"
    ; "computed_delattr"
)]
#[test_case("raise ValueError(\"x\")\n", "`pkg/target.py:1` unhandled-exception: raises `builtins.ValueError`, which nothing catches" ; "raise_at_load")]
#[test_case(
    "try:\n    raise ValueError\nexcept TypeError:\n    pass\n",
    "`pkg/target.py:2` unhandled-exception: raises `builtins.ValueError`, which nothing catches"
    ; "raise_another_handler_misses"
)]
#[test_case(
    "try:\n    import json\nexcept ImportError:\n    raise RuntimeError(\"x\")\n",
    "`pkg/target.py:4` unhandled-exception: raises `builtins.RuntimeError`, which nothing catches"
    ; "raise_in_a_handler"
)]
#[test_case(
    "try:\n    raise BaseException\nexcept Exception:\n    pass\n",
    "`pkg/target.py:2` unhandled-exception: raises `builtins.BaseException`, which nothing catches"
    ; "base_exception_past_except_exception"
)]
#[test_case("class A:\n    raise TypeError\n", "`pkg/target.py:2` unhandled-exception: raises `builtins.TypeError`, which nothing catches" ; "raise_in_a_class_body")]
#[test_case("raise\n", "`pkg/target.py:1` unhandled-exception: re-raises an exception nothing catches" ; "bare_raise")]
#[test_case(
    "def make():\n    return ValueError()\n\n\nraise make()\n",
    "`pkg/target.py:5` unhandled-exception: raises an exception nothing catches"
    ; "raise_of_an_unnamed_exception"
)]
#[test_case(
    "import os\n\nif os.name == \"nt\":\n    X = 1\nraise OSError\n",
    "`pkg/target.py:5` unhandled-exception: raises `builtins.OSError`, which nothing catches"
    ; "raise_after_an_os_name_branch"
)]
#[test_case(
    "try:\n    import json\nexcept ImportError:\n    raise\n",
    "`pkg/target.py:4` unhandled-exception: re-raises an exception nothing catches"
    ; "bare_raise_in_a_handler"
)]
#[test_case(
    "try:\n    try:\n        import json\n    except ImportError:\n        raise\nexcept KeyError:\n    pass\n",
    "`pkg/target.py:5` unhandled-exception: re-raises an exception nothing catches"
    ; "bare_raise_past_a_handler_of_another_class"
)]
#[test_case(
    "try:\n    try:\n        import json\n    except:\n        raise\nexcept Exception:\n    pass\n",
    "`pkg/target.py:5` unhandled-exception: re-raises an exception nothing catches"
    ; "bare_raise_of_a_bare_clause_under_except_exception"
)]
#[test_case(
    "try:\n    raise\nexcept TypeError:\n    pass\n",
    "`pkg/target.py:2` unhandled-exception: re-raises an exception nothing catches"
    ; "bare_raise_outside_a_handler"
)]
#[test_case(
    "def fail():\n    raise\n\n\ntry:\n    import json\nexcept ImportError:\n    try:\n        fail()\n    except KeyError:\n        \
     pass\n",
    "`pkg/target.py:2` unhandled-exception: re-raises an exception nothing catches in `fail`, which the call at line 9 \
     runs"
    ; "bare_raise_in_a_function_called_in_a_handler"
)]
#[test_case(
    "import sys\n\nif sys.platform == \"win32\":\n    X = 1\nelif len(sys.argv) > 1:\n    pass\nraise OSError\n",
    "`pkg/target.py:7` unhandled-exception: raises `builtins.OSError`, which nothing catches"
    ; "raise_after_a_platform_branch"
)]
#[test_case(
    "import sys\n\nif sys.platform == \"x\" or True:\n    raise ImportError\n",
    "`pkg/target.py:4` unhandled-exception: raises `builtins.ImportError`, which nothing catches"
    ; "raise_in_a_branch_of_the_platform_or_a_literal"
)]
#[test_case(
    "import sys\n\nif sys.platform == \"win32\" and len(sys.argv) > 1:\n    raise ImportError\n",
    "`pkg/target.py:4` unhandled-exception: raises `builtins.ImportError`, which nothing catches"
    ; "raise_in_a_branch_testing_more_than_the_platform"
)]
#[test_case(
    "def fail():\n    raise ValueError\n\n\nfail()\n",
    "`pkg/target.py:2` unhandled-exception: raises `builtins.ValueError`, which nothing catches in `fail`, which the \
     call at line 5 runs"
    ; "raise_in_a_function_the_load_calls"
)]
#[test_case(
    "def fail():\n    try:\n        raise ValueError\n    except TypeError:\n        pass\n\n\ntry:\n    fail()\nexcept KeyError:\n    pass\n",
    "`pkg/target.py:3` unhandled-exception: raises `builtins.ValueError`, which nothing catches in `fail`, which the \
     call at line 9 runs"
    ; "raise_in_a_function_past_every_handler"
)]
#[test_case("assert False\n", "`pkg/target.py:1` assertion: asserts a test that may fail, which nothing catches" ; "assert_that_fails")]
#[test_case(
    "import sys\n\nassert sys.argv\n",
    "`pkg/target.py:3` assertion: asserts a test that may fail, which nothing catches"
    ; "assert_of_a_test_that_may_fail"
)]
#[test_case(
    "import sys\n\nif len(sys.argv) > 1:\n    pass\nelse:\n    assert sys.platform == \"linux\" and sys.argv\n",
    "`pkg/target.py:6` assertion: asserts a test that may fail, which nothing catches"
    ; "assert_of_more_than_the_platform"
)]
#[test_case(
    "import sys\n\nif sys.platform == \"win32\" or len(sys.argv) > 1:\n    raise ImportError\nelse:\n    raise OSError\n",
    "`pkg/target.py:4` unhandled-exception: raises `builtins.ImportError`, which nothing catches; `pkg/target.py:6` \
     unhandled-exception: raises `builtins.OSError`, which nothing catches"
    ; "raise_in_a_chain_past_a_mixed_test"
)]
#[test_case(
    "import sys\n\nif sys.platform == \"win32\":\n    X = 1\nelif len(sys.argv) > 1:\n    raise ImportError\n",
    "`pkg/target.py:6` unhandled-exception: raises `builtins.ImportError`, which nothing catches"
    ; "raise_in_an_elif_testing_more_than_the_platform"
)]
#[test_case(
    "import sys\n\nif len(sys.argv) > 1:\n    X = 1\nelif sys.platform == \"win32\":\n    raise ImportError\n",
    "`pkg/target.py:6` unhandled-exception: raises `builtins.ImportError`, which nothing catches"
    ; "raise_in_a_platform_elif_after_a_mixed_test"
)]
#[test_case("import sys\n\nsys.exit(1)\n", "`pkg/target.py:3` unhandled-exception: raises `builtins.SystemExit`, which nothing catches" ; "sys_exit")]
#[test_case("exit()\n", "`pkg/target.py:1` unhandled-exception: raises `builtins.SystemExit`, which nothing catches" ; "exit_builtin")]
#[test_case(
    "try:\n    raise SystemExit(1)\nexcept Exception:\n    pass\n",
    "`pkg/target.py:2` unhandled-exception: raises `builtins.SystemExit`, which nothing catches"
    ; "system_exit_past_except_exception"
)]
#[test_case(
    "import os\nimport warnings\n\nwith warnings.catch_warnings():\n    os.chdir(\"/\")\n",
    "`pkg/target.py:5` process-call: calls `os.chdir`"
    ; "other_process_call_inside_catch_warnings"
)]
#[test_case(
    "from threading import Thread\n\nWORKER = Thread(target=print)\nWORKER.start()\n",
    "`pkg/target.py:4` process-call: calls `threading.Thread.start`"
    ; "thread_name_started"
)]
#[test_case(
    "import sys\n\nif sys.platform == \"win32\":\n    sys.setrecursionlimit(10)\nelse:\n    sys.setrecursionlimit(20)\n",
    "`pkg/target.py:4` process-call: calls `sys.setrecursionlimit`; `pkg/target.py:6` process-call: calls `sys.setrecursionlimit`"
    ; "platform_branches"
)]
#[test_case(
    "import sys\n\nif sys.version_info >= (3, 15):\n    sys.setrecursionlimit(10)\n",
    "`pkg/target.py:4` process-call: calls `sys.setrecursionlimit`"
    ; "version_branch_on_lazy_pythons"
)]
#[test_case(
    "import sys\n\nif sys.version_info < (3, 16):\n    sys.setrecursionlimit(10)\n",
    "`pkg/target.py:4` process-call: calls `sys.setrecursionlimit`"
    ; "version_branch_including_3_15"
)]
#[test_case(
    "import atexit\n\nif __name__ == \"__main__\":\n    pass\nelse:\n    atexit.register(print)\n",
    "`pkg/target.py:6` process-call: calls `atexit.register`"
    ; "main_guard_else"
)]
#[test_case(
    "import atexit\n\ntry:\n    import fast\nexcept ImportError:\n    atexit.register(print)\n",
    "`pkg/target.py:6` process-call: calls `atexit.register`"
    ; "import_error_fallback"
)]
#[test_case(
    "import sys\n\nFLAG = False\nif FLAG:\n    sys.path[:] = []\n",
    "`pkg/target.py:5` imported-module-assignment: sets `sys.path[...]`"
    ; "branch_behind_a_module_flag"
)]
#[test_case(
    "import random\n\nfor seed in range(7):\n    random.seed(seed)\n    random.seed(seed + 1)\n    random.seed(seed + 2)\n    \
     random.seed(seed + 3)\n    random.seed(seed + 4)\n    random.seed(seed + 5)\n    random.seed(seed + 6)\n",
    "`pkg/target.py:4` process-call: calls `random.seed`; `pkg/target.py:5` process-call: calls `random.seed`; \
     `pkg/target.py:6` process-call: calls `random.seed`; `pkg/target.py:7` process-call: calls `random.seed`; \
     `pkg/target.py:8` process-call: calls `random.seed` (+2 more)"
    ; "more_than_five"
)]
#[test_case(
    "import os\n\n\ndef _setup():\n    os.environ[\"X\"] = \"1\"\n\n\n_setup()\n",
    "`pkg/target.py:5` imported-module-assignment: sets `os.environ[...]` in `_setup`, which the call at line 8 runs"
    ; "own_function_called"
)]
#[test_case(
    "import os\n\n\ndef _inner():\n    os.chdir(\"/\")\n\n\ndef _outer():\n    _inner()\n\n\n_outer()\n",
    "`pkg/target.py:5` process-call: calls `os.chdir` in `_outer`, which the call at line 12 runs"
    ; "own_function_two_levels_deep"
)]
#[test_case(
    "import atexit\n\n\ndef _ping(count):\n    if count:\n        _pong(count - 1)\n\n\n\
     def _pong(count):\n    atexit.register(print)\n    _ping(count)\n\n\n_ping(2)\n",
    "`pkg/target.py:10` process-call: calls `atexit.register` in `_ping`, which the call at line 14 runs"
    ; "own_functions_calling_each_other"
)]
#[test_case(
    "import sys\n\n\nclass Registry:\n    def install(self):\n        sys.path.append(\"x\")\n\n\n\
     REGISTRY = Registry()\nREGISTRY.install()\n",
    "`pkg/target.py:6` process-call: calls `sys.path.append` in `Registry.install`, which the call at line 10 runs"
    ; "own_method_through_an_instance"
)]
#[test_case(
    "import sys\n\n\nclass Registry:\n    @staticmethod\n    def install():\n        sys.path.append(\"x\")\n\n\n\
     Registry.install()\n",
    "`pkg/target.py:7` process-call: calls `sys.path.append` in `Registry.install`, which the call at line 10 runs"
    ; "own_method_through_its_class"
)]
#[test_case(
    "import os\n\n\nclass Config:\n    def __init__(self):\n        os.environ[\"X\"] = \"1\"\n\n\nCONFIG = Config()\n",
    "`pkg/target.py:6` imported-module-assignment: sets `os.environ[...]` in `Config.__init__`, which the call at line 9 runs"
    ; "own_class_built"
)]
#[test_case(
    "import atexit\n\n\ndef register(function):\n    atexit.register(function)\n    return function\n\n\n\
     @register\ndef cleanup():\n    pass\n",
    "`pkg/target.py:5` process-call: calls `atexit.register` in `register`, which the call at line 9 runs"
    ; "own_decorator_applied"
)]
#[test_case(
    "import os\n\n\ndef _setup():\n    os.chdir(\"/\")\n\n\n_setup()\n_setup()\n",
    "`pkg/target.py:5` process-call: calls `os.chdir` in `_setup`, which the call at line 8 runs"
    ; "own_function_called_twice"
)]
#[test_case(
    "import warnings\n\n\ndef quiet():\n    warnings.simplefilter(\"ignore\")\n\n\nwith warnings.catch_warnings():\n    \
     quiet()\n\nquiet()\n",
    "`pkg/target.py:5` process-call: calls `warnings.simplefilter` in `quiet`, which the call at line 11 runs"
    ; "own_function_called_inside_then_outside_catch_warnings"
)]
#[test_case(
    "import warnings\n\n\ndef quiet():\n    warnings.simplefilter(\"ignore\")\n\n\nquiet()\n\n\
     with warnings.catch_warnings():\n    quiet()\n",
    "`pkg/target.py:5` process-call: calls `warnings.simplefilter` in `quiet`, which the call at line 8 runs"
    ; "own_function_called_outside_then_inside_catch_warnings"
)]
#[test_case(
    "import warnings\n\n\ndef quiet():\n    warnings.simplefilter(\"ignore\")\n\n\ndef guarded():\n    \
     with warnings.catch_warnings():\n        quiet()\n\n\nguarded()\nquiet()\n",
    "`pkg/target.py:5` process-call: calls `warnings.simplefilter` in `quiet`, which the call at line 14 runs"
    ; "own_function_called_under_catch_warnings_in_another"
)]
#[test_case(
    "import atexit\n\n\ndef helper():\n    pass\n\n\ndef setup():\n    helper()\n\n\nsetup()\n\n\n\
     def helper():\n    atexit.register(print)\n\n\nsetup()\n",
    "`pkg/target.py:16` process-call: calls `atexit.register` in `setup`, which the call at line 19 runs"
    ; "own_function_rebound_between_calls"
)]
#[test_case(
    "import atexit\n\n\ndef on_exit(label):\n    def deco(function):\n        atexit.register(function)\n        \
     return function\n\n    return deco\n\n\n@on_exit(\"bye\")\ndef bye():\n    pass\n",
    "`pkg/target.py:6` process-call: calls `atexit.register` in `on_exit.deco`, which the call at line 12 runs"
    ; "own_decorator_factory"
)]
#[test_case(
    "import atexit\n\n\nclass Plugin:\n    def setup(self):\n        self.install()\n\n    def install(self):\n        \
     atexit.register(print)\n\n\nPLUGIN = Plugin()\nPLUGIN.setup()\n",
    "`pkg/target.py:9` process-call: calls `atexit.register` in `Plugin.setup`, which the call at line 13 runs"
    ; "own_method_through_self"
)]
#[test_case(
    "import atexit\n\n\nclass Base:\n    def __init__(self):\n        atexit.register(print)\n\n\nclass Plugin(Base):\n    \
     pass\n\n\nPLUGIN = Plugin()\n",
    "`pkg/target.py:6` process-call: calls `atexit.register` in `Base.__init__`, which the call at line 13 runs"
    ; "own_inherited_init"
)]
#[test_case(
    "import atexit\n\n\nclass Base:\n    def install(self):\n        atexit.register(print)\n\n\nclass Plugin(Base):\n    \
     pass\n\n\nPLUGIN = Plugin()\nPLUGIN.install()\n",
    "`pkg/target.py:6` process-call: calls `atexit.register` in `Base.install`, which the call at line 14 runs"
    ; "own_inherited_method"
)]
#[test_case(
    "import atexit\n\n\nclass Base:\n    def __init__(self):\n        atexit.register(print)\n\n\nclass Plugin(Base):\n    \
     def __init__(self):\n        super().__init__()\n\n\nPLUGIN = Plugin()\n",
    "`pkg/target.py:6` process-call: calls `atexit.register` in `Plugin.__init__`, which the call at line 14 runs"
    ; "own_super_init"
)]
#[test_case(
    "import atexit\n\n\nclass Plugin:\n    @classmethod\n    def setup(cls):\n        cls.install()\n\n    \
     @classmethod\n    def install(cls):\n        atexit.register(print)\n\n\nPlugin.setup()\n",
    "`pkg/target.py:11` process-call: calls `atexit.register` in `Plugin.setup`, which the call at line 14 runs"
    ; "own_classmethod_through_cls"
)]
#[test_case(
    "import atexit\n\n\nclass A:\n    def go(self):\n        pass\n\n\nclass B(A):\n    def go(self):\n        \
     atexit.register(print)\n\n\nclass C(A):\n    pass\n\n\nclass D(C, B):\n    pass\n\n\nD().go()\n",
    "`pkg/target.py:11` process-call: calls `atexit.register` in `B.go`, which the call at line 22 runs"
    ; "own_method_in_c3_order"
)]
#[test_case(
    "import atexit\n\n\nclass Base(object):\n    def __init__(self):\n        atexit.register(print)\n\n\n\
     class Plugin(Base):\n    pass\n\n\nPLUGIN = Plugin()\n",
    "`pkg/target.py:6` process-call: calls `atexit.register` in `Base.__init__`, which the call at line 13 runs"
    ; "own_base_of_object"
)]
#[test_case(
    "import atexit\n\n\ndef run(count):\n    hook(count)\n    again(count)\n\n\ndef hook(count):\n    \
     atexit.register(print)\n    if count:\n        run(count - 1)\n\n\ndef again(count):\n    hook(count)\n\n\nrun(1)\n",
    "`pkg/target.py:10` process-call: calls `atexit.register` in `run`, which the call at line 19 runs"
    ; "own_cycle_member_reached_again"
)]
#[test_case("exec(\"X = 1\")\n", "`pkg/target.py:1` exec-call: calls `builtins.exec`" ; "exec_of_a_literal")]
#[test_case("CODE = compile(__doc__, \"x\", \"exec\")\nexec(CODE)\n", "`pkg/target.py:2` exec-call: calls `builtins.exec`" ; "exec_of_compiled_code")]
#[test_case("VALUE = eval(__doc__)\n", "`pkg/target.py:1` exec-call: calls `builtins.eval`" ; "eval_of_a_computed_string")]
#[test_case(
    "def build(source):\n    exec(source)\n\n\nbuild(__doc__)\n",
    "`pkg/target.py:2` exec-call: calls `builtins.exec` in `build`, which the call at line 5 runs"
    ; "exec_in_a_function_the_load_calls"
)]
#[test_case("import os\n\nos.chroot(\"/srv\")\n", "`pkg/target.py:3` chroot-call: calls `os.chroot`" ; "chroot")]
#[test_case("import posix\n\nposix.chroot(\"/srv\")\n", "`pkg/target.py:3` chroot-call: calls `posix.chroot`" ; "chroot_of_posix")]
#[test_case(
    "from os import chroot\n\n\ndef jail():\n    chroot(\"/srv\")\n\n\njail()\n",
    "`pkg/target.py:5` chroot-call: calls `os.chroot` in `jail`, which the call at line 8 runs"
    ; "chroot_in_a_function_the_load_calls"
)]
#[test_case(
    "class Handle:\n    def __del__(self):\n        pass\n\n\nHANDLE = Handle()\n",
    "`pkg/target.py:6` custom-finalizer: makes an instance of `pkg.target.Handle`, whose `__del__` runs when it is \
     collected"
    ; "finalizer_instance_bound"
)]
#[test_case(
    "class Base:\n    def __del__(self):\n        pass\n\n\nclass Handle(Base):\n    pass\n\n\nHandle()\n",
    "`pkg/target.py:10` custom-finalizer: makes an instance of `pkg.target.Handle`, whose `__del__` runs when it is \
     collected"
    ; "finalizer_of_an_own_base"
)]
#[test_case(
    "class Handle:\n    def __del__(self):\n        pass\n\n\ndef make():\n    return Handle()\n\n\nHANDLE = make()\n",
    "`pkg/target.py:7` custom-finalizer: makes an instance of `pkg.target.Handle`, whose `__del__` runs when it is \
     collected in `make`, which the call at line 10 runs"
    ; "finalizer_instance_in_a_function_the_load_calls"
)]
#[test_case("import os\n\nenv = os.environ\nenv[\"X\"] = \"1\"\n", "`pkg/target.py:4` imported-module-assignment: sets `os.environ[...]`" ; "write_through_a_variable")]
#[test_case("import sys\n\npath = sys.path\npath.insert(0, \"x\")\n", "`pkg/target.py:4` process-call: calls `sys.path.insert`" ; "method_through_a_variable")]
#[test_case("import atexit\n\nregister = atexit.register\nregister(print)\n", "`pkg/target.py:4` process-call: calls `atexit.register`" ; "function_through_a_variable")]
#[test_case("import os\nimport sys\n\nenv, path = os.environ, sys.path\nenv[\"X\"] = \"1\"\n", "`pkg/target.py:5` imported-module-assignment: sets `os.environ[...]`" ; "write_through_an_unpacked_variable")]
#[test_case("import sys\n\nsetattr(sys, \"dont_write_bytecode\", True)\n", "`pkg/target.py:3` imported-module-assignment: sets `sys.dont_write_bytecode`" ; "setattr_with_a_literal_name")]
#[test_case("import sys\n\ndelattr(sys, \"ps1\")\n", "`pkg/target.py:3` imported-module-assignment: deletes `sys.ps1`" ; "delattr_with_a_literal_name")]
#[test_case("import sys\n\ngetattr(sys.path, \"insert\")(0, \"x\")\n", "`pkg/target.py:3` process-call: calls `sys.path.insert`" ; "method_read_through_getattr")]
#[test_case("import importlib\n\nimportlib.import_module(\"atexit\").register(print)\n", "`pkg/target.py:3` process-call: calls `atexit.register`" ; "function_of_an_imported_module")]
#[test_case("import os\n\n(lambda: os.environ.setdefault(\"X\", \"1\"))()\n", "`pkg/target.py:3` process-call: calls `os.environ.setdefault`" ; "lambda_called_at_once")]
#[test_case("import logging\n\nlogging.getLogger(\"x\").setLevel(logging.DEBUG)\n", "`pkg/target.py:3` logger-change: calls `logging.Logger.setLevel`" ; "logger_level")]
#[test_case("import logging\n\nlog = logging.getLogger(\"x\")\nlog.addHandler(logging.StreamHandler())\n", "`pkg/target.py:4` logger-change: calls `logging.Logger.addHandler`" ; "logger_handler")]
#[test_case("import logging\n\nlog = logging.getLogger(\"x\")\nlog.propagate = False\n", "`pkg/target.py:4` logger-change: sets `logging.Logger.propagate`" ; "logger_propagation")]
#[test_case("import logging\n\nlogging.getLogger().removeHandler(HANDLER)\n", "`pkg/target.py:3` logger-change: calls `logging.Logger.removeHandler`" ; "logger_handler_removed")]
#[test_case("import logging\n\nlogging.getLogger().addHandler(HANDLER)\n", "`pkg/target.py:3` logger-change: calls `logging.Logger.addHandler`" ; "logger_handler_held_in_a_name")]
#[test_case("import os\n\n\nclass N:\n    def __add__(self, other):\n        os.environ[\"X\"] = \"1\"\n        return 1\n\n\nX = N() + 1\n", "`pkg/target.py:6` imported-module-assignment: sets `os.environ[...]` in `N.__add__`, which the call at line 10 runs" ; "own_operator")]
#[test_case("import os\n\n\nclass F:\n    def __call__(self):\n        os.environ[\"X\"] = \"1\"\n\n\nf = F()\nf()\n", "`pkg/target.py:6` imported-module-assignment: sets `os.environ[...]` in `F.__call__`, which the call at line 10 runs" ; "own_instance_called")]
#[test_case("import os\n\n\nclass C:\n    @property\n    def p(self):\n        os.environ[\"X\"] = \"1\"\n        return 1\n\n\nX = C().p\n", "`pkg/target.py:7` imported-module-assignment: sets `os.environ[...]` in `C.p`, which the call at line 11 runs" ; "own_property")]
#[test_case("import dataclasses\nimport os\n\n\n@dataclasses.dataclass\nclass D:\n    def __post_init__(self):\n        os.environ[\"X\"] = \"1\"\n\n\nD()\n", "`pkg/target.py:8` imported-module-assignment: sets `os.environ[...]` in `D.__post_init__`, which the call at line 11 runs" ; "own_post_init")]
#[test_case("import os\n\n\nclass Base:\n    def __init_subclass__(cls):\n        os.environ[\"X\"] = \"1\"\n\n\nclass Sub(Base):\n    pass\n", "`pkg/target.py:6` imported-module-assignment: sets `os.environ[...]` in `Base.__init_subclass__`, which the call at line 9 runs" ; "own_init_subclass")]
#[test_case("import os\n\n\nclass Meta(type):\n    def __new__(mcs, name, bases, ns):\n        os.environ[\"X\"] = \"1\"\n        return super().__new__(mcs, name, bases, ns)\n\n\nclass C(metaclass=Meta):\n    pass\n", "`pkg/target.py:6` imported-module-assignment: sets `os.environ[...]` in `Meta.__new__`, which the call at line 10 runs" ; "own_metaclass")]
#[test_case("import os\n\n\nclass D:\n    def __set_name__(self, owner, name):\n        os.environ[\"X\"] = \"1\"\n\n\nclass C:\n    x = D()\n", "`pkg/target.py:6` imported-module-assignment: sets `os.environ[...]` in `D.__set_name__`, which the call at line 10 runs" ; "own_set_name")]
#[test_case("import os\n\n\ndef setup():\n    os.environ[\"X\"] = \"1\"\n\n\nrun = setup\nrun()\n", "`pkg/target.py:5` imported-module-assignment: sets `os.environ[...]` in `run`, which the call at line 9 runs" ; "own_function_through_a_variable")]
#[test_case("import os\n\n\ndef setup(env=os.environ):\n    env[\"X\"] = \"1\"\n\n\nsetup()\n", "`pkg/target.py:5` imported-module-assignment: sets `os.environ[...]` in `setup`, which the call at line 8 runs" ; "own_function_default")]
#[test_case("import os\nimport textwrap\n\n\nclass T:\n    def expandtabs(self):\n        os.environ[\"X\"] = \"1\"\n        return \"\"\n\n\ntextwrap.dedent(T())\n", "`pkg/target.py:7` imported-module-assignment: sets `os.environ[...]` in `T.expandtabs`, which the call at line 11 runs" ; "any_method_of_an_own_instance_a_python_function_takes")]
#[test_case("import os\nimport textwrap\n\n\nclass T(Exception):\n    def expandtabs(self):\n        os.environ[\"X\"] = \"1\"\n        return \"\"\n\n\ntextwrap.dedent(T())\n", "`pkg/target.py:7` imported-module-assignment: sets `os.environ[...]` in `T.expandtabs`, which the call at line 11 runs" ; "any_method_of_an_own_instance_with_an_outside_base")]
#[test_case("import functools\n\nfrom pkg.lib import Ordered\n\nfunctools.total_ordering(Ordered)\n", "`pkg/target.py:5` imported-var-argument: calls `functools.total_ordering` on `pkg.lib.Ordered`, which sets its attributes" ; "total_ordering_of_an_imported_class")]
#[test_case(
    "import functools\n\nfrom pkg.lib import run\n\n\ndef mine():\n    pass\n\n\nfunctools.wraps(mine)(run)\n",
    "`pkg/target.py:10` imported-var-argument: calls `functools.wraps` on `pkg.lib.run`, which sets its attributes"
    ; "wraps_applied_to_an_imported_function"
)]
#[test_case(
    "import functools\n\nfrom pkg.lib import run\n\n\ndef mine():\n    pass\n\n\nfunctools.update_wrapper(run, mine)\n",
    "`pkg/target.py:10` imported-var-argument: calls `functools.update_wrapper` on `pkg.lib.run`, which sets its attributes"
    ; "update_wrapper_of_an_imported_function"
)]
#[test_case("from abc import abstractmethod\n\nfrom pkg.lib import run\n\nabstractmethod(run)\n", "`pkg/target.py:5` imported-var-argument: calls `abc.abstractmethod` on `pkg.lib.run`, which sets its attributes" ; "abstractmethod_of_an_imported_function")]
#[test_case("import typing\n\nfrom pkg.lib import Sealed\n\n\ndef seal():\n    typing.final(Sealed)\n\n\nseal()\n", "`pkg/target.py:7` imported-var-argument: calls `typing.final` on `pkg.lib.Sealed`, which sets its attributes in `seal`, which the call at line 10 runs" ; "final_of_an_imported_class_in_an_own_function")]
// The shapes the PyPI corpus survey found, reduced: each stands for modules of released packages.
#[test_case("from pkg import safe\n\nsafe.FLAG = LOCAL = True\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.FLAG`" ; "chained_assignment_targets")]
#[test_case("from pkg.safe import HANDLES\n\nHANDLES.open.argtypes = []\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.HANDLES.open.argtypes`" ; "nested_attribute_of_an_imported_object")]
#[test_case("import pkg.safe\n\npkg.safe.FLAG = True\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.safe.FLAG`" ; "dotted_module_attribute_write")]
#[test_case("from pkg.lib import touch\n\ntouch.__module__ = \"pkg\"\n", "`pkg/target.py:3` imported-module-assignment: sets `pkg.lib.touch.__module__`" ; "attribute_of_an_imported_function")]
#[test_case("import sys\n\nfor index in range(1):\n    del sys.meta_path[index]\n", "`pkg/target.py:4` imported-module-assignment: deletes `sys.meta_path[...]`" ; "item_delete_in_a_loop")]
#[test_case("import sys\n\nsys.modules.update({\"other\": sys})\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_updated")]
#[test_case("import sys\n\nLOADED = \"other\" in sys.modules\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_membership_test")]
#[test_case("import sys\n\nsys.modules[__name__ + \".child\"] = sys\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_entry_under_the_own_name")]
#[test_case("import sys\n\nPATH = sys.modules[\"other\"].__path__\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_read_of_another_entry")]
#[test_case("import sys\n\nfor name in list(sys.modules):\n    pass\n", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "sys_modules_iterated")]
#[test_case("import locale\n\nAT_IMPORT = locale.setlocale(locale.LC_ALL)\n", "`pkg/target.py:3` process-call: calls `locale.setlocale`" ; "process_call_in_an_assignment")]
#[test_case("import os\n\ntry:\n    os.chdir(\"/\")\nexcept OSError:\n    pass\n", "`pkg/target.py:4` process-call: calls `os.chdir`" ; "process_call_in_a_try_body")]
#[test_case(
    "import atexit\n\ntry:\n    import json\nexcept ImportError:\n    pass\nelse:\n    atexit.register(print)\n",
    "`pkg/target.py:8` process-call: calls `atexit.register`"
    ; "process_call_in_a_try_else"
)]
#[test_case(
    "import functools\n\n\nclass Base:\n    pass\n\n\n@functools.partial(print, Base.__subclasses__())\ndef handler():\n    pass\n",
    "`pkg/target.py:8` subclasses-access: calls `Base.__subclasses__()`"
    ; "subclasses_call_in_a_decorator_argument"
)]
fn side_effect_lazy_import_reports_effect(target: &str, effects: &str) {
    assert_eq!(target_reports(target), [deferred_target(effects)]);
}

// Each report of the three lazy rules on a lazy import of `pkg.target`, whose source is `target`, so a row also shows
// the detector that found each change and that the other two rules stay silent.
fn target_reports(target: &str) -> Vec<String> {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/target.py", target),
    ]);
    lazy_reports(root.path(), "SMP318,SMP319,SMP320", &["--no-cache"])
}

#[test_case("from pkg.store import ITEMS\n\nITEMS.append(1)\n", "`pkg/target.py:3` imported-module-assignment: calls `append` on `pkg.store.ITEMS`, which changes it in place" ; "append_on_a_from_import")]
#[test_case("import pkg.store\n\npkg.store.ITEMS.append(1)\n", "`pkg/target.py:3` imported-module-assignment: calls `append` on `pkg.store.ITEMS`, which changes it in place" ; "append_on_a_module_attribute")]
#[test_case("from pkg.store import TABLE\n\nTABLE.update(k=1)\n", "`pkg/target.py:3` imported-module-assignment: calls `update` on `pkg.store.TABLE`, which changes it in place" ; "update_of_an_annotated_dict")]
#[test_case("from pkg.store import TABLE\n\nTABLE.__setitem__(\"k\", 1)\n", "`pkg/target.py:3` imported-module-assignment: calls `__setitem__` on `pkg.store.TABLE`, which changes it in place" ; "dunder_setitem")]
#[test_case("from pkg.store import TABLE\n\nTABLE.setdefault(\"k\", [])\n", "`pkg/target.py:3` imported-module-assignment: calls `setdefault` on `pkg.store.TABLE`, which changes it in place" ; "setdefault")]
#[test_case("from pkg.store import SEEN\n\nSEEN.add(3)\n", "`pkg/target.py:3` imported-module-assignment: calls `add` on `pkg.store.SEEN`, which changes it in place" ; "add_to_a_comprehension")]
#[test_case("from pkg.store import NESTED\n\nNESTED[\"a\"].append(2)\n", "`pkg/target.py:3` imported-module-assignment: calls `append` on `pkg.store.NESTED[...]`, which changes it in place" ; "append_on_an_item")]
#[test_case("from pkg.store import ITEMS\n\nlist(map(ITEMS.append, [1]))\n", "`pkg/target.py:3` imported-module-assignment: calls `append` on `pkg.store.ITEMS`, which changes it in place" ; "bound_method_mapped")]
#[test_case("from pkg.store import ITEMS\n\nX = sorted([1], key=ITEMS.append)\n", "`pkg/target.py:3` imported-module-assignment: calls `append` on `pkg.store.ITEMS`, which changes it in place" ; "bound_method_as_a_sort_key")]
#[test_case("from pkg.store import ITEMS\n\n[ITEMS.append(n) for n in range(2)]\n", "`pkg/target.py:3` imported-module-assignment: calls `append` on `pkg.store.ITEMS`, which changes it in place" ; "append_in_a_comprehension")]
#[test_case("from pkg.store import ITEMS\n\n\nclass Plugin:\n    ITEMS.append(1)\n", "`pkg/target.py:5` imported-module-assignment: calls `append` on `pkg.store.ITEMS`, which changes it in place" ; "append_in_a_class_body")]
#[test_case("from pkg.store import ITEMS\n\n\n@ITEMS.append\ndef handler():\n    pass\n", "`pkg/target.py:4` imported-module-assignment: calls `append` on `pkg.store.ITEMS`, which changes it in place" ; "bound_method_as_a_decorator")]
#[test_case("from pkg.store import ITEMS\n\n\ndef add(item):\n    ITEMS.extend([item])\n\n\nadd(1)\n", "`pkg/target.py:5` imported-module-assignment: calls `extend` on `pkg.store.ITEMS`, which changes it in place in `add`, which the call at line 8 runs" ; "extend_in_a_function_the_load_calls")]
#[test_case("from pkg.store import ITEMS\n\nITEMS += [1]\n", "`pkg/target.py:3` imported-module-assignment: calls `__iadd__` on `pkg.store.ITEMS`, which changes it in place" ; "augmented_add_to_a_from_import")]
#[test_case("from pkg.store import TABLE\n\nTABLE |= {\"k\": 1}\n", "`pkg/target.py:3` imported-module-assignment: calls `__ior__` on `pkg.store.TABLE`, which changes it in place" ; "augmented_or_to_a_from_import")]
#[test_case("from pkg.store import SEEN\n\nSEEN -= {1}\n", "`pkg/target.py:3` imported-module-assignment: calls `__isub__` on `pkg.store.SEEN`, which changes it in place" ; "augmented_difference_of_a_set")]
fn side_effect_lazy_import_reports_a_change_to_another_modules_container(target: &str, effects: &str) {
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/store.py", CONTAINERS), ("pkg/target.py", target)];
    assert_eq!(side_effects_of(&files), [deferred_target(effects)]);
    assert_eq!(uncertain_of("", "SMP319", &files), Vec::<String>::new());
}

// A method of the same name on a module, on a variable bound to anything but a display, or on what the run does not
// read may change nothing; a read-only method changes nothing.
#[test_case("from pkg import store\n\nstore.clear()\n" ; "function_of_a_module")]
#[test_case("from pkg.store import made\n\nmade.append(1)\n" ; "variable_a_call_made")]
#[test_case("from pkg.store import mixed\n\nmixed.append(1)\n" ; "variable_bound_to_a_display_and_a_call")]
#[test_case("from pkg.store import ITEMS\n\nITEMS.copy()\n" ; "read_only_method")]
#[test_case("from json import decoder\n\ndecoder.clear()\n" ; "outside_the_run")]
#[test_case("from pkg.store import made\n\nmade += [1]\n" ; "augmented_variable_a_call_made")]
#[test_case("from pkg.store import ITEMS\n\nlocal = ITEMS + [1]\n" ; "operation_that_makes_a_new_list")]
fn side_effect_lazy_import_leaves_a_method_of_no_container(target: &str) {
    let store = format!("{CONTAINERS}made = list()\nmixed = []\nmixed = list()\n\n\ndef clear():\n    pass\n");
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/store.py", store.as_str()), ("pkg/target.py", target)];
    assert_eq!(side_effects_of(&files), Vec::<String>::new());
}

const DISPATCH: &str = "import abc\nimport functools\n\n\n@functools.singledispatch\ndef render(value):\n    \
                        return value\n\n\nclass Plugin(abc.ABC):\n    pass\n\n\nclass Abstract(metaclass=abc.ABCMeta):\n    \
                        pass\n\n\nclass Own:\n    @classmethod\n    def register(cls, item):\n        return item\n";

// A `register` that a singledispatch function or an abstract class takes from the standard library adds to what the
// object dispatches on or counts as its subclass, for every module that uses it.
#[test_case("from pkg.lib import render\n\n\n@render.register(int)\ndef _(value):\n    return value\n", "`pkg/target.py:4` imported-module-assignment: calls `register` on `pkg.lib.render`, which changes it in place" ; "singledispatch_register_as_a_decorator")]
#[test_case("from pkg.lib import Plugin\n\nPlugin.register(int)\n", "`pkg/target.py:3` imported-module-assignment: calls `register` on `pkg.lib.Plugin`, which changes it in place" ; "abc_register")]
#[test_case("from pkg.lib import Abstract\n\nAbstract.register(int)\n", "`pkg/target.py:3` imported-module-assignment: calls `register` on `pkg.lib.Abstract`, which changes it in place" ; "metaclass_member_called_through_the_class")]
#[test_case("from pkg import lib\n\nlib.Plugin.register(int)\n", "`pkg/target.py:3` imported-module-assignment: calls `register` on `pkg.lib.Plugin`, which changes it in place" ; "register_through_a_module_attribute")]
fn side_effect_lazy_import_reports_a_registration_on_another_modules_object(target: &str, effects: &str) {
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/lib.py", DISPATCH), ("pkg/target.py", target)];
    assert_eq!(side_effects_of(&files), [deferred_target(effects)]);
    assert_eq!(uncertain_of("", "SMP319", &files), Vec::<String>::new());
}

// A class that defines its own `register` runs that method, which SMP319 judges, and a name the run does not bind is
// no object of it.
#[test_case("from pkg.lib import Own\n\nOwn.register(int)\n" ; "own_register")]
#[test_case("from pkg import lib\n\nlib.missing.register(int)\n" ; "unbound_name")]
fn side_effect_lazy_import_leaves_a_register_of_no_dispatching_object(target: &str) {
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/lib.py", DISPATCH), ("pkg/target.py", target)];
    assert_eq!(side_effects_of(&files), Vec::<String>::new());
}

#[test_case("import os\n\nenv = os.environ.copy()\nenv[\"X\"] = \"1\"\n" ; "write_to_a_copy")]
#[test_case(
    "import functools\n\n\ndef mine():\n    pass\n\n\ndef other():\n    pass\n\n\nfunctools.wraps(mine)(other)\n"
    ; "wraps_applied_to_an_own_function"
)]
#[test_case(
    "import os\n\n\nclass C:\n    def __reversed__(self):\n        return iter(())\n\n    def __len__(self):\n        \
     os.environ[\"X\"] = \"1\"\n        return 0\n\n\nX = reversed(C())\n"
    ; "reversed_of_an_own_class_with_its_method"
)]
#[test_case("import os\n\nenv = os.environ\nenv = {}\nenv[\"X\"] = \"1\"\n" ; "variable_rebound")]
#[test_case("X = object().__class__()\n" ; "class_of_a_call")]
#[test_case("class Hub:\n    def addHandler(self, handler):\n        pass\n\n\nHub().addHandler(1)\n" ; "handler_added_to_another_object")]
#[test_case("X = getattr(object(), \"real\")\n" ; "getattr_of_an_unnamed_object")]
#[test_case("import os\n\n(lambda env: env.setdefault(\"X\", \"1\"))({})\n" ; "lambda_with_parameters")]
#[test_case("import os\n\n\nclass C:\n    def p(self):\n        os.environ[\"X\"] = \"1\"\n\n\nX = C().p\n" ; "own_method_read")]
#[test_case("import os\n\n\nclass D:\n    def __init__(self):\n        pass\n\n\nD()\n" ; "own_class_without_post_init")]
#[test_case("import functools\n\n\n@functools.total_ordering\nclass Ordered:\n    pass\n" ; "total_ordering_decorating_an_own_class")]
#[test_case("import functools\n\n\nclass Ordered:\n    pass\n\n\nOrdered = functools.total_ordering(Ordered)\n" ; "total_ordering_of_an_own_class")]
#[test_case("import typing\n\n\ndef make():\n    class Sealed:\n        pass\n\n    return typing.final(Sealed)\n\n\nmake()\n" ; "final_of_a_class_an_own_function_defines")]
fn side_effect_lazy_import_leaves_through_a_name(target: &str) {
    assert_eq!(target_reports(target), Vec::<String>::new());
}

// Each function calls the next and the module calls every one, so following each call afresh would walk the chain's
// bodies quadratically often; every body is walked once. Following the first call nests the whole chain, deeper than a
// thread's stack holds.
#[test]
fn side_effect_lazy_import_follows_a_long_call_chain_once() {
    let count = 20000;
    let mut target = String::from("import atexit\n");
    for at in 0..count - 1 {
        write!(target, "\n\ndef f{at}():\n    f{}()\n", at + 1).expect("write to a string");
    }
    write!(target, "\n\ndef f{}():\n    atexit.register(print)\n\n\n", count - 1).expect("write to a string");
    for at in 0..count {
        writeln!(target, "f{at}()").expect("write to a string");
    }
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/target.py", &target)];
    let effects = ["f0", "f1", "f10", "f100", "f1000"].map(|function| {
        let call = 4 * count + 4 + function[1..].parse::<usize>().expect("numbered");
        format!(
            "`pkg/target.py:{}` process-call: calls `atexit.register` in `{function}`, which the call at line {call} runs",
            4 * count + 1
        )
    });
    let effects = format!("{} (+{} more)", effects.join("; "), count - 5);
    assert_eq!(side_effects_of(&files), [deferred_target(&effects)]);
}

#[test_case(
    "lazy import pkg.target\n",
    "import atexit\n\nif __name__ == \"__main__\" and not __package__:\n    atexit.register(print)\n"
    ; "compound_main_guard"
)]
#[test_case(
    "lazy import pkg.target\n",
    "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    import os\n\n    os.environ[\"K\"] = \"v\"\n"
    ; "type_checking_block"
)]
#[test_case("lazy import pkg.target\n", "import atexit\n\n\ndef bye():\n    atexit.register(print)\n" ; "function_body")]
#[test_case("lazy import pkg.target\n", "import atexit\n\nHOOK = lambda: atexit.register(print)\n" ; "lambda_body")]
#[test_case(
    "lazy import pkg.target\n",
    "import sys\n\nif sys.version_info < (3, 15):\n    sys.setrecursionlimit(10)\n"
    ; "version_branch_before_lazy_imports"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import sys\n\nif sys.version_info >= (3, 15):\n    pass\nelse:\n    sys.setrecursionlimit(10)\n"
    ; "version_else_before_lazy_imports"
)]
#[test_case("lazy import pkg.target\n", "import atexit\n\nif True:\n    pass\nelse:\n    atexit.register(print)\n" ; "branch_after_a_true_test")]
#[test_case("lazy import pkg.target\n", "import atexit\n\nif 0:\n    atexit.register(print)\n" ; "false_literal")]
#[test_case("lazy import pkg.target\n", "import sys\n\nsys.modules[__name__] = object()\n" ; "own_entry")]
#[test_case(
    "lazy import pkg.target\n",
    "import atexit\n\nfrom other import Mixin\n\n\nclass Base:\n    def go(self):\n        atexit.register(print)\n\n\n\
     class Plugin(Mixin, Base):\n    pass\n\n\nPlugin().go()\n"
    ; "method_another_module_may_define_first"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import atexit\n\n\nclass Plugin:\n    def setup(self):\n        self.install()\n\n    def install(self):\n        \
     atexit.register(print)\n\n\nPlugin.setup(None)\n"
    ; "receiver_of_a_method_called_on_its_class"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import atexit\n\n\nclass Base:\n    def go(self):\n        atexit.register(print)\n\n\ndef run():\n    \
     super().go()\n\n\nrun()\n"
    ; "super_outside_a_method"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import atexit\n\n\nclass Base:\n    def __init__(self):\n        atexit.register(print)\n\n\nclass Base(Base):\n    \
     pass\n\n\nBase()\n"
    ; "class_named_after_its_base"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import atexit\n\nfrom other import make\n\n\nclass Plugin(make()):\n    def __init__(self):\n        \
     atexit.register(print)\n\n\nPlugin()\n"
    ; "base_built_by_a_call"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import atexit\n\n\nclass A:\n    pass\n\n\nclass B(A):\n    def __init__(self):\n        atexit.register(print)\n\n\n\
     class C(A, B):\n    pass\n\n\nC()\n"
    ; "base_order_python_rejects"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import atexit\n\n\ndef make(label):\n    return lambda function: function\n\n\n@make(\"x\")\ndef run():\n    \
     atexit.register(print)\n"
    ; "decorator_factory_returning_a_lambda"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import warnings\n\nwith warnings.catch_warnings():\n    warnings.simplefilter(\"ignore\")\n    import os\n"
    ; "warnings_filter_inside_catch_warnings"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import warnings\n\nwith warnings.catch_warnings():\n    warnings.filters.insert(0, (\"ignore\", None, Warning, None, 0))\n"
    ; "warnings_filters_changed_inside_catch_warnings"
)]
#[test_case(
    "lazy import pkg.target\n",
    "from warnings import catch_warnings, filterwarnings\n\nwith memoryview(b\"x\"), catch_warnings(record=True) as caught:\n    \
     with memoryview(b\"x\"):\n        filterwarnings(\"error\")\n"
    ; "warnings_filter_nested_in_catch_warnings"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import sys\nimport types\n\nmodule = types.ModuleType(\"x\")\nsys.modules[module.__name__] = module\n"
    ; "own_entry_through_a_name"
)]
#[test_case("lazy import pkg.target\n", "ITEMS = []\nITEMS.append(1)\nCONFIG = {}\nCONFIG[\"a\"] = 1\n" ; "local_names")]
#[test_case("lazy import pkg.target\n", "import os\n\nos = object()\nos.flag = 1\n" ; "rebound_import")]
#[test_case("lazy import pkg.target\n", "import os\n\nCWD = os.getcwd()\n" ; "harmless_call")]
#[test_case("lazy import pkg.target\n", "import re\n\nMATCH = re.match(\"a\", \"a\")\nSTART = MATCH.start()\n" ; "start_of_another_object")]
#[test_case(
    "lazy import pkg.target\n",
    "from threading import Thread\n\nWORKER = Thread(target=print)\nWORKER = object()\nWORKER.start()\n"
    ; "thread_name_rebound"
)]
#[test_case("lazy import pkg.target\n", "import functools\n\n\n@functools.cache\ndef value():\n    return 1\n" ; "other_decorator")]
#[test_case("lazy import pkg.target\n", "class Base:\n    pass\n\n\ndef walk():\n    return Base.__subclasses__()\n" ; "subclasses_in_a_function")]
#[test_case("import pkg.writer\n\nlazy import pkg.target\n", "import pkg.writer\n" ; "what_the_importer_loads_eagerly")]
#[test_case("lazy import json\n", "" ; "standard_library")]
#[test_case("lazy import missing_module\n", "" ; "unresolved")]
#[test_case("import pkg.target\n", "import atexit\n\natexit.register(print)\n" ; "eager_import")]
#[test_case(
    "__lazy_modules__ = [\"pkg.target\"]\n\ntry:\n    import pkg.target\nexcept ImportError:\n    pass\n",
    "import atexit\n\natexit.register(print)\n"
    ; "try_body"
)]
#[test_case(
    "import pkg.target\n\n__lazy_modules__ = [\"pkg.target\"]\n",
    "import atexit\n\natexit.register(print)\n"
    ; "import_above_the_list"
)]
#[test_case(
    "__lazy_modules__ = make()\n\nimport pkg.target\n",
    "import atexit\n\natexit.register(print)\n"
    ; "list_not_literal"
)]
#[test_case(
    "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    lazy import pkg.target\n",
    "import atexit\n\natexit.register(print)\n"
    ; "lazy_import_for_type_checkers"
)]
#[test_case("if False:\n    lazy import pkg.target\n", "import atexit\n\natexit.register(print)\n" ; "lazy_import_never_run")]
#[test_case(
    "import sys\n\nif sys.platform == \"win32\":\n    pass\nelif False:\n    lazy import pkg.target\n",
    "import atexit\n\natexit.register(print)\n"
    ; "lazy_import_in_a_branch_never_run"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import os\nfrom typing import TYPE_CHECKING\n\n\ndef _setup():\n    if TYPE_CHECKING:\n        os.chdir(\"/\")\n\n\n_setup()\n"
    ; "own_function_effect_for_type_checkers"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import os\n\n\ndef _setup():\n    if __name__ == \"__main__\":\n        os.chdir(\"/\")\n\n\n_setup()\n"
    ; "own_function_effect_behind_a_main_guard"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import os\n\n\ndef _setup(os):\n    os.environ[\"X\"] = \"1\"\n\n\n_setup(None)\n"
    ; "own_function_parameter_shadowing_an_import"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import os\n\n\ndef _setup():\n    os = None\n    os.chdir(\"/\")\n\n\n_setup()\n"
    ; "own_function_local_shadowing_an_import"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import os\n\n\ndef _setup():\n    os.chdir(\"/\")\n\n\ndef main():\n    _setup()\n"
    ; "own_function_never_called_at_load"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import os\n\n\ndef _setup():\n    os.chdir(\"/\")\n\n\n_setup = print\n_setup()\n"
    ; "own_function_rebound_before_the_call"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import os\n\n\nclass Registry:\n    def install(self):\n        return 1\n\n\nREGISTRY = Registry()\nREGISTRY.install()\nREGISTRY.missing()\n"
    ; "own_method_harmless"
)]
#[test_case("lazy import pkg.target\n", "import sys\n\nVALUE = getattr(sys, \"path\")\n" ; "literal_getattr")]
#[test_case("lazy import pkg.target\n", "def open(path):\n    return path\n\n\nopen(__file__)\n" ; "shadowed_open")]
#[test_case("lazy import pkg.target\n", "def load():\n    return open(__file__)\n" ; "open_in_a_function_never_called")]
#[test_case("lazy import pkg.target\n", "class Box:\n    pass\n\n\nfor name in (\"a\", \"b\"):\n    setattr(Box, name, 1)\n" ; "computed_setattr_on_an_own_class")]
#[test_case("lazy import pkg.target\n", "import time\n\nCLOCK = getattr(time, \"CLOCK_\" + \"BOOTTIME\", None)\n" ; "computed_getattr_on_a_stdlib_module")]
#[test_case("lazy import pkg.target\n", "import pkg.helper\n\nNAME = \"x\"\nVALUE = getattr(pkg.helper, NAME)\nOTHER = getattr(pkg, NAME)\n" ; "computed_getattr_on_a_project_module")]
#[test_case("lazy import pkg.target\n", "from os import environ\n\nNAMES = [getattr(str, name) for name in (\"upper\",)]\nVALUE = getattr(environ, NAMES[0].__name__, None)\n" ; "computed_getattr_on_builtin_and_stdlib_objects")]
#[test_case("lazy import pkg.target\n", "class Box:\n    pass\n\n\nBOX = Box()\nNAME = \"a\"\nsetattr(BOX, NAME, 1)\nVALUE = getattr(BOX, NAME)\n" ; "computed_attribute_of_an_own_instance")]
#[test_case("lazy import pkg.target\n", "class Box:\n    def fill(self, names):\n        for name in names:\n            setattr(self, name, 1)\n\n\nBox().fill([\"a\"])\n" ; "computed_setattr_on_the_receiver")]
#[test_case("lazy import pkg.target\n", "VALUE = eval(\"1 + 1\")\n" ; "eval_of_a_literal")]
#[test_case("lazy import pkg.target\n", "def exec(source):\n    return source\n\n\nexec(__doc__)\n" ; "shadowed_exec")]
#[test_case("lazy import pkg.target\n", "def build(source):\n    exec(source)\n" ; "exec_in_a_function_never_called")]
#[test_case("lazy import pkg.target\n", "class Handle:\n    def __del__(self):\n        pass\n" ; "finalizer_without_an_instance")]
#[test_case("lazy import pkg.target\n", "class Handle:\n    def __del__(self):\n        pass\n\n\ndef make():\n    return Handle()\n" ; "finalizer_instance_in_a_function_never_called")]
#[test_case("lazy import pkg.target\n", "import os\n\n\ndef jail():\n    os.chroot(\"/srv\")\n" ; "chroot_in_a_function_never_called")]
#[test_case("lazy import pkg.target\n", "try:\n    raise ValueError\nexcept ValueError:\n    pass\n" ; "raise_caught_by_its_class")]
#[test_case("lazy import pkg.target\n", "try:\n    raise ValueError\nexcept Exception:\n    pass\n" ; "raise_caught_by_exception")]
#[test_case("lazy import pkg.target\n", "try:\n    raise KeyboardInterrupt\nexcept BaseException:\n    pass\n" ; "raise_caught_by_base_exception")]
#[test_case("lazy import pkg.target\n", "try:\n    raise ValueError\nexcept:\n    pass\n" ; "raise_caught_by_a_bare_except")]
#[test_case("lazy import pkg.target\n", "try:\n    raise ValueError\nexcept (TypeError, ValueError):\n    pass\n" ; "raise_caught_by_a_tuple")]
#[test_case("lazy import pkg.target\n", "import sys\n\nif sys.platform == \"win32\":\n    raise ImportError\n" ; "raise_in_a_platform_branch")]
#[test_case("lazy import pkg.target\n", "import sys\n\nif sys.version_info >= (3, 11) or sys.platform.startswith(\"win\"):\n    raise ImportError\n" ; "raise_in_a_branch_of_platform_tests")]
#[test_case("lazy import pkg.target\n", "import sys\n\nif sys.platform in [\"win32\", \"cygwin\"]:\n    raise ImportError\n" ; "raise_in_a_branch_on_a_list_of_platforms")]
#[test_case("lazy import pkg.target\n", "import sys\n\nif sys.platform in {\"win32\", \"cygwin\"}:\n    raise ImportError\n" ; "raise_in_a_branch_on_a_set_of_platforms")]
#[test_case("lazy import pkg.target\n", "import sys\n\nif not sys.version_info[:2] in [(3, 15)]:\n    raise ImportError\n" ; "raise_in_a_negated_version_branch")]
#[test_case("lazy import pkg.target\n", "import sys\n\nif sys.version_info < (3, 16):\n    if len(sys.argv) > 1:\n        X = 1\n    raise ImportError\n" ; "raise_after_a_branch_nested_in_a_version_branch")]
#[test_case("lazy import pkg.target\n", "def check(value):\n    if value < 0:\n        raise ValueError(value)\n\n\ncheck(1)\n" ; "raise_in_a_branch_of_a_function_the_load_calls")]
#[test_case("lazy import pkg.target\n", "def check(values):\n    for value in values:\n        raise ValueError(value)\n\n\ncheck([])\n" ; "raise_in_a_loop_of_a_function_the_load_calls")]
#[test_case("lazy import pkg.target\n", "def load():\n    try:\n        import json\n    except ImportError:\n        raise RuntimeError\n\n\nload()\n" ; "raise_in_a_handler_of_a_function_the_load_calls")]
#[test_case("lazy import pkg.target\n", "def fail():\n    raise ValueError\n\n\ntry:\n    fail()\nexcept ValueError:\n    pass\n" ; "raise_in_a_function_called_in_a_try")]
#[test_case("lazy import pkg.target\n", "import sys\n\n\ndef fail():\n    raise ImportError\n\n\nif sys.platform == \"win32\":\n    fail()\n" ; "raise_in_a_function_called_in_a_platform_branch")]
#[test_case("lazy import pkg.target\n", "def fail():\n    raise ValueError\n\n\ndef run(flag):\n    if flag:\n        fail()\n\n\nrun(1)\n" ; "raise_in_a_function_called_in_a_branch_of_another")]
#[test_case("lazy import pkg.target\n", "assert True\n" ; "assert_that_always_holds")]
#[test_case("lazy import pkg.target\n", "import sys\n\nassert sys.version_info >= (3, 15)\n" ; "assert_of_the_python_version")]
#[test_case("lazy import pkg.target\n", "try:\n    assert __doc__\nexcept AssertionError:\n    pass\n" ; "assert_caught")]
#[test_case("lazy import pkg.target\n", "import platform\n\nif platform.system() == \"Linux\":\n    X = 1\nelse:\n    raise ImportError\n" ; "raise_in_the_else_of_a_platform_branch")]
#[test_case("lazy import pkg.target\n", "import sys\n\nif sys.platform == \"win32\":\n    X = 1\nelif sys.version_info < (3, 16):\n    raise ImportError\nelse:\n    raise OSError\n" ; "raise_in_a_chain_of_platform_tests")]
#[test_case("lazy import pkg.target\n", "import sys\n\ntry:\n    sys.exit(0)\nexcept SystemExit:\n    pass\n" ; "sys_exit_caught")]
#[test_case("lazy import pkg.target\n", "if __name__ == \"__main__\":\n    raise SystemExit(1)\n" ; "raise_under_the_main_guard")]
#[test_case("lazy import pkg.target\n", "try:\n    raise ValueError\nexcept Missing:\n    pass\nexcept ValueError:\n    pass\n" ; "raise_caught_after_an_unknown_handler")]
#[test_case("lazy import pkg.target\n", "try:\n    try:\n        import json\n    except ImportError:\n        raise\nexcept ImportError:\n    pass\n" ; "bare_raise_caught_again_by_its_class")]
#[test_case("lazy import pkg.target\n", "def fail():\n    raise\n\n\ntry:\n    import json\nexcept ImportError:\n    try:\n        fail()\n    except ImportError:\n        pass\n" ; "bare_raise_in_a_function_caught_again_by_its_class")]
fn side_effect_lazy_import_leaves(main: &str, target: &str) {
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/main.py", main),
        ("pkg/target.py", target),
        ("pkg/writer.py", "import atexit\n\natexit.register(print)\n"),
    ];
    assert_eq!(side_effects_of(&files), Vec::<String>::new());
}

fn reports(target: &str) -> Vec<String> {
    reports_with("", target)
}

// Each report of `side-effect-lazy-import` with the filter `entries` adds to the default, on a lazy import of
// `pkg.target`, whose source is `target`.
fn reports_with(entries: &str, target: &str) -> Vec<String> {
    let pyproject = format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\nfilter-lazy-effects = [{entries}]\n");
    let files = [("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/target.py", target)];
    let root = common::project(&files);
    lazy_rows(root.path(), "SMP318", &["--no-cache"])
}

// The report of one effect at `line` of `pkg/target.py`, which `detector` found and names `subject`.
fn reported_at(line: usize, detector: &str, text: &str, subject: &str) -> String {
    deferred_items(&[item(line, subject, detector, text)])
}

fn reported(detector: &str, text: &str, subject: &str) -> String {
    reported_at(3, detector, text, subject)
}

#[test_case("import sys\n\nsys.set_int_max_str_digits(640)\n", "sys.set_int_max_str_digits" ; "int_max_str_digits")]
#[test_case("import logging\n\nlogging.addLevelName(5, \"TRACE\")\n", "logging.addLevelName" ; "level_name")]
#[test_case(
    "import codecs\n\ncodecs.register_error(\"x\", codecs.strict_errors)\n",
    "codecs.register_error"
    ; "codec_error_handler"
)]
#[test_case("import site\n\nsite.addsitedir(\"lib\")\n", "site.addsitedir" ; "site_directory")]
#[test_case("import weakref\n\nweakref.finalize(print, print)\n", "weakref.finalize" ; "finalizer")]
#[test_case("import gc\n\ngc.disable()\n", "gc.disable" ; "gc_disabled")]
#[test_case("import gc\n\ngc.enable()\n", "gc.enable" ; "gc_enabled")]
#[test_case("import gc\n\ngc.freeze()\n", "gc.freeze" ; "gc_frozen")]
#[test_case("import gc\n\ngc.set_threshold(1)\n", "gc.set_threshold" ; "gc_threshold")]
#[test_case("from gc import set_debug\n\nset_debug(0)\n", "gc.set_debug" ; "gc_debug_through_its_name")]
#[test_case("import random\n\nrandom.seed(1)\n", "random.seed" ; "random_seeded")]
fn process_call_reported(target: &str, function: &str) {
    assert_eq!(reports(target), [reported("process-call", &format!("calls `{function}`"), function)]);
}

#[test_case("import logging\n\nlogging.root.setLevel(5)\n", "calls", "setLevel" ; "root_level")]
#[test_case("import logging\n\nlogging.getLogger().addFilter(print)\n", "calls", "addFilter" ; "unnamed_filter_added")]
#[test_case("import logging\n\nlogging.getLogger(\"x\").removeFilter(print)\n", "calls", "removeFilter" ; "named_filter_removed")]
#[test_case("from logging import root\n\nroot.removeHandler(print)\n", "calls", "removeHandler" ; "root_imported")]
#[test_case(
    "import logging\n\nlogging.root.addHandler(logging.NullHandler())\n",
    "calls",
    "addHandler"
    ; "null_handler_on_the_root"
)]
#[test_case(
    "import logging\nLOG = logging.getLogger()\nLOG.addHandler(logging.NullHandler())\n",
    "calls",
    "addHandler"
    ; "null_handler_on_a_name_for_the_root"
)]
#[test_case("import logging\n\nlogging.root.propagate = False\n", "sets", "propagate" ; "root_propagation")]
#[test_case("import logging\nLOG = logging.getLogger()\nLOG.disabled = True\n", "sets", "disabled" ; "root_disabled")]
#[test_case("import logging\nLOG = logging.root\nLOG.addFilter(print)\n", "calls", "addFilter" ; "root_bound_to_a_name")]
fn logger_change_reported(target: &str, verb: &str, member: &str) {
    let subject = format!("logging.Logger.{member}");
    assert_eq!(reports(target), [reported("logger-change", &format!("{verb} `{subject}`"), &subject)]);
}

const SETS_APP: [&str; 3] = ["imported-module-assignment", "sets `builtins.APP`", "builtins.APP"];

#[test_case("import builtins\n\nbuiltins.APP = 1\n", SETS_APP ; "module_attribute")]
#[test_case("import builtins\n\nsetattr(builtins, \"APP\", 1)\n", SETS_APP ; "module_setattr")]
#[test_case("X = 1\n\n__builtins__[\"APP\"] = 1\n", SETS_APP ; "namespace_item")]
#[test_case("X = 1\n\n__builtins__.APP = 1\n", SETS_APP ; "namespace_attribute")]
#[test_case("X = 1\n\nsetattr(__builtins__, \"APP\", 1)\n", SETS_APP ; "namespace_setattr")]
#[test_case(
    "X = 1\n\ndel __builtins__[\"APP\"]\n",
    ["imported-module-assignment", "deletes `builtins.APP`", "builtins.APP"]
    ; "namespace_item_deleted"
)]
#[test_case(
    "KEY = \"APP\"\n\n__builtins__[KEY] = 1\n",
    ["imported-module-assignment", "sets `builtins[...]`", "builtins"]
    ; "namespace_computed_item"
)]
#[test_case(
    "X = 1\n\n__builtins__[\"__import__\"] = print\n",
    ["builtins-import-override", "sets `builtins.__import__`", ""]
    ; "namespace_import_hook"
)]
fn builtins_write_reported(target: &str, [detector, text, subject]: [&str; 3]) {
    assert_eq!(reports(target), [reported(detector, text, subject)]);
}

const THREAD: &str = "threading.Thread.start";
const THREAD_POOL: &str = "concurrent.futures.ThreadPoolExecutor.submit";

#[test_case("import threading\nclass Worker(threading.Thread): pass\nWorker().start()\n", 3, THREAD ; "own_subclass")]
#[test_case(
    "from threading import Thread\nclass Worker(Thread): pass\nclass Inner(Worker): pass\nInner().start()\n",
    4,
    THREAD
    ; "own_subclass_of_a_subclass"
)]
#[test_case(
    "import threading\nclass Worker(threading.Thread): pass\nWORKER = Worker()\nWORKER.start()\n",
    4,
    THREAD
    ; "own_subclass_bound"
)]
#[test_case("import threading\n\nthreading.Timer(1, print).start()\n", 3, THREAD ; "timer")]
#[test_case(
    "import concurrent.futures\n\nconcurrent.futures.ThreadPoolExecutor().submit(print)\n",
    3,
    THREAD_POOL
    ; "thread_pool"
)]
#[test_case(
    "from concurrent.futures import ProcessPoolExecutor\nPOOL = ProcessPoolExecutor()\nPOOL.submit(print)\n",
    3,
    "concurrent.futures.ProcessPoolExecutor.submit"
    ; "process_pool_bound"
)]
#[test_case(
    "from concurrent.futures import ThreadPoolExecutor\nwith ThreadPoolExecutor() as pool:\n    pool.submit(print)\n",
    3,
    THREAD_POOL
    ; "thread_pool_in_with"
)]
fn concurrent_start_reported(target: &str, line: usize, function: &str) {
    assert_eq!(reports(target), [reported_at(line, "process-call", &format!("calls `{function}`"), function)]);
}

#[test_case("import gc\n\ngc.collect()\n" ; "gc_collected")]
#[test_case("import gc\n\nENABLED = gc.isenabled()\n" ; "gc_queried")]
#[test_case("import sys\n\nDIGITS = sys.get_int_max_str_digits()\n" ; "int_max_str_digits_read")]
#[test_case("import logging\n\nNAME = logging.getLevelName(5)\n" ; "level_name_read")]
#[test_case("import codecs\n\nHANDLER = codecs.lookup_error(\"strict\")\n" ; "codec_error_handler_read")]
#[test_case("import weakref\n\nREF = weakref.ref(print)\n" ; "weak_reference")]
#[test_case("import logging\n\nlogging.getLogger(\"x\").addHandler(logging.NullHandler())\n" ; "null_handler_on_a_named")]
#[test_case("import logging\n\nLEVEL = logging.root.getEffectiveLevel()\n" ; "root_level_read")]
#[test_case("import logging\n\nON = logging.getLogger().isEnabledFor(10)\n" ; "unnamed_queried")]
#[test_case("from pkg import box\n\nbox.setLevel(5)\n" ; "other_receiver")]
#[test_case("__builtins__ = {}\n__builtins__[\"APP\"] = 1\n" ; "module_binds_the_name")]
#[test_case("def f():\n    __builtins__ = {}\n    __builtins__[\"APP\"] = 1\n\n\nf()\n" ; "function_binds_the_name")]
#[test_case("APP = __builtins__[\"len\"]\n" ; "namespace_read")]
#[test_case("import threading\nclass Worker(Base): pass\nWorker().start()\n" ; "own_class_of_an_unknown_base")]
#[test_case("import threading\nclass Worker: pass\nWorker().start()\n" ; "own_class_of_no_base")]
#[test_case("import threading\nLOCK = threading.Lock()\nLOCK.acquire()\n" ; "lock")]
#[test_case("import concurrent.futures\n\nconcurrent.futures.Future().set_result(1)\n" ; "future")]
#[test_case(
    "import contextlib\nwith contextlib.nullcontext() as pool:\n    pool.submit(print)\n"
    ; "other_context_manager"
)]
#[test_case(
    "from concurrent.futures import ThreadPoolExecutor\nwith ThreadPoolExecutor() as (pool, other):\n    pass\n"
    ; "executor_unpacked"
)]
#[test_case(
    "from concurrent.futures import ThreadPoolExecutor\nclass Holder:\n    with ThreadPoolExecutor() as pool:\n        pass\n"
    ; "executor_in_a_class_body"
)]
fn shared_state_left(target: &str) {
    assert_eq!(reports(target), Vec::<String>::new());
}

const SHARED_RANDOM: &str = "\"error::shared-random\"";

#[test_case("import random\n\nrandom.random()\n", "random.random" ; "draw")]
#[test_case("from random import choice\n\nchoice([1])\n", "random.choice" ; "imported_name")]
#[test_case("import random as rng\n\nrng.shuffle([])\n", "random.shuffle" ; "aliased_module")]
#[test_case("import random\n\nCOUNT = random.binomialvariate()\n", "random.binomialvariate" ; "newest_draw")]
fn shared_random_reported_when_enabled(target: &str, function: &str) {
    let expected = reported("shared-random", &format!("calls `{function}`"), function);
    assert_eq!(reports_with(SHARED_RANDOM, target), [expected]);
}

#[test_case("import random\n\nrandom.Random(1).random()\n" ; "own_generator")]
#[test_case("import random\nRNG = random.SystemRandom()\nRNG.choice([1])\n" ; "system_generator_bound")]
#[test_case("from random import Random\n\nRandom().shuffle([])\n" ; "imported_generator_class")]
#[test_case("import random\n\nSTATE = random.getstate()\n" ; "state_read")]
#[test_case("import secrets\n\nsecrets.choice([1])\n" ; "secrets")]
#[test_case("import numpy\n\nnumpy.random.random()\n" ; "draw_named_alike_elsewhere")]
fn shared_random_left_when_enabled(target: &str) {
    assert_eq!(reports_with(SHARED_RANDOM, target), Vec::<String>::new());
}

#[test]
fn shared_random_is_off_by_default() {
    assert_eq!(reports("import random\n\nrandom.random()\n"), Vec::<String>::new());
}

#[test]
fn shared_random_leaves_a_seed_to_process_call() {
    let expected = reported("process-call", "calls `random.seed`", "random.seed");
    assert_eq!(reports_with("\"ignore::shared-random\"", "import random\n\nrandom.seed(1)\n"), [expected]);
}

// A module whose load builds an instance, whose `__init__` and `track` put a finalizer on it, and whose `run`, from
// line 22 on, puts one on what `body` names; a decorator does the same to what it decorates.
fn finalizing(body: &str) -> String {
    format!(
        "import enum\nimport weakref\n\n\nclass C:\n    def __init__(self):\n        weakref.finalize(self, print)\n\n    \
         def track(self):\n        weakref.finalize(self, print)\n\n\ndef deco(fn):\n    weakref.finalize(fn, print)\n    \
         return fn\n\n\nOBJ = C()\n\n\ndef run():\n{body}\n"
    )
}

const FRESH_LOCAL: &str = "    x = []\n    weakref.finalize(x, print)";
const DECORATED_BODY: &str = "    @deco\n    def g():\n        pass";
// The function `exec` builds into a dict the body made, as a signature-matching decorator factory does.
const EXEC_BUILT: &str = "    env = {}\n    exec(\"def f(): pass\", env)\n    weakref.finalize(env[\"f\"], print)";
const ON_SHARED: &str = "    weakref.finalize(OBJ, print)";
const ON_IMPORTED_CLASS: &str = "    weakref.finalize(enum.Enum, print)";
const BUILT_IN_PLACE: &str = "    weakref.finalize(C(), print)";

#[test_case(FRESH_LOCAL, &[] ; "fresh_local")]
#[test_case(BUILT_IN_PLACE, &[] ; "object_built_in_the_call")]
#[test_case("    pass", &[] ; "receiver_in_init")]
#[test_case(DECORATED_BODY, &[] ; "decorated_function")]
#[test_case(
    EXEC_BUILT,
    &[(23, "exec-call", "calls `builtins.exec` in `run`, which the call at line 27 runs", "")]
    ; "exec_built_function"
)]
#[test_case(
    ON_SHARED,
    &[(22, "process-call", "calls `weakref.finalize` in `run`, which the call at line 25 runs", "weakref.finalize")]
    ; "module_level_object"
)]
#[test_case(
    ON_IMPORTED_CLASS,
    &[(22, "process-call", "calls `weakref.finalize` in `run`, which the call at line 25 runs", "weakref.finalize")]
    ; "imported_class"
)]
#[test_case(
    "    OBJ.track()",
    &[(10, "process-call", "calls `weakref.finalize` in `run`, which the call at line 25 runs", "weakref.finalize")]
    ; "receiver_of_a_method_called_on_a_shared_object"
)]
fn finalizer_at_load(body: &str, expected: &[(usize, &str, &str, &str)]) {
    let expected: Vec<String> =
        expected.iter().map(|(line, detector, text, subject)| reported_at(*line, detector, text, subject)).collect();
    assert_eq!(reports(&format!("{}\n\nrun()\n", finalizing(body))), expected);
}

// Each item of the report on a lazy import of `pkg.target`, whose load calls `run` of `pkg.other`, whose source is
// `other`, with every tier on.
fn reports_through(other: &str) -> Vec<String> {
    let files = [
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/other.py", other),
        ("pkg/target.py", "from pkg.other import run\n\nrun()\n"),
    ];
    let root = common::project(&files);
    lazy_rows(root.path(), "SMP318,SMP319", &[&["--no-cache"][..], &every_tier(root.path())].concat())
}

fn run_reported(cause: &str, detector: &str) -> String {
    let run =
        format!("`pkg.other.run` (call at `pkg/target.py:3`{cause}) `ignore:pkg.other.run:{detector}:pkg.target`");
    uncertain("1", "pkg.target", &run)
}

#[test_case(FRESH_LOCAL, &[] ; "fresh_local")]
#[test_case(BUILT_IN_PLACE, &[] ; "object_built_in_the_call")]
#[test_case("    C()", &[] ; "receiver_in_init")]
#[test_case(DECORATED_BODY, &[] ; "decorated_function")]
#[test_case(EXEC_BUILT, &["", "unknown-function-call"] ; "exec_built_function")]
#[test_case(ON_SHARED, &["; calls `weakref.finalize`", "unsafe-function-call"] ; "module_level_object")]
#[test_case(ON_IMPORTED_CLASS, &["; calls `weakref.finalize`", "unsafe-function-call"] ; "imported_class")]
#[test_case(
    "    OBJ.track()", &["; changes `pkg.other.OBJ`", "unsafe-function-call"]
    ; "receiver_of_a_method_called_on_a_shared_object"
)]
fn finalizer_in_a_called_function(body: &str, expected: &[&str]) {
    let expected: Vec<String> = expected.chunks(2).map(|pair| run_reported(pair[0], pair[1])).collect();
    assert_eq!(reports_through(&finalizing(body)), expected);
}

// A finalizer on what the call passes is a change to it: one that outlives the call is reported.
#[test_case("OBJ" ; "module_level_object")]
#[test_case("C" ; "class")]
fn finalizer_on_what_a_call_passes(passed: &str) {
    let other =
        format!("{}\n\ndef keep(obj):\n    weakref.finalize(obj, print)\n", finalizing(&format!("    keep({passed})")));
    let expected = run_reported(&format!("; changes `pkg.other.{passed}`"), "unsafe-function-call");
    assert_eq!(reports_through(&other), [expected]);
}

const REGISTRY_MODULE: &str =
    "HANDLERS = []\nTABLE = {}\n\n\nclass Config:\n    debug = False\n\n\nCONFIG = Config()\n";

// The imports every case of `pkg.target` starts with, so that its own statements start on line 6.
const PRELUDE: &str = "import importlib\nimport operator\nimport os\nfrom pkg import registry\n\
                       from pkg.registry import CONFIG, Config, HANDLERS, TABLE\n";

// Each report of `side-effect-lazy-import` as `row message`, on `pkg/main.py`, which lazily imports `pkg.target`, whose
// `body` follows the prelude.
fn row_reports(main: &str, body: &str) -> Vec<String> {
    let target = format!("{PRELUDE}{body}\n");
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/registry.py", REGISTRY_MODULE),
        ("pkg/main.py", main),
        ("pkg/target.py", &target),
    ]);
    lazy_rows(root.path(), "SMP318", &["--no-cache"])
}

fn changes(body: &str) -> Vec<String> {
    row_reports("lazy import pkg.target\n", body)
}

// The report on the lazy import on the first line for the changes `pkg.target` makes, each as its listed item.
fn deferred_items(items: &[String]) -> String {
    deferred_at(1, items)
}

fn deferred_at(row: usize, items: &[String]) -> String {
    deferred(&row.to_string(), "pkg.target", &items.join("; "))
}

// The listed item for a change at `line` of `pkg.target`, which `subject` and `detector` accept.
fn item(line: usize, subject: &str, detector: &str, change: &str) -> String {
    format!("`pkg/target.py:{line}` `ignore:{subject}:{detector}:pkg.target`: {change}")
}

// The report for a store on the last line of `body` at `place`, which the filter names up to its first item.
fn stored(body: &str, place: &str, change: &str) -> String {
    let subject = place.split('[').next().expect("a place");
    deferred_items(&[item(5 + body.lines().count(), subject, "imported-module-assignment", change)])
}

#[test_case("getattr(os, \"environ\")[\"X\"] = \"1\"", "os.environ[...]" ; "getattr_item_store")]
#[test_case("importlib.import_module(\"os\").environ[\"X\"] = \"1\"", "os.environ[...]" ; "import_module_item_store")]
#[test_case(
    "importlib.import_module(\"pkg.registry\").FLAG = 1",
    "pkg.registry.FLAG"
    ; "import_module_attribute_store"
)]
#[test_case(
    "module = importlib.import_module(\"pkg.registry\")\nmodule.FLAG = 1",
    "pkg.registry.FLAG"
    ; "import_module_bound"
)]
#[test_case(
    "env = importlib.import_module(\"os\").environ\nenv[\"X\"] = \"1\"",
    "os.environ[...]"
    ; "import_module_attribute_bound"
)]
#[test_case("(env := os.environ)[\"X\"] = \"1\"", "os.environ[...]" ; "walrus_item_store")]
#[test_case(
    "if (env := os.environ):\n    pass\nenv[\"X\"] = \"1\"",
    "os.environ[...]"
    ; "walrus_name_stored_through_later"
)]
#[test_case("env = os.environ\nenv[\"X\"] = \"1\"", "os.environ[...]" ; "assigned_name_stored_through")]
#[test_case("module = registry\nmodule.FLAG = 1", "pkg.registry.FLAG" ; "assigned_module_stored_through")]
#[test_case("import decimal\ndecimal.getcontext().prec = 3", "decimal.getcontext().prec" ; "decimal_context_attribute")]
#[test_case(
    "from decimal import Overflow, getcontext\ngetcontext().traps[Overflow] = False",
    "decimal.getcontext().traps[...]"
    ; "decimal_context_trap_imported_by_name"
)]
fn store_reported(body: &str, place: &str) {
    assert_eq!(changes(body), [stored(body, place, &format!("sets `{place}`"))]);
}

#[test_case("type.__setattr__(Config, \"debug\", True)", "sets `pkg.registry.Config.debug`" ; "type_setattr")]
#[test_case("type.__delattr__(Config, \"debug\")", "deletes `pkg.registry.Config.debug`" ; "type_delattr")]
#[test_case("object.__setattr__(CONFIG, \"debug\", True)", "sets `pkg.registry.CONFIG.debug`" ; "object_setattr")]
#[test_case("object.__delattr__(CONFIG, \"debug\")", "deletes `pkg.registry.CONFIG.debug`" ; "object_delattr")]
fn unbound_attribute_change_reported(body: &str, change: &str) {
    let place = change.split('`').nth(1).expect("a quoted place");
    assert_eq!(changes(body), [stored(body, place, change)]);
}

#[test_case("getattr(registry, \"HANDLERS\").append(1)", "append", "HANDLERS" ; "getattr_container_filled")]
#[test_case("(handlers := HANDLERS).append(1)", "append", "HANDLERS" ; "walrus_container_filled")]
#[test_case("operator.setitem(TABLE, \"k\", 1)", "__setitem__", "TABLE" ; "operator_setitem")]
#[test_case("operator.__delitem__(TABLE, \"k\")", "__delitem__", "TABLE" ; "operator_dunder_delitem")]
#[test_case("operator.iadd(HANDLERS, [1])", "__iadd__", "HANDLERS" ; "operator_iadd")]
#[test_case("operator.iconcat(HANDLERS, [1])", "__iadd__", "HANDLERS" ; "operator_iconcat")]
#[test_case("list.append(HANDLERS, 1)", "append", "HANDLERS" ; "list_append")]
#[test_case("dict.update(TABLE, k=1)", "update", "TABLE" ; "dict_update")]
#[test_case("dict.__setitem__(TABLE, \"k\", 1)", "__setitem__", "TABLE" ; "dict_setitem")]
#[test_case("set.add(HANDLERS, 1)", "add", "HANDLERS" ; "set_add")]
#[test_case("bytearray.extend(HANDLERS, b\"x\")", "extend", "HANDLERS" ; "bytearray_extend")]
#[test_case("vars(CONFIG).update(debug=True)", "update", "CONFIG.__dict__" ; "vars_update")]
#[test_case("CONFIG.__dict__.update(debug=True)", "update", "CONFIG.__dict__" ; "dict_attribute_update")]
#[test_case("vars(registry).pop(\"TABLE\")", "pop", "__dict__" ; "vars_of_a_module_pop")]
fn in_place_change_reported(body: &str, method: &str, name: &str) {
    let place = format!("pkg.registry.{name}");
    let change = format!("calls `{method}` on `{place}`, which changes it in place");
    assert_eq!(changes(body), [stored(body, &place, &change)]);
}

const DUNDER_IMPORT: (usize, &str, &str, &str) =
    (6, "builtins.__import__", "prohibited-call", "calls `builtins.__import__`");

// On one line, a store lists before a call.
#[test_case(
    "__import__(\"os\").environ[\"X\"] = \"1\"",
    &[(6, "os.environ", "imported-module-assignment", "sets `os.environ[...]`"), DUNDER_IMPORT]
    ; "dunder_import_item_store"
)]
#[test_case(
    "package = __import__(\"pkg.registry\")\npackage.FLAG = 1",
    &[DUNDER_IMPORT, (7, "pkg.FLAG", "imported-module-assignment", "sets `pkg.FLAG`")]
    ; "dunder_import_bound_to_its_top_package"
)]
fn dunder_import_receiver_reported(body: &str, items: &[(usize, &str, &str, &str)]) {
    let items: Vec<String> =
        items.iter().map(|&(line, subject, detector, change)| item(line, subject, detector, change)).collect();
    assert_eq!(changes(body), [deferred_items(&items)]);
}

#[test]
fn shared_decimal_context_replaced_reported() {
    let body = "import decimal\ndecimal.setcontext(decimal.Context(prec=3))";
    let change = item(7, "decimal.setcontext", "process-call", "calls `decimal.setcontext`");
    assert_eq!(changes(body), [deferred_items(&[change])]);
}

const ENVIRON_SET: &str = "os.environ[\"X\"] = \"1\"";

#[test_case("try:\n    lazy import pkg.target\nexcept ImportError:\n    pass\n" ; "try_body")]
#[test_case("try:\n    pass\nexcept ImportError:\n    lazy import pkg.target\n" ; "handler")]
#[test_case("try:\n    pass\nexcept ImportError:\n    pass\nelse:\n    lazy import pkg.target\n" ; "else_clause")]
#[test_case("try:\n    pass\nfinally:\n    lazy import pkg.target\n" ; "finally_clause")]
#[test_case("try:\n    if True:\n        lazy import pkg.target\nfinally:\n    pass\n" ; "nested_in_try")]
fn lazy_import_python_rejects_left_alone(main: &str) {
    assert_eq!(row_reports(main, ENVIRON_SET), Vec::<String>::new());
}

#[test_case("import contextlib\nwith contextlib.nullcontext():\n    lazy import pkg.target\n", 3 ; "in_with")]
#[test_case("import sys\nif sys.argv:\n    lazy import pkg.target\n", 3 ; "in_if")]
#[test_case("try:\n    import json\nexcept ImportError:\n    pass\nlazy import pkg.target\n", 5 ; "after_try")]
fn lazy_import_python_accepts_reported(main: &str, row: usize) {
    let change = item(6, "os.environ", "imported-module-assignment", "sets `os.environ[...]`");
    assert_eq!(row_reports(main, ENVIRON_SET), [deferred_at(row, &[change])]);
}

const SET: &str = "os.environ.setdefault(\"X\", \"1\")";

const SET_AT: &str = "os.environ.setdefault:process-call";

// The report for the change at `line` of `pkg.target` that `entry` accepts, on the body with `{set}` standing for a
// call that sets a variable of the environment.
fn sets_the_environment(body: &str, line: usize, entry: &str, change: &str) {
    let (subject, detector) = entry.split_once(':').expect("a subject and a detector");
    assert_eq!(changes(&body.replace("{set}", SET)), [deferred_items(&[item(line, subject, detector, change)])]);
}

#[test_case("GEN = (i for i in {set})" ; "first_iterable")]
#[test_case("GEN = ({set} for _ in [1])\nlist(GEN)" ; "element_consumed_later")]
#[test_case("GEN = (j for i in [1] for j in {set})\nfor _ in GEN:\n    pass" ; "inner_iterable_looped")]
#[test_case("GEN = (i for i in [1] if {set})\nFIRST = next(GEN)" ; "condition_consumed_later")]
#[test_case("VALUES = list({set} for _ in [1])" ; "passed_to_a_call")]
#[test_case("FIRST, = ({set} for _ in [1])" ; "unpacked")]
#[test_case("GEN = HELD = ({set} for _ in [1])" ; "bound_to_two_names")]
fn generator_run_reported(body: &str) {
    sets_the_environment(body, 6, SET_AT, "calls `os.environ.setdefault`");
}

#[test]
fn generator_in_a_class_body_run_reported() {
    let body = "class Holder:\n    GEN = ({set} for _ in [1])";
    sets_the_environment(body, 7, SET_AT, "calls `os.environ.setdefault`");
}

#[test]
fn generator_consumed_by_a_called_function_reported() {
    let body = "GEN = ({set} for _ in [1])\n\n\ndef run():\n    return list(GEN)\n\n\nrun()";
    let change = "calls `os.environ.setdefault` in `run`, which the call at line 13 runs";
    sets_the_environment(body, 6, SET_AT, change);
}

#[test_case("GEN = ({set} for _ in [1])" ; "element_never_consumed")]
#[test_case("GEN = (j for i in [1] for j in {set})" ; "inner_iterable_never_consumed")]
#[test_case("GEN = (i for i in [1] if {set})" ; "condition_never_consumed")]
#[test_case("GEN = ({set} for _ in [1])\nGEN = None\nprint(GEN)" ; "rebound_before_its_read")]
#[test_case("GEN = ({set} for _ in [1])\n\n\ndef run():\n    return list(GEN)" ; "read_in_an_uncalled_function")]
#[test_case(
    "GEN = ({set} for _ in [1])\n\n\ndef run():\n    GEN = []\n    return list(GEN)\n\n\nrun()"
    ; "shadowed_in_a_called_function"
)]
fn generator_not_run_left_alone(body: &str) {
    assert_eq!(changes(&body.replace("{set}", SET)), Vec::<String>::new());
}

#[test_case("import decimal\nCONTEXT = decimal.Context()\nCONTEXT.prec = 3" ; "own_context")]
#[test_case("import decimal\ndecimal.getcontext().copy().prec = 3" ; "copy_of_the_context")]
#[test_case("import decimal\nwith decimal.localcontext() as context:\n    context.prec = 3" ; "local_context")]
#[test_case("NAME = \"environ\"\ngetattr(os, NAME)[\"X\"] = \"1\"" ; "getattr_of_a_computed_name")]
#[test_case(
    "NAME = \"os\"\nimportlib.import_module(NAME).environ[\"X\"] = \"1\""
    ; "import_module_of_a_computed_name"
)]
#[test_case(
    "PACKAGE = \"pkg\"\nimportlib.import_module(\".registry\", PACKAGE).FLAG = 1"
    ; "import_module_relative_to_a_variable"
)]
#[test_case("LOCAL = {}\ngetattr(LOCAL, \"copy\")()[\"X\"] = 1" ; "getattr_of_a_local")]
#[test_case("(table := {})[\"X\"] = 1" ; "walrus_of_a_local_dict")]
#[test_case("if (env := os.environ):\n    pass\nenv = {}\nenv[\"X\"] = \"1\"" ; "walrus_name_rebound")]
#[test_case("class C:\n    (env := os.environ)\n    env = {}\n    env[\"X\"] = \"1\"" ; "walrus_in_a_class_body")]
#[test_case("NAME = \"debug\"\nobject.__setattr__(CONFIG, NAME, True)" ; "object_setattr_of_a_computed_name")]
#[test_case("class Own:\n    pass\n\n\nobject.__setattr__(Own, \"debug\", True)" ; "object_setattr_on_an_own_class")]
#[test_case("operator.getitem(TABLE, \"k\")" ; "operator_getitem")]
#[test_case("operator.add(HANDLERS, [1])" ; "operator_add")]
#[test_case("list.copy(HANDLERS)" ; "list_copy")]
#[test_case("LOCAL = []\nlist.append(LOCAL, 1)" ; "list_append_on_a_local")]
#[test_case("str.join(HANDLERS, \"\")" ; "str_method")]
#[test_case("import types\nSPACE = types.SimpleNamespace()\nvars(SPACE).update(debug=True)" ; "vars_of_a_local")]
fn other_spelling_left_alone(body: &str) {
    assert_eq!(changes(body), Vec::<String>::new());
}
