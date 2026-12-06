// The library names whose load-time call or read is a change, sorted for a binary search where the walk looks one up.
use std::sync::LazyLock;

use rustc_hash::FxHashSet;

pub(super) static PROCESS_LAST_NAMES: LazyLock<FxHashSet<&str>> =
    LazyLock::new(|| PROCESS_CALLS.iter().filter_map(|call| call.rsplit('.').next()).collect());

// The functions that change process-wide state, the warnings filters and every list method that changes `sys.path`,
// spelled as the public modules export them, in sorted order for a binary search.
pub(super) const PROCESS_CALLS: [&str; 83] = [
    "atexit.register",
    "codecs.register",
    "codecs.register_error",
    "concurrent.futures.ProcessPoolExecutor.submit",
    "concurrent.futures.ThreadPoolExecutor.submit",
    "copyreg.pickle",
    "decimal.setcontext",
    "dotenv.load_dotenv",
    "dotenv.main.load_dotenv",
    "faulthandler.enable",
    "gc.disable",
    "gc.enable",
    "gc.freeze",
    "gc.set_debug",
    "gc.set_threshold",
    "gettext.install",
    "locale.setlocale",
    "logging.addLevelName",
    "logging.basicConfig",
    "logging.captureWarnings",
    "logging.config.dictConfig",
    "logging.config.fileConfig",
    "logging.disable",
    "logging.setLoggerClass",
    "mimetypes.add_type",
    "multiprocessing.set_start_method",
    "os.chdir",
    CHROOTS[0],
    "os.environ.__delitem__",
    "os.environ.__setitem__",
    "os.environ.clear",
    "os.environ.pop",
    "os.environ.popitem",
    "os.environ.setdefault",
    "os.environ.update",
    "os.putenv",
    "os.umask",
    CHROOTS[1],
    "random.seed",
    "signal.signal",
    "site.addsitedir",
    "socket.setdefaulttimeout",
    "sys.meta_path.append",
    "sys.meta_path.clear",
    "sys.meta_path.extend",
    "sys.meta_path.insert",
    "sys.meta_path.pop",
    "sys.meta_path.remove",
    "sys.meta_path.reverse",
    "sys.meta_path.sort",
    "sys.path.append",
    "sys.path.clear",
    "sys.path.extend",
    "sys.path.insert",
    "sys.path.pop",
    "sys.path.remove",
    "sys.path.reverse",
    "sys.path.sort",
    "sys.path_hooks.append",
    "sys.path_hooks.clear",
    "sys.path_hooks.extend",
    "sys.path_hooks.insert",
    "sys.path_hooks.pop",
    "sys.path_hooks.remove",
    "sys.path_hooks.reverse",
    "sys.path_hooks.sort",
    "sys.set_int_max_str_digits",
    "sys.setprofile",
    "sys.setrecursionlimit",
    "sys.settrace",
    THREAD_START,
    "warnings.filters.append",
    "warnings.filters.clear",
    "warnings.filters.extend",
    "warnings.filters.insert",
    "warnings.filters.pop",
    "warnings.filters.remove",
    "warnings.filters.reverse",
    "warnings.filters.sort",
    "warnings.filterwarnings",
    "warnings.resetwarnings",
    "warnings.simplefilter",
    "weakref.finalize",
];

pub(super) const THREAD_START: &str = "threading.Thread.start";

// What `start` runs a thread of: `threading.Timer` subclasses `threading.Thread`.
pub(super) const THREAD_CLASSES: [&str; 2] = ["threading.Thread", "threading.Timer"];

// The executors whose `submit` runs the function it is given on another thread or process.
pub(super) const EXECUTORS: [&str; 2] =
    ["concurrent.futures.ProcessPoolExecutor", "concurrent.futures.ThreadPoolExecutor"];

// The functions of `random` that draw from the generator every module shares, in sorted order for a binary search.
pub(super) const SHARED_RANDOM: [&str; 21] = [
    "random.betavariate",
    "random.binomialvariate",
    "random.choice",
    "random.choices",
    "random.expovariate",
    "random.gammavariate",
    "random.gauss",
    "random.getrandbits",
    "random.lognormvariate",
    "random.normalvariate",
    "random.paretovariate",
    "random.randbytes",
    "random.randint",
    "random.random",
    "random.randrange",
    "random.sample",
    "random.shuffle",
    "random.triangular",
    "random.uniform",
    "random.vonmisesvariate",
    "random.weibullvariate",
];

// The functions that change the process's root directory, which can move any module out of reach.
pub(crate) const CHROOTS: [&str; 2] = ["os.chroot", "posix.chroot"];

// The function every import statement calls, which setting or deleting changes for each import after.
pub(crate) const IMPORT_HOOK: &str = "builtins.__import__";

pub(crate) const SYS_MODULES: &str = "sys.modules";

// The method the interpreter runs whenever it collects an instance, as late as its shutdown.
pub(crate) const FINALIZER: &str = "__del__";

// Builtins that run code given as a string, which simplint cannot read: `eval` counts for a computed string only.
pub(crate) const CODE_RUNNERS: [&str; 2] = ["eval", "exec"];

// Whether the dotted name is that of a builtin that runs code given as a string.
pub(super) fn runs_code(function: &str) -> bool {
    function.strip_prefix("builtins.").is_some_and(|builtin| CODE_RUNNERS.contains(&builtin))
}

// Factories whose result marks what it is called with: `functools.wraps(wrapped)` copies `wrapped`'s name, docstring
// and `__dict__` onto it, and `deprecated(message)` sets its `__deprecated__`.
pub(super) const MARKING_FACTORIES: [&str; 3] =
    ["functools.wraps", "typing_extensions.deprecated", "warnings.deprecated"];

// Builtins that reach the file system, the terminal, the debugger or the import system, so that when a module loads
// decides what they see. `getattr` and `setattr` count when the name is computed.
pub(super) const PROHIBITED_CALLS: [&str; 7] = [
    IMPORT_HOOK,
    "builtins.breakpoint",
    "builtins.delattr",
    "builtins.getattr",
    "builtins.input",
    "builtins.open",
    "builtins.setattr",
];

// The prohibited builtins that reach an attribute, which count only for a computed name.
pub(super) const ATTRIBUTE_BUILTINS: [&str; 3] = ["builtins.delattr", "builtins.getattr", "builtins.setattr"];

// The call of the tables `function` is when calling it changes the process or reaches past it whatever it is passed, as
// a load-time call of it is an effect.
pub(in crate::project) fn process_call(function: &str) -> Option<&'static str> {
    let changing = PROCESS_CALLS.binary_search(&function).ok().map(|found| PROCESS_CALLS[found]);
    changing
        .or_else(|| PROHIBITED_CALLS.into_iter().find(|call| *call == function && !ATTRIBUTE_BUILTINS.contains(call)))
}

// What a branch on the platform or the Python version tests.
pub(super) const PLATFORM_TESTS: [&str; 6] = [
    "os.name",
    "platform.python_implementation",
    "platform.system",
    "sys.implementation",
    "sys.platform",
    "sys.version_info",
];

pub(super) const ASSERTION_ERROR: &str = "builtins.AssertionError";

// The calls that raise `SystemExit`.
pub(super) const EXITS: [&str; 3] = ["builtins.exit", "builtins.quit", "sys.exit"];

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::project::facts::{Change, FileFacts, Parts};

    #[test]
    fn process_calls_are_sorted_for_the_binary_search() {
        assert!(PROCESS_CALLS.is_sorted());
    }

    // Every entry of the table, called at load, is a change, so an entry no producer reaches fails here.
    #[test]
    fn every_process_call_is_a_change_at_load() {
        let missed: Vec<&str> = PROCESS_CALLS
            .into_iter()
            .filter(|function| {
                let root = function.split('.').next().expect("a dotted name");
                let call = match function.strip_suffix(".submit") {
                    _ if *function == THREAD_START => "threading.Thread(target=print).start".to_owned(),
                    Some(executor) => format!("{executor}().submit"),
                    None => (*function).to_owned(),
                };
                let source = format!("import {root}\n{call}()\n");
                let facts = FileFacts::collect(Path::new("module.py"), &source, None, None, Parts::LOAD_EFFECTS)
                    .expect("facts");
                !facts
                    .load_effects
                    .effects
                    .iter()
                    .any(|effect| matches!(&effect.change, Change::Call { function: called } if called == function))
            })
            .collect();
        assert_eq!(missed, Vec::<&str>::new());
    }
}
