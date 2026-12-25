//! AST visitor extracting loop bounds, structural patterns, untyped heuristics,
//! unknown-bound markers, and call edges from production Rust functions.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeSet;

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Expr, ExprAsync, ExprAwait, ExprCall, ExprForLoop, ExprLit, ExprLoop, ExprMacro,
    ExprMethodCall, ExprRange, ExprWhile, ImplItemFn, ItemFn, ItemImpl, ItemMod, Lit, TraitItemFn,
    Type,
};

use super::annotation::{self, Annotation, Order};
use super::{Confidence, Finding};
use crate::crap_syn::skips_function;
use crate::hot_paths::{is_cfg, is_kani_proof};

const SORT_METHODS: &[&str] = &[
    "sort",
    "sort_unstable",
    "sort_by",
    "sort_by_key",
    "sort_by_cached_key",
    "sort_unstable_by",
    "sort_unstable_by_key",
];
const ALLOC_METHODS: &[&str] = &["collect", "clone", "to_owned", "to_string"];
const HEURISTIC_METHODS: &[&str] = &["contains", "position", "rposition", "find"];

/// Raw per-function AST facts before cross-function recursion resolution.
#[derive(Debug, Clone)]
pub(crate) struct RawFn {
    pub(crate) file: String,
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
    pub(crate) start_line: usize,
    pub(crate) time: Order,
    pub(crate) space: Order,
    pub(crate) findings: Vec<Finding>,
    pub(crate) unknown_reasons: BTreeSet<String>,
    pub(crate) annotation: Option<Annotation>,
    pub(crate) self_calls: usize,
    pub(crate) calls: BTreeSet<String>,
}

/// Parse one production source file and extract raw complexity facts.
///
/// # Errors
/// Returns `file:line: ...` on parse errors or malformed `// tops:complexity`.
pub(crate) fn scan_file(file: &str, module: &[String], source: &str) -> Result<Vec<RawFn>, String> {
    let syntax = syn::parse_file(source).map_err(|err| {
        let line = err.span().start().line;
        format!("{file}:{line}: parse error: {err}")
    })?;
    let lines: Vec<&str> = source.lines().collect();
    let mut visitor = FileVisitor {
        file,
        module: module.to_vec(),
        lines: &lines,
        owner: None,
        out: Vec::new(),
        error: None,
    };
    visitor.visit_file(&syntax);
    if let Some(err) = visitor.error {
        return Err(err);
    }
    Ok(visitor.out)
}

struct FileVisitor<'a> {
    file: &'a str,
    module: Vec<String>,
    lines: &'a [&'a str],
    owner: Option<String>,
    out: Vec<RawFn>,
    error: Option<String>,
}

impl FileVisitor<'_> {
    fn record_fn(&mut self, attrs: &[Attribute], sig: &syn::Signature, block: &syn::Block) {
        if self.error.is_some() || skips_function(attrs) {
            return;
        }
        let Some(annotation) = self.read_annotation(attrs, sig) else {
            return;
        };
        let short = sig.ident.to_string();
        let name = qualified_name(self.owner.as_deref(), &short);
        let mut body = BodyVisitor::new(self.file, &name, &short);
        body.inspect_sig(sig);
        body.visit_block(block);
        self.out
            .push(body.into_raw(&self.module, sig.fn_token.span.start().line, annotation));
    }

    fn read_annotation(
        &mut self,
        attrs: &[Attribute],
        sig: &syn::Signature,
    ) -> Option<Option<Annotation>> {
        match annotation::parse_preceding(self.file, self.lines, fn_anchor(attrs, sig)) {
            Ok(ann) => Some(ann),
            Err(err) => {
                self.error = Some(err);
                None
            }
        }
    }
}

impl<'ast> Visit<'ast> for FileVisitor<'_> {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if is_cfg(&node.attrs, "test") || is_cfg(&node.attrs, "kani") {
            return;
        }
        self.module.push(node.ident.to_string());
        visit::visit_item_mod(self, node);
        self.module.pop();
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        if is_cfg(&node.attrs, "test") || is_cfg(&node.attrs, "kani") {
            return;
        }
        let prev = self.owner.replace(impl_type_name(&node.self_ty));
        visit::visit_item_impl(self, node);
        self.owner = prev;
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if is_cfg(&node.attrs, "kani") || node.attrs.iter().any(is_kani_proof) {
            return;
        }
        self.record_fn(&node.attrs, &node.sig, &node.block);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        self.record_fn(&node.attrs, &node.sig, &node.block);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        if let Some(default) = &node.default {
            self.record_fn(&node.attrs, &node.sig, default);
        }
    }
}

fn fn_anchor(attrs: &[Attribute], sig: &syn::Signature) -> usize {
    attrs
        .first()
        .map_or_else(|| sig.fn_token.span.start().line, |a| a.span().start().line)
}

fn qualified_name(owner: Option<&str>, short: &str) -> String {
    match owner {
        Some(prefix) => format!("{prefix}::{short}"),
        None => short.to_string(),
    }
}

fn impl_type_name(ty: &Type) -> String {
    match ty {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .map_or_else(|| "Self".to_string(), |s| s.ident.to_string()),
        _ => "Self".to_string(),
    }
}

struct BodyVisitor<'a> {
    file: &'a str,
    full_name: &'a str,
    short_name: &'a str,
    loop_depth: usize,
    max_loop_depth: usize,
    time: Order,
    space: Order,
    findings: Vec<Finding>,
    unknown_reasons: BTreeSet<String>,
    self_calls: usize,
    calls: BTreeSet<String>,
}

impl<'a> BodyVisitor<'a> {
    fn new(file: &'a str, full_name: &'a str, short_name: &'a str) -> Self {
        Self {
            file,
            full_name,
            short_name,
            loop_depth: 0,
            max_loop_depth: 0,
            time: Order::Constant,
            space: Order::Constant,
            findings: Vec::new(),
            unknown_reasons: BTreeSet::new(),
            self_calls: 0,
            calls: BTreeSet::new(),
        }
    }

    fn inspect_sig(&mut self, sig: &syn::Signature) {
        if sig.asyncness.is_some() {
            self.unknown_reasons
                .insert("async-state-machine".to_string());
        }
        self.visit_signature(sig);
    }

    fn enter_loop(&mut self, line: usize, bound: LoopBound, body: impl FnOnce(&mut Self)) {
        if bound == LoopBound::Constant {
            body(self);
            return;
        }
        self.loop_depth = self.loop_depth.saturating_add(1);
        if self.loop_depth > self.max_loop_depth {
            self.max_loop_depth = self.loop_depth;
        }
        if self.loop_depth >= 2 {
            let order = Order::for_loop_depth(self.loop_depth);
            self.time = self.time.max_known(order);
            self.findings.push(Finding {
                kind: "nested-loop".to_string(),
                confidence: Confidence::Structural,
                line,
                order,
                message: format!("non-constant loop nested at depth {}", self.loop_depth),
                hint: "index into a HashMap/HashSet or sort once instead of nested iteration"
                    .to_string(),
            });
        } else {
            self.time = self.time.max_known(Order::Linear);
        }
        body(self);
        self.loop_depth = self.loop_depth.saturating_sub(1);
    }

    fn record_method(&mut self, node: &ExprMethodCall) {
        let name = node.method.to_string();
        let line = node.method.span().start().line;
        if SORT_METHODS.contains(&name.as_str()) {
            let order = if self.loop_depth >= 2 {
                Order::Cubic
            } else if self.loop_depth == 1 {
                Order::Quadratic
            } else {
                Order::Linearithmic
            };
            self.time = self.time.max_known(order);
            if self.loop_depth >= 1 {
                self.findings.push(Finding {
                    kind: "sort-in-loop".to_string(),
                    confidence: Confidence::Structural,
                    line,
                    order,
                    message: format!("`{name}()` called inside loop depth {}", self.loop_depth),
                    hint: "hoist sort outside loop or maintain a sorted structure".to_string(),
                });
            }
            return;
        }
        if self.loop_depth == 0 {
            return;
        }
        self.record_loop_method(name.as_str(), node, line);
    }

    fn record_loop_method(&mut self, name: &str, node: &ExprMethodCall, line: usize) {
        if matches!(name, "remove" | "insert") && first_arg_is_zero(&node.args) {
            let order = Order::for_loop_depth(self.loop_depth).mul_n();
            self.time = self.time.max_known(order);
            self.findings.push(Finding {
                kind: "shift-in-loop".to_string(),
                confidence: Confidence::Structural,
                line,
                order,
                message: format!(
                    "`{name}(0)` shifts elements inside loop depth {}",
                    self.loop_depth
                ),
                hint: "use VecDeque::pop_front or retain() instead of remove(0)/insert(0)"
                    .to_string(),
            });
        } else if ALLOC_METHODS.contains(&name) {
            let space = Order::for_loop_depth(self.loop_depth);
            self.space = self.space.max_known(space);
            self.findings.push(Finding {
                kind: "alloc-in-loop".to_string(),
                confidence: Confidence::Structural,
                line,
                order: space,
                message: format!("`{name}()` allocates inside loop depth {}", self.loop_depth),
                hint: space_hint(name, space),
            });
        } else if HEURISTIC_METHODS.contains(&name) {
            self.findings.push(Finding {
                kind: "contains-in-loop".to_string(),
                confidence: Confidence::UntypedHeuristic,
                line,
                order: Order::for_loop_depth(self.loop_depth).mul_n(),
                message: format!(
                    "`{name}()` inside loop depth {} (untyped; O(n) on Vec/slice, O(1)/O(log n) on HashSet/BTreeSet)",
                    self.loop_depth
                ),
                hint: "confirm receiver type; index into a HashSet/HashMap if linear scan"
                    .to_string(),
            });
        }
    }

    fn record_call(&mut self, call: &ExprCall) {
        let Expr::Path(expr_path) = &*call.func else {
            self.unknown_reasons.insert("indirect-call".to_string());
            return;
        };
        let segs: Vec<String> = expr_path
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect();
        match segs.as_slice() {
            [target] => self.record_single_call(target),
            [first, method] if first == "Self" => self.record_self_call(method),
            _ => {
                self.unknown_reasons.insert("cross-module-call".to_string());
            }
        }
    }

    fn record_single_call(&mut self, target: &str) {
        if target == self.short_name && self.full_name == target {
            self.self_calls = self.self_calls.saturating_add(1);
        } else {
            self.calls.insert(target.to_string());
        }
    }

    fn record_self_call(&mut self, method: &str) {
        if let Some((owner, current)) = self.full_name.rsplit_once("::") {
            if current == method {
                self.self_calls = self.self_calls.saturating_add(1);
            } else {
                self.calls.insert(format!("{owner}::{method}"));
            }
        }
    }

    fn record_macro(&mut self, mac: &syn::Macro) {
        let name = mac
            .path
            .segments
            .last()
            .map(|s| s.ident.to_string())
            .unwrap_or_default();
        if self.loop_depth >= 1 && name == "format" {
            let space = Order::for_loop_depth(self.loop_depth);
            self.space = self.space.max_known(space);
            self.findings.push(Finding {
                kind: "alloc-in-loop".to_string(),
                confidence: Confidence::Structural,
                line: mac.path.span().start().line,
                order: space,
                message: format!("`format!` allocates inside loop depth {}", self.loop_depth),
                hint: "reuse a String buffer with write!() instead of format! inside loop"
                    .to_string(),
            });
        }
        if has_loop_keyword(&mac.tokens.to_string()) {
            self.unknown_reasons.insert("macro-loop".to_string());
        }
    }

    fn into_raw(
        self,
        module: &[String],
        start_line: usize,
        annotation: Option<Annotation>,
    ) -> RawFn {
        RawFn {
            file: self.file.to_string(),
            module: module.to_vec(),
            name: self.full_name.to_string(),
            start_line,
            time: self.time,
            space: self.space,
            findings: self.findings,
            unknown_reasons: self.unknown_reasons,
            annotation,
            self_calls: self.self_calls,
            calls: self.calls,
        }
    }
}

fn space_hint(name: &str, _space: Order) -> String {
    format!("reuse buffer or borrow instead of `{name}()` inside loop")
}

impl<'ast> Visit<'ast> for BodyVisitor<'_> {
    fn visit_expr_for_loop(&mut self, node: &'ast ExprForLoop) {
        let bound = loop_bound(&node.expr);
        self.visit_expr(&node.expr);
        self.enter_loop(node.for_token.span.start().line, bound, |me| {
            me.visit_block(&node.body);
        });
    }

    fn visit_expr_while(&mut self, node: &'ast ExprWhile) {
        self.visit_expr(&node.cond);
        self.enter_loop(
            node.while_token.span.start().line,
            LoopBound::Dynamic,
            |me| {
                me.visit_block(&node.body);
            },
        );
    }

    fn visit_expr_loop(&mut self, node: &'ast ExprLoop) {
        self.enter_loop(
            node.loop_token.span.start().line,
            LoopBound::Dynamic,
            |me| {
                me.visit_block(&node.body);
            },
        );
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        self.record_method(node);
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        self.record_call(node);
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_macro(&mut self, node: &'ast ExprMacro) {
        self.record_macro(&node.mac);
        visit::visit_expr_macro(self, node);
    }

    fn visit_stmt_macro(&mut self, node: &'ast syn::StmtMacro) {
        self.record_macro(&node.mac);
        visit::visit_stmt_macro(self, node);
    }

    fn visit_expr_async(&mut self, node: &'ast ExprAsync) {
        self.unknown_reasons
            .insert("async-state-machine".to_string());
        visit::visit_expr_async(self, node);
    }

    fn visit_expr_await(&mut self, node: &'ast ExprAwait) {
        self.unknown_reasons
            .insert("async-state-machine".to_string());
        visit::visit_expr_await(self, node);
    }

    fn visit_type_trait_object(&mut self, node: &'ast syn::TypeTraitObject) {
        self.unknown_reasons
            .insert("dyn-trait-dispatch".to_string());
        visit::visit_type_trait_object(self, node);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopBound {
    Constant,
    Dynamic,
}

fn loop_bound(expr: &Expr) -> LoopBound {
    if is_constant_iter(expr) {
        LoopBound::Constant
    } else {
        LoopBound::Dynamic
    }
}

fn unwrap_expr(mut expr: &Expr) -> &Expr {
    while let Expr::Reference(r) = expr {
        expr = &r.expr;
    }
    if let Expr::Paren(p) = expr {
        return unwrap_expr(&p.expr);
    }
    if let Expr::Group(g) = expr {
        return unwrap_expr(&g.expr);
    }
    expr
}

fn is_constant_iter(expr: &Expr) -> bool {
    match unwrap_expr(expr) {
        Expr::Range(ExprRange {
            start: Some(s),
            end: Some(e),
            ..
        }) => is_int_lit(s) && is_int_lit(e),
        Expr::Array(_) => true,
        _ => false,
    }
}

fn is_int_lit(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Lit(ExprLit {
            lit: Lit::Int(_),
            ..
        })
    )
}

fn first_arg_is_zero(args: &syn::punctuated::Punctuated<Expr, syn::Token![,]>) -> bool {
    matches!(
        args.first(),
        Some(Expr::Lit(ExprLit {
            lit: Lit::Int(lit),
            ..
        })) if lit.base10_digits() == "0"
    )
}

fn has_loop_keyword(tokens: &str) -> bool {
    tokens
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|tok| matches!(tok, "for" | "while" | "loop"))
}
