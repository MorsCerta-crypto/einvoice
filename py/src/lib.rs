use einvoice::{Error, FIELD_SPECS, Format, Invoice, Profile};
use pyo3::{create_exception, exceptions::{PyException, PyValueError}, prelude::*, types::PyBytes};

create_exception!(einvoice._native, EinvoiceError, PyException, "Base error raised by einvoice.");
create_exception!(einvoice._native, XmlError, EinvoiceError, "Raised on XML parsing or serialization failures.");
create_exception!(einvoice._native, PdfError, EinvoiceError, "Raised on PDF/A-3 parsing, extraction, or embedding failures.");
create_exception!(einvoice._native, ValidationError, EinvoiceError, "Raised on Schematron or XSD validation engine failures.");
create_exception!(einvoice._native, UnsupportedFormatError, EinvoiceError, "Raised when an input document has an unsupported root or format.");

fn to_py_err(err: Error) -> PyErr {
    match err {
        Error::Xml(m) => XmlError::new_err(m), Error::Pdf(m) => PdfError::new_err(m), Error::Validation(m) => ValidationError::new_err(m),
        Error::UnsupportedFormat(m) => UnsupportedFormatError::new_err(m)
    }
}

fn parse_profile(s: &str) -> PyResult<Profile> {
    let t = s.trim();
    if t.starts_with("urn:") { return Ok(Profile::from_urn(t)); }
    match t.to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "minimum" | "min" => Ok(Profile::Minimum), "basicwl" | "basic_wl" | "bwl" => Ok(Profile::BasicWl), "basic" | "bas" => Ok(Profile::Basic),
        "en16931" | "en_16931" | "en" | "comfort" => Ok(Profile::En16931), "extended" | "ext" => Ok(Profile::Extended),
        "xrechnung" | "xr" => Ok(Profile::XRechnung), _ => Err(PyValueError::new_err(format!("unknown profile: {s}")))
    }
}

fn parse_format(s: &str) -> PyResult<Format> {
    let norm = s.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    if let Some(p) = norm.strip_prefix("zugferd:").or_else(|| norm.strip_prefix("zugferd_")) { return Ok(Format::Zugferd(parse_profile(p)?)); }
    match norm.as_str() {
        "xrechnung_cii" | "cii" => Ok(Format::XRechnungCii), "xrechnung_ubl" | "ubl" => Ok(Format::XRechnungUbl), "en16931_ubl" => Ok(Format::En16931Ubl),
        _ => Err(PyValueError::new_err(format!("unknown format: {s}")))
    }
}

fn parse_invoice(invoice_json: &str) -> PyResult<Invoice> {
    serde_json::from_str(invoice_json).map_err(|e| PyValueError::new_err(format!("invalid invoice data: {e}")))
}

#[pyfunction]
fn read_json(py: Python<'_>, data: &[u8]) -> PyResult<String> {
    let inv = py.allow_threads(|| einvoice::read(data)).map_err(to_py_err)?;
    serde_json::to_string(&inv).map_err(|e| EinvoiceError::new_err(e.to_string()))
}

#[pyfunction]
fn read_with_sources_json(py: Python<'_>, data: &[u8]) -> PyResult<String> {
    let (invoice, sources) = py.allow_threads(|| einvoice::read_with_sources(data)).map_err(to_py_err)?;
    serde_json::to_string(&serde_json::json!({ "invoice": invoice, "sources": sources })).map_err(|e| EinvoiceError::new_err(e.to_string()))
}

#[pyfunction]
fn write_json(py: Python<'_>, invoice_json: &str, fmt: &str) -> PyResult<String> {
    let inv = parse_invoice(invoice_json)?;
    let target = parse_format(fmt)?;
    py.allow_threads(|| einvoice::write(&inv, target)).map_err(to_py_err)
}

#[pyfunction]
fn convert(py: Python<'_>, data: &[u8], target: &str) -> PyResult<String> {
    let fmt = parse_format(target)?;
    py.allow_threads(|| einvoice::convert(data, fmt)).map_err(to_py_err)
}

#[pyfunction]
fn embed_pdf_json<'py>(py: Python<'py>, base_pdf: &[u8], invoice_json: &str, profile: &str) -> PyResult<Bound<'py, PyBytes>> {
    let inv = parse_invoice(invoice_json)?;
    let prof = parse_profile(profile)?;
    let out = py.allow_threads(|| einvoice::embed_pdf(base_pdf, &inv, prof)).map_err(to_py_err)?;
    Ok(PyBytes::new(py, &out))
}

#[pyfunction]
fn recalculate_json(invoice_json: &str) -> PyResult<String> {
    let mut inv = parse_invoice(invoice_json)?;
    inv.recalculate();
    serde_json::to_string(&inv).map_err(|e| EinvoiceError::new_err(e.to_string()))
}

#[pyfunction]
fn validate_json(py: Python<'_>, data: &[u8]) -> PyResult<String> {
    let rep = py.allow_threads(|| einvoice::validate(data)).map_err(to_py_err)?;
    serde_json::to_string(&rep).map_err(|e| EinvoiceError::new_err(e.to_string()))
}

#[pyfunction]
fn field_specs_json() -> PyResult<String> {
    let rows: Vec<serde_json::Value> = FIELD_SPECS.iter().map(|s| {
        serde_json::json!({
            "scope": s.scope, "bt": s.bt, "field": s.field, "profiles": s.profiles, "kind": s.kind, "cii": s.cii, "ubl": s.ubl,
        })
    }).collect();
    serde_json::to_string(&rows).map_err(|e| EinvoiceError::new_err(e.to_string()))
}

#[pymodule]
fn _native(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("EinvoiceError", py.get_type::<EinvoiceError>())?;
    m.add("XmlError", py.get_type::<XmlError>())?;
    m.add("PdfError", py.get_type::<PdfError>())?;
    m.add("ValidationError", py.get_type::<ValidationError>())?;
    m.add("UnsupportedFormatError", py.get_type::<UnsupportedFormatError>())?;
    m.add_function(wrap_pyfunction!(read_json, m)?)?;
    m.add_function(wrap_pyfunction!(read_with_sources_json, m)?)?;
    m.add_function(wrap_pyfunction!(write_json, m)?)?;
    m.add_function(wrap_pyfunction!(convert, m)?)?;
    m.add_function(wrap_pyfunction!(embed_pdf_json, m)?)?;
    m.add_function(wrap_pyfunction!(recalculate_json, m)?)?;
    m.add_function(wrap_pyfunction!(validate_json, m)?)?;
    m.add_function(wrap_pyfunction!(field_specs_json, m)?)?;
    Ok(())
}
