//! AST visitor extracting loop bounds, structural patterns, untyped heuristics,
//! and unknown-bound markers from production Rust functions.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeSet;

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Expr, ExprAsync, ExprAwait, ExprCall, ExprForLoop, ExprLit, ExprLoop, ExprMacro,
    ExprMethodCall, ExprRange, ExprWhile, Lit, Macro, StmtMacro, TypeTraitObject,
};

use super::annotation::Order;
use super::{Confidence, Finding};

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

/// Structural metrics extracted from one function's signature and body.
#[derive(Debug, Default)]
pub(crate) struct ScanResult {
    pub(crate) time: Order,
    pub(crate) space: Order,
    pub(crate) self_calls: usize,
    pub(crate) calls: BTreeSet<String>,
    pub(crate) findings: Vec<Finding>,
    pub(crate) unknown_reasons: BTreeSet<String>,
}

/// Analyze one production function's signature and body block.
pub(crate) fn scan_fn(
    sig: &syn::Signature,
    block: &syn::Block,
    call_key: &str,
    owner: Option<&str>,
) -> ScanResult {
    let mut visitor = BodyVisitor {
        loop_depth: 0,
        call_key,
        owner,
        result: ScanResult::default(),
    };
    if sig.asyncness.is_some() {
        visitor
            .result
            .unknown_reasons
            .insert("async-state-machine".to_string());
    }
    visitor.visit_signature(sig);
    visitor.visit_block(block);
    visitor.result.findings.sort_by(|a, b| {
        a.line
            .cmp(&b.line)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.confidence.cmp(&b.confidence))
    });
    visitor.result
}

struct BodyVisitor<'a> {
    loop_depth: usize,
    call_key: &'a str,
    owner: Option<&'a str>,
    result: ScanResult,
}

impl BodyVisitor<'_> {
    fn record_callee(&mut self, callee: String) {
        if callee == self.call_key {
            self.result.self_calls = self.result.self_calls.saturating_add(1);
        } else {
            self.result.calls.insert(callee);
        }
    }

    fn record_path_call(&mut self, path: &syn::Path) {
        let mut segs = path.segments.iter();
        match (segs.next(), segs.next(), segs.next()) {
            (Some(only), None, None) => self.record_callee(only.ident.to_string()),
            (Some(first), Some(second), None) if first.ident == "Self" => {
                if let Some(owner) = self.owner {
                    self.record_callee(format!("{owner}::{}", second.ident));
                } else {
                    self.mark_cross_module();
                }
            }
            _ => self.mark_cross_module(),
        }
    }

    fn mark_cross_module(&mut self) {
        self.result
            .unknown_reasons
            .insert("cross-module-call".to_string());
    }
    fn enter_loop(&mut self, line: usize, bound: LoopBound, body: impl FnOnce(&mut Self)) {
        if bound == LoopBound::Constant {
            body(self);
            return;
        }
        self.loop_depth = self.loop_depth.saturating_add(1);
        let order = Order::for_loop_depth(self.loop_depth);
        self.result.time = self.result.time.max_known(order);
        if self.loop_depth >= 2 {
            self.emit(Finding {
                kind: "nested-loop".to_string(),
                confidence: Confidence::Structural,
                line,
                order,
                message: format!("non-constant loop nested at depth {}", self.loop_depth),
                hint: "index into a HashMap/HashSet or sort once instead of nested iteration"
                    .to_string(),
            });
        }
        body(self);
        self.loop_depth = self.loop_depth.saturating_sub(1);
    }

    fn emit(&mut self, finding: Finding) {
        self.result.findings.push(finding);
    }

    fn record_method(&mut self, node: &ExprMethodCall) {
        let name = node.method.to_string();
        let line = node.method.span().start().line;
        if SORT_METHODS.contains(&name.as_str()) {
            self.record_sort(&name, line);
        } else if self.loop_depth >= 1 {
            self.record_loop_method(&name, node, line);
        }
    }

    fn record_sort(&mut self, name: &str, line: usize) {
        let order = if self.loop_depth >= 2 {
            Order::Cubic
        } else if self.loop_depth == 1 {
            Order::Quadratic
        } else {
            Order::Linearithmic
        };
        self.result.time = self.result.time.max_known(order);
        if self.loop_depth >= 1 {
            self.emit(Finding {
                kind: "sort-in-loop".to_string(),
                confidence: Confidence::Structural,
                line,
                order,
                message: format!("`{name}()` called inside loop depth {}", self.loop_depth),
                hint: "hoist sort outside loop or maintain a sorted structure".to_string(),
            });
        }
    }

    fn record_loop_method(&mut self, name: &str, node: &ExprMethodCall, line: usize) {
        if matches!(name, "remove" | "insert") && first_arg_is_zero(&node.args) {
            let order = Order::for_loop_depth(self.loop_depth).mul_n();
            self.result.time = self.result.time.max_known(order);
            self.emit(Finding {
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
            self.result.space = self.result.space.max_known(space);
            self.emit(Finding {
                kind: "alloc-in-loop".to_string(),
                confidence: Confidence::Structural,
                line,
                order: space,
                message: format!("`{name}()` allocates inside loop depth {}", self.loop_depth),
                hint: format!("reuse buffer or borrow instead of `{name}()` inside loop"),
            });
        } else if HEURISTIC_METHODS.contains(&name) {
            self.emit(Finding {
            kind: "contains-in-loop".to_string(),
            confidence: Confidence::UntypedHeuristic,
            line,
            order: Order::for_loop_depth(self.loop_depth).mul_n(),
            message: format!(
                    "`{name}()` inside loop depth {} (untyped; O(n) on Vec/slice, O(1)/O(log n) on HashSet/BTreeSet)",
                    self.loop_depth
                ),
            hint: "confirm receiver type; index into a HashSet/HashMap if linear scan".to_string(),
        });
        }
    }

    fn record_macro(&mut self, mac: &Macro) {
        let name = mac
            .path
            .segments
            .last()
            .map(|s| s.ident.to_string())
            .unwrap_or_default();
        if self.loop_depth >= 1 && name == "format" {
            let space = Order::for_loop_depth(self.loop_depth);
            self.result.space = self.result.space.max_known(space);
            self.emit(Finding {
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
            self.result.unknown_reasons.insert("macro-loop".to_string());
        }
    }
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
        if is_self_receiver(&node.receiver) {
            if let Some(owner) = self.owner {
                self.record_callee(format!("{owner}::{}", node.method));
            }
        }
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        match &*node.func {
            Expr::Path(p) => self.record_path_call(&p.path),
            _ => {
                self.result
                    .unknown_reasons
                    .insert("indirect-call".to_string());
            }
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_macro(&mut self, node: &'ast ExprMacro) {
        self.record_macro(&node.mac);
        visit::visit_expr_macro(self, node);
    }

    fn visit_stmt_macro(&mut self, node: &'ast StmtMacro) {
        self.record_macro(&node.mac);
        visit::visit_stmt_macro(self, node);
    }

    fn visit_expr_async(&mut self, node: &'ast ExprAsync) {
        self.result
            .unknown_reasons
            .insert("async-state-machine".to_string());
        visit::visit_expr_async(self, node);
    }

    fn visit_expr_await(&mut self, node: &'ast ExprAwait) {
        self.result
            .unknown_reasons
            .insert("async-state-machine".to_string());
        visit::visit_expr_await(self, node);
    }

    fn visit_type_trait_object(&mut self, node: &'ast TypeTraitObject) {
        self.result
            .unknown_reasons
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

fn is_self_receiver(expr: &Expr) -> bool {
    matches!(unwrap_expr(expr), Expr::Path(p) if p.path.is_ident("self"))
}
