"Minimal, spec-driven Rust library for ZUGFeRD/Factur-X and XRechnung (EN 16931) e-invoices with Python bindings."
# - publish: false

from ._native import EinvoiceError, PdfError, UnsupportedFormatError, ValidationError, XmlError, __version__
from .core import *

__all__ = [
    "__version__", "Profile", "Format", "Severity", "Finding", "ValidationReport",
    "FieldSpec", "Invoice", "read", "read_with_sources", "write", "convert", "embed_pdf", "validate",
    "recalculate", "field_specs",
    "EinvoiceError", "XmlError", "PdfError", "ValidationError", "UnsupportedFormatError",
]
