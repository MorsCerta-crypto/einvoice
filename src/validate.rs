use crate::{codec::{self, Syntax}, model::Profile, pdf, schema};
use std::{collections::{HashMap, HashSet}, sync::OnceLock};
use xee_xpath::{Documents, Item, Queries, Query, Sequence, context::{StaticContextBuilder, Variables}};
use xot::xmlname::{NameStrInfo, OwnedName};

const EN16931_CII_SCH: &str = include_str!("../specs/schematron/en16931-cii.sch");
const EN16931_UBL_SCH: &str = include_str!("../specs/schematron/en16931-ubl.sch");
const XR_CII_SCH: &str = include_str!("../specs/schematron/xrechnung-cii.sch");
const XR_UBL_SCH: &str = include_str!("../specs/schematron/xrechnung-ubl.sch");
const XR_COMMON_SCH: &str = include_str!("../specs/schematron/xrechnung-common.sch");
const ZF_MIN_SCH: &str = include_str!("../specs/schematron/zugferd-minimum.sch");
const ZF_MIN_DB: &str = include_str!("../specs/schematron/zugferd-minimum-codedb.xml");
const ZF_BWL_SCH: &str = include_str!("../specs/schematron/zugferd-basicwl.sch");
const ZF_BWL_DB: &str = include_str!("../specs/schematron/zugferd-basicwl-codedb.xml");
const ZF_BAS_SCH: &str = include_str!("../specs/schematron/zugferd-basic.sch");
const ZF_BAS_DB: &str = include_str!("../specs/schematron/zugferd-basic-codedb.xml");
const ZF_EN_SCH: &str = include_str!("../specs/schematron/zugferd-en16931.sch");
const ZF_EN_DB: &str = include_str!("../specs/schematron/zugferd-en16931-codedb.xml");
const ZF_EXT_SCH: &str = include_str!("../specs/schematron/zugferd-extended.sch");
const ZF_EXT_DB: &str = include_str!("../specs/schematron/zugferd-extended-codedb.xml");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity { Fatal, Warning }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding { pub id: String, pub severity: Severity, pub message: String, pub context: String }

#[derive(Debug, Clone, Default)]
pub struct ValidationReport { pub findings: Vec<Finding>, pub rules_checked: usize, pub eval_errors: Vec<String> }

impl ValidationReport {
    pub fn is_valid(&self) -> bool { self.eval_errors.is_empty() && !self.findings.iter().any(|f| f.severity == Severity::Fatal) }
    pub fn fatal_ids(&self) -> Vec<&str> { self.findings.iter().filter(|f| f.severity == Severity::Fatal).map(|f| f.id.as_str()).collect() }
    pub fn warning_ids(&self) -> Vec<&str> { self.findings.iter().filter(|f| f.severity == Severity::Warning).map(|f| f.id.as_str()).collect() }
}

#[derive(Debug, Clone)]
struct Schema { namespaces: Vec<(String, String)>, lets: Vec<(String, String)>, functions: Vec<XslFn>, patterns: Vec<Pattern>, codedb: Option<&'static str> }

#[derive(Debug, Clone)]
struct XslFn { qname: String, params: Vec<String>, body: String }

#[derive(Debug, Clone)]
struct Pattern { id: String, lets: Vec<(String, String)>, rules: Vec<Rule> }

#[derive(Debug, Clone)]
struct Rule { context: String, lets: Vec<(String, String)>, asserts: Vec<Assert> }

#[derive(Debug, Clone)]
struct Assert { id: String, test: String, severity: Severity, message: String, is_report: bool }

/// Validate raw bytes (auto-detects ZUGFeRD PDF, CII XML, or UBL XML) against official Schematrons.
pub fn validate_bytes(data: &[u8]) -> Result<ValidationReport, String> {
    let mut report = ValidationReport::default();
    let xml = if pdf::is_pdf(data) {
        let (xml, carrier_findings) = pdf::extract_and_check_carrier(data)?;
        report.findings.extend(carrier_findings);
        xml
    } else { std::str::from_utf8(data).map_err(|e| format!("Invalid UTF-8: {e}"))?.to_string() };

    let syn = codec::detect_syntax(&xml)?;
    let inv = codec::read_xml(&xml)?;
    let profile = Profile::from_urn(&inv.profile_id);

    if !schema::validate_xml(&xml, profile, &mut report)? { return Ok(report); }

    match (syn, profile) {
        (Syntax::Cii, Profile::XRechnung) => {
            run_schema(en16931_cii(), &xml, &mut report)?;
            run_schema(xr_cii(), &xml, &mut report)?;
            apply_xr_custom_levels(&inv.profile_id, syn, inv.type_code.trim() == "381", &mut report);
        }
        (Syntax::Ubl, Profile::XRechnung) => {
            run_schema(en16931_ubl(), &xml, &mut report)?;
            run_schema(xr_ubl(), &xml, &mut report)?;
            apply_xr_custom_levels(&inv.profile_id, syn, inv.type_code.trim() == "381", &mut report);
        }
        (Syntax::Cii, p) => run_schema(zugferd_schema(p), &xml, &mut report)?,
        (Syntax::Ubl, _) => run_schema(en16931_ubl(), &xml, &mut report)?,
    }

    Ok(report)
}

/// Applies KoSIT XRechnung 3.0.2 scenario `<customLevel>` overrides (CIUS, Extension, CVD).
fn apply_xr_custom_levels(profile_id: &str, syn: Syntax, is_cn: bool, report: &mut ValidationReport) {
    let is_ext = profile_id.contains("extension:xrechnung");
    let is_cvd = profile_id.contains("xrechnung:cvd");
    for f in &mut report.findings {
        let id = f.id.as_str();
        let downgrade = matches!(id, "BR-CL-21" | "BR-CL-23" | "CII-SR-475" | "CII-SR-476")
            || (is_ext && matches!(id, "BR-CL-10" | "BR-CL-11" | "BR-CL-24" | "BR-CL-25" | "BR-CL-26" | "UBL-CR-470" | "UBL-CR-646"))
            || (is_ext && syn == Syntax::Ubl && id == "BR-CO-16") || (is_cvd && id == "BR-CL-13");
        let upgrade = (syn == Syntax::Cii && matches!(id, "CII-SR-452" | "CII-SR-453" | "CII-SR-454" | "CII-SR-465" | "CII-SR-466"))
            || (syn == Syntax::Ubl && !is_ext && (!is_cn || is_cvd) && id == "UBL-CR-646");
        if downgrade { f.severity = Severity::Warning; } else if upgrade { f.severity = Severity::Fatal; }
    }
}

fn en16931_cii() -> &'static Schema {
    static S: OnceLock<Schema> = OnceLock::new();
    S.get_or_init(|| parse_schema(EN16931_CII_SCH, None, None).expect("parse en16931-cii.sch"))
}
fn en16931_ubl() -> &'static Schema {
    static S: OnceLock<Schema> = OnceLock::new();
    S.get_or_init(|| parse_schema(EN16931_UBL_SCH, None, None).expect("parse en16931-ubl.sch"))
}
fn xr_cii() -> &'static Schema {
    static S: OnceLock<Schema> = OnceLock::new();
    S.get_or_init(|| parse_schema(XR_CII_SCH, Some(XR_COMMON_SCH), None).expect("parse xrechnung-cii.sch"))
}
fn xr_ubl() -> &'static Schema {
    static S: OnceLock<Schema> = OnceLock::new();
    S.get_or_init(|| parse_schema(XR_UBL_SCH, Some(XR_COMMON_SCH), None).expect("parse xrechnung-ubl.sch"))
}
fn zugferd_schema(profile: Profile) -> &'static Schema {
    match profile {
        Profile::Minimum => {
            static S: OnceLock<Schema> = OnceLock::new();
            S.get_or_init(|| parse_schema(ZF_MIN_SCH, None, Some(ZF_MIN_DB)).expect("parse zugferd-minimum.sch"))
        }
        Profile::BasicWl => {
            static S: OnceLock<Schema> = OnceLock::new();
            S.get_or_init(|| parse_schema(ZF_BWL_SCH, None, Some(ZF_BWL_DB)).expect("parse zugferd-basicwl.sch"))
        }
        Profile::Basic => {
            static S: OnceLock<Schema> = OnceLock::new();
            S.get_or_init(|| parse_schema(ZF_BAS_SCH, None, Some(ZF_BAS_DB)).expect("parse zugferd-basic.sch"))
        }
        Profile::Extended => {
            static S: OnceLock<Schema> = OnceLock::new();
            S.get_or_init(|| parse_schema(ZF_EXT_SCH, None, Some(ZF_EXT_DB)).expect("parse zugferd-extended.sch"))
        }
        _ => {
            static S: OnceLock<Schema> = OnceLock::new();
            S.get_or_init(|| parse_schema(ZF_EN_SCH, None, Some(ZF_EN_DB)).expect("parse zugferd-en16931.sch"))
        }
    }
}

// --- ISO Schematron (.sch) Parser ---

fn parse_schema(xml: &str, common_inc: Option<&str>, codedb: Option<&'static str>) -> Result<Schema, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("Schematron XML error: {e}"))?;
    let root = doc.root_element();

    let mut namespaces = vec![("xs".to_string(), "http://www.w3.org/2001/XMLSchema".to_string())];
    let mut lets = Vec::new();
    let mut functions = Vec::new();
    let mut patterns = Vec::new();

    for child in root.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "ns" => {
                if let (Some(p), Some(u)) = (child.attribute("prefix"), child.attribute("uri")) {
                    if !namespaces.iter().any(|(ep, _)| ep == p) { namespaces.push((p.into(), u.into())); }
                }
            }
            "let" => { if let (Some(n), Some(v)) = (child.attribute("name"), child.attribute("value")) { lets.push((n.into(), v.into())); } }
            "function" => { if let Some(f) = parse_xsl_function(child) { functions.push(f); } }
            "include" => {
                if let Some(inc) = common_inc {
                    let inc_doc = roxmltree::Document::parse(inc).map_err(|e| format!("Include error: {e}"))?;
                    let pat = parse_pattern(inc_doc.root_element());
                    if pat.rules.is_empty() { lets.extend(pat.lets); } else { patterns.push(pat); }
                }
            }
            "pattern" => {
                let pat = parse_pattern(child);
                if pat.rules.is_empty() && !pat.lets.is_empty() { lets.extend(pat.lets); } else { patterns.push(pat); }
            }
            _ => {}
        }
    }

    Ok(Schema { namespaces, lets, functions, patterns, codedb })
}

fn parse_pattern(node: roxmltree::Node<'_, '_>) -> Pattern {
    let id = node.attribute("id").unwrap_or("").to_string();
    let mut lets = Vec::new();
    let mut rules = Vec::new();
    for ch in node.children().filter(|n| n.is_element()) {
        match ch.tag_name().name() {
            "let" => { if let (Some(n), Some(v)) = (ch.attribute("name"), ch.attribute("value")) { lets.push((n.into(), v.into())); } }
            "rule" => {
                let context = ch.attribute("context").unwrap_or("").trim().to_string();
                let mut r_lets = Vec::new();
                let mut asserts = Vec::new();
                for rc in ch.children().filter(|n| n.is_element()) {
                    match rc.tag_name().name() {
                        "let" => { if let (Some(n), Some(v)) = (rc.attribute("name"), rc.attribute("value")) { r_lets.push((n.into(), v.into())); } }
                        "assert" | "report" => {
                            let is_report = rc.tag_name().name() == "report";
                            let id = rc.attribute("id").unwrap_or("").to_string();
                            let test = rc.attribute("test").unwrap_or("true()").trim().to_string();
                            let severity = match rc.attribute("flag").unwrap_or("fatal") {
                                "warning" | "information" => Severity::Warning, _ => Severity::Fatal
                            };
                            let message = rc.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect::<String>().split_whitespace()
                                .collect::<Vec<_>>().join(" ");
                            asserts.push(Assert { id, test, severity, message, is_report });
                        }
                        _ => {}
                    }
                }
                rules.push(Rule { context, lets: r_lets, asserts });
            }
            _ => {}
        }
    }
    Pattern { id, lets, rules }
}

/// Parses an `<xsl:function>` (`param`/`variable`/`choose`/`sequence`) for direct XPath 3.1 `let`-inlining.
fn parse_xsl_function(node: roxmltree::Node<'_, '_>) -> Option<XslFn> {
    let qname = node.attribute("name")?.trim().to_string();
    let mut params = Vec::new();
    let body = translate_xsl_body(node, &mut params)?;
    if body.contains(&format!("{qname}(")) { return None; }
    Some(XslFn { qname, params, body })
}

fn translate_xsl_body(node: roxmltree::Node<'_, '_>, params: &mut Vec<String>) -> Option<String> {
    let mut lets = Vec::new();
    let mut ret = None;
    for ch in node.children().filter(|n| n.is_element()) {
        match ch.tag_name().name() {
            "param" => { if let Some(n) = ch.attribute("name") { params.push(n.to_string()); } }
            "variable" => {
                let n = ch.attribute("name")?;
                let val = if let Some(sel) = ch.attribute("select") {
                    sel.trim().to_string()
                } else if let Some(seq) = ch.children().find(|c| c.is_element() && c.tag_name().name() == "sequence") {
                    seq.attribute("select")?.trim().to_string()
                } else { format!("'{}'", ch.text().unwrap_or("").replace('\'', "''")) };
                lets.push((n.to_string(), val));
            }
            "sequence" => {
                ret = ch.attribute("select").map(|s| {
                    let s = s.trim();
                    if let Some((lhs, rhs)) = s.split_once(" and ") {
                        if lhs.contains("$XR-IBAN-REGEX") { return format!("if ({lhs}) then ({rhs}) else false()"); }
                    }
                    s.to_string()
                });
            }
            "choose" => {
                let mut expr = String::new();
                let mut otherwise = "false()".to_string();
                for br in ch.children().filter(|n| n.is_element()) {
                    match br.tag_name().name() {
                        "when" => {
                            let test = br.attribute("test")?.trim();
                            let mut dummy = Vec::new();
                            let then_b = translate_xsl_body(br, &mut dummy)?;
                            expr.push_str(&format!("if ({test}) then ({then_b}) else "));
                        }
                        "otherwise" => {
                            let mut dummy = Vec::new();
                            otherwise = translate_xsl_body(br, &mut dummy)?;
                        }
                        _ => {}
                    }
                }
                expr.push_str(&format!("({otherwise})"));
                ret = Some(expr);
            }
            _ => {}
        }
    }
    let mut out = ret?;
    for (n, v) in lets.into_iter().rev() { out = format!("let ${n} := ({v}) return ({out})"); }
    Some(out)
}

// --- Pure-Rust XPath 2.0/3.1 Schematron Executor (`xee-xpath`) ---

fn run_schema(schema: &Schema, xml: &str, report: &mut ValidationReport) -> Result<(), String> {
    let mut docs = Documents::new();
    let iri = "http://einvoice.local/doc.xml".try_into().unwrap();
    let doc_handle = docs.add_string(iri, xml).map_err(|e| format!("XEE XML parse error: {e}"))?;
    let doc_node = docs.document_node(doc_handle).ok_or("missing document node")?;

    // 1. Evaluate global <let> bindings in order (each can depend on earlier <let>s)
    let mut global_vars = Variables::new();
    if let Some(cdb_xml) = schema.codedb {
        let cdb_iri = "http://einvoice.local/codedb.xml".try_into().unwrap();
        let cdb_handle = docs.add_string(cdb_iri, cdb_xml).map_err(|e| format!("XEE codedb error: {e}"))?;
        let cdb_node = docs.document_node(cdb_handle).ok_or("missing codedb node")?;
        global_vars.insert(var_key("__codedb"), Sequence::from(Item::Node(cdb_node)));
    }
    for (name, expr) in &schema.lets {
        let prepared = prepare_xpath(expr, &schema.functions);
        match eval_sequence(&mut docs, doc_node, &schema.namespaces, &global_vars, &prepared) {
            Ok(seq) => { global_vars.insert(var_key(name), seq); } Err(e) => report.eval_errors.push(format!("global let ${name}: {e}"))
        }
    }

    // 2. Execute each <pattern> (ISO Schematron: first matching <rule> per node wins!)
    for pat in &schema.patterns {
        let mut pat_vars = global_vars.clone();
        for (name, expr) in &pat.lets {
            let prepared = prepare_xpath(expr, &schema.functions);
            if let Ok(seq) = eval_sequence(&mut docs, doc_node, &schema.namespaces, &pat_vars, &prepared) { pat_vars.insert(var_key(name), seq); }
        }

        let mut fired: HashSet<xot::Node> = HashSet::new();
        for rule in &pat.rules {
            let ctx_xpath = to_select_xpath(&prepare_xpath(&rule.context, &schema.functions));
            let matched_nodes = match eval_nodes(&mut docs, doc_node, &schema.namespaces, &pat_vars, &ctx_xpath) {
                Ok(nodes) => nodes, Err(e) => { report.eval_errors.push(format!("pattern {} rule `{}`: {e}", pat.id, rule.context)); continue; }
            };

            for node in matched_nodes {
                if !fired.insert(node) { continue; }
                let mut rule_vars = pat_vars.clone();
                for (name, expr) in &rule.lets {
                    let prepared = prepare_xpath(expr, &schema.functions);
                    match eval_sequence(&mut docs, node, &schema.namespaces, &rule_vars, &prepared) {
                        Ok(seq) => { rule_vars.insert(var_key(name), seq); } Err(e) => report.eval_errors.push(format!("rule let ${name}: {e}"))
                    }
                }

                for assert in &rule.asserts {
                    report.rules_checked += 1;
                    let test_expr = format!("boolean({})", prepare_xpath(&assert.test, &schema.functions));
                    match eval_bool(&mut docs, node, &schema.namespaces, &rule_vars, &test_expr) {
                        Ok(res) if res == assert.is_report => report.findings.push(Finding { id: assert.id.clone(), severity: assert.severity,
                            message: assert.message.clone(), context: rule.context.clone() }), Ok(_) => {}
                        Err(e) => report.eval_errors.push(format!("assert {}: {e}", assert.id))
                    }
                }
            }
        }
    }

    Ok(())
}

fn var_key(name: &str) -> OwnedName { OwnedName::new(name.to_string(), String::new(), String::new()) }

fn build_static_ctx(namespaces: &[(String, String)], vars: &Variables) -> xee_xpath::context::StaticContext {
    let mut sb = StaticContextBuilder::default();
    for (p, u) in namespaces { sb.add_namespace(p.as_str(), u.as_str()); }
    let mut names: Vec<OwnedName> = vars.keys().cloned().collect();
    names.sort_by(|a, b| a.local_name().cmp(b.local_name()));
    sb.variable_names(names);
    sb.build()
}

fn eval_sequence(docs: &mut Documents, ctx_node: xot::Node, namespaces: &[(String, String)], vars: &Variables, xpath: &str) -> Result<Sequence, String> {
    use std::cell::RefCell;
    thread_local! {
        static CACHE: RefCell<HashMap<(u64, String), xee_xpath::query::SequenceQuery>> = RefCell::new(HashMap::new());
    }
    let key = (ctx_hash(namespaces, vars), xpath.to_string());
    let q = CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if let Some(q) = map.get(&key) { return Ok(q.clone()); }
        let sc = build_static_ctx(namespaces, vars);
        let q = Queries::default().sequence_with_context(xpath, sc).map_err(|e| format!("{e:?}"))?;
        map.insert(key, q.clone());
        Ok::<_, String>(q)
    })?;
    q.execute_build_context(docs, |b| {
        b.context_node(ctx_node);
        b.variables(vars.clone());
    }).map_err(|e| format!("{e:?}"))
}

fn eval_nodes(docs: &mut Documents, ctx_node: xot::Node, namespaces: &[(String, String)], vars: &Variables, xpath: &str) -> Result<Vec<xot::Node>, String> {
    let seq = eval_sequence(docs, ctx_node, namespaces, vars, xpath)?;
    Ok(seq.iter().filter_map(|item| match item { Item::Node(n) => Some(n), _ => None }).collect())
}

fn eval_bool(docs: &mut Documents, ctx_node: xot::Node, namespaces: &[(String, String)], vars: &Variables, xpath: &str) -> Result<bool, String> {
    let seq = eval_sequence(docs, ctx_node, namespaces, vars, xpath)?;
    match seq.iter().next() { Some(item) => item.try_into_value::<bool>().map_err(|e| format!("{e:?}")), None => Ok(false) }
}

fn ctx_hash(namespaces: &[(String, String)], vars: &Variables) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    namespaces.hash(&mut h);
    let mut vnames: Vec<&str> = vars.keys().map(|k| k.local_name()).collect();
    vnames.sort_unstable();
    vnames.hash(&mut h);
    h.finish()
}

/// Normalizes `xee-xpath` 0.1.5 edge cases (`normalize-space()` -> `normalize-space(.)`, multi-node predicate) and inlines `<xsl:function>` calls.
fn prepare_xpath(xpath: &str, fns: &[XslFn]) -> String {
    let mut s = xpath.replace("normalize-space()", "normalize-space(.)").replace("[cac:TaxSubtotal]", "[exists(cac:TaxSubtotal)]");
    let mut i = 0;
    while let Some(rel) = s[i..].find("document('") {
        let pos = i + rel;
        let Some(close) = s[pos + 10..].find("')") else { break };
        if s[pos + 10..pos + 10 + close].ends_with("_codedb.xml") {
            s.replace_range(pos..pos + 10 + close + 2, "$__codedb");
            i = pos + 9;
        } else { i = pos + 10 + close + 2; }
    }
    inline_fn_calls(&s, fns, 3)
}

/// Converts XSLT match patterns (`a | b`, `ram:X/ram:Y`) into XPath selection queries (`//a | //b`).
fn to_select_xpath(pattern: &str) -> String {
    let mut parts = Vec::new();
    let (mut depth_br, mut depth_pa, mut quote, mut start) = (0usize, 0usize, None::<char>, 0usize);
    for (i, ch) in pattern.char_indices() {
        if let Some(q) = quote { if ch == q { quote = None; } continue; }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '[' => depth_br += 1,
            ']' => depth_br = depth_br.saturating_sub(1),
            '(' => depth_pa += 1,
            ')' => depth_pa = depth_pa.saturating_sub(1),
            '|' if depth_br == 0 && depth_pa == 0 => {
                parts.push(pattern[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(pattern[start..].trim());
    parts.into_iter().filter(|p| !p.is_empty()).map(|p| if p.starts_with('/') { p.to_string() } else { format!("//{p}") }).collect::<Vec<_>>().join(" | ")
}

/// Macro-inlines `<xsl:function>` calls (`u:slack(a,b,c)`) as pure XPath 3.1 `let` expressions.
fn inline_fn_calls(xpath: &str, fns: &[XslFn], depth: usize) -> String {
    if fns.is_empty() || depth == 0 { return xpath.to_string(); }
    let map: HashMap<&str, &XslFn> = fns.iter().map(|f| (f.qname.as_str(), f)).collect();
    let bytes = xpath.as_bytes();
    let mut out = String::with_capacity(xpath.len());
    let mut i = 0;
    let mut quote = None::<u8>;
    let mut changed = false;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            out.push(b as char);
            if b == q { quote = None; }
            i += 1;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b':' | b'_' | b'-')) { i += 1; }
            let ident = &xpath[start..i];
            if i < bytes.len() && bytes[i] == b'(' {
                if let Some(func) = map.get(ident) {
                    if let Some((args, next_i)) = parse_call_args(xpath, i) {
                        if args.len() == func.params.len() {
                            changed = true;
                            let mut expanded = format!("({})", func.body);
                            for (p, a) in func.params.iter().zip(args.iter()).rev() { expanded = format!("let ${p} := ({a}) return ({expanded})"); }
                            out.push('(');
                            out.push_str(&expanded);
                            out.push(')');
                            i = next_i;
                            continue;
                        }
                    }
                }
            }
            out.push_str(ident);
            continue;
        }
        let ch = xpath[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    if changed { inline_fn_calls(&out, fns, depth - 1) } else { out }
}

fn parse_call_args(s: &str, open_paren: usize) -> Option<(Vec<&str>, usize)> {
    let bytes = s.as_bytes();
    let (mut depth_p, mut depth_b, mut quote) = (0usize, 0usize, None::<u8>);
    let mut args = Vec::new();
    let mut arg_start = open_paren + 1;
    let mut i = open_paren;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q { quote = None; }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'(' => depth_p += 1,
            b')' => {
                depth_p -= 1;
                if depth_p == 0 {
                    let tail = s[arg_start..i].trim();
                    if !tail.is_empty() || !args.is_empty() { args.push(tail); }
                    return Some((args, i + 1));
                }
            }
            b'[' => depth_b += 1,
            b']' => depth_b = depth_b.saturating_sub(1),
            b',' if depth_p == 1 && depth_b == 0 => {
                args.push(s[arg_start..i].trim());
                arg_start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}
