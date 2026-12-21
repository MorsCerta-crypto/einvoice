from decimal import Decimal
from pathlib import Path
import pytest

import einvoice
from einvoice import EinvoiceError, Format, Invoice, PdfError, Profile, Severity, UnsupportedFormatError, XmlError

FIXTURE_PDF = Path(__file__).parent / "fixtures" / "minimal_pdfa3b.pdf"

def _sample_invoice() -> Invoice:
    seller_addr = dict(line1="Hauptstr. 1", city="Berlin", postcode="10115", country="DE")
    buyer_addr = dict(line1="Amtsweg 5", city="Hamburg", postcode="20095", country="DE")
    seller = dict(name="Muster GmbH", vat_id="DE123456789", endpoint="billing@muster.de", endpoint_scheme="EM",
        contact_name="Max Muster", contact_phone="+49 30 123456", contact_email="billing@muster.de", address=seller_addr)
    buyer = dict(name="Behoerde Beispiel", endpoint="eingang@behoerde.de", endpoint_scheme="EM", address=buyer_addr)
    line = dict(id="1", quantity=Decimal("2"), unit_code="HUR", net_price=Decimal("125.50"), net_amount=Decimal("251.00"),
        tax_category="S", tax_rate=Decimal("19"), item_name="Rust Consulting")
    return Invoice(id="PY-2026-0001", issue_date="2026-12-02", due_date="2026-12-16", type_code="380", currency="EUR",
        buyer_reference="991-12345-67", delivery_date="2026-12-01", seller=seller, buyer=buyer,
        payments=[dict(type_code="58", iban="DE79000000001234567890")], lines=[line]).recalculate()

def test_roundtrip_convert_and_validate():
    inv = _sample_invoice()
    assert inv["totals"]["due_payable"] == "298.69"

    cii = inv.to_xml(Format.XRECHNUNG_CII)
    ubl = einvoice.convert(cii, Format.XRECHNUNG_UBL)
    rep_cii, rep_ubl = einvoice.validate(cii), einvoice.validate(ubl)
    assert rep_cii.is_valid and rep_cii.rules_checked > 500
    assert (rep_cii.profile, rep_cii.syntax, rep_cii.ruleset_version) == ('XRECHNUNG', 'CII', 'KoSIT XRechnung 3.0.2 / EN 16931')
    assert rep_ubl.is_valid and rep_ubl.rules_checked > 500
    assert (rep_ubl.profile, rep_ubl.syntax, rep_ubl.ruleset_version) == ('XRECHNUNG', 'UBL', 'KoSIT XRechnung 3.0.2 / EN 16931')

    re_read = einvoice.read(ubl)
    assert re_read["id"] == inv["id"]
    assert re_read["totals"]["due_payable"] == "298.69"

def test_zugferd_pdf_embed_extract_and_validate(tmp_path):
    inv = _sample_invoice()
    hybrid = inv.to_pdf(FIXTURE_PDF, Profile.EN16931)
    out_path = tmp_path / "hybrid.pdf"
    out_path.write_bytes(hybrid)

    extracted = einvoice.read(out_path)
    assert extracted["id"] == inv["id"]
    rep = einvoice.validate(out_path)
    assert rep.is_valid

def test_xsd_and_schematron_failures_and_errors():
    ubl = _sample_invoice().to_xml(Format.XRECHNUNG_UBL)
    bad_date = ubl.replace("<cbc:IssueDate>2026-12-02</cbc:IssueDate>", "<cbc:IssueDate>2026-13-45</cbc:IssueDate>")
    rep = einvoice.validate(bad_date)
    assert not rep.is_valid
    assert any(f.id == "XSD-TYPE" and f.severity == Severity.FATAL for f in rep.findings)

    with pytest.raises(UnsupportedFormatError): einvoice.read("<Unknown/>")
    with pytest.raises(XmlError): einvoice.read("<broken")
    with pytest.raises(PdfError): einvoice.read(b"%PDF-1.7\nnot a pdf")
    with pytest.raises(ValueError): einvoice.write(_sample_invoice(), "bogus_format")
    assert issubclass(XmlError, EinvoiceError) and issubclass(PdfError, EinvoiceError)

def test_schematron_finding_concrete_xpath():
    inv = _sample_invoice()
    inv["lines"] = [inv["lines"][0], dict(inv["lines"][0], id="2", item_name="Second Line")]
    inv.recalculate()
    ubl = inv.to_xml(Format.XRECHNUNG_UBL)
    idx = ubl.index("<cbc:ID>2</cbc:ID>")
    bad_ubl = ubl[:idx] + ubl[idx:].replace(">251</cbc:LineExtensionAmount>", ">999.00</cbc:LineExtensionAmount>", 1)
    assert bad_ubl != ubl
    rep = einvoice.validate(bad_ubl)
    assert not rep.is_valid
    by_id = {f.id: f.context for f in rep.findings}
    assert by_id.get("PEPPOL-EN16931-R120") == "/Invoice/InvoiceLine[2]"
    assert by_id.get("BR-CO-10") == "/Invoice/LegalMonetaryTotal"

def test_read_with_sources_and_attachment_metadata():
    inv = _sample_invoice()
    inv["lines"] = [inv["lines"][0], dict(inv["lines"][0], id="2", item_name="Second Line")]
    inv["attachments"] = [dict(id="", type_code="916", description="Timesheet", mime_code="application/pdf", filename="hours.pdf", data_base64="JVBERi0x")]
    inv.recalculate()
    cii = inv.to_xml(Format.XRECHNUNG_CII)
    parsed_cii, srcs_cii = einvoice.read_with_sources(cii)
    att = parsed_cii["attachments"][0]
    assert (att["id"], att["type_code"], att["filename"], att["mime_code"]) == ("", "916", "hours.pdf", "application/pdf")
    assert srcs_cii["attachments[0].type_code"].endswith("/AdditionalReferencedDocument/TypeCode")
    ubl = inv.to_xml(Format.XRECHNUNG_UBL)
    parsed_ubl, srcs_ubl = einvoice.read_with_sources(ubl)
    assert (parsed_ubl["attachments"][0]["id"], parsed_ubl["attachments"][0]["filename"]) == ("", "hours.pdf")
    assert srcs_ubl["id"] == "/Invoice/ID"
    assert srcs_ubl["lines[0].net_amount"] == "/Invoice/InvoiceLine[1]/LineExtensionAmount"
    assert srcs_ubl["lines[1].net_amount"] == "/Invoice/InvoiceLine[2]/LineExtensionAmount"
    assert srcs_ubl["attachments[0].filename"].endswith("/EmbeddedDocumentBinaryObject/@filename")
    inv["attachments"][0]["id"] = "ATT-1"
    assert einvoice.validate(inv.to_xml(Format.XRECHNUNG_UBL)).is_valid

def test_field_specs_and_json_helpers():
    specs = einvoice.field_specs()
    assert any(s.bt == "BT-1" and s.field == "id" for s in specs)
    inv = _sample_invoice()
    assert Invoice.from_json(inv.to_json())["totals"]["grand_total"] == "298.69"
