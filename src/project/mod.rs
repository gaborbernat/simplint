pub(crate) mod cache;
pub(crate) mod computed_reads;
pub(crate) mod constructors;
mod docs;
pub(crate) mod environment;
mod facts;
mod index;
pub(crate) mod installed;
pub(crate) mod receivers;

use std::path::Path;

pub use docs::{AutoclassContent, DocReferences};
pub(crate) use facts::{
    CHROOTS, CODE_RUNNERS, Deferral, FINALIZER, IMPORT_HOOK, ListedEntry, ListedModule, SYS_MODULES,
    changes_a_shared_row, doctest_code, is_own_entry, lazy_modules_value, listed_entries, may_name,
};
pub use facts::{Change, Effect, FileFacts, Parts, Signature};
pub use index::{
    CallCause, Cause, Doubt, Exposure, External, FileIndex, ImportResolver, IndexInputs, Project, SearchRoots,
    UncertainCall,
};

fn is_stub(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "pyi")
}

// A one-shot CLI process exits immediately after writing its output. Watch mode and library callers need the memory
// back.
#[derive(Clone, Copy)]
pub(crate) enum Ending {
    Exit,
    Drop,
}

impl Ending {
    pub(crate) fn end<T>(self, value: T) {
        match self {
            Self::Exit => std::mem::forget(value),
            Self::Drop => drop(value),
        }
    }
}
