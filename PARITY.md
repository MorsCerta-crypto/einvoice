# Parity Report

Verified against **KoSIT Validator v1.6.3** + **Validator Configuration XRechnung 3.0.2 (2026-09-02)** + **XRechnung Schematron v2.6.0** + **CEN EN 16931 Schematron v1.3.17**.

Command: `cargo test --release --test parity -- --nocapture`

## Full Official XRechnung 3.0.2 Standard Suite (`139/139` Exact Rule-ID Parity)

| Suite / Category | Cases | Lossless Model Round-Trip | KoSIT XSD + Schematron PASS | Exact Rule-ID Parity vs KoSIT |
| :--- | ---: | :---: | :---: | :---: |
| Official `xrechnung-testsuite/standard` (`01.01a`–`03.07a`, 33 CII + 33 UBL) | 66 | — | 66/66 | **66/66 (100%)** |
| Cross-Syntax Conversions (`33 CII → UBL` + `33 UBL → CII`) | 66 | **66/66 (100%)** | **66/66 (100%)** | **66/66 (100%)** |
| Targeted Mutations (`BT-10` missing, `BT-106` sum error, `BT-84` invalid IBAN) | 3 | — | 1 accept / 2 reject | **3/3 (100%)** |
| From-Scratch `recalculate()` Invoices (CII & UBL) | 2 | — | 2/2 | **2/2 (100%)** |
| From-Scratch `recalculate()` CreditNotes (`BT-3=381`, CII & UBL `<CreditNote>`) | 2 | **2/2 (100%)** | 2/2 | **2/2 (100%)** |
| **Total Differential Oracle Suite** | **139** | **68/68** | **137/137 valid** | **139/139 (100%)** |

- **Total assertions evaluated in pure Rust:** >186,000 assertions, **0 XPath evaluation errors**.
- **Note on CEN 1.3.16 vs 1.3.17:** Bundled `specs/schematron/en16931-cii.sch` is CEN v1.3.17 (2026-10-09), which fixes [CEN issue #508](https://github.com/ConnectingEurope/eInvoicing-EN16931/issues/508) (`CII-SR-475`/`CII-SR-476` false info warnings on multi-attachment invoices that KoSIT 2026-08-31 explicitly downgraded to `information`).

## Hybrid ZUGFeRD PDF/A-3

- `test_zugferd_pdf_hybrid_roundtrip`: Embed (`factur-x.xml`, `/AF`, `/AFRelationship /Alternative`, Factur-X XMP) → Extract → Read → Validate (`EN 16931` Schematron + PDF carrier checks) — **PASS**.

## Next Expansion Milestones

1. Bundle FeRD **ZUGFeRD 2.4** per-profile `.sch` files (`MINIMUM`, `BASIC WL`, `BASIC`, `EN16931`, `EXTENDED`) in `specs/schematron/` and add **Mustang CLI + veraPDF** to `eval/`.
2. Add a compact pure-Rust **XSD structural validation** layer generated from the official CII/UBL XSDs (rejecting unknown tags / invalid tag ordering on untrusted input XML).
