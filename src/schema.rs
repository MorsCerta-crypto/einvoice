//! Compact pure-Rust XSD structural & lexical validator for CII D16B, Factur-X 1.09.2, and UBL 2.1.

use crate::model::Profile;
use crate::validate::{Finding, Severity, ValidationReport};

#[derive(Clone, Copy, PartialEq, Eq)]
enum BaseKind { Any, Decimal, Date, Time, DateTime, Boolean, Base64 }

#[derive(Clone, Copy, PartialEq, Eq)]
enum ContentKind { Sequence, Choice, Leaf(BaseKind), AnyXml }

include!("../specs/xsd_grammar.rs");

const XSI_NS: &str = "http://www.w3.org/2001/XMLSchema-instance";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// Validate XML structure, element ordering, cardinality, attributes, and XSD lexical base types.
/// Returns `Ok(true)` if structurally valid, or `Ok(false)` after recording `XSD-*` fatal findings.
pub fn validate_xml(xml: &str, profile: Profile, report: &mut ValidationReport) -> Result<bool, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("XML parse error: {e}"))?;
    let root = doc.root_element();
    let (exp_ns, exp_name, root_ty) = select_root(root.tag_name().name(), profile);

    let before = report.findings.len();
    let r_ns = root.tag_name().namespace().unwrap_or("");
    let r_name = root.tag_name().name();
    if r_ns != NS_TABLE[exp_ns as usize] || r_name != exp_name {
        push_err(report, "XSD-ROOT", &format!("/{r_name}"), format!("Expected {{{}}}{exp_name}, found {{{r_ns}}}{r_name}.", NS_TABLE[exp_ns as usize]));
        return Ok(false);
    }

    let mut path = vec![r_name];
    validate_node(root, root_ty, &mut path, report);
    Ok(report.findings.len() == before)
}

fn select_root(local: &str, profile: Profile) -> (u16, &'static str, u16) {
    match local {
        "Invoice" => ROOT_UBL_INV,
        "CreditNote" => ROOT_UBL_CN,
        _ => match profile {
            Profile::XRechnung => ROOT_CII_D16B, Profile::Minimum => ROOT_FX_MIN, Profile::BasicWl => ROOT_FX_BWL, Profile::Basic => ROOT_FX_BAS,
            Profile::Extended => ROOT_FX_EXT, Profile::En16931 => ROOT_FX_EN
        },
    }
}

fn validate_node<'a>(node: roxmltree::Node<'a, 'a>, ty_idx: u16, path: &mut Vec<&'a str>, report: &mut ValidationReport) {
    let (kind, c_off, c_len, a_off, a_len) = TYPES[ty_idx as usize];
    if kind == ContentKind::AnyXml { return; }

    // 1. Validate attributes (allow standard xsi:* and xml:* attributes)
    let allowed = &ATTRS[a_off as usize..(a_off + a_len) as usize];
    for attr in node.attributes() {
        if matches!(attr.namespace(), Some(XSI_NS) | Some(XML_NS)) { continue; }
        if attr.namespace().is_some() || !allowed.iter().any(|(n, _)| *n == attr.name()) {
            push_err(report, "XSD-ATTR", &fmt_path(path), format!("Attribute `{}` is not allowed on <{}>.", attr.name(), node.tag_name().name()));
        }
    }
    for (name, req) in allowed {
        if *req && !node.attributes().any(|a| a.namespace().is_none() && a.name() == *name) {
            push_err(report, "XSD-ATTR", &fmt_path(path), format!("Required attribute `{name}` is missing on <{}>.", node.tag_name().name()));
        }
    }

    let mut kids = node.children().filter(|c| c.is_element());

    // 2. Simple/leaf content
    if let ContentKind::Leaf(base) = kind {
        if let Some(first) = kids.next() {
            push_err(report, "XSD-LEAF", &fmt_path(path), format!("Element <{}> cannot contain child <{}>.", node.tag_name().name(), first.tag_name().name()));
            return;
        }
        let text: String = node.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect();
        if !valid_base(base, &text) {
            push_err(report, "XSD-TYPE", &fmt_path(path), format!("Invalid {} lexical value `{}`.", base_name(base), text.trim()));
        }
        return;
    }

    // Reject non-whitespace text in element-only complex types
    if node.children().any(|c| c.is_text() && !c.text().unwrap_or("").trim().is_empty()) {
        push_err(report, "XSD-TEXT", &fmt_path(path), format!("Unexpected text content inside <{}>.", node.tag_name().name()));
    }

    let specs = &CHILDREN[c_off as usize..(c_off + c_len) as usize];

    // 3. Choice content (1-of-N)
    if kind == ContentKind::Choice {
        let Some(k) = kids.next() else {
            push_err(report, "XSD-CHOICE", &fmt_path(path), format!("Element <{}> requires exactly one choice child.", node.tag_name().name()));
            return;
        };
        if let Some(extra) = kids.next() {
            push_err(
                report, "XSD-CHOICE", &fmt_path(path), format!("Unexpected extra choice child <{}> in <{}>.", extra.tag_name().name(), node.tag_name().name()));
            return;
        }
        let kns = k.tag_name().namespace().unwrap_or("");
        let kname = k.tag_name().name();
        if let Some(&(_, _, c_ty, _, _)) = specs.iter().find(|s| NS_TABLE[s.0 as usize] == kns && s.1 == kname) {
            path.push(kname);
            validate_node(k, c_ty, path, report);
            path.pop();
        } else {
            push_err(report, "XSD-UNEXPECTED", &fmt_path(path), format!("Unexpected child <{kname}> in <{}>.", node.tag_name().name()));
        }
        return;
    }

    // 4. Sequence content (ordered children with minOccurs/maxOccurs)
    let (mut si, mut count) = (0usize, 0u16);
    for k in kids {
        let kns = k.tag_name().namespace().unwrap_or("");
        let kname = k.tag_name().name();
        let same_cur = si < specs.len() && NS_TABLE[specs[si].0 as usize] == kns && specs[si].1 == kname;
        let next_si = if same_cur && count < specs[si].4 { Some(si) }
        else { ((si + 1)..specs.len()).find(|&j| NS_TABLE[specs[j].0 as usize] == kns && specs[j].1 == kname) };
        let Some(target) = next_si else {
            let (code, msg) = if same_cur {
                ("XSD-OCCURS", format!("Element <{kname}> exceeds maxOccurs ({}) in <{}>.", specs[si].4, node.tag_name().name()))
            } else if specs[..si].iter().any(|s| NS_TABLE[s.0 as usize] == kns && s.1 == kname) {
                ("XSD-ORDER", format!("Element <{kname}> is out of XSD sequence order in <{}>.", node.tag_name().name()))
            } else { ("XSD-UNEXPECTED", format!("Element <{kname}> is not allowed in <{}>.", node.tag_name().name())) };
            push_err(report, code, &fmt_path(path), msg);
            return;
        };
        while si < target {
            if count < specs[si].3 as u16 {
                push_err(
                    report, "XSD-OCCURS", &fmt_path(path), format!("Missing required child <{}> before <{kname}> in <{}>.", specs[si].1, node.tag_name().name())
                );
            }
            si += 1;
            count = 0;
        }
        count += 1;
        path.push(kname);
        validate_node(k, specs[si].2, path, report);
        path.pop();
    }
    while si < specs.len() {
        let s = specs[si];
        if count < s.3 as u16 {
            push_err(report, "XSD-OCCURS", &fmt_path(path), format!("Missing required child <{}> in <{}>.", s.1, node.tag_name().name()));
        }
        si += 1;
        count = 0;
    }
}

fn push_err(report: &mut ValidationReport, id: &str, ctx: &str, message: String) {
    report.rules_checked += 1;
    report.findings.push(Finding { id: id.into(), severity: Severity::Fatal, message, context: ctx.into() });
}

fn fmt_path(path: &[&str]) -> String { format!("/{}", path.join("/")) }

fn base_name(b: BaseKind) -> &'static str {
    match b {
        BaseKind::Any => "xs:string", BaseKind::Decimal => "xs:decimal", BaseKind::Date => "xs:date", BaseKind::Time => "xs:time",
        BaseKind::DateTime => "xs:dateTime", BaseKind::Boolean => "xs:boolean", BaseKind::Base64 => "xs:base64Binary"
    }
}

fn valid_base(base: BaseKind, raw: &str) -> bool {
    let s = raw.trim();
    match base {
        BaseKind::Any => true, BaseKind::Boolean => matches!(s, "true" | "false" | "1" | "0"), BaseKind::Decimal => valid_decimal(s),
        BaseKind::Date => valid_date(s, true), BaseKind::Time => valid_time(s),
        BaseKind::DateTime => s.split_once('T').is_some_and(|(d, t)| valid_date(d, false) && valid_time(t)), BaseKind::Base64 => valid_base64(s)
    }
}

fn valid_decimal(s: &str) -> bool {
    let b = s.strip_prefix(['+', '-']).unwrap_or(s);
    if b.is_empty() { return false; }
    let (mut dots, mut digits) = (0u8, 0usize);
    for ch in b.bytes() { match ch { b'0'..=b'9' => digits += 1, b'.' => { dots += 1; if dots > 1 { return false; } } _ => return false } }
    digits > 0
}

fn strip_tz(s: &str) -> (&str, bool) {
    if let Some(body) = s.strip_suffix('Z') { return (body, true); }
    let b = s.as_bytes();
    if b.len() >= 6 && matches!(b[b.len() - 6], b'+' | b'-') && b[b.len() - 3] == b':' {
        let tz = &s[b.len() - 6..];
        let (Ok(hh), Ok(mm)) = (tz[1..3].parse::<u8>(), tz[4..6].parse::<u8>()) else { return (s, false); };
        if (hh < 14 && mm < 60) || (hh == 14 && mm == 0) { return (&s[..b.len() - 6], true); }
        return (s, false);
    }
    (s, true)
}

fn valid_date(s: &str, allow_tz: bool) -> bool {
    if !s.is_ascii() { return false; }
    let (body, tz_ok) = if allow_tz { strip_tz(s) } else { (s, true) };
    if !tz_ok { return false; }
    let body = body.strip_prefix('-').unwrap_or(body);
    let mut parts = body.split('-');
    let (Some(ys), Some(ms), Some(ds), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return false };
    if ys.len() < 4 || ms.len() != 2 || ds.len() != 2 { return false; }
    if !ys.bytes().all(|c| c.is_ascii_digit()) { return false; }
    let (Ok(y), Ok(m), Ok(d)) = (ys.parse::<i32>(), ms.parse::<u8>(), ds.parse::<u8>()) else { return false };
    if y == 0 || !(1..=12).contains(&m) { return false; }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let max_d = match m { 2 => { if leap { 29 } else { 28 } } 4 | 6 | 9 | 11 => 30, _ => 31 };
    (1..=max_d).contains(&d)
}

fn valid_time(s: &str) -> bool {
    if !s.is_ascii() { return false; }
    let (body, tz_ok) = strip_tz(s);
    if !tz_ok { return false; }
    let (hms, frac) = body.split_once('.').map_or((body, None), |(a, b)| (a, Some(b)));
    if let Some(f) = frac { if f.is_empty() || !f.bytes().all(|c| c.is_ascii_digit()) { return false; } }
    let b = hms.as_bytes();
    if b.len() != 8 || b[2] != b':' || b[5] != b':' { return false; }
    let (Ok(h), Ok(m), Ok(sec)) = (hms[0..2].parse::<u8>(), hms[3..5].parse::<u8>(), hms[6..8].parse::<u8>()) else { return false };
    if h == 24 && m == 0 && sec == 0 && frac.is_none_or(|f| f.bytes().all(|c| c == b'0')) { return true; }
    h < 24 && m < 60 && sec < 60
}

fn valid_base64(s: &str) -> bool {
    let cleaned: Vec<u8> = s.bytes().filter(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).collect();
    if cleaned.len() % 4 != 0 { return false; }
    let pad = cleaned.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 || (pad > 0 && cleaned.is_empty()) { return false; }
    let body = &cleaned[..cleaned.len() - pad];
    if !body.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')) { return false; }
    if pad > 0 {
        let last = *body.last().unwrap();
        let val = match last { b'A'..=b'Z' => last - b'A', b'a'..=b'z' => last - b'a' + 26, b'0'..=b'9' => last - b'0' + 52, b'+' => 62, _ => 63 };
        if (pad == 1 && (val & 0x03) != 0) || (pad == 2 && (val & 0x0f) != 0) { return false; }
    }
    true
}
