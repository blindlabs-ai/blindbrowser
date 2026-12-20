//! WHATWG XPath 1.0 document-order DOM evaluator and JS API bindings.

use crate::constants::webapi::KEY_KIND;
use crate::html_dom::{Document, NodeKind};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use std::collections::{HashMap, HashSet};

use super::webapi_elem::build_attr_obj;
use super::webapi_events::{alloc_web_obj, class_id_by_name, get_obj_str_prop};
use super::webapi_media::throw_dom_exception;
use super::webapi_platform::set_obj_props;
use super::webapi_xpath_parse::{parse_xpath, AxisKind, BinOp, Expr, NodeTest, Step};

const KEY_XP_SRC: &str = "\x01xp_src";
const KEY_XP_NODES: &str = "\x01xp_nodes";
const KEY_XP_IDX: &str = "\x01xp_idx";

#[derive(Clone, PartialEq, Eq, Hash)]
enum XpNode { Dom(usize), Attr(usize, String, String) }

#[derive(Clone)]
enum XpVal { NodeSet(Vec<XpNode>), Bool(bool), Num(f64), Str(String) }

fn collect_desc(d: &Document, id: usize, inc_self: bool, out: &mut Vec<XpNode>) {
    let mut stack = vec![id];
    while let Some(nid) = stack.pop() {
        if inc_self || nid != id { out.push(XpNode::Dom(nid)); }
        if let Some(n) = d.node(nid) { stack.extend(n.children.iter().rev().copied()); }
    }
}

fn order_and_dedup(d: &Document, root: usize, nodes: Vec<XpNode>) -> Vec<XpNode> {
    let mut all = Vec::new();
    collect_desc(d, root, true, &mut all);
    let mut ranks = HashMap::with_capacity(all.len());
    for (idx, n) in all.into_iter().enumerate() {
        if let XpNode::Dom(id) = n { ranks.entry(id).or_insert(idx); }
    }
    let mut seen = HashSet::with_capacity(nodes.len());
    let mut uniq: Vec<XpNode> = nodes.into_iter().filter(|n| match n {
        XpNode::Dom(id) => seen.insert((*id, String::new())),
        XpNode::Attr(id, name, _) => seen.insert((*id, name.clone())),
    }).collect();
    crate::util_sort::sort_stable_by_key(&mut uniq, |n| match n {
        XpNode::Dom(id) => (ranks.get(id).copied().unwrap_or(usize::MAX), 0usize, String::new()),
        XpNode::Attr(id, name, _) => {
            (ranks.get(id).copied().unwrap_or(usize::MAX), 1usize, name.clone())
        }
    });
    uniq
}

fn node_str(d: &Document, n: &XpNode) -> String {
    match n {
        XpNode::Attr(_, _, v) => v.clone(),
        XpNode::Dom(id) => d.comment_data(*id).map_or_else(|| d.text_content(*id), str::to_string),
    }
}

fn node_qname(d: &Document, n: &XpNode) -> String {
    match n {
        XpNode::Attr(_, name, _) => name.clone(),
        XpNode::Dom(id) => d.element(*id).map_or_else(String::new, |e| {
            if d.is_xml_node(*id) { e.tag.clone() } else { e.tag.to_ascii_lowercase() }
        }),
    }
}

fn xp_bool(v: &XpVal) -> bool {
    match v {
        XpVal::NodeSet(ns) => !ns.is_empty(),
        XpVal::Bool(b) => *b,
        XpVal::Num(n) => *n != 0.0 && !n.is_nan(),
        XpVal::Str(s) => !s.is_empty(),
    }
}

fn xp_str(d: &Document, v: &XpVal) -> String {
    match v {
        XpVal::NodeSet(ns) => ns.first().map_or_else(String::new, |n| node_str(d, n)),
        XpVal::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        XpVal::Str(s) => s.clone(),
        XpVal::Num(n) => {
            if n.is_nan() { "NaN".to_string() }
            else if *n == 0.0 { "0".to_string() }
            else if n.is_infinite() {
                if n.is_sign_positive() { "Infinity" } else { "-Infinity" }.to_string()
            } else if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", *n as i64) }
            else { n.to_string() }
        }
    }
}

fn xp_num(d: &Document, v: &XpVal) -> f64 {
    match v {
        XpVal::Num(n) => *n,
        XpVal::Bool(b) => if *b { 1.0 } else { 0.0 },
        XpVal::Str(s) => s.trim().parse::<f64>().unwrap_or(f64::NAN),
        XpVal::NodeSet(_) => xp_str(d, v).trim().parse::<f64>().unwrap_or(f64::NAN),
    }
}

fn collect_axis(d: &Document, root: usize, ctx: &XpNode, axis: AxisKind) -> Vec<XpNode> {
    match (ctx, axis) {
        (XpNode::Attr(eid, _, _), AxisKind::Parent) => vec![XpNode::Dom(*eid)],
        (XpNode::Attr(..), AxisKind::SelfAxis) => vec![ctx.clone()],
        (XpNode::Attr(..), _) => Vec::new(),
        (&XpNode::Dom(id), _) => match axis {
            AxisKind::SelfAxis => vec![XpNode::Dom(id)],
            AxisKind::Parent => {
                d.node(id).and_then(|n| n.parent).map(XpNode::Dom).into_iter().collect()
            }
            AxisKind::Child => d.node(id).map_or_else(Vec::new, |n| {
                n.children.iter().copied().map(XpNode::Dom).collect()
            }),
            AxisKind::Attribute => d.element(id).map_or_else(Vec::new, |e| {
                e.attrs.iter().map(|a| XpNode::Attr(id, a.name.clone(), a.value.clone())).collect()
            }),
            AxisKind::Descendant => {
                let mut o = Vec::new();
                collect_desc(d, id, false, &mut o);
                o
            }
            AxisKind::DescendantOrSelf => {
                let mut o = Vec::new();
                collect_desc(d, id, true, &mut o);
                o
            }
            AxisKind::Ancestor | AxisKind::AncestorOrSelf => {
                let mut o = Vec::new();
                if matches!(axis, AxisKind::AncestorOrSelf) { o.push(XpNode::Dom(id)); }
                let mut cur = d.node(id).and_then(|n| n.parent);
                while let Some(pid) = cur {
                    o.push(XpNode::Dom(pid));
                    cur = d.node(pid).and_then(|n| n.parent);
                }
                o
            }
            AxisKind::FollowingSibling | AxisKind::PrecedingSibling => {
                let Some(kids) = d.node(id).and_then(|n| n.parent)
                    .and_then(|p| d.node(p)).map(|n| &n.children) else { return Vec::new() };
                let Some(pos) = kids.iter().position(|&c| c == id) else { return Vec::new() };
                if matches!(axis, AxisKind::FollowingSibling) {
                    kids[pos + 1..].iter().copied().map(XpNode::Dom).collect()
                } else {
                    kids[..pos].iter().rev().copied().map(XpNode::Dom).collect()
                }
            }
            AxisKind::Following | AxisKind::Preceding => {
                let mut all = Vec::new();
                collect_desc(d, root, true, &mut all);
                let Some(pos) = all.iter().position(|n| matches!(n, XpNode::Dom(x) if *x == id))
                else { return Vec::new() };
                if matches!(axis, AxisKind::Following) {
                    let mut desc = Vec::new();
                    collect_desc(d, id, true, &mut desc);
                    let skip: HashSet<usize> = desc.into_iter().filter_map(|n| match n {
                        XpNode::Dom(x) => Some(x),
                        _ => None,
                    }).collect();
                    all.into_iter().skip(pos + 1)
                        .filter(|n| !matches!(n, XpNode::Dom(x) if skip.contains(x))).collect()
                } else {
                    all.into_iter().take(pos).rev().collect()
                }
            }
        },
    }
}

fn match_test(d: &Document, node: &XpNode, axis: AxisKind, test: &NodeTest) -> bool {
    match test {
        NodeTest::AnyNode => true,
        NodeTest::Text => matches!(
            node,
            XpNode::Dom(id) if matches!(d.node(*id).map(|n| &n.kind), Some(NodeKind::Text(_)))
        ),
        NodeTest::Comment => matches!(node, XpNode::Dom(id) if d.is_comment(*id)),
        NodeTest::Wildcard => match axis {
            AxisKind::Attribute => matches!(node, XpNode::Attr(..)),
            _ => matches!(node, XpNode::Dom(id) if d.element(*id).is_some()),
        },
        NodeTest::Name(want) => {
            let local = want.split_once(':').map_or(want.as_str(), |(_, l)| l);
            match node {
                XpNode::Attr(_, name, _) => {
                    name == want || name.eq_ignore_ascii_case(want) || name == local
                }
                XpNode::Dom(id) => d.element(*id).is_some_and(|e| {
                    if d.is_xml_node(*id) { e.tag == *want || e.tag == local }
                    else { e.tag.eq_ignore_ascii_case(want) || e.tag.eq_ignore_ascii_case(local) }
                }),
            }
        }
    }
}

fn eval_steps(
    d: &Document, root: usize, init: Vec<XpNode>, steps: &[Step],
) -> Result<Vec<XpNode>, String> {
    let mut cur = init;
    for step in steps {
        let rev = matches!(step.axis, AxisKind::Ancestor | AxisKind::AncestorOrSelf
            | AxisKind::Preceding | AxisKind::PrecedingSibling);
        let mut next = Vec::new();
        for n in &cur {
            let mut f: Vec<XpNode> = collect_axis(d, root, n, step.axis)
                .into_iter().filter(|c| match_test(d, c, step.axis, &step.test)).collect();
            for pred in &step.preds {
                let sz = f.len();
                let mut kept = Vec::with_capacity(sz);
                for (i, c) in f.into_iter().enumerate() {
                    let pos = if rev { sz - i } else { i + 1 };
                    let pv = eval_expr(d, root, &c, pos, sz, pred)?;
                    let ok = match pv {
                        XpVal::Num(num) => (num - pos as f64).abs() == 0.0,
                        ref o => xp_bool(o),
                    };
                    if ok { kept.push(c); }
                }
                f = kept;
            }
            next.extend(f);
        }
        cur = order_and_dedup(d, root, next);
    }
    Ok(cur)
}

fn cmp_eq(d: &Document, a: &XpVal, b: &XpVal, eq: bool) -> bool {
    let cmp_scalar = |s: &str, other: &XpVal| match other {
        XpVal::Bool(bv) => (!s.is_empty()) == *bv,
        XpVal::Num(nv) => s.trim().parse::<f64>().unwrap_or(f64::NAN) == *nv,
        XpVal::Str(sv) => s == sv,
        XpVal::NodeSet(_) => unreachable!(),
    };
    match (a, b) {
        (XpVal::NodeSet(na), XpVal::NodeSet(nb)) => {
            na.iter().any(|x| nb.iter().any(|y| (node_str(d, x) == node_str(d, y)) == eq))
        }
        (XpVal::NodeSet(ns), o) | (o, XpVal::NodeSet(ns)) => {
            if let XpVal::Bool(bv) = o { ((!ns.is_empty()) == *bv) == eq }
            else { ns.iter().any(|n| cmp_scalar(&node_str(d, n), o) == eq) }
        }
        (XpVal::Bool(_), _) | (_, XpVal::Bool(_)) => (xp_bool(a) == xp_bool(b)) == eq,
        (XpVal::Num(_), _) | (_, XpVal::Num(_)) => (xp_num(d, a) == xp_num(d, b)) == eq,
        _ => (xp_str(d, a) == xp_str(d, b)) == eq,
    }
}

fn eval_call(
    d: &Document, root: usize, ctx: &XpNode, pos: usize, sz: usize, name: &str, args: &[Expr],
) -> Result<XpVal, String> {
    let ev = |i: usize| args.get(i).map(|e| eval_expr(d, root, ctx, pos, sz, e)).transpose();
    let astr = |i: usize| -> Result<String, String> {
        Ok(match ev(i)? { Some(v) => xp_str(d, &v), None => node_str(d, ctx) })
    };
    let node_arg_qname = || -> Result<String, String> {
        let t = match ev(0)? {
            Some(XpVal::NodeSet(ns)) => ns.first().cloned(),
            Some(_) => return Err("node-set expected".to_string()),
            None => Some(ctx.clone()),
        };
        Ok(t.map_or_else(String::new, |n| node_qname(d, &n)))
    };
    match name {
        "last" => Ok(XpVal::Num(sz as f64)),
        "position" => Ok(XpVal::Num(pos as f64)),
        "count" => match ev(0)? {
            Some(XpVal::NodeSet(ns)) => Ok(XpVal::Num(ns.len() as f64)),
            _ => Err("node-set expected".to_string()),
        },
        "name" => Ok(XpVal::Str(node_arg_qname()?)),
        "local-name" => {
            let qn = node_arg_qname()?;
            Ok(XpVal::Str(qn.split_once(':').map_or(qn.as_str(), |(_, l)| l).to_string()))
        }
        "namespace-uri" => Ok(XpVal::Str(String::new())),
        "string" => Ok(XpVal::Str(astr(0)?)),
        "concat" => {
            let mut s = String::new();
            for i in 0..args.len() { s.push_str(&astr(i)?); }
            Ok(XpVal::Str(s))
        }
        "starts-with" => Ok(XpVal::Bool(astr(0)?.starts_with(&astr(1)?))),
        "contains" => Ok(XpVal::Bool(astr(0)?.contains(&astr(1)?))),
        "substring-before" => {
            let (a, b) = (astr(0)?, astr(1)?);
            Ok(XpVal::Str(a.split_once(&b).map_or_else(String::new, |(l, _)| l.to_string())))
        }
        "substring-after" => {
            let (a, b) = (astr(0)?, astr(1)?);
            Ok(XpVal::Str(a.split_once(&b).map_or_else(String::new, |(_, r)| r.to_string())))
        }
        "substring" => {
            let s: Vec<char> = astr(0)?.chars().collect();
            let start = xp_num(d, &ev(1)?.unwrap_or(XpVal::Num(1.0))).round();
            let end = ev(2)?.map_or(f64::INFINITY, |v| start + xp_num(d, &v).round());
            let sub: String = s.into_iter().enumerate()
                .filter(|(i, _)| { let p = (*i + 1) as f64; p >= start && p < end })
                .map(|(_, c)| c).collect();
            Ok(XpVal::Str(sub))
        }
        "string-length" => Ok(XpVal::Num(astr(0)?.chars().count() as f64)),
        "normalize-space" => {
            Ok(XpVal::Str(astr(0)?.split_whitespace().collect::<Vec<_>>().join(" ")))
        }
        "translate" => {
            let (src, from, to) = (
                astr(0)?,
                astr(1)?.chars().collect::<Vec<_>>(),
                astr(2)?.chars().collect::<Vec<_>>(),
            );
            let mut out = String::with_capacity(src.len());
            for ch in src.chars() {
                if let Some(idx) = from.iter().position(|&c| c == ch) {
                    if let Some(&r) = to.get(idx) { out.push(r); }
                } else { out.push(ch); }
            }
            Ok(XpVal::Str(out))
        }
        "boolean" => Ok(XpVal::Bool(ev(0)?.is_some_and(|v| xp_bool(&v)))),
        "not" => Ok(XpVal::Bool(!ev(0)?.is_some_and(|v| xp_bool(&v)))),
        "true" => Ok(XpVal::Bool(true)),
        "false" => Ok(XpVal::Bool(false)),
        "number" => Ok(XpVal::Num(match ev(0)? {
            Some(v) => xp_num(d, &v),
            None => xp_num(d, &XpVal::Str(node_str(d, ctx))),
        })),
        "sum" => match ev(0)? {
            Some(XpVal::NodeSet(ns)) => Ok(XpVal::Num(
                ns.iter().map(|n| node_str(d, n).trim().parse::<f64>().unwrap_or(f64::NAN)).sum(),
            )),
            _ => Err("node-set expected".to_string()),
        },
        "floor" => Ok(XpVal::Num(ev(0)?.map_or(f64::NAN, |v| xp_num(d, &v).floor()))),
        "ceiling" => Ok(XpVal::Num(ev(0)?.map_or(f64::NAN, |v| xp_num(d, &v).ceil()))),
        "round" => Ok(XpVal::Num(ev(0)?.map_or(f64::NAN, |v| {
            let n = xp_num(d, &v);
            if n.is_nan() || n.is_infinite() { n } else { (n + 0.5).floor() }
        }))),
        "id" => {
            let mut out = Vec::new();
            for tid in astr(0)?.split_whitespace() {
                if let Some(eid) = d.get_element_by_id_in(root, tid) { out.push(XpNode::Dom(eid)); }
            }
            Ok(XpVal::NodeSet(order_and_dedup(d, root, out)))
        }
        _ => Err(format!("unknown XPath fn '{name}'")),
    }
}

fn eval_expr(
    d: &Document, root: usize, ctx: &XpNode, pos: usize, sz: usize, expr: &Expr,
) -> Result<XpVal, String> {
    match expr {
        Expr::Str(s) => Ok(XpVal::Str(s.clone())),
        Expr::Num(n) => Ok(XpVal::Num(*n)),
        Expr::Call(name, args) => eval_call(d, root, ctx, pos, sz, name, args),
        Expr::Path { abs, steps } => {
            let start = if *abs { vec![XpNode::Dom(root)] } else { vec![ctx.clone()] };
            Ok(XpVal::NodeSet(eval_steps(d, root, start, steps)?))
        }
        Expr::Filter { base, preds, tail } => {
            let XpVal::NodeSet(mut ns) = eval_expr(d, root, ctx, pos, sz, base)?
            else { return Err("node-set expected".to_string()); };
            for pred in preds {
                let nsz = ns.len();
                let mut kept = Vec::with_capacity(nsz);
                for (i, c) in ns.into_iter().enumerate() {
                    let pv = eval_expr(d, root, &c, i + 1, nsz, pred)?;
                    let ok = match pv {
                        XpVal::Num(n) => (n - (i + 1) as f64).abs() == 0.0,
                        ref o => xp_bool(o),
                    };
                    if ok { kept.push(c); }
                }
                ns = kept;
            }
            if let Some(t) = tail { ns = eval_steps(d, root, ns, t)?; }
            Ok(XpVal::NodeSet(ns))
        }
        Expr::Union(a, b) => {
            let (XpVal::NodeSet(mut na), XpVal::NodeSet(nb)) =
                (eval_expr(d, root, ctx, pos, sz, a)?, eval_expr(d, root, ctx, pos, sz, b)?)
            else { return Err("node-set expected".to_string()); };
            na.extend(nb);
            Ok(XpVal::NodeSet(order_and_dedup(d, root, na)))
        }
        Expr::UnaryNeg(e) => Ok(XpVal::Num(-xp_num(d, &eval_expr(d, root, ctx, pos, sz, e)?))),
        Expr::Binary(op, a, b) => match op {
            BinOp::Or => Ok(XpVal::Bool(xp_bool(&eval_expr(d, root, ctx, pos, sz, a)?)
                || xp_bool(&eval_expr(d, root, ctx, pos, sz, b)?))),
            BinOp::And => Ok(XpVal::Bool(xp_bool(&eval_expr(d, root, ctx, pos, sz, a)?)
                && xp_bool(&eval_expr(d, root, ctx, pos, sz, b)?))),
            BinOp::Eq | BinOp::Neq => {
                let va = eval_expr(d, root, ctx, pos, sz, a)?;
                let vb = eval_expr(d, root, ctx, pos, sz, b)?;
                Ok(XpVal::Bool(cmp_eq(d, &va, &vb, matches!(op, BinOp::Eq))))
            }
            _ => {
                let na = xp_num(d, &eval_expr(d, root, ctx, pos, sz, a)?);
                let nb = xp_num(d, &eval_expr(d, root, ctx, pos, sz, b)?);
                Ok(match op {
                    BinOp::Lt => XpVal::Bool(na < nb), BinOp::Le => XpVal::Bool(na <= nb),
                    BinOp::Gt => XpVal::Bool(na > nb), BinOp::Ge => XpVal::Bool(na >= nb),
                    BinOp::Add => XpVal::Num(na + nb), BinOp::Sub => XpVal::Num(na - nb),
                    BinOp::Mul => XpVal::Num(na * nb), BinOp::Div => XpVal::Num(na / nb),
                    BinOp::Mod => XpVal::Num(na % nb), _ => unreachable!(),
                })
            }
        },
    }
}

fn build_xpath_result(
    vm: &mut RegVm, val: XpVal, req_type: i32, reuse: JsWord, d: &Document,
) -> Result<JsWord, JsTrap> {
    let eff_type = if req_type == 0 {
        match &val {
            XpVal::Num(_) => 1, XpVal::Str(_) => 2, XpVal::Bool(_) => 3, XpVal::NodeSet(_) => 4,
        }
    } else if (1..=9).contains(&req_type) {
        req_type
    } else {
        return Err(throw_dom_exception(
            vm, "NotSupportedError", "invalid XPathResult type".to_string(),
        ));
    };
    let (num_v, str_v, bool_v) = (xp_num(d, &val), xp_str(d, &val), xp_bool(&val));
    let nodes = match val { XpVal::NodeSet(ns) => ns, _ => Vec::new() };
    let mut node_words = Vec::with_capacity(nodes.len());
    for n in &nodes {
        node_words.push(match n {
            XpNode::Dom(id) => JsWord::from_elem_id(*id as u32),
            XpNode::Attr(eid, name, v) => build_attr_obj(vm, *eid as u32, name, v)?,
        });
    }
    let single_w = if matches!(eff_type, 8 | 9) {
        node_words.first().copied().unwrap_or(JsWord::NULL)
    } else { JsWord::NULL };
    let snap_len = if matches!(eff_type, 6 | 7) { node_words.len() as i32 } else { 0 };
    let (arr_w, str_w) = (vm.alloc_arr(node_words)?, vm.alloc_str(str_v));
    let reuse_ok = reuse.as_obj_id()
        .is_some_and(|o| get_obj_str_prop(vm, o, KEY_KIND).as_deref() == Some("XPathResult"));
    let res_obj = if reuse_ok { reuse } else {
        let obj = alloc_web_obj(vm, "XPathResult", "XPathResult")?;
        if let Some(cid) = class_id_by_name(vm, "XPathResult") {
            if let Some(poid) = vm.resolve_proto_prop_mut(JsWord::from_class_id(cid))?
                .and_then(|w| w.as_obj_id())
            {
                super::reg_webapi::populate_iface_proto_consts(vm, cid, poid)?;
            }
        }
        obj
    };
    set_obj_props(vm, res_obj, &[
        ("resultType", JsWord::from_int(eff_type)),
        ("numberValue", JsWord::from_f64(num_v)),
        ("stringValue", str_w),
        ("booleanValue", JsWord::from_bool(bool_v)),
        ("singleNodeValue", single_w),
        ("invalidIteratorState", JsWord::FALSE),
        ("snapshotLength", JsWord::from_int(snap_len)),
        (KEY_XP_NODES, arr_w),
        (KEY_XP_IDX, JsWord::from_int(0)),
    ])
}

fn eval_xpath_str(
    vm: &mut RegVm, expr_str: &str, ctx_w: JsWord, type_w: JsWord, reuse: JsWord,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let parsed = match parse_xpath(expr_str) {
        Ok(a) => a,
        Err(m) => return Err(throw_dom_exception(vm, "SyntaxError", m)),
    };
    let req_ty = if type_w == JsWord::UNDEFINED { 0 } else {
        type_w.as_int().unwrap_or_else(|| vm.to_num(type_w) as i64 as i32)
    };
    vm.with_doc_ref(doc, |vm, d| {
        let ctx_id = if ctx_w.as_host() == Some(HostBuiltin::Document) { d.root }
            else if let Some(eid) = ctx_w.as_elem_id() { eid as usize }
            else { return Err(JsTrap::TypeError("XPath evaluate requires Node".to_string())); };
        let root = d.owning_subdoc(ctx_id).unwrap_or(d.root);
        let val = match eval_expr(d, root, &XpNode::Dom(ctx_id), 1, 1, &parsed) {
            Ok(v) => v,
            Err(m) => return Err(throw_dom_exception(vm, "SyntaxError", m)),
        };
        build_xpath_result(vm, val, req_ty, reuse, d)
    })
}

pub(crate) fn try_document_xpath_method(
    vm: &mut RegVm, name: &str, args: &[JsWord], mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    match name {
        "createExpression" => {
            let expr = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            if let Err(m) = parse_xpath(&expr) {
                return Err(throw_dom_exception(vm, "SyntaxError", m));
            }
            let obj = alloc_web_obj(vm, "XPathExpression", "XPathExpression")?;
            let sw = vm.alloc_str(expr);
            vm.set_own_slot_name(obj, KEY_XP_SRC, sw)?;
            Ok(Some(obj))
        }
        "evaluate" => {
            let expr = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            let ctx = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let ty = args.get(3).copied().unwrap_or(JsWord::UNDEFINED);
            let reuse = args.get(4).copied().unwrap_or(JsWord::NULL);
            Ok(Some(eval_xpath_str(vm, &expr, ctx, ty, reuse, doc.as_deref())?))
        }
        _ => Ok(None),
    }
}

pub(super) fn call_xpath_evaluator_method(
    vm: &mut RegVm, _r: JsWord, _o: u32, name: &str, args: &[JsWord], doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    try_document_xpath_method(vm, name, args, doc)?
        .ok_or_else(|| JsTrap::TypeError(format!("unknown XPathEvaluator.{name}")))
}

pub(super) fn call_xpath_expression_method(
    vm: &mut RegVm, _r: JsWord, oid: u32, name: &str, args: &[JsWord], doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name != "evaluate" {
        return Err(JsTrap::TypeError(format!("unknown XPathExpression.{name}")));
    }
    let expr = get_obj_str_prop(vm, oid, KEY_XP_SRC).unwrap_or_default();
    let ctx = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let ty = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    let reuse = args.get(2).copied().unwrap_or(JsWord::NULL);
    eval_xpath_str(vm, &expr, ctx, ty, reuse, doc.as_deref())
}

pub(super) fn call_xpath_result_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let arr_id = vm.get_obj_prop_by_name(oid, KEY_XP_NODES).and_then(|w| w.as_arr_id());
    match name {
        "iterateNext" => {
            let idx = vm.get_obj_prop_by_name(oid, KEY_XP_IDX)
                .and_then(|w| w.as_int()).unwrap_or(0).max(0) as usize;
            let hit = arr_id.and_then(|aid| vm.arrays.get(aid as usize))
                .and_then(|arr| arr.get(idx).copied());
            if let Some(w) = hit {
                vm.set_own_slot_name(recv, KEY_XP_IDX, JsWord::from_int((idx + 1) as i32))?;
                Ok(w)
            } else { Ok(JsWord::NULL) }
        }
        "snapshotItem" => {
            let idx_n = vm.to_num(args.first().copied().unwrap_or(JsWord::UNDEFINED));
            if !idx_n.is_finite() || idx_n < 0.0 || idx_n > u32::MAX as f64 {
                return Ok(JsWord::NULL);
            }
            let item = arr_id.and_then(|aid| vm.arrays.get(aid as usize))
                .and_then(|arr| arr.get(idx_n.trunc() as usize).copied())
                .unwrap_or(JsWord::NULL);
            Ok(item)
        }
        _ => Err(JsTrap::TypeError(format!("unknown XPathResult.{name}"))),
    }
}
