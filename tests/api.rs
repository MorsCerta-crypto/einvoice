use einvoice::{Address, Error, Format, Invoice, Line, Party, PaymentMeans, Profile};
use rust_decimal::Decimal;
use std::fs;

fn sample_invoice() -> Invoice {
    let mut inv = Invoice { id: "API-2026-0001".into(), issue_date: "2026-12-02".into(), type_code: "380".into(), currency: "EUR".into(),
        buyer_reference: Some("991-12345-67".into()), seller: Party { name: "Muster GmbH".into(), vat_id: Some("DE123456789".into()),
            address: Address { city: Some("Berlin".into()), postcode: Some("10115".into()), country: "DE".into(), ..Default::default() }, ..Default::default()
        }, buyer: Party { name: "Kunde AG".into(),
            address: Address { city: Some("Hamburg".into()), postcode: Some("20095".into()), country: "DE".into(), ..Default::default() }, ..Default::default()
        }, payments: vec![PaymentMeans { type_code: "58".into(), iban: Some("DE79000000001234567890".into()), ..Default::default() }], lines: vec![Line {
            id: "1".into(),
            quantity: Decimal::new(2, 0),
            unit_code: "HUR".into(),
            net_price: Decimal::new(10000, 2),
            net_amount: Decimal::new(20000, 2),
            tax_category: "S".into(),
            tax_rate: Some(Decimal::new(19, 0)),
            item_name: "Consulting".into(),
            ..Default::default()
        }], ..Default::default() };
    inv.recalculate();
    inv
}

#[test]
fn test_typed_errors_and_core_roundtrip() {
    assert!(matches!(einvoice::read(b"<broken"), Err(Error::Xml(_))));
    assert!(matches!(einvoice::read(b"<UnknownRoot/>"), Err(Error::UnsupportedFormat(_))));
    assert!(matches!(einvoice::read(b"%PDF-1.7\nnot a real pdf"), Err(Error::Pdf(_))));

    let err: Box<dyn std::error::Error> = Box::new(einvoice::read(b"<UnknownRoot/>").unwrap_err());
    assert!(err.to_string().contains("UnknownRoot"));

    let inv = sample_invoice();
    let cii = einvoice::write(&inv, Format::XRechnungCii).unwrap();
    let ubl = einvoice::convert(cii.as_bytes(), Format::XRechnungUbl).unwrap();
    let back = einvoice::read(ubl.as_bytes()).unwrap();
    assert_eq!(back.id, inv.id);
    assert_eq!(back.totals.due_payable, inv.totals.due_payable);

    let base_pdf = fs::read("tests/fixtures/minimal_pdfa3b.pdf").unwrap();
    let pdf = einvoice::embed_pdf(&base_pdf, &inv, Profile::En16931).unwrap();
    let from_pdf = einvoice::read(&pdf).unwrap();
    assert_eq!(from_pdf.id, inv.id);
}

#[cfg(feature = "serde")]
#[test]
fn test_serde_feature_derives_and_defaults() {
    use serde::{Deserialize, Serialize, de::value::{Error as DeErr, MapDeserializer}};

    fn assert_serde<T: Serialize + for<'de> Deserialize<'de>>() {}
    assert_serde::<Invoice>();
    assert_serde::<Profile>();
    assert_serde::<Format>();
    assert_serde::<einvoice::Syntax>();

    // Sparse map deserialization proves #[serde(default)] works across nested Invoice structs
    let sparse: Invoice = Invoice::deserialize(MapDeserializer::<_, DeErr>::new(
        [("id", "SPARSE-1"), ("issue_date", "2026-12-02"), ("type_code", "380"), ("currency", "EUR")].into_iter())).unwrap();
    assert_eq!(sparse.id, "SPARSE-1");
    assert_eq!(sparse.currency, "EUR");
    assert!(sparse.lines.is_empty());
}
