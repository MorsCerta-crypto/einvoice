use crate::{Error, codec::{self, Syntax}, model::Profile, pdf, schema};
use std::collections::{HashMap, HashSet};
use xee_xpath::{Documents, Item, Queries, Query, Sequence, context::{StaticContextBuilder, Variables}};
use xot::xmlname::{NameStrInfo, OwnedName};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Severity { Fatal, Warning }

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Finding { pub id: String, pub severity: Severity, pub message: String, pub context: String }

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct ValidationReport {
    pub findings: Vec<Finding>, pub rules_checked: usize, pub eval_errors: Vec<String>, pub profile: Option<String>, pub syntax: Option<String>,
    pub ruleset_version: Option<String>
}

impl ValidationReport {
    pub fn is_valid(&self) -> bool { self.eval_errors.is_empty() && !self.findings.iter().any(|f| f.severity == Severity::Fatal) }
    pub fn fatal_ids(&self) -> Vec<&str> { self.findings.iter().filter(|f| f.severity == Severity::Fatal).map(|f| f.id.as_str()).collect() }
    pub fn warning_ids(&self) -> Vec<&str> { self.findings.iter().filter(|f| f.severity == Severity::Warning).map(|f| f.id.as_str()).collect() }
}

include!(concat!(env!("OUT_DIR"), "/schematron_gen.rs"));

/// Validate raw bytes (auto-detects ZUGFeRD PDF, CII XML, or UBL XML) against official XSD + Schematrons.
pub fn validate_bytes(data: &[u8]) -> crate::Result<ValidationReport> {
    let mut report = ValidationReport::default();
    let xml = if pdf::is_pdf(data) {
        let (xml, carrier_findings) = pdf::extract_and_check_carrier(data)?;
        report.findings.extend(carrier_findings);
        xml
    } else { std::str::from_utf8(data).map_err(|e| Error::Xml(format!("Invalid UTF-8: {e}")))?.to_string() };

    let syn = codec::detect_syntax(&xml)?;
    let inv = codec::read_xml(&xml)?;
    let profile = Profile::from_urn(&inv.profile_id);
    report.profile = Some(profile.fx_level().to_string());
    report.syntax = Some(match syn { Syntax::Cii => "CII", Syntax::Ubl => "UBL" }.to_string());
    report.ruleset_version = Some(match (syn, profile) {
        (_, Profile::XRechnung) => "KoSIT XRechnung 3.0.2 / EN 16931", (Syntax::Cii, _) => "Factur-X / ZUGFeRD 1.0 / EN 16931",
        (Syntax::Ubl, _) => "EN 16931 UBL"
    }.to_string());

    if !schema::validate_xml(&xml, profile, &mut report)? { return Ok(report); }

    match (syn, profile) {
        (Syntax::Cii, Profile::XRechnung) => {
            run_schema(&EN16931_CII, &xml, &mut report)?;
            run_schema(&XR_CII, &xml, &mut report)?;
            apply_xr_custom_levels(&inv.profile_id, syn, inv.type_code.trim() == "381", &mut report);
        }
        (Syntax::Ubl, Profile::XRechnung) => {
            run_schema(&EN16931_UBL, &xml, &mut report)?;
            run_schema(&XR_UBL, &xml, &mut report)?;
            apply_xr_custom_levels(&inv.profile_id, syn, inv.type_code.trim() == "381", &mut report);
        }
        (Syntax::Cii, p) => run_schema(zugferd_schema(p), &xml, &mut report)?,
        (Syntax::Ubl, _) => run_schema(&EN16931_UBL, &xml, &mut report)?,
    }

    Ok(report)
}

fn zugferd_schema(profile: Profile) -> &'static Schema {
    match profile { Profile::Minimum => &ZF_MIN, Profile::BasicWl => &ZF_BWL, Profile::Basic => &ZF_BAS, Profile::Extended => &ZF_EXT, _ => &ZF_EN }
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

// --- Pure-Rust XPath 2.0/3.1 Schematron Executor (`xee-xpath`) ---

fn run_schema(schema: &'static Schema, xml: &str, report: &mut ValidationReport) -> crate::Result<()> {
    let mut docs = Documents::new();
    let iri = "http://einvoice.local/doc.xml".try_into().unwrap();
    let doc_handle = docs.add_string(iri, xml).map_err(|e| Error::Xml(format!("XEE XML parse error: {e}")))?;
    let doc_node = docs.document_node(doc_handle).ok_or_else(|| Error::Validation("missing document node".into()))?;

    let mut global_vars = Variables::new();
    if let Some(cdb_xml) = schema.codedb {
        let cdb_iri = "http://einvoice.local/codedb.xml".try_into().unwrap();
        let cdb_handle = docs.add_string(cdb_iri, cdb_xml).map_err(|e| Error::Validation(format!("XEE codedb error: {e}")))?;
        let cdb_node = docs.document_node(cdb_handle).ok_or_else(|| Error::Validation("missing codedb node".into()))?;
        global_vars.insert(var_key("__codedb"), Sequence::from(Item::Node(cdb_node)));
    }
    for &(name, expr) in schema.lets {
        match eval_sequence(&mut docs, doc_node, schema, &global_vars, expr) {
            Ok(seq) => { global_vars.insert(var_key(name), seq); } Err(e) => report.eval_errors.push(format!("global let ${name}: {e}"))
        }
    }

    for pat in schema.patterns {
        let mut pat_vars = global_vars.clone();
        for &(name, expr) in pat.lets {
            if let Ok(seq) = eval_sequence(&mut docs, doc_node, schema, &pat_vars, expr) { pat_vars.insert(var_key(name), seq); }
        }

        let mut fired: HashSet<xot::Node> = HashSet::new();
        for rule in pat.rules {
            let matched_nodes = match eval_nodes(&mut docs, doc_node, schema, &pat_vars, rule.select) {
                Ok(nodes) => nodes, Err(e) => { report.eval_errors.push(format!("pattern {} rule `{}`: {e}", pat.id, rule.context)); continue; }
            };

            for node in matched_nodes {
                if !fired.insert(node) { continue; }
                let mut rule_vars = pat_vars.clone();
                for &(name, expr) in rule.lets {
                    match eval_sequence(&mut docs, node, schema, &rule_vars, expr) {
                        Ok(seq) => { rule_vars.insert(var_key(name), seq); } Err(e) => report.eval_errors.push(format!("rule let ${name}: {e}"))
                    }
                }

                for assert in rule.asserts {
                    report.rules_checked += 1;
                    match eval_bool(&mut docs, node, schema, &rule_vars, assert.test) {
                        Ok(res) if res == assert.is_report => {
                            let context = node_xpath(&docs, node, rule.context);
                            report.findings.push(Finding { id: assert.id.into(), severity: assert.severity, message: assert.message.into(), context });
                        }
                        Ok(_) => {}
                        Err(e) => report.eval_errors.push(format!("assert {}: {e}", assert.id)),
                    }
                }
            }
        }
    }

    Ok(())
}

fn node_xpath(docs: &Documents, node: xot::Node, fallback: &str) -> String {
    let xot = docs.xot();
    let mut parts = Vec::new();
    for anc in xot.ancestors(node) {
        let Some(el) = xot.element(anc) else { continue };
        let name = el.name();
        let local = xot.local_name_str(name);
        let idx = xot.parent(anc).and_then(|p| {
            let (mut same, mut pos) = (0usize, 0usize);
            for c in xot.children(p) { if xot.element(c).is_some_and(|e| e.name() == name) { same += 1; if c == anc { pos = same; } } }
            (same > 1).then_some(pos)
        });
        parts.push(match idx { Some(i) => format!("{local}[{i}]"), None => local.to_string() });
    }
    if parts.is_empty() { return fallback.into(); }
    parts.reverse();
    format!("/{}", parts.join("/"))
}

fn var_key(name: &str) -> OwnedName { OwnedName::new(name.to_string(), String::new(), String::new()) }

fn build_static_ctx(namespaces: &[(&str, &str)], vars: &Variables) -> xee_xpath::context::StaticContext {
    let mut sb = StaticContextBuilder::default();
    for &(p, u) in namespaces { sb.add_namespace(p, u); }
    let mut names: Vec<OwnedName> = vars.keys().cloned().collect();
    names.sort_by(|a, b| a.local_name().cmp(b.local_name()));
    sb.variable_names(names);
    sb.build()
}

fn eval_sequence(docs: &mut Documents, ctx_node: xot::Node, schema: &'static Schema, vars: &Variables, xpath: &'static str) -> Result<Sequence, String> {
    use std::cell::RefCell;
    thread_local! {
        static CACHE: RefCell<HashMap<(u64, usize, usize), xee_xpath::query::SequenceQuery>> = RefCell::new(HashMap::new());
    }
    let key = (ctx_hash(schema.id, vars), xpath.as_ptr() as usize, xpath.len());
    let q = CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if let Some(q) = map.get(&key) { return Ok(q.clone()); }
        let sc = build_static_ctx(schema.namespaces, vars);
        let q = Queries::default().sequence_with_context(xpath, sc).map_err(|e| format!("{e:?}"))?;
        map.insert(key, q.clone());
        Ok::<_, String>(q)
    })?;
    q.execute_build_context(docs, |b| {
        b.context_node(ctx_node);
        b.variables(vars.clone());
    }).map_err(|e| format!("{e:?}"))
}

fn eval_nodes(docs: &mut Documents, ctx_node: xot::Node, schema: &'static Schema, vars: &Variables, xpath: &'static str) -> Result<Vec<xot::Node>, String> {
    let seq = eval_sequence(docs, ctx_node, schema, vars, xpath)?;
    Ok(seq.iter().filter_map(|item| match item { Item::Node(n) => Some(n), _ => None }).collect())
}

fn eval_bool(docs: &mut Documents, ctx_node: xot::Node, schema: &'static Schema, vars: &Variables, xpath: &'static str) -> Result<bool, String> {
    let seq = eval_sequence(docs, ctx_node, schema, vars, xpath)?;
    match seq.iter().next() { Some(item) => item.try_into_value::<bool>().map_err(|e| format!("{e:?}")), None => Ok(false) }
}

fn ctx_hash(schema_id: u8, vars: &Variables) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    schema_id.hash(&mut h);
    let mut vnames: Vec<&str> = vars.keys().map(|k| k.local_name()).collect();
    vnames.sort_unstable();
    vnames.hash(&mut h);
    h.finish()
}
