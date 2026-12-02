# Parity Report

Verified against **KoSIT Validator v1.6.3**, **XRechnung 3.0.2 (2026-09-02 / Schematron v2.6.0)**, **CEN EN 16931 Schematron v1.3.17**, **Factur-X 1.09.2 / ZUGFeRD 2.5.2 (backward-compatible superset of ZUGFeRD 2.4)**, **Mustang CLI v2.26.0**, and **veraPDF 1.30.4**.

Command: `cargo test --locked --release -- --nocapture`

## Full Official XRechnung 3.0.2 Standard Suite (`139/139` Exact Rule-ID Parity)

| Suite / Category | Cases | Lossless Model Round-Trip | KoSIT XSD + Schematron PASS | Exact Rule-ID Parity vs KoSIT |
| :--- | ---: | :---: | :---: | :---: |
| Official `xrechnung-testsuite/standard` (`01.01a`–`03.07a`, 33 CII + 33 UBL) | 66 | — | 66/66 | **66/66 (100%)** |
| Cross-Syntax Conversions (`33 CII -> UBL` + `33 UBL -> CII`) | 66 | **66/66 (100%)** | **66/66 (100%)** | **66/66 (100%)** |
| Targeted Mutations (`BT-10` missing, `BT-106` sum error, `BT-84` invalid IBAN) | 3 | — | 1 accept / 2 reject | **3/3 (100%)** |
| From-Scratch `recalculate()` Invoices (CII & UBL) | 2 | — | 2/2 | **2/2 (100%)** |
| From-Scratch `recalculate()` CreditNotes (`BT-3=381`, CII & UBL `<CreditNote>`) | 2 | **2/2 (100%)** | 2/2 | **2/2 (100%)** |
| **Total XRechnung Oracle Suite** | **139** | **68/68** | **137/137 valid** | **139/139 (100%)** |

- **Total XRechnung assertions evaluated in pure Rust:** 186,250 assertions, **0 XPath evaluation errors**.
- **Note on CEN 1.3.16 vs 1.3.17:** Bundled `specs/schematron/en16931-cii.sch` is CEN v1.3.17 (2026-10-09), which fixes CEN issue #508 (`CII-SR-475`/`CII-SR-476` false info warnings on multi-attachment invoices).

## ZUGFeRD / Factur-X (All 5 Profiles + Mustang CLI + veraPDF)

| Suite / Category | Cases | `einvoice::validate()` | `veraPDF 1.30.4` (`-f 3b`) | `Mustang CLI v2.26.0` | Exact Rule-ID Parity |
| :--- | ---: | :---: | :---: | :---: | :---: |
| Official FeRD ZUGFeRD Corpus (`0. MINIMUM` .. `4. EXTENDED`) | 57 | **57/57** (21,321 assertions, 0 eval errors) | — | — | **57/57 (100%)** |
| Generated Hybrid PDFs (`MINIMUM`, `BASIC WL`, `BASIC`, `EN 16931`, `EXTENDED` incl. Sub-Items) | 5 | **5/5 PASS** | **5/5 PASS (0 violations)** | **5/5 PASS (`<pdf>` & `<xml>`)** | **5/5 (100%)** |
| Negative ZUGFeRD Mutations (invalid `codedb` country + forbidden `MINIMUM` `<report>` attribute) | 2 | **2/2 rejected** | — | — | — |

## Pure-Rust XSD Structural Validation (`src/schema.rs` vs KoSIT `val-xsd`)

| Suite / Category | Cases | `einvoice::validate()` (`XSD-*`) | KoSIT `val-xsd` | Parity |
| :--- | ---: | :---: | :---: | :---: |
| Valid Baselines + Targeted XSD Mutations (swapped tags, unknown elements, invalid `xs:date`/`xs:decimal`/`xs:base64Binary`, missing required element/attr, unknown attr) | 16 | 2 valid / 14 rejected (`Severity::Fatal`) | 2 valid / 14 rejected | **16/16 (100%)** |
| Factur-X Profile XSD Enforcement (`MINIMUM` rejects `IncludedNote`) | 1 | **1/1 rejected** (`XSD-UNEXPECTED`) | — | — |

## XRechnung Extensions, Technical Cases (CIUS & CVD) & Property-Based Fuzzing (`proptest`)

| Suite / Category | Cases | Lossless Round-Trip | KoSIT XSD + Schematron | Mustang CLI v2.26.0 | Discrepancies |
| :--- | ---: | :---: | :---: | :---: | :---: |
| Official `xrechnung-testsuite` Extra 20 (`extension/04.*`, `05.*`, `technical-cases/cius`, `technical-cases/cvd`) + 20 Round-Trips (`BG-DEX-01` `SubInvoiceLine`, `BG-DEX-09` `ThirdPartyPayment`, DiGA, CVD) | 40 | **20/20 (100%)** | **40/40 (100%)** | — | **0** |
| Combined Official `xrechnung-testsuite` Coverage (all 86 official files + 86 round-trips + 7 mutations/scratch/CreditNotes) | 179 | **88/88 (100%)** | **179/179 (100%)** | — | **0** |
| Deterministic `proptest` Fuzzing (500 instances across `S`/`Z`/`E`/`AE`/`K`/`G`/`O`, doc+line allowances/charges, Skonto, foreign currency `BT-6`/`BT-111`, CreditNotes `381`, multi-attachments -> CII + UBL + ZUGFeRD-PDF + 5 mutations) | 1,505 | **1,500/1,500 (100%)** | **1,005/1,005 (100%)** | **500/500 PASS** | **0** |
