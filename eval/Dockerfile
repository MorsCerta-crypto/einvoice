FROM eclipse-temurin:21-jre

RUN apt-get update && apt-get install -y --no-install-recommends curl unzip && rm -rf /var/lib/apt/lists/*

# Install veraPDF Greenfield CLI headlessly into /opt/verapdf
RUN curl -sL https://software.verapdf.org/rel/verapdf-installer.zip -o /tmp/verapdf.zip \
    && unzip -q /tmp/verapdf.zip -d /tmp/verapdf \
    && printf '<?xml version="1.0" encoding="UTF-8" standalone="no"?>\n\
<AutomatedInstallation langpack="eng">\n\
  <com.izforge.izpack.panels.htmlhello.HTMLHelloPanel id="welcome"/>\n\
  <com.izforge.izpack.panels.target.TargetPanel id="install_dir"><installpath>/opt/verapdf</installpath></com.izforge.izpack.panels.target.TargetPanel>\n\
  <com.izforge.izpack.panels.packs.PacksPanel id="sdk_pack_select">\n\
    <pack index="0" name="veraPDF GUI" selected="false"/>\n\
    <pack index="1" name="veraPDF Batch and CLI" selected="true"/>\n\
    <pack index="2" name="veraPDF Mac and *nix Scripts" selected="true"/>\n\
    <pack index="3" name="veraPDF Corpus and Validation model" selected="false"/>\n\
    <pack index="4" name="veraPDF Documentation" selected="false"/>\n\
    <pack index="5" name="veraPDF Sample Plugins" selected="false"/>\n\
  </com.izforge.izpack.panels.packs.PacksPanel>\n\
  <com.izforge.izpack.panels.install.InstallPanel id="install"/>\n\
  <com.izforge.izpack.panels.finish.FinishPanel id="finish"/>\n\
</AutomatedInstallation>\n' > /tmp/verapdf-auto.xml \
    && java -jar /tmp/verapdf/verapdf-greenfield-*/verapdf-izpack-installer-*.jar /tmp/verapdf-auto.xml \
    && chmod +x /opt/verapdf/verapdf \
    && rm -rf /tmp/verapdf /tmp/verapdf.zip /tmp/verapdf-auto.xml

ENV PATH="/opt/verapdf:${PATH}"
WORKDIR /work
