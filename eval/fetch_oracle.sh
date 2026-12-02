#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

mkdir -p eval/oracle eval/corpora specs/schematron

echo "1/4 Fetching KoSIT Validator v1.6.3 + XRechnung 3.0.2 config..."
curl -sL https://github.com/itplr-kosit/validator/releases/download/v1.6.3/validator-1.6.3-standalone.jar -o eval/oracle/validator.jar
curl -sL https://github.com/itplr-kosit/validator-configuration-xrechnung/releases/download/v2026-08-31/xrechnung-3.0.2-validator-configuration-2026-08-31.zip -o eval/oracle/xr-config.zip
unzip -qo eval/oracle/xr-config.zip -d eval/oracle/xr-config

echo "2/4 Fetching XRechnung 3.0.2 Schematron v2.6.0..."
curl -sL https://github.com/itplr-kosit/xrechnung-schematron/releases/download/v2.6.0/xrechnung-3.0.2-schematron-2.6.0.zip -o eval/oracle/xr-schematron.zip
unzip -qo eval/oracle/xr-schematron.zip -d eval/oracle/xr-schematron

echo "3/4 Cloning official XRechnung Testsuite & CEN EN 16931 validation artefacts..."
[ -d eval/corpora/xrechnung-testsuite ] || git clone --depth 1 -q https://github.com/itplr-kosit/xrechnung-testsuite.git eval/corpora/xrechnung-testsuite
[ -d eval/corpora/en16931 ] || git clone --depth 1 -q https://github.com/ConnectingEurope/eInvoicing-EN16931.git eval/corpora/en16931

echo "4/4 Syncing unmodified official .sch files into specs/schematron/..."
cp eval/corpora/en16931/cii/schematron/preprocessed/EN16931-CII-validation-preprocessed.sch specs/schematron/en16931-cii.sch
cp eval/corpora/en16931/ubl/schematron/preprocessed/EN16931-UBL-validation-preprocessed.sch specs/schematron/en16931-ubl.sch
cp eval/oracle/xr-schematron/schematron/common.sch specs/schematron/xrechnung-common.sch
cp eval/oracle/xr-schematron/schematron/cii/XRechnung-CII-validation.sch specs/schematron/xrechnung-cii.sch
cp eval/oracle/xr-schematron/schematron/ubl/XRechnung-UBL-validation.sch specs/schematron/xrechnung-ubl.sch

echo "Done. Run: cargo test --release --test parity -- --nocapture"
