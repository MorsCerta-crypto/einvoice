# einvoice

Minimal, spec-driven pure-Rust library for **ZUGFeRD** and **XRechnung (EN 16931)** e-invoices (~2.4k LOC total, zero Java runtime dependencies).

- **Read** UN/CEFACT CII, OASIS UBL 2.1 (`Invoice` & `CreditNote`), and ZUGFeRD/Factur-X hybrid PDFs via one function.
- **Write & Convert** losslessly between CII and UBL across all EN 16931 Business Groups (`BG-1`..`BG-32`) with automatic canonical XSD element ordering.
- **Embed** ZUGFeRD/Factur-X CII XML into PDF/A-3 (`/EmbeddedFiles`, `/AF`, `/AFRelationship`, Factur-X XMP).
- **Validate** directly against the **unmodified official CEN EN 16931 & KoSIT XRechnung 3.0.2 `.sch` Schematron files** in pure Rust (`xee-xpath`).

## Quickstart

```rust
use einvoice::{Format, Profile};

let bytes = std::fs::read("invoice.xml")?;
let inv = einvoice::read(&bytes)?;                     // auto-detects PDF, CII, or UBL
let report = einvoice::validate(&bytes)?;              // official EN 16931 + XRechnung Schematrons
assert!(report.is_valid());

let ubl = einvoice::write(&inv, Format::XRechnungUbl)?; // lossless CII <-> UBL conversion
let pdf = einvoice::embed_pdf(&base_pdfa3, &inv, Profile::En16931)?;
```

## Architecture (Answer.AI Style)

| File | LOC | Responsibility |
| :--- | ---: | :--- |
| `specs/fields.tsv` | 186 | Single Source of Truth: EN 16931 `BT-*` ↔ Rust field ↔ profile bitflags ↔ CII/UBL paths |
| `build.rs` | 122 | Compiles `specs/fields.tsv` into static type-checked read/write dispatchers |
| `src/lib.rs` | 56 | 5-function public API (`read`, `write`, `convert`, `embed_pdf`, `validate`) |
| `src/model.rs` | 345 | Full EN 16931 model (`BG-1`..`BG-32`) + `Profile` bitflags + `Invoice::recalculate()` |
| `src/codec.rs` | 956 | Bidirectional XML path-lens engine + canonical CII/UBL XSD ordering |
| `src/validate.rs` | 537 | Pure-Rust ISO Schematron runner (`xee-xpath`) + `<xsl:function>` inliner + query cache |
| `src/pdf.rs` | 180 | ZUGFeRD/Factur-X PDF/A-3 hybrid extract, embed & carrier checks (`lopdf`) |

## Differential Oracle Verification

Run the library against the official **KoSIT Validator v1.6.3** (`eval/` stays strictly outside library dependencies):

```bash
./eval/fetch_oracle.sh
cargo test --release --test parity -- --nocapture
```

See [PARITY.md](PARITY.md) for verified rule-ID parity across all 66 official XRechnung 3.0.2 standard business cases + 66 cross-syntax conversions + CreditNotes, and [llms.txt](llms.txt) for a concise AI-friendly repo map.
