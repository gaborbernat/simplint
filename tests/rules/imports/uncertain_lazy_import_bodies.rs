use test_case::test_case;

use super::fixtures::{CALL_F, CALLED_F, NUM, REGISTER, SHARED_OBJECT};
use super::{modules_target, uncertain_target};

const CALLED_F_LOGGING: &str = "`pkg.helper.f` (call at `pkg/target.py:3`; changes `pkg.conf.LOG`)";
const CALLED_F_REGISTERING: &str = "`pkg.helper.f` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)";
const CALLED_F_SHARING: &str = "`pkg.helper.f` (call at `pkg/target.py:3`; changes `pkg.reg.SHARED`)";
const DECORATE: &str = "from pkg.helper import deco\n\n\n@deco\ndef h():\n    pass\n";
const DECORATED: &str = "`pkg.helper.deco` (decorator at `pkg/target.py:4`) unproven-decorator-call";

#[test_case(
    "import contextlib\n\nSTATE = None\n\n\ndef f():\n    global STATE\n    with contextlib.suppress(Exception) as STATE:\n        \
     pass\n",
    CALL_F,
    "`pkg.helper.f` (call at `pkg/target.py:3`; rebinds `pkg.helper.STATE`)"
    ; "with_as_a_global_name"
)]
#[test_case(
    "import contextlib\n\nSTATE = None\n\n\ndef f():\n    global STATE\n    with contextlib.suppress(Exception) as (STATE, \
     other):\n        pass\n",
    CALL_F,
    "`pkg.helper.f` (call at `pkg/target.py:3`; rebinds `pkg.helper.STATE`)"
    ; "with_as_a_tuple_holding_a_global_name"
)]
#[test_case(
    "import contextlib\n\nfrom pkg.reg import SHARED\n\n\ndef f():\n    with contextlib.suppress(Exception) as SHARED.value:\n        \
     pass\n",
    CALL_F,
    CALLED_F_SHARING
    ; "with_as_an_attribute_of_a_shared_object"
)]
#[test_case(
    "import contextlib\n\nfrom pkg.reg import SHARED\n\n\ndef f():\n    with contextlib.suppress(Exception) as SHARED[0]:\n        \
     pass\n",
    CALL_F,
    CALLED_F_SHARING
    ; "with_as_an_item_of_a_shared_object"
)]
#[test_case(
    "REG = []\n\n\ndef f():\n    REG = []\n\n    def g():\n        global REG\n        REG.append(1)\n\n    g()\n    return REG\n",
    CALL_F,
    "`pkg.helper.f` (call at `pkg/target.py:3`; calls a method of `pkg.helper.REG`)"
    ; "global_in_a_nested_function_over_an_enclosing_local"
)]
#[test_case(
    "REG = []\n\n\ndef f():\n    REG = []\n\n    def g():\n        global REG\n        REG = [1]\n\n    g()\n",
    CALL_F,
    "`pkg.helper.f` (call at `pkg/target.py:3`; rebinds `pkg.helper.REG`)"
    ; "global_in_a_nested_function_rebinding"
)]
#[test_case(
    "from pkg.reg import register\n\n\ndef f():\n    def g(x):\n        return x\n\n    g = register\n    g(f)\n",
    CALL_F,
    CALLED_F
    ; "nested_function_rebound"
)]
#[test_case(
    "def f():\n    from pkg.reg import register as act\n    from pkg.reg import quiet as act\n\n    act(1)\n",
    CALL_F,
    CALLED_F
    ; "name_imported_from_two_places"
)]
#[test_case(
    "from pkg.reg import register\n\n\ndef f(g=register):\n    def g(x):\n        return x\n\n    g(f)\n",
    CALL_F,
    CALLED_F
    ; "parameter_rebound_by_a_nested_function"
)]
#[test_case(
    "from pkg.reg import SHARED\n\n\ndef deco(fn):\n    def helper(fn):\n        fn.debug = True\n\n    helper(SHARED)\n    \
     return fn\n",
    DECORATE,
    DECORATED
    ; "decorator_nested_function_with_a_parameter_of_the_same_name"
)]
#[test_case(
    "from pkg.reg import SHARED\n\n\ndef deco(fn):\n    fn = SHARED\n    fn.debug = True\n    return fn\n",
    DECORATE,
    DECORATED
    ; "decorator_parameter_rebound"
)]
#[test_case(
    "from pkg.reg import SHARED\n\n\ndef deco(label):\n    def inner(fn):\n        fn = SHARED\n        fn.debug = label\n        \
     return fn\n\n    return inner\n",
    "from pkg.helper import deco\n\n\n@deco(\"x\")\ndef h():\n    pass\n",
    "`pkg.helper.deco` (decorator at `pkg/target.py:4`) unproven-decorator-call"
    ; "decorator_factory_parameter_rebound"
)]
fn uncertain_lazy_import_reports_body_bindings(helper: &str, target: &str, effects: &str) {
    let reg = format!("{}\n\n{}", REGISTER.1, SHARED_OBJECT.1);
    let modules = [("pkg/helper.py", helper), ("pkg/reg.py", &reg)];
    assert_eq!(modules_target(&modules, target), [uncertain_target(effects)]);
}

#[test_case(
    "def f():\n    reg = []\n\n    def g():\n        nonlocal reg\n        reg.append(1)\n\n    g()\n    return reg\n",
    CALL_F
    ; "nonlocal_over_an_enclosing_fresh_local"
)]
#[test_case("def deco(fn):\n    fn.debug = True\n    return fn\n", DECORATE ; "decorator_setting_an_attribute_of_its_parameter")]
#[test_case(
    "def f():\n    from pkg.reg import quiet as act\n    from pkg.reg import quiet as act\n\n    act(1)\n",
    CALL_F
    ; "name_imported_twice_from_one_place"
)]
fn uncertain_lazy_import_leaves_body_bindings(helper: &str, target: &str) {
    let modules = [("pkg/helper.py", helper), REGISTER];
    assert_eq!(modules_target(&modules, target), Vec::<String>::new());
}

const ERRORS: (&str, &str) = ("pkg/errors.py", "class Bad(Exception):\n    pass\n");
const OTHER_ERRORS: (&str, &str) = ("pkg/other.py", "class Bad(Exception):\n    pass\n");

#[test_case(
    "from pkg import other\nfrom pkg.errors import Bad\n\n\ndef f():\n    try:\n        raise Bad()\n    except other.Bad:\n        \
     pass\n"
    ; "class_of_the_same_name_from_another_module"
)]
#[test_case(
    "def f():\n    try:\n        try:\n            pass\n        except ValueError:\n            raise\n    except KeyError:\n        \
     pass\n"
    ; "bare_raise_past_a_handler_of_another_class"
)]
#[test_case(
    "def f():\n    try:\n        try:\n            pass\n        except:\n            raise\n    except Exception:\n        pass\n"
    ; "bare_raise_of_a_bare_clause_under_except_exception"
)]
#[test_case(
    "def f(error):\n    try:\n        try:\n            pass\n        except error:\n            raise\n    except Exception:\n        \
     pass\n"
    ; "bare_raise_of_an_unnamed_class_under_except_exception"
)]
#[test_case("def f():\n    try:\n        raise\n    except TypeError:\n        pass\n" ; "bare_raise_outside_a_handler")]
#[test_case(
    "def errors():\n    return ValueError\n\n\ndef f():\n    try:\n        raise ValueError()\n    except (errors()):\n        \
     pass\n"
    ; "handler_a_call_returns"
)]
#[test_case("def f(error):\n    try:\n        raise error\n    except ValueError:\n        pass\n" ; "raised_local")]
fn uncertain_lazy_import_reports_an_uncaught_raise(helper: &str) {
    let modules = [ERRORS, OTHER_ERRORS, ("pkg/helper.py", helper)];
    assert_eq!(modules_target(&modules, CALL_F), [uncertain_target(CALLED_F)]);
}

#[test_case(
    "import builtins\n\n\ndef f():\n    try:\n        raise ValueError()\n    except builtins.ValueError:\n        pass\n"
    ; "builtin_through_its_module"
)]
#[test_case(
    "from pkg import errors\nfrom pkg.errors import Bad\n\n\ndef f():\n    try:\n        raise Bad()\n    except errors.Bad:\n        \
     pass\n"
    ; "class_through_two_imports"
)]
#[test_case(
    "def f():\n    try:\n        try:\n            pass\n        except ValueError:\n            raise\n    except Exception:\n        \
     pass\n"
    ; "bare_raise_under_except_exception"
)]
#[test_case(
    "def f():\n    try:\n        try:\n            pass\n        except (ValueError, KeyError):\n            raise\n    except \
     (KeyError, ValueError):\n        pass\n"
    ; "bare_raise_caught_again_by_its_classes"
)]
#[test_case(
    "def f():\n    try:\n        try:\n            pass\n        except ValueError:\n            try:\n                pass\n            \
     except KeyError:\n                pass\n            raise\n    except ValueError:\n        pass\n"
    ; "bare_raise_after_a_nested_try_in_its_handler"
)]
#[test_case("def f(error):\n    try:\n        raise error\n    except BaseException:\n        pass\n" ; "raised_local_under_base_exception")]
#[test_case(
    "class Own(Exception):\n    pass\n\n\ndef f():\n    try:\n        raise Own()\n    except Own:\n        pass\n"
    ; "class_of_the_same_module"
)]
fn uncertain_lazy_import_leaves_a_caught_raise(helper: &str) {
    let modules = [ERRORS, OTHER_ERRORS, ("pkg/helper.py", helper)];
    assert_eq!(modules_target(&modules, CALL_F), Vec::<String>::new());
}

const SEQ: (&str, &str) = (
    "pkg/conf.py",
    "LOG = []\n\n\nclass Seq:\n    def __iter__(self):\n        LOG.append(1)\n        return iter(())\n\n    \
     def __getitem__(self, key):\n        LOG.append(key)\n        return key\n\n    def __enter__(self):\n        \
     LOG.append(1)\n        return self\n\n    def __exit__(self, *args):\n        return None\n\n    \
     def reset(self):\n        LOG.append(1)\n\n    @property\n    def value(self):\n        LOG.append(1)\n        \
     return 1\n\n\nSEQ = Seq()\n",
);
const SEQ_ITER: &str = "`pkg.conf.Seq.__iter__` (method at `pkg/target.py:3`; changes `pkg.conf.LOG`)";

#[test_case("for item in SEQ:\n    pass\n", SEQ_ITER ; "for")]
#[test_case("ITEMS = [item for item in SEQ]\n", SEQ_ITER ; "comprehension")]
#[test_case("first, *rest = SEQ\n", SEQ_ITER ; "unpacking")]
#[test_case("ITEMS = [*SEQ]\n", SEQ_ITER ; "star_in_a_display")]
#[test_case("ITEMS = list(SEQ)\n", SEQ_ITER ; "list_of_it")]
#[test_case("ITEMS = sorted(SEQ)\n", SEQ_ITER ; "sorted_of_it")]
#[test_case("FOUND = 1 in SEQ\n", SEQ_ITER ; "in_without_contains")]
#[test_case("with SEQ:\n    pass\n", "`pkg.conf.Seq.__enter__` (method at `pkg/target.py:3`; changes `pkg.conf.LOG`)" ; "with")]
#[test_case("FIRST = SEQ[0]\n", "`pkg.conf.Seq.__getitem__` (method at `pkg/target.py:3`; changes `pkg.conf.LOG`)" ; "item_read")]
#[test_case("VALUE = SEQ.value\n", "`pkg.conf.Seq.value` (method, read at `pkg/target.py:3`; changes `pkg.conf.LOG`)" ; "property_read")]
#[test_case("SEQ.value()\n", "`pkg.conf.Seq.value` (method, read at `pkg/target.py:3`; changes `pkg.conf.LOG`)" ; "property_called")]
#[test_case("\n@SEQ.value\ndef handler():\n    pass\n", "`pkg.conf.Seq.value` (method, read at `pkg/target.py:4`; changes `pkg.conf.LOG`)" ; "property_as_a_decorator")]
#[test_case("SEQ.reset()\n", "`pkg.conf.Seq.reset` (call at `pkg/target.py:3`; changes `pkg.conf.LOG`)" ; "method_call")]
#[test_case("\nclass Mine(SEQ):\n    pass\n", "`pkg.conf.SEQ` (subclass-hook at `pkg/target.py:4`)" ; "as_a_base")]
fn uncertain_lazy_import_reports_a_form_on_an_imported_instance(statement: &str, effects: &str) {
    let target = format!("from pkg.conf import SEQ\n\n{statement}");
    assert_eq!(modules_target(&[SEQ], &target), [uncertain_target(effects)]);
}

const TRACKED: (&str, &str) = (
    "pkg/other.py",
    "import enum\n\nLOG = []\n\n\nclass Color(enum.Enum):\n    RED = 1\n\n\nclass H:\n    def __init__(self):\n        \
     self.inner = self\n\n    def setup(self):\n        \
     LOG.append(1)\n\n    def __bool__(self):\n        LOG.append(1)\n        return True\n\n    def copy(self):\n        \
     return [self]\n\n    @classmethod\n    \
     def build(cls):\n        LOG.append(1)\n\n\nclass E(Exception):\n    def handle(self):\n        LOG.append(1)\n\n\n\
     ERRORS = (E,)\nINST = H()\nHS = [INST]\n",
);
const TRACKED_SETUP_3: &str = "`pkg.other.H.setup` (method at `pkg/target.py:3`; changes `pkg.other.LOG`)";
const TRACKED_SETUP_4: &str = "`pkg.other.H.setup` (method at `pkg/target.py:4`; changes `pkg.other.LOG`)";
const TRACKED_SETUP_5: &str = "`pkg.other.H.setup` (method at `pkg/target.py:5`; changes `pkg.other.LOG`)";

#[test_case(
    "from pkg.other import H\n\n\ndef make():\n    return H()\n\n\nmake().setup()\n",
    "`pkg.target.make.setup` (method at `pkg/target.py:8`)"
    ; "method_of_what_an_own_function_returns"
)]
#[test_case(
    "from pkg.other import H\n\n\ndef make():\n    return H()\n\n\nif make():\n    pass\n",
    "`pkg.target.make().__bool__` (method at `pkg/target.py:8`) unknown-object"
    ; "truth_of_what_an_own_function_returns"
)]
#[test_case(
    "from pkg.other import H\n\n\ndef first():\n    return H()\n\n\ndef second():\n    return H()\n\n\n\
     make = first if H else second\nmade = make()\nmade.setup()\n",
    "`pkg.target.first.setup` (method at `pkg/target.py:14`); `pkg.target.second.setup` (method at `pkg/target.py:14`)"
    ; "method_of_what_either_own_function_returns"
)]
#[test_case(
    "from pkg.other import H\n\n\ndef first():\n    return H()\n\n\nmake = first if H else (lambda: H())\nmade = make()\n\
     made.setup()\n",
    "`pkg.target.made.setup` (call at `pkg/target.py:10`) unknown-object"
    ; "method_of_what_a_function_or_a_lambda_returns"
)]
#[test_case("from pkg.other import H\n\nmatch [H()]:\n    case [h] | (h,) if h:\n        h.setup()\n", TRACKED_SETUP_5 ; "match_alternatives_with_a_guard")]
#[test_case("from pkg.other import H\n\nmatch [H(), 1]:\n    case [first, *rest]:\n        first.setup()\n", TRACKED_SETUP_5 ; "match_sequence_with_a_rest")]
#[test_case("from pkg.other import H\n\nmatch H():\n    case H(inner=inner):\n        inner.setup()\n", TRACKED_SETUP_5 ; "match_class_keyword")]
#[test_case("from pkg.other import H\n\na = H() if H else None\nsetup = a.setup\nsetup()\n", "`pkg.target.setup` (call at `pkg/target.py:5`) unknown-object" ; "attribute_of_either_value_called")]
#[test_case(
    "from pkg.other import ERRORS, E\n\ntry:\n    raise E()\nexcept ERRORS[0] as error:\n    error.handle()\n",
    "`pkg.other.ERRORS.handle` (method at `pkg/target.py:6`)"
    ; "error_caught_by_an_element"
)]
#[test_case("from pkg.other import H\n\nD = {0: H()} if H else [H()]\nD[0].setup()\n", TRACKED_SETUP_4 ; "element_of_either_container")]
#[test_case("from pkg.other import H\n\nnext(iter([]), H()).setup()\n", TRACKED_SETUP_3 ; "next_default")]
#[test_case("from pkg.other import H\n\nmax([H()]).setup()\n", TRACKED_SETUP_3 ; "max_of_one_iterable")]
#[test_case("from pkg.other import INST\n\ntype(INST).build()\n", "`pkg.other.INST.__class__.build` (call at `pkg/target.py:3`)" ; "type_of_an_imported_value")]
#[test_case("from pkg.other import HS\n\ntype(HS[0]).build()\n", "`type(HS[0]).build` (call at `pkg/target.py:3`) unknown-object" ; "type_of_an_element")]
#[test_case("from pkg.other import HS\n\nX = HS.copy()\nX[0].setup()\n", "`pkg.target.X[0].setup` (call at `pkg/target.py:4`) unknown-object" ; "element_of_an_own_variable")]
#[test_case("from pkg.other import H\n\nmethod = getattr(H(), \"setup\")\nmethod()\n", "`pkg.other.H.setup` (call at `pkg/target.py:4`; changes `pkg.other.LOG`)" ; "getattr_of_an_instance_called_later")]
#[test_case("from pkg.other import H\n\nmethod = getattr(H(), NAME)\nmethod()\n", "`pkg.other.H.*` (call at `pkg/target.py:4`)" ; "getattr_of_a_computed_name_called_later")]
#[test_case("from pkg.other import H\n\nfor _, h in enumerate([H()]):\n    h.setup()\n", TRACKED_SETUP_4 ; "enumerate")]
#[test_case("from pkg.other import H\n\nfor h, _ in zip([H()], [1]):\n    h.setup()\n", TRACKED_SETUP_4 ; "zip")]
#[test_case("from pkg.other import H\n\nfor h in filter(None, [H()]):\n    h.setup()\n", TRACKED_SETUP_4 ; "filter")]
#[test_case("from pkg.other import H\n\ndict({\"a\": H()})[\"a\"].setup()\n", TRACKED_SETUP_3 ; "dict_of_a_mapping")]
#[test_case("from pkg.other import H\n\n{\"a\": H()}.get(\"b\", H()).setup()\n", TRACKED_SETUP_3 ; "get_default")]
#[test_case("from pkg.other import H\n\n_, h = {\"a\": H()}.popitem()\nh.setup()\n", TRACKED_SETUP_4 ; "popitem")]
#[test_case("from pkg.other import H\n\nfor h in {\"a\": H()}.values():\n    h.setup()\n", TRACKED_SETUP_4 ; "values")]
#[test_case("from pkg.other import H\n\n[H()].copy()[0].setup()\n", TRACKED_SETUP_3 ; "copy_of_a_list")]
#[test_case("from pkg.other import H\n\n[a, b] = [H(), 1]\na.setup()\n", TRACKED_SETUP_4 ; "list_target_over_a_list")]
#[test_case("from pkg.other import H\n\na, *b = H(), 1\na.setup()\n", TRACKED_SETUP_4 ; "starred_target")]
#[test_case(
    "from pkg.other import H\n\n\ndef make():\n    return H()\n\n\nmade = make()\nmade.setup()\n",
    "`pkg.target.make.setup` (method at `pkg/target.py:9`)"
    ; "method_of_what_an_own_function_returned_to_a_name"
)]
#[test_case("from pkg.other import H\n\nmatch {\"a\": H()}:\n    case {\"a\": h, **rest}:\n        h.setup()\n", TRACKED_SETUP_5 ; "match_mapping_with_a_rest")]
#[test_case("from pkg.other import H\n\nmatch {\"a\": H()}:\n    case {\"a\": h}:\n        h.setup()\n", TRACKED_SETUP_5 ; "match_mapping")]
#[test_case("from pkg.other import H\n\n{\"a\": H()}.copy()[\"a\"].setup()\n", TRACKED_SETUP_3 ; "copy_of_a_dict")]
#[test_case("from pkg.other import HS\n\nHS.copy()[0].setup()\n", "`pkg.other.HS.copy()[0].setup` (call at `pkg/target.py:3`) unknown-object" ; "copy_of_an_imported_list")]
#[test_case("from pkg.other import H\n\na, b = [H(), 1]\na.setup()\n", TRACKED_SETUP_4 ; "tuple_target_over_a_list")]
#[test_case("from pkg.other import H\n\nmin([H()]).setup()\n", TRACKED_SETUP_3 ; "min_of_one_iterable")]
#[test_case("from pkg.other import INST\n\nFLAG = all([1, INST])\n", "`pkg.other.H.__bool__` (method at `pkg/target.py:3`; changes `pkg.other.LOG`)" ; "truth_of_each_element")]
#[test_case("from pkg.other import H\n\nmax(H(), H(), key=id).setup()\n", TRACKED_SETUP_3 ; "max_of_candidates")]
#[test_case(
    "from pkg.other import H\n\nh = H()\nfor item in h.copy():\n    item.setup()\n",
    "`pkg.other.H.copy().__iter__` (method at `pkg/target.py:4`) unknown-object; `pkg.target.item.setup` (call at `pkg/target.py:5`) unknown-object"
    ; "element_of_what_an_instance_method_returns"
)]
#[test_case(
    "from pkg.other import H\n\n\ndef f():\n    return any([H()])\n\n\nX = f()\n",
    "`pkg.other.H.__bool__` (call at `pkg/target.py:8`; changes `pkg.other.LOG`)"
    ; "truth_of_an_element_a_body_builds"
)]
fn uncertain_lazy_import_reports_what_a_value_holds(target: &str, effects: &str) {
    assert_eq!(modules_target(&[TRACKED], target), [uncertain_target(effects)]);
}

#[test_case("try:\n    pass\nexcept (ValueError, KeyError) as error:\n    error.args\n" ; "builtin_errors_caught")]
#[test_case("try:\n    pass\nexcept:\n    pass\n" ; "bare_except")]
#[test_case(
    "class C:\n    def __iter__(self):\n        return iter(())\n\n    size = 1\n\n\nc = C()\nfor _ in c:\n    pass\nS = c.size\n"
    ; "own_instance_iterated_and_read"
)]
#[test_case(
    "class C:\n    def __iter__(self):\n        return iter(())\n\n    size = 1\n\n\nfor _ in C():\n    pass\nS = C().size.real\n"
    ; "own_instance_built_iterated_and_read"
)]
#[test_case("try:\n    pass\nexcept (ValueError if True else KeyError) as error:\n    error.args\n" ; "either_builtin_error_caught")]
#[test_case("from pkg.other import Color\n\nNAMES = [str(color) for color in Color]\n" ; "members_of_an_enum_class")]
#[test_case("SIZES = (3, 1)\nTOTAL = sum(SIZES) + max(SIZES)\nFLAG = any([0, 1])\n" ; "elements_of_a_literal")]
#[test_case("def f():\n    items = [2, 1]\n    items.sort()\n    return items.count(1)\n\n\nX = f()\n" ; "body_sorting_its_own_list")]
fn uncertain_lazy_import_leaves_a_value_it_tracks(target: &str) {
    assert_eq!(modules_target(&[TRACKED], target), Vec::<String>::new());
}

#[test_case("from pkg.conf import Seq\n\nALIAS = Seq[int]\n" ; "item_of_the_class_itself")]
#[test_case("from pkg.conf import LOG\n\nfor item in LOG:\n    pass\n" ; "iterating_imported_data")]
#[test_case("from pkg.conf import Seq\n\nVALUE = Seq.value\n" ; "attribute_of_the_class_itself")]
fn uncertain_lazy_import_leaves_a_form_on_an_imported_name(target: &str) {
    assert_eq!(modules_target(&[SEQ], target), Vec::<String>::new());
}

const BAG: (&str, &str) = (
    "pkg/conf.py",
    "class Bag:\n    def __contains__(self, item):\n        return False\n\n    def __call__(self):\n        return 1\n\n\n\
     BAG = Bag()\n",
);

#[test_case("from pkg.conf import BAG\n\nFOUND = 1 in BAG\n" ; "in_over_a_harmless_contains")]
#[test_case("from pkg.conf import BAG\n\nVALUE = BAG()\n" ; "call_of_a_harmless_call_method")]
#[test_case("from pkg.helper import f\n\nf()\n" ; "body_calling_a_harmless_call_method")]
fn uncertain_lazy_import_leaves_harmless_dunder_methods(target: &str) {
    let helper = ("pkg/helper.py", "from pkg.conf import BAG\n\n\ndef f():\n    return BAG()\n");
    assert_eq!(modules_target(&[BAG, helper], target), Vec::<String>::new());
}

#[test_case("    return list(SEQ)\n", CALLED_F_LOGGING ; "list_of_an_imported_instance")]
#[test_case("    return [item for item in SEQ]\n", CALLED_F_LOGGING ; "comprehension_over_an_imported_instance")]
#[test_case("    for item in SEQ:\n        pass\n", CALLED_F_LOGGING ; "for_over_an_imported_instance")]
#[test_case("    first, *rest = SEQ\n    return first\n", CALLED_F_LOGGING ; "unpacking_an_imported_instance")]
#[test_case("    return 1 in SEQ\n", CALLED_F_LOGGING ; "in_over_an_imported_instance")]
#[test_case("    return SEQ[\"k\"]\n", CALLED_F_LOGGING ; "item_of_an_imported_instance")]
#[test_case("    return SEQ.value\n", CALLED_F_LOGGING ; "property_of_an_imported_instance")]
#[test_case("    with SEQ:\n        pass\n", CALLED_F_LOGGING ; "with_over_an_imported_instance")]
#[test_case("    SEQ.reset()\n", CALLED_F_LOGGING ; "method_of_an_imported_instance")]
#[test_case("    SEQ()\n", CALLED_F ; "imported_instance_without_a_call_method_called")]
fn uncertain_lazy_import_reports_a_body_form_on_an_imported_instance(body: &str, effects: &str) {
    let helper = format!("from pkg.conf import SEQ\n\n\ndef f():\n{body}");
    let modules = [SEQ, ("pkg/helper.py", &helper)];
    assert_eq!(modules_target(&modules, CALL_F), [uncertain_target(effects)]);
}

// An instance of a class that defines only `dunder`, which changes module state, passed to `call`.
fn one_dunder_target(dunder: &str, call: &str) -> Vec<String> {
    let conf = format!(
        "LOG = []\n\n\nclass One:\n    def {dunder}(self, *args):\n        LOG.append(1)\n        return 1\n\n\nONE = One()\n"
    );
    let target = format!(
        "import collections\nimport contextlib\nimport io\nimport math\nimport operator\nimport os\nimport re\n\
         import struct\n\nfrom pkg.conf import ONE\n\nVALUE = {call}\n"
    );
    modules_target(&[("pkg/conf.py", &conf)], &target)
}

#[test_case("__bytes__", "bytes(ONE)" ; "bytes")]
#[test_case("__index__", "bytes(ONE)" ; "bytes_falling_to_the_index")]
#[test_case("__iter__", "bytearray(ONE)" ; "bytearray_of_an_iterable")]
#[test_case("__buffer__", "io.BytesIO(ONE)" ; "buffer")]
#[test_case("__complex__", "complex(ONE)" ; "complex")]
#[test_case("__float__", "complex(1, ONE)" ; "complex_falling_to_float")]
#[test_case("__index__", "float(ONE)" ; "float_falling_to_the_index")]
#[test_case("__round__", "round(ONE)" ; "round")]
#[test_case("__index__", "round(1.5, ONE)" ; "round_digits")]
#[test_case("__ceil__", "math.ceil(ONE)" ; "ceil")]
#[test_case("__float__", "math.floor(ONE)" ; "floor_falling_to_float")]
#[test_case("__float__", "math.log(2, ONE)" ; "log_base")]
#[test_case("keys", "dict(ONE)" ; "mapping_keys")]
#[test_case("__iter__", "collections.OrderedDict(ONE)" ; "mapping_without_keys")]
#[test_case("keys", "collections.defaultdict(None, ONE)" ; "defaultdict_contents")]
#[test_case("__iter__", "collections.deque(ONE)" ; "deque")]
#[test_case("__index__", "collections.deque([], ONE)" ; "deque_length")]
#[test_case("__divmod__", "divmod(ONE, 1)" ; "divmod")]
#[test_case("__rdivmod__", "divmod(1, ONE)" ; "reflected_divmod")]
#[test_case("__rpow__", "pow(2, ONE)" ; "reflected_pow")]
#[test_case("__add__", "sum([], ONE)" ; "sum_start")]
#[test_case("__index__", "oct(ONE)" ; "oct")]
#[test_case("__lt__", "max(1, ONE)" ; "max_comparing")]
#[test_case("__fspath__", "os.path.join(\"a\", ONE)" ; "path_part")]
#[test_case("__buffer__", "re.match(\"a\", ONE)" ; "searched_buffer")]
#[test_case("__index__", "struct.pack(\"ii\", 1, ONE)" ; "packed_value")]
#[test_case("__len__", "reversed(ONE)" ; "reversed_without_its_method")]
#[test_case("__len__", "list(ONE)" ; "length_hint")]
#[test_case("__radd__", "sum([ONE])" ; "summed_element")]
#[test_case("__bool__", "any([ONE])" ; "truth_of_an_element")]
#[test_case("__hash__", "frozenset([ONE])" ; "hashed_element")]
#[test_case("__lt__", "sorted([ONE, ONE])" ; "ordered_element")]
#[test_case("__hash__", "re.compile(ONE)" ; "pattern_compiled_in_python")]
#[test_case("__hash__", "re.compile(*ONE)" ; "unpacked_into_a_python_function")]
#[test_case("__class__", "isinstance(ONE, int)" ; "instance_check_reading_the_class")]
#[test_case("__index__", "math.isclose(1.0, 1.0, rel_tol=ONE)" ; "keyword_argument")]
#[test_case("__hash__", "re.compile(\"a\").match(\"abc\", ONE)" ; "pattern_method_position")]
#[test_case("__hash__", "\"abc\".find(\"b\", ONE)" ; "method_of_a_literal")]
#[test_case("__str__", "\"\".__class__(ONE)" ; "class_of_a_literal")]
#[test_case("__str__", "f\"\".__class__(ONE)" ; "class_of_an_f_string")]
#[test_case("__bytes__", "b\"\".__class__(ONE)" ; "class_of_bytes")]
#[test_case("__bool__", "True.__class__(ONE)" ; "class_of_a_boolean")]
#[test_case("__index__", "(0).__class__([], ONE)" ; "class_of_an_int")]
#[test_case("__float__", "(0.0).__class__(ONE)" ; "class_of_a_float")]
#[test_case("__complex__", "(0j).__class__(ONE)" ; "class_of_a_complex")]
#[test_case("__iter__", "[].__class__(ONE)" ; "class_of_a_list")]
#[test_case("__iter__", "[x for x in ()].__class__(ONE)" ; "class_of_a_list_comprehension")]
#[test_case("__iter__", "().__class__(ONE)" ; "class_of_a_tuple")]
#[test_case("keys", "{}.__class__(ONE)" ; "class_of_a_dict")]
#[test_case("keys", "{x: x for x in ()}.__class__(ONE)" ; "class_of_a_dict_comprehension")]
#[test_case("__iter__", "{1}.__class__(ONE)" ; "class_of_a_set")]
#[test_case("__iter__", "{x for x in ()}.__class__(ONE)" ; "class_of_a_set_comprehension")]
#[test_case("__hash__", "[].pop(ONE)" ; "index_a_method_of_a_list_takes")]
#[test_case("__hash__", "{}.get(ONE)" ; "key_a_method_of_a_dict_hashes")]
#[test_case("__hash__", "int.from_bytes(ONE)" ; "method_of_a_builtin_class")]
#[test_case("__hash__", "contextlib.ExitStack().callback(ONE)" ; "method_of_what_a_listed_callable_made")]
#[test_case("__hash__", "operator.methodcaller(\"go\")(ONE)" ; "call_of_what_a_listed_callable_made")]
fn uncertain_lazy_import_reports_the_dunder_a_listed_callable_runs(dunder: &str, call: &str) {
    let effects = format!("`pkg.conf.One.{dunder}` (method at `pkg/target.py:12`; changes `pkg.conf.LOG`)");
    assert_eq!(one_dunder_target(dunder, call), [uncertain_target(&effects)]);
}

#[test_case("__call__", "callable(ONE)" ; "callable")]
#[test_case("__hash__", "id(ONE)" ; "id")]
#[test_case("__iter__", "isinstance(ONE, int)" ; "instance_check")]
#[test_case("__hash__", "[].append(ONE)" ; "item_a_list_keeps")]
#[test_case("__hash__", "[].insert(0, ONE)" ; "item_a_list_inserts")]
#[test_case("__hash__", "{}.setdefault(\"a\", ONE)" ; "default_a_dict_keeps")]
#[test_case("__hash__", "{}.pop(\"a\", ONE)" ; "default_a_dict_gives_back")]
#[test_case("__hash__", "\"\".join(ONE)" ; "iterable_a_string_joins")]
#[test_case("__index__", "round(ONE)" ; "round_without_round")]
fn uncertain_lazy_import_leaves_a_dunder_a_listed_callable_does_not_run(dunder: &str, call: &str) {
    assert_eq!(one_dunder_target(dunder, call), Vec::<String>::new());
}

// A listed callable that sets attributes on what it is given changes only an object the calling body has just made.
#[test_case(
    "import functools\n\n\ndef f():\n    class Ordered:\n        pass\n\n    \
     return functools.total_ordering(Ordered)\n",
    &[]
    ; "class_the_body_defines"
)]
#[test_case(
    "import abc\n\n\ndef f():\n    def run():\n        pass\n\n    return abc.abstractmethod(run)\n",
    &[]
    ; "function_the_body_defines"
)]
#[test_case(
    "import typing\n\nfrom pkg.conf import Sealed\n\n\ndef f():\n    return typing.final(Sealed)\n",
    &["`pkg.helper.f` (call at `pkg/target.py:3`; passes `pkg.conf.Sealed` to `typing.final`)"]
    ; "imported_class"
)]
#[test_case(
    "import typing\n\n\ndef f(cls=None):\n    return typing.final(cls)\n",
    &[]
    ; "parameter_given_a_builtin_value"
)]
fn uncertain_lazy_import_judges_a_mutator_by_what_it_is_given(helper: &str, effects: &[&str]) {
    let modules = [("pkg/conf.py", "class Sealed:\n    pass\n"), ("pkg/helper.py", helper)];
    let expected: Vec<String> = effects.iter().map(|effect| uncertain_target(effect)).collect();
    assert_eq!(modules_target(&modules, "from pkg.helper import f\n\nf(1)\n"), expected);
}

#[test_case(
    "__instancecheck__",
    &["`pkg.helper.f` (call at `pkg/target.py:3`; changes `pkg.conf.LOG`)"]
    ; "metaclass_checking_instances"
)]
#[test_case("__subclasscheck__", &[] ; "metaclass_checking_subclasses_only")]
fn uncertain_lazy_import_judges_an_instance_check_by_the_metaclass(method: &str, effects: &[&str]) {
    let conf = format!(
        "LOG = []\n\n\nclass Meta(type):\n    def {method}(cls, other):\n        LOG.append(1)\n        return True\n\n\n\
         class Checked(metaclass=Meta):\n    pass\n"
    );
    let helper = "from pkg.conf import Checked\n\n\ndef f(value):\n    return isinstance(value, Checked)\n";
    let modules = [("pkg/conf.py", conf.as_str()), ("pkg/helper.py", helper)];
    let expected: Vec<String> = effects.iter().map(|effect| uncertain_target(effect)).collect();
    assert_eq!(modules_target(&modules, "from pkg.helper import f\n\nf(1)\n"), expected);
}

#[test_case(
    "import re\n\nfrom pkg.reg import register\n\n\ndef f():\n    return re.sub(\"a\", register, \"abc\")\n",
    CALLED_F_REGISTERING
    ; "callable_passed_to_a_listed_function"
)]
#[test_case(
    "from pkg.reg import register\n\n\ndef f():\n    items = [1, 2]\n    items.sort(key=register)\n    return items\n",
    CALLED_F_REGISTERING
    ; "callable_passed_to_a_method_of_a_new_list"
)]
#[test_case(
    "import collections\n\nfrom pkg.reg import register\n\n\ndef f():\n    return collections.defaultdict(register)\n",
    CALLED_F_REGISTERING
    ; "factory_passed_to_a_listed_class"
)]
#[test_case(
    "class Seq:\n    def __iter__(self):\n        LOG.append(1)\n        return iter(())\n\n\nLOG = []\nSEQ = Seq()\n\n\n\
     def f():\n    return list(SEQ)\n",
    "`pkg.helper.f` (call at `pkg/target.py:3`; changes `pkg.helper.LOG`)"
    ; "list_of_an_instance_of_the_module"
)]
#[test_case("from pkg.reg import STATE\n\n\ndef f():\n    with STATE:\n        pass\n", CALLED_F ; "with_over_imported_data")]
fn uncertain_lazy_import_reports_what_a_body_hands_on(helper: &str, effects: &str) {
    let modules = [REGISTER, ("pkg/helper.py", helper)];
    assert_eq!(modules_target(&modules, CALL_F), [uncertain_target(effects)]);
}

#[test_case(
    "from pkg.reg import quiet\n\n\ndef f():\n    items = [1, 2]\n    items.sort(key=quiet)\n    return items\n"
    ; "harmless_callable_passed"
)]
#[test_case("def f(items):\n    return list(items)\n" ; "local_data_passed")]
#[test_case("from pkg.reg import STATE\n\n\ndef f():\n    return [item for item in STATE]\n" ; "iterating_imported_data")]
fn uncertain_lazy_import_leaves_what_a_body_hands_on(helper: &str) {
    let modules = [REGISTER, ("pkg/helper.py", helper)];
    assert_eq!(modules_target(&modules, CALL_F), Vec::<String>::new());
}

#[test_case("X = INST + 1\n", "__add__" ; "operator")]
#[test_case("X = 1 + INST\n", "__radd__" ; "reflected_operator")]
#[test_case("INST += 1\n", "__add__" ; "augmented_assignment_without_an_in_place_method")]
#[test_case("X = INST == 1\n", "__eq__" ; "comparison")]
#[test_case("X = 1 if INST else 2\n", "__bool__" ; "truth_in_a_conditional_expression")]
#[test_case("if INST:\n    pass\n", "__bool__" ; "truth_in_an_if_statement")]
#[test_case("X = INST and 1\n", "__bool__" ; "truth_in_a_boolean_operator")]
#[test_case("X = not INST\n", "__bool__" ; "truth_under_not")]
#[test_case("X = {INST: 1}\n", "__hash__" ; "dict_key")]
#[test_case("X = {INST}\n", "__hash__" ; "set_element")]
#[test_case("X = f\"{INST}\"\n", "__format__" ; "f_string")]
#[test_case("X = f\"{INST!r}\"\n", "__repr__" ; "f_string_repr")]
#[test_case("X = \"{}\".format(INST)\n", "__format__" ; "format_method")]
#[test_case("X = str(INST)\n", "__repr__" ; "str_without_its_method")]
#[test_case("X = len(INST)\n", "__len__" ; "len")]
#[test_case("X = -INST\n", "__neg__" ; "unary_operator")]
#[test_case("X = hex(INST)\n", "__index__" ; "conversion")]
#[test_case("X = reversed(INST)\n", "__reversed__" ; "reversed")]
#[test_case("X = int(INST)\n", "__index__" ; "int_without_its_method")]
#[test_case("X = f\"{INST!s}\"\n", "__repr__" ; "f_string_str")]
#[test_case("X = 1 if INST == 1 else 2\n", "__eq__" ; "comparison_as_a_test")]
fn uncertain_lazy_import_reports_a_dispatched_form(statement: &str, method: &str) {
    let target = format!("from pkg.conf import INST\n\n{statement}");
    let effects = format!("`pkg.conf.Num.{method}` (method at `pkg/target.py:3`; changes `pkg.conf.LOG`)");
    assert_eq!(modules_target(&[NUM], &target), [uncertain_target(&effects)]);
}

#[test_case("X = INST < 1\n" ; "comparison_the_class_leaves_to_object")]
#[test_case("X = INST is None\n" ; "identity")]
#[test_case("X = {\"k\": INST}\n" ; "dict_value")]
#[test_case("X = \", \".join(INST)\n" ; "iteration_the_class_leaves_to_object")]
#[test_case("X = +INST\n" ; "unary_plus_the_class_leaves_to_object")]
#[test_case("X = ~INST\n" ; "invert_the_class_leaves_to_object")]
fn uncertain_lazy_import_leaves_an_undispatched_form(statement: &str) {
    let target = format!("from pkg.conf import INST\n\n{statement}");
    assert_eq!(modules_target(&[NUM], &target), Vec::<String>::new());
}

#[test_case("if SIZED:\n    pass\n", "__len__" ; "truth_without_its_method")]
#[test_case("X = format(SIZED)\n", "__str__" ; "format_without_its_method")]
fn uncertain_lazy_import_reports_a_fallback_method(statement: &str, method: &str) {
    let sized = (
        "pkg/conf.py",
        "LOG = []\n\n\nclass Sized:\n    def __len__(self):\n        LOG.append(1)\n        return 1\n\n    \
         def __str__(self):\n        LOG.append(1)\n        return \"\"\n\n\nSIZED = Sized()\n",
    );
    let target = format!("from pkg.conf import SIZED\n\n{statement}");
    let effects = format!("`pkg.conf.Sized.{method}` (method at `pkg/target.py:3`; changes `pkg.conf.LOG`)");
    assert_eq!(modules_target(&[sized], &target), [uncertain_target(&effects)]);
}

#[test_case("def g(x):\n    return x + 1\n\n\ndef f():\n    return g(INST)\n" ; "instance_passed_to_an_operator")]
#[test_case("def g(x):\n    return len(x)\n\n\ndef f():\n    return g(x=INST)\n" ; "instance_passed_by_keyword")]
#[test_case("def g(x):\n    return len(x)\n\n\ndef f():\n    return g(*[INST])\n" ; "arguments_spread")]
#[test_case("def g(x=INST):\n    return len(x)\n\n\ndef f():\n    return g()\n" ; "default_of_unknown_type")]
#[test_case("def g():\n    return INST\n\n\ndef f():\n    value = g()\n    return value + 1\n" ; "local_of_unknown_type")]
#[test_case("class C:\n    def __init__(self, a):\n        if a:\n            pass\n\n\ndef f():\n    return C(INST)\n" ; "instance_passed_to_a_constructor")]
#[test_case("def f():\n    def g(x):\n        return x + 1\n\n    return g(1)\n" ; "parameter_of_a_nested_function")]
#[test_case("def g(x):\n    return x + 1\n\n\ndef make():\n    return INST\n\n\ndef f():\n    return g(make())\n" ; "result_of_a_function_passed")]
fn uncertain_lazy_import_reports_a_body_form_on_an_argument(body: &str) {
    let helper = format!("from pkg.conf import INST\n\n\n{body}");
    let modules = [NUM, ("pkg/helper.py", &helper)];
    assert_eq!(modules_target(&modules, CALL_F), [uncertain_target(CALLED_F)]);
}

const PASS_INST: &str = "from pkg.conf import INST\nfrom pkg.helper import f\n\nf(INST)\n";

#[test_case("def f(values: list[int]):\n    return values + [1]\n" ; "mutable_generic_type")]
#[test_case("def f(name: \"str\"):\n    return name + \"a\"\n" ; "quoted_type")]
#[test_case("def f(name: int | list):\n    return name + 1\n" ; "union_with_a_mutable_type")]
#[test_case("def f(name):\n    return name + 1\n" ; "no_annotation")]
fn uncertain_lazy_import_reports_a_form_on_an_annotated_parameter(helper: &str) {
    let effects = "`pkg.helper.f` (call at `pkg/target.py:4`) unproven-function-call";
    let modules = [NUM, ("pkg/helper.py", helper)];
    assert_eq!(modules_target(&modules, PASS_INST), [uncertain_target(effects)]);
}

// An annotation of a builtin immutable type is the function's contract, which a caller passing anything else breaks.
#[test_case("def f(name: str):\n    return name + \"a\"\n" ; "immutable_type")]
#[test_case("def f(name: None | frozenset[int] = None):\n    return name or 1\n" ; "union_of_immutable_types")]
fn uncertain_lazy_import_leaves_a_form_on_an_annotated_parameter(helper: &str) {
    assert_eq!(modules_target(&[NUM, ("pkg/helper.py", helper)], PASS_INST), Vec::<String>::new());
}

const SHOUT: (&str, &str) = (
    "pkg/helper.py",
    "def shout(name):\n    return name.upper()\n\n\ndef version(text: str):\n    return text.split(\".\")\n\n\n\
     def forward(text):\n    return version(text)\n\n\nNOTES = []\n\n\ndef note(text):\n    NOTES.append(text)\n",
);
const COLORS: (&str, &str) =
    ("pkg/colors.py", "import enum\n\nSHARED = [\"a\"]\n\n\nclass Color(enum.Enum):\n    RED = \"r\"\n");

// No annotation of the project vouches for a value of a module the run cannot read, nor does a builtin one for a
// variable of the project, whose object a form on the parameter may change.
#[test_case("from mypy.version import __version__\nfrom pkg.helper import version\n\nPARTS = version(__version__)\n", "`pkg.helper.version` (call at `pkg/target.py:4`) unproven-function-call" ; "outside_value_to_an_annotated_parameter")]
#[test_case("from mypy.version import __version__\nfrom pkg.helper import forward\n\nPARTS = forward(__version__)\n", "`pkg.helper.forward` (call at `pkg/target.py:4`) unproven-function-call" ; "outside_value_passed_on_to_an_annotated_parameter")]
#[test_case("from pkg.colors import SHARED\nfrom pkg.helper import shout\n\nLOUD = shout(SHARED)\n", "`pkg.helper.shout` (call at `pkg/target.py:4`) unproven-function-call" ; "module_literal_to_a_bare_parameter")]
#[test_case("from pkg.helper import shout\n\nLOCAL = [\"a\"]\nLOUD = shout(LOCAL)\n", "`pkg.helper.shout` (call at `pkg/target.py:4`) unproven-function-call" ; "own_module_literal_to_a_bare_parameter")]
fn uncertain_lazy_import_reports_a_named_argument(target: &str, effects: &str) {
    assert_eq!(modules_target(&[SHOUT, COLORS], target), [uncertain_target(effects)]);
}

#[test_case("from pkg.colors import Color\nfrom pkg.helper import shout\n\nLOUD = shout(Color.RED.value)\n" ; "enum_member_value_to_a_bare_parameter")]
#[test_case("from pkg.colors import SHARED\nfrom pkg.helper import version\n\nPARTS = version(SHARED)\n" ; "project_variable_to_an_annotated_parameter")]
#[test_case("from pkg.helper import forward\n\nPARTS = forward(\"1.2\")\n" ; "literal_passed_on_to_an_annotated_parameter")]
fn uncertain_lazy_import_leaves_a_named_argument(target: &str) {
    assert_eq!(modules_target(&[SHOUT, COLORS], target), Vec::<String>::new());
}

const SHAPES: (&str, &str) = (
    "pkg/other.py",
    "import functools\n\nLOG = []\nSHARED = []\n\n\nclass Thing:\n    pass\n\n\nITEMS = [Thing()]\n\n\n\
     def make():\n    return 1\n\n\nMADE = make()\n\n\ndef use_made(s):\n    return MADE.match(s)\n\n\n\
     def pairs():\n    for a, b in [(1, 2)]:\n        LOG.append(a)\n\n\n\
     def selfloop():\n    for x in x:\n        x.y()\n\n\n\
     class Box:\n    @property\n    def size(self):\n        LOG.append(1)\n        return 1\n\n\n\
     def box_size():\n    box = Box()\n    return box.size\n\n\n\
     def sort_items():\n    return sorted(ITEMS)\n\n\n\
     class Dicted:\n    def __init__(self):\n        setattr(self, \"__dict__\", {})\n\n\n\
     def keep_two(func):\n    return functools.wraps(func)(func, func)\n\n\n\
     def wrap_inner(func):\n    def inner():\n        return 1\n\n    functools.wraps(func)(inner)\n    return func\n\n\n\
     def wrap_shared(func):\n    functools.wraps(func)(SHARED)\n    return func\n",
);
const OBJECTS: (&str, &str) = (
    "pkg/colors.py",
    "import enum\n\n\nclass Thing:\n    pass\n\n\nOBJS = [Thing()]\n\n\nclass Color(enum.Enum):\n    RED = \"r\"\n",
);

const MORE: (&str, &str) = (
    "pkg/more.py",
    "import enum\nimport typing\nfrom os import environ\n\nfrom pkg.helper import shout, version\n\n\n\
     class Thing:\n    pass\n\n\nOBJS = [Thing()]\n\n\ndef make():\n    return Thing()\n\n\n\
     def split_made():\n    return version(make())\n\n\ndef shout_made():\n    return shout(make())\n\n\n\
     class Holder:\n    def __init__(self):\n        self.items = [1]\n\n\
     \x20   def go(self):\n        return shout(self.items)\n\n\n\
     class Mixin:\n    pass\n\n\nclass Mixed(Mixin, enum.Enum):\n    RED = \"r\"\n\n\n\
     class Plain(enum.Enum):\n    RED = \"r\"\n\n    def describe(self):\n        return 1\n\n\n\
     class Point(typing.NamedTuple):\n    x: int\n\n\nclass Pair(dict):\n    pass\n\n\nVALUE = Plain.RED.value\n\n\n\
     def made_attr():\n    thing = make()\n    return thing.size\n",
);

const EXTRA: (&str, &str) = (
    "pkg/extra.py",
    "import functools\nimport typing\nfrom os import environ\n\nfrom pkg.helper import shout\n\nLOG = []\n\n\n\
     class Thing:\n    pass\n\n\ndef make():\n    return Thing()\n\n\nMADE = make()\nPARTIAL = functools.partial(list)\n\n\n\
     def mixed(text: str, name):\n    return text.split(name.upper())\n\n\n\
     def read_made():\n    return MADE.size\n\n\n\
     class Bound:\n    def go(self):\n        return shout(self.other)\n\n    def other(self):\n        return 1\n\n\n\
     def iter_partial():\n    for item in PARTIAL:\n        LOG.append(item)\n\n\n\
     def iter_env():\n    for key in environ:\n        LOG.append(key)\n\n\n\
     class Proto(typing.Protocol):\n    pass\n\n\n\
     def read_derived():\n    return (MADE + 1).size\n\n\nPARTIAL_RUN = functools.partial(make)\n\n\n\
     def iter_partial_run():\n    for item in PARTIAL_RUN:\n        LOG.append(item)\n\n\n\
     def read_either():\n    return (make() or make()).size\n\n\n\
     def pass_nested():\n    def inner():\n        return 1\n\n    return mixed(inner, \"a\")\n",
);
const NUMS: (&str, &str) = (
    "pkg/nums.py",
    "import collections\n\nNUMS = list(range(3))\nSTREAM = iter(range(3))\nQUEUE = collections.deque([1])\n\n\n\
     def total():\n    found = 0\n    for _ in NUMS:\n        found += 1\n    return found\n\n\n\
     def drain():\n    found = 0\n    for _ in STREAM:\n        found += 1\n    return found\n\n\n\
     def make():\n    return [1]\n\n\nMADE = make()\n\n\n\
     def over_queue():\n    found = 0\n    for _ in QUEUE:\n        found += 1\n    return found\n\n\n\
     def over_made():\n    found = 0\n    for _ in MADE:\n        found += 1\n    return found\n",
);
const TUPLES: (&str, &str) =
    ("pkg/ext.py", "import typing_extensions\n\n\nclass Pair(typing_extensions.NamedTuple):\n    x: int\n");

// Each a shape of code whose walk the other cases leave out, with what it reports.
#[test_case("from pkg.extra import make, mixed\n\nX = mixed(make(), make())\n", "`pkg.extra.mixed` (call at `pkg/target.py:3`) unproven-function-call" ; "call_result_to_a_bare_parameter_beside_an_annotated_one")]
#[test_case("from pkg.extra import Bound\n\nX = Bound().go()\n", "`pkg.extra.Bound.go` (method at `pkg/target.py:3`) unproven-method-call" ; "bound_method_to_a_bare_parameter")]
#[test_case("from pkg.extra import iter_partial\n\niter_partial()\n", "`pkg.extra.iter_partial` (call at `pkg/target.py:3`; changes `pkg.extra.LOG`)" ; "loop_over_a_partial")]
#[test_case("from pkg.extra import read_derived\n\nX = read_derived()\n", "`pkg.extra.read_derived` (call at `pkg/target.py:3`) unproven-function-call" ; "attribute_of_what_an_operator_gives")]
#[test_case("from pkg.extra import iter_partial_run\n\niter_partial_run()\n", "`pkg.extra.iter_partial_run` (call at `pkg/target.py:3`; changes `pkg.extra.LOG`)" ; "loop_over_a_partial_of_a_project_function")]
#[test_case("from pkg.extra import Proto\n\nX = Proto._make()\n", "`pkg.extra.Proto._make` (call at `pkg/target.py:3`)" ; "named_tuple_helper_called_on_a_protocol")]
#[test_case("from pkg.extra import iter_env\n\niter_env()\n","`pkg.extra.iter_env` (call at `pkg/target.py:3`; changes `pkg.extra.LOG`)" ; "loop_over_an_imported_outside_object")]
#[test_case("from pkg.nums import drain\n\nX = drain()\n", "`pkg.nums.drain` (call at `pkg/target.py:3`) unproven-function-call" ; "loop_over_a_module_iterator")]
#[test_case("from pkg.nums import STREAM\n\nfor x in STREAM:\n    pass\n", "`pkg.nums.STREAM.__iter__` (method at `pkg/target.py:3`) unknown-object" ; "load_loop_over_a_module_iterator")]
#[test_case("from pkg.nums import over_made\n\nX = over_made()\n", "`pkg.nums.over_made` (call at `pkg/target.py:3`) unproven-function-call" ; "loop_over_what_a_project_function_made")]
#[test_case("from pkg.nums import MADE\n\nX = len(MADE)\n", "`pkg.nums.MADE.__len__` (method at `pkg/target.py:3`) unknown-object" ; "length_of_what_a_project_function_made")]
#[test_case("from pkg.more import Plain\n\nX = Plain.RED.describe.x()\n", "`pkg.more.Plain.RED.describe.x` (call at `pkg/target.py:3`)" ; "attribute_of_an_enum_member_method_called")]
#[test_case("from pkg.colors import OBJS, Color\n\nX = Color.RED.value.upper().join(OBJS)\n", "`pkg.colors.Color.RED.value.upper.join` (method at `pkg/target.py:3`) unknown-object" ; "builtin_result_method_given_instances")]
#[test_case("from pkg.more import shout_made\n\nX = shout_made()\n", "`pkg.more.shout_made` (call at `pkg/target.py:3`) unproven-function-call" ; "call_result_to_a_bare_parameter")]
#[test_case("from pkg.more import Holder\n\nX = Holder().go()\n", "`pkg.more.Holder.go` (method at `pkg/target.py:3`) unproven-method-call" ; "instance_attribute_to_a_bare_parameter")]
#[test_case("from pkg.colors import Color\nfrom pkg.more import make\n\nX = Color.RED.value.join([make()])\n", "`pkg.colors.Color.RED.value.join` (call at `pkg/target.py:4`) unknown-object" ; "builtin_method_given_a_display")]
#[test_case("from pkg.more import OBJS, VALUE\n\nX = VALUE.join(OBJS)\n", "`pkg.more.VALUE.join` (call at `pkg/target.py:3`) unknown-object" ; "imported_builtin_value_method_given_instances")]
#[test_case("import pkg.more\n\nX = pkg.more.VALUE.join(pkg.more.OBJS)\n", "`pkg.more.VALUE.join` (call at `pkg/target.py:3`) unknown-object" ; "module_builtin_value_method_given_instances")]
#[test_case("from pkg.more import made_attr\n\nX = made_attr()\n", "`pkg.more.made_attr` (call at `pkg/target.py:3`) unproven-function-call" ; "attribute_of_a_local_call_result")]
#[test_case("from pkg.other import use_made\n\nX = use_made(\"a\")\n", "`pkg.other.use_made` (call at `pkg/target.py:3`) unproven-function-call" ; "method_of_what_a_project_function_made")]
#[test_case("from pkg.other import pairs\n\npairs()\n", "`pkg.other.pairs` (call at `pkg/target.py:3`; changes `pkg.other.LOG`)" ; "loop_unpacking_its_elements")]
#[test_case("from pkg.other import selfloop\n\nselfloop()\n", "`pkg.other.selfloop` (call at `pkg/target.py:3`) unproven-function-call" ; "loop_over_its_own_target")]
#[test_case("from pkg.other import box_size\n\nX = box_size()\n", "`pkg.other.box_size` (call at `pkg/target.py:3`) unproven-function-call" ; "property_of_a_local_instance")]
#[test_case("from pkg.other import sort_items\n\nX = sort_items()\n", "`pkg.other.sort_items` (call at `pkg/target.py:3`) unproven-function-call" ; "elements_of_a_module_list_of_instances")]
#[test_case("from pkg.other import Dicted\n\nX = Dicted()\n", "`pkg.other.Dicted` (call at `pkg/target.py:3`) unproven-function-call" ; "setattr_of_the_instance_dict")]
#[test_case("from pkg.other import keep_two\n\n\n@keep_two\ndef f():\n    pass\n", "`pkg.other.keep_two` (decorator at `pkg/target.py:4`) unproven-decorator-call" ; "wraps_result_called_with_two_arguments")]
#[test_case("from pkg.other import wrap_shared\n\n\n@wrap_shared\ndef f():\n    pass\n", "`pkg.other.wrap_shared` (decorator at `pkg/target.py:4`; changes `pkg.other.SHARED`)" ; "wraps_onto_a_module_object")]
#[test_case("from pkg.helper import shout\n\n\nclass A:\n    NAME = [\"a\"]\n    LOUD = shout(NAME)\n", "`pkg.helper.shout` (call at `pkg/target.py:6`) unproven-function-call; `pkg.helper.shout().__set_name__` (method at `pkg/target.py:6`) unknown-object" ; "class_attribute_passed_to_a_bare_parameter")]
#[test_case("from pkg.colors import OBJS, Color\n\nX = Color.RED.value.join(OBJS)\n", "`pkg.colors.Color.RED.value.join` (call at `pkg/target.py:3`) unknown-object" ; "builtin_method_given_instances")]
#[test_case("from pkg.colors import OBJS, Color\n\nV = Color.RED.value\nX = V.join(OBJS)\n", "`pkg.colors.Color.RED.value.join` (call at `pkg/target.py:4`) unknown-object" ; "held_builtin_method_given_instances")]
#[test_case("from pkg.colors import OBJS, Color\n\nX = Color.RED.value.join(*OBJS)\n", "`pkg.colors.Color.RED.value.join` (call at `pkg/target.py:3`) unknown-object" ; "builtin_method_given_a_spread")]
#[test_case("from pkg.colors import OBJS, Color\n\nX = Color.RED.value.format(a=OBJS)\n", "`pkg.colors.Color.RED.value.format` (call at `pkg/target.py:3`) unknown-object" ; "builtin_method_given_a_keyword")]
fn uncertain_lazy_import_reports_a_body_shape(target: &str, effects: &str) {
    let found = modules_target(&[SHOUT, SHAPES, OBJECTS, MORE, EXTRA, NUMS], target);
    assert_eq!(found, [uncertain_target(effects)]);
}

#[test_case("from pkg.colors import Color\nfrom pkg.helper import version\n\nX = version(Color(\"r\"))\n" ; "call_result_to_an_annotated_parameter")]
#[test_case("from pkg.more import split_made\n\nX = split_made()\n" ; "body_passing_a_call_result_to_an_annotated_parameter")]
#[test_case("from pkg.helper import shout\n\nNAME = \"a\"\n\n\ndef run():\n    NAME = [1]\n    return shout(NAME)\n\n\nrun()\n" ; "local_shadowing_a_module_variable")]
#[test_case("from pkg.more import environ\n\nX = environ.get(\"a\")\n" ; "reexported_outside_object")]
#[test_case("from pkg.more import Mixed\n\nX = Mixed.RED.missing()\n" ; "enum_member_method_no_base_defines")]
#[test_case("from pkg.more import Plain\n\nX = Plain.RED.describe.x\n" ; "attribute_of_an_enum_member_method")]
#[test_case("from pkg.more import Pair\n\nX = Pair._make\n" ; "named_tuple_helper_name_on_a_dict")]
#[test_case("from pkg.more import Point\n\nX = Point._make([1])\n" ; "named_tuple_helper")]
#[test_case("from pkg.extra import make, mixed\n\nX = mixed(make(), \"a\")\n" ; "call_result_to_an_annotated_parameter_beside_a_bare_one")]
#[test_case("from pkg.nums import total\n\nX = total()\n" ; "loop_over_a_module_list_a_builtin_built")]
#[test_case("from pkg.nums import NUMS\n\nfor x in NUMS:\n    pass\n" ; "load_loop_over_a_module_list_a_builtin_built")]
#[test_case("from pkg.nums import QUEUE\n\nfor x in QUEUE:\n    pass\n" ; "load_loop_over_a_module_container_a_class_built")]
#[test_case("from pkg.nums import over_queue\n\nX = over_queue()\n" ; "loop_over_a_module_container_a_class_built")]
#[test_case("from pkg.colors import Color\n\nfor x in Color.RED.value:\n    pass\n" ; "load_loop_over_an_enum_member_value")]
#[test_case("from pkg.extra import read_either\n\nX = read_either()\n" ;"attribute_of_either_call_result")]
#[test_case("from pkg.extra import pass_nested\n\nX = pass_nested()\n" ; "nested_function_to_an_annotated_parameter")]
#[test_case("from pkg.ext import Pair\n\nX = Pair._make([1])\n" ; "typing_extensions_named_tuple_helper")]
#[test_case("from pkg.extra import *\n\n\ndef run():\n    for key in environ:\n        LOG.append(key)\n\n\nrun()\n" ; "own_loop_over_a_star_imported_outside_object")]
#[test_case("from pkg.extra import mixed\n\nX = mixed(lambda: 1, \"a\")\n" ;"lambda_to_an_annotated_parameter_beside_a_bare_one")]
#[test_case("from pkg.extra import read_made\n\nX = read_made()\n" ;"attribute_of_a_module_call_result")]
#[test_case("from pkg.extra import Proto\n\nX = Proto._make\n" ; "named_tuple_helper_name_on_a_protocol")]
#[test_case("from pkg.more import Mixed\n\nX = Mixed.RED.missing.x()\n" ; "attribute_of_an_enum_member_method_no_base_defines")]
#[test_case("from pkg.other import wrap_inner\n\n\n@wrap_inner\ndef f():\n    pass\n" ; "wraps_onto_a_nested_function")]
#[test_case("from pkg.colors import Color\n\nX = Color.RED.value.upper()\n" ; "read_only_method_of_an_enum_value")]
#[test_case("from pkg.colors import Color\n\nX = Color.RED\n" ; "enum_member")]
fn uncertain_lazy_import_leaves_a_body_shape(target: &str) {
    assert_eq!(modules_target(&[SHOUT, SHAPES, OBJECTS, MORE, EXTRA, NUMS, TUPLES], target), Vec::<String>::new());
}

const BRANCHES: (&str, &str) = (
    "pkg/kinds.py",
    "import sys\nfrom sys import version_info\nfrom typing import TYPE_CHECKING\n\nfrom pkg.helper import shout\n\nSEEN = []\n\n\
     if TYPE_CHECKING:\n    checked = list\nelse:\n    from pkg.helper import version as checked\n\n\
     if version_info >= (3, 16):\n    from pkg.helper import version as parse\nelse:\n    parse = None\n\n\
     try:\n    from pkg.helper import note as pick\nexcept ImportError:\n    from pkg.helper import version as pick\n\n\n\
     def choose(text):\n    return pick(text)\n\n\n\
     if sys.version_info >= (3, 12):\n    from pkg.helper import version as dated\nelse:\n    from pkg.helper import note as dated\n\n\
     if TYPE_CHECKING:\n    from pkg.helper import note as typed\nelse:\n    from pkg.helper import version as typed\n\n\
     try:\n    from textwrap import dedent as shape\nexcept ImportError:\n    from textwrap import indent as shape\n\n\n\
     try:\n    from _thread import allocate_lock\nexcept ImportError:\n    from _dummy_thread import allocate_lock\n\n\
     try:\n    from shutil import which as find\nexcept ImportError:\n    from distutils.spawn import find_executable as find\n\n\n\
     def locate(name):\n    return find(name)\n\n\n\
     def stamp(text):\n    return dated(text)\n\n\n\
     def tidy(text):\n    return shape(text, \"  \")\n\n\
     import os.path\nimport os\n\n\
     if version_info >= (3, 15):\n    from builtins import frozendict, sentinel\n    from threading import Thread as Worker\n\n\
     \x20   from pkg.helper import shout as Loud\n\n\
     \x20   loud = shout\n\
     else:\n    from threading import Thread\n    from types import MappingProxyType\n\n\
     \x20   from typing_extensions import Sentinel\n\n\
     \x20   frozendict = MappingProxyType\n    sentinel = Sentinel\n    Loud = MappingProxyType\n    Worker = Thread\n\n\
     \x20   def loud(text):\n        SEEN.append(text)\n\n\
     type Hint = Forward | str\n",
);

// A name each branch of a version check binds to a harmless class holds the class that covers the other, and a `type`
// statement leaves its value for the first read of `__value__`.
#[test_case("from pkg.kinds import frozendict\n\nX = frozendict({\"a\": 1})\n" ; "mapping_class_of_either_version")]
#[test_case("from pkg.kinds import sentinel\n\nX = sentinel(\"X\")\n" ; "sentinel_class_of_either_version")]
#[test_case("from pkg.kinds import Worker\n\nX = Worker()\n" ; "deferring_class_of_either_version")]
#[test_case("from pkg.kinds import checked\n\nX = checked(\"1.2\")\n" ; "import_beside_a_type_checking_stub")]
#[test_case("from pkg.kinds import parse\n\nX = parse(\"1.2\")\n" ; "import_or_none_of_either_version")]
#[test_case("from pkg.kinds import os\n\nX = os.path.join(\"a\", \"b\")\n" ; "module_imported_with_its_submodule")]
#[test_case("from pkg.kinds import stamp\n\nX = stamp(\"1.2\")\n" ; "fallback_only_an_older_python_imports")]
#[test_case("from pkg.kinds import dated\n\nX = dated(\"1.2\")\n" ; "reexported_fallback_only_an_older_python_imports")]
#[test_case("from pkg.kinds import typed\n\nX = typed(\"1.2\")\n" ; "reexported_import_beside_a_type_checking_one")]
#[test_case("from pkg.kinds import tidy\n\nX = tidy(\"a\")\n" ; "fallback_covered_by_the_harmless_callable")]
#[test_case("from pkg.kinds import allocate_lock\n\nX = allocate_lock()\n" ; "fallback_from_a_dropped_stdlib_module")]
#[test_case("from pkg.kinds import Hint\n\nX = Hint | None\n" ; "union_of_a_type_statement_alias")]
#[test_case("import types\n\nX = {getattr(types, name): name for name in types.__all__}\n" ; "attributes_of_a_stdlib_module_by_name")]
fn uncertain_lazy_import_leaves_a_version_branch_alias(target: &str) {
    assert_eq!(modules_target(&[SHOUT, BRANCHES], target), Vec::<String>::new());
}

#[test_case("from pkg.kinds import loud\n\nX = loud([1])\n", "`pkg.kinds.loud` (call at `pkg/target.py:3`; changes `pkg.kinds.SEEN`)" ; "function_of_either_version")]
#[test_case("from pkg.kinds import SEEN, Loud\n\nX = Loud(SEEN)\n", "`pkg.helper.shout` (call at `pkg/target.py:3`) unproven-function-call" ; "imported_function_beside_a_class")]
#[test_case("from pkg.kinds import choose\n\nX = choose(\"1.2\")\n", "`pkg.kinds.choose` (call at `pkg/target.py:3`) unproven-function-call" ; "fallback_import_of_a_missing_package")]
#[test_case("from pkg.kinds import pick\n\nX = pick(\"1.2\")\n", "`pkg.kinds.pick` (call at `pkg/target.py:3`)" ; "fallback_import_reexported")]
#[test_case("from pkg.kinds import locate\n\nX = locate(\"a\")\n", "`pkg.kinds.locate` (call at `pkg/target.py:3`) unproven-function-call" ; "fallback_from_the_distutils_setuptools_provides")]
fn uncertain_lazy_import_reports_a_version_branch_alias_of_project_code(target: &str, effects: &str) {
    let found = modules_target(&[SHOUT, BRANCHES], target);
    assert_eq!(found, [uncertain_target(effects)]);
}

const FACTORIES: (&str, &str) = (
    "pkg/made.py",
    "from __future__ import annotations\n\nimport functools\nimport logging\nfrom typing import cast\n\n\
     import typing_extensions\n\nfrom pkg.plain import Plain\n\n\
     VERSION = \"2.14.4\"\nRELEASE = \"2.14.4\"\nTEMPLATE =\"{name} {extra}\"\nLOG = []\nNoneType = None.__class__\n\n\n\
     class Thing:\n    pass\n\n\nTHING = Thing()\n\n\n\
     def cached(*, maxsize: int | None = 128):\n    wrapper = functools.lru_cache(maxsize=maxsize)\n    return wrapper\n\n\n\
     def flat(meth):\n    @functools.wraps(meth)\n    def method(self, *args):\n        return meth(self, *args)\n\n\
     \x20   return cast(\"F\", method)\n\n\n\
     def instance_check(kind):\n    if isinstance(kind, tuple):\n        text = \"|\".join(map(str, kind))\n\
     \x20   else:\n        text = f\"{kind}\"\n\n    def inner(x):\n        if not isinstance(x, kind):\n\
     \x20           raise ValueError(text)\n\n    return inner\n\n\n\
     def short():\n    return \".\".join(RELEASE.split(\".\")[:2])\n\n\n\
     def described(*, name: str, extra: str):\n    return TEMPLATE.format(name=name, extra=extra)\n\n\n\
     def describe_thing():\n    return TEMPLATE.format(name=THING, extra=\"a\")\n\n\n\
     def describe_spread(**kwargs):\n    return TEMPLATE.format(**kwargs)\n\n\n\
     def log():\n    return LOG.append(1)\n\n\n\
     def rebind():\n    global VERSION\n    VERSION = Thing()\n    return VERSION.split(\".\")\n\n\n\
     class Quiet(logging.Filter):\n    def filter(self, record):\n        return True\n\n\n\
     class Base:\n    _names = [\"a\"]\n    _names_set = set(_names)\n\n\nclass Frame(Base):\n    pass\n\n\n\
     class Options(typing_extensions.TypedDict, total=False):\n    title: str\n\n\n\
     class Merged(Plain):\n    title: str\n",
);
const TYPED: (&str, &str) =
    ("pkg/plain.py", "import typing_extensions\n\n\nclass Plain(typing_extensions.TypedDict):\n    size: int\n");

// Shapes of the corpus's most frequent load-time callees, each of which runs no code of the run.
#[test_case("from pkg.made import cached\n\nX = cached(maxsize=None)(len)\n" ; "cache_a_keyword_factory_built")]
#[test_case("from pkg.made import flat\n\n\nclass A:\n    @flat\n    def f(self):\n        pass\n" ; "decorator_returning_a_cast_closure")]
#[test_case("from pkg.made import instance_check\n\nX = instance_check((type(None), int))\n" ; "class_of_none_beside_a_builtin_type")]
#[test_case("from pkg.made import instance_check\n\nX = instance_check(int)\n" ; "builtin_type_by_name")]
#[test_case("from pkg.made import short\n\nX = short()\n" ; "read_only_method_of_a_module_literal")]
#[test_case("from pkg.made import described\n\nX = described(name=\"a\", extra=\"b\")\n" ; "module_literal_formatting_parameters")]
#[test_case("from pkg.made import Quiet\n\nX = Quiet()\n" ; "logging_filter_subclass")]
#[test_case("from pkg.made import Frame\n\nX = Frame._names_set | {\"b\"}\n" ; "inherited_class_literal")]
#[test_case("from pkg.made import Base\n\nX = {\"b\"} | Base._names_set\n" ; "class_literal_built_from_another")]
#[test_case("from pkg.made import Options\n\nX = Options(title=\"a\")\n" ; "typing_extensions_typed_dict")]
#[test_case("from pkg.made import Options\n\nX = set(Options.__annotations__.keys())\n" ; "postponed_annotations")]
#[test_case("from pkg.made import NoneType\n\nX = {int, NoneType}\n" ; "class_of_a_literal")]
fn uncertain_lazy_import_leaves_a_frequent_callee_shape(target: &str) {
    assert_eq!(modules_target(&[FACTORIES, TYPED], target), Vec::<String>::new());
}

#[test_case("from pkg.made import Thing, instance_check\n\nX = instance_check((Thing, int))\n", "`pkg.made.instance_check` (call at `pkg/target.py:3`) unproven-function-call" ; "project_class_beside_a_builtin_type")]
#[test_case("from pkg.made import describe_thing\n\nX = describe_thing()\n", "`pkg.made.describe_thing` (call at `pkg/target.py:3`) unproven-function-call" ; "module_literal_formatting_an_instance")]
#[test_case("from pkg.made import describe_spread\n\nX = describe_spread(name=\"a\")\n", "`pkg.made.describe_spread` (call at `pkg/target.py:3`) unproven-function-call" ; "module_literal_formatting_a_spread")]
#[test_case("from pkg.made import log\n\nX = log()\n", "`pkg.made.log` (call at `pkg/target.py:3`; changes `pkg.made.LOG`)" ; "mutating_method_of_a_module_literal")]
#[test_case("from pkg.made import rebind\n\nX = rebind()\n", "`pkg.made.rebind` (call at `pkg/target.py:3`; rebinds `pkg.made.VERSION`)" ; "module_literal_the_function_rebinds")]
#[test_case(
    "from pkg.made import Merged\n\nX = set(Merged.__annotations__.keys())\n",
    "`pkg.made.Merged.__annotations__.keys` (call at `pkg/target.py:3`); `pkg.made.Merged.__annotations__.keys()` (method at `pkg/target.py:3`) unknown-object"
    ; "postponed_annotations_merging_evaluated_ones"
)]
#[test_case(
    "from pkg.plain import Plain\n\nX = set(Plain.__annotations__.keys())\n",
    "`pkg.plain.Plain.__annotations__.keys` (call at `pkg/target.py:3`); `pkg.plain.Plain.__annotations__.keys()` (method at `pkg/target.py:3`) unknown-object"
    ; "evaluated_annotations"
)]
fn uncertain_lazy_import_reports_a_frequent_callee_near_miss(target: &str, effects: &str) {
    let found = modules_target(&[FACTORIES, TYPED], target);
    assert_eq!(found, [uncertain_target(effects)]);
}

const STARRED: [(&str, &str); 3] = [
    ("pkg/api.py", "from pkg.middle import *\n"),
    ("pkg/middle.py", "from pkg.codes import *\n"),
    ("pkg/codes.py", "CODES = {\"a\": 1}\nFLAG = True\n"),
];

// A literal a chain of star imports re-exports holds what its own module bound it to.
#[test_case("import pkg.api\n\nA = pkg.api.CODES[\"a\"]\n" ; "subscript")]
#[test_case("from pkg.api import FLAG\n\nB = not FLAG\n" ; "truth")]
fn uncertain_lazy_import_leaves_a_literal_star_imports_reexport(target: &str) {
    assert_eq!(modules_target(&STARRED, target), Vec::<String>::new());
}

const OPS: (&str, &str) = (
    "pkg/ops.py",
    "LOG = []\n\n\ndef make_op(name):\n    def op(self, other):\n        return NotImplemented\n\n    \
     op.__name__ = name\n    return op\n\n\ndef make_loud(name):\n    def op(self, other):\n        LOG.append(name)\n\n    \
     return op\n\n\ndef registering(name):\n    def decorate(function):\n        LOG.append(function)\n        \
     return function\n\n    return decorate\n\n\ndef either(flag):\n    def op():\n        LOG.append(flag)\n\n    \
     return op if flag else None\n",
);

// What a function returns that defines a closure only to return it runs when called, not when the function is.
#[test_case("from pkg.ops import make_op\n\n\nclass A:\n    __add__ = make_op(\"__add__\")\n" ; "closure_bound_in_a_class")]
#[test_case("from pkg.ops import make_loud\n\n\nclass A:\n    __add__ = make_loud(\"__add__\")\n" ; "loud_closure_never_called")]
#[test_case("from pkg.ops import make_op\n\nX = make_op(\"x\")(1, 2)\n" ; "quiet_closure_called")]
fn uncertain_lazy_import_leaves_a_returned_closure(target: &str) {
    assert_eq!(modules_target(&[OPS], target), Vec::<String>::new());
}

#[test_case("from pkg.ops import make_loud\n\nX = make_loud(\"x\")(1, 2)\n", "`pkg.ops.make_loud.<locals>.op` (method at `pkg/target.py:3`; changes `pkg.ops.LOG`)" ; "loud_closure_called")]
#[test_case("from pkg.ops import registering\n\n\n@registering(\"x\")\ndef handler():\n    pass\n", "`pkg.ops.registering` (decorator at `pkg/target.py:4`; changes `pkg.ops.LOG`)" ; "decorator_factory_closure")]
#[test_case("from pkg.ops import either\n\nX = either(1)()\n", "`pkg.ops.either` (call at `pkg/target.py:3`; changes `pkg.ops.LOG`); `pkg.ops.either().__call__` (method at `pkg/target.py:3`) unknown-object" ; "closure_returned_on_one_branch")]
fn uncertain_lazy_import_reports_a_returned_closure(target: &str, effects: &str) {
    assert_eq!(modules_target(&[OPS], target), [uncertain_target(effects)]);
}

#[test_case("def f(name):\n    return name.lower().replace(\" \", \"-\")\n", "f(\"A B\")" ; "methods_chained_on_a_parameter")]
#[test_case("def f(xs):\n    return sorted(xs)\n", "f([2, 1])" ; "sorted_display_of_literals")]
#[test_case("def f(items):\n    items.append(1)\n    return items\n", "f([])" ; "method_changing_a_new_display")]
#[test_case("def f():\n    return \"a b\".upper().split()\n", "f()" ; "methods_chained_on_a_literal")]
#[test_case("def f(a: str):\n    return (a + \"b\").strip()\n", "f(\"a\")" ; "method_of_what_an_operator_gives")]
#[test_case("def g(x):\n    return x + 1\n\n\ndef f():\n    items = [1]\n    return g(items) + g(\"a\".upper())\n", "f()" ; "fresh_local_and_literal_method_passed")]
#[test_case("def g(x):\n    return len(x)\n\n\ndef f():\n    return g((1, 2)) + g({1}) + g({\"a\": [1]}) + g({**{}})\n", "f()" ; "displays_of_literals_passed")]
#[test_case("class Config:\n    def __init__(self, data):\n        self.data = data\n\n    @classmethod\n    def default(cls):\n        return cls({})\n\n\ndef f():\n    return Config.default()\n", "f()" ; "classmethod_building_its_class")]
#[test_case("class C:\n    def __init__(self, a):\n        super().__init__()\n        self.a = a\n\n\ndef f():\n    return C(1)\n", "f()" ; "super_init_of_object")]
#[test_case("class AppError(Exception):\n    def __init__(self, message):\n        super().__init__(message)\n\n\ndef f():\n    return AppError(\"x\")\n", "f()" ; "super_init_of_a_builtin_exception")]
#[test_case("def f():\n    def make():\n        return []\n\n    make().append(1)\n", "f()" ; "method_of_what_a_nested_function_builds")]
#[test_case("def f(x):\n    a, b = [], []\n    b.append(x)\n", "f(1)" ; "unpacked_new_displays")]
#[test_case("def f(x):\n    holder = {\"k\": []}\n    holder[\"k\"] += [x]\n    holder.get(\"k\").append(x)\n", "f(1)" ; "element_of_a_new_dict_of_new_lists")]
#[test_case("def f(x):\n    total = 0\n    total += x\n    return total\n", "f(1)" ; "augmented_fresh_local")]
#[test_case("def f(x):\n    a = []\n    b = [a]\n    a = [b]\n    a[0].append(x)\n", "f(1)" ; "locals_holding_each_other")]
#[test_case("def f(x: str):\n    items = [x]\n\n    def g():\n        return items[0].upper() + x.lower()\n\n    return g()\n", "f(\"a\")" ; "enclosing_locals_in_a_nested_function")]
fn uncertain_lazy_import_leaves_a_builtin_value(helper: &str, call: &str) {
    let target = format!("from pkg.helper import f\n\nX = {call}\n");
    assert_eq!(modules_target(&[NUM, ("pkg/helper.py", helper)], &target), Vec::<String>::new());
}
