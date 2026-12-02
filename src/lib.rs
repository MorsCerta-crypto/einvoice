//! Concise, spec-driven Rust library for ZUGFeRD & XRechnung (EN 16931) e-invoices.
//!
//! ```no_run
//! use einvoice::{Format, Profile};
//! let bytes = std::fs::read("invoice.xml").unwrap();
//! let inv = einvoice::read(&bytes).unwrap();
//! let report = einvoice::validate(&bytes).unwrap();
//! let ubl = einvoice::write(&inv, Format::XRechnungUbl).unwrap();
//! ```

pub mod codec;
pub mod model;
pub mod pdf;
pub mod schema;
pub mod validate;

pub use codec::{FIELD_SPECS, FieldSpec, Syntax};
pub use model::{
    Address, AllowanceCharge, Attachment, Classification, Delivery, ExtendedDoc, ExtendedLine, Format, IdWithScheme, Invoice, ItemAttribute, Line,
    LineAllowanceCharge, Note, Party, Payee, PaymentMeans, PrecedingInvoice, Profile, TaxBreakdown, TaxRep, ThirdPartyPayment, Totals,
};
pub use validate::{Finding, Severity, ValidationReport};

/// Read any e-invoice (auto-detects ZUGFeRD/Factur-X PDF, UN/CEFACT CII XML, or OASIS UBL XML).
pub fn read(data: &[u8]) -> Result<Invoice, String> {
    if pdf::is_pdf(data) { let xml = pdf::extract_xml(data)?; codec::read_xml(&xml) }
    else { let xml = std::str::from_utf8(data).map_err(|e| format!("Invalid UTF-8: {e}"))?; codec::read_xml(xml) }
}

/// Serialize a canonical `Invoice` to CII or UBL XML for the requested `Format`.
pub fn write(invoice: &Invoice, format: Format) -> Result<String, String> { codec::write_xml(invoice, format) }

/// Convert any e-invoice (PDF, CII, or UBL) directly to another target `Format`.
pub fn convert(data: &[u8], target: Format) -> Result<String, String> { let inv = read(data)?; write(&inv, target) }

/// Embed an `Invoice` as ZUGFeRD/Factur-X CII XML into a base PDF/A-3 document.
pub fn embed_pdf(base_pdf: &[u8], invoice: &Invoice, profile: Profile) -> Result<Vec<u8>, String> {
    let fmt = if profile == Profile::XRechnung { Format::XRechnungCii } else { Format::Zugferd(profile) };
    let xml = write(invoice, fmt)?;
    pdf::embed_xml(base_pdf, &xml, profile)
}

/// Validate raw e-invoice bytes (PDF, CII, or UBL) against official EN 16931 + XRechnung Schematrons.
pub fn validate(data: &[u8]) -> Result<ValidationReport, String> { validate::validate_bytes(data) }
