use std::collections::HashMap;
use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use prost_reflect::{DescriptorPool, MessageDescriptor};

use crate::Kind;
use crate::funcs;
use crate::spec::{Expr, Spec, TableSpec, parse};
use crate::value::{VK, Val, access, convert, missing, telemetry_time, to_camel, unix_ns_overflow, wrapper};

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Stats {
    pub(crate) convention: usize,
    pub(crate) metadata: usize,
    pub(crate) declared: usize,
}

struct Ctx<'a> {
    pool: &'a DescriptorPool,
    payload: Option<Val>,
    additional: Option<MessageDescriptor>,
    server: Option<MessageDescriptor>,
    lets: HashMap<String, Val>,
    item: Option<Val>,
    fallible: Vec<String>,
    tmp: usize,
}

const ITEM: &str = "x";

impl Ctx<'_> {
    fn root(&self, name: &str) -> Result<Val> {
        let msg = |n: &str| {
            self.pool
                .get_message_by_name(n)
                .with_context(|| format!("missing descriptor {n}"))
        };
        Ok(match name {
            "payload" => self.payload.clone().context("table has no payload")?,
            "additional" => {
                let d = self.additional.clone().context("table has no additional data")?;
                Val::new("a", VK::Opt(Box::new(VK::Msg(d))))
            }
            "server" => {
                let d = self
                    .server
                    .clone()
                    .context("table has no server additional data")?;
                Val::new("server", VK::Opt(Box::new(VK::Msg(d))))
            }
            "event" => Val::new(
                "event.event.as_ref()",
                VK::Opt(Box::new(VK::Msg(msg("xatu.Event")?))),
            ),
            "meta" => Val::new(
                "event.meta.as_ref()",
                VK::Opt(Box::new(VK::Msg(msg("xatu.Meta")?))),
            ),
            "client" => Val::new(
                "event.meta.as_ref().and_then(|m| m.client.as_ref())",
                VK::Opt(Box::new(VK::Msg(msg("xatu.ClientMeta")?))),
            ),
            "item" => self.item.clone().context("`item` used without `each`")?,
            other => bail!("unknown root `{other}`"),
        })
    }

    fn follow(mut v: Val, fields: &[String]) -> Result<Val> {
        for f in fields {
            v = match &v.kind {
                VK::Struct(members) => {
                    let (_, k) = members
                        .iter()
                        .find(|(n, _)| n == f)
                        .with_context(|| format!("no member `{f}`"))?;
                    Val::new(format!("{}.{f}", v.code), k.clone())
                }
                _ => access(&v, f)?,
            };
        }
        Ok(v)
    }

    fn eval(&mut self, e: &Expr) -> Result<Val> {
        match e {
            Expr::Str(s) => Ok(Val::new(format!("{s:?}"), VK::Str)),
            Expr::Int(i) => Ok(Val::new(i.to_string(), VK::Num("i64"))),
            Expr::Bool(b) => Ok(Val::new(b.to_string(), VK::Bool)),
            Expr::Path(path) => {
                let root = self.root(&path[0])?;
                Self::follow(root, &path[1..])
            }
            Expr::Var(name, fields) => {
                let v = self
                    .lets
                    .get(name)
                    .cloned()
                    .with_context(|| format!("unknown variable `${name}`"))?;
                Self::follow(v, fields)
            }
            Expr::Call(name, args, fields) => {
                let v = self.call(name, args)?;
                Self::follow(v, fields)
            }
        }
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> Result<Val> {
        match name {
            "some" => {
                let [a] = args else {
                    bail!("some() takes one argument")
                };
                let v = self.eval(a)?;
                return Ok(Val::new(format!("Some({})", v.code), VK::Opt(Box::new(v.kind))));
            }
            "now" => return Ok(Val::new("now", VK::Raw)),
            "or" => {
                let [a, b] = args else {
                    bail!("or() takes two arguments")
                };
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                let (VK::Opt(ka), VK::Opt(kb)) = (&a.kind, &b.kind) else {
                    bail!("or() needs optional values")
                };
                let (code, kind) = match (ka.as_ref(), kb.as_ref()) {
                    (VK::Ts, VK::Ts) => (format!("{}.or({})", a.code, b.code), a.kind),
                    (VK::Ts, VK::Num(_)) => (
                        format!("{}.map(|t| t.seconds).or({}.map(|v| v as i64))", a.code, b.code),
                        VK::Opt(Box::new(VK::Num("i64"))),
                    ),
                    (VK::Num(t), VK::Num(_)) => {
                        (format!("{}.or({}.map(|v| v as {t}))", a.code, b.code), a.kind)
                    }
                    (x, y) => bail!("or() cannot combine {x:?} and {y:?}"),
                };
                return Ok(Val::new(code, kind));
            }
            "or_default" => {
                let [a] = args else {
                    bail!("or_default() takes one argument")
                };
                let v = self.eval(a)?;
                let VK::Opt(inner) = v.kind else {
                    bail!("or_default() needs an optional value")
                };
                return Ok(Val::new(format!("{}.unwrap_or_default()", v.code), *inner));
            }
            "pluck" | "pluck_opt" => {
                let [list, Expr::Path(field)] = args else {
                    bail!("{name}(list, field) takes a list and a field path")
                };
                let lv = self.eval(list)?;
                let VK::List(elem) = &lv.kind else {
                    bail!("pluck() needs a repeated field")
                };
                let item = Self::follow(Val::new("x", (**elem).clone()), field)?;
                let (code, kind) = match &item.kind {
                    VK::Str if name == "pluck_opt" => (
                        format!("nonempty({}).map(str::to_owned)", item.code),
                        VK::Opt(Box::new(VK::Owned)),
                    ),
                    VK::Str => (format!("{}.to_string()", item.code), VK::Owned),
                    VK::Opt(k) if name == "pluck" && matches!(k.as_ref(), VK::Num(_)) => {
                        (format!("{}.unwrap_or_default()", item.code), (**k).clone())
                    }
                    k => (item.code.clone(), k.clone()),
                };
                return Ok(Val::new(
                    format!("{}.iter().map(|x| {code}).collect::<Vec<_>>()", lv.code),
                    VK::List(Box::new(kind)),
                ));
            }
            "nanos" => {
                let [a] = args else {
                    bail!("nanos() takes one argument")
                };
                let v = self.eval(a)?;
                return telemetry_time(&v)
                    .with_context(|| format!("nanos() needs a telemetry time, got {:?}", v.kind));
            }
            "last_where" => {
                let [list, Expr::Path(field), values @ ..] = args else {
                    bail!("last_where(list, field, values...) needs a repeated field and a match field")
                };
                let lv = self.eval(list)?;
                let VK::List(elem) = &lv.kind else {
                    bail!("last_where() needs a repeated field")
                };
                let VK::Msg(d) = elem.as_ref() else {
                    bail!("last_where() needs a repeated message")
                };
                let key = Self::follow(Val::new("x", (**elem).clone()), field)?;
                let key = funcs::coerce(&key, funcs::P::Str)?;
                let values = values
                    .iter()
                    .map(|value| funcs::coerce(&self.eval(value)?, funcs::P::Str))
                    .collect::<Result<Vec<_>>>()?;
                let predicate = match values.as_slice() {
                    [] => bail!("last_where() needs at least one match value"),
                    [value] => format!("{key} == {value}"),
                    values => format!("[{}].contains(&{key})", values.join(", ")),
                };
                return Ok(Val::new(
                    format!("{}.iter().rev().find(|x| {predicate})", lv.code),
                    VK::Opt(Box::new(VK::Msg(d.clone()))),
                ));
            }
            "when" => {
                let [c, x] = args else {
                    bail!("when() takes two arguments")
                };
                let cv = self.eval(c)?;
                let cond = funcs::coerce(&cv, funcs::P::Bool)?;
                let v = self.eval(x)?;
                return Ok(Val::new(
                    format!("({cond}).then(|| {})", v.code),
                    VK::Opt(Box::new(v.kind)),
                ));
            }
            "enum_short" => {
                let [a] = args else {
                    bail!("enum_short() takes one argument")
                };
                let v = self.eval(a)?;
                let VK::Enum(path) = &v.kind else {
                    bail!("enum_short() needs an enum, got {:?}", v.kind)
                };
                let name = path.rsplit("::").next().unwrap_or_default();
                let prefix = format!("{}_", crate::value::to_snake(name).to_uppercase());
                return Ok(Val::new(
                    format!(
                        "{path}::try_from({c}).map_or(\"UNKNOWN\", |e| e.as_str_name().trim_start_matches({prefix:?}))",
                        c = v.code
                    ),
                    VK::Str,
                ));
            }
            "is_set" => {
                let [a] = args else {
                    bail!("is_set() takes one argument")
                };
                let v = self.eval(a)?;
                return Ok(Val::new(crate::value::present(&v), VK::Bool));
            }
            _ => {}
        }
        let f = funcs::lookup(name).with_context(|| format!("unknown transform `{name}`"))?;
        if f.params.len() != args.len() {
            bail!("{name}() takes {} arguments", f.params.len());
        }
        let mut code = f.call.to_string();
        for (i, (a, p)) in args.iter().zip(f.params).enumerate() {
            let v = self.eval(a)?;
            let c = funcs::coerce(&v, *p).with_context(|| format!("argument {i} of {name}()"))?;
            code = code.replace(&format!("{{{i}}}"), &c);
        }
        let code = code.replace("{{", "{").replace("}}", "}");
        if let Some(class) = f.fallible {
            let var = format!("v{}", self.tmp);
            self.tmp += 1;
            self.fallible.push(format!(
                "let {var} = {code}.map_err(|e| FlattenError::{class}(format!(\"{name}: {{e}}\")))?;"
            ));
            return Ok(Val::new(var, (f.ret)()));
        }
        Ok(Val::new(code, (f.ret)()))
    }
}

fn resolve_fields(desc: &MessageDescriptor, tokens: &[&str], transparent: &[&str]) -> Option<Vec<String>> {
    for k in (1..=tokens.len()).rev() {
        let name = tokens[..k].join("_");
        let Some(fd) = crate::value::find_field(desc, &name) else {
            continue;
        };
        let name = crate::value::snake_name(&fd);
        if k == tokens.len() {
            return Some(vec![name]);
        }
        if fd.is_list() || fd.is_map() {
            continue;
        }
        if let prost_reflect::Kind::Message(m) = fd.kind()
            && wrapper(&m).is_none()
            && m.full_name() != "google.protobuf.Timestamp"
            && let Some(mut rest) = resolve_fields(&m, &tokens[k..], transparent)
        {
            rest.insert(0, name);
            return Some(rest);
        }
    }
    for container in transparent {
        if let Some(fd) = crate::value::find_field(desc, container)
            && !fd.is_list()
            && let prost_reflect::Kind::Message(m) = fd.kind()
            && wrapper(&m).is_none()
            && let Some(mut rest) = resolve_fields(&m, tokens, transparent)
        {
            rest.insert(0, (*container).to_string());
            return Some(rest);
        }
    }
    None
}

const TRANSPARENT: &[&str] = &["message", "data"];
const TELEMETRY_TRANSPARENT: &[&str] = &["message", "data", "time", "at"];

fn root_desc(v: &Val) -> Option<MessageDescriptor> {
    match &v.kind {
        VK::Msg(d) => Some(d.clone()),
        VK::Opt(inner) => match inner.as_ref() {
            VK::Msg(d) => Some(d.clone()),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) struct Table<'a> {
    pub(crate) name: &'a str,
    pub(crate) columns: &'a [(String, String)],
    pub(crate) kinds: &'a [Kind],
    pub(crate) has_metadata: bool,
}

fn variant_of(
    pool: &DescriptorPool,
    message: &str,
    oneof: &str,
    field: &str,
) -> Result<(String, Option<MessageDescriptor>)> {
    let d = pool
        .get_message_by_name(message)
        .with_context(|| format!("missing {message}"))?;
    let o = d
        .oneofs()
        .find(|o| o.name() == oneof)
        .with_context(|| format!("missing oneof {oneof}"))?;
    let fd = o
        .fields()
        .find(|f| f.name() == field)
        .with_context(|| format!("{message}.{oneof} has no member `{field}`"))?;
    let m = match fd.kind() {
        prost_reflect::Kind::Message(m) => Some(m),
        _ => None,
    };
    Ok((to_camel(field), m))
}

fn server_member(pool: &DescriptorPool, event: &str) -> Option<MessageDescriptor> {
    let o = pool
        .get_message_by_name("xatu.ServerMeta")?
        .oneofs()
        .find(|o| o.name() == "AdditionalData")?;
    match o.fields().find(|f| f.name() == event)?.kind() {
        prost_reflect::Kind::Message(m) => Some(m),
        _ => None,
    }
}

fn infer_member(pool: &DescriptorPool, message: &str, oneof: &str, event: &str) -> Option<String> {
    let d = pool.get_message_by_name(message)?;
    let o = d.oneofs().find(|o| o.name() == oneof)?;
    let n = event.to_lowercase();
    let candidates = [
        n.clone(),
        n.strip_prefix("beacon_api_").unwrap_or(&n).to_string(),
        n.strip_prefix("execution_").unwrap_or(&n).to_string(),
    ];
    candidates
        .iter()
        .find(|c| o.fields().any(|f| f.name() == c.as_str()))
        .cloned()
}

pub(crate) fn generate(
    pool: &DescriptorPool,
    spec: &Spec,
    ts: &TableSpec,
    t: &Table<'_>,
) -> Result<(String, Stats)> {
    let first = ts.events.first().context("no events")?;
    let payload_field = match &ts.payload {
        Some(p) => Some(p.clone()),
        None => infer_member(pool, "xatu.DecoratedEvent", "data", first),
    };
    let additional_field = match ts.additional.as_deref() {
        Some("none") => None,
        Some(a) => Some(a.to_string()),
        None => infer_member(pool, "xatu.ClientMeta", "AdditionalData", first),
    };

    let mut let_roots: Vec<(String, Val)> = Vec::new();
    let mut ctx = Ctx {
        pool,
        payload: None,
        additional: None,
        server: server_member(pool, first),
        lets: HashMap::new(),
        item: None,
        fallible: Vec::new(),
        tmp: 0,
    };
    let mut payload_variant = None;
    if let Some(field) = &payload_field {
        let (variant, desc) = variant_of(pool, "xatu.DecoratedEvent", "data", field)?;
        ctx.payload = Some(match desc {
            Some(d) => Val::new("p", VK::Msg(d)),
            None => Val::new("p.as_str()", VK::Str),
        });
        payload_variant = Some((variant, field.clone()));
    }
    let mut additional_variant = None;
    if let Some(field) = &additional_field {
        let (variant, desc) = variant_of(pool, "xatu.ClientMeta", "AdditionalData", field)?;
        ctx.additional = desc;
        additional_variant = Some(variant);
    }

    let mut stats = Stats::default();
    let mut pre = String::new();
    for (name, src) in ts.lets()? {
        let v = ctx.eval(&parse(&src)?).with_context(|| format!("let {name}"))?;
        let _ = writeln!(pre, "        let {name} = {};", v.code);
        let var = Val::new(name.clone(), v.kind);
        if matches!(var.kind, VK::Struct(_)) || root_desc(&var).is_some() {
            let_roots.push((name.clone(), var.clone()));
        }
        ctx.lets.insert(name, var);
    }

    let mut item_list = None;
    if let Some(each) = &ts.each {
        let list = ctx.eval(&parse(each)?)?;
        let VK::List(elem) = &list.kind else {
            bail!("`each` must be a repeated field");
        };
        ctx.item = Some(Val::new(ITEM, (**elem).clone()));
        item_list = Some(list.code);
    }

    let mut requires = String::new();
    let mut item_requires = String::new();
    for entry in &ts.require {
        let (head, unless) = entry
            .split_once(" unless ")
            .map_or((entry.as_str(), None), |(head, cond)| (head, Some(cond)));
        let (path, message) = match head.split_once(" => ") {
            Some((path, text)) => (path, text.to_string()),
            None => (head, format!("nil {head}")),
        };
        let (guard, full) = match path.split_once("?.") {
            Some((prefix, rest)) => (Some(prefix.to_string()), format!("{prefix}.{rest}")),
            None => (None, path.to_string()),
        };
        let e = parse(&full)?;
        let v = ctx.eval(&e).with_context(|| format!("require {path}"))?;
        let mut cond = if matches!(v.kind, VK::Bool) && matches!(e, Expr::Call(..)) {
            format!("!({})", v.code)
        } else {
            missing(&v)
        };
        if let Some(prefix) = guard {
            let g = ctx.eval(&parse(&prefix)?)?;
            cond = format!("{} && {cond}", crate::value::present(&g));
        }
        if let Some(unless) = unless {
            let skip = ctx
                .eval(&parse(unless)?)
                .with_context(|| format!("require {path} unless {unless}"))?;
            cond = format!("!({}) && {cond}", funcs::coerce(&skip, funcs::P::Bool)?);
        }
        let target = if path.starts_with("item") || path.contains("(item") {
            &mut item_requires
        } else {
            &mut requires
        };
        let _ = writeln!(
            target,
            "        if {cond} {{\n            return Err(invalid({message:?}));\n        }}"
        );
    }
    let pre_fallible = std::mem::take(&mut ctx.fallible);

    let mut pushes = String::new();
    let mut unresolved = Vec::new();
    let mut uses_now = false;
    let mut convention_roots: Vec<Val> = Vec::new();
    if let Some(i) = &ctx.item {
        convention_roots.push(i.clone());
    }
    let payload_root = ctx.payload.clone();
    let additional_root = if ctx.additional.is_some() {
        Some(ctx.root("additional")?)
    } else {
        None
    };
    if ts.additional_first
        && let Some(a) = &additional_root
    {
        convention_roots.push(a.clone());
    }
    if let Some(d) = &ctx.additional {
        for fd in d.fields() {
            if let prost_reflect::Kind::Message(m) = fd.kind()
                && m.full_name() == "xatu.BlockIdentifier"
            {
                let root = ctx.root("additional")?;
                convention_roots.push(access(&root, fd.name())?);
            }
        }
    }
    convention_roots.extend(payload_root);
    if !ts.additional_first {
        convention_roots.extend(additional_root);
    }
    for r in &ts.roots {
        convention_roots.push(ctx.eval(&parse(r)?)?);
    }

    let transparent = if ts.telemetry {
        TELEMETRY_TRANSPARENT
    } else {
        TRANSPARENT
    };
    for ((col, _), kind) in t.columns.iter().zip(t.kinds) {
        let f = crate::field_name(col);
        if col == "updated_date_time" {
            uses_now = true;
            let _ = writeln!(pushes, "        self.{f}.push(now);");
            continue;
        }
        let explicit = ts.columns.get(col).or_else(|| {
            if col.starts_with("meta_") && t.has_metadata {
                None
            } else {
                spec.aliases.get(col)
            }
        });
        if let Some(src) = explicit {
            stats.declared += 1;
            if src == "default()" {
                let _ = writeln!(pushes, "        self.{f}.push_default();");
                continue;
            }
            let v = ctx
                .eval(&parse(src)?)
                .with_context(|| format!("{}.{col}", t.name))?;
            if v.code == "now" {
                uses_now = true;
            }
            let c = convert(&v, kind).with_context(|| format!("{}.{col} = {src}", t.name))?;
            let _ = writeln!(pushes, "        self.{f}.push({c});");
            continue;
        }
        if col.starts_with("meta_") && t.has_metadata {
            stats.metadata += 1;
            continue;
        }
        let mut names = vec![col.clone()];
        if let Some(alt) = spec.synonyms.get(col) {
            names.push(alt.clone());
        }
        for p in &ts.strip_prefix {
            if let Some(rest) = col.strip_prefix(p.as_str()) {
                names.push(rest.to_string());
            }
        }
        let mut found = None;
        for (let_name, lv) in &let_roots {
            let Some(rest) = col.strip_prefix(&format!("{let_name}_")) else {
                continue;
            };
            let v = match &lv.kind {
                VK::Struct(members) if members.iter().any(|(m, _)| m == rest) => {
                    Ctx::follow(lv.clone(), &[rest.to_string()])?
                }
                _ => match root_desc(lv)
                    .and_then(|d| resolve_fields(&d, &rest.split('_').collect::<Vec<_>>(), transparent))
                {
                    Some(path) => Ctx::follow(lv.clone(), &path)?,
                    None => continue,
                },
            };
            if let Ok(c) = convert(&v, kind) {
                found = Some(c);
                break;
            }
        }
        let is_time = match kind {
            Kind::Nullable(k) => matches!(k.as_ref(), Kind::DateTime64(_)),
            k => matches!(k, Kind::DateTime64(_)),
        };
        if ts.telemetry && is_time {
            'time: for name in &names {
                let Some(stem) = name.strip_suffix("_date_time") else {
                    continue;
                };
                for candidate in [stem.to_string(), format!("{stem}_unix_ns")] {
                    let tokens: Vec<&str> = candidate.split('_').collect();
                    for root in &convention_roots {
                        if let Some(d) = root_desc(root)
                            && let Some(path) = resolve_fields(&d, &tokens, transparent)
                            && let Some(v) = telemetry_time(&Ctx::follow(root.clone(), &path)?)
                            && let Ok(c) = convert(&v, kind)
                        {
                            found = Some(c);
                            break 'time;
                        }
                    }
                }
            }
        }
        'outer: for name in &names {
            if found.is_some() {
                break;
            }
            let tokens: Vec<&str> = name.split('_').collect();
            for root in &convention_roots {
                if let Some(d) = root_desc(root)
                    && let Some(path) = resolve_fields(&d, &tokens, transparent)
                {
                    let v = Ctx::follow(root.clone(), &path)?;
                    let v = apply_convert(&mut ctx, spec, ts, col, v)?;
                    if let Ok(c) = convert(&v, kind) {
                        found = Some(c);
                        break 'outer;
                    }
                }
            }
            if let Some(rest) = name.strip_prefix("event_") {
                let root = ctx.root("event")?;
                if let Some(d) = root_desc(&root)
                    && let Some(path) = resolve_fields(&d, &rest.split('_').collect::<Vec<_>>(), transparent)
                {
                    let v = Ctx::follow(root, &path)?;
                    let v = apply_convert(&mut ctx, spec, ts, col, v)?;
                    if let Ok(c) = convert(&v, kind) {
                        found = Some(c);
                        break 'outer;
                    }
                }
            }
        }
        let Some(c) = found else {
            unresolved.push(format!("{col} ({kind:?})"));
            continue;
        };
        stats.convention += 1;
        let _ = writeln!(pushes, "        self.{f}.push({c});");
    }
    if !unresolved.is_empty() {
        bail!("{}: no convention match for {}", t.name, unresolved.join(", "));
    }
    let row_fallible = std::mem::take(&mut ctx.fallible);

    let mut s = String::new();
    s.push_str("\nuse crate::route::prelude::*;\n\n");
    let names: Vec<String> = ts
        .events
        .iter()
        .map(|e| format!("Name::{}", to_camel(&e.to_lowercase())))
        .collect();
    if let Some(pred) = &ts.predicate {
        let mut pctx = Ctx {
            pool,
            payload: None,
            additional: ctx.additional.clone(),
            server: None,
            lets: HashMap::new(),
            item: None,
            fallible: Vec::new(),
            tmp: 0,
        };
        let v = pctx.eval(&parse(pred)?)?;
        let cond = match &v.kind {
            VK::Bool => v.code,
            VK::Opt(k) if matches!(k.as_ref(), VK::Bool) => format!("{}.unwrap_or(false)", v.code),
            other => bail!("predicate must be boolean, got {other:?}"),
        };
        s.push_str("fn predicate(event: &DecoratedEvent) -> bool {\n");
        if let Some(av) = &additional_variant
            && uses_ident(&cond, "a")
        {
            let _ = writeln!(
                s,
                "    let a = match additional(event) {{\n        Some(AdditionalData::{av}(a)) => Some(a),\n        _ => None,\n    }};"
            );
        }
        let _ = writeln!(s, "    has_client(event) && {cond}\n}}\n");
        let _ = writeln!(
            s,
            "pub(crate) fn route() -> Box<dyn Route> {{\n    StaticRoute::<Batch>::boxed_with(&[{}], predicate)\n}}\n",
            names.join(", ")
        );
    } else {
        let _ = writeln!(
            s,
            "pub(crate) fn route() -> Box<dyn Route> {{\n    StaticRoute::<Batch>::boxed(&[{}])\n}}\n",
            names.join(", ")
        );
    }

    let mut body = String::new();
    body.push_str(&pre);
    body.push_str(&requires);
    if ts.telemetry {
        let d = ctx
            .payload
            .as_ref()
            .and_then(root_desc)
            .context("telemetry tables need a message payload")?;
        if let Some(cond) = unix_ns_overflow(&d, "p", 0) {
            let _ = writeln!(
                body,
                "        if {cond} {{\n            return Err(invalid(\"unix_ns beyond the DateTime64(9) range\"));\n        }}"
            );
        }
    }
    for l in &pre_fallible {
        let _ = writeln!(body, "        {l}");
    }
    if let Some(list) = &item_list {
        if !item_requires.is_empty() {
            let _ = writeln!(body, "        for {ITEM} in {list} {{");
            body.push_str(&indent(&item_requires));
            body.push_str("        }\n");
        }
        let rows = if row_fallible.is_empty() {
            format!("{ITEM} in {list}")
        } else {
            let vars: Vec<&str> = row_fallible
                .iter()
                .filter_map(|l| l.strip_prefix("let ")?.split_once(" = ").map(|(v, _)| v))
                .collect();
            let row = format!("({ITEM}, {})", vars.join(", "));
            body.push_str("        let mut checked = Vec::new();\n");
            let _ = writeln!(body, "        for {ITEM} in {list} {{");
            for l in &row_fallible {
                let _ = writeln!(body, "            {l}");
            }
            let _ = writeln!(body, "            checked.push({row});\n        }}");
            format!("{row} in checked")
        };
        if uses_now {
            body.push_str("        let now = now_secs();\n");
        }
        let _ = writeln!(body, "        for {rows} {{");
        body.push_str(&indent(&pushes));
        if t.has_metadata {
            body.push_str("            self.append_metadata(event);\n");
        }
        body.push_str("            self.rows += 1;\n        }\n");
    } else {
        for l in &row_fallible {
            let _ = writeln!(body, "        {l}");
        }
        if uses_now {
            body.push_str("        let now = now_secs();\n");
        }
        body.push_str(&pushes);
        if t.has_metadata {
            body.push_str("        self.append_metadata(event);\n");
        }
        body.push_str("        self.rows += 1;\n");
    }

    s.push_str("impl Flatten for Batch {\n");
    s.push_str("    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {\n");
    if !ts.telemetry {
        s.push_str("        if event.event.is_none() {\n            return Ok(());\n        }\n");
    }
    if let Some((variant, field)) = &payload_variant {
        if uses_ident(&body, "p") {
            let _ = writeln!(
                s,
                "        let Some(Data::{variant}(p)) = &event.data else {{\n            return Err(invalid(\"nil {field} payload\"));\n        }};"
            );
        } else {
            let _ = writeln!(
                s,
                "        let Some(Data::{variant}(_)) = &event.data else {{\n            return Err(invalid(\"nil {field} payload\"));\n        }};"
            );
        }
    }
    if let Some(av) = &additional_variant
        && uses_ident(&body, "a")
    {
        let _ = writeln!(
            s,
            "        let a = match additional(event) {{\n            Some(AdditionalData::{av}(a)) => Some(a),\n            _ => None,\n        }};"
        );
    }
    if ctx.server.is_some() && uses_ident(&body, "server") {
        let _ = writeln!(
            s,
            "        let server = match server_additional(event) {{\n            Some(ServerAdditionalData::{}(s)) => Some(s),\n            _ => None,\n        }};",
            to_camel(&first.to_lowercase())
        );
    }
    s.push_str(&body);
    s.push_str("        Ok(())\n    }\n}\n");
    Ok((s, stats))
}

fn apply_convert(ctx: &mut Ctx<'_>, spec: &Spec, ts: &TableSpec, col: &str, v: Val) -> Result<Val> {
    let Some(f) = ts.convert.get(col).or_else(|| spec.convert.get(col)) else {
        return Ok(v);
    };
    ctx.lets.insert("__value".to_string(), v);
    let out = ctx.eval(&Expr::Call(
        f.clone(),
        vec![Expr::Var("__value".into(), Vec::new())],
        Vec::new(),
    ));
    ctx.lets.remove("__value");
    out
}

fn indent(s: &str) -> String {
    s.lines().fold(String::new(), |mut acc, l| {
        let _ = writeln!(acc, "    {l}");
        acc
    })
}

fn uses_ident(code: &str, ident: &str) -> bool {
    let b = code.as_bytes();
    let n = ident.len();
    let mut i = 0;
    while let Some(pos) = code[i..].find(ident) {
        let at = i + pos;
        let before =
            at == 0 || !(b[at - 1].is_ascii_alphanumeric() || b[at - 1] == b'_' || b[at - 1] == b'.');
        let after = at + n >= b.len() || !(b[at + n].is_ascii_alphanumeric() || b[at + n] == b'_');
        let not_str = !code[..at].ends_with('"');
        if before && after && not_str {
            return true;
        }
        i = at + n;
    }
    false
}
