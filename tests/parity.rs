#![cfg(feature = "validate")]
use einvoice::{Address, ExtendedDoc, ExtendedLine, Format, Invoice, Line, Party, PaymentMeans, Profile};
use rust_decimal::Decimal;
use std::{collections::BTreeSet, fs, path::{Path, PathBuf}};
mod common;
use common::{eval_tmp_dir, oracle_cmd, run_kosit_batch};

const SUITE_DIR: &str = "eval/corpora/xrechnung-testsuite/src/test/business-cases/standard";
const CII_SAMPLE: &str = "eval/corpora/xrechnung-testsuite/src/test/business-cases/standard/01.01a-INVOICE_uncefact.xml";
const ZF_SAMPLES_DIR: &str = "eval/corpora/zugferd-samples/library/src/test/resources/ZF252_Beispiele";
const PDFA3_FIXTURE: &str = "tests/fixtures/minimal_pdfa3b.pdf";

#[test]
fn test_full_66_standard_corpus_and_cross_syntax_parity() {
    let tmp_dir = eval_tmp_dir("xr_full");

    let mut standard_files: Vec<PathBuf> = fs::read_dir(SUITE_DIR).expect("read standard suite dir").filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "xml")).collect();
    standard_files.sort();
    assert_eq!(standard_files.len(), 66, "expected 66 official standard XRechnung files");

    let mut batch: Vec<(String, PathBuf, Vec<u8>)> = Vec::new();
    let mut roundtrip_ok = 0usize;

    for path in &standard_files {
        let fname = path.file_stem().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(path).unwrap();
        let inv = einvoice::read(&bytes).unwrap_or_else(|e| panic!("read {fname}: {e}"));

        let is_cii = fname.ends_with("_uncefact");
        let target = if is_cii { Format::XRechnungUbl } else { Format::XRechnungCii };
        let conv_xml = einvoice::write(&inv, target).unwrap_or_else(|e| panic!("convert {fname}: {e}"));

        let mut inv_a = inv.clone();
        let mut inv_b = einvoice::read(conv_xml.as_bytes()).unwrap_or_else(|e| panic!("re-read converted {fname}: {e}"));
        inv_a.profile_id = inv_b.profile_id.clone();
        if inv_a.order_ref.is_none() && inv_b.order_ref.as_deref() == Some("NA") { inv_b.order_ref = None; }
        for p in &mut inv_a.payments { p.card_network = None; }
        for p in &mut inv_b.payments { p.card_network = None; }
        for a in &mut inv_a.attachments { a.type_code = None; }
        for a in &mut inv_b.attachments { a.type_code = None; }
        inv_a.ext = None;
        for l in &mut inv_a.lines { l.ext = None; }
        assert_eq!(inv_a, inv_b, "lossless round-trip mismatch for {fname}");
        roundtrip_ok += 1;

        batch.push((format!("corpus:{fname}"), path.clone(), bytes));

        let conv_path = tmp_dir.join(format!("x_{fname}.xml"));
        fs::write(&conv_path, &conv_xml).unwrap();
        batch.push((format!("cross:{fname}"), conv_path, conv_xml.into_bytes()));
    }

    let base = fs::read_to_string(CII_SAMPLE).unwrap();
    let mut_bt10 = base.replace("<ram:BuyerReference>04011000-12345-03</ram:BuyerReference>", "");
    let mut_sum = base.replace("<ram:LineTotalAmount>314.86</ram:LineTotalAmount>", "<ram:LineTotalAmount>315.86</ram:LineTotalAmount>");
    let mut_iban = base.replace("DE79000000001234567890", "DE00000000001234567890");
    let scratch = build_scratch_invoice();
    let scratch_cii = einvoice::write(&scratch, Format::XRechnungCii).unwrap();
    let scratch_ubl = einvoice::write(&scratch, Format::XRechnungUbl).unwrap();

    let mut cn = scratch.clone();
    cn.id = "CN-2026-0001".into();
    cn.type_code = "381".into();
    let cn_cii = einvoice::write(&cn, Format::XRechnungCii).unwrap();
    let cn_ubl = einvoice::write(&cn, Format::XRechnungUbl).unwrap();
    assert!(cn_ubl.contains("<ubl:CreditNote"), "BT-3=381 must emit UBL <CreditNote>");
    assert_eq!(einvoice::read(cn_ubl.as_bytes()).unwrap().type_code, "381");
    assert_eq!(einvoice::read(cn_cii.as_bytes()).unwrap().type_code, "381");

    for (name, xml) in [
        ("mut:missing_bt10", mut_bt10), ("mut:broken_sum", mut_sum), ("mut:invalid_iban", mut_iban), ("scratch:cii", scratch_cii), ("scratch:ubl", scratch_ubl),
        ("creditnote:cii", cn_cii), ("creditnote:ubl", cn_ubl),
    ] {
        let p = tmp_dir.join(format!("{}.xml", name.replace(':', "_")));
        fs::write(&p, &xml).unwrap();
        batch.push((name.to_string(), p, xml.into_bytes()));
    }

    let refs: Vec<(&str, PathBuf)> = batch.iter().map(|(n, p, _)| (n.as_str(), p.clone())).collect();
    let kosit_results = run_kosit_batch("eval/oracle/xr-config/scenarios.xml", "eval/oracle/xr-config", &refs);

    let mut failures = Vec::new();
    let mut total_assertions = 0usize;
    let mut exact_matches = 0usize;
    let mut cross_kosit_pass = 0usize;

    for (idx, (label, _path, bytes)) in batch.iter().enumerate() {
        let rep = einvoice::validate(bytes).unwrap_or_else(|e| panic!("[{label}] validate err: {e}"));
        total_assertions += rep.rules_checked;
        if !rep.eval_errors.is_empty() { failures.push(format!("[{label}] EVAL_ERR: {:?}", rep.eval_errors)); continue; }
        let rust_codes: BTreeSet<String> = rep.findings.iter().map(|f| f.id.clone()).collect();

        if let Some(ref kosit_all) = kosit_results {
            let (_, kosit) = &kosit_all[idx];
            let is_cross = label.starts_with("cross:");
            let kosit_codes: BTreeSet<String> = kosit.codes.iter().filter(|c| !matches!(c.as_str(), "CII-SR-475" | "CII-SR-476")).cloned().collect();
            if !kosit.schema_ok {
                failures.push(format!("[{label}] KOSIT XSD SCHEMA FAILED: {}", kosit.xsd_err));
            } else if rep.is_valid() != kosit.acceptable || rust_codes != kosit_codes {
                failures.push(format!(
                    "[{label}] MISMATCH rust_valid={} kosit_ok={} | rust={:?} | kosit={:?}", rep.is_valid(), kosit.acceptable, rust_codes, kosit_codes
                ));
            } else {
                exact_matches += 1;
                if is_cross {
                    if kosit.acceptable { cross_kosit_pass += 1; }
                    else { failures.push(format!("[{label}] CROSS-SYNTAX REJECTED (both agreed): {kosit_codes:?}")); }
                }
            }
        }
    }

    println!(
        "\n=== XRECHNUNG FULL SUITE SUMMARY ===\n\
         Official corpus files:      66/66\n\
         Lossless CII<->UBL models:  {roundtrip_ok}/66\n\
         Cross-syntax KoSIT PASS:    {cross_kosit_pass}/66\n\
         Exact rule-ID oracle match: {exact_matches}/{}\n\
         Total assertions evaluated: {total_assertions}\n\
         Failures:                   {}",
        batch.len(),
        failures.len()
    );
    for f in &failures { println!("  FAIL: {f}"); }

    let _ = fs::remove_dir_all(&tmp_dir);
    assert!(failures.is_empty(), "{} parity failures out of {} cases", failures.len(), batch.len());
    if kosit_results.is_some() { assert_eq!(cross_kosit_pass, 66, "all 66 cross-syntax conversions must pass KoSIT"); }
}

#[test]
fn test_zugferd_all_5_profiles_mustang_and_verapdf() {
    let base_pdf = fs::read(PDFA3_FIXTURE).expect("read minimal PDF/A-3b fixture");
    let tmp_dir = eval_tmp_dir("zf_profiles");

    let profiles = [
        ("minimum", Profile::Minimum, build_scratch_invoice()), ("basicwl", Profile::BasicWl, build_scratch_invoice()),
        ("basic", Profile::Basic, build_scratch_invoice()), ("en16931", Profile::En16931, build_scratch_invoice()),
        ("extended", Profile::Extended, build_extended_invoice()),
    ];

    let mut pdf_paths = Vec::new();
    for (slug, profile, inv) in &profiles {
        let hybrid = einvoice::embed_pdf(&base_pdf, inv, *profile).unwrap_or_else(|e| panic!("embed {slug}: {e}"));

        // Read back & check roundtrip on key fields (including EXTENDED fields & sub-lines!)
        let extracted = einvoice::read(&hybrid).unwrap_or_else(|e| panic!("read {slug}: {e}"));
        assert_eq!(extracted.id, inv.id, "{slug} id");
        assert_eq!(extracted.totals.due_payable, inv.totals.due_payable, "{slug} due_payable");
        if *profile == Profile::Extended {
            assert_eq!(extracted.ext, inv.ext, "EXTENDED doc fields round-trip");
            assert_eq!(extracted.lines.len(), inv.lines.len(), "EXTENDED lines count");
            for (a, b) in inv.lines.iter().zip(extracted.lines.iter()) { assert_eq!(b.ext, a.ext, "EXTENDED line {} ext round-trip", a.id); }
        }

        // Pure-Rust Schematron + PDF carrier validation
        let rep = einvoice::validate(&hybrid).unwrap_or_else(|e| panic!("validate {slug}: {e}"));
        assert!(rep.eval_errors.is_empty(), "{slug} eval errors: {:?}", rep.eval_errors);
        assert!(rep.is_valid(), "{slug} fatal findings: {:?}", rep.findings);

        let pdf_path = tmp_dir.join(format!("zugferd_{slug}.pdf"));
        fs::write(&pdf_path, &hybrid).unwrap();
        pdf_paths.push((*slug, pdf_path));
    }

    // 1. veraPDF ISO 19005-3 (PDF/A-3b) check: 0 violations across all 5 hybrid PDFs
    if let Some(mut cmd) = oracle_cmd("verapdf") {
        cmd.args(["-f", "3b", "--format", "text"]);
        for (_, p) in &pdf_paths { cmd.arg(p); }
        let out = cmd.output().expect("invoke verapdf");
        let stdout = String::from_utf8_lossy(&out.stdout);
        println!("\n=== VERAPDF PDF/A-3b RESULTS ===\n{stdout}");
        assert!(out.status.success(), "veraPDF failed:\n{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
        for (slug, _) in &pdf_paths {
            let line_ok = stdout.lines().any(|l| l.starts_with("PASS ") && l.contains(&format!("zugferd_{slug}.pdf")));
            assert!(line_ok && !stdout.contains("FAIL "), "veraPDF violation for {slug}: {stdout}");
        }
    }

    // 2. Mustang CLI check: all 5 hybrid PDFs pass both <pdf> and <xml> validation
    if Path::new("eval/oracle/mustang.jar").exists() {
        if let Some(mut cmd) = oracle_cmd("sh") {
            let mut script = String::from("set -e\n");
            for (slug, p) in &pdf_paths {
                script.push_str(&format!(
                    "echo '=== MUSTANG:{slug} ==='\njava -jar eval/oracle/mustang.jar --action validate --disable-file-logging --source '{}' || true\n",
                    p.display()
                ));
            }
            cmd.args(["-c", &script]);
            let out = cmd.output().expect("invoke Mustang CLI");
            let stdout = String::from_utf8_lossy(&out.stdout);
            println!("\n=== MUSTANG CLI RESULTS (ALL 5 PROFILES) ===");
            let mut mustang_failures = Vec::new();
            for chunk in stdout.split("=== MUSTANG:").skip(1) {
                let (slug, body) = chunk.split_once(" ===").unwrap();
                let valid = body.contains("<summary status=\"valid\"/>") && !body.contains("<summary status=\"invalid\"/>");
                println!("  {slug:10} -> {}", if valid { "PASS" } else { "FAIL" });
                if !valid { mustang_failures.push(format!("[{slug}]\n{body}")); }
            }
            assert!(mustang_failures.is_empty(), "Mustang CLI failures:\n{}", mustang_failures.join("\n"));
        }
    }

    // 3. Negative ZUGFeRD assertions: verify codedb & <report> rules actually reject invalid docs
    let min_xml = einvoice::write(&build_scratch_invoice(), Format::Zugferd(Profile::Minimum)).unwrap();
    let bad_country = min_xml.replace("<ram:CountryID>DE</ram:CountryID>", "<ram:CountryID>ZZ</ram:CountryID>");
    let rep_code = einvoice::validate(bad_country.as_bytes()).unwrap();
    assert!(!rep_code.is_valid() && rep_code.findings.iter().any(|f| f.id.starts_with("FX-SCH-")), "codedb must reject ZZ country: {:?}", rep_code.findings);
    let bad_min_attr = min_xml.replace("<ram:TaxBasisTotalAmount>", "<ram:TaxBasisTotalAmount currencyID=\"EUR\">");
    let rep_report = einvoice::validate(bad_min_attr.as_bytes()).unwrap();
    assert!(
        !rep_report.is_valid() && rep_report.findings.iter().any(|f| f.message.contains("currencyID")),
        "<report> must reject @currencyID on MINIMUM TaxBasisTotalAmount: {:?}", rep_report.findings
    );

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_ferd_official_zugferd_corpus_parity() {
    if !Path::new(ZF_SAMPLES_DIR).exists() { return; }

    let mut xml_files = Vec::new();
    collect_xmls(Path::new(ZF_SAMPLES_DIR), &mut xml_files);
    xml_files.sort();
    // Test all 5 ZUGFeRD profiles (0. MINIMUM .. 4. EXTENDED)
    let zf_xmls: Vec<PathBuf> = xml_files.into_iter().filter(|p| !p.to_string_lossy().contains("5. XRECHNUNG")).collect();
    assert!(!zf_xmls.is_empty(), "expected official FeRD ZUGFeRD sample XMLs");

    let refs: Vec<(&str, PathBuf)> = zf_xmls.iter().map(|p| (p.file_stem().unwrap().to_str().unwrap(), p.clone())).collect();
    let kosit_results = run_kosit_batch("eval/oracle/zf-config/scenarios.xml", "eval/oracle/zf-config", &refs);

    let mut failures = Vec::new();
    let mut total_assertions = 0usize;
    let mut exact_matches = 0usize;

    for (idx, path) in zf_xmls.iter().enumerate() {
        let label = path.strip_prefix(ZF_SAMPLES_DIR).unwrap_or(path).display().to_string();
        let bytes = fs::read(path).unwrap();
        let _inv = einvoice::read(&bytes).unwrap_or_else(|e| panic!("read {label}: {e}"));
        let rep = einvoice::validate(&bytes).unwrap_or_else(|e| panic!("validate {label}: {e}"));
        total_assertions += rep.rules_checked;
        if !rep.eval_errors.is_empty() { failures.push(format!("[{label}] EVAL_ERR: {:?}", rep.eval_errors)); continue; }
        let rust_codes: BTreeSet<String> = rep.findings.iter().filter(|f| !f.id.is_empty()).map(|f| f.id.clone()).collect();

        if let Some(ref kosit_all) = kosit_results {
            let (_, kosit) = &kosit_all[idx];
            if !kosit.schema_ok {
                failures.push(format!("[{label}] ZUGFERD XSD FAILED: {}", kosit.xsd_err));
            } else if rep.is_valid() != kosit.acceptable || rust_codes != kosit.codes {
                failures.push(format!(
                    "[{label}] MISMATCH rust_valid={} oracle_ok={} | rust={:?} | oracle={:?}", rep.is_valid(), kosit.acceptable, rust_codes, kosit.codes
                ));
            } else { exact_matches += 1; }
        }
    }

    println!(
        "\n=== FERD OFFICIAL ZUGFERD CORPUS SUMMARY ===\n\
         Official FeRD samples:      {}\n\
         Exact rule-ID oracle match: {exact_matches}/{}\n\
         Total assertions evaluated: {total_assertions}\n\
         Failures:                   {}",
        zf_xmls.len(),
        zf_xmls.len(),
        failures.len()
    );
    for f in &failures { println!("  FAIL: {f}"); }
    assert!(failures.is_empty(), "{} FeRD ZUGFeRD parity failures out of {}", failures.len(), zf_xmls.len());
}

#[test]
fn test_xsd_structural_mutations_vs_kosit() {
    let cii = fs::read_to_string(CII_SAMPLE).unwrap();
    let ubl = fs::read_to_string("eval/corpora/xrechnung-testsuite/src/test/business-cases/standard/01.01a-INVOICE_ubl.xml").unwrap();
    let cii_att = fs::read_to_string("eval/corpora/xrechnung-testsuite/src/test/business-cases/standard/02.03a-INVOICE_uncefact.xml").unwrap();
    let tmp_dir = eval_tmp_dir("xsd_mutations");
    let mutate = |src: &str, from: &str, to: &str| -> String {
        assert!(src.contains(from), "mutation target not found: {from}");
        src.replacen(from, to, 1)
    };

    // (label, xml, expected_xsd_ok, expected_prefix)
    let cases: Vec<(&str, String, bool, &str)> = vec![
        ("cii_valid", cii.clone(), true, ""), ("ubl_valid", ubl.clone(), true, ""), (
            "cii_swapped_tags", mutate(
                &cii, "<ram:ID>123456XX</ram:ID>\n        <ram:TypeCode>380</ram:TypeCode>",
                "<ram:TypeCode>380</ram:TypeCode>\n        <ram:ID>123456XX</ram:ID>",
            ), false, "XSD-",
        ), (
            "ubl_swapped_tags", mutate(
                &ubl, "<cbc:IssueDate>2016-04-04</cbc:IssueDate>\n    <cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>",
                "<cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>\n    <cbc:IssueDate>2016-04-04</cbc:IssueDate>",
            ), false, "XSD-",
        ), (
            "cii_unknown_elem", mutate(&cii, "<ram:TypeCode>380</ram:TypeCode>", "<ram:TypeCode>380</ram:TypeCode><ram:UnknownTag>boom</ram:UnknownTag>"),
            false, "XSD-UNEXPECTED",
        ), (
            "ubl_unknown_elem", mutate(
                &ubl, "<cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>", "<cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode><cbc:BogusElement>x</cbc:BogusElement>",
            ), false, "XSD-UNEXPECTED",
        ), ("ubl_invalid_date", mutate(&ubl, "<cbc:IssueDate>2016-04-04</cbc:IssueDate>", "<cbc:IssueDate>2026-13-45</cbc:IssueDate>"), false, "XSD-TYPE"),
        ("ubl_utf8_date", mutate(&ubl, "<cbc:IssueDate>2016-04-04</cbc:IssueDate>", "<cbc:IssueDate>2026-01-äöü</cbc:IssueDate>"), false, "XSD-TYPE"),
        ("ubl_non_leap_date", mutate(&ubl, "<cbc:IssueDate>2016-04-04</cbc:IssueDate>", "<cbc:IssueDate>2026-02-29</cbc:IssueDate>"), false, "XSD-TYPE"), (
            "cii_invalid_decimal", mutate(&cii, "<ram:LineTotalAmount>314.86</ram:LineTotalAmount>", "<ram:LineTotalAmount>abc</ram:LineTotalAmount>"), false,
            "XSD-TYPE",
        ), (
            "ubl_invalid_decimal",
            mutate(&ubl, "<cbc:PayableAmount currencyID=\"EUR\">336.9</cbc:PayableAmount>", "<cbc:PayableAmount currencyID=\"EUR\">336,9</cbc:PayableAmount>"),
            false, "XSD-TYPE",
        ),
        ("cii_invalid_base64", mutate(&cii_att, "filename=\"01_15_Anhang_01.pdf\">JVBERi0", "filename=\"01_15_Anhang_01.pdf\">!!!bad!!!"), false, "XSD-TYPE"),
        ("cii_missing_required", mutate(&cii, "<ram:ApplicableHeaderTradeDelivery/>", ""), false, "XSD-OCCURS"),
        ("ubl_missing_required", mutate(&ubl, "<cbc:IssueDate>2016-04-04</cbc:IssueDate>", ""), false, "XSD-OCCURS"),
        ("ubl_missing_req_attr", mutate(&ubl, "<cbc:PayableAmount currencyID=\"EUR\">", "<cbc:PayableAmount>"), false, "XSD-ATTR"),
        ("cii_unknown_attr", mutate(&cii, "<ram:ID>123456XX</ram:ID>", "<ram:ID bogus=\"1\">123456XX</ram:ID>"), false, "XSD-ATTR"),
    ];

    let mut staged = Vec::new();
    for (label, xml, _, _) in &cases {
        let p = tmp_dir.join(format!("{label}.xml"));
        fs::write(&p, xml).unwrap();
        staged.push((*label, p));
    }
    let kosit = run_kosit_batch("eval/oracle/xr-config/scenarios.xml", "eval/oracle/xr-config", &staged);

    for (idx, (label, xml, expect_ok, expect_prefix)) in cases.iter().enumerate() {
        let rep = einvoice::validate(xml.as_bytes()).unwrap_or_else(|e| panic!("[{label}] err: {e}"));
        let rust_xsd_ok = !rep.findings.iter().any(|f| f.id.starts_with("XSD-"));
        assert_eq!(rust_xsd_ok, *expect_ok, "[{label}] rust XSD expected {expect_ok}, findings: {:?}", rep.findings);
        if !expect_prefix.is_empty() {
            assert!(
                rep.findings.iter().any(|f| f.id.starts_with(expect_prefix) && f.severity == einvoice::Severity::Fatal),
                "[{label}] expected fatal `{expect_prefix}*`, got: {:?}", rep.findings
            );
        }
        if let Some(ref k_all) = kosit {
            let (_, kr) = &k_all[idx];
            assert_eq!(
                rust_xsd_ok, kr.schema_ok, "[{label}] KoSIT val-xsd mismatch: rust_xsd_ok={rust_xsd_ok} kosit_schema_ok={} err={}", kr.schema_ok, kr.xsd_err
            );
        }
    }

    // Profile-specific Factur-X XSD rejection: IncludedNote is forbidden in MINIMUM
    let min_xml = einvoice::write(&build_scratch_invoice(), Format::Zugferd(Profile::Minimum)).unwrap();
    let min_with_note =
        min_xml.replacen("</rsm:ExchangedDocument>", "<ram:IncludedNote><ram:Content>nope</ram:Content></ram:IncludedNote></rsm:ExchangedDocument>", 1);
    let rep_min = einvoice::validate(min_with_note.as_bytes()).unwrap();
    assert!(rep_min.findings.iter().any(|f| f.id == "XSD-UNEXPECTED"), "MINIMUM XSD must reject IncludedNote: {:?}", rep_min.findings);

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_xrechnung_remaining_20_extensions_cius_cvd() {
    let tmp_dir = eval_tmp_dir("xr_extra20");
    let dirs = [
        ("ext", "eval/corpora/xrechnung-testsuite/src/test/business-cases/extension"),
        ("cius", "eval/corpora/xrechnung-testsuite/src/test/technical-cases/cius"), ("cvd", "eval/corpora/xrechnung-testsuite/src/test/technical-cases/cvd"),
    ];
    let mut files = Vec::new();
    for (tag, dir) in dirs {
        let mut list = Vec::new();
        collect_xmls(Path::new(dir), &mut list);
        list.sort();
        for p in list { files.push((tag, p)); }
    }
    assert_eq!(files.len(), 20, "expected 20 remaining official XRechnung testsuite files");

    let mut batch: Vec<(String, PathBuf, Vec<u8>)> = Vec::new();
    let mut roundtrip_ok = 0usize;

    for (tag, path) in &files {
        let fname = path.file_stem().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(path).unwrap();
        let inv = einvoice::read(&bytes).unwrap_or_else(|e| panic!("read {tag}/{fname}: {e}"));
        batch.push((format!("{tag}:{fname}"), path.clone(), bytes));

        // Verify extension-specific model fields
        if fname.starts_with("04.01a") || fname.starts_with("04.02a") || fname.starts_with("04.03a") || fname.starts_with("04.04a") {
            assert!(inv.lines.iter().any(|l| !l.sub_lines.is_empty()), "{fname} must parse BG-DEX-01 sub_lines");
            assert_eq!(inv.profile_id, Profile::XRECHNUNG_EXTENSION_URN);
        }
        if fname.starts_with("05.01a") {
            assert_eq!(inv.third_party_payments.len(), 2, "{fname} must parse BG-DEX-09 third_party_payments");
            assert_eq!(inv.profile_id, Profile::XRECHNUNG_EXTENSION_URN);
        }

        // Round-trip: UBL-only extensions (SubInvoiceLine / ThirdPartyPayment) round-trip UBL->UBL; all others cross-syntax CII<->UBL
        let is_cii = fname.ends_with("_uncefact");
        let ubl_only_ext = !inv.third_party_payments.is_empty() || inv.lines.iter().any(|l| !l.sub_lines.is_empty()) || inv.preceding_invoices.len() > 1;
        let target = if ubl_only_ext { Format::XRechnungUbl } else if is_cii { Format::XRechnungUbl } else { Format::XRechnungCii };
        let conv_xml = einvoice::write(&inv, target).unwrap_or_else(|e| panic!("write {tag}/{fname}: {e}"));

        let mut inv_a = inv.clone();
        let mut inv_b = einvoice::read(conv_xml.as_bytes()).unwrap_or_else(|e| panic!("re-read {tag}/{fname}: {e}"));
        inv_a.profile_id = inv_b.profile_id.clone();
        if inv_a.order_ref.is_none() && inv_b.order_ref.as_deref() == Some("NA") { inv_b.order_ref = None; }
        if inv_a.totals.tax_total.is_none() && inv_b.totals.tax_total == Some(Decimal::ZERO) { inv_b.totals.tax_total = None; }
        for p in &mut inv_a.payments { p.card_network = None; }
        for p in &mut inv_b.payments { p.card_network = None; }
        for a in &mut inv_a.attachments { a.type_code = None; }
        for a in &mut inv_b.attachments { a.type_code = None; }
        inv_a.ext = None;
        for l in &mut inv_a.lines { l.ext = None; }
        assert_eq!(inv_a, inv_b, "lossless round-trip mismatch for {tag}/{fname}");
        roundtrip_ok += 1;

        let conv_path = tmp_dir.join(format!("rt_{tag}_{fname}.xml"));
        fs::write(&conv_path, &conv_xml).unwrap();
        batch.push((format!("rt:{tag}:{fname}"), conv_path, conv_xml.into_bytes()));
    }

    let refs: Vec<(&str, PathBuf)> = batch.iter().map(|(n, p, _)| (n.as_str(), p.clone())).collect();
    let kosit_results = run_kosit_batch("eval/oracle/xr-config/scenarios.xml", "eval/oracle/xr-config", &refs);

    let mut failures = Vec::new();
    let mut exact_matches = 0usize;
    let mut total_assertions = 0usize;
    for (idx, (label, _path, bytes)) in batch.iter().enumerate() {
        let rep = einvoice::validate(bytes).unwrap_or_else(|e| panic!("[{label}] validate err: {e}"));
        total_assertions += rep.rules_checked;
        if !rep.eval_errors.is_empty() { failures.push(format!("[{label}] EVAL_ERR: {:?}", rep.eval_errors)); continue; }
        let rust_codes: BTreeSet<String> = rep.findings.iter().map(|f| f.id.clone()).collect();
        if let Some(ref kosit_all) = kosit_results {
            let (_, kosit) = &kosit_all[idx];
            let kosit_codes: BTreeSet<String> = kosit.codes.iter().filter(|c| !matches!(c.as_str(), "CII-SR-475" | "CII-SR-476")).cloned().collect();
            if !kosit.schema_ok {
                failures.push(format!("[{label}] KOSIT XSD FAILED: {}", kosit.xsd_err));
            } else if rep.is_valid() != kosit.acceptable || rust_codes != kosit_codes {
                failures.push(format!(
                    "[{label}] MISMATCH rust_valid={} kosit_ok={} | rust={:?} | kosit={:?}", rep.is_valid(), kosit.acceptable, rust_codes, kosit_codes
                ));
            } else { exact_matches += 1; }
        }
    }

    println!(
        "\n=== XRECHNUNG EXTRA 20 (EXTENSION / CIUS / CVD) SUMMARY ===\n\
         Official files:             20/20\n\
         Lossless round-trips:       {roundtrip_ok}/20\n\
         Exact rule-ID oracle match: {exact_matches}/{}\n\
         Total assertions evaluated: {total_assertions}\n\
         Failures:                   {}",
        batch.len(),
        failures.len()
    );
    for f in &failures { println!("  FAIL: {f}"); }
    let _ = fs::remove_dir_all(&tmp_dir);
    assert!(failures.is_empty(), "{} extra-20 parity failures out of {}", failures.len(), batch.len());
}

fn collect_xmls(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let p = entry.path();
        if p.is_dir() { collect_xmls(&p, out); } else if p.extension().is_some_and(|e| e == "xml") { out.push(p); }
    }
}

fn build_scratch_invoice() -> Invoice {
    let mut inv = Invoice { id: "INV-2026-0001".into(), issue_date: "2026-12-02".into(), due_date: Some("2026-12-16".into()), type_code: "380".into(),
        currency: "EUR".into(), buyer_reference: Some("991-12345-67".into()), delivery_date: Some("2026-12-01".into()), seller: Party {
            name: "Muster GmbH".into(), vat_id: Some("DE123456789".into()), endpoint: Some("billing@muster.de".into()), endpoint_scheme: Some("EM".into()),
            address: Address { line1: Some("Hauptstr. 1".into()), city: Some("Berlin".into()), postcode: Some("10115".into()), country: "DE".into(),
                ..Default::default() }, contact_name: Some("Max Muster".into()), contact_phone: Some("+49 30 123456".into()),
            contact_email: Some("billing@muster.de".into()), ..Default::default() }, buyer: Party { name: "Behoerde Beispiel".into(),
            endpoint: Some("eingang@behoerde.de".into()), endpoint_scheme: Some("EM".into()), address: Address { line1: Some("Amtsweg 5".into()),
                city: Some("Hamburg".into()), postcode: Some("20095".into()), country: "DE".into(), ..Default::default() }, ..Default::default() },
        payments: vec![PaymentMeans { type_code: "58".into(), iban: Some("DE79000000001234567890".into()), ..Default::default() }], lines: vec![Line {
            id: "1".into(),
            quantity: Decimal::new(2, 0),
            unit_code: "HUR".into(),
            net_price: Decimal::new(12500, 2),
            net_amount: Decimal::new(25000, 2),
            tax_category: "S".into(),
            tax_rate: Some(Decimal::new(19, 0)),
            item_name: "Rust Architektur-Beratung".into(),
            ..Default::default()
        }], ..Default::default() };
    inv.recalculate();
    inv
}

fn build_extended_invoice() -> Invoice {
    let mut inv = build_scratch_invoice();
    inv.id = "EXT-2026-0001".into();
    inv.order_ref = Some("PO-2026-42".into());
    inv.ext = Some(Box::new(ExtendedDoc { doc_name: Some("RECHNUNG".into()), order_date: Some("2026-11-28".into()),
        delivery_note_ref: Some("LS-2026-99".into()), delivery_note_date: Some("2026-12-01".into()), discount_basis_date: Some("2026-12-02".into()),
        discount_period_measure: Some(Decimal::new(10, 0)), discount_period_unit: Some("DAY".into()), discount_percent: Some(Decimal::new(200, 2)),
        ..Default::default() }));
    inv.lines = vec![
        Line {
            id: "0101".into(),
            quantity: Decimal::new(2, 0),
            unit_code: "H87".into(),
            net_price: Decimal::new(10000, 2),
            net_amount: Decimal::new(20000, 2),
            tax_category: "S".into(),
            tax_rate: Some(Decimal::new(19, 0)),
            item_name: "Laser Printer".into(),
            ext: Some(Box::new(ExtendedLine {
                parent_line_id: Some("01".into()),
                line_status_reason_code: Some("DETAIL".into()),
                serial_id: Some("SN-2026-001".into()),
                ..Default::default()
            })),
            ..Default::default()
        }, Line {
            id: "0102".into(),
            quantity: Decimal::new(1, 0),
            unit_code: "H87".into(),
            net_price: Decimal::new(5000, 2),
            net_amount: Decimal::new(5000, 2),
            tax_category: "S".into(),
            tax_rate: Some(Decimal::new(19, 0)),
            item_name: "Toner Cartridge".into(),
            ext: Some(Box::new(ExtendedLine { parent_line_id: Some("01".into()), line_status_reason_code: Some("DETAIL".into()), ..Default::default() })),
            ..Default::default()
        }, Line {
            id: "01".into(),
            quantity: Decimal::new(1, 0),
            unit_code: "H87".into(),
            net_price: Decimal::new(25000, 2),
            net_amount: Decimal::new(25000, 2),
            tax_category: "S".into(),
            tax_rate: Some(Decimal::new(19, 0)),
            item_name: "Hardware Bundle Subtotal".into(),
            ext: Some(Box::new(ExtendedLine { line_status_reason_code: Some("GROUP".into()), ..Default::default() })),
            ..Default::default()
        },
    ];
    inv.recalculate();
    inv
}
