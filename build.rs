use std::{collections::HashMap, env, fmt::Write as _, fs, path::Path};

fn main() {
    let out_dir = env::var("OUT_DIR").unwrap();
    gen_fields(&out_dir);
    if env::var_os("CARGO_FEATURE_VALIDATE").is_some() { gen_schematrons(&out_dir); }
}

fn gen_fields(out_dir: &str) {
    println!("cargo:rerun-if-changed=specs/fields.tsv");
    let raw = fs::read_to_string("specs/fields.tsv").expect("read specs/fields.tsv");

    let mut rows = Vec::new();
    for (lineno, line) in raw.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        let cols: Vec<&str> = line.split('\t').collect();
        assert_eq!(cols.len(), 7, "specs/fields.tsv:{}: expected 7 tab-separated columns, got {}", lineno + 1, cols.len());
        rows.push((cols[0], cols[1], cols[2], parse_profiles(cols[3]), cols[4], cols[5], cols[6]));
    }

    let mut out = String::from("// Auto-generated from specs/fields.tsv by build.rs — do not edit.\n");
    out.push_str("#[derive(Debug, Clone, Copy)]\npub struct FieldSpec {\n");
    out.push_str("    pub scope: &'static str, pub bt: &'static str, pub field: &'static str,\n");
    out.push_str("    pub profiles: u8, pub kind: &'static str, pub cii: &'static str, pub ubl: &'static str,\n}\n\n");
    out.push_str("pub const FIELD_SPECS: &[FieldSpec] = &[\n");
    for (scope, bt, field, prof, kind, cii, ubl) in &rows {
        let _ = writeln!(
            out, "    FieldSpec {{ scope: {scope:?}, bt: {bt:?}, field: {field:?}, profiles: 0x{prof:02X}, kind: {kind:?}, cii: {cii:?}, ubl: {ubl:?} }},"
        );
    }
    out.push_str("];\n\n");

    for (scope, ty) in [
        ("doc", "crate::model::Invoice"), ("preceding", "crate::model::PrecedingInvoice"), ("attachment", "crate::model::Attachment"),
        ("payment", "crate::model::PaymentMeans"), ("tax", "crate::model::TaxBreakdown"), ("allowance", "crate::model::AllowanceCharge"),
        ("line", "crate::model::Line"), ("line_allowance", "crate::model::LineAllowanceCharge"), ("classification", "crate::model::Classification"),
        ("item_attr", "crate::model::ItemAttribute"), ("doc_ext", "crate::model::ExtendedDoc"), ("line_ext", "crate::model::ExtendedLine"),
    ] {
        let _ = writeln!(
            out,
            "#[allow(unused_mut)]\npub fn read_{scope}(node: roxmltree::Node<'_, '_>, syn: Syntax, target: &mut {ty}, mut sources: Option<(&str, &mut std::collections::BTreeMap<String, String>)>) {{"
        );
        for (_, _, field, _, kind, cii, ubl) in rows.iter().filter(|r| r.0 == scope) {
            let path = format!("match syn {{ Syntax::Cii => {cii:?}, Syntax::Ubl => {ubl:?} }}");
            let code = gen_read(field, kind, &path);
            if *ubl == "-" { let _ = writeln!(out, "    if syn == Syntax::Cii {{ {code} }}"); } else { let _ = writeln!(out, "    {code}"); }
        }
        out.push_str("}\n\n");

        let _ = writeln!(out, "#[allow(unused_variables)]\npub fn write_{scope}(src: &{ty}, syn: Syntax, cur: &str, profile_mask: u8, root: &mut XmlNode) {{");
        for (_, _, field, prof, kind, cii, ubl) in rows.iter().filter(|r| r.0 == scope) {
            let path = format!("match syn {{ Syntax::Cii => {cii:?}, Syntax::Ubl => {ubl:?} }}");
            let code = gen_write(field, kind, &path, *prof);
            if *ubl == "-" { let _ = writeln!(out, "    if syn == Syntax::Cii {{ {code} }}"); } else { let _ = writeln!(out, "    {code}"); }
        }
        out.push_str("}\n\n");
    }

    fs::write(Path::new(out_dir).join("fields_gen.rs"), out).expect("write fields_gen.rs");
}

fn parse_profiles(s: &str) -> u8 {
    if s == "ALL" { return 0x3F; }
    let mut m = 0u8;
    for p in s.split('|') {
        m |= match p.trim() {
            "MIN" => 1 << 0, "BWL" => 1 << 1, "BAS" => 1 << 2, "EN" => 1 << 3, "EXT" => 1 << 4, "XR" => 1 << 5,
            other => panic!("unknown profile token in fields.tsv: {other}")
        };
    }
    m
}

fn gen_read(field: &str, kind: &str, path: &str) -> String {
    let rec = |attr: &str| format!("if let Some((p, ref mut out)) = sources {{ record_src(out, p, {field:?}, node, {path}, {attr}); }}");
    if let Some(attr) = kind.strip_prefix("attr(").and_then(|s| s.strip_suffix(')')) {
        return format!("if let Some(v) = get_attr(node, {path}, {attr:?}) {{ target.{field} = v; {} }}", rec(&format!("Some({attr:?})")));
    }
    if let Some(attr) = kind.strip_prefix("opt_attr(").and_then(|s| s.strip_suffix(')')) {
        return format!("if let Some(v) = get_attr(node, {path}, {attr:?}) {{ target.{field} = Some(v); {} }}", rec(&format!("Some({attr:?})")));
    }
    let r = rec("None");
    match kind {
        "str" => format!("if let Some(v) = get_text(node, {path}) {{ target.{field} = v; {r} }}"),
        "opt" => format!("if let Some(v) = get_text(node, {path}) {{ target.{field} = Some(v); {r} }}"),
        "opt_raw" => format!("if let Some(v) = get_raw_text(node, {path}) {{ target.{field} = Some(v); {r} }}"),
        "date" => format!("if let Some(v) = get_text(node, {path}) {{ target.{field} = norm_date(&v); {r} }}"),
        "opt_date" => format!("if let Some(v) = get_text(node, {path}) {{ target.{field} = Some(norm_date(&v)); {r} }}"),
        "dec" | "dec_cur" => format!("if let Some(v) = get_dec(node, {path}) {{ target.{field} = v; {r} }}"),
        "opt_dec" | "opt_dec_cur" | "opt_dec_cur_both" => format!("if let Some(v) = get_dec(node, {path}) {{ target.{field} = Some(v); {r} }}"),
        other => panic!("unsupported kind in fields.tsv: {other}"),
    }
}

fn gen_write(field: &str, kind: &str, path: &str, prof: u8) -> String {
    let guard = format!("(profile_mask & 0x{prof:02X}) != 0");
    if let Some(attr) = kind.strip_prefix("attr(").and_then(|s| s.strip_suffix(')')) {
        return format!("if {guard} && !src.{field}.is_empty() {{ root.set_attr({path}, {attr:?}, &src.{field}, syn); }}");
    }
    if let Some(attr) = kind.strip_prefix("opt_attr(").and_then(|s| s.strip_suffix(')')) {
        return format!("if {guard} {{ if let Some(v) = &src.{field} {{ root.set_attr({path}, {attr:?}, v, syn); }} }}");
    }
    match kind {
        "str" => format!("if {guard} && !src.{field}.is_empty() {{ root.set_text({path}, &src.{field}, None, syn); }}"),
        "opt" | "opt_raw" => format!("if {guard} {{ if let Some(v) = &src.{field} {{ root.set_text({path}, v, None, syn); }} }}"),
        "date" => format!("if {guard} && !src.{field}.is_empty() {{ let d = fmt_date(&src.{field}, syn); root.set_text({path}, &d, None, syn); }}"),
        "opt_date" => format!("if {guard} {{ if let Some(v) = &src.{field} {{ let d = fmt_date(v, syn); root.set_text({path}, &d, None, syn); }} }}"),
        "dec" => format!("if {guard} {{ root.set_text({path}, &fmt_dec(src.{field}), None, syn); }}"),
        "opt_dec" => format!("if {guard} {{ if let Some(v) = src.{field} {{ root.set_text({path}, &fmt_dec(v), None, syn); }} }}"),
        "dec_cur" => format!("if {guard} {{ let c = (syn == Syntax::Ubl).then_some(cur); root.set_text({path}, &fmt_dec(src.{field}), c, syn); }}"),
        "opt_dec_cur" => format!(
            "if {guard} {{ if let Some(v) = src.{field} {{ let c = (syn == Syntax::Ubl).then_some(cur); root.set_text({path}, &fmt_dec(v), c, syn); }} }}"
        ),
        "opt_dec_cur_both" => format!("if {guard} {{ if let Some(v) = src.{field} {{ root.set_text({path}, &fmt_dec(v), Some(cur), syn); }} }}"),
        other => panic!("unsupported kind in fields.tsv: {other}"),
    }
}

// --- Build-Time ISO Schematron (.sch) Precompiler ---

struct XslFn { qname: String, params: Vec<String>, body: String }
struct Pat { id: String, lets: Vec<(String, String)>, rules: Vec<RuleDef> }
struct RuleDef { context: String, lets: Vec<(String, String)>, asserts: Vec<AssertDef> }
struct AssertDef { id: String, test: String, is_warning: bool, message: String, is_report: bool }

fn gen_schematrons(out_dir: &str) {
    let specs: &[(&str, &str, Option<&str>, Option<&str>)] = &[
        ("EN16931_CII", "en16931-cii.sch", None, None), ("EN16931_UBL", "en16931-ubl.sch", None, None),
        ("XR_CII", "xrechnung-cii.sch", Some("xrechnung-common.sch"), None), ("XR_UBL", "xrechnung-ubl.sch", Some("xrechnung-common.sch"), None),
        ("ZF_MIN", "zugferd-minimum.sch", None, Some("zugferd-minimum-codedb.xml")),
        ("ZF_BWL", "zugferd-basicwl.sch", None, Some("zugferd-basicwl-codedb.xml")), ("ZF_BAS", "zugferd-basic.sch", None, Some("zugferd-basic-codedb.xml")),
        ("ZF_EN", "zugferd-en16931.sch", None, Some("zugferd-en16931-codedb.xml")),
        ("ZF_EXT", "zugferd-extended.sch", None, Some("zugferd-extended-codedb.xml")),
    ];
    println!("cargo:rerun-if-changed=specs/schematron/xrechnung-common.sch");

    let mut out = String::from("// Auto-generated from specs/schematron/*.sch by build.rs — do not edit.\n");
    out.push_str("struct Schema { id: u8, namespaces: &'static [(&'static str, &'static str)], lets: &'static [(&'static str, &'static str)], patterns: &'static [Pattern], codedb: Option<&'static str> }\n");
    out.push_str("struct Pattern { id: &'static str, lets: &'static [(&'static str, &'static str)], rules: &'static [Rule] }\n");
    out.push_str("struct Rule { context: &'static str, select: &'static str, lets: &'static [(&'static str, &'static str)], asserts: &'static [Assert] }\n");
    out.push_str("struct Assert { id: &'static str, test: &'static str, severity: Severity, message: &'static str, is_report: bool }\n\n");

    for (idx, (sym, sch_file, inc_file, cdb_file)) in specs.iter().enumerate() {
        let sch_path = format!("specs/schematron/{sch_file}");
        println!("cargo:rerun-if-changed={sch_path}");
        let xml = fs::read_to_string(&sch_path).unwrap_or_else(|e| panic!("read {sch_path}: {e}"));
        let inc = inc_file.map(|f| fs::read_to_string(format!("specs/schematron/{f}")).unwrap_or_else(|e| panic!("read {f}: {e}")));
        let (ns, lets, fns, pats) = parse_schema(&xml, inc.as_deref());

        let _ = writeln!(out, "static {sym}: Schema = Schema {{ id: {idx},");
        out.push_str("    namespaces: &[");
        for (p, u) in &ns { let _ = write!(out, "({p:?}, {u:?}), "); }
        out.push_str("],\n    lets: &[");
        for (n, e) in &lets {
            let prep = prepare_xpath(e, &fns);
            let _ = write!(out, "({n:?}, {prep:?}), ");
        }
        out.push_str("],\n    patterns: &[\n");
        for pat in &pats {
            let _ = write!(out, "        Pattern {{ id: {:?}, lets: &[", pat.id);
            for (n, e) in &pat.lets {
                let prep = prepare_xpath(e, &fns);
                let _ = write!(out, "({n:?}, {prep:?}), ");
            }
            out.push_str("], rules: &[\n");
            for r in &pat.rules {
                let sel = to_select_xpath(&prepare_xpath(&r.context, &fns));
                let _ = write!(out, "            Rule {{ context: {:?}, select: {:?}, lets: &[", r.context, sel);
                for (n, e) in &r.lets {
                    let prep = prepare_xpath(e, &fns);
                    let _ = write!(out, "({n:?}, {prep:?}), ");
                }
                out.push_str("], asserts: &[\n");
                for a in &r.asserts {
                    let test = format!("boolean({})", prepare_xpath(&a.test, &fns));
                    let sev = if a.is_warning { "Severity::Warning" } else { "Severity::Fatal" };
                    let _ = writeln!(
                        out, "                Assert {{ id: {:?}, test: {:?}, severity: {sev}, message: {:?}, is_report: {} }},",
                        a.id, test, a.message, a.is_report
                    );
                }
                out.push_str("            ] },\n");
            }
            out.push_str("        ] },\n");
        }
        match cdb_file {
            Some(f) => {
                let _ = writeln!(out, "    ], codedb: Some(include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/specs/schematron/{f}\"))) }};\n");
            }
            None => out.push_str("    ], codedb: None };\n\n"),
        }
    }

    fs::write(Path::new(out_dir).join("schematron_gen.rs"), out).expect("write schematron_gen.rs");
}

fn parse_schema(xml: &str, common_inc: Option<&str>) -> (Vec<(String, String)>, Vec<(String, String)>, Vec<XslFn>, Vec<Pat>) {
    let doc = roxmltree::Document::parse(xml).expect("parse schematron XML");
    let mut ns = vec![("xs".to_string(), "http://www.w3.org/2001/XMLSchema".to_string())];
    let (mut lets, mut fns, mut pats) = (Vec::new(), Vec::new(), Vec::new());

    for ch in doc.root_element().children().filter(|n| n.is_element()) {
        match ch.tag_name().name() {
            "ns" => {
                if let (Some(p), Some(u)) = (ch.attribute("prefix"), ch.attribute("uri")) {
                    if !ns.iter().any(|(ep, _)| ep == p) { ns.push((p.into(), u.into())); }
                }
            }
            "let" => { if let (Some(n), Some(v)) = (ch.attribute("name"), ch.attribute("value")) { lets.push((n.into(), v.into())); } }
            "function" => { if let Some(f) = parse_xsl_function(ch) { fns.push(f); } }
            "include" => {
                if let Some(inc) = common_inc {
                    let inc_doc = roxmltree::Document::parse(inc).expect("parse schematron include");
                    let pat = parse_pattern(inc_doc.root_element());
                    if pat.rules.is_empty() { lets.extend(pat.lets); } else { pats.push(pat); }
                }
            }
            "pattern" => {
                let pat = parse_pattern(ch);
                if pat.rules.is_empty() && !pat.lets.is_empty() { lets.extend(pat.lets); } else { pats.push(pat); }
            }
            _ => {}
        }
    }
    (ns, lets, fns, pats)
}

fn parse_pattern(node: roxmltree::Node<'_, '_>) -> Pat {
    let id = node.attribute("id").unwrap_or("").to_string();
    let (mut lets, mut rules) = (Vec::new(), Vec::new());
    for ch in node.children().filter(|n| n.is_element()) {
        match ch.tag_name().name() {
            "let" => { if let (Some(n), Some(v)) = (ch.attribute("name"), ch.attribute("value")) { lets.push((n.into(), v.into())); } }
            "rule" => {
                let context = ch.attribute("context").unwrap_or("").trim().to_string();
                let (mut r_lets, mut asserts) = (Vec::new(), Vec::new());
                for rc in ch.children().filter(|n| n.is_element()) {
                    match rc.tag_name().name() {
                        "let" => { if let (Some(n), Some(v)) = (rc.attribute("name"), rc.attribute("value")) { r_lets.push((n.into(), v.into())); } }
                        "assert" | "report" => {
                            let is_report = rc.tag_name().name() == "report";
                            let id = rc.attribute("id").unwrap_or("").to_string();
                            let test = rc.attribute("test").unwrap_or("true()").trim().to_string();
                            let is_warning = matches!(rc.attribute("flag").unwrap_or("fatal"), "warning" | "information");
                            let message = rc.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect::<String>().split_whitespace()
                                .collect::<Vec<_>>().join(" ");
                            asserts.push(AssertDef { id, test, is_warning, message, is_report });
                        }
                        _ => {}
                    }
                }
                rules.push(RuleDef { context, lets: r_lets, asserts });
            }
            _ => {}
        }
    }
    Pat { id, lets, rules }
}

fn parse_xsl_function(node: roxmltree::Node<'_, '_>) -> Option<XslFn> {
    let qname = node.attribute("name")?.trim().to_string();
    let mut params = Vec::new();
    let body = translate_xsl_body(node, &mut params)?;
    if body.contains(&format!("{qname}(")) { return None; }
    Some(XslFn { qname, params, body })
}

fn translate_xsl_body(node: roxmltree::Node<'_, '_>, params: &mut Vec<String>) -> Option<String> {
    let (mut lets, mut ret) = (Vec::new(), None);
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
                let (mut expr, mut otherwise) = (String::new(), "false()".to_string());
                for br in ch.children().filter(|n| n.is_element()) {
                    match br.tag_name().name() {
                        "when" => {
                            let test = br.attribute("test")?.trim();
                            let then_b = translate_xsl_body(br, &mut Vec::new())?;
                            let _ = write!(expr, "if ({test}) then ({then_b}) else ");
                        }
                        "otherwise" => { otherwise = translate_xsl_body(br, &mut Vec::new())?; }
                        _ => {}
                    }
                }
                let _ = write!(expr, "({otherwise})");
                ret = Some(expr);
            }
            _ => {}
        }
    }
    let mut out = ret?;
    for (n, v) in lets.into_iter().rev() { out = format!("let ${n} := ({v}) return ({out})"); }
    Some(out)
}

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

fn inline_fn_calls(xpath: &str, fns: &[XslFn], depth: usize) -> String {
    if fns.is_empty() || depth == 0 { return xpath.to_string(); }
    let map: HashMap<&str, &XslFn> = fns.iter().map(|f| (f.qname.as_str(), f)).collect();
    let bytes = xpath.as_bytes();
    let (mut out, mut i, mut quote, mut changed) = (String::with_capacity(xpath.len()), 0, None::<u8>, false);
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
                            let _ = write!(out, "({expanded})");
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
    let (mut depth_p, mut depth_b, mut quote, mut args, mut arg_start, mut i) = (0usize, 0usize, None::<u8>, Vec::new(), open_paren + 1, open_paren);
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
