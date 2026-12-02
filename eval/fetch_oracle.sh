#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

mkdir -p eval/oracle eval/corpora specs/schematron

echo "1/6 Fetching KoSIT Validator v1.6.3 + XRechnung 3.0.2 config..."
[ -f eval/oracle/validator.jar ] || curl -sL https://github.com/itplr-kosit/validator/releases/download/v1.6.3/validator-1.6.3-standalone.jar -o eval/oracle/validator.jar
if [ ! -d eval/oracle/xr-config ]; then
  curl -sL https://github.com/itplr-kosit/validator-configuration-xrechnung/releases/download/v2026-08-31/xrechnung-3.0.2-validator-configuration-2026-08-31.zip -o eval/oracle/xr-config.zip
  unzip -qo eval/oracle/xr-config.zip -d eval/oracle/xr-config
fi

echo "2/6 Fetching XRechnung 3.0.2 Schematron v2.6.0..."
if [ ! -d eval/oracle/xr-schematron ]; then
  curl -sL https://github.com/itplr-kosit/xrechnung-schematron/releases/download/v2.6.0/xrechnung-3.0.2-schematron-2.6.0.zip -o eval/oracle/xr-schematron.zip
  unzip -qo eval/oracle/xr-schematron.zip -d eval/oracle/xr-schematron
fi

echo "3/6 Fetching Mustang CLI v2.26.0 + ZUGFeRD/Factur-X validation artefacts..."
[ -f eval/oracle/mustang.jar ] || curl -sL https://github.com/ZUGFeRD/mustangproject/releases/download/core-2.26.0/Mustang-CLI-2.26.0.jar -o eval/oracle/mustang.jar
if [ ! -d eval/oracle/zf-config ]; then
  curl -sL https://github.com/LandrixSoftware/validator-configuration-zugferd/releases/download/validation-configuration-zugferd-2.5.2/validation-configuration-zugferd-2.5.2-2026-10-15.zip -o eval/oracle/zf-config.zip
  unzip -qo eval/oracle/zf-config.zip -d eval/oracle/zf-config
fi

echo "4/6 Cloning official XRechnung, CEN EN 16931 & FeRD ZUGFeRD corpora..."
[ -d eval/corpora/xrechnung-testsuite ] || git clone --depth 1 -q https://github.com/itplr-kosit/xrechnung-testsuite.git eval/corpora/xrechnung-testsuite
[ -d eval/corpora/en16931 ] || git clone --depth 1 -q https://github.com/ConnectingEurope/eInvoicing-EN16931.git eval/corpora/en16931
if [ ! -d eval/corpora/zugferd-samples ]; then
  git clone --depth 1 --filter=blob:none --sparse -q https://github.com/ZUGFeRD/mustangproject.git eval/corpora/zugferd-samples
  git -C eval/corpora/zugferd-samples sparse-checkout set library/src/test/resources/ZF252_Beispiele
fi

echo "5/6 Syncing unmodified official .sch & codedb files into specs/schematron/..."
cp eval/corpora/en16931/cii/schematron/preprocessed/EN16931-CII-validation-preprocessed.sch specs/schematron/en16931-cii.sch
cp eval/corpora/en16931/ubl/schematron/preprocessed/EN16931-UBL-validation-preprocessed.sch specs/schematron/en16931-ubl.sch
cp eval/oracle/xr-schematron/schematron/common.sch specs/schematron/xrechnung-common.sch
cp eval/oracle/xr-schematron/schematron/cii/XRechnung-CII-validation.sch specs/schematron/xrechnung-cii.sch
cp eval/oracle/xr-schematron/schematron/ubl/XRechnung-UBL-validation.sch specs/schematron/xrechnung-ubl.sch

FX_ROOT="eval/oracle/zf-config/resources/factur-x-1.09.2"
[ -d "$FX_ROOT" ] || FX_ROOT="$(find eval/oracle/zf-config -type d -name 'factur-x-*' | head -n 1)"
cp "$FX_ROOT"/0_*MINIMUM/FACTUR-X_MINIMUM.sch specs/schematron/zugferd-minimum.sch
cp "$FX_ROOT"/0_*MINIMUM/FACTUR-X_MINIMUM_codedb.xml specs/schematron/zugferd-minimum-codedb.xml
cp "$FX_ROOT"/1_*BASICWL/FACTUR-X_BASIC-WL.sch specs/schematron/zugferd-basicwl.sch
cp "$FX_ROOT"/1_*BASICWL/FACTUR-X_BASIC-WL_codedb.xml specs/schematron/zugferd-basicwl-codedb.xml
cp "$FX_ROOT"/2_*BASIC/FACTUR-X_BASIC.sch specs/schematron/zugferd-basic.sch
cp "$FX_ROOT"/2_*BASIC/FACTUR-X_BASIC_codedb.xml specs/schematron/zugferd-basic-codedb.xml
cp "$FX_ROOT"/3_*EN16931/FACTUR-X_EN16931.sch specs/schematron/zugferd-en16931.sch
cp "$FX_ROOT"/3_*EN16931/FACTUR-X_EN16931_codedb.xml specs/schematron/zugferd-en16931-codedb.xml
cp "$FX_ROOT"/4_*EXTENDED/FACTUR-X_EXTENDED.sch specs/schematron/zugferd-extended.sch
cp "$FX_ROOT"/4_*EXTENDED/FACTUR-X_EXTENDED_codedb.xml specs/schematron/zugferd-extended-codedb.xml

echo "6/6 Building einvoice-oracle Docker image (Java + veraPDF) if Docker is available..."
if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
  docker build -q -t einvoice-oracle eval
fi

echo "Done. Run: cargo test --release --test parity -- --nocapture"
