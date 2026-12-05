use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

// Small numeric keys avoid repeatedly hashing file paths.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct FileId(u32);

// Ids stay valid for the whole run, since a fix round indexes the same files again.
#[derive(Clone, Default)]
pub struct FileIds {
    pub(super) ids: FxHashMap<PathBuf, FileId>,
    pub(super) paths: Vec<PathBuf>,
}

impl FileIds {
    // Paths arrive absolute, so a lookup hashes the path as it is.
    pub(super) fn get(&self, path: &Path) -> Option<FileId> {
        self.ids.get(path).copied()
    }

    pub(super) fn path(&self, id: FileId) -> &Path {
        &self.paths[id.0 as usize]
    }

    // The stub beside the file, as a compiled module's declarations sit in.
    pub(super) fn stub_of(&self, id: FileId) -> Option<FileId> {
        self.get(&self.path(id).with_extension("pyi"))
    }

    // Keep existing snapshots valid when interning a new path.
    pub(super) fn intern(files: &mut Arc<Self>, path: &Path) -> FileId {
        if let Some(id) = files.ids.get(path) {
            return *id;
        }
        let files = Arc::make_mut(files);
        let id = FileId(u32::try_from(files.paths.len()).expect("the run has fewer files than a FileId counts"));
        files.ids.insert(path.to_path_buf(), id);
        files.paths.push(path.to_path_buf());
        id
    }
}
