use ruff_python_ast::{self as ast, Expr, ExprContext};

use crate::syntax::{holds_literals, last_segment};

use super::rebinding::FILLING_METHODS;
use super::visitor::FactVisitor;

// The value `setattr(module, "name", value)`, `monkeypatch.setattr("module.name", value)` or `mock.patch` stores;
// `None` when the call gives none, as `mock.patch` without `new` stores a mock.
fn written_value(arguments: &ast::Arguments) -> Option<&Expr> {
    let at = if matches!(arguments.args.first(), Some(Expr::StringLiteral(_))) { 1 } else { 2 };
    arguments.args.get(at).or_else(|| {
        ["new", "value"].into_iter().find_map(|name| arguments.find_keyword(name)).map(|keyword| &keyword.value)
    })
}

// The named object a store or method fills, as `other.HANDLERS` in `other.HANDLERS.setdefault("a", []).append(x)`.
fn filled_object(expr: &Expr) -> &Expr {
    match expr {
        Expr::Subscript(ast::ExprSubscript { value, .. }) => filled_object(value),
        Expr::Call(ast::ExprCall { func, .. }) if let Expr::Attribute(ast::ExprAttribute { value, .. }) = &**func => {
            filled_object(value)
        }
        _ => expr,
    }
}

impl FactVisitor<'_> {
    pub(super) fn named_names(&self, arguments: &ast::Arguments) -> Vec<(String, Vec<String>)> {
        match &*arguments.args {
            [target, Expr::StringLiteral(name), ..] => self
                .receivers(target)
                .into_iter()
                .map(|module| (module, vec![name.value.to_str().to_owned()]))
                .collect(),
            [target, Expr::Name(name), ..] => {
                let Some(strings) = self.loop_strings.get(name.id.as_str()) else {
                    return Vec::new();
                };
                self.receivers(target).into_iter().map(|module| (module, strings.clone())).collect()
            }
            _ => Vec::new(),
        }
    }

    fn receivers(&self, target: &Expr) -> Vec<String> {
        match target.as_name_expr().and_then(|name| self.loop_modules.get(name.id.as_str())) {
            Some(modules) => modules.clone(),
            None => self.qualified(target).into_iter().collect(),
        }
    }

    pub(super) fn record_module_writes(
        &mut self,
        func: &Expr,
        arguments: &ast::Arguments,
        named: Vec<(String, Vec<String>)>,
    ) {
        let rebinds = !written_value(arguments).is_some_and(holds_literals);
        for (module, names) in Self::module_writes(func, arguments, named) {
            self.write_module(module, names, rebinds);
        }
    }

    // A store into an item of another module's variable, or a method that adds to it, which may put any object in the
    // variable's object; the name keeps it, so only its contents change.
    pub(super) fn record_filling(&mut self, expr: &Expr) {
        // A key of `vars(module)` is the module's attribute, which a store sets as `setattr` does.
        if let Expr::Subscript(ast::ExprSubscript { value, slice, ctx: ExprContext::Store | ExprContext::Del, .. }) =
            expr
            && let Expr::Call(ast::ExprCall { func, arguments, .. }) = &**value
            && func.as_name_expr().is_some_and(|name| name.id.as_str() == "vars")
            && let [object] = &*arguments.args
            && let Some(module) = self.qualified(object)
        {
            match slice.as_string_literal_expr() {
                Some(key) => {
                    let rebinds = !self.stored.is_some_and(holds_literals);
                    self.write_module(module, vec![key.value.to_str().to_owned()], rebinds);
                }
                None => _ = self.computed_writes.insert(module),
            }
            return;
        }
        let (container, fills) = match expr {
            Expr::Subscript(ast::ExprSubscript { value, ctx: ExprContext::Store, .. }) => {
                (value, !self.stored.is_some_and(holds_literals))
            }
            Expr::Call(ast::ExprCall { func, arguments, .. })
                if let Expr::Attribute(ast::ExprAttribute { value, attr, .. }) = &**func
                    && FILLING_METHODS.contains(&attr.as_str()) =>
            {
                (value, !arguments.iter_source_order().all(|argument| holds_literals(argument.value())))
            }
            _ => return,
        };
        if fills
            && let Some(qualified) = self.qualified(filled_object(container))
            && let Some((module, name)) = qualified.rsplit_once('.')
        {
            self.module_fills.entry(module.to_owned()).or_default().insert(name.to_owned());
        }
    }

    // A write of the module's names, which `rebinds` when it stores anything but a literal of builtin values.
    pub(super) fn write_module(&mut self, module: String, names: Vec<String>, rebinds: bool) {
        if rebinds {
            self.module_rebinds.entry(module.clone()).or_default().extend(names.iter().cloned());
        }
        self.module_writes.entry(module).or_default().extend(names);
    }

    // Accept the builtin setattr, and an attribute named setattr regardless of how the monkeypatch object was bound.
    fn module_writes(
        func: &Expr,
        arguments: &ast::Arguments,
        named: Vec<(String, Vec<String>)>,
    ) -> Vec<(String, Vec<String>)> {
        let setattr = last_segment(func) == Some("setattr");
        match &*arguments.args {
            // Both mock.patch and monkeypatch.setattr accept a dotted path to the target attribute.
            [Expr::StringLiteral(path), ..] if setattr || last_segment(func) == Some("patch") => {
                let Some((module, name)) = path.value.to_str().rsplit_once('.') else {
                    return Vec::new();
                };
                vec![(module.to_owned(), vec![name.to_owned()])]
            }
            _ if setattr || Self::patch_object(func) => named,
            _ => Vec::new(),
        }
    }

    fn patch_object(func: &Expr) -> bool {
        matches!(func, Expr::Attribute(ast::ExprAttribute { attr, value, .. })
            if attr.as_str() == "object" && last_segment(value) == Some("patch"))
    }

    pub(super) fn computed_write(&mut self, func: &Expr, arguments: &ast::Arguments) {
        let module = match &*arguments.args {
            [target, name, ..]
                if named_attribute_call(func)
                    && !name.is_string_literal_expr()
                    && !name.as_name_expr().is_some_and(|name| self.loop_strings.contains_key(name.id.as_str())) =>
            {
                self.qualified(target)
            }
            [target, ..] if last_segment(func) == Some("patch") => {
                Self::computed_patch_module(target).map(str::to_owned)
            }
            _ => None,
        };
        self.computed_writes.extend(module);
    }

    // The literal prefix must identify a module before the interpolation.
    fn computed_patch_module(target: &Expr) -> Option<&str> {
        let Expr::FString(fstring) = target else {
            return None;
        };
        let mut elements = fstring.value.elements();
        let Some(ast::InterpolatedStringElement::Literal(literal)) = elements.next() else {
            return None;
        };
        if !matches!(elements.next(), Some(ast::InterpolatedStringElement::Interpolation(_))) {
            return None;
        }
        literal.value.rsplit_once('.').map(|(module, _)| module)
    }
}

pub(super) fn named_attribute_call(func: &Expr) -> bool {
    match last_segment(func) {
        Some("setattr" | "delattr") => true,
        Some("object") => FactVisitor::patch_object(func),
        _ => false,
    }
}
