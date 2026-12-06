use std::path::{Path, PathBuf};

use itertools::Itertools;
use ruff_python_ast::helpers::{any_over_body, extract_handled_exceptions};
use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{self as ast, CmpOp, Expr, ExprContext, Stmt};
use ruff_python_parser::parse_module;
use ruff_text_size::{Ranged, TextSize};
use rustc_hash::{FxHashMap, FxHashSet};

use super::lazy_modules::module_imports;
use super::lazy_targets::{Site, deferred_imports, reports, sites};
use crate::lazy_kinds::LazyDetector;
use crate::lint::checker::Checker;
use crate::lint::registry::Rule;
use crate::project::receivers::module_name;
use crate::project::{CHROOTS, CODE_RUNNERS, FINALIZER, IMPORT_HOOK, SYS_MODULES, is_own_entry};
use crate::semantic::Semantic;
use crate::syntax::{
    alias_root_binding, is_stdlib_root, module_and_packages, receiver, subclasses_receiver, top_level,
};

// The `dict` methods that take a key and touch no other entry.
const KEYED_METHODS: [&str; 5] = ["__getitem__", "__setitem__", "get", "pop", "setdefault"];

// An import inside a `try` that catches `ImportError` expects its module may be missing. Deferred, the error comes at
// the first use of a name the import binds, which that `try` no longer covers: a lazy import of a module some file
// guards, and a module-level lazy import, of a module outside the run, of a module that another file imports guarded.
pub(super) fn failure_hazards(checker: &Checker, sites: &[Site]) -> Vec<OrderHazard> {
    let project = checker.project();
    let hazards = sites.iter().filter_map(|site| {
        // The standard library of a version that has lazy imports holds the module, whatever a guard expects.
        let guardable: Vec<&String> =
            site.modules.iter().filter(|module| !is_stdlib_root(checker.target_version().minor, module)).collect();
        // A guard the module itself runs first has seen the failure, and its handler decides what follows.
        let line = u32::try_from(checker.line_number(site.range.start()).get())
            .expect("a file has fewer lines than a u32 counts");
        if guardable.iter().any(|module| project.handles_import_error(module, line)) {
            return None;
        }
        let guarded = guardable.into_iter().find_map(|module| Some((module, project.import_guard(module)?)));
        let finding = if let Some((guarded, (path, line))) = guarded {
            Finding::GuardedElsewhere { path: path.to_path_buf(), line, module: guarded.clone() }
        } else {
            let (path, line) = project.module_guard(&site.module)?;
            Finding::GuardedByImporter { path: path.to_path_buf(), line, module: order_scan(checker).own.clone() }
        };
        Some(OrderHazard {
            at: None,
            detector: LazyDetector::DeferredImportError,
            subject: Some(site.module.clone()),
            finding,
        })
    });
    reported(checker, &order_scan(checker).own, hazards.unique_by(|hazard| hazard.finding.clone()).collect())
}

// What the module's code does that concerns `stmt` alone among its imports.
pub(super) fn scoped_hazards(checker: &Checker, stmt: &Stmt, sites: &[Site]) -> Vec<OrderHazard> {
    let bound = bound_names(stmt);
    let scan = order_scan(checker);
    let scoped = scan.hazards.iter().filter(|(_, concerns)| concerns.singles_out(&bound, sites));
    reported(checker, &scan.own, scoped.map(|(hazard, _)| hazard.clone()).collect())
}

pub(super) fn order_scan<'c, 'a>(checker: &'c Checker<'a>) -> &'c OrderScan<'a> {
    checker.state().lazy().order.get_or_init(|| OrderScan::of(checker))
}

// Only a package's `__init__.py` holds the names its submodules bind once they load.
pub(super) fn import_hazards(checker: &Checker, stmt: &Stmt, sites: &[Site]) -> Vec<OrderHazard> {
    let (true, Some(_)) = (checker.is_init_module(), checker.module_path()) else {
        return Vec::new();
    };
    let scan = order_scan(checker);
    let mut hazards = shadowed(checker, stmt, sites, &scan.own);
    hazards.extend(implicit(checker, scan, stmt, sites, &scan.own));
    hazards.extend(collided(stmt, sites, &scan.own));
    reported(checker, &scan.own, hazards)
}

fn reported(checker: &Checker, own: &str, mut hazards: Vec<OrderHazard>) -> Vec<OrderHazard> {
    hazards.retain(|hazard| {
        reports(checker, Rule::OrderDependentLazyImport, hazard.detector, hazard.subject.as_deref(), hazard.blamed(own))
    });
    hazards
}

// `from package import name` takes the package's attribute before it loads the submodule, so deferred past a later
// binding of the name, it gets that binding instead.
fn shadowed(checker: &Checker, stmt: &Stmt, sites: &[Site], package: &str) -> Vec<OrderHazard> {
    sites
        .iter()
        .filter_map(|site| {
            let member = site.member.filter(|_| site.module == package)?;
            let later = checker.semantic().module_values(member).find(|binding| binding.start() > stmt.end())?;
            Some(OrderHazard {
                at: Some(later.start()),
                detector: LazyDetector::ShadowedSubmodule,
                subject: Some(format!("{package}.{member}")),
                finding: Finding::Shadows { member: member.to_owned() },
            })
        })
        .collect()
}

// Loading a submodule binds its name in the package, which the package's own code can use without binding it; while
// the import that loads it waits, the name stays unbound.
fn implicit(checker: &Checker, scan: &OrderScan, stmt: &Stmt, sites: &[Site], package: &str) -> Vec<OrderHazard> {
    let prefix = format!("{package}.");
    let semantic = checker.semantic();
    sites
        .iter()
        .flat_map(|site| &site.modules)
        .filter_map(|module| module.strip_prefix(&prefix).map(top_level))
        .unique()
        .filter(|name| {
            semantic.module_values(name).next().is_none() && !loads_eagerly(checker, stmt, &format!("{prefix}{name}"))
        })
        .filter_map(|name| {
            let used = scan.uses.get(name)?;
            let submodule = format!("{prefix}{name}");
            Some(OrderHazard {
                at: Some(used.at),
                detector: LazyDetector::ImplicitSubmodule,
                subject: Some(submodule.clone()),
                finding: Finding::UsesSubmoduleName { name: name.to_owned(), submodule, deleted: used.deleted },
            })
        })
        .collect()
}

// Loading a submodule sets its name on the package. An eager `from .fence import fence` binds the function after that,
// but a deferred one leaves the name to whichever comes last, so once any module loads `fence` first, the package's
// `fence` is the module.
fn collided(stmt: &Stmt, sites: &[Site], package: &str) -> Vec<OrderHazard> {
    let Stmt::ImportFrom(ast::StmtImportFrom { names, .. }) = stmt else {
        return Vec::new();
    };
    sites
        .iter()
        .filter_map(|site| {
            let alias = names.iter().find(|alias| alias.name.range() == site.range).expect("a name of the statement");
            let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
            let submodule = format!("{package}.{bound}");
            (site.module == submodule).then(|| OrderHazard {
                at: None,
                detector: LazyDetector::SubmoduleNameCollision,
                finding: Finding::BindsSubmoduleName { bound: bound.to_owned(), submodule: submodule.clone() },
                subject: Some(submodule),
            })
        })
        .collect()
}

fn loads_eagerly(checker: &Checker, stmt: &Stmt, module: &str) -> bool {
    let deferred = deferred_imports(checker);
    module_imports(checker.body())
        .iter()
        .filter(|import| {
            !import.dead
                && !std::ptr::eq(import.stmt, stmt)
                && !deferred.iter().any(|deferred| std::ptr::eq(deferred.stmt, import.stmt))
        })
        .flat_map(|import| sites(import.stmt, checker.module_path()))
        .any(|site| site.modules.iter().any(|loaded| loaded == module))
}

#[derive(Clone)]
pub(super) struct OrderHazard {
    // Where the module's code does it, for what it does rather than what it lacks.
    pub(super) at: Option<TextSize>,
    pub(super) detector: LazyDetector,
    pub(super) subject: Option<String>,
    pub(super) finding: Finding,
}

impl OrderHazard {
    // The module a filter entry's module glob matches: the imported module the hazard names for a failure and the
    // package structure, which the import itself decides, and otherwise `own`, whose code does what the import changes.
    pub(super) fn blamed<'h>(&'h self, own: &'h str) -> &'h str {
        match self.detector {
            LazyDetector::DeferredImportError
            | LazyDetector::ShadowedSubmodule
            | LazyDetector::ImplicitSubmodule
            | LazyDetector::SubmoduleNameCollision => self.subject.as_deref().expect("the hazard names the module"),
            _ => own,
        }
    }
}

// What the module's code does that a deferred import changes, or what the import itself changes; the rule words it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Finding {
    // A file imports `module` in a `try` that catches `ImportError`, which the lazy import then raises at first use.
    GuardedElsewhere { path: PathBuf, line: u32, module: String },
    // A file imports `module`, the importing one, in such a `try`, which the lazy import no longer raises in.
    GuardedByImporter { path: PathBuf, line: u32, module: String },
    // A later binding of `member`, which a deferred `from package import member` gets in place of the submodule.
    Shadows { member: String },
    // A read or delete of `name`, which only loading `submodule` binds.
    UsesSubmoduleName { name: String, submodule: String, deleted: bool },
    // `from package import name` binds `bound`, which loading `submodule` replaces with the module.
    BindsSubmoduleName { bound: String, submodule: String },
    // `sys.modules` beyond a literal key.
    SysModules,
    // A literal key of `sys.modules`.
    SysModulesKey { name: String, access: KeyAccess },
    // A call of `exec` or `eval`, on code that reads only names the concerned imports bind unless `any`.
    RunsCode { builtin: String, any: bool },
    // A `__subclasses__()` call on the class `shown`, which any import may extend when `any`.
    WalksSubclasses { shown: String, any: bool },
    // A `__del__` of the class at `path`, which reads only names the concerned imports bind unless `any`.
    Finalizer { path: String, any: bool },
    Chroot { function: String },
    // A store to, or with `deleted` a delete of, the import hook.
    ImportHook { deleted: bool },
    Namespace { construct: Namespace, read: NamespaceRead },
}

// How the code reaches the module's namespace.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Namespace {
    // `globals()`, or `locals()` or `vars()` at module level, by the builtin's name.
    Call(String),
    VarsOfModule,
    ModuleDict,
    // A frame's `f_globals` or a function's `__globals__`, by the expression's text.
    Globals(String),
}

// What of the namespace the code reads: names the concerned imports bind, a computed key, or all of it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NamespaceRead {
    Named,
    Computed,
    Whole,
}

// Which of the module's deferred imports a hazard concerns.
enum Concerns {
    Every,
    // Those that bind one of the names.
    Names(Vec<String>),
    // Those that load one of the modules.
    Modules(Vec<String>),
}

impl Concerns {
    fn singles_out(&self, bound: &[&str], sites: &[Site]) -> bool {
        match self {
            Self::Every => false,
            Self::Names(names) => names.iter().any(|name| bound.contains(&name.as_str())),
            Self::Modules(modules) => {
                sites.iter().flat_map(|site| &site.modules).any(|module| modules.contains(module))
            }
        }
    }
}

// What the module's code, in any scope, does that a deferred import of its own changes, and the names it reads or
// deletes, found once for every import of the file, with the module's name and what of it concerns every import.
pub(super) struct OrderScan<'a> {
    pub(super) own: String,
    hazards: Vec<(OrderHazard, Concerns)>,
    pub(super) module_wide: Vec<OrderHazard>,
    uses: FxHashMap<&'a str, Use>,
}

#[derive(Clone, Copy)]
struct Use {
    at: TextSize,
    deleted: bool,
}

impl<'a> OrderScan<'a> {
    fn of(checker: &Checker<'a>) -> Self {
        let own = module_name(checker.module_path(), Path::new(checker.file_name()));
        let mut walk = OrderWalk {
            checker,
            own: &own,
            scopes: Vec::new(),
            catching_key_error: 0,
            hazards: Vec::new(),
            keys: Vec::new(),
            probed: FxHashSet::default(),
            uses: FxHashMap::default(),
            namespaces: FxHashMap::default(),
            keyed_modules: FxHashSet::default(),
            loops: FxHashMap::default(),
        };
        walk.visit_body(checker.body());
        let OrderWalk { mut hazards, keys, probed, uses, .. } = walk;
        // The module, its packages and the interpreter's own modules have loaded before it runs, and a key the module
        // tests for first may be missing anyway.
        let loaded = |key: &ModuleKey| {
            matches!(key.name, "__main__" | "builtins" | "sys")
                || key.access == KeyAccess::Read && probed.contains(key.name)
                || checker.module_path().is_some() && module_and_packages(&own).contains(&key.name)
        };
        hazards.extend(keys.into_iter().filter(|key| !loaded(key)).map(ModuleKey::hazard));
        hazards.sort_by_key(|(hazard, _)| hazard.at);
        let every = hazards.iter().filter(|(_, concerns)| matches!(concerns, Concerns::Every));
        let module_wide = reported(checker, &own, every.map(|(hazard, _)| hazard.clone()).collect());
        Self { own, hazards, module_wide, uses }
    }
}

fn bound_names(stmt: &Stmt) -> Vec<&str> {
    if let Stmt::ImportFrom(ast::StmtImportFrom { names, .. }) = stmt {
        return names.iter().map(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str()).collect();
    }
    stmt.as_import_stmt().into_iter().flat_map(|import| import.names.iter().map(alias_root_binding)).collect()
}

fn sys_modules(at: TextSize) -> (OrderHazard, Concerns) {
    let finding = Finding::SysModules;
    (OrderHazard { at: Some(at), detector: LazyDetector::SysModulesAccess, subject: None, finding }, Concerns::Every)
}

// A literal key the module uses in `sys.modules`, which concerns the imports that load that module.
struct ModuleKey<'a> {
    at: TextSize,
    name: &'a str,
    access: KeyAccess,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum KeyAccess {
    Read,
    Probe,
    Write,
}

impl ModuleKey<'_> {
    fn hazard(self) -> (OrderHazard, Concerns) {
        let Self { at, name, access } = self;
        let finding = Finding::SysModulesKey { name: name.to_owned(), access };
        let hazard = OrderHazard { at: Some(at), detector: LazyDetector::SysModulesAccess, subject: None, finding };
        (hazard, Concerns::Modules(vec![name.to_owned()]))
    }
}

#[derive(Clone, Copy)]
enum Scope<'a> {
    Class(&'a ast::StmtClassDef),
    // A function or lambda, with the receiver it names when a method of a module-level class.
    Function(Option<&'a str>),
}

// How the code uses a namespace call's result.
enum Keys<'a> {
    // Dropped, or read only for its keys.
    Settled,
    Named(Vec<&'a str>),
    Computed,
}

struct OrderWalk<'c, 'a> {
    checker: &'c Checker<'a>,
    own: &'c str,
    scopes: Vec<Scope<'a>>,
    catching_key_error: usize,
    hazards: Vec<(OrderHazard, Concerns)>,
    keys: Vec<ModuleKey<'a>>,
    probed: FxHashSet<&'a str>,
    uses: FxHashMap<&'a str, Use>,
    // How the code uses each namespace call, by where it stands; one missing is used as a whole.
    namespaces: FxHashMap<TextSize, Keys<'a>>,
    // Where a `sys.modules` method takes a literal key, which the call reports.
    keyed_modules: FxHashSet<TextSize>,
    // The loop variables that iterate a literal sequence of strings.
    loops: FxHashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Visitor<'a> for OrderWalk<'_, 'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                let class = match self.scopes.last() {
                    Some(Scope::Class(class)) => Some(*class),
                    _ => None,
                };
                // The interpreter runs a finalizer whenever it collects the object, as late as its shutdown.
                if let Some(class) = class.filter(|_| function.name.as_str() == FINALIZER) {
                    self.finalizer(class, function);
                }
                let receiver = class.filter(|_| self.scopes.len() == 1).and_then(|_| receiver(function));
                self.scopes.push(Scope::Function(receiver));
                visitor::walk_stmt(self, stmt);
                self.scopes.pop();
            }
            Stmt::ClassDef(class) => {
                self.scopes.push(Scope::Class(class));
                visitor::walk_stmt(self, stmt);
                self.scopes.pop();
            }
            Stmt::Expr(ast::StmtExpr { value, .. }) => {
                self.settle(value);
                visitor::walk_stmt(self, stmt);
            }
            Stmt::For(ast::StmtFor { target, iter, .. }) => {
                self.settle(iter);
                let bound = literal_loop(target, iter).into_iter().collect();
                self.looping(bound, |walk| visitor::walk_stmt(walk, stmt));
            }
            Stmt::Try(ast::StmtTry { body, handlers, orelse, finalbody, .. }) => {
                let catches = usize::from(handlers.iter().any(catches_key_error));
                self.catching_key_error += catches;
                self.visit_body(body);
                self.catching_key_error -= catches;
                for handler in handlers {
                    self.visit_except_handler(handler);
                }
                self.visit_body(orelse);
                self.visit_body(finalbody);
            }
            _ => visitor::walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(name) => self.name(expr, name),
            Expr::Call(call) => self.call(call),
            Expr::Attribute(attribute) => self.attribute(expr, attribute),
            Expr::Subscript(subscript) if self.is_sys_modules(&subscript.value) => self.subscript(subscript),
            Expr::Subscript(ast::ExprSubscript { value, slice, .. }) => self.keyed(value, Some(slice)),
            Expr::Compare(ast::ExprCompare { ops, operands, .. }) => {
                if let ([CmpOp::In | CmpOp::NotIn], [key, container]) = (&ops[..], &operands[..]) {
                    if let Expr::StringLiteral(key) = key
                        && self.is_sys_modules(container)
                    {
                        let name = key.value.to_str();
                        self.probed.insert(name);
                        self.keys.push(ModuleKey { at: expr.start(), name, access: KeyAccess::Probe });
                    }
                    self.settle(container);
                }
            }
            Expr::Starred(ast::ExprStarred { value, .. }) => self.settle(value),
            _ => {}
        }
        match expr {
            Expr::Lambda(_) => {
                self.scopes.push(Scope::Function(None));
                visitor::walk_expr(self, expr);
                self.scopes.pop();
            }
            Expr::ListComp(ast::ExprListComp { generators, .. })
            | Expr::SetComp(ast::ExprSetComp { generators, .. })
            | Expr::Generator(ast::ExprGenerator { generators, .. }) => self.comprehension(expr, generators),
            Expr::DictComp(ast::ExprDictComp { generators, .. }) => self.comprehension(expr, generators),
            _ => visitor::walk_expr(self, expr),
        }
    }

    fn visit_comprehension(&mut self, comprehension: &'a ast::Comprehension) {
        self.settle(&comprehension.iter);
        visitor::walk_comprehension(self, comprehension);
    }
}

impl<'a> OrderWalk<'_, 'a> {
    fn hazard(
        &mut self,
        at: TextSize,
        detector: LazyDetector,
        subject: Option<String>,
        finding: Finding,
        concerns: Concerns,
    ) {
        self.hazards.push((OrderHazard { at: Some(at), detector, subject, finding }, concerns));
    }

    fn looping(&mut self, bound: Vec<(&'a str, Vec<&'a str>)>, walk: impl FnOnce(&mut Self)) {
        let names: Vec<&str> = bound.iter().map(|(name, _)| *name).collect();
        self.loops.extend(bound);
        walk(self);
        for name in names {
            self.loops.remove(name);
        }
    }

    fn comprehension(&mut self, expr: &'a Expr, generators: &'a [ast::Comprehension]) {
        let bound = generators.iter().filter_map(|loop_| literal_loop(&loop_.target, &loop_.iter)).collect();
        self.looping(bound, |walk| visitor::walk_expr(walk, expr));
    }

    fn name(&mut self, expr: &Expr, name: &'a ast::ExprName) {
        let id = name.id.as_str();
        match name.ctx {
            ExprContext::Load => {
                self.uses.entry(id).or_insert(Use { at: name.start(), deleted: false });
                if id == "chroot" {
                    self.chroot(expr);
                }
            }
            ExprContext::Del => {
                self.uses.entry(id).or_insert(Use { at: name.start(), deleted: true });
            }
            ExprContext::Store | ExprContext::Invalid => {}
        }
    }

    fn call(&mut self, call: &'a ast::ExprCall) {
        let semantic = self.checker.semantic();
        let ast::ExprCall { func, arguments, .. } = call;
        match func.as_ref() {
            Expr::Name(name)
                if (CODE_RUNNERS.contains(&name.id.as_str())
                    || matches!(name.id.as_str(), "globals" | "locals" | "vars" | "setattr" | "delattr"))
                    && semantic.is_builtin(func, name.id.as_str()) =>
            {
                self.builtin_call(call, name.id.as_str());
            }
            _ if let Some(class) = walked_by(semantic, func) => self.subclasses(call, class),
            Expr::Attribute(ast::ExprAttribute { value, attr, .. })
                if KEYED_METHODS.contains(&attr.as_str()) && self.is_sys_modules(value) =>
            {
                let access =
                    if matches!(attr.as_str(), "__getitem__" | "get") { KeyAccess::Read } else { KeyAccess::Write };
                match arguments.args.first() {
                    Some(key) if is_own_entry(key) => {
                        self.keyed_modules.insert(func.start());
                    }
                    Some(Expr::StringLiteral(key)) => {
                        self.keyed_modules.insert(func.start());
                        self.keys.push(ModuleKey { at: call.start(), name: key.value.to_str(), access });
                    }
                    _ => {}
                }
            }
            Expr::Attribute(ast::ExprAttribute { value, attr, .. }) if KEYED_METHODS.contains(&attr.as_str()) => {
                self.keyed(value, arguments.args.first());
            }
            Expr::Attribute(ast::ExprAttribute { value, attr, .. }) if attr.as_str() == "keys" => self.settle(value),
            // These builtins, given a `dict`, read only its keys.
            Expr::Name(name)
                if matches!(name.id.as_str(), "frozenset" | "iter" | "len" | "list" | "set" | "sorted" | "tuple")
                    && semantic.is_builtin(func, name.id.as_str()) =>
            {
                if let [namespace] = &arguments.args[..] {
                    self.settle(namespace);
                }
            }
            _ if self.is_globals(func) => self.namespace(call.start(), Namespace::Call("globals".to_owned())),
            _ => {}
        }
        let passed = arguments.args.iter().chain(arguments.keywords.iter().map(|keyword| &keyword.value));
        if let Some(modules) = passed.into_iter().find(|argument| self.is_sys_modules(argument)) {
            self.hazards.push(sys_modules(modules.start()));
        }
    }

    fn builtin_call(&mut self, call: &ast::ExprCall, builtin: &str) {
        let arguments = &call.arguments;
        match builtin {
            _ if CODE_RUNNERS.contains(&builtin) => {
                let reads = match arguments.args.first() {
                    None => return,
                    Some(Expr::StringLiteral(source)) => code_reads(source.value.to_str()),
                    Some(_) => None,
                };
                let builtin = builtin.to_owned();
                let (finding, concerns) = match reads {
                    Some(names) => (Finding::RunsCode { builtin, any: false }, Concerns::Names(names)),
                    None => (Finding::RunsCode { builtin, any: true }, Concerns::Every),
                };
                self.hazard(call.start(), LazyDetector::ExecCall, None, finding, concerns);
            }
            // Outside a function or class body, `locals()` and `vars()` are the module's namespace too.
            "locals" | "vars" if self.scopes.is_empty() && arguments.is_empty() => {
                self.namespace(call.start(), Namespace::Call(builtin.to_owned()));
            }
            "globals" => self.namespace(call.start(), Namespace::Call(builtin.to_owned())),
            "vars" if matches!(&arguments.args[..], [module] if self.is_own_module(module)) => {
                self.namespace(call.start(), Namespace::VarsOfModule);
            }
            "setattr" | "delattr"
                if matches!(&arguments.args[..], [module, Expr::StringLiteral(attribute), ..]
                if self.checker.semantic().qualified_name(module).is_some_and(|module| {
                    format!("{module}.{}", attribute.value.to_str()) == IMPORT_HOOK
                })) =>
            {
                self.import_hook(call.start(), builtin == "delattr");
            }
            _ => {}
        }
    }

    // `__subclasses__()` lists the subclasses defined so far, so it misses those of a module a deferred import has yet
    // to load.
    fn subclasses(&mut self, call: &ast::ExprCall, value: &Expr) {
        let class = self.walked_class(value);
        let shown = class.clone().unwrap_or_else(|| self.checker.text(value).to_owned());
        let modules = class.as_deref().and_then(|class| self.checker.project().subclass_modules(class));
        let (finding, concerns) = match modules {
            Some(modules) => (Finding::WalksSubclasses { shown, any: false }, Concerns::Modules(modules.to_vec())),
            None => (Finding::WalksSubclasses { shown, any: true }, Concerns::Every),
        };
        self.hazard(call.start(), LazyDetector::SubclassesAccess, class, finding, concerns);
    }

    // The dotted class `value` names, as the project index records the classes a module walks.
    fn walked_class(&self, value: &Expr) -> Option<String> {
        if let Expr::Name(name) = value {
            let id = name.id.as_str();
            if let [Scope::Class(class), Scope::Function(Some(receiver)), ..] = &self.scopes[..]
                && *receiver == id
            {
                return Some(format!("{}.{}", self.own, class.name));
            }
            if self.checker.module_classes().contains_key(id) {
                return Some(format!("{}.{id}", self.own));
            }
        }
        self.checker.semantic().qualified_name(value).map(|name| name.to_string())
    }

    fn finalizer(&mut self, class: &'a ast::StmtClassDef, function: &'a ast::StmtFunctionDef) {
        let path = self
            .scopes
            .iter()
            .filter_map(|scope| match scope {
                Scope::Class(class) => Some(class.name.as_str()),
                Scope::Function(_) => None,
            })
            .join(".");
        let subject = Some(format!("{}.{path}", self.own));
        let (finding, concerns) = match finalizer_reads(self.checker, class, function) {
            Some(names) => (Finding::Finalizer { path, any: false }, Concerns::Names(names)),
            None => (Finding::Finalizer { path, any: true }, Concerns::Every),
        };
        self.hazard(function.name.start(), LazyDetector::CustomFinalizer, subject, finding, concerns);
    }

    fn attribute(&mut self, expr: &Expr, attribute: &'a ast::ExprAttribute) {
        let ast::ExprAttribute { value, attr, ctx, .. } = attribute;
        match attr.as_str() {
            "chroot" if ctx.is_load() => self.chroot(expr),
            "__import__"
                if !ctx.is_load()
                    && self
                        .checker
                        .semantic()
                        .qualified_name(expr)
                        .is_some_and(|name| name.to_string() == IMPORT_HOOK) =>
            {
                self.import_hook(attribute.start(), ctx.is_del());
            }
            "__dict__" if self.is_own_module(value) => self.namespace(attribute.start(), Namespace::ModuleDict),
            "f_globals" | "__globals__" if self.is_globals_attribute(attribute) => {
                self.namespace(attribute.start(), Namespace::Globals(self.checker.text(expr).to_owned()));
            }
            _ if self.is_sys_modules(value) && !self.keyed_modules.contains(&attribute.start()) => {
                self.hazards.push(sys_modules(attribute.start()));
            }
            _ => {}
        }
    }

    fn subscript(&mut self, subscript: &'a ast::ExprSubscript) {
        let access = if subscript.ctx.is_load() { KeyAccess::Read } else { KeyAccess::Write };
        match subscript.slice.as_ref() {
            slice if is_own_entry(slice) => {}
            // A read the module expects to fail is no different when the module is missing.
            Expr::StringLiteral(_) if access == KeyAccess::Read && self.catching_key_error > 0 => {}
            Expr::StringLiteral(key) => {
                self.keys.push(ModuleKey { at: subscript.start(), name: key.value.to_str(), access });
            }
            _ => self.hazards.push(sys_modules(subscript.start())),
        }
    }

    // A deferred import runs once the process has changed its root, which can leave the module out of reach.
    fn chroot(&mut self, expr: &Expr) {
        let name = self.checker.semantic().qualified_name(expr).map(|name| name.to_string());
        if let Some(function) = name.filter(|name| CHROOTS.contains(&name.as_str())) {
            self.hazard(expr.start(), LazyDetector::ChrootCall, None, Finding::Chroot { function }, Concerns::Every);
        }
    }

    fn import_hook(&mut self, at: TextSize, deleted: bool) {
        let finding = Finding::ImportHook { deleted };
        self.hazard(at, LazyDetector::BuiltinsImportOverride, None, finding, Concerns::Every);
    }

    fn keyed(&mut self, container: &Expr, key: Option<&'a Expr>) {
        if !self.is_namespace(container) {
            return;
        }
        let keys = match key {
            Some(Expr::StringLiteral(key)) => Keys::Named(vec![key.value.to_str()]),
            Some(Expr::Name(name)) if let Some(keys) = self.loops.get(name.id.as_str()) => Keys::Named(keys.clone()),
            _ => Keys::Computed,
        };
        self.namespaces.insert(container.start(), keys);
    }

    // A lazy import binds its name at once, so a namespace dropped or read only for its keys reads the same either way.
    fn settle(&mut self, container: &Expr) {
        if self.is_namespace(container) {
            self.namespaces.insert(container.start(), Keys::Settled);
        }
    }

    fn is_namespace(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Call(ast::ExprCall { func, .. }) => {
                self.is_globals(func)
                    || matches!(func.as_ref(), Expr::Name(name)
                        if matches!(name.id.as_str(), "locals" | "vars")
                            && self.checker.semantic().is_builtin(func, name.id.as_str()))
            }
            Expr::Attribute(attribute) => self.is_globals_attribute(attribute),
            _ => false,
        }
    }

    // `globals` by any spelling: the builtin, `builtins.globals`, an import of it under another name, or a name bound
    // to one of these.
    fn is_globals(&self, func: &Expr) -> bool {
        let semantic = self.checker.semantic();
        let is_globals =
            |expr: &Expr| semantic.is_builtin(expr, "globals") || semantic.resolves_to(expr, &["builtins", "globals"]);
        is_globals(func)
            || func.as_name_expr().and_then(|name| semantic.only_binding_value(name)).is_some_and(is_globals)
    }

    // The module's namespace as the frame running its code holds it, or a function the module defines.
    fn is_globals_attribute(&self, attribute: &ast::ExprAttribute) -> bool {
        let semantic = self.checker.semantic();
        match (attribute.attr.as_str(), attribute.value.as_ref()) {
            ("f_globals", Expr::Call(ast::ExprCall { func, arguments, .. })) => {
                // A deeper frame runs the code of whichever module called.
                let current = arguments.keywords.is_empty()
                    && match &arguments.args[..] {
                        [] => true,
                        [Expr::NumberLiteral(ast::ExprNumberLiteral { value: ast::Number::Int(depth), .. })] => {
                            *depth == ast::Int::ZERO
                        }
                        _ => false,
                    };
                current
                    && (semantic.resolves_to(func, &["sys", "_getframe"])
                        || semantic.resolves_to(func, &["inspect", "currentframe"]))
            }
            ("__globals__", Expr::Name(name)) => semantic.function_of(name).is_some(),
            _ => false,
        }
    }

    fn namespace(&mut self, at: TextSize, construct: Namespace) {
        let (read, concerns) = match self.namespaces.get(&at) {
            Some(Keys::Settled) => return,
            Some(Keys::Named(names)) => {
                (NamespaceRead::Named, Concerns::Names(names.iter().map(|name| (*name).to_owned()).collect()))
            }
            Some(Keys::Computed) => (NamespaceRead::Computed, Concerns::Every),
            None => (NamespaceRead::Whole, Concerns::Every),
        };
        let finding = Finding::Namespace { construct, read };
        self.hazard(at, LazyDetector::NamespaceDictAccess, None, finding, concerns);
    }

    fn is_sys_modules(&self, expr: &Expr) -> bool {
        let named = match expr {
            Expr::Attribute(attribute) => attribute.attr.as_str() == "modules",
            Expr::Name(name) => name.id.as_str() == "modules",
            _ => false,
        };
        named && self.checker.semantic().qualified_name(expr).is_some_and(|name| name.to_string() == SYS_MODULES)
    }

    fn is_own_module(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Subscript(ast::ExprSubscript { value, slice, .. })
            if is_own_entry(slice) && self.is_sys_modules(value))
    }
}

// The class whose `__subclasses__` a call runs: `cls.__subclasses__()`, `getattr(cls, "__subclasses__")()`, or a call
// of a name bound to either of these.
fn walked_by<'e>(semantic: &'e Semantic, func: &'e Expr) -> Option<&'e Expr> {
    let func = match func {
        Expr::Name(name) => semantic.only_binding_value(name)?,
        other => other,
    };
    subclasses_receiver(func, |callee| semantic.is_builtin(callee, "getattr"))
}

// The variable of `for name in ("a", "b")`, with the strings it takes.
fn literal_loop<'a>(target: &'a Expr, iter: &'a Expr) -> Option<(&'a str, Vec<&'a str>)> {
    let name = target.as_name_expr()?;
    let (Expr::List(ast::ExprList { elts: elements, .. })
    | Expr::Tuple(ast::ExprTuple { elts: elements, .. })
    | Expr::Set(ast::ExprSet { elts: elements, .. })) = iter
    else {
        return None;
    };
    let keys: Option<Vec<&str>> =
        elements.iter().map(|element| Some(element.as_string_literal_expr()?.value.to_str())).collect();
    Some((name.id.as_str(), keys?))
}

// The names code that `exec` or `eval` runs reads, unless it runs more such code or reaches the namespace itself. Code
// that does not parse raises before it reads anything.
fn code_reads(source: &str) -> Option<Vec<String>> {
    let Ok(parsed) = parse_module(source) else {
        return Some(Vec::new());
    };
    let mut reads = CodeReads { names: Vec::new(), dynamic: false };
    reads.visit_body(&parsed.syntax().body);
    (!reads.dynamic).then_some(reads.names)
}

struct CodeReads {
    names: Vec<String>,
    dynamic: bool,
}

impl Visitor<'_> for CodeReads {
    fn visit_expr(&mut self, expr: &Expr) {
        if let Expr::Name(name) = expr
            && name.ctx.is_load()
        {
            // These builtins run code, or reach the namespace, beyond what the code that calls them shows.
            self.dynamic |= matches!(name.id.as_str(), "eval" | "exec" | "globals" | "locals" | "vars");
            self.names.push(name.id.to_string());
        }
        visitor::walk_expr(self, expr);
    }
}

// The names a finalizer reads, through the module's own functions and the methods of the class and its bases in the
// module it calls; none when it calls something else of the module, whose code might read any name.
fn finalizer_reads<'a>(
    checker: &Checker<'a>,
    class: &'a ast::StmtClassDef,
    finalizer: &'a ast::StmtFunctionDef,
) -> Option<Vec<String>> {
    let defined = |body: &'a [Stmt]| {
        body.iter().filter_map(Stmt::as_function_def_stmt).map(|function| (function.name.as_str(), function))
    };
    // A method a base of another module defines is code of that module, which reads none of this module's names.
    let mut methods: FxHashMap<&'a str, &'a ast::StmtFunctionDef> = FxHashMap::default();
    let mut lineage = vec![class];
    let mut inherits = false;
    let mut index = 0;
    while let Some(&current) = lineage.get(index) {
        index += 1;
        for (name, method) in defined(&current.body) {
            methods.entry(name).or_insert(method);
        }
        for base in current.bases() {
            let name = base.as_name_expr().map(|name| name.id.as_str());
            match name.and_then(|name| checker.module_classes().get(name)) {
                Some(&base) if !lineage.iter().any(|seen| std::ptr::eq(*seen, base)) => lineage.push(base),
                Some(_) => {}
                None => inherits |= name != Some("object"),
            }
        }
    }
    let mut follow = Follow {
        checker,
        methods,
        inherits,
        functions: defined(checker.body()).collect(),
        receiver: None,
        parameters: FxHashMap::default(),
        pending: vec![finalizer],
        names: FxHashSet::default(),
        unknown: false,
    };
    let mut seen = FxHashSet::default();
    while let Some(function) = follow.pending.pop() {
        if seen.insert(function.start()) {
            let is_method =
                follow.methods.get(function.name.as_str()).is_some_and(|method| std::ptr::eq(*method, function));
            follow.receiver = if is_method { receiver(function) } else { None };
            follow.parameters =
                function.parameters.iter().map(|parameter| fixed_default(function, parameter)).collect();
            follow.visit_body(&function.body);
        }
    }
    (!follow.unknown).then(|| follow.names.into_iter().sorted().collect())
}

// A parameter with the default the function calls it by, when the body never rebinds it: `_getpid=os.getpid` binds
// the callable as the class is created, so calling it reads no name of the module at finalization.
fn fixed_default<'a>(
    function: &'a ast::StmtFunctionDef,
    parameter: ast::AnyParameterRef<'a>,
) -> (&'a str, Option<&'a Expr>) {
    let name = parameter.name().as_str();
    let rebound = any_over_body(&function.body, |expr| {
        expr.as_name_expr().is_some_and(|bound| !bound.ctx.is_load() && bound.id.as_str() == name)
    });
    (name, parameter.default().filter(|_| !rebound))
}

struct Follow<'c, 'a> {
    checker: &'c Checker<'a>,
    methods: FxHashMap<&'a str, &'a ast::StmtFunctionDef>,
    // Whether a base of another module may define a method the class's own lineage here does not.
    inherits: bool,
    functions: FxHashMap<&'a str, &'a ast::StmtFunctionDef>,
    receiver: Option<&'a str>,
    parameters: FxHashMap<&'a str, Option<&'a Expr>>,
    pending: Vec<&'a ast::StmtFunctionDef>,
    names: FxHashSet<String>,
    unknown: bool,
}

impl<'a> Follow<'_, 'a> {
    fn call(&mut self, callee: &'a Expr) {
        match callee {
            Expr::Name(name) => {
                if let Some(function) = self.functions.get(name.id.as_str()) {
                    self.pending.push(function);
                } else {
                    // Builtins and imported callables are code of other modules, which reads none of this module's
                    // names.
                    let semantic = self.checker.semantic();
                    self.unknown |= self.checker.module_classes().contains_key(name.id.as_str())
                        || (semantic.qualified_name(callee).is_none() && !semantic.reads_from_import(name));
                }
            }
            Expr::Attribute(ast::ExprAttribute { value, attr, .. })
                if value.as_name_expr().is_some_and(|name| Some(name.id.as_str()) == self.receiver) =>
            {
                // Not inherited, the attribute is one the instance holds, which may be any callable.
                match self.methods.get(attr.as_str()) {
                    Some(method) => self.pending.push(method),
                    None => self.unknown |= !self.inherits,
                }
            }
            _ => {}
        }
    }
}

impl<'a> Visitor<'a> for Follow<'_, 'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(name) if name.ctx.is_load() && !self.parameters.contains_key(name.id.as_str()) => {
                self.names.insert(name.id.to_string());
            }
            Expr::Call(ast::ExprCall { func, .. }) => match func.as_name_expr().map(|name| name.id.as_str()) {
                Some(name) if let Some(default) = self.parameters.get(name) => match *default {
                    Some(default) => self.call(default),
                    None => self.unknown = true,
                },
                _ => self.call(func),
            },
            _ => {}
        }
        visitor::walk_expr(self, expr);
    }
}

fn catches_key_error(handler: &ast::ExceptHandler) -> bool {
    extract_handled_exceptions(std::slice::from_ref(handler))
        .into_iter()
        .any(|caught| caught.as_name_expr().is_some_and(|name| name.id.as_str() == "KeyError"))
}
