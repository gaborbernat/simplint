use test_case::test_case;

use super::fixtures::{
    BUILD_C, CALL_F, CALLED_F, COMPILED, HELPER, INSTALL, NUM, OPERANDS, REGISTER, SIX_MAIN, STAR, installed_project,
};
use super::{LAZY_MAIN, deferred_target, lazy_reports, modules_target, uncertain_of, uncertain_target};

const REG: (&str, &str) = ("pkg/reg.py", "REG = []\n");

#[test_case("def f(x):\n    holder = {\"k\": REG}\n    holder[\"k\"] += [x]\n" ; "augmented_element_of_a_new_dict")]
#[test_case("def f(x):\n    def get():\n        return [REG]\n\n    get()[0].append(x)\n" ; "element_of_what_a_nested_function_returns")]
#[test_case("def f(x):\n    a, *b = [], REG\n    b[0].append(x)\n" ; "starred_unpacking")]
#[test_case("def f(x):\n    a, b = *[REG], []\n    a.append(x)\n" ; "unpacking_a_spread_display")]
#[test_case("def f(x):\n    a, b = REG, [], []\n    a.append(x)\n" ; "unpacking_of_a_display_of_another_length")]
#[test_case("def f(x):\n    a = [REG] if x else (REG,)\n    a[0].append(x)\n" ; "element_of_either_display")]
fn uncertain_lazy_import_reports_a_shared_object_a_body_reaches(helper: &str) {
    let helper = format!("from pkg.reg import REG\n\n\n{helper}");
    let target = "from pkg.helper import f\n\nf(1)\n";
    assert_eq!(modules_target(&[REG, ("pkg/helper.py", &helper)], target), [uncertain_target(CALLED_F)]);
}

// A local an unpacking or a chained assignment binds to the shared list keeps it, so its method is the list's.
#[test_case("def f(x):\n    a, (b, c) = [], ([], REG)\n    c.append(x)\n" ; "nested_unpacking")]
#[test_case("def f(x):\n    a = b = REG\n    a.append(x)\n" ; "chained_assignment_of_a_shared_list")]
#[test_case("def f(x):\n    [a, b] = ([], REG)\n    b.append(x)\n" ; "list_target_over_a_tuple")]
#[test_case("def f(x):\n    a, b = [[], REG]\n    b.append(x)\n" ; "tuple_target_over_a_list")]
fn uncertain_lazy_import_reports_a_method_of_a_shared_object_a_local_holds(helper: &str) {
    let helper = format!("from pkg.reg import REG\n\n\n{helper}");
    assert_eq!(
        modules_target(&[REG, ("pkg/helper.py", &helper)], "from pkg.helper import f\n\nf(1)\n"),
        [uncertain_target("`pkg.helper.f` (call at `pkg/target.py:3`; calls a method of `pkg.reg.REG`)")]
    );
}

#[test_case("def f(xs):\n    return sorted(xs)\n", "f([INST])", "unproven-function-call" ; "sorted_display_of_an_instance")]
#[test_case("def f(xs):\n    return len(xs)\n", "f({\"k\": INST})", "unproven-function-call" ; "dict_display_of_an_instance")]
#[test_case("def g():\n    return INST\n\n\ndef f():\n    value = g()\n    return value.strip()\n", "f()", "unproven-function-call" ; "method_of_a_local_of_unknown_type")]
#[test_case("def f(name):\n    return name.lower().replace(\" \", \"-\")\n", "f(INST)", "unproven-function-call" ; "methods_chained_on_an_instance")]
#[test_case(
    "import collections\n\n\nclass C(collections.OrderedDict):\n    def __init__(self):\n        super().__init__()\n\n\n\
     def f():\n    return C()\n",
    "f()",
    "unknown-function-call"
    ; "super_init_a_base_outside_may_define"
)]
fn uncertain_lazy_import_reports_a_value_of_unknown_type(helper: &str, call: &str, detector: &str) {
    let target = format!("from pkg.conf import INST\nfrom pkg.helper import f\n\nX = {call}\n");
    let effects = format!("`pkg.helper.f` (call at `pkg/target.py:4`) {detector}");
    let modules = [NUM, ("pkg/helper.py", helper)];
    assert_eq!(modules_target(&modules, &target), [uncertain_target(&effects)]);
}

const HOOKS: (&str, &str) = (
    "pkg/hooks.py",
    "import abc\n\nimport external\nimport typing_extensions\n\nREG = []\nMAKER = dict\n\n\nclass Box:\n    \
     def __class_getitem__(cls, item):\n        REG.append(item)\n        return cls\n\n\n\
     class Model(metaclass=external.Meta):\n    pass\n\n\nclass Sorted(metaclass=abc.ABCMeta):\n    pass\n\n\n\
     class Params(typing_extensions.TypedDict):\n    a: int\n\n\n\
     class Lazy:\n    def __getattr__(self, name):\n        REG.append(name)\n        return 1\n\n    def method(self):\n        \
     return 1\n\n\nclass Logged:\n    def __getattribute__(self, name):\n        REG.append(name)\n        return 1\n\n\n\
     class Getter:\n    def __get__(self, obj, owner=None):\n        REG.append(1)\n        return 1\n\n\nclass Holder:\n    \
     x = Getter()\n    plain = list()\n    made = MAKER()\n    bare = property()\n    builtin = property(len)\n\n    \
     def _get(self):\n        REG.append(1)\n        return 1\n\n    y = property(_get)\n\n\nclass Upper:\n    def __getattr__(self, name):\n        return name.upper()\n\n\n\
     class Meta(type):\n    def __getitem__(cls, item):\n        REG.append(item)\n        return cls\n\n\n\
     class Typed(metaclass=Meta):\n    pass\n\n\nLAZY = Lazy()\nLOGGED = Logged()\nHOLDER = Holder()\nUPPER = Upper()\nHolder.late = Getter()\n\
     Holder.attached = property()\nHolder.unknown = MAKER()\n",
);

const DYNAMIC: (&str, &str) =
    ("pkg/dynamic.py", "REG = []\nKNOWN = 1\n\n\ndef __getattr__(name):\n    REG.append(name)\n    return 1\n");

const HOOKED: (&str, &str) = (
    "pkg/helper.py",
    "from pkg.hooks import HOLDER, Box, Holder, Typed\n\n\ndef subscript():\n    return Box[int]\n\n\n\
     def descriptor():\n    return HOLDER.x\n\n\ndef dynamic():\n    import pkg.dynamic\n\n    return pkg.dynamic.thing\n\n\n\
     def metaclass():\n    return Typed[int]\n\n\ndef known():\n    import pkg.dynamic\n\n    \
     return pkg.dynamic.KNOWN, Holder.y, hash(Holder)\n",
);

#[test_case("from pkg.hooks import Box\n\nX = Box[int]\n", "`pkg.hooks.Box.__class_getitem__` (method at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "class_getitem")]
#[test_case("from pkg.hooks import Typed\n\nX = Typed[int]\n", "`pkg.hooks.Meta.__getitem__` (method at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "metaclass_getitem")]
#[test_case("from pkg.hooks import LAZY\n\nX = LAZY.anything\n", "`pkg.hooks.Lazy.__getattr__` (method, read at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "instance_getattr")]
#[test_case("from pkg.hooks import LOGGED\n\nX = LOGGED.anything\n", "`pkg.hooks.Logged.__getattribute__` (method, read at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "instance_getattribute")]
#[test_case("from pkg.hooks import HOLDER\n\nX = HOLDER.x\n", "`pkg.hooks.Getter.__get__` (method, read at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "descriptor_get")]
#[test_case("from pkg.hooks import Holder\n\nX = Holder.x\n", "`pkg.hooks.Getter.__get__` (method, read at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "descriptor_get_on_the_class")]
#[test_case("from pkg.hooks import Holder\n\nX = Holder.late\n", "`pkg.hooks.Getter.__get__` (method, read at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "descriptor_attached_after_the_class")]
#[test_case("from pkg.hooks import HOLDER\n\nX = HOLDER.y\n", "`pkg.hooks.Holder._get` (method, read at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "property_call_form")]
#[test_case("import pkg.dynamic\n\nX = pkg.dynamic.thing\n", "`pkg.dynamic.__getattr__` (method, read at `pkg/target.py:3`; changes `pkg.dynamic.REG`)" ; "module_getattr")]
#[test_case("from pkg.dynamic import thing\n", "`pkg.dynamic.__getattr__` (method, read at `pkg/target.py:1`; changes `pkg.dynamic.REG`)" ; "module_getattr_from_import")]
#[test_case("from pkg.helper import subscript\n\nsubscript()\n", "`pkg.helper.subscript` (call at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "class_getitem_in_a_function")]
#[test_case("from pkg.helper import metaclass\n\nmetaclass()\n", "`pkg.helper.metaclass` (call at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "metaclass_getitem_in_a_function")]
#[test_case("from pkg.helper import descriptor\n\ndescriptor()\n", "`pkg.helper.descriptor` (call at `pkg/target.py:3`; changes `pkg.hooks.REG`)" ; "descriptor_in_a_function")]
#[test_case("from pkg.helper import dynamic\n\ndynamic()\n", "`pkg.helper.dynamic` (call at `pkg/target.py:3`; changes `pkg.dynamic.REG`)" ; "module_getattr_in_a_function")]
#[test_case("from pkg.hooks import Model\n\nX = Model[int]\n", "`pkg.hooks.Model.__getitem__` (method at `pkg/target.py:3`)" ; "metaclass_outside_the_run")]
fn uncertain_lazy_import_reports_an_attribute_hook(target: &str, effects: &str) {
    let found = modules_target(&[HOOKS, DYNAMIC, HOOKED], target);
    assert_eq!(found, [uncertain_target(effects)]);
}

const LOOKUP: [(&str, &str); 8] = [
    (
        "pkg/starred.py",
        "from pkg.listed import *\nfrom pkg.open import *\n\nREG = []\n\n\ndef __getattr__(name):\n    REG.append(name)\n    return 1\n",
    ),
    ("pkg/listed.py", "__all__ = [\"shown\"]\nshown = 1\nhidden = 2\n"),
    ("pkg/open.py", "from pkg.deeper import *\n\nvalue = 1\n_private = 2\n"),
    ("pkg/deeper.py", "deep = 1\n"),
    ("pkg/lazy/__init__.py", "REG = []\n\n\ndef __getattr__(name):\n    REG.append(name)\n    return 1\n"),
    ("pkg/lazy/sub.py", ""),
    ("pkg/lazy/nested/__init__.py", ""),
    (
        "pkg/unlisted.py",
        "from json import *\n\nREG = []\n\n\ndef __getattr__(name):\n    REG.append(name)\n    return 1\n",
    ),
];

#[test_case("from pkg.starred import hidden\n", "starred" ; "name_the_star_source_does_not_list")]
#[test_case("from pkg.starred import _private\n", "starred" ; "private_name_of_a_star_source")]
#[test_case("from pkg.starred import thing\n", "starred" ; "name_no_star_source_binds")]
#[test_case("from pkg.lazy import other\n", "lazy" ; "name_no_submodule_binds")]
fn uncertain_lazy_import_reports_a_name_module_getattr_supplies(target: &str, module: &str) {
    let effects = format!("`pkg.{module}.__getattr__` (method, read at `pkg/target.py:1`; changes `pkg.{module}.REG`)");
    assert_eq!(modules_target(&LOOKUP, target), [uncertain_target(&effects)]);
}

#[test_case("from pkg.starred import shown\n" ; "name_the_star_source_lists")]
#[test_case("from pkg.starred import value\n" ; "public_name_of_a_star_source")]
#[test_case("from pkg.starred import deep\n" ; "name_of_a_chained_star_import")]
#[test_case("from pkg.lazy import sub\n" ; "submodule")]
#[test_case("from pkg.lazy import nested\n" ; "subpackage")]
#[test_case("import pkg.lazy\n\nX = pkg.lazy.__file__\n" ; "attribute_the_import_system_sets")]
#[test_case("from pkg.unlisted import thing\n" ; "name_beside_a_star_import_of_unread_code")]
fn uncertain_lazy_import_leaves_a_name_the_module_binds(target: &str) {
    assert_eq!(modules_target(&LOOKUP, target), Vec::<String>::new());
}

#[test_case("def __getattr__(name):\n    raise AttributeError(name)\n" ; "raising_attribute_error")]
#[test_case(
    "_LAZY = {\"thing\": 1}\n\n\ndef __getattr__(name):\n    if name in _LAZY:\n        return globals()[name]\n    \
     raise AttributeError(name)\n"
    ; "looking_up_globals")]
fn uncertain_lazy_import_leaves_a_module_getattr_keeping_its_contract(module: &str) {
    let modules = [("pkg/quiet.py", module)];
    assert_eq!(modules_target(&modules, "from pkg.quiet import thing\n"), Vec::<String>::new());
}

#[test_case("from pkg.hooks import LAZY\n\nX = LAZY.method()\n" ; "method_beside_getattr")]
#[test_case("from pkg.hooks import UPPER\n\nX = UPPER.anything\n" ; "getattr_using_its_name")]
#[test_case("from pkg.hooks import HOLDER\n\nX = HOLDER.plain\n" ; "attribute_of_an_outside_call")]
#[test_case("from pkg.hooks import Holder\n\nX = Holder.y\n" ; "property_read_on_the_class")]
#[test_case("from pkg.hooks import Holder\n\nX = {Holder: 1}\n" ; "class_as_a_key")]
#[test_case("from pkg.dynamic import KNOWN\n" ; "bound_name_beside_module_getattr")]
#[test_case("import pkg.dynamic\n\nX = pkg.dynamic.KNOWN\n" ; "bound_attribute_beside_module_getattr")]
#[test_case("from pkg.helper import known\n\nknown()\n" ; "bound_names_in_a_function")]
#[test_case("from pkg.hooks import HOLDER\n\nX = HOLDER.made, HOLDER.bare, HOLDER.builtin, HOLDER.attached, HOLDER.unknown\n" ; "attributes_without_a_getter_of_the_run")]
#[test_case("from pkg.hooks import Sorted\n\nX = Sorted[int]\n" ; "metaclass_python_ships")]
#[test_case("from pkg.hooks import Params\n\nX = Params | None\n" ; "union_of_a_typed_dict_from_typing_extensions")]
fn uncertain_lazy_import_leaves_an_attribute_without_hook(target: &str) {
    assert_eq!(modules_target(&[HOOKS, DYNAMIC, HOOKED], target), Vec::<String>::new());
}

const MARKS: (&str, &str) = (
    "pkg/marks.py",
    "LOG = []\nWORDS = (\"a\", \"b\")\nDATA = [2, 1]\n\n\nclass K:\n    def __lt__(self, other):\n        return True\n\n\n\
     class Caller:\n    def __call__(self, value):\n        LOG.append(value)\n        return value\n\n\n\
     def g():\n    pass\n\n\ndef shout(value):\n    LOG.append(value)\n    return value\n\n\nCALLER = Caller()\nPLAIN = K()\n",
);

const CALLBACKS: (&str, &str) = (
    "pkg/callbacks.py",
    "import abc\nimport functools\nimport os\nimport re\n\nfrom pkg.conf import INST\nfrom pkg.marks import CALLER, PLAIN, K, g\n\
     from pkg.native import shout\n\nSEEN = {}\n\
     WORDS = (\"a\", \"b\")\n\n\ndef mutate_function():\n    abc.abstractmethod(g)\n\n\ndef mutate_class():\n    \
     functools.total_ordering(K)\n\n\ndef mark_new():\n    @functools.total_ordering\n    class Local:\n        \
     def __lt__(self, other):\n            return True\n\n    return Local\n\n\ndef bound_method(text: str):\n    \
     return re.sub(\"a\", SEEN.setdefault, text)\n\n\ndef literal_method(text: str):\n    \
     return sorted(text, key=WORDS.index)\n\n\ndef builtin_callback(text: str):\n    return re.sub(\"a\", str, text)\n\n\n\
     def key_of_instance():\n    table = {}\n    table[INST] = 1\n    return table\n\n\ndef key_of_literal():\n    \
     table = {}\n    table[\"a\"] = 1\n    return table[\"a\"], [1, 2][0], [1, 2][0:1], sorted(WORDS)\n\n\n\
     def instance_callback(text: str):\n    return re.sub(\"a\", CALLER, text)\n\n\ndef outside_callback(text: str):\n    \
     return re.sub(\"a\", os.remove, text)\n\n\ndef plain_instance_callback(text: str):\n    return re.sub(\"a\", PLAIN, text)\n\n\n\
     def native_callback(text: str):\n    return re.sub(\"a\", shout, text)\n",
);

const NATIVE: (&str, &str) = ("pkg/native.pyi", "def shout(value: int) -> int: ...\n");

#[test_case("from pkg.callbacks import mutate_function\n\nmutate_function()\n", "`pkg.callbacks.mutate_function` (call at `pkg/target.py:3`; passes `pkg.marks.g` to `abc.abstractmethod`)" ; "marking_another_modules_function")]
#[test_case("from pkg.callbacks import mutate_class\n\nmutate_class()\n", "`pkg.callbacks.mutate_class` (call at `pkg/target.py:3`; passes `pkg.marks.K` to `functools.total_ordering`)" ; "completing_another_modules_class")]
#[test_case("from pkg.callbacks import bound_method\n\nbound_method(\"a\")\n", "`pkg.callbacks.bound_method` (call at `pkg/target.py:3`) unproven-function-call" ; "callback_changing_a_module_dict")]
#[test_case("from pkg.callbacks import key_of_instance\n\nkey_of_instance()\n", "`pkg.callbacks.key_of_instance` (call at `pkg/target.py:3`; changes `pkg.conf.LOG`)" ; "instance_hashed_as_a_key")]
#[test_case("from pkg.callbacks import instance_callback\n\ninstance_callback(\"a\")\n", "`pkg.callbacks.instance_callback` (call at `pkg/target.py:3`; changes `pkg.marks.LOG`)" ; "callable_instance_as_callback")]
#[test_case("from pkg.callbacks import outside_callback\n\noutside_callback(\"a\")\n", "`pkg.callbacks.outside_callback` (call at `pkg/target.py:3`) unproven-function-call" ; "outside_function_as_callback")]
#[test_case("from pkg.callbacks import native_callback\n\nnative_callback(\"a\")\n", "`pkg.callbacks.native_callback` (call at `pkg/target.py:3`) unproven-function-call" ; "unread_function_as_callback")]
#[test_case("from pkg.native import shout\n\nX = sorted([1], key=shout)\n", "`pkg.native.shout` (call at `pkg/target.py:3`)" ; "unread_function_as_key_at_load")]
#[test_case("from pkg.marks import shout\n\nX = sorted([2, 1], key=shout)\n", "`pkg.marks.shout` (call at `pkg/target.py:3`; changes `pkg.marks.LOG`)" ; "key_at_load")]
#[test_case("from pkg.marks import shout\n\nX = list(map(shout, [1]))\n", "`pkg.marks.shout` (call at `pkg/target.py:3`; changes `pkg.marks.LOG`)" ; "mapped_at_load")]
#[test_case("from pkg.conf import INST\n\nTABLE = {}\nTABLE[INST] = 1\n", "`pkg.conf.Num.__hash__` (method at `pkg/target.py:4`; changes `pkg.conf.LOG`); `pkg.conf.Num.__index__` (method at `pkg/target.py:4`; changes `pkg.conf.LOG`)" ; "instance_hashed_as_a_key_at_load")]
#[test_case("from pkg.marks import shout\n\n\ndef g():\n    return shout(1)\n\n\n_g = g\n_g()\n", "`pkg.marks.shout` (call at `pkg/target.py:9`; changes `pkg.marks.LOG`)" ; "own_function_through_another_name")]
fn uncertain_lazy_import_reports_what_a_callable_does_with_its_arguments(target: &str, effects: &str) {
    let found = modules_target(&[NUM, MARKS, CALLBACKS, NATIVE], target);
    assert_eq!(found, [uncertain_target(effects)]);
}

#[test_case("from pkg.callbacks import mark_new\n\nmark_new()\n" ; "marking_a_new_class")]
#[test_case("from pkg.callbacks import literal_method\n\nliteral_method(\"a\")\n" ; "read_only_method_of_a_literal_as_key")]
#[test_case("from pkg.callbacks import builtin_callback\n\nbuiltin_callback(\"a\")\n" ; "builtin_as_callback")]
#[test_case("from pkg.callbacks import key_of_literal\n\nkey_of_literal()\n" ; "literal_keys_and_slices")]
#[test_case("from pkg.callbacks import plain_instance_callback\n\nplain_instance_callback(\"a\")\n" ; "instance_without_call_as_callback")]
#[test_case("import functools\n\nfrom pkg.marks import shout\n\nX = functools.partial(shout)\n" ; "partial_calls_later")]
#[test_case("from pkg.marks import DATA\n\nX = sorted(DATA)\n" ; "variable_passed_as_data")]
#[test_case("from pkg.marks import WORDS\n\nX = sorted([\"b\"], key=WORDS.index)\n" ; "read_only_method_of_a_literal_at_load")]
fn uncertain_lazy_import_leaves_what_a_callable_does_with_its_arguments(target: &str) {
    assert_eq!(modules_target(&[NUM, MARKS, CALLBACKS, NATIVE], target), Vec::<String>::new());
}

const CONSTANTS: (&str, &str) = (
    "pkg/consts.py",
    "MAPPING = {\"a\": 1}\nNAMES = (\"a\", \"b\")\nMADE = dict(a=1)\nMADE = make()\nSHADOWED = {}\n\n\n\
     def SHADOWED():\n    return 1\n",
);

#[test_case("from pkg.consts import MAPPING\n\nX = MAPPING.get(\"a\")\n" ; "read_of_a_literal_dict")]
#[test_case("from pkg.consts import NAMES\n\nX = NAMES.index(\"a\")\n" ; "read_of_a_literal_tuple")]
#[test_case("import pkg.consts\n\nX = pkg.consts.MAPPING.keys()\n" ; "read_through_the_module")]
fn uncertain_lazy_import_leaves_a_literal_constant(target: &str) {
    assert_eq!(modules_target(&[CONSTANTS], target), Vec::<String>::new());
}

#[test_case(
    "from pkg.consts import MADE\n\nX = MADE.get(\"a\")\n",
    "`pkg.consts.MADE.get` (call at `pkg/target.py:3`)"
    ; "variable_bound_to_a_call"
)]
#[test_case(
    "from pkg.consts import MADE\n\nX = sorted([1], key=MADE.get)\n",
    "`pkg.consts.MADE.get` (call at `pkg/target.py:3`) unknown-object"
    ; "method_of_a_variable_bound_to_a_call_as_key"
)]
fn uncertain_lazy_import_reports_a_constant_method(target: &str, effects: &str) {
    assert_eq!(modules_target(&[CONSTANTS], target), [uncertain_target(effects)]);
}

const EXT: (&str, &str) = (
    "pkg/ext.py",
    "import collections\n\n\nclass Ext(collections.OrderedDict):\n    def __iter__(self):\n        return self\n\n\n\
     EXT = Ext()\n",
);

#[test_case("from pkg.ext import EXT\n\nX = len(EXT)\n", "`pkg.ext.Ext.__len__` (method at `pkg/target.py:3`)" ; "method_a_base_outside_the_run_may_define")]
#[test_case("from pkg.helper import f\n\nf()\n", CALLED_F ; "body_form_a_base_outside_the_run_may_define")]
#[test_case("from pkg.conf import INST\nfrom pkg.helper import g\n\n\ndef own():\n    return g(INST)\n\n\nown()\n", "`pkg.helper.g` (call at `pkg/target.py:9`) unproven-function-call" ; "own_function_passing_an_instance")]
#[test_case("from pkg.conf import INST\n\n\ndef g(x):\n    return x + 1\n\n\ng(INST)\n", "`pkg.target.g` (call at `pkg/target.py:8`) unproven-function-call" ; "own_function_given_an_instance")]
fn uncertain_lazy_import_reports_what_object_may_not_run(target: &str, effects: &str) {
    let helper = (
        "pkg/helper.py",
        "from pkg.ext import EXT\n\n\ndef f():\n    return len(EXT)\n\n\ndef g(x):\n    return x + 1\n",
    );
    let modules = [NUM, EXT, helper];
    assert_eq!(modules_target(&modules, target), [uncertain_target(effects)]);
}

#[test_case("from pkg.ext import EXT\n\nfor item in EXT:\n    break\n" ; "next_of_an_iterator_a_base_outside_may_define")]
#[test_case("import collections\n\n\nclass Own(collections.OrderedDict):\n    pass\n\n\nX = len(Own())\n" ; "method_of_the_module_own_class")]
fn uncertain_lazy_import_leaves_what_object_runs(target: &str) {
    assert_eq!(modules_target(&[EXT], target), Vec::<String>::new());
}

#[test_case("import builtins\n\n\nclass Base(builtins.dict):\n    pass\n" ; "builtin_spelled_through_its_module")]
#[test_case("class Base(dict):\n    pass\n" ; "bare_builtin")]
fn uncertain_lazy_import_leaves_a_method_a_builtin_base_defines(base: &str) {
    let module = ("pkg/base.py", format!("{base}\n\nclass Sub(Base):\n    pass\n\n\nSUB = Sub()\n"));
    let target = "from pkg.base import SUB\n\nX = len(SUB)\n";
    assert_eq!(modules_target(&[(module.0, &module.1)], target), Vec::<String>::new());
}

#[test_case("import pkg.helper\n\ngetattr(pkg.helper, \"f\")()\n" ; "function_read_through_getattr")]
#[test_case("import importlib\n\nimportlib.import_module(\"pkg.helper\").f()\n" ; "function_of_an_imported_module")]
fn uncertain_lazy_import_reports_a_dynamic_name(target: &str) {
    let helper = ("pkg/helper.py", "STATE = []\n\n\ndef f():\n    STATE.append(1)\n");
    let effects = "`pkg.helper.f` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`)";
    assert_eq!(modules_target(&[helper], target), [uncertain_target(effects)]);
}

#[test]
fn uncertain_lazy_import_reports_a_method_a_base_held_in_a_variable_may_define() {
    let module = (
        "pkg/base.py",
        "def make():\n    return dict\n\n\nBase = make()\n\n\nclass Sub(Base):\n    pass\n\n\nSUB = Sub()\n",
    );
    let target = "from pkg.base import SUB\n\nX = len(SUB)\n";
    let effects = "`pkg.base.Sub.__len__` (method at `pkg/target.py:3`)";
    assert_eq!(modules_target(&[module], target), [uncertain_target(effects)]);
}

#[test_case("def g(x):\n    return x + 1\n\n\ndef f():\n    return g(2)\n" ; "literal_passed")]
#[test_case("def g(x, *, y=\"\"):\n    return len(x) + len(y)\n\n\ndef f():\n    return g(\"a\", y=\"b\")\n" ; "keyword_literal_passed")]
#[test_case("def g(x):\n    return len(x)\n\n\ndef f(y):\n    return g(y)\n" ; "parameter_passed_on")]
#[test_case("def g(x=\"a\"):\n    return len(x)\n\n\ndef f():\n    return g()\n" ; "literal_default")]
#[test_case("def f(name: str | None):\n    return name.strip()\n" ; "parameter_of_an_immutable_type")]
#[test_case("def f(values: tuple[int, ...]):\n    return values.count(1)\n" ; "parameter_of_a_tuple_type")]
#[test_case("class C:\n    def __init__(self, a):\n        if a:\n            pass\n\n\ndef f():\n    return C(1)\n" ; "literal_passed_to_a_constructor")]
#[test_case("class C:\n    def __init__(self):\n        self.size(\"a\")\n\n    def size(self, a):\n        return len(a)\n\n\ndef f():\n    return C()\n" ; "literal_passed_to_a_method")]
fn uncertain_lazy_import_leaves_a_body_form_on_an_argument(body: &str) {
    let helper = format!("from pkg.conf import INST\n\n\n{body}");
    let modules = [NUM, ("pkg/helper.py", &helper)];
    assert_eq!(modules_target(&modules, CALL_F), Vec::<String>::new());
}

#[test_case("from pkg.helper import g\nfrom pkg.conf import INST\n\ng(INST)\n", "`pkg.helper.g` (call at `pkg/target.py:4`) unproven-function-call" ; "instance_passed")]
#[test_case("from os import environ\n\nfrom pkg.helper import g\n\ng(environ)\n", "`pkg.helper.g` (call at `pkg/target.py:5`) unproven-function-call" ; "name_passed")]
#[test_case("from os import environ\n\nfrom pkg.helper import h\n\nh(environ)\n", "`pkg.helper.h` (call at `pkg/target.py:5`) unproven-function-call" ; "name_passed_on")]
fn uncertain_lazy_import_reports_a_load_call_argument(target: &str, effects: &str) {
    let helper = ("pkg/helper.py", "def g(x):\n    return x + 1\n\n\ndef h(y):\n    return g(y)\n");
    assert_eq!(modules_target(&[NUM, helper], target), [uncertain_target(effects)]);
}

#[test_case("from pkg.helper import g\n\ng(1 + 2)\n" ; "operator_passed")]
#[test_case("from pkg.helper import g\n\ng(x=[1])\n" ; "display_passed_by_keyword")]
#[test_case("from pkg.helper import g\n\ng(len)\n" ; "builtin_function_passed")]
#[test_case("import builtins\n\nfrom pkg.helper import g\n\ng(builtins.len)\n" ; "builtin_function_passed_by_module")]
#[test_case("from pkg.helper import mark\n\n\n@mark\ndef h():\n    pass\n" ; "decorated_object_read")]
fn uncertain_lazy_import_leaves_a_load_call_argument(target: &str) {
    let helper = (
        "pkg/helper.py",
        "def g(x):\n    return x + 1\n\n\ndef mark(function):\n    if function:\n        pass\n    return function\n",
    );
    assert_eq!(modules_target(&[helper], target), Vec::<String>::new());
}

const REGISTERED: &str = "`pkg.reg.register` (call at `pkg/target.py:8`; changes `pkg.reg.STATE`)";

#[test_case(
    "from pkg.reg import register\n\n\ndef helper(x):\n    return register(x)\n\n\nVALUE = helper(0)\n",
    REGISTERED
    ; "own_function"
)]
#[test_case(
    "from pkg.reg import register\n\n\ndef inner(x):\n    register(x)\n\n\ndef outer(x):\n    inner(x)\n\n\nouter(0)\n",
    "`pkg.reg.register` (call at `pkg/target.py:12`; changes `pkg.reg.STATE`)"
    ; "own_functions_two_levels_deep"
)]
#[test_case(
    "from pkg.reg import register\n\n\ndef deco(function):\n    register(function)\n    return function\n\n\n\
     @deco\ndef run():\n    pass\n",
    "`pkg.reg.register` (decorator at `pkg/target.py:9`; changes `pkg.reg.STATE`)"
    ; "own_decorator"
)]
#[test_case(
    "from pkg.reg import register\n\n\nclass Plugin:\n    def __init__(self):\n        register(self)\n\n\n\
     PLUGIN = Plugin()\n",
    "`pkg.reg.register` (call at `pkg/target.py:9`; changes `pkg.reg.STATE`)"
    ; "own_class_built"
)]
#[test_case(
    "from pkg.reg import register\n\n\nclass Plugin:\n    def go(self):\n        register(self)\n\n\n\
     PLUGIN = Plugin()\nPLUGIN.go()\n",
    "`pkg.reg.register` (method at `pkg/target.py:10`; changes `pkg.reg.STATE`)"
    ; "own_method"
)]
#[test_case(
    "from pkg.reg import register\n\n\ndef ping(count):\n    if count:\n        pong(count - 1)\n\n\n\
     def pong(count):\n    register(count)\n    ping(count)\n\n\nping(2)\n",
    "`pkg.reg.register` (call at `pkg/target.py:14`; changes `pkg.reg.STATE`)"
    ; "own_functions_calling_each_other"
)]
#[test_case(
    "import sys\n\nfrom pkg.reg import register\n\nif sys.platform == \"win32\":\n\n    def helper(x):\n        \
     return x\n\nelse:\n\n    def helper(x):\n        return register(x)\n\n\nhelper(0)\n",
    "`pkg.reg.register` (call at `pkg/target.py:16`; changes `pkg.reg.STATE`)"
    ; "own_function_per_platform"
)]
#[test_case(
    "from pkg.reg import register\n\n\ndef helper(x):\n    return register(x)\n\n\nhelper(0)\n\n\ndef outer():\n    \
     helper(1)\n\n\nouter()\n",
    "`pkg.reg.register` (call, x2, first at `pkg/target.py:8`; changes `pkg.reg.STATE`)"
    ; "own_function_reached_again"
)]
fn uncertain_lazy_import_reports_through_own_code(target: &str, effects: &str) {
    assert_eq!(modules_target(&[REGISTER], target), [uncertain_target(effects)]);
}

#[test_case(
    ("pkg/reg.py", "def make():\n    return len\n\n\nHANDLER = make()\n"),
    "from pkg.reg import HANDLER\n\n\ndef run():\n    HANDLER()\n\n\nrun()\n",
    "`pkg.reg.HANDLER` (call at `pkg/target.py:8`)"
    ; "value"
)]
#[test_case(
    ("pkg/compiled.pyi", COMPILED),
    "from pkg.compiled import run\n\n\ndef helper():\n    run()\n\n\nhelper()\n",
    "`pkg.compiled.run` (call at `pkg/target.py:8`)"
    ; "stub_only_module"
)]
fn uncertain_lazy_import_reports_unread_code_through_own_code(module: (&str, &str), target: &str, effects: &str) {
    assert_eq!(modules_target(&[module], target), [uncertain_target(effects)]);
}

#[test_case("from pkg.reg import quiet\n\n\ndef helper(x):\n    return quiet(x)\n\n\nVALUE = helper(0)\n" ; "harmless_callee")]
#[test_case("def helper():\n    import pkg.reg\n\n\nhelper()\n" ; "import_in_an_own_function")]
#[test_case("def helper():\n    return len([])\n\n\nhelper()\n" ; "own_function_outside_the_run")]
fn uncertain_lazy_import_leaves_through_own_code(target: &str) {
    assert_eq!(modules_target(&[REGISTER], target), Vec::<String>::new());
}

const QUIET: (&str, &str) = (
    "pkg/reg.py",
    "class Quiet:\n    def __enter__(self):\n        return self\n\n    def __exit__(self, *args):\n        return None\n\n    \
     def __iter__(self):\n        return self\n\n    def __next__(self):\n        return 1\n\n    \
     def __getitem__(self, key):\n        return key\n\n    def __call__(self):\n        return 1\n",
);

#[test_case(&[("pkg/reg.py", "def install():\n    pass\n")], INSTALL ; "harmless_function")]
#[test_case(&[("pkg/reg.py", "def install():\n    count = 0\n    count += 1\n    del count\n    for item in ():\n        pass\n    return \", \".join([])\n")], INSTALL ; "local_names")]
#[test_case(&[("pkg/reg.py", "def install():\n    def helper():\n        return 1\n\n    class Local:\n        pass\n\n    return helper(), Local()\n")], INSTALL ; "nested_definitions_called")]
#[test_case(&[("pkg/reg.py", "def install():\n    from pkg.quiet import width\n\n    def run():\n        return width()\n\n    def other(width):\n        return width\n\n    return run()\n"), ("pkg/quiet.py", "def width():\n    return 1\n")], INSTALL ; "nested_function_using_an_enclosing_import")]
#[test_case(&[("pkg/reg.py", "class Thing:\n    def __init__(self):\n        self.size = 1\n\n    def grow(self):\n        return self.size\n")], "from pkg.reg import Thing\n\nThing().grow()\n" ; "instance_attributes_set_while_built")]
#[test_case(&[("pkg/reg.py", "def install(value=0):\n    try:\n        assert value\n    except AssertionError:\n        pass\n")], INSTALL ; "assert_inside_a_matching_handler")]
#[test_case(&[("pkg/reg.py", "def install():\n    def reset():\n        cache = []\n        cache.append(1)\n\n    items = []\n    items.append(1)\n")], INSTALL ; "fresh_object_beside_a_nested_function")]
#[test_case(&[("pkg/reg.py", "def install():\n    holder = []\n    holder.debug = True\n    holder[0] = 1\n")], INSTALL ; "store_on_a_fresh_object")]
#[test_case(&[("pkg/reg.py", "def install():\n    try:\n        raise ValueError\n    except Exception:\n        pass\n")], INSTALL ; "error_caught_by_except_exception")]
#[test_case(&[("pkg/thing.py", "class Thing:\n    @property\n    def value(self):\n        return 1\n\n    @value.setter\n    def value(self, new):\n        pass\n")], "from pkg.thing import Thing\n\nthing = Thing()\nthing.value\n" ; "harmless_property_with_a_setter")]
#[test_case(&[("pkg/reg.py", "class Base:\n    def __init__(self):\n        self.setup()\n\n    def setup(self):\n        pass\n\n\nclass Sub(Base):\n    def setup(self):\n        return 1\n")], "from pkg.reg import Sub\n\nSUB = Sub()\n" ; "harmless_override")]
#[test_case(&[("pkg/reg.py", "def install():\n    import pkg.quiet\n"), ("pkg/quiet.py", "def _setup():\n    return 1\n\n\n_setup()\n")], INSTALL ; "imported_module_calling_its_own_harmless_function")]
#[test_case(&[("pkg/compiled.pyi", COMPILED), ("pkg/reg.py", "from pkg.compiled import Engine\n\n\ndef install():\n    return Engine()\n")], INSTALL ; "function_building_a_compiled_class")]
#[test_case(&[("pkg/reg.py", "def install():\n    def helper() -> int:\n        return 1\n\n    return helper()\n")], INSTALL ; "nested_function_with_a_return_annotation")]
#[test_case(&[("pkg/reg.py", "def install():\n    items: list = []\n    items.append(1)\n    return items\n")], INSTALL ; "annotated_fresh_local")]
#[test_case(&[("pkg/reg.py", "def install():\n    import json as encoder\n\n    return encoder\n")], INSTALL ; "import_renamed_in_a_body")]
#[test_case(&[("pkg/reg.py", "def install():\n    return lambda item: item\n")], INSTALL ; "lambda_in_a_body")]
#[test_case(&[("pkg/reg.py", "def install():\n    return [item for item in ()]\n")], INSTALL ; "comprehension_in_a_body")]
#[test_case(&[("pkg/reg.py", "def install():\n    first, [second, *rest] = 1, [2, 3]\n    return first, second, rest\n")], INSTALL ; "unpacked_locals")]
#[test_case(&[("pkg/reg.py", "def install():\n    try:\n        raise ValueError\n    except (TypeError, ValueError):\n        pass\n")], INSTALL ; "error_caught_by_a_tuple")]
#[test_case(&[("pkg/reg.py", "import builtins\n\n\ndef install():\n    try:\n        raise ValueError\n    except builtins.ValueError:\n        pass\n")], INSTALL ; "error_caught_by_a_dotted_name")]
#[test_case(&[("pkg/reg.py", "def mark(function):\n    function.marked = True\n    if function:\n        return function\n    return function\n")], "from pkg.reg import mark\n\n\n@mark\ndef wrapped():\n    pass\n" ; "marking_decorator_returning_it_twice")]
#[test_case(&[("pkg/reg.py", "import abc\n\n\nclass Abstract(metaclass=abc.ABCMeta):\n    pass\n")], "from pkg.reg import Abstract\n\nABSTRACT = Abstract()\n" ; "class_with_a_harmless_metaclass_called")]
#[test_case(&[("pkg/reg.py", "import abc\n\n\nclass Abstract(metaclass=abc.ABCMeta):\n    def size(self):\n        return 0\n")], "from pkg.reg import Abstract\n\nABSTRACT = Abstract()\n" ; "class_with_a_harmless_metaclass_and_a_method_called")]
#[test_case(&[("pkg/reg.py", "class Base:\n    def __init__(self):\n        self.size = 1\n\n\nclass Sub(Base):\n    def __init__(self):\n        super().__init__()\n")], "from pkg.reg import Sub\n\nSUB = Sub()\n" ; "initializer_calling_its_base")]
#[test_case(&[("pkg/reg.py", "class Top:\n    pass\n\n\nclass Left(Top):\n    pass\n\n\nclass Right(Top):\n    pass\n\n\nclass Bottom(Left, Right):\n    pass\n")], "from pkg.reg import Bottom\n\n\nclass Mine(Bottom):\n    pass\n" ; "subclass_of_a_diamond")]
#[test_case(&[("pkg/reg.py", "class Quiet:\n    def __enter__(self):\n        return self\n\n    def __exit__(self, *args):\n        return None\n\n\ndef install():\n    with Quiet() as quiet:\n        return quiet\n")], INSTALL ; "with_over_a_local_harmless_class")]
#[test_case(&[("pkg/ctx.py", QUIET.1), ("pkg/reg.py", "from pkg.ctx import Quiet\n\n\ndef install():\n    with Quiet():\n        pass\n")], INSTALL ; "with_over_an_imported_harmless_class")]
#[test_case(&[("pkg/reg.py", "import contextlib\nfrom contextlib import suppress\n\n\ndef install():\n    with contextlib.suppress(ValueError), suppress(KeyError):\n        pass\n")], INSTALL ; "with_over_listed_context_managers")]
#[test_case(&[QUIET], "from pkg.reg import Quiet\n\nQUIET = Quiet()\nwith QUIET:\n    pass\nfor item in QUIET:\n    pass\nQUIET[0]\nQUIET()\n" ; "harmless_protocol_methods")]
#[test_case(&[("pkg/reg.py", "class Items:\n    def __iter__(self):\n        return Steps()\n\n\nclass Steps:\n    pass\n")],"from pkg.reg import Items\n\nfor item in Items():\n    pass\n" ; "iterator_from_another_object")]
#[test_case(&[("pkg/reg.py", "class Plain:\n    pass\n")], "from pkg.reg import Plain\n\nPLAIN = [Plain()]\nPLAIN[0]\n" ; "item_of_a_list")]
#[test_case(&[("pkg/reg.py", "class Plain:\n    pass\n")], "from pkg.reg import Plain\n\nwith Plain():\n    pass\n" ; "with_on_a_class_without_enter")]
#[test_case(&[("pkg/reg.py", "class Plain:\n    pass\n\n\nPLAIN = Plain()\n")], "from pkg.reg import PLAIN\n\nPLAIN()\n" ; "instance_of_a_class_without_call")]
#[test_case(&[STAR], "from pkg.reg import *\n\nprint(len(\"x\"))\n" ; "builtin_beside_a_star_import")]
#[test_case(&[STAR], "from pkg.reg import *\n\n\ndef install():\n    return 1\n\n\ninstall()\n" ; "star_imported_name_rebound")]
#[test_case(&[STAR], "from pkg.reg import *\n\nmissing()\n" ; "name_no_star_import_binds")]
#[test_case(&[("pkg/other.py", "class C:\n    def __new__(cls):\n        def make():\n            return SHARED\n\n        return super().__new__(cls)\n\n    def __init__(self):\n        def put():\n            self.x = 1\n\n        put()\n\n\nSHARED = object()\n")], BUILD_C ; "constructor_building_its_instance")]
#[test_case(&[("pkg/other.py", "class C:\n    size = 1\n    label: str\n    width: int = 1\n    size += 1\n\n    def go(self):\n        return self\n")], "from pkg.other import C\n\nC().go()\n" ; "class_body_binding_other_names")]
#[test_case(&[("pkg/reg.py", "ITEMS = (1, 2)\n\n\ndef install():\n    for item in ITEMS:\n        return item\n")], INSTALL ; "loop_over_a_literal_of_the_module")]
#[test_case(&[("pkg/reg.py", "ITEMS = frozenset((1, 2))\n\n\ndef install():\n    return 1 in ITEMS\n")], INSTALL ; "membership_in_a_container_of_literals")]
#[test_case(&[("pkg/reg.py", "def make():\n    return []\n\n\nITEMS = tuple(make())\n\n\ndef install():\n    return 1 in ITEMS\n")], INSTALL ; "membership_in_a_built_container")]
#[test_case(&[("pkg/reg.py", "class Config:\n    ITEMS = iter([1])\n\n\ndef install():\n    return 1 in Config.ITEMS\n")], INSTALL ; "membership_in_a_class_attribute")]
#[test_case(&[("pkg/data.py", "ITEMS = (1,)\n"), ("pkg/again.py", "from pkg.data import ITEMS\n"), ("pkg/reg.py", "from pkg.again import ITEMS\n\n\ndef install():\n    return 1 in ITEMS\n")], INSTALL ; "membership_in_a_re_exported_literal")]
#[test_case(&[("pkg/reg.py", "STATE = 0\n\n\ndef install():\n    def bump():\n        global STATE\n        STATE = 1\n\n    return bump\n")], INSTALL ; "returned_closure_writing_a_global")]
#[test_case(&[("pkg/reg.py", "def install():\n    count = 0\n\n    def bump():\n        nonlocal count\n        count = 1\n\n    return bump\n")], INSTALL ; "returned_closure_writing_a_nonlocal")]
fn uncertain_lazy_import_leaves_through(modules: &[(&str, &str)], target: &str) {
    assert_eq!(modules_target(modules, target), Vec::<String>::new());
}

const API: (&str, &str) = ("pkg/api.py", "from pkg.lib import SETTINGS, Hooked, touch\n");
const LIB: (&str, &str) = (
    "pkg/lib.py",
    "import abc\nimport typing\n\nLOG = []\n\n\n\
def touch(*args, **kwargs):\n    LOG.append(args)\n    return 1\n\n\n\
def factory(*args):\n    LOG.append(args)\n\n    def decorate(function):\n        return function\n\n    return decorate\n\n\n\
class Hooked:\n    def __init_subclass__(cls, **kwargs):\n        LOG.append(cls)\n\n\n\
class Generic(typing.Generic[typing.TypeVar(\"T\")]):\n    def __init_subclass__(cls, **kwargs):\n        LOG.append(cls)\n\n\n\
class Meta(type):\n    def __init__(cls, name, bases, namespace):\n        LOG.append(name)\n\n\n\
class Metered(metaclass=Meta):\n    pass\n\n\n\
class Abstract(metaclass=abc.ABCMeta):\n    pass\n\n\n\
class Tool:\n    def __init__(self, *args):\n        LOG.append(args)\n\n    def run(self, *args):\n        LOG.append(self)\n\n    \
@classmethod\n    def build(cls, *args):\n        LOG.append(cls)\n        return cls\n\n    @property\n    def flag(self):\n        \
LOG.append(self)\n        return self.run\n\n    def __contains__(self, item):\n        LOG.append(item)\n        return False\n\n    \
alias = touch\n\n\n\
TOOL = Tool()\nSETTINGS = {\"a\": 1}\nVALUE = touch()\n",
);

// The shapes the PyPI corpus survey found, reduced: each stands for modules of released packages.
#[test_case("from pkg import lib\n\nlib.touch()\n", "`pkg.lib.touch` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "call_through_a_module_attribute")]
#[test_case("import pkg.lib\n\npkg.lib.touch()\n", "`pkg.lib.touch` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "call_through_a_dotted_module_attribute")]
#[test_case("from pkg import lib\n\nTOOL = lib.Tool()\n", "`pkg.lib.Tool` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "class_built_through_a_module_attribute")]
#[test_case("from pkg import lib\n\nrun = lib.touch\nrun()\n", "`pkg.lib.touch` (call at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "call_through_a_module_level_alias")]
#[test_case("from pkg import lib\n\nMaker = lib.Tool\nTOOL = Maker()\n", "`pkg.lib.Tool` (call at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "class_built_through_a_module_level_alias")]
#[test_case("from pkg.lib import Tool\n\nTool.build()\n", "`pkg.lib.Tool.build` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "classmethod_called_through_its_class")]
#[test_case("from pkg.lib import VALUE\n\nVALUE.run()\n", "`pkg.lib.VALUE.run` (call at `pkg/target.py:3`)" ; "method_of_a_value_another_module_made")]
#[test_case("from pkg.lib import TOOL\n\nTOOL.alias()\n", "`pkg.lib.TOOL.alias` (call at `pkg/target.py:3`)" ; "method_bound_to_another_function")]
#[test_case(
    "import functools\n\nfrom pkg.lib import touch\n\n\n@functools.lru_cache(maxsize=touch())\ndef cached():\n    pass\n",
    "`pkg.lib.touch` (call at `pkg/target.py:6`; changes `pkg.lib.LOG`)"
    ; "call_in_a_decorator_argument"
)]
#[test_case("from pkg.lib import touch\n\n\ndef handle(value=touch()):\n    pass\n", "`pkg.lib.touch` (call at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "call_in_a_parameter_default")]
#[test_case("from pkg.lib import touch\n\nif touch():\n    pass\n", "`pkg.lib.touch` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "call_in_an_if_test")]
#[test_case("from pkg.lib import touch\n\nITEMS = [touch(item) for item in range(2)]\n", "`pkg.lib.touch` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "call_in_a_comprehension")]
#[test_case("from pkg.lib import touch\n\nwith touch():\n    pass\n", "`pkg.lib.touch` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "call_as_a_with_context")]
#[test_case("from pkg.lib import touch\n\nfor item in touch():\n    pass\n", "`pkg.lib.touch` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "call_as_a_for_iterable")]
#[test_case("from pkg.lib import touch\n\n\nclass Holder:\n    VALUE = touch()\n", "`pkg.lib.touch` (call at `pkg/target.py:5`; changes `pkg.lib.LOG`)" ; "call_in_a_class_body")]
#[test_case("from pkg.lib import touch\n\nFLAG = True\nif FLAG:\n    touch()\n", "`pkg.lib.touch` (call at `pkg/target.py:5`; changes `pkg.lib.LOG`)" ; "call_inside_an_if_body")]
#[test_case("from pkg.lib import touch\n\ntry:\n    touch()\nexcept ImportError:\n    pass\n", "`pkg.lib.touch` (call at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "call_inside_a_try_body")]
#[test_case("from pkg.lib import touch\n\ntry:\n    import json\nexcept ImportError:\n    touch()\n", "`pkg.lib.touch` (call at `pkg/target.py:6`; changes `pkg.lib.LOG`)" ; "call_inside_a_try_handler")]
#[test_case("from pkg.lib import touch\n\ntry:\n    pass\nfinally:\n    touch()\n", "`pkg.lib.touch` (call at `pkg/target.py:6`; changes `pkg.lib.LOG`)" ; "call_inside_a_try_finally")]
#[test_case("from pkg.lib import touch\n\nfor item in range(2):\n    touch(item)\n", "`pkg.lib.touch` (call at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "call_inside_a_for_body")]
#[test_case(
    "import contextlib\n\nfrom pkg.lib import touch\n\nwith contextlib.suppress(ValueError):\n    touch()\n",
    "`pkg.lib.touch` (call at `pkg/target.py:6`; changes `pkg.lib.LOG`)"
    ; "call_inside_a_with_body"
)]
#[test_case("from pkg.lib import touch\n\n\ndef main():\n    return touch()\n\n\nmain()\n", "`pkg.lib.touch` (call at `pkg/target.py:8`; changes `pkg.lib.LOG`)" ; "function_the_module_calls")]
#[test_case("from pkg import lib\n\n\n@lib.touch\ndef handler():\n    pass\n", "`pkg.lib.touch` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_through_a_module_attribute")]
#[test_case("import pkg.lib\n\n\n@pkg.lib.touch\ndef handler():\n    pass\n", "`pkg.lib.touch` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_through_a_dotted_module_attribute")]
#[test_case("from pkg.lib import factory\n\n\n@factory(\"x\")\ndef handler():\n    pass\n", "`pkg.lib.factory` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_factory_imported_by_name")]
#[test_case("from pkg import lib\n\n\n@lib.factory(\"x\")\ndef handler():\n    pass\n", "`pkg.lib.factory` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_factory_through_a_module_attribute")]
#[test_case("from pkg.lib import touch\n\n\n@touch\nclass Handler:\n    pass\n", "`pkg.lib.touch` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_on_a_class")]
#[test_case("from pkg.lib import touch\n\n\nclass Handler:\n    @touch\n    def handle(self):\n        pass\n", "`pkg.lib.touch` (decorator at `pkg/target.py:5`; changes `pkg.lib.LOG`)" ; "decorator_on_a_method")]
#[test_case("from pkg.lib import touch\n\nFLAG = True\nif FLAG:\n\n    @touch\n    def handler():\n        pass\n", "`pkg.lib.touch` (decorator at `pkg/target.py:6`; changes `pkg.lib.LOG`)" ; "decorator_inside_an_if_body")]
#[test_case("from pkg.lib import Tool\n\n\n@Tool\ndef handler():\n    pass\n", "`pkg.lib.Tool` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_that_is_a_class")]
#[test_case("from pkg.lib import Tool\n\n\n@Tool.build\ndef handler():\n    pass\n", "`pkg.lib.Tool.build` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_that_is_a_classmethod")]
#[test_case("from pkg.lib import VALUE\n\n\n@VALUE\ndef handler():\n    pass\n", "`pkg.lib.VALUE` (decorator at `pkg/target.py:4`)" ; "decorator_held_as_a_value")]
#[test_case("from pkg.lib import TOOL\n\n\n@TOOL.run\ndef handler():\n    pass\n", "`pkg.lib.Tool.run` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_that_is_a_method_of_an_instance")]
#[test_case("from pkg import lib\n\n\n@lib.TOOL.flag\ndef handler():\n    pass\n", "`pkg.lib.Tool.flag` (method, read at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_that_reads_a_property_through_a_module")]
#[test_case("from pkg import lib\n\n\nclass Mine(lib.Hooked):\n    pass\n", "`pkg.lib.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "init_subclass_through_a_module_attribute")]
#[test_case("from pkg.lib import Generic\n\n\nclass Mine(Generic[int]):\n    pass\n", "`pkg.lib.Generic.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "init_subclass_through_a_subscripted_base")]
#[test_case("from pkg.lib import Hooked, Tool\n\n\nclass Mine(Tool, Hooked):\n    pass\n", "`pkg.lib.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "init_subclass_with_several_bases")]
#[test_case(
    "import abc\n\nfrom pkg.lib import Hooked\n\n\nclass Mine(Hooked, metaclass=abc.ABCMeta):\n    pass\n",
    "`pkg.lib.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:6`; changes `pkg.lib.LOG`)"
    ; "init_subclass_beside_a_metaclass_keyword"
)]
#[test_case("from pkg.lib import Hooked\n\n\nclass Outer:\n    class Inner(Hooked):\n        pass\n", "`pkg.lib.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:5`; changes `pkg.lib.LOG`)" ; "subclass_hook_in_a_class_body")]
#[test_case(
    "from pkg.lib import Hooked\n\nFLAG = True\nif FLAG:\n\n    class Mine(Hooked):\n        pass\n",
    "`pkg.lib.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:6`; changes `pkg.lib.LOG`)"
    ; "subclass_hook_inside_an_if_body"
)]
#[test_case("from pkg.lib import Tool\n\nTool().run()\n", "`pkg.lib.Tool` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`); `pkg.lib.Tool.run` (method at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "method_call_on_an_instance_built_in_place")]
#[test_case("from pkg import lib\n\nlib.TOOL.run()\n", "`pkg.lib.Tool.run` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "method_call_on_an_instance_of_a_module")]
#[test_case("from pkg.lib import TOOL\n\nFLAG = True\nif FLAG:\n    TOOL.run()\n", "`pkg.lib.Tool.run` (call at `pkg/target.py:5`; changes `pkg.lib.LOG`)" ; "method_call_inside_an_if_body")]
#[test_case(
    "from pkg.lib import Tool\n\nTOOL = Tool()\nFLAG = TOOL.flag\n",
    "`pkg.lib.Tool` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`); `pkg.lib.Tool.flag` (method, read at `pkg/target.py:4`; changes `pkg.lib.LOG`)"
    ; "property_read_on_a_module_level_instance"
)]
#[test_case("from pkg.lib import TOOL\n\nFOUND = 1 in TOOL\n", "`pkg.lib.Tool.__contains__` (method at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "in_on_an_instance_with_contains")]
#[test_case("from pkg import _native\n\n_native.make()\n", "`pkg._native.make` (call at `pkg/target.py:3`)" ; "compiled_module_without_a_stub_called")]
#[test_case("from pkg._native import Engine\n\nENGINE = Engine()\n", "`pkg._native.Engine` (call at `pkg/target.py:3`)" ; "compiled_module_without_a_stub_class_built")]
#[test_case("from pkg._native import Base\n\n\nclass Mine(Base):\n    pass\n", "`pkg._native.Base` (subclass-hook at `pkg/target.py:4`)" ; "compiled_module_without_a_stub_as_a_base")]
#[test_case("from pkg._native import Engine\n\nENGINE = Engine()\nENGINE.start()\n", "`pkg._native.Engine` (call at `pkg/target.py:3`); `pkg._native.Engine.start` (method at `pkg/target.py:4`)" ; "compiled_module_without_a_stub_instance_method")]
#[test_case("from pkg._native import cached\n\n\n@cached\ndef handler():\n    pass\n", "`pkg._native.cached` (decorator at `pkg/target.py:4`)" ; "compiled_module_without_a_stub_as_a_decorator")]
#[test_case("import pkg.lib\n\nTOOL = pkg.lib.Tool()\n", "`pkg.lib.Tool` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "class_built_through_a_dotted_module_attribute")]
#[test_case("import pkg.lib\n\n\n@pkg.lib.factory(\"x\")\ndef handler():\n    pass\n", "`pkg.lib.factory` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_factory_through_a_dotted_module_attribute")]
#[test_case("from pkg.lib import touch\n\n\n@touch.for_db(\"x\")\ndef handler():\n    pass\n", "`pkg.lib.touch.for_db` (decorator at `pkg/target.py:4`)" ; "decorator_that_is_an_attribute_of_a_function")]
#[test_case(
    "from pkg.lib import touch\n\n\ndef own(value):\n    touch(value)\n\n    def decorate(function):\n        return function\n\n    return decorate\n\n\n@own(1)\ndef handler():\n    pass\n",
    "`pkg.lib.touch` (decorator at `pkg/target.py:13`; changes `pkg.lib.LOG`)"
    ; "own_decorator_factory_calling_an_imported_function"
)]
#[test_case("from pkg.api import Hooked\n\n\nclass Mine(Hooked):\n    pass\n", "`pkg.lib.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "init_subclass_through_a_reexport")]
#[test_case("from pkg.lib import SETTINGS\n\n\nclass Mine(SETTINGS.Base):\n    pass\n", "`pkg.lib.SETTINGS.Base` (subclass-hook at `pkg/target.py:4`)" ; "base_an_attribute_of_imported_data")]
#[test_case("from pkg.api import touch\n\n\n@touch\ndef handler():\n    pass\n", "`pkg.lib.touch` (decorator at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "decorator_through_a_reexport")]
#[test_case("from pkg.lib import Tool\n\nTool.build().run()\n", "`pkg.lib.Tool.build` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`); `pkg.lib.Tool.build.run` (method at `pkg/target.py:3`)" ; "method_call_on_what_a_classmethod_returns")]
#[test_case("from pkg.lib import factory\n\nfactory().run()\n", "`pkg.lib.factory` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`); `pkg.lib.factory.run` (method at `pkg/target.py:3`)" ; "method_call_on_what_a_function_returns")]
#[test_case("from pkg.lib import touch\n\ntouch().run()\n", "`pkg.lib.touch` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "method_call_on_a_literal_a_function_returns")]
#[test_case("from pkg.lib import TOOL\n\nfor item in range(2):\n    TOOL.run(item)\n", "`pkg.lib.Tool.run` (call at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "method_call_inside_a_for_body")]
#[test_case(
    "import contextlib\n\nfrom pkg.lib import TOOL\n\nwith contextlib.suppress(ValueError):\n    TOOL.run()\n",
    "`pkg.lib.Tool.run` (call at `pkg/target.py:6`; changes `pkg.lib.LOG`)"
    ; "method_call_inside_a_with_body"
)]
#[test_case("from pkg.lib import Tool\n\nFLAG = Tool().flag\n", "`pkg.lib.Tool` (call at `pkg/target.py:3`; changes `pkg.lib.LOG`); `pkg.lib.Tool.flag` (method, read at `pkg/target.py:3`; changes `pkg.lib.LOG`)" ; "property_read_on_an_instance_built_in_place")]
fn uncertain_lazy_import_reports_a_corpus_pattern(target: &str, effects: &str) {
    assert_eq!(modules_target(&[LIB, API], target), [uncertain_target(effects)]);
}

#[test_case("from pkg import lib\n\n\nclass Mine(lib.Metered):\n    pass\n", "`pkg.lib.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "metaclass_through_a_module_attribute")]
#[test_case("from pkg import lib\n\nBase = lib.Metered\n\n\nclass Mine(Base):\n    pass\n", "`pkg.lib.Meta` (subclass-hook at `pkg/target.py:6`; changes `pkg.lib.LOG`)" ; "metaclass_through_a_module_level_alias")]
#[test_case("import pkg.lib\n\n\nclass Mine(pkg.lib.Metered):\n    pass\n", "`pkg.lib.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "metaclass_through_a_dotted_module_attribute")]
#[test_case("from pkg.lib import Metered\n\n\nclass Mine(Metered[int]):\n    pass\n", "`pkg.lib.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "metaclass_through_a_subscripted_base")]
#[test_case(
    "from pkg.lib import Metered\n\n\nclass Base(Metered):\n    pass\n\n\nclass Mine(Base):\n    pass\n",
    "`pkg.lib.Meta` (subclass-hook, x2, first at `pkg/target.py:4`; changes `pkg.lib.LOG`)"
    ; "metaclass_inherited_through_an_own_class"
)]
#[test_case("from pkg.lib import *\n\n\nclass Mine(Metered):\n    pass\n", "`pkg.lib.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "metaclass_through_a_star_import")]
#[test_case("from pkg.lib import Metered, Tool\n\n\nclass Mine(Tool, Metered):\n    pass\n", "`pkg.lib.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.lib.LOG`)" ; "metaclass_with_several_bases")]
fn uncertain_lazy_import_reports_a_metaclass_a_base_brings(target: &str, effects: &str) {
    assert_eq!(modules_target(&[LIB, API], target), [uncertain_target(effects)]);
}

#[test_case("from pkg.lib import touch\n\n\ndef main():\n    return touch()\n" ; "function_the_module_never_calls")]
#[test_case("from pkg.lib import SETTINGS\n\nKEYS = SETTINGS.keys()\n" ; "method_of_imported_literal_data")]
#[test_case("from pkg.api import SETTINGS\n\nKEYS = SETTINGS.keys()\n" ; "method_of_reexported_literal_data")]
#[test_case("from pkg.lib import SETTINGS\n\n\n@SETTINGS.get\ndef handler():\n    pass\n" ; "decorator_that_is_a_read_only_method_of_imported_data")]
#[test_case("from pkg.lib import SETTINGS\n\nCOPY = SETTINGS.copy()\nCOPY.update(b=2)\n" ; "method_of_a_copy_of_imported_literal_data")]
fn uncertain_lazy_import_leaves_a_corpus_pattern(target: &str) {
    assert_eq!(modules_target(&[LIB, API], target), Vec::<String>::new());
}

#[test]
fn uncertain_lazy_import_leaves_an_installed_module() {
    let root = installed_project("", SIX_MAIN, &[("six.py", "VALUE = 1\n")]);
    assert_eq!(lazy_reports(root.path(), "SMP318,SMP319", &["--no-cache"]), Vec::<String>::new());
}

#[test]
fn uncertain_lazy_import_skips_the_package_of_the_importer() {
    let files = [
        ("pkg/__init__.py", "from pkg.helper import mutate_module\n\nmutate_module()\n"),
        ("pkg/helper.py", HELPER),
        ("pkg/main.py", "lazy import pkg.leaf\n"),
        ("pkg/leaf.py", "VALUE = 1\n"),
    ];
    assert_eq!(uncertain_of("", "SMP319", &files), Vec::<String>::new());
}

// A module holding `VERSION`, a string literal, and `Cfg.NAME`, a string class attribute, with a `str` subclass whose
// `upper` changes module state, which a rebinding may put in either.
const REBINDABLE: &str = "LOG = []\nVERSION = \"1.2\"\nKEY = \"VERSION\"\n\n\nclass S(str):\n    def upper(self):\n        \
                          LOG.append(1)\n        return \"X\"\n\n\nclass Cfg:\n    NAME = \"x\"\n";

fn rebound_target(conf: &str, setup: &str, read: &str) -> Vec<String> {
    let target = format!("from pkg import conf\n\nconf.{read}.upper()\n");
    modules_target(&[("pkg/conf.py", &format!("{REBINDABLE}{conf}")), ("pkg/setup.py", setup)], &target)
}

#[test_case("globals()[KEY] = S(\"x\")\n", "" ; "namespace_key_computed")]
#[test_case("del globals()[\"VERSION\"]\n", "" ; "namespace_key_deleted")]
#[test_case("globals().update(VERSION=S(\"x\"))\n", "" ; "namespace_updated")]
#[test_case("exec(\"VERSION = 1\", globals())\n", "" ; "namespace_passed_on")]
#[test_case("vars()[\"VERSION\"] = S(\"x\")\n", "" ; "module_vars")]
#[test_case("(lambda: globals().update(VERSION=S(\"x\")))()\n", "" ; "namespace_updated_in_a_lambda")]
#[test_case("\n\nclass Setter(object):\n    @staticmethod\n    def set() -> None:\n        globals()[\"VERSION\"] = S(\"x\")\n", "" ; "namespace_key_in_a_method")]
#[test_case("", "from pkg import conf\n\nsetattr(conf, conf.KEY, conf.S(\"x\"))\n" ; "computed_name_set_by_another_module")]
#[test_case("", "from pkg import conf\n\nvars(conf)[\"VERSION\"] = conf.S(\"x\")\n" ; "namespace_key_set_by_another_module")]
#[test_case("", "from pkg import conf\n\nvars(conf)[conf.KEY] = conf.S(\"x\")\n" ; "computed_namespace_key_set_by_another_module")]
#[test_case("for VERSION in [S(\"x\")]:\n    pass\n", "" ; "loop_target")]
#[test_case("import contextlib\nwith contextlib.nullcontext(S(\"x\")) as VERSION:\n    pass\n", "" ; "with_target")]
#[test_case("match S(\"x\"):\n    case VERSION:\n        pass\n", "" ; "match_capture")]
#[test_case("CHECK = (VERSION := S(\"x\"))\n", "" ; "assignment_expression")]
#[test_case("CHECK = [(VERSION := item) for item in [S(\"x\")]]\n", "" ; "assignment_expression_in_a_comprehension")]
fn uncertain_lazy_import_reports_a_rebound_variable(conf: &str, setup: &str) {
    let effects = "`pkg.conf.VERSION.upper` (call at `pkg/target.py:3`)";
    assert_eq!(rebound_target(conf, setup, "VERSION"), [uncertain_target(effects)]);
}

#[test_case("X = globals().get(\"VERSION\")\n" ; "namespace_read")]
#[test_case("X = \"VERSION\" in globals()\n" ; "namespace_membership")]
#[test_case("print(**globals())\n" ; "namespace_unpacked")]
#[test_case("\n\ndef f():\n    vars()[\"VERSION\"] = 1\n    locals()[\"VERSION\"] = 1\n" ; "function_locals")]
#[test_case("\n\ndef f():\n    for VERSION in [S(\"x\")]:\n        pass\n" ; "loop_target_in_a_function")]
#[test_case("import contextlib\nwith contextlib.nullcontext():\n    pass\n" ; "with_without_a_target")]
#[test_case("match 1:\n    case 1:\n        pass\n" ; "match_without_a_capture")]
#[test_case("CHECK = lambda: (VERSION := S(\"x\"))\n" ; "assignment_expression_in_a_lambda")]
#[test_case("vars(Cfg)[\"VERSION\"]\n" ; "namespace_of_an_object_read")]
#[test_case("vars(Cfg())[\"VERSION\"] = 1\n" ; "namespace_of_a_new_object_set")]
fn uncertain_lazy_import_leaves_a_variable_nothing_rebinds(conf: &str) {
    assert_eq!(rebound_target(conf, "", "VERSION"), Vec::<String>::new());
}

#[test_case("setattr(Cfg, KEY, S(\"y\"))\n", "", "Cfg.NAME" ; "attribute_name_computed")]
#[test_case("delattr(Cfg, \"NAME\")\n", "", "Cfg.NAME" ; "attribute_deleted")]
#[test_case(
    "\n\nclass Base:\n    NAME = \"x\"\n\n    def __init_subclass__(cls):\n        cls.NAME = S(\"y\")\n\n\nclass Sub(Base):\n    pass\n",
    "", "Sub.NAME"
    ; "init_subclass_receiver"
)]
#[test_case("", "from pkg.conf import Cfg, S\n\nCfg.NAME = S(\"y\")\n", "Cfg.NAME" ; "set_by_another_module")]
#[test_case(
    "\n\nclass Meta(type):\n    def __getattribute__(cls, name):\n        return S(\"y\")\n\n\nclass Typed(metaclass=Meta):\n    NAME = \"x\"\n",
    "", "Typed.NAME"
    ; "metaclass_getattribute"
)]
fn uncertain_lazy_import_reports_a_rebound_class_attribute(conf: &str, setup: &str, read: &str) {
    let effects = format!("`pkg.conf.{read}.upper` (call at `pkg/target.py:3`)");
    assert_eq!(rebound_target(conf, setup, read), [uncertain_target(&effects)]);
}

#[test_case("\n\nclass Holder(Cfg):\n    def set(self):\n        self.NAME = S(\"y\")\n", "Cfg.NAME" ; "instance_store")]
#[test_case("\n\nclass Maker:\n    @staticmethod\n    def make(cls):\n        cls.NAME = S(\"y\")\n", "Cfg.NAME" ; "static_method_parameter")]
#[test_case(
    "\n\nclass Meta(type):\n    def describe(cls):\n        return 1\n\n\nclass Typed(metaclass=Meta):\n    NAME = \"x\"\n",
    "Typed.NAME"
    ; "metaclass_without_the_attribute"
)]
fn uncertain_lazy_import_leaves_a_class_attribute_nothing_rebinds(conf: &str, read: &str) {
    assert_eq!(rebound_target(conf, "", read), Vec::<String>::new());
}

// `conf.run` uses `ITEMS`, which `pkg.data` binds and `conf` only re-exports, so nothing `conf` trusts is rebound;
// `It`'s hooks change module state.
fn reexported_target(value: &str, uses: &str, setup: &str) -> Vec<String> {
    let data = format!(
        "LOG = []\nITEMS = {value}\n\n\nclass It:\n    def __iter__(self):\n        LOG.append(1)\n        return iter(())\n\n    \
         def __len__(self):\n        LOG.append(1)\n        return 0\n"
    );
    let conf = format!("from pkg.data import ITEMS\n\n\ndef run():\n    {uses}\n");
    let modules = [("pkg/data.py", data.as_str()), ("pkg/conf.py", conf.as_str()), ("pkg/setup.py", setup)];
    modules_target(&modules, "from pkg import conf\nconf.run()\n")
}

#[test_case("[1]", "for _ in ITEMS:\n        pass" ; "iterated_list")]
#[test_case("object()", "return len(ITEMS)" ; "measured_made_value")]
fn uncertain_lazy_import_reports_a_rebound_variable_another_module_reexports(value: &str, uses: &str) {
    let setup = "from pkg import data\n\ndata.ITEMS = data.It()\n";
    let effects = "`pkg.conf.run` (call at `pkg/target.py:2`) unproven-function-call";
    assert_eq!(reexported_target(value, uses, setup), [uncertain_target(effects)]);
}

#[test_case("[1]", "for _ in ITEMS:\n        pass" ; "iterated_list")]
#[test_case("object()", "return len(ITEMS)" ; "measured_made_value")]
fn uncertain_lazy_import_leaves_a_reexported_variable_nothing_rebinds(value: &str, uses: &str) {
    assert_eq!(reexported_target(value, uses, ""), Vec::<String>::new());
}

// `pkg.other` binds `HANDLERS`, which it or `pkg.helper` fills as the case writes; the target calls `run` on the item
// under `"x"`, and `Handler.run` changes module state.
fn filled_target(other: &str, helper: &str, codes: &str) -> Vec<String> {
    let other = format!(
        "import json\n\nLOG = []\n\n\nclass Handler:\n    def run(self):\n        LOG.append(1)\n\n\n{other}\n"
    );
    let helper = format!("from pkg.other import HANDLERS, Handler\n\n{helper}\n");
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/target.py", "import pkg.helper\nfrom pkg.other import HANDLERS\n\nHANDLERS[\"x\"].run()\n"),
        ("pkg/other.py", other.as_str()),
        ("pkg/helper.py", helper.as_str()),
    ];
    uncertain_of("", codes, &files)
}

// The target imports `pkg.helper` eagerly, so what helper's load calls on `HANDLERS` the lazy import defers too.
#[test_case("HANDLERS = {}\nHANDLERS[\"x\"] = Handler()", "" ; "item_store")]
#[test_case("HANDLERS = dict()\nHANDLERS.update(x=Handler())", "" ; "method_of_a_constructor_call")]
#[test_case("HANDLERS = {}\nALIAS = HANDLERS\nALIAS[\"x\"] = Handler()", "" ; "alias")]
#[test_case("HANDLERS = {}\n\n\ndef fill(table):\n    table[\"x\"] = Handler()\n\n\nfill(HANDLERS)", "" ; "own_function")]
#[test_case("HANDLERS = {}", "HANDLERS[\"x\"] = Handler()" ; "item_store_of_another_module")]
#[test_case("HANDLERS = {}", "HANDLERS.setdefault(\"x\", []).append(Handler())" ; "method_chain_of_another_module")]
fn uncertain_lazy_import_reports_a_container_filled_with_objects(other: &str, helper: &str) {
    let effects = "`pkg.other.HANDLERS[\"x\"].run` (call at `pkg/target.py:4`) unknown-object";
    assert_eq!(filled_target(other, helper, "SMP319"), [uncertain_target(effects)]);
}

#[test_case("HANDLERS = {}\nHANDLERS[\"x\"] = (1, None)", "" ; "item_store")]
#[test_case("HANDLERS = set()\nHANDLERS.update([\"a\", b\"b\"])", "" ; "method_of_a_constructor_call")]
#[test_case("HANDLERS = {\"x\": \"a\"}\njson.dumps(HANDLERS)\nprint(HANDLERS)", "" ; "passed_to_code_outside")]
#[test_case("HANDLERS = {}", "HANDLERS[\"x\"] = \"a\"" ; "item_store_of_another_module")]
fn uncertain_lazy_import_leaves_a_container_filled_with_literals(other: &str, helper: &str) {
    assert_eq!(filled_target(other, helper, "SMP319"), Vec::<String>::new());
}

// The item under `"x"` is a literal, but `pkg.helper` loads with the target and fills `HANDLERS` through a method,
// a change of `pkg.other`'s state rather than code to prove harmless.
#[test]
fn side_effect_lazy_import_reports_a_method_another_module_fills_a_container_with() {
    let effects = "`pkg/helper.py:3` imported-module-assignment: calls `update` on `pkg.other.HANDLERS`, which changes it \
                   in place";
    assert_eq!(filled_target("HANDLERS = {}", "HANDLERS.update(x=-1)", "SMP318,SMP319"), [deferred_target(effects)]);
}

// `pkg.other` logs each name its module `__getattr__` is asked for, and binds `LIMIT`.
const MODULE_GETATTR: &str = "LOG = []\nLIMIT = 3\n\n\ndef __getattr__(name):\n    LOG.append(name)\n    raise \
                              AttributeError(name)\n";

#[test_case("X = hasattr(other, \"missing\")" ; "hasattr")]
#[test_case("X = getattr(other, \"missing\", None)" ; "getattr_with_a_default")]
fn uncertain_lazy_import_reports_a_builtin_read_through_a_module_getattr(read: &str) {
    let target = format!("from pkg import other\n\n{read}\n");
    let effects = "`pkg.other.__getattr__` (method, read at `pkg/target.py:3`; changes `pkg.other.LOG`)";
    assert_eq!(modules_target(&[("pkg/other.py", MODULE_GETATTR)], &target), [uncertain_target(effects)]);
}

#[test_case("X = hasattr(other, \"LIMIT\")" ; "hasattr_of_a_bound_name")]
#[test_case("X = getattr(other, \"LIMIT\", 1)" ; "getattr_of_a_bound_name")]
#[test_case("X = hasattr(\"a\", \"missing\")" ; "builtin_object")]
fn uncertain_lazy_import_leaves_a_builtin_read_the_module_binds(read: &str) {
    let target = format!("from pkg import other\n\n{read}\n");
    assert_eq!(modules_target(&[("pkg/other.py", MODULE_GETATTR)], &target), Vec::<String>::new());
}

// `pkg.other` defines `add`, whose call changes module state, and `F`, whose every method would too, with an instance
// `E`; the target hands them to a standard library callable as the case writes.
const STDLIB_ARGUMENTS: &str = "LOG = []\n\n\ndef add(a, b):\n    LOG.append(1)\n    return a + b\n\n\nclass F:\n    \
                                def __reduce__(self):\n        LOG.append(2)\n        return (int, ())\n\n    def \
                                __next__(self):\n        LOG.append(3)\n        return 1\n\n    def filter(self, \
                                record):\n        LOG.append(4)\n        return True\n\n\nE = F()\n";

fn stdlib_target(target: &str) -> Vec<String> {
    modules_target(&[("pkg/other.py", STDLIB_ARGUMENTS)], &format!("from pkg.other import E, add\n{target}"))
}

#[test_case("import functools\n\nX = functools.reduce(add, [1, 2])\n", "`pkg.other.add` (call at `pkg/target.py:4`; changes `pkg.other.LOG`)" ; "callable_passed")]
#[test_case(
    "import pickle\n\nX = pickle.dumps(E)\n",
    "`pkg.other.F.__next__` (method at `pkg/target.py:4`; changes `pkg.other.LOG`); `pkg.other.F.__reduce__` (method at `pkg/target.py:4`; changes `pkg.other.LOG`); \
     `pkg.other.F.filter` (method at `pkg/target.py:4`; changes `pkg.other.LOG`)"
    ; "instance_passed"
)]
#[test_case("X = next(E)\n", "`pkg.other.F.__next__` (method at `pkg/target.py:2`; changes `pkg.other.LOG`)" ; "next_of_an_instance")]
fn uncertain_lazy_import_reports_what_an_unlisted_stdlib_callable_is_passed(target: &str, effects: &str) {
    assert_eq!(stdlib_target(target), [uncertain_target(effects)]);
}

#[test_case("import copy\n\nX = copy.copy([1, 2])\n" ; "builtin_values")]
#[test_case("import logging\n\nlogging.getLogger(\"a\").addFilter(E)\n" ; "stored_for_later")]
#[test_case("X = hasattr(E, \"filter\")\nsetattr(E, \"name\", 1)\n" ; "builtin_the_walk_follows")]
fn uncertain_lazy_import_leaves_what_an_unlisted_stdlib_callable_cannot_run(target: &str) {
    assert_eq!(stdlib_target(target), Vec::<String>::new());
}

// `pkg.other` binds `NS` to a namespace and sets one of its attributes; the target calls `NS.run`.
fn namespace_target(store: &str) -> Vec<String> {
    let other = format!(
        "import types\n\nLOG = []\n\n\nclass Handler:\n    def run(self):\n        LOG.append(1)\n\n\n\
         NS = types.SimpleNamespace(run=str)\n{store}\n"
    );
    modules_target(&[("pkg/other.py", other.as_str())], "from pkg.other import NS\n\nNS.run()\n")
}

#[test]
fn uncertain_lazy_import_reports_an_attribute_set_on_a_namespace() {
    let effects = "`pkg.other.NS.run` (call at `pkg/target.py:3`)";
    assert_eq!(namespace_target("NS.run = Handler().run"), [uncertain_target(effects)]);
}

#[test_case("" ; "no_store")]
#[test_case("NS.name = \"b\"" ; "literal_store")]
fn uncertain_lazy_import_leaves_a_namespace_set_to_literals(store: &str) {
    assert_eq!(namespace_target(store), Vec::<String>::new());
}

// Calling what code outside made runs its type's `__call__`, whatever attributes the module set on it.
#[test]
fn uncertain_lazy_import_leaves_a_call_of_an_object_with_an_attribute_set() {
    let other = "import functools\n\nLOG = []\n\n\nclass Handler:\n    def run(self):\n        LOG.append(1)\n\n\n\
                 CACHED = functools.cache(len)\nCACHED.tag = Handler()\n";
    assert_eq!(
        modules_target(&[("pkg/other.py", other)], "from pkg.other import CACHED\n\nCACHED(\"ab\")\n"),
        Vec::<String>::new()
    );
}

// `patch` stores into `pkg.config.table`, which the target indexes while it loads; `Evil` logs each item read.
fn patched_target(store: &str) -> Vec<String> {
    let patcher = format!(
        "from unittest import mock\n\nfrom pkg import config\nfrom pkg.other import Evil\n\n\ndef patch(monkeypatch):\n    {store}\n"
    );
    let modules = [
        ("pkg/patcher.py", patcher.as_str()),
        ("pkg/config.py", "table = {\"compute\": 1}\n"),
        ("pkg/other.py", "LOG = []\n\n\nclass Evil(dict):\n    def __getitem__(self, key):\n        LOG.append(key)\n"),
    ];
    modules_target(&modules, "from pkg.config import table\n\nX = table[\"compute\"]\n")
}

#[test_case("setattr(config, \"table\", Evil())" ; "setattr")]
#[test_case("monkeypatch.setattr(config, \"table\", Evil())" ; "monkeypatch")]
#[test_case("config.table = Evil()" ; "attribute_store")]
#[test_case("config.table += [1]" ; "augmented_store")]
#[test_case("mock.patch.object(config, \"table\")" ; "patch_with_a_mock")]
fn uncertain_lazy_import_reports_a_variable_another_module_sets_to_an_object(store: &str) {
    let effects = "`pkg.config.table.__getitem__` (method at `pkg/target.py:3`) unknown-object";
    assert_eq!(patched_target(store), [uncertain_target(effects)]);
}

#[test_case("setattr(config, \"table\", {})" ; "setattr")]
#[test_case("monkeypatch.setattr(\"pkg.config.table\", value=[None, b\"x\", True, ...])" ; "monkeypatch_by_path")]
#[test_case("config.table = {\"a\": (1, -2), \"b\": {1.5}}" ; "attribute_store")]
#[test_case("mock.patch(\"pkg.config.table\", {})" ; "patch")]
#[test_case("mock.patch.object(config, \"table\", new={})" ; "patch_object")]
fn uncertain_lazy_import_leaves_a_variable_another_module_sets_to_a_literal(store: &str) {
    assert_eq!(patched_target(store), Vec::<String>::new());
}

const FLAG: &str = "import enum\nLOG = []\n\n\nclass Perm(enum.Flag):\n    R = 1\n    W = 2\n";
const MISSING: &str = "\n    @classmethod\n    def _missing_(cls, value):\n        LOG.append(1)\n        return super()._missing_(value)\n";
const POINT: &str = "import typing\nLOG = []\n\n\nclass P(typing.NamedTuple):\n    x: int\n";
const POINT_LEN: &str = "\n    def __len__(self):\n        LOG.append(1)\n        return 1\n";
const POINT_ITER: &str = "\n    def __iter__(self):\n        LOG.append(1)\n        return iter((1,))\n";
const POINT_MAKE: &str =
    "\n    @classmethod\n    def _make(cls, iterable):\n        LOG.append(1)\n        return cls(1)\n";

const MISSING_RUN: &str = "`pkg.other.Perm._missing_` (method at `pkg/target.py:3`; changes `pkg.other.LOG`)";
const REPLACE_RUN: &str = "`pkg.other.P._replace` (method at `pkg/target.py:3`)";

fn hooked_target(other: &str, class: &str, form: &str) -> Vec<String> {
    modules_target(&[("pkg/other.py", other)], &format!("from pkg.other import {class}\n\n{form}\n"))
}

#[test_case(&format!("{FLAG}{MISSING}"), "Perm", "Perm.R & Perm.W", MISSING_RUN ; "flag_and")]
#[test_case(&format!("{FLAG}{MISSING}"), "Perm", "Perm.R ^ Perm.W", MISSING_RUN ; "flag_xor")]
#[test_case(&format!("{FLAG}{MISSING}"), "Perm", "~Perm.R", MISSING_RUN ; "flag_invert")]
#[test_case(&format!("{POINT}{POINT_ITER}"), "P", "P(1)._asdict()", "`pkg.other.P._asdict` (method at `pkg/target.py:3`)" ; "asdict_iterates")]
#[test_case(&format!("{POINT}{POINT_LEN}"), "P", "P(1)._replace(x=2)", REPLACE_RUN ; "replace_measures")]
#[test_case(&format!("{POINT}{POINT_ITER}"), "P", "P(1)._replace(x=2)", REPLACE_RUN ; "replace_iterates")]
#[test_case(&format!("{POINT}{POINT_MAKE}"), "P", "P(1)._replace(x=2)", REPLACE_RUN ; "replace_makes")]
#[test_case(&format!("{POINT}{POINT_LEN}"), "P", "P._make((1,))", "`pkg.other.P._make` (call at `pkg/target.py:3`)" ; "make_measures")]
fn uncertain_lazy_import_reports_a_hook_an_inherited_method_calls(other: &str, class: &str, form: &str, effects: &str) {
    assert_eq!(hooked_target(other, class, form), [uncertain_target(effects)]);
}

#[test_case(FLAG, "Perm", "Perm.R & Perm.W" ; "flag_and_without_missing")]
#[test_case(FLAG, "Perm", "~Perm.R" ; "flag_invert_without_missing")]
#[test_case(POINT, "P", "P(1)._replace(x=2)" ; "replace_without_hooks")]
#[test_case(&format!("{POINT}{POINT_LEN}"), "P", "P(1)._asdict()" ; "asdict_with_only_len")]
#[test_case(&format!("{POINT}{POINT_MAKE}"), "P", "P(1)._asdict()" ; "asdict_with_only_make")]
#[test_case(&format!("{POINT}{POINT_ITER}"), "P", "P._make((1,))" ; "make_with_only_iter")]
fn uncertain_lazy_import_leaves_an_inherited_method_whose_hooks_the_class_lacks(other: &str, class: &str, form: &str) {
    assert_eq!(hooked_target(other, class, form), Vec::<String>::new());
}

#[test_case("from pkg.other import INST\n\nstr(INST | 1)\n", "`pkg.other.Deps.__str__` (method at `pkg/target.py:3`; changes `pkg.other.LOG`)" ; "instance_operand")]
#[test_case(
    "from pkg.other import INST\n\n\ndef run():\n    return str(INST | 1)\n\n\nrun()\n",
    "`pkg.other.Deps.__str__` (call at `pkg/target.py:8`; changes `pkg.other.LOG`)"
    ; "instance_operand_in_a_function"
)]
#[test_case(
    "from pkg.other import INST, OTHER\n\n\ndef run():\n    return str(INST or OTHER)\n\n\nrun()\n",
    "`pkg.other.Deps.__str__` (call at `pkg/target.py:8`; changes `pkg.other.LOG`)"
    ; "one_of_two_instances_in_a_function"
)]
#[test_case(
    "from pkg.other import INST, OTHER\n\nX = (INST or OTHER).render()\nstr(X)\n",
    "`pkg.other.INST.render` (call at `pkg/target.py:3`); `pkg.other.OTHER.render` (call at `pkg/target.py:3`); \
     `pkg.other.Deps.__str__` (method at `pkg/target.py:4`; changes `pkg.other.LOG`)"
    ; "method_of_one_of_two_instances"
)]
#[test_case(
    "from typing import TypeVar\nfrom pkg.other import Typed\n\nT = TypeVar(\"T\", default=Typed | int)\n",
    "`pkg.other.Meta.__repr__` (method at `pkg/target.py:4`; changes `pkg.other.LOG`)"
    ; "class_operand_with_a_metaclass_of_the_run"
)]
#[test_case(
    "from pkg.other import INST\n\nX = (INST | INST).x\nstr(X)\n",
    "`pkg.other.INST.x.__str__` (method at `pkg/target.py:4`) unknown-object"
    ; "attribute_of_an_instance_operand"
)]
fn uncertain_lazy_import_reports_what_an_operator_on_a_name_gave(target: &str, effects: &str) {
    assert_eq!(modules_target(&[("pkg/other.py", OPERANDS)], target), [uncertain_target(effects)]);
}

#[test_case(
    "from typing import TypeAlias, TypeVar\nfrom pkg.other import Deps, Other\n\nArgs: TypeAlias = Deps | Other | int\nT = TypeVar(\"T\", default=Args)\n"
    ; "union_alias_of_classes"
)]
#[test_case("from typing import TypeVar\nfrom pkg.other import Deps\n\nT = TypeVar(\"T\", default=Deps | int)\n" ; "union_passed")]
#[test_case("from pkg.other import Deps\n\nstr(Deps | int)\n" ; "union_printed")]
#[test_case("from pkg.other import Deps\n\n\ndef run():\n    return str(Deps | Deps)\n\n\nrun()\n" ; "union_printed_in_a_function")]
#[test_case("from pkg.other import Deps\n\n\ndef run():\n    return str(Deps | int)\n\n\nrun()\n" ; "union_with_a_builtin_printed_in_a_function")]
#[test_case("import textwrap\nfrom pkg.other import Deps\n\nU = Deps\nU |= int\ntextwrap.dedent(U)\n" ; "union_in_place")]
#[test_case("from pkg.other import Deps\n\nX = (Deps | Deps).__name__\nstr(X)\n" ; "attribute_of_a_union")]
#[test_case(
    "from typing import TypeVar\n\n\nclass Local:\n    pass\n\n\nT = TypeVar(\"T\", default=Local | int)\n"
    ; "union_of_an_own_class"
)]
#[test_case("\n\nclass Local:\n    pass\n\n\nX = (Local | Local).__name__\nstr(X)\n" ; "attribute_of_a_union_of_an_own_class")]
#[test_case(
    "from typing import Generic, TypeAlias, TypeVar\nfrom pkg.other import Deps, Other\n\nT = TypeVar(\"T\")\n\
     Args: TypeAlias = dict[str, \"Args\"] | list[\"Args\"] | str | Deps | Other | None\n\n\n\
     class Loader(Generic[T]):\n    pass\n\n\nclass Toml(Loader[Args]):\n    pass\n"
    ; "generic_subscripted_with_a_union_alias_of_classes"
)]
fn uncertain_lazy_import_leaves_an_operator_on_a_class_of_a_plain_metaclass(target: &str) {
    assert_eq!(modules_target(&[("pkg/other.py", OPERANDS)], target), Vec::<String>::new());
}
