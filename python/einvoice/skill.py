r"""Read, write, convert, embed, and validate ZUGFeRD/Factur-X (all 5 profiles) and XRechnung (EN 16931) e-invoices in pure Rust.

- inputs: `bytes`/`bytearray`/`memoryview` (raw XML or PDF), `Path` (file), `str` (inline XML, never a file path)
- model: `Invoice` is a `dict` matching the Rust `serde` schema; decimal fields are strings for exact precision (`Decimal` accepted on write/recalculate); omitted optional keys default cleanly
- math: `inv.recalculate()` or `recalculate(inv)` recomputes `BG-23` VAT breakdown and `BG-22` totals; skips `GROUP`/`INFORMATION` lines; accounts for `BG-DEX-09` `third_party_payments`
- formats: `Format` enum or string (`xrechnung_cii`, `xrechnung_ubl`, `en16931_ubl`, `zugferd_{minimum,basicwl,basic,en16931,extended}`); CreditNote sets `type_code="381"`
- validation: `validate(src)` runs PDF/A-3 carrier checks (PDF only), compiled XSD checks (`XSD-*` fatal short-circuits Schematron), then precompiled official ISO Schematrons (EN 16931 + XRechnung 3.0.2 CIUS/Extension/CVD, or Factur-X 1.09.2/ZUGFeRD 2.5.2 per profile with in-memory codedb)
- errors: `EinvoiceError` (`XmlError`, `PdfError`, `ValidationError`, `UnsupportedFormatError`); unknown profile/format or malformed invoice dict raises `ValueError`
"""

from . import EinvoiceError, FieldSpec, Finding, Format, Invoice, PdfError, Profile, Severity
from . import UnsupportedFormatError, ValidationError, ValidationReport, XmlError
from . import convert, embed_pdf, field_specs, read, read_with_sources, recalculate, validate, write

__all__ = [
    "Profile", "Format", "Severity", "Finding", "ValidationReport", "FieldSpec",
    "Invoice", "read", "read_with_sources", "write", "convert", "embed_pdf", "validate", "recalculate", "field_specs",
    "EinvoiceError", "XmlError", "PdfError", "ValidationError", "UnsupportedFormatError",
]
