use std::{env, fs, path::Path};

fn main() {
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
        out.push_str(&format!(
            "    FieldSpec {{ scope: {scope:?}, bt: {bt:?}, field: {field:?}, profiles: 0x{prof:02X}, kind: {kind:?}, cii: {cii:?}, ubl: {ubl:?} }},\n"
        ));
    }
    out.push_str("];\n\n");

    for (scope, ty) in [
        ("doc", "crate::model::Invoice"), ("preceding", "crate::model::PrecedingInvoice"), ("attachment", "crate::model::Attachment"),
        ("payment", "crate::model::PaymentMeans"), ("tax", "crate::model::TaxBreakdown"), ("allowance", "crate::model::AllowanceCharge"),
        ("line", "crate::model::Line"), ("line_allowance", "crate::model::LineAllowanceCharge"), ("classification", "crate::model::Classification"),
        ("item_attr", "crate::model::ItemAttribute"), ("doc_ext", "crate::model::ExtendedDoc"), ("line_ext", "crate::model::ExtendedLine"),
    ] {
        // Generate read function
        out.push_str(&format!("pub fn read_{scope}(node: roxmltree::Node<'_, '_>, syn: Syntax, target: &mut {ty}) {{\n"));
        for (s, _bt, field, _prof, kind, cii, ubl) in rows.iter().filter(|r| r.0 == scope) {
            let _ = s;
            let path = format!("match syn {{ Syntax::Cii => {cii:?}, Syntax::Ubl => {ubl:?} }}");
            let code = gen_read(field, kind, &path);
            if *ubl == "-" { out.push_str(&format!("    if syn == Syntax::Cii {{ {code} }}\n")); } else { out.push_str(&format!("    {code}\n")); }
        }
        out.push_str("}\n\n");

        // Generate write function
        out.push_str(&format!(
            "#[allow(unused_variables)]\npub fn write_{scope}(src: &{ty}, syn: Syntax, cur: &str, profile_mask: u8, root: &mut XmlNode) {{\n"
        ));
        for (_s, _bt, field, prof, kind, cii, ubl) in rows.iter().filter(|r| r.0 == scope) {
            let path = format!("match syn {{ Syntax::Cii => {cii:?}, Syntax::Ubl => {ubl:?} }}");
            let code = gen_write(field, kind, &path, *prof);
            if *ubl == "-" { out.push_str(&format!("    if syn == Syntax::Cii {{ {code} }}\n")); } else { out.push_str(&format!("    {code}\n")); }
        }
        out.push_str("}\n\n");
    }

    let dst = Path::new(&env::var("OUT_DIR").unwrap()).join("fields_gen.rs");
    fs::write(dst, out).expect("write fields_gen.rs");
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
    if let Some(attr) = kind.strip_prefix("attr(").and_then(|s| s.strip_suffix(')')) {
        return format!("if let Some(v) = get_attr(node, {path}, {attr:?}) {{ target.{field} = v; }}");
    }
    if let Some(attr) = kind.strip_prefix("opt_attr(").and_then(|s| s.strip_suffix(')')) {
        return format!("if let Some(v) = get_attr(node, {path}, {attr:?}) {{ target.{field} = Some(v); }}");
    }
    match kind {
        "str" => format!("if let Some(v) = get_text(node, {path}) {{ target.{field} = v; }}"),
        "opt" => format!("if let Some(v) = get_text(node, {path}) {{ target.{field} = Some(v); }}"),
        "opt_raw" => format!("if let Some(v) = get_raw_text(node, {path}) {{ target.{field} = Some(v); }}"),
        "date" => format!("if let Some(v) = get_text(node, {path}) {{ target.{field} = norm_date(&v); }}"),
        "opt_date" => format!("if let Some(v) = get_text(node, {path}) {{ target.{field} = Some(norm_date(&v)); }}"),
        "dec" | "dec_cur" => format!("if let Some(v) = get_dec(node, {path}) {{ target.{field} = v; }}"),
        "opt_dec" | "opt_dec_cur" | "opt_dec_cur_both" => { format!("if let Some(v) = get_dec(node, {path}) {{ target.{field} = Some(v); }}") }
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
