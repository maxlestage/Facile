//! What Facile reads in the code of an application before running it, and
//! that Rythme alone cannot know: said by `facile check`, `facile dev` and
//! `facile serve` when the application loads, with the place in the code.
//!
//! A setting `page` does not know, in a record written in the call:
//! `page({titel: "Home"} ...)`. The request would fail with a 500; the load
//! stops instead, with the nearest setting. An error.
//!
//! It reads the tree of the files once, when the application loads: nothing
//! is added to the way of a request.

use std::collections::HashSet;
use std::path::PathBuf;

use facile_core::util::tr;
use rythme::ast::{Expr, ExprKind, FnDef, Item, ListItem, PatKind, RecordItem, Stmt, TemplatePart};
use rythme::diagnostic::Diagnostic;
use rythme::driver::{Driver, Module};
use rythme::source::Span;

/// What was found in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// A setting `page` does not know, and the message that says so.
    PageSetting { span: Span, message: String },
}

/// Reads the application `module` and the files it uses, reports what it
/// found through `driver`, and gives the number of errors.
pub fn application(driver: &mut Driver, module: &Module) -> usize {
    let mut findings = items(&module.items);
    let mut seen: HashSet<PathBuf> = module.path.iter().cloned().collect();
    let mut todo: Vec<PathBuf> = used(module);
    while let Some(path) = todo.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        // The driver read it already and said what is wrong with it: only
        // its tree is wanted here.
        let file = rythme::source::add(&path.display().to_string(), &src);
        let Ok(parsed) = rythme::lexer::lex(&src, file).and_then(rythme::parser::parse) else { continue };
        let base = path.parent().map(PathBuf::from).unwrap_or_default();
        for item in &parsed {
            if let Item::Use(u) = item {
                let p = base.join(&*u.path);
                todo.push(p.canonicalize().unwrap_or(p));
            }
        }
        findings.extend(items(&parsed));
    }
    let mut errors = 0;
    for Finding::PageSetting { span, message } in findings {
        errors += 1;
        driver.report(&Diagnostic::error("", message).at(span).label(tr("not a setting of `page`", "pas un réglage de `page`")));
    }
    errors
}

/// The files `module` uses, by their canonical path.
fn used(module: &Module) -> Vec<PathBuf> {
    module.deps.iter().chain(module.named.iter().map(|(_, k)| k)).map(|(p, _)| p.clone()).collect()
}

/// What the items of one file hold.
pub fn items(items: &[Item]) -> Vec<Finding> {
    let mut r = Review { found: Vec::new(), page_is_facile: !defines_page(items) };
    for item in items {
        match item {
            Item::Stmt(s) => r.stmt(s),
            Item::Test(_, e, _) => r.expr(e),
            Item::Type(t) => t.rule.iter().for_each(|f| r.function(f)),
            Item::Use(_) => {}
        }
    }
    r.found
}

/// The file gives the name `page` a value of its own: its calls are not
/// those of Facile.
fn defines_page(items: &[Item]) -> bool {
    items.iter().any(|i| match i {
        Item::Stmt(Stmt::Fn(def)) => def.name.is_some_and(|n| &*n.name() == "page"),
        Item::Stmt(Stmt::Let(p, _)) => matches!(&p.kind, PatKind::Bind(n) if &*n.name() == "page"),
        _ => false,
    })
}

struct Review {
    found: Vec<Finding>,
    page_is_facile: bool,
}

impl Review {
    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let(_, e) | Stmt::Expr(e) => self.expr(e),
            Stmt::Fn(def) => self.function(def),
        }
    }

    fn function(&mut self, def: &FnDef) {
        for c in &def.clauses {
            c.defaults.iter().chain(&c.guard).for_each(|e| self.expr(e));
            self.expr(&c.body);
        }
    }

    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Unit
            | ExprKind::Bool(_)
            | ExprKind::Int(_)
            | ExprKind::Big(_)
            | ExprKind::Float(_)
            | ExprKind::Text(_)
            | ExprKind::Symbol(_)
            | ExprKind::Var(_)
            | ExprKind::Ctor(_)
            | ExprKind::Break
            | ExprKind::Continue => {}
            ExprKind::Promise(p) => self.expr(&p.cond),
            ExprKind::Change(c) => c.inner().for_each(|x| self.expr(x)),
            ExprKind::Template(parts) => {
                for p in parts {
                    if let TemplatePart::Expr(x) = p {
                        self.expr(x);
                    }
                }
            }
            ExprKind::List(items) => {
                for it in items {
                    let (ListItem::One(x) | ListItem::Spread(x)) = it;
                    self.expr(x);
                }
            }
            ExprKind::Record(items) => {
                for it in items {
                    let (RecordItem::Field(_, _, x) | RecordItem::Spread(x)) = it;
                    self.expr(x);
                }
            }
            ExprKind::Lambda(def) => self.function(def),
            ExprKind::Call(f, args) => {
                if self.page_is_facile && matches!(&f.kind, ExprKind::Var(n) if &*n.name() == "page") {
                    self.page(args);
                }
                self.expr(f);
                for a in args {
                    self.expr(a);
                }
            }
            ExprKind::Method(x, _, args, _) => {
                self.expr(x);
                for a in args {
                    self.expr(a);
                }
            }
            ExprKind::Field(x, _, _) | ExprKind::Unary(_, x) | ExprKind::Try(x) | ExprKind::Return(x) => self.expr(x),
            ExprKind::Index(a, b) | ExprKind::Binary(_, a, b, _) | ExprKind::Range(a, b) | ExprKind::For(a, b) | ExprKind::While(a, b) => {
                self.expr(a);
                self.expr(b);
            }
            ExprKind::If(c, a, b) => {
                self.expr(c);
                self.expr(a);
                self.expr(b);
            }
            ExprKind::Match(subject, arms) => {
                self.expr(subject);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        self.expr(g);
                    }
                    self.expr(&arm.body);
                }
            }
            ExprKind::Block(stmts) => {
                for s in stmts {
                    self.stmt(s);
                }
            }
        }
    }

    /// `page({...} ...)`: the settings written in the call.
    fn page(&mut self, args: &[Expr]) {
        let Some(ExprKind::Record(fields)) = args.first().map(|a| &a.kind) else { return };
        for f in fields {
            if let RecordItem::Field(name, span, _) = f {
                if let Some(message) = crate::host::page::unknown_setting(name) {
                    self.found.push(Finding::PageSetting { span: *span, message });
                }
            }
        }
    }
}
