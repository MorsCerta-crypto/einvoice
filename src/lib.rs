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
#[cfg(feature = "validate")] pub mod schema;
#[cfg(feature = "validate")] pub mod validate;

pub use codec::{FIELD_SPECS, FieldSpec, Syntax};
pub use model::{
    Address, AllowanceCharge, Attachment, Classification, Delivery, ExtendedDoc, ExtendedLine, Format, IdWithScheme, Invoice, ItemAttribute, Line,
    LineAllowanceCharge, Note, Party, Payee, PaymentMeans, PrecedingInvoice, Profile, TaxBreakdown, TaxRep, ThirdPartyPayment, Totals,
};
#[cfg(feature = "validate")] pub use validate::{Finding, Severity, ValidationReport};

/// Library error type covering XML, PDF, validation, and unsupported format failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error { Xml(String), Pdf(String), Validation(String), UnsupportedFormat(String) }

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Xml(m) => write!(f, "XML error: {m}"), Self::Pdf(m) => write!(f, "PDF error: {m}"), Self::Validation(m) => write!(f, "Validation error: {m}"),
            Self::UnsupportedFormat(m) => write!(f, "Unsupported format: {m}")
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Read any e-invoice (auto-detects ZUGFeRD/Factur-X PDF, UN/CEFACT CII XML, or OASIS UBL XML).
pub fn read(data: &[u8]) -> Result<Invoice> {
    if pdf::is_pdf(data) { let xml = pdf::extract_xml(data)?; codec::read_xml(&xml) }
    else { let xml = std::str::from_utf8(data).map_err(|e| Error::Xml(format!("Invalid UTF-8: {e}")))?; codec::read_xml(xml) }
}

/// Read any e-invoice together with concrete per-instance XML path source locations.
pub fn read_with_sources(data: &[u8]) -> Result<(Invoice, std::collections::BTreeMap<String, String>)> {
    if pdf::is_pdf(data) { let xml = pdf::extract_xml(data)?; codec::read_xml_with_sources(&xml) } else {
        let xml = std::str::from_utf8(data).map_err(|e| Error::Xml(format!("Invalid UTF-8: {e}")))?;
        codec::read_xml_with_sources(xml)
    }
}

/// Serialize a canonical `Invoice` to CII or UBL XML for the requested `Format`.
pub fn write(invoice: &Invoice, format: Format) -> Result<String> { codec::write_xml(invoice, format) }

/// Convert any e-invoice (PDF, CII, or UBL) directly to another target `Format`.
pub fn convert(data: &[u8], target: Format) -> Result<String> { let inv = read(data)?; write(&inv, target) }

/// Embed an `Invoice` as ZUGFeRD/Factur-X CII XML into a base PDF/A-3 document.
pub fn embed_pdf(base_pdf: &[u8], invoice: &Invoice, profile: Profile) -> Result<Vec<u8>> {
    let fmt = if profile == Profile::XRechnung { Format::XRechnungCii } else { Format::Zugferd(profile) };
    let xml = write(invoice, fmt)?;
    pdf::embed_xml(base_pdf, &xml, profile)
}

/// Validate raw e-invoice bytes (PDF, CII, or UBL) against official XSD + ISO Schematron rules.
#[cfg(feature = "validate")]
pub fn validate(data: &[u8]) -> Result<ValidationReport> { validate::validate_bytes(data) }
