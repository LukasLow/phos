use crate::timings::fs;
use std::fmt::Write as _;
use std::path::Path;

use crate::ast::*;
use crate::cache::hash_hex;

#[derive(Debug, Clone, Default)]
pub struct ModuleFingerprint {
    pub module_head_hash: String,
    pub module_body_hash: String,
    pub items: Vec<ItemFingerprint>,
}

#[derive(Debug, Clone)]
pub struct ItemFingerprint {
    pub name: String,
    pub head_hash: String,
    pub body_hash: String,
}

pub fn compute_module_fingerprint(program: &Program) -> ModuleFingerprint {
    // Timing spans are thread-local. Preserve every nested hash event when
    // profiling and avoid thread startup on small inputs.
    let workers = if program.items.len() >= 512 && !crate::timings::enabled() {
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(program.items.len() / 256)
    } else {
        1
    };
    with_workers(program, workers)
}

pub(crate) fn with_workers(program: &Program, workers: usize) -> ModuleFingerprint {
    let _timing = crate::timings::span("fingerprint");
    let mut head_acc = String::new();
    let mut body_acc = String::new();
    let mut items = Vec::new();

    for (name, methods) in &program.contracts {
        head_acc.push_str(&format!("contract {name}\n"));
        for method in methods {
            head_acc.push_str(&canonical_fn_head(method));
            head_acc.push('\n');
        }
    }
    for imp in &program.imports {
        head_acc.push_str(if imp.exported { "include:" } else { "import:" });
        head_acc.push_str(&imp.path.display_str());
        if let Some(alias) = &imp.alias {
            head_acc.push_str(" as ");
            head_acc.push_str(alias);
        }
        head_acc.push('\n');
    }
    for fimp in &program.from_imports {
        head_acc.push_str(if fimp.exported {
            "from-include:"
        } else {
            "from-import:"
        });
        head_acc.push_str(&fimp.path.display_str());
        head_acc.push(':');
        for sym in &fimp.symbols {
            head_acc.push_str(&sym.name);
            if let Some(alias) = &sym.alias {
                head_acc.push_str(" as ");
                head_acc.push_str(alias);
            }
            head_acc.push(',');
        }
        head_acc.push('\n');
    }
    for cif in &program.comptime_ifs {
        head_acc.push_str(&canonical_top_comptime(cif));
        head_acc.push('\n');
    }

    append_items(
        &program.items,
        workers,
        &mut head_acc,
        &mut body_acc,
        &mut items,
    );

    ModuleFingerprint {
        module_head_hash: hash_hex(&[head_acc.as_bytes()]),
        module_body_hash: hash_hex(&[body_acc.as_bytes()]),
        items,
    }
}

fn append_items(
    source: &[Item],
    workers: usize,
    heads: &mut String,
    bodies: &mut String,
    items: &mut Vec<ItemFingerprint>,
) {
    if workers <= 1 {
        fingerprint_items(source, heads, bodies, items);
        return;
    }
    const CHUNK: usize = 64;
    let parts =
        crate::greenthreads::map_with_limit(source.len().div_ceil(CHUNK), workers, |index| {
            let start = index * CHUNK;
            let chunk = &source[start..(start + CHUNK).min(source.len())];
            let mut h = String::new();
            let mut b = String::new();
            let mut fingerprints = Vec::with_capacity(chunk.len());
            fingerprint_items(chunk, &mut h, &mut b, &mut fingerprints);
            (h, b, fingerprints)
        });
    // Hash the original canonical byte streams, never the chunk hashes.
    for (h, b, fingerprints) in parts {
        heads.push_str(&h);
        bodies.push_str(&b);
        items.extend(fingerprints);
    }
}

fn fingerprint_items(
    source: &[Item],
    head_acc: &mut String,
    body_acc: &mut String,
    items: &mut Vec<ItemFingerprint>,
) {
    for item in source {
        match item {
            Item::Unit(_) | Item::Alias(..) => {
                let (name, h) = match item {
                    Item::Unit(u) => (
                        u.name.clone(),
                        format!("unit {} {} {:?} {:?}", u.name, u.repr, u.factors, u.scales),
                    ),
                    Item::Alias(name, ty) => {
                        (name.clone(), format!("alias {name} {}", canonical_type(ty)))
                    }
                    _ => unreachable!(),
                };
                head_acc.push_str(&h);
                head_acc.push('\n');
                items.push(ItemFingerprint {
                    name,
                    head_hash: hash_hex(&[h.as_bytes()]),
                    body_hash: hash_hex(&[]),
                });
            }
            Item::Const(c) => {
                let h = format!(
                    "const {}:{}={}",
                    c.name,
                    c.ty.as_ref().map(canonical_type).unwrap_or_default(),
                    canonical_expr(&c.value)
                );
                let hh = hash_hex(&[h.as_bytes()]);
                head_acc.push_str(&h);
                head_acc.push('\n');
                items.push(ItemFingerprint {
                    name: c.name.clone(),
                    head_hash: hh.clone(),
                    body_hash: hh,
                });
            }
            Item::Fn(f) => {
                let h = canonical_fn_head(f);
                let b = canonical_stmts(&f.body);
                let hh = hash_hex(&[h.as_bytes()]);
                let bh = hash_hex(&[b.as_bytes()]);
                head_acc.push_str(&h);
                head_acc.push('\n');
                body_acc.push_str(&b);
                body_acc.push('\n');
                let label = match &f.receiver {
                    Some(r) => format!("{}_{}", r.join("_"), f.name),
                    None => f.name.clone(),
                };
                items.push(ItemFingerprint {
                    name: label,
                    head_hash: hh,
                    body_hash: bh,
                });
            }
            Item::TypeAll(s) => {
                let mut h = format!(
                    "type_all {}[{}](empty={}):",
                    s.name,
                    s.generics.join(","),
                    s.is_empty
                );
                for f in &s.fields {
                    h.push_str(&format!(" {}:", f.name));
                    h.push_str(&canonical_type(&f.ty));
                    if let Some(default) = &f.default {
                        h.push_str(&format!("={}", canonical_expr(default)));
                    }
                    if let Some(a) = f.attach {
                        h.push_str(&format!("!{a:?}"));
                    }
                    h.push(';');
                }
                for w in &s.where_clauses {
                    h.push_str(&format!(" where {};", canonical_expr(w)));
                }
                let hh = hash_hex(&[h.as_bytes()]);
                let bh = hash_hex(&[b""]);
                head_acc.push_str(&h);
                head_acc.push('\n');
                items.push(ItemFingerprint {
                    name: s.name.clone(),
                    head_hash: hh,
                    body_hash: bh,
                });
            }
            Item::TypeOne(e) => {
                let mut h = format!("type_one {}[{}]:", e.name, e.generics.join(","));
                for from in &e.from_errors {
                    h.push_str(&format!("from {};", canonical_type(&from.ty)));
                }
                for v in &e.variants {
                    h.push_str(&format!(" {}(", v.name));
                    for f in &v.fields {
                        h.push_str(&format!("{}:{}", f.name, canonical_type(&f.ty)));
                        if let Some(a) = f.attach {
                            h.push_str(&format!("!{a:?}"));
                        }
                        h.push(',');
                    }
                    h.push(')');
                }
                let hh = hash_hex(&[h.as_bytes()]);
                let bh = hash_hex(&[b""]);
                head_acc.push_str(&h);
                head_acc.push('\n');
                items.push(ItemFingerprint {
                    name: e.name.clone(),
                    head_hash: hh,
                    body_hash: bh,
                });
            }
            Item::TypeAny(a) => {
                let mut h = format!("type_any {}:", a.name);
                for f in &a.flags {
                    h.push_str(&format!(" {};", f.name));
                }
                for p in &a.presets {
                    h.push_str(&format!(" {}:={};", p.name, canonical_expr(&p.expr)));
                }
                let hh = hash_hex(&[h.as_bytes()]);
                let bh = hash_hex(&[b""]);
                head_acc.push_str(&h);
                head_acc.push('\n');
                items.push(ItemFingerprint {
                    name: a.name.clone(),
                    head_hash: hh,
                    body_hash: bh,
                });
            }
            Item::TypeNewtype(n) => {
                let mut h = format!("type_newtype {} {}", n.name, canonical_type(&n.base));
                if let Some(w) = &n.where_clause {
                    h.push_str(&format!(" where {}", canonical_expr(w)));
                }
                let hh = hash_hex(&[h.as_bytes()]);
                let bh = hash_hex(&[b""]);
                head_acc.push_str(&h);
                head_acc.push('\n');
                items.push(ItemFingerprint {
                    name: n.name.clone(),
                    head_hash: hh,
                    body_hash: bh,
                });
            }
        }
    }
}

pub fn sync_fn_pfands(fns_dir: &Path, fp: &ModuleFingerprint) -> std::io::Result<()> {
    sync_markers(fns_dir, fp, None)
}

pub(crate) fn sync_markers(
    fns_dir: &Path,
    fp: &ModuleFingerprint,
    mut cache: Option<&mut crate::cache_gc::Session<'_>>,
) -> std::io::Result<()> {
    fs::create_dir_all(fns_dir)?;
    for item in &fp.items {
        for (kind, hash, phase, reason) in [
            (
                "head",
                &item.head_hash,
                "item-head",
                "previous-head-fingerprint",
            ),
            (
                "body",
                &item.body_hash,
                "item-body",
                "previous-body-fingerprint",
            ),
        ] {
            let name = format!("{}.{kind}.{hash}.pfand", item.name);
            let path = fns_dir.join(name);
            let present = crate::timings::measure("cache-validation", || path.exists());
            let previous = if present {
                false
            } else {
                remove_prefixed(fns_dir, &format!("{}.{kind}.", item.name), cache.as_deref())
            };
            if crate::timings::enabled() {
                let module = fns_dir
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .unwrap_or("module");
                crate::timings::cache_event(
                    phase,
                    &format!("{module}:{}", item.name),
                    if present {
                        "hit"
                    } else if previous {
                        "invalidated"
                    } else {
                        "miss"
                    },
                    if present {
                        "matching-fingerprint"
                    } else if previous {
                        reason
                    } else {
                        "matching-fingerprint-missing"
                    },
                );
            }
            if let Some(session) = cache.as_deref_mut() {
                if present {
                    session.touch_marker(&path)?;
                } else {
                    session.write_auxiliary(&path, hash.as_bytes())?;
                }
            } else if !present {
                fs::write(&path, hash)?;
            }
        }
    }
    Ok(())
}

fn remove_prefixed(dir: &Path, prefix: &str, cache: Option<&crate::cache_gc::Session<'_>>) -> bool {
    let mut previous = false;
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name();
            let Some(name) = name.to_str().filter(|n| n.starts_with(prefix)) else {
                continue;
            };
            let Some(key) = crate::cache_gc::marker_key(name) else {
                continue;
            };
            // A standalone caller manages its own marker directory. The CLI
            // also requires proof of creation in the locked cache index.
            previous |= if let Some(session) = cache {
                session.retire_marker(&e.path()).unwrap_or(false)
            } else {
                e.file_type().is_ok_and(|t| t.is_file())
                    && e.metadata().is_ok_and(|m| m.len() == 16)
                    && fs::read(e.path()).is_ok_and(|data| data == key.as_bytes())
                    && fs::remove_file(e.path()).is_ok()
            };
        }
    }
    previous
}

fn canonical_fn_head(f: &FnDecl) -> String {
    let tag = match f.foreign {
        None => "def",
        Some(ForeignLang::Rust) => "def!rs",
        Some(ForeignLang::C) => "def!c",
    };
    let full_name = match &f.receiver {
        Some(r) => format!("{}.{}", r.join(":"), f.name),
        None => f.name.clone(),
    };
    let mut out = format!("{tag} {full_name}[{}](", f.generics.join(","));
    for p in &f.params {
        if p.is_self {
            let mode = match p.self_mode() {
                SelfMode::Mut => "self!Mut",
                SelfMode::Take => "self!Take",
                SelfMode::Read | SelfMode::None => "self!Read",
            };
            out.push_str(mode);
        } else {
            out.push_str(&p.name);
            out.push(':');
            if let Some(t) = &p.ty {
                out.push_str(&canonical_type(t));
            }
            match p.attach {
                Some(AttachKind::Mut) => out.push_str("!Mut"),
                Some(AttachKind::Take) => out.push_str("!Take"),
                Some(AttachKind::Read) | None => out.push_str("!Read"),
                Some(other) => out.push_str(&format!("!{other:?}")),
            }
        }
        out.push(',');
    }
    out.push(')');
    if let Some(r) = &f.ret {
        out.push_str("->");
        out.push_str(&canonical_type(&r.ty));
        match r.attach {
            Some(AttachKind::Read) => out.push_str("!Read"),
            Some(AttachKind::Mut) => out.push_str("!Mut"),
            Some(AttachKind::Take) | None => out.push_str("!Take"),
            Some(other) => out.push_str(&format!("!{other:?}")),
        }
    }
    out
}

pub(crate) fn canonical_type(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Optional { inner, .. } => format!("{}?", canonical_type(inner)),
        TypeExpr::FnType { params, ret, .. } => {
            let ps: Vec<String> = params.iter().map(canonical_type).collect();
            let r = ret
                .as_deref()
                .map(canonical_type)
                .unwrap_or_else(|| "None".to_string());
            format!("fn({})->{r}", ps.join(","))
        }
        TypeExpr::Named { path, args, .. } => {
            let base = path.join(":");
            if args.is_empty() {
                base
            } else {
                let a: Vec<String> = args.iter().map(canonical_type).collect();
                format!("{base}[{}]", a.join(","))
            }
        }
    }
}

fn canonical_stmts(stmts: &[Stmt]) -> String {
    let mut out = String::new();
    for s in stmts {
        out.push_str(&canonical_stmt(s));
        out.push(';');
    }
    out
}

fn canonical_stmt(s: &Stmt) -> String {
    match s {
        Stmt::With { name, body, .. } => format!("with({name},{})", canonical_stmts(body)),
        Stmt::Extern { path, dynamic, .. } => format!("extern({path:?},dyn={dynamic})"),
        Stmt::Bind {
            name, ty, value, ..
        } => format!(
            "bind({name},{},{})",
            ty.as_ref().map(canonical_type).unwrap_or_default(),
            canonical_expr(value)
        ),
        Stmt::Assign {
            target, ty, value, ..
        } => format!(
            "assign({},{},{})",
            canonical_expr(target),
            ty.as_ref().map(canonical_type).unwrap_or_default(),
            canonical_expr(value)
        ),
        Stmt::CompoundAssign {
            target, op, value, ..
        } => format!(
            "comp({op:?},{},{})",
            canonical_expr(target),
            canonical_expr(value)
        ),
        Stmt::Return { value, wrapped, .. } => format!(
            "ret({wrapped},{})",
            value.as_ref().map(canonical_expr).unwrap_or_default()
        ),
        Stmt::Break { .. } => "break".to_string(),
        Stmt::Continue { .. } => "continue".to_string(),
        Stmt::If {
            branches,
            else_body,
            ..
        } => {
            let b: Vec<String> = branches
                .iter()
                .map(|(c, st)| format!("{}=>{}", canonical_expr(c), canonical_stmts(st)))
                .collect();
            format!(
                "if({}|{})",
                b.join("|"),
                else_body
                    .as_deref()
                    .map(canonical_stmts)
                    .unwrap_or_default()
            )
        }
        Stmt::ComptimeIf {
            branches,
            else_body,
            ..
        } => {
            let b: Vec<String> = branches
                .iter()
                .map(|(c, st)| format!("{}=>{}", canonical_expr(c), canonical_stmts(st)))
                .collect();
            format!(
                "comptime_if({}|{})",
                b.join("|"),
                else_body
                    .as_deref()
                    .map(canonical_stmts)
                    .unwrap_or_default()
            )
        }
        Stmt::While { cond, body, .. } => {
            format!("while({},{})", canonical_expr(cond), canonical_stmts(body))
        }
        Stmt::For {
            second,
            var,
            iter,
            body,
            ..
        } => format!(
            "for({var},{second:?},{},{})",
            canonical_expr(iter),
            canonical_stmts(body)
        ),
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            let a: Vec<String> = arms.iter().map(canonical_arm).collect();
            format!(
                "match({},{})",
                scrutinee.as_ref().map(canonical_expr).unwrap_or_default(),
                a.join("|")
            )
        }
        Stmt::Start { tasks, .. } => format!("start({})", canonical_stmts(tasks)),
        Stmt::Wait { tasks, .. } => format!("wait({})", canonical_stmts(tasks)),
        Stmt::Drop { expr, .. } => format!("drop({})", canonical_expr(expr)),
        Stmt::Expr { expr, .. } => canonical_expr(expr),
    }
}

fn canonical_arm(a: &MatchArm) -> String {
    let b = match &a.body {
        MatchBody::Expr(e) => canonical_expr(e),
        MatchBody::Block(st) => canonical_stmts(st),
    };
    format!("{}=>{b}", canonical_pat(&a.pattern))
}

fn canonical_pat(p: &Pattern) -> String {
    match p {
        Pattern::Condition(e) => format!("if({})", canonical_expr(e)),
        Pattern::Wildcard(_) => "_".to_string(),
        Pattern::Ident(n, _) => n.clone(),
        Pattern::Int(v, _) => v.to_string(),
        Pattern::Str(s, _) => format!("{s:?}"),
        Pattern::Variant {
            path,
            dotted_prefix,
            bindings,
            ..
        } => {
            let b: Vec<String> = bindings.iter().map(canonical_pat).collect();
            let name = match path.as_slice() {
                [module, member, rest @ ..] if dotted_prefix.is_none() => {
                    let mut name = format!("{module}:{member}");
                    for segment in rest {
                        name.push('.');
                        name.push_str(segment);
                    }
                    name
                }
                _ => path.join("."),
            };
            format!("{name}({})", b.join(","))
        }
    }
}

fn canonical_expr(e: &Expr) -> String {
    match e {
        Expr::Quantity {
            number,
            unit,
            scale,
            ..
        } => format!("{number} {unit:?}.{scale}"),
        Expr::UnitNumber(n, _) => format!("unit_number({n})"),
        Expr::UnitWrap(n, e, _) => format!("wrap({n},{})", canonical_expr(e)),
        Expr::UnitRaw(e, _) => format!("raw({})", canonical_expr(e)),
        Expr::Convert(e, n, d, _) => format!("convert({},{n},{d})", canonical_expr(e)),
        Expr::Embed(asset, _) => format!("embed({:?},{})", asset.path, asset.hash),
        Expr::Object { head, body, .. } => {
            format!("object({},{})", canonical_expr(head), canonical_stmts(body))
        }
        Expr::Int(v, _) => v.to_string(),
        Expr::WideNumber(value, _) => format!("wide({value:?})"),
        Expr::Float(v, _) => format!("float({})", v.digits),
        Expr::Str(s, _) => format!("{s:?}"),
        Expr::Bool(b, _) => b.to_string(),
        Expr::Ident(n, _) => n.clone(),
        Expr::Map(p, _) => format!(
            "map{:?}",
            p.iter()
                .map(|(k, v)| (canonical_expr(k), canonical_expr(v)))
                .collect::<Vec<_>>()
        ),
        Expr::Cast(e, t) => format!("cast({},{t})", canonical_expr(e)),
        Expr::Format(p, _) => format!("fmt{:?}", p.iter().map(canonical_expr).collect::<Vec<_>>()),
        Expr::List(items, _) => {
            let it: Vec<String> = items.iter().map(canonical_expr).collect();
            format!("[{}]", it.join(","))
        }
        Expr::ModuleAccess { module, member, .. } => format!("{module}:{member}"),
        Expr::Field { object, field, .. } => format!("{}.{field}", canonical_expr(object)),
        Expr::Call { callee, args, .. } => {
            let a: Vec<String> = args
                .iter()
                .map(|arg| match &arg.name {
                    Some(n) => format!("{n}={}", canonical_expr(&arg.value)),
                    None => canonical_expr(&arg.value),
                })
                .collect();
            format!("{}({})", canonical_expr(callee), a.join(","))
        }
        Expr::Index { object, index, .. } => {
            format!("{}[{}]", canonical_expr(object), canonical_expr(index))
        }
        Expr::Range {
            start,
            end,
            inclusive,
            ..
        } => {
            let op = if *inclusive { "..=" } else { ".." };
            format!("{}{op}{}", canonical_expr(start), canonical_expr(end))
        }
        Expr::Unary { op, expr, .. } => format!("({op:?} {})", canonical_expr(expr)),
        Expr::Binary { .. } => {
            let mut out = String::new();
            append_binary_expr(e, &mut out);
            out
        }
        Expr::OrElse { expr, fallback, .. } => {
            format!("({} || {})", canonical_expr(expr), canonical_expr(fallback))
        }
        Expr::OrMatch {
            expr,
            err_name,
            arms,
            ..
        } => {
            let a: Vec<String> = arms.iter().map(canonical_arm).collect();
            format!(
                "({} || match {}: {})",
                canonical_expr(expr),
                err_name.as_deref().unwrap_or_default(),
                a.join("|")
            )
        }
        Expr::Try { expr, .. } => format!("({})?", canonical_expr(expr)),
        Expr::Attach { expr, kind, .. } => format!("({})!{kind:?}", canonical_expr(expr)),
        Expr::Match {
            scrutinee, arms, ..
        } => {
            let a: Vec<String> = arms.iter().map(canonical_arm).collect();
            format!(
                "match({},{})",
                scrutinee
                    .as_ref()
                    .map(|e| canonical_expr(e))
                    .unwrap_or_default(),
                a.join("|")
            )
        }
        Expr::If {
            branches,
            else_body,
            ..
        } => {
            let bs: Vec<String> = branches
                .iter()
                .map(|(c, b)| format!("({}):{{{}}}", canonical_expr(c), canonical_stmts(b)))
                .collect();
            format!(
                "ifx({})else{{{}}}",
                bs.join("|"),
                canonical_stmts(else_body)
            )
        }
        Expr::ForeignBlock {
            lang,
            inputs,
            ret,
            code,
            ..
        } => {
            let ins: Vec<String> = inputs.iter().map(canonical_expr).collect();
            format!(
                "foreign({lang:?},[{}],{}):{code}",
                ins.join(","),
                ret.as_ref().map(canonical_type).unwrap_or_default()
            )
        }
    }
}

// A chain of binary expressions must not repeatedly copy its whole prefix.
// Keep the existing canonical representation, writing it into one buffer.
fn append_binary_expr(expr: &Expr, out: &mut String) {
    if let Expr::Binary {
        op, left, right, ..
    } = expr
    {
        out.push('(');
        append_binary_expr(left, out);
        write!(out, " {op:?} ").expect("writing to String cannot fail");
        append_binary_expr(right, out);
        out.push(')');
    } else {
        out.push_str(&canonical_expr(expr));
    }
}

fn canonical_top_comptime(cif: &TopComptimeIf) -> String {
    let branches: Vec<String> = cif
        .branches
        .iter()
        .map(|(c, b)| format!("{}=>{}", canonical_expr(c), canonical_top_block(b)))
        .collect();
    let eb = cif
        .else_body
        .as_ref()
        .map(canonical_top_block)
        .unwrap_or_default();
    format!("top_comptime_if({}|{})", branches.join("|"), eb)
}

fn canonical_top_block(b: &TopBlock) -> String {
    let imps: Vec<String> = b
        .imports
        .iter()
        .map(|i| format!("{}:{}", i.exported, i.path.display_str()))
        .collect();
    let reex: Vec<String> = b
        .from_imports
        .iter()
        .map(|r| format!("{}:{}", r.exported, r.path.display_str()))
        .collect();
    let cifs: Vec<String> = b.comptime_ifs.iter().map(canonical_top_comptime).collect();
    format!(
        "block(i=[{}],r=[{}],n={},c=[{}])",
        imps.join(","),
        reex.join(","),
        b.items.len(),
        cifs.join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_binary_fingerprints_preserve_canonical_bytes() {
        use crate::span::Span;

        let span = Span::new(1, 1, 1);
        let int = |n| Expr::Int(n, span);
        let binary = |op, left, right| Expr::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
            span,
        };
        let mixed = binary(
            BinaryOp::Mul,
            binary(BinaryOp::Add, int(1), int(2)),
            Expr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(binary(BinaryOp::Sub, int(3), int(4))),
                span,
            },
        );
        assert_eq!(canonical_expr(&mixed), "((1 Add 2) Mul (Neg (3 Sub 4)))");

        let mut left = int(0);
        let mut right = int(0);
        for _ in 0..256 {
            left = binary(BinaryOp::Add, left, int(1));
            right = binary(BinaryOp::Sub, int(1), right);
        }
        assert_eq!(
            canonical_expr(&left),
            format!("{}0{}", "(".repeat(256), " Add 1)".repeat(256))
        );
        assert_eq!(
            canonical_expr(&right),
            format!("{}0{}", "(1 Sub ".repeat(256), ")".repeat(256))
        );
    }

    #[test]
    fn parallel_fingerprints_preserve_canonical_bytes_and_item_order() {
        let source: String = (0..523)
            .map(|i| format!("def example{i}(value Int) -> Int:\n    return value * {i}\n\n"))
            .collect();
        let tokens = crate::lexer::lex(&source, "parallel.phos").unwrap();
        let program = crate::parser::parse(tokens, "parallel.phos").unwrap();
        let collect = |workers| {
            let mut heads = String::from("imports\n");
            let mut bodies = String::new();
            let mut items = Vec::new();
            append_items(&program.items, workers, &mut heads, &mut bodies, &mut items);
            let hashes = items
                .into_iter()
                .map(|i| (i.name, i.head_hash, i.body_hash))
                .collect::<Vec<_>>();
            (heads, bodies, hashes)
        };
        assert_eq!(collect(1), collect(4));
    }
}
