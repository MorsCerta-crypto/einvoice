use einvoice::{Address, Format, Invoice, Line, Party, PaymentMeans, Profile};
use lopdf::{Document, Object, Stream, dictionary};
use rust_decimal::Decimal;
use std::{collections::BTreeSet, fs, path::{Path, PathBuf}, process::Command};

const SUITE_DIR: &str = "eval/corpora/xrechnung-testsuite/src/test/business-cases/standard";
const CII_SAMPLE: &str = "eval/corpora/xrechnung-testsuite/src/test/business-cases/standard/01.01a-INVOICE_uncefact.xml";

#[derive(Debug)]
struct KositResult {
    acceptable: bool,
    schema_ok: bool,
    codes: BTreeSet<String>,
    xsd_err: String,
}

/// Runs KoSIT Validator v1.6.3 in a single batch JVM call and parses exact `<rep:message code="...">` IDs.
fn run_kosit_batch(files: &[(&str, PathBuf)]) -> Option<Vec<(String, KositResult)>> {
    if !Path::new("eval/oracle/validator.jar").exists() { return None; }
    let out_dir = std::env::temp_dir().join(format!("einvoice_kosit_batch_{}", std::process::id()));
    let _ = fs::remove_dir_all(&out_dir);
    fs::create_dir_all(&out_dir).expect("create kosit output dir");

    let mut cmd = Command::new("java");
    cmd.args(["-jar", "eval/oracle/validator.jar", "-s", "eval/oracle/xr-config/scenarios.xml", "-r", "eval/oracle/xr-config", "-o"])
        .arg(&out_dir);
    for (_, p) in files { cmd.arg(p); }
    let _output = cmd.output().expect("invoke java KoSIT validator");

    let mut results = Vec::new();
    for (label, path) in files {
        let stem = path.file_stem().unwrap().to_string_lossy();
        let rep_path = out_dir.join(format!("{stem}-report.xml"));
        let rep_xml = fs::read_to_string(&rep_path)
            .unwrap_or_else(|e| panic!("missing KoSIT report {}: {e}", rep_path.display()));
        let doc = roxmltree::Document::parse(&rep_xml).expect("parse KoSIT report XML");
        let acceptable = doc.descendants().any(|n| n.is_element() && n.tag_name().name() == "accept");
        let schema_ok = doc.descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "validationStepResult" && n.attribute("id") == Some("val-xsd"))
            .and_then(|n| n.attribute("valid"))
            .map_or(true, |v| v == "true");
        let codes: BTreeSet<String> = doc.descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "message")
            .filter_map(|n| n.attribute("code").map(str::to_string))
            .collect();
        let xsd_err = doc.descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "message" && n.attribute("code").is_some_and(|c| c.starts_with("cvc-")))
            .filter_map(|n| n.text().map(|t| t.trim().to_string()))
            .collect::<Vec<_>>()
            .join(" | ");
        results.push(((*label).to_string(), KositResult { acceptable, schema_ok, codes, xsd_err }));
    }
    let _ = fs::remove_dir_all(&out_dir);
    Some(results)
}

#[test]
fn test_full_66_standard_corpus_and_cross_syntax_parity() {
    let tmp_dir = std::env::temp_dir().join(format!("einvoice_full_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();

    // Discover all 66 official XRechnung 3.0.2 standard business cases (33 CII + 33 UBL)
    let mut standard_files: Vec<PathBuf> = fs::read_dir(SUITE_DIR)
        .expect("read standard suite dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "xml"))
        .collect();
    standard_files.sort();
    assert_eq!(standard_files.len(), 66, "expected 66 official standard XRechnung files");

    let mut batch: Vec<(String, PathBuf, Vec<u8>)> = Vec::new();
    let mut roundtrip_ok = 0usize;

    // 1. Add all 66 official files AND their 66 cross-syntax conversions (CII->UBL & UBL->CII)!
    for path in &standard_files {
        let fname = path.file_stem().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(path).unwrap();
        let inv = einvoice::read(&bytes).unwrap_or_else(|e| panic!("read {fname}: {e}"));

        // Cross-syntax convert: CII -> UBL, UBL -> CII
        let is_cii = fname.ends_with("_uncefact");
        let target = if is_cii { Format::XRechnungUbl } else { Format::XRechnungCii };
        let conv_xml = einvoice::write(&inv, target).unwrap_or_else(|e| panic!("convert {fname}: {e}"));

        // Lossless round-trip check on our canonical model (normalize card_network & profile_id which differ by syntax)
        let mut inv_a = inv.clone();
        let mut inv_b = einvoice::read(conv_xml.as_bytes()).unwrap_or_else(|e| panic!("re-read converted {fname}: {e}"));
        inv_a.profile_id = inv_b.profile_id.clone();
        if inv_a.order_ref.is_none() && inv_b.order_ref.as_deref() == Some("NA") { inv_b.order_ref = None; }
        for p in &mut inv_a.payments { p.card_network = None; }
        for p in &mut inv_b.payments { p.card_network = None; }
        assert_eq!(inv_a, inv_b, "lossless round-trip mismatch for {fname}");
        roundtrip_ok += 1;

        batch.push((format!("corpus:{fname}"), path.clone(), bytes));

        let conv_name = format!("x_{fname}");
        let conv_path = tmp_dir.join(format!("{conv_name}.xml"));
        fs::write(&conv_path, &conv_xml).unwrap();
        batch.push((format!("cross:{fname}"), conv_path, conv_xml.into_bytes()));
    }

    // 2. Targeted mutations + from-scratch recalculate() invoices
    let base = fs::read_to_string(CII_SAMPLE).unwrap();
    let mut_bt10 = base.replace("<ram:BuyerReference>04011000-12345-03</ram:BuyerReference>", "");
    let mut_sum = base.replace("<ram:LineTotalAmount>314.86</ram:LineTotalAmount>", "<ram:LineTotalAmount>315.86</ram:LineTotalAmount>");
    let mut_iban = base.replace("DE79000000001234567890", "DE00000000001234567890");
    let scratch = build_scratch_invoice();
    let scratch_cii = einvoice::write(&scratch, Format::XRechnungCii).unwrap();
    let scratch_ubl = einvoice::write(&scratch, Format::XRechnungUbl).unwrap();

    // CreditNote (BT-3 = 381): UBL <CreditNote> <-> CII <CrossIndustryInvoice>
    let mut cn = scratch.clone();
    cn.id = "CN-2026-0001".into();
    cn.type_code = "381".into();
    let cn_cii = einvoice::write(&cn, Format::XRechnungCii).unwrap();
    let cn_ubl = einvoice::write(&cn, Format::XRechnungUbl).unwrap();
    assert!(cn_ubl.contains("<ubl:CreditNote"), "BT-3=381 must emit UBL <CreditNote>");
    assert_eq!(einvoice::read(cn_ubl.as_bytes()).unwrap().type_code, "381");
    assert_eq!(einvoice::read(cn_cii.as_bytes()).unwrap().type_code, "381");

    for (name, xml) in [
        ("mut:missing_bt10", mut_bt10),
        ("mut:broken_sum", mut_sum),
        ("mut:invalid_iban", mut_iban),
        ("scratch:cii", scratch_cii),
        ("scratch:ubl", scratch_ubl),
        ("creditnote:cii", cn_cii),
        ("creditnote:ubl", cn_ubl),
    ] {
        let p = tmp_dir.join(format!("{}.xml", name.replace(':', "_")));
        fs::write(&p, &xml).unwrap();
        batch.push((name.to_string(), p, xml.into_bytes()));
    }

    // Run KoSIT Oracle ONCE across all 137 XML files!
    let refs: Vec<(&str, PathBuf)> = batch.iter().map(|(n, p, _)| (n.as_str(), p.clone())).collect();
    let kosit_results = run_kosit_batch(&refs);

    let mut failures = Vec::new();
    let mut total_assertions = 0usize;
    let mut exact_matches = 0usize;
    let mut cross_kosit_pass = 0usize;

    for (idx, (label, _path, bytes)) in batch.iter().enumerate() {
        let rep = einvoice::validate(bytes).unwrap_or_else(|e| panic!("[{label}] validate err: {e}"));
        total_assertions += rep.rules_checked;
        if !rep.eval_errors.is_empty() {
            failures.push(format!("[{label}] EVAL_ERR: {:?}", rep.eval_errors));
            continue;
        }
        let rust_codes: BTreeSet<String> = rep.findings.iter().map(|f| f.id.clone()).collect();

        if let Some(ref kosit_all) = kosit_results {
            let (_, kosit) = &kosit_all[idx];
            let is_cross = label.starts_with("cross:");
            // CEN 1.3.17 (bundled) fixes CEN 1.3.16 issue #508 (wrong rule context for CII-SR-475/476, downgraded to info in KoSIT 2026-08-31)
            let kosit_codes: BTreeSet<String> = kosit.codes.iter()
                .filter(|c| !matches!(c.as_str(), "CII-SR-475" | "CII-SR-476"))
                .cloned().collect();
            if !kosit.schema_ok {
                failures.push(format!("[{label}] KOSIT XSD SCHEMA FAILED: {}", kosit.xsd_err));
            } else if rep.is_valid() != kosit.acceptable || rust_codes != kosit_codes {
                failures.push(format!(
                    "[{label}] MISMATCH rust_valid={} kosit_ok={} | rust={:?} | kosit={:?}",
                    rep.is_valid(), kosit.acceptable, rust_codes, kosit_codes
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
        "\n=== FULL SUITE SUMMARY ===\n\
         Official corpus files:      66/66\n\
         Lossless CII<->UBL models:  {roundtrip_ok}/66\n\
         Cross-syntax KoSIT PASS:    {cross_kosit_pass}/66\n\
         Exact rule-ID oracle match: {exact_matches}/{}\n\
         Total assertions evaluated: {total_assertions}\n\
         Failures:                   {}",
        batch.len(), failures.len()
    );
    for f in &failures { println!("  FAIL: {f}"); }

    let _ = fs::remove_dir_all(&tmp_dir);
    assert!(failures.is_empty(), "{} parity failures out of {} cases", failures.len(), batch.len());
    assert_eq!(cross_kosit_pass, 66, "all 66 cross-syntax conversions must pass KoSIT");
}

#[test]
fn test_zugferd_pdf_hybrid_roundtrip() {
    let inv = einvoice::read(&fs::read(CII_SAMPLE).unwrap()).unwrap();
    let base_pdf = make_minimal_pdf();
    let hybrid = einvoice::embed_pdf(&base_pdf, &inv, Profile::En16931).expect("embed ZUGFeRD PDF");

    let extracted = einvoice::read(&hybrid).expect("read hybrid PDF");
    assert_eq!(extracted.id, inv.id);
    assert_eq!(extracted.totals, inv.totals);
    assert_eq!(extracted.lines.len(), inv.lines.len());

    let rep = einvoice::validate(&hybrid).expect("validate hybrid PDF");
    assert!(rep.eval_errors.is_empty(), "hybrid eval errors: {:?}", rep.eval_errors);
    assert!(rep.is_valid(), "hybrid fatals: {:?}", rep.fatal_ids());
}

fn build_scratch_invoice() -> Invoice {
    let mut inv = Invoice {
        id: "INV-2026-0001".into(),
        issue_date: "2026-12-02".into(),
        due_date: Some("2026-12-16".into()),
        type_code: "380".into(),
        currency: "EUR".into(),
        buyer_reference: Some("991-12345-67".into()),
        delivery_date: Some("2026-12-01".into()),
        seller: Party {
            name: "Muster GmbH".into(),
            vat_id: Some("DE123456789".into()),
            endpoint: Some("billing@muster.de".into()),
            endpoint_scheme: Some("EM".into()),
            address: Address {
                line1: Some("Hauptstr. 1".into()),
                city: Some("Berlin".into()),
                postcode: Some("10115".into()),
                country: "DE".into(),
                ..Default::default()
            },
            contact_name: Some("Max Muster".into()),
            contact_phone: Some("+49 30 123456".into()),
            contact_email: Some("billing@muster.de".into()),
            ..Default::default()
        },
        buyer: Party {
            name: "Behoerde Beispiel".into(),
            endpoint: Some("eingang@behoerde.de".into()),
            endpoint_scheme: Some("EM".into()),
            address: Address {
                line1: Some("Amtsweg 5".into()),
                city: Some("Hamburg".into()),
                postcode: Some("20095".into()),
                country: "DE".into(),
                ..Default::default()
            },
            ..Default::default()
        },
        payments: vec![PaymentMeans {
            type_code: "58".into(),
            iban: Some("DE79000000001234567890".into()),
            ..Default::default()
        }],
        lines: vec![Line {
            id: "1".into(),
            quantity: Decimal::new(2, 0),
            unit_code: "HUR".into(),
            net_price: Decimal::new(12500, 2),
            net_amount: Decimal::new(25000, 2),
            tax_category: "S".into(),
            tax_rate: Some(Decimal::new(19, 0)),
            item_name: "Rust Architektur-Beratung".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    inv.recalculate();
    inv
}

fn make_minimal_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Contents" => content_id,
    });
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {
        "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1,
    }));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}
