use std::cell::OnceCell;

use ruff_text_size::TextRange;

use super::lazy_modules::Declaration;
use super::lazy_targets::DeferredImport;
use super::order_scan::OrderScan;

// What the lazy import rules each read of a file, worked out once for all of them.
#[derive(Default)]
pub(crate) struct LazyFacts<'a> {
    pub(super) declaration: OnceCell<Declaration<'a>>,
    pub(super) deferred: OnceCell<Vec<(TextRange, String)>>,
    pub(super) imports: OnceCell<Vec<DeferredImport<'a>>>,
    pub(super) order: OnceCell<OrderScan<'a>>,
}
