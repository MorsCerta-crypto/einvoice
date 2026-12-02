use einvoice::{Address, Format, Invoice, Line, Party, PaymentMeans, Profile};
use rust_decimal::Decimal;
use std::{fs, hint::black_box, time::Instant};

fn sample_invoice() -> Invoice {
    let mut inv = Invoice { id: "BENCH-2026-0001".into(), issue_date: "2026-12-02".into(), due_date: Some("2026-12-16".into()), type_code: "380".into(),
        currency: "EUR".into(), buyer_reference: Some("991-12345-67".into()), delivery_date: Some("2026-12-01".into()), seller: Party {
            name: "Muster GmbH".into(), vat_id: Some("DE123456789".into()), endpoint: Some("billing@muster.de".into()), endpoint_scheme: Some("EM".into()),
            address: Address { line1: Some("Hauptstr. 1".into()), city: Some("Berlin".into()), postcode: Some("10115".into()), country: "DE".into(),
                ..Default::default() }, contact_name: Some("Max Muster".into()), contact_phone: Some("+49 30 123456".into()),
            contact_email: Some("billing@muster.de".into()), ..Default::default() }, buyer: Party { name: "Behoerde Beispiel".into(),
            endpoint: Some("eingang@behoerde.de".into()), endpoint_scheme: Some("EM".into()), address: Address { line1: Some("Amtsweg 5".into()),
                city: Some("Hamburg".into()), postcode: Some("20095".into()), country: "DE".into(), ..Default::default() }, ..Default::default() },
        payments: vec![PaymentMeans { type_code: "58".into(), iban: Some("DE79000000001234567890".into()), ..Default::default() }], lines: (1..=5)
            .map(|i| Line { id: i.to_string(), quantity: Decimal::new(i, 0), unit_code: "HUR".into(), net_price: Decimal::new(12500, 2),
                net_amount: Decimal::new(12500 * i, 2), tax_category: "S".into(), tax_rate: Some(Decimal::new(19, 0)), item_name: format!("Position {i}"),
                ..Default::default() }).collect(), ..Default::default() };
    inv.recalculate();
    inv
}

fn bench<F: FnMut()>(name: &str, iters: u32, mut f: F) {
    let t0 = Instant::now();
    for _ in 0..iters { f(); }
    let elapsed = t0.elapsed();
    let per_op_us = elapsed.as_secs_f64() * 1e6 / iters as f64;
    let ops_sec = iters as f64 / elapsed.as_secs_f64();
    println!("{name:32} {per_op_us:9.1} us/op  ({ops_sec:8.1} ops/s, n={iters})");
}

fn main() {
    let inv = sample_invoice();
    let cii = einvoice::write(&inv, Format::XRechnungCii).unwrap();
    let ubl = einvoice::write(&inv, Format::XRechnungUbl).unwrap();
    let base_pdf = fs::read("tests/fixtures/minimal_pdfa3b.pdf").unwrap();
    let pdf = einvoice::embed_pdf(&base_pdf, &inv, Profile::En16931).unwrap();

    println!("=== einvoice Benchmarks ===");
    bench("read (CII XML)", 2000, || { black_box(einvoice::read(black_box(cii.as_bytes())).unwrap()); });
    bench("read (UBL XML)", 2000, || { black_box(einvoice::read(black_box(ubl.as_bytes())).unwrap()); });
    bench("read (ZUGFeRD PDF)", 500, || { black_box(einvoice::read(black_box(&pdf)).unwrap()); });
    bench("write (CII XML)", 2000, || { black_box(einvoice::write(black_box(&inv), Format::XRechnungCii).unwrap()); });
    bench("write (UBL XML)", 2000, || { black_box(einvoice::write(black_box(&inv), Format::XRechnungUbl).unwrap()); });
    bench("convert (CII -> UBL)", 1000, || {
        black_box(einvoice::convert(black_box(cii.as_bytes()), Format::XRechnungUbl).unwrap());
    });
    bench("embed_pdf (ZUGFeRD EN16931)", 500, || {
        black_box(einvoice::embed_pdf(black_box(&base_pdf), black_box(&inv), Profile::En16931).unwrap());
    });

    #[cfg(feature = "validate")]
    {
        bench("xsd_only (CII)", 2000, || {
            let mut rep = einvoice::ValidationReport::default();
            black_box(einvoice::schema::validate_xml(black_box(&cii), Profile::XRechnung, &mut rep).unwrap());
        });
        bench("validate cold (XRechnung CII)", 1, || {
            black_box(einvoice::validate(black_box(cii.as_bytes())).unwrap());
        });
        bench("validate warm (XRechnung CII)", 20, || {
            black_box(einvoice::validate(black_box(cii.as_bytes())).unwrap());
        });
        bench("validate cold (XRechnung UBL)", 1, || {
            black_box(einvoice::validate(black_box(ubl.as_bytes())).unwrap());
        });
        bench("validate warm (XRechnung UBL)", 20, || {
            black_box(einvoice::validate(black_box(ubl.as_bytes())).unwrap());
        });
        bench("validate cold (ZUGFeRD PDF)", 1, || { black_box(einvoice::validate(black_box(&pdf)).unwrap()); });
        bench("validate warm (ZUGFeRD PDF)", 20, || { black_box(einvoice::validate(black_box(&pdf)).unwrap()); });
    }
}
