"""Read, write, convert, embed, and validate ZUGFeRD/Factur-X and XRechnung (EN 16931) e-invoices.

All XML parsing, XSD structural validation, ISO Schematron execution, and PDF/A-3 hybrid embedding run in the compiled Rust core with zero Java or Python runtime dependencies.

```{python}
import einvoice

inv = einvoice.Invoice(
    id="INV-2026-1", issue_date="2026-12-02", due_date="2026-12-16",
    type_code="380", currency="EUR", buyer_reference="991-12345-67",
    delivery_date="2026-12-01",
    seller={"name": "Muster GmbH", "vat_id": "DE123456789", "endpoint": "billing@muster.de",
            "endpoint_scheme": "EM", "contact_name": "Max Muster", "contact_phone": "+49 30 123456",
            "contact_email": "billing@muster.de",
            "address": {"city": "Berlin", "postcode": "10115", "country": "DE"}},
    buyer={"name": "Behoerde Beispiel", "endpoint": "eingang@behoerde.de", "endpoint_scheme": "EM",
           "address": {"city": "Hamburg", "postcode": "20095", "country": "DE"}},
    payments=[{"type_code": "58", "iban": "DE79000000001234567890"}],
    lines=[{"id": "1", "quantity": "2", "unit_code": "HUR", "net_price": "100.00",
            "net_amount": "200.00", "tax_category": "S", "tax_rate": "19", "item_name": "Consulting"}],
).recalculate()

ubl = einvoice.write(inv, einvoice.Format.XRECHNUNG_UBL)
assert einvoice.validate(ubl).is_valid
assert einvoice.read(ubl)["totals"]["due_payable"] == "238"
```
"""
# - order: 1

from collections.abc import Mapping
from dataclasses import dataclass
from enum import Enum
import json
from pathlib import Path

from . import _native

__all__ = [
    "Profile", "Format", "Severity", "Finding", "ValidationReport", "FieldSpec",
    "Invoice", "read", "read_with_sources", "write", "convert", "embed_pdf", "validate", "recalculate", "field_specs",
]

DataInput = bytes | bytearray | memoryview | str | Path
SourceMap = dict[str, str]

"## Types"

class Profile(str, Enum):
    "Target ZUGFeRD/Factur-X or XRechnung profile."
    MINIMUM = "minimum"
    BASIC_WL = "basicwl"
    BASIC = "basic"
    EN16931 = "en16931"
    EXTENDED = "extended"
    XRECHNUNG = "xrechnung"

class Format(str, Enum):
    "Output XML syntax and profile combination."
    XRECHNUNG_CII = "xrechnung_cii"
    XRECHNUNG_UBL = "xrechnung_ubl"
    EN16931_UBL = "en16931_ubl"
    ZUGFERD_MINIMUM = "zugferd_minimum"
    ZUGFERD_BASIC_WL = "zugferd_basicwl"
    ZUGFERD_BASIC = "zugferd_basic"
    ZUGFERD_EN16931 = "zugferd_en16931"
    ZUGFERD_EXTENDED = "zugferd_extended"

class Severity(str, Enum):
    "Validation finding severity."
    FATAL = "Fatal"
    WARNING = "Warning"

@dataclass(frozen=True)
class Finding:
    "Single XSD, Schematron, or PDF carrier validation finding."
    id: str # Official rule identifier (e.g. `BR-CO-10`, `XSD-ORDER`, `FX-PDF-XMP`)
    severity: Severity # `Severity.FATAL` or `Severity.WARNING`
    message: str # Human-readable rule text
    context: str # XML XPath or PDF section where the rule fired

@dataclass(frozen=True)
class ValidationReport:
    "Result of validating an e-invoice against XSD, ISO Schematron, and PDF carrier rules."
    findings: list[Finding] # All fatal and warning findings
    rules_checked: int # Total assertions evaluated
    eval_errors: list[str] # Any XPath evaluation errors (empty on healthy schemas)
    profile: str | None = None # Detected profile (e.g. `XRECHNUNG`, `EN 16931`)
    syntax: str | None = None # Detected XML syntax (`CII` or `UBL`)
    ruleset_version: str | None = None # Bundled ruleset version used for validation

    @property
    def is_valid(self) -> bool:
        "True when `eval_errors` is empty and no finding has `Severity.FATAL`."
        return not self.eval_errors and not any(f.severity == Severity.FATAL for f in self.findings)

    @property
    def fatal_ids(self) -> list[str]:
        "Rule IDs of all fatal findings."
        return [f.id for f in self.findings if f.severity == Severity.FATAL]

    @property
    def warning_ids(self) -> list[str]:
        "Rule IDs of all warning findings."
        return [f.id for f in self.findings if f.severity == Severity.WARNING]

@dataclass(frozen=True)
class FieldSpec:
    "One declarative Business Term mapping compiled from `specs/fields.tsv`."
    scope: str # Struct scope (`doc`, `line`, `doc_ext`, `line_ext`, ...)
    bt: str # EN 16931 or ZUGFeRD Business Term ID (`BT-*`)
    field: str # Canonical model field name
    profiles: int # Profile bitmask (`MIN=1`, `BWL=2`, `BAS=4`, `EN=8`, `EXT=16`, `XR=32`)
    kind: str # Value kind (`str`, `opt`, `date`, `dec`, `opt_dec_cur`, ...)
    cii: str # Relative UN/CEFACT CII XML path
    ubl: str # Relative OASIS UBL 2.1 XML path (`-` for CII-only fields)

class Invoice(dict):
    "Canonical EN 16931 / ZUGFeRD / XRechnung invoice dictionary with Rust-backed serialization and math."

    def recalculate(self) -> "Invoice":
        "Recompute `taxes` (`BG-23`) and `totals` (`BG-22`) in place via Rust `Invoice::recalculate()` and return `self`."
        updated = json.loads(_native.recalculate_json(_dump_json(self)))
        self.clear()
        self.update(updated)
        return self

    def to_xml(
        self,
        fmt: Format | str = Format.XRECHNUNG_CII, # Target syntax and profile
    ) -> str:
        "Serialize this invoice to CII or UBL XML."
        return write(self, fmt)

    def to_pdf(
        self,
        base_pdf: bytes | bytearray | memoryview | Path, # Base PDF/A-3b document bytes or file path
        profile: Profile | str = Profile.EN16931, # Target ZUGFeRD/Factur-X or XRechnung profile
    ) -> bytes:
        "Embed this invoice as ZUGFeRD/Factur-X CII XML into `base_pdf`."
        return embed_pdf(base_pdf, self, profile)

    def to_json(self) -> str:
        "Serialize this invoice to canonical JSON."
        return _dump_json(self)

    @classmethod
    def from_json(cls, text: str) -> "Invoice":
        "Load an `Invoice` from a canonical JSON string."
        return cls(json.loads(text))

def _to_bytes(data: DataInput) -> bytes:
    if isinstance(data, Path): return data.read_bytes()
    if isinstance(data, str): return data.encode("utf-8")
    if isinstance(data, (bytes, bytearray, memoryview)): return bytes(data)
    raise TypeError(f"expected bytes, str, or Path, got {type(data).__name__}")

def _dump_json(invoice: Mapping) -> str: return json.dumps(invoice, default=str)

def _enum_str(val: Enum | str) -> str: return val.value if isinstance(val, Enum) else str(val)

"## API"

def read(
    data: DataInput, # Raw XML/PDF bytes, inline XML `str`, or `Path` to a file
) -> Invoice:
    "Read any e-invoice (auto-detects ZUGFeRD/Factur-X PDF, UN/CEFACT CII XML, or OASIS UBL 2.1 XML)."
    return Invoice(json.loads(_native.read_json(_to_bytes(data))))

def read_with_sources(
    data: DataInput, # Raw XML/PDF bytes, inline XML `str`, or `Path` to a file
) -> tuple[Invoice, SourceMap]:
    "Read any e-invoice together with concrete per-instance XML path source locations."
    raw = json.loads(_native.read_with_sources_json(_to_bytes(data)))
    return Invoice(raw["invoice"]), dict(raw["sources"])

def write(
    invoice: Mapping, # Canonical `Invoice` or compatible dict (missing optional fields default cleanly)
    fmt: Format | str = Format.XRECHNUNG_CII, # Target syntax and profile
) -> str:
    "Serialize a canonical invoice mapping to CII or UBL XML."
    return _native.write_json(_dump_json(invoice), _enum_str(fmt))

def convert(
    data: DataInput, # Raw XML/PDF bytes, inline XML `str`, or `Path`
    target: Format | str = Format.XRECHNUNG_UBL, # Destination syntax and profile
) -> str:
    "Convert any e-invoice (PDF, CII, or UBL) directly to `target` XML format."
    return _native.convert(_to_bytes(data), _enum_str(target))

def embed_pdf(
    base_pdf: bytes | bytearray | memoryview | Path, # Base PDF/A-3b document bytes or `Path`
    invoice: Mapping, # Canonical `Invoice` or compatible dict
    profile: Profile | str = Profile.EN16931, # Target ZUGFeRD/Factur-X or XRechnung profile
) -> bytes:
    "Embed an invoice as ZUGFeRD/Factur-X CII XML into a base PDF/A-3 document."
    pdf_bytes = base_pdf.read_bytes() if isinstance(base_pdf, Path) else bytes(base_pdf)
    return _native.embed_pdf_json(pdf_bytes, _dump_json(invoice), _enum_str(profile))

def validate(
    data: DataInput, # Raw XML/PDF bytes, inline XML `str`, or `Path`
) -> ValidationReport:
    "Validate an e-invoice against compiled XSD grammars, official ISO Schematrons, and PDF/A-3 carrier checks."
    raw = json.loads(_native.validate_json(_to_bytes(data)))
    findings = [Finding(f["id"], Severity(f["severity"]), f["message"], f["context"]) for f in raw["findings"]]
    return ValidationReport(findings=findings, rules_checked=raw["rules_checked"], eval_errors=raw["eval_errors"],
        profile=raw.get("profile"), syntax=raw.get("syntax"), ruleset_version=raw.get("ruleset_version"))

def recalculate(
    invoice: Mapping, # Canonical `Invoice` or compatible dict
) -> Invoice:
    "Return a new `Invoice` with `BG-23` VAT breakdown and `BG-22` totals recomputed by Rust."
    return Invoice(json.loads(_native.recalculate_json(_dump_json(invoice))))

def field_specs() -> list[FieldSpec]:
    "Return all compiled EN 16931 and ZUGFeRD `EXTENDED` Business Term mappings from `specs/fields.tsv`."
    return [FieldSpec(**row) for row in json.loads(_native.field_specs_json())]
