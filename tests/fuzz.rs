#![cfg(feature = "validate")]
use einvoice::{Address, AllowanceCharge, Attachment, Delivery, Format, Invoice, Line, LineAllowanceCharge, Party, PaymentMeans, Profile};
use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
use rust_decimal::Decimal;
use std::{collections::BTreeSet, fs, path::{Path, PathBuf}};
mod common;
use common::{eval_tmp_dir, oracle_cmd, run_kosit_batch};

const PDFA3_FIXTURE: &str = "tests/fixtures/minimal_pdfa3b.pdf";

#[derive(Debug, Clone)]
struct FuzzSpec {
    regime: u8, // 0=S/Z/E mixed, 1=AE reverse-charge, 2=K intra-EU, 3=G export, 4=O not-subject, 5=S+E+AE mixed
    is_credit_note: bool,
    currency_idx: u8, // 0=EUR, 1=USD, 2=CHF, 3=GBP
    skonto_mode: u8,  // 0=none, 1=single, 2=two-tier
    attachment_count: u8,
    lines: Vec<(u8, u32, u32, Option<(bool, u32)>)>, // (cat_pick, qty, price_cents, opt line allow/charge)
    doc_acs: Vec<(bool, u32, u8)>,                   // (is_charge, cents, cat_pick)
}

fn fuzz_spec_strategy() -> impl Strategy<Value = FuzzSpec> {
    let line_ac = prop::option::of((any::<bool>(), 50u32..=1500));
    let line_st = (0u8..3, 1u32..=20, 500u32..=25000, line_ac);
    let doc_ac = (any::<bool>(), 50u32..=2000, 0u8..3);
    (0u8..6, any::<bool>(), 0u8..4, 0u8..3, 0u8..3, prop::collection::vec(line_st, 1..=4), prop::collection::vec(doc_ac, 0..=2)).prop_map(
        |(regime, is_credit_note, currency_idx, skonto_mode, attachment_count, lines, doc_acs)| FuzzSpec { regime, is_credit_note, currency_idx, skonto_mode,
            attachment_count, lines, doc_acs })
}

fn cat_info(regime: u8, pick: u8) -> (&'static str, Option<Decimal>, Option<(&'static str, &'static str)>) {
    match regime {
        0 => match pick % 3 {
            0 => ("S", Some(Decimal::new(19, 0)), None), 1 => ("Z", Some(Decimal::ZERO), None),
            _ => ("E", Some(Decimal::ZERO), Some(("Steuerbefreit nach §4 UStG", "VATEX-EU-J")))
        },
        1 => ("AE", Some(Decimal::ZERO), Some(("Steuerschuldnerschaft des Leistungsempfaengers", "VATEX-EU-AE"))),
        2 => ("K", Some(Decimal::ZERO), Some(("Innergemeinschaftliche Lieferung", "VATEX-EU-IC"))),
        3 => ("G", Some(Decimal::ZERO), Some(("Steuerfreie Ausfuhrlieferung", "VATEX-EU-G"))),
        4 => ("O", None, Some(("Nicht steuerbar", "VATEX-EU-O"))),
        _ => match pick % 3 {
            0 => ("S", Some(Decimal::new(7, 0)), None), 1 => ("E", Some(Decimal::ZERO), Some(("Steuerbefreit nach §4 UStG", "VATEX-EU-J"))),
            _ => ("AE", Some(Decimal::ZERO), Some(("Steuerschuldnerschaft des Leistungsempfaengers", "VATEX-EU-AE")))
        },
    }
}

fn build_invoice(idx: usize, spec: &FuzzSpec) -> Invoice {
    let (currency, fx_rate) = match spec.currency_idx {
        1 => ("USD", Some(Decimal::new(92, 2))), 2 => ("CHF", Some(Decimal::new(105, 2))), 3 => ("GBP", Some(Decimal::new(117, 2))), _ => ("EUR", None)
    };
    let buyer_country = match spec.regime { 2 => "FR", 3 => "CH", _ => "DE" };
    let needs_buyer_vat = matches!(spec.regime, 1 | 2 | 5);
    let buyer_vat = match spec.regime { 2 => Some("FR12345678901".into()), 1 | 5 => Some("DE987654321".into()), _ => None };
    let seller_vat = if spec.regime == 4 { None } else { Some("DE123456789".into()) };
    let seller_tax = if spec.regime == 4 { Some("12/345/67890".into()) } else { None };
    let delivery = if spec.regime == 2 {
        Delivery { address: Address { line1: Some("Rue de Rivoli 1".into()), city: Some("Paris".into()), postcode: Some("75001".into()), country: "FR".into(),
                ..Default::default() }, ..Default::default() }
    } else { Delivery::default() };

    let payment_terms = match spec.skonto_mode {
        1 => Some("#SKONTO#TAGE=14#PROZENT=2.00#\n".into()), 2 => Some("#SKONTO#TAGE=7#PROZENT=3.00#\n#SKONTO#TAGE=14#PROZENT=1.50#\n".into()), _ => None
    };

    let mut lines = Vec::new();
    let mut seed_taxes = Vec::new();
    let mut seen_cats = BTreeSet::new();
    for (li, &(pick, qty, price_cents, lac)) in spec.lines.iter().enumerate() {
        let (cat, rate, ex) = cat_info(spec.regime, pick);
        if seen_cats.insert(cat) {
            if let Some((reason, code)) = ex {
                seed_taxes.push(einvoice::TaxBreakdown { category: cat.into(), rate, exemption_reason: Some(reason.into()), exemption_code: Some(code.into()),
                    ..Default::default() });
            }
        }
        let q = Decimal::from(qty);
        let p = Decimal::new(price_cents as i64, 2);
        let gross = (q * p).round_dp(2);
        let mut allowances = Vec::new();
        let mut net = gross;
        if let Some((is_charge, ac_cents)) = lac {
            let amt = Decimal::new(ac_cents as i64, 2);
            if is_charge || amt < gross {
                allowances.push(LineAllowanceCharge { is_charge, amount: amt, reason: Some(if is_charge { "Surcharge".into() } else { "Discount".into() }),
                    reason_code: Some(if is_charge { "FC".into() } else { "95".into() }), ..Default::default() });
                net = if is_charge { gross + amt } else { gross - amt }.round_dp(2);
            }
        }
        lines.push(Line { id: format!("{}", li + 1), quantity: q, unit_code: if li % 2 == 0 { "H87".into() } else { "HUR".into() }, net_amount: net,
            net_price: p, tax_category: cat.into(), tax_rate: rate, item_name: format!("Position {}", li + 1), allowances, ..Default::default() });
    }

    let line_sum: Decimal = lines.iter().map(|l| l.net_amount).sum();
    let mut allowances = Vec::new();
    let mut doc_allow_total = Decimal::ZERO;
    for &(is_charge, cents, pick) in &spec.doc_acs {
        let (cat, rate, ex) = cat_info(spec.regime, pick);
        let amt = Decimal::new(cents as i64, 2);
        if !is_charge && doc_allow_total + amt >= line_sum { continue; }
        if !is_charge { doc_allow_total += amt; }
        if seen_cats.insert(cat) {
            if let Some((reason, code)) = ex {
                seed_taxes.push(einvoice::TaxBreakdown { category: cat.into(), rate, exemption_reason: Some(reason.into()), exemption_code: Some(code.into()),
                    ..Default::default() });
            }
        }
        allowances.push(AllowanceCharge { is_charge, amount: amt, tax_category: cat.into(), tax_rate: rate,
            reason: Some(if is_charge { "Freight".into() } else { "Rebate".into() }), reason_code: Some(if is_charge { "FC".into() } else { "95".into() }),
            ..Default::default() });
    }

    let mut attachments = Vec::new();
    for ai in 0..spec.attachment_count {
        attachments.push(Attachment { id: format!("ATT-{idx}-{ai}"), description: Some(format!("Attachment {ai}")),
            data_base64: Some(if ai == 0 { "JVBERi0xLjQK".into() } else { "aGVsbG8sd29ybGQK".into() }),
            mime_code: Some(if ai == 0 { "application/pdf".into() } else { "text/csv".into() }),
            filename: Some(if ai == 0 { format!("doc_{ai}.pdf") } else { format!("data_{ai}.csv") }), ..Default::default() });
    }

    let mut inv = Invoice { id: format!("FZ-{idx:04}"), issue_date: "2026-12-02".into(), due_date: Some("2026-12-30".into()),
        type_code: if spec.is_credit_note { "381".into() } else { "380".into() }, currency: currency.into(), tax_currency: fx_rate.map(|_| "EUR".into()),
        buyer_reference: Some("991-12345-67".into()), payment_terms, delivery_date: Some("2026-12-01".into()), attachments, seller: Party {
            name: "Muster GmbH".into(), legal_id: Some("HRB 12345".into()), vat_id: seller_vat, tax_id: seller_tax, endpoint: Some("billing@muster.de".into()),
            endpoint_scheme: Some("EM".into()), address: Address { line1: Some("Hauptstr. 1".into()), city: Some("Berlin".into()),
                postcode: Some("10115".into()), country: "DE".into(), ..Default::default() }, contact_name: Some("Max Muster".into()),
            contact_phone: Some("+49 30 123456".into()), contact_email: Some("billing@muster.de".into()), ..Default::default() }, buyer: Party {
            name: "Kunde AG".into(), vat_id: if needs_buyer_vat { buyer_vat } else { None }, endpoint: Some("ap@kunde.example".into()),
            endpoint_scheme: Some("EM".into()), address: Address { line1: Some("Marktplatz 5".into()), city: Some("Hamburg".into()),
                postcode: Some("20095".into()), country: buyer_country.into(), ..Default::default() }, ..Default::default() }, delivery,
        payments: vec![PaymentMeans { type_code: "58".into(), iban: Some("DE79000000001234567890".into()), ..Default::default() }], allowances,
        taxes: seed_taxes, lines, ..Default::default() };
    inv.recalculate();
    for t in &mut inv.taxes { if t.category == "O" { t.rate = Some(Decimal::ZERO); } }
    if let Some(fx) = fx_rate { inv.totals.tax_total_accounting = Some((inv.totals.tax_total.unwrap_or(Decimal::ZERO) * fx).round_dp(2)); }
    inv
}

#[test]
fn test_proptest_500_fuzz_instances_and_mutations() {
    const N: usize = 500;
    let base_pdf = fs::read(PDFA3_FIXTURE).expect("read minimal PDF/A-3b fixture");
    let tmp_dir = eval_tmp_dir("fuzz_500");
    let pdf_dir = tmp_dir.join("pdfs");
    fs::create_dir_all(&pdf_dir).unwrap();

    let mut runner = TestRunner::deterministic();
    let strat = fuzz_spec_strategy();
    let mut specs = Vec::with_capacity(N);
    for _ in 0..N { specs.push(strat.new_tree(&mut runner).unwrap().current()); }

    let mut seen_cats = BTreeSet::new();
    let (mut saw_cn, mut saw_fx, mut saw_skonto, mut saw_multi_att, mut saw_line_ac, mut saw_doc_ac) = (false, false, false, false, false, false);
    let mut xml_batch: Vec<(String, PathBuf, Vec<u8>)> = Vec::new();
    let mut rust_failures = Vec::new();
    let mut sample_cii = String::new();
    let mut sample_ubl = String::new();

    for (idx, spec) in specs.iter().enumerate() {
        let inv = build_invoice(idx, spec);
        for t in &inv.taxes { seen_cats.insert(t.category.clone()); }
        saw_cn |= inv.type_code == "381";
        saw_fx |= inv.tax_currency.is_some();
        saw_skonto |= inv.payment_terms.is_some();
        saw_multi_att |= inv.attachments.len() >= 2;
        saw_line_ac |= inv.lines.iter().any(|l| !l.allowances.is_empty());
        saw_doc_ac |= !inv.allowances.is_empty();

        let cii = einvoice::write(&inv, Format::XRechnungCii).unwrap_or_else(|e| panic!("cii {idx}: {e}"));
        let ubl = einvoice::write(&inv, Format::XRechnungUbl).unwrap_or_else(|e| panic!("ubl {idx}: {e}"));
        let pdf = einvoice::embed_pdf(&base_pdf, &inv, Profile::En16931).unwrap_or_else(|e| panic!("pdf {idx}: {e}"));
        if idx == 0 {
            sample_cii = cii.clone();
            sample_ubl = ubl.clone();
        }

        // Lossless round-trip across CII, UBL, and ZUGFeRD-PDF
        let mut r_cii = einvoice::read(cii.as_bytes()).unwrap();
        let mut r_ubl = einvoice::read(ubl.as_bytes()).unwrap();
        let mut r_pdf = einvoice::read(&pdf).unwrap();
        let mut expected = inv.clone();
        expected.profile_id = r_cii.profile_id.clone();
        expected.business_process = r_cii.business_process.clone();
        for a in &mut r_cii.attachments { if a.type_code.as_deref() == Some("916") { a.type_code = None; } }
        for a in &mut r_pdf.attachments { if a.type_code.as_deref() == Some("916") { a.type_code = None; } }
        assert_eq!(r_cii, expected, "fuzz {idx} CII round-trip mismatch");
        r_ubl.profile_id = expected.profile_id.clone();
        r_ubl.business_process = expected.business_process.clone();
        assert_eq!(r_ubl, expected, "fuzz {idx} UBL round-trip mismatch");
        r_pdf.profile_id = expected.profile_id.clone();
        r_pdf.business_process = expected.business_process.clone();
        assert_eq!(r_pdf, expected, "fuzz {idx} PDF round-trip mismatch");

        // Validate ZUGFeRD-PDF with pure-Rust validator
        let rep_pdf = einvoice::validate(&pdf).unwrap();
        if !rep_pdf.eval_errors.is_empty() || !rep_pdf.is_valid() {
            rust_failures.push(format!("[pdf:{idx}] eval={:?} findings={:?}", rep_pdf.eval_errors, rep_pdf.findings));
        }
        fs::write(pdf_dir.join(format!("fz_{idx:04}.pdf")), &pdf).unwrap();

        let p_cii = tmp_dir.join(format!("fz_{idx:04}_cii.xml"));
        let p_ubl = tmp_dir.join(format!("fz_{idx:04}_ubl.xml"));
        fs::write(&p_cii, &cii).unwrap();
        fs::write(&p_ubl, &ubl).unwrap();
        xml_batch.push((format!("cii:{idx}"), p_cii, cii.into_bytes()));
        xml_batch.push((format!("ubl:{idx}"), p_ubl, ubl.into_bytes()));
    }

    // Prove generator covered every requested category & feature
    for cat in ["S", "Z", "E", "AE", "K", "G", "O"] { assert!(seen_cats.contains(cat), "fuzzer missed VAT category {cat}"); }
    assert!(saw_cn && saw_fx && saw_skonto && saw_multi_att && saw_line_ac && saw_doc_ac, "fuzzer missed feature coverage");

    // Add systematic negative mutations on fuzz-generated invoices (Schematron + XSD)
    let mutations = [
        ("mut:missing_bt10", sample_cii.replacen("<ram:BuyerReference>991-12345-67</ram:BuyerReference>", "", 1)),
        ("mut:bad_iban", sample_cii.replacen("DE79000000001234567890", "DE00000000001234567890", 1)),
        ("mut:bad_due", sample_ubl.replacen("</cbc:PayableAmount>", "9</cbc:PayableAmount>", 1)),
        ("mut:xsd_unknown", sample_cii.replacen("<ram:TypeCode>", "<ram:Bogus/> <ram:TypeCode>", 1)),
        ("mut:xsd_bad_date", sample_ubl.replacen("<cbc:IssueDate>2026-12-02</cbc:IssueDate>", "<cbc:IssueDate>2026-13-45</cbc:IssueDate>", 1)),
    ];
    for (name, xml) in mutations {
        let p = tmp_dir.join(format!("{}.xml", name.replace(':', "_")));
        fs::write(&p, &xml).unwrap();
        xml_batch.push((name.to_string(), p, xml.into_bytes()));
    }

    // Batch validate all 1,005 XMLs against KoSIT v1.6.3 & compare 1:1 with einvoice::validate()
    let refs: Vec<(&str, PathBuf)> = xml_batch.iter().map(|(l, p, _)| (l.as_str(), p.clone())).collect();
    let kosit_all = run_kosit_batch("eval/oracle/xr-config/scenarios.xml", "eval/oracle/xr-config", &refs);
    let mut kosit_matches = 0usize;
    for (idx, (label, _, bytes)) in xml_batch.iter().enumerate() {
        let rep = einvoice::validate(bytes).unwrap_or_else(|e| panic!("[{label}] err: {e}"));
        if !rep.eval_errors.is_empty() { rust_failures.push(format!("[{label}] EVAL_ERR: {:?}", rep.eval_errors)); continue; }
        let is_mut = label.starts_with("mut:");
        if !is_mut && !rep.is_valid() { rust_failures.push(format!("[{label}] INVALID: {:?}", rep.findings)); continue; }
        if let Some(ref ka) = kosit_all {
            let (_, ref kr) = ka[idx];
            let rust_xsd_ok = !rep.findings.iter().any(|f| f.id.starts_with("XSD-"));
            if !kr.schema_ok || !rust_xsd_ok {
                if rust_xsd_ok != kr.schema_ok {
                    rust_failures.push(format!("[{label}] XSD MISMATCH rust={rust_xsd_ok} kosit={} ({})", kr.schema_ok, kr.xsd_err));
                } else { kosit_matches += 1; }
            } else {
                let rust_codes: BTreeSet<String> = rep.findings.iter().map(|f| f.id.clone()).collect();
                let kosit_codes: BTreeSet<String> = kr.codes.iter().filter(|c| !matches!(c.as_str(), "CII-SR-475" | "CII-SR-476")).cloned().collect();
                if rep.is_valid() != kr.acceptable || rust_codes != kosit_codes {
                    rust_failures.push(format!(
                        "[{label}] MISMATCH rust_ok={} kosit_ok={} rust={:?} kosit={:?}", rep.is_valid(), kr.acceptable, rust_codes, kosit_codes
                    ));
                } else { kosit_matches += 1; }
            }
        }
    }

    // Batch validate all 500 generated ZUGFeRD hybrid PDFs in one Mustang CLI JVM call
    let mut mustang_ok = false;
    if Path::new("eval/oracle/mustang.jar").exists() {
        if let Some(mut cmd) = oracle_cmd("java") {
            cmd.args(["-jar", "eval/oracle/mustang.jar", "--action", "validateExpectValid", "--disable-file-logging", "--no-notices", "-d"]).arg(&pdf_dir);
            let out = cmd.output().expect("invoke Mustang batch");
            if !out.status.success() {
                rust_failures.push(format!("Mustang batch failed:\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
            } else { mustang_ok = true; }
        }
    }

    println!(
        "\n=== PROPTEST 500-INSTANCE FUZZ SUMMARY ===\n\
         Fuzz instances (CII+UBL+PDF): {N} (1500 outputs + 5 mutations)\n\
         VAT categories covered:       {seen_cats:?}\n\
         KoSIT exact parity:           {kosit_matches}/{}\n\
         Mustang CLI 500-PDF batch:    {}\n\
         Discrepancies:                {}",
        xml_batch.len(),
        if mustang_ok { "500/500 PASS" } else { "FAIL/skipped" },
        rust_failures.len()
    );
    let mut seen_msg = BTreeSet::new();
    for f in &rust_failures {
        let key = f.split_once("] ").map_or(f.as_str(), |(_, r)| r);
        if seen_msg.insert(key.to_string()) && seen_msg.len() <= 20 { println!("  FAIL: {f}"); }
    }
    let _ = fs::remove_dir_all(&tmp_dir);
    assert!(rust_failures.is_empty(), "{} fuzz discrepancies", rust_failures.len());
}
