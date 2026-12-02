use crate::{model::Profile, validate::{Finding, Severity}};
use lopdf::{Document, Object, Stream, StringFormat, dictionary};

const KNOWN_XML_NAMES: &[&str] = &["factur-x.xml", "zugferd-invoice.xml", "xrechnung.xml", "ZUGFeRD-invoice.xml"];

pub fn is_pdf(data: &[u8]) -> bool { data.starts_with(b"%PDF-") }

/// Extract the embedded ZUGFeRD/Factur-X/XRechnung XML from a hybrid PDF.
pub fn extract_xml(pdf_bytes: &[u8]) -> Result<String, String> {
    let (xml, _) = extract_and_check_carrier(pdf_bytes)?;
    Ok(xml)
}

/// Extract embedded XML and run ZUGFeRD/Factur-X hybrid PDF carrier checks.
pub fn extract_and_check_carrier(pdf_bytes: &[u8]) -> Result<(String, Vec<Finding>), String> {
    let doc = Document::load_mem(pdf_bytes).map_err(|e| format!("PDF parse error: {e}"))?;
    let mut findings = Vec::new();
    let mut found_xml: Option<(String, String)> = None;

    // 1. Check /Catalog -> /AF array and /Names -> /EmbeddedFiles
    let catalog = doc.catalog().map_err(|e| format!("PDF catalog error: {e}"))?;
    if catalog.get(b"AF").is_err() {
        findings.push(Finding {
            id: "FX-PDF-AF".into(), severity: Severity::Fatal,
            message: "PDF catalog is missing required /AF (Associated Files) array.".into(),
            context: "PDF/Catalog".into(),
        });
    }

    // Walk /Filespec objects for known e-invoice XML filenames
    for (_id, obj) in &doc.objects {
        let Ok(dict) = obj.as_dict() else { continue };
        let is_filespec = dict.get(b"Type").and_then(|o| o.as_name()).is_ok_and(|n| n == b"Filespec");
        if !is_filespec { continue; }
        let fname = dict.get(b"UF").or_else(|_| dict.get(b"F"))
            .and_then(|o| o.as_str()).ok().map(|b| String::from_utf8_lossy(b).into_owned());
        let Some(fname) = fname else { continue };
        if !KNOWN_XML_NAMES.iter().any(|k| k.eq_ignore_ascii_case(&fname)) { continue; }

        if dict.get(b"AFRelationship").is_err() {
            findings.push(Finding {
                id: "FX-PDF-AFREL".into(), severity: Severity::Fatal,
                message: format!("Embedded filespec `{fname}` is missing /AFRelationship."),
                context: "PDF/Filespec".into(),
            });
        }
        let ef_obj = dict.get(b"EF").map_err(|e| format!("Missing /EF dictionary for {fname}: {e}"))?;
        let ef_dict = match ef_obj {
            Object::Reference(r) => doc.get_dictionary(*r).map_err(|e| format!("Bad /EF ref for {fname}: {e}"))?,
            Object::Dictionary(d) => d,
            _ => return Err(format!("Unexpected /EF type for {fname}")),
        };

        let stream_ref = ef_dict.get(b"UF").or_else(|_| ef_dict.get(b"F"))
            .and_then(|o| o.as_reference()).map_err(|e| format!("Missing embedded stream ref: {e}"))?;
        let stream = doc.get_object(stream_ref).and_then(|o| o.as_stream())
            .map_err(|e| format!("Invalid embedded stream: {e}"))?;
        let raw = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
        let xml = String::from_utf8(raw).map_err(|e| format!("Embedded XML is not valid UTF-8: {e}"))?;
        found_xml = Some((fname, xml));
        break;
    }

    let (_fname, xml) = found_xml.ok_or_else(|| "No embedded ZUGFeRD/Factur-X/XRechnung XML found in PDF".to_string())?;

    // 2. Check XMP metadata presence & Factur-X/ZUGFeRD declaration
    match catalog.get(b"Metadata").and_then(|o| o.as_reference()).and_then(|r| doc.get_object(r)).and_then(|o| o.as_stream()) {
        Ok(meta) => {
            let xmp = String::from_utf8_lossy(&meta.decompressed_content().unwrap_or_else(|_| meta.content.clone())).into_owned();
            if !xmp.contains("factur-x") && !xmp.contains("zugferd") {
                findings.push(Finding {
                    id: "FX-PDF-XMP".into(), severity: Severity::Fatal,
                    message: "PDF XMP metadata is missing Factur-X / ZUGFeRD extension schema.".into(),
                    context: "PDF/Metadata".into(),
                });
            }
        }
        Err(_) => findings.push(Finding {
            id: "FX-PDF-META".into(), severity: Severity::Fatal,
            message: "PDF catalog is missing required /Metadata XMP stream.".into(),
            context: "PDF/Catalog".into(),
        }),
    }

    Ok((xml, findings))
}

/// Embed a ZUGFeRD/Factur-X CII XML into a base PDF (adds `/EmbeddedFiles`, `/AF`, `/AFRelationship`, and Factur-X XMP).
pub fn embed_xml(base_pdf: &[u8], xml: &str, profile: Profile) -> Result<Vec<u8>, String> {
    let mut doc = Document::load_mem(base_pdf).map_err(|e| format!("Base PDF parse error: {e}"))?;
    let filename = if profile == Profile::XRechnung { "xrechnung.xml" } else { "factur-x.xml" };
    let af_rel = match profile {
        Profile::Minimum | Profile::BasicWl => "Data",
        _ => "Alternative",
    };

    // 1. EmbeddedFile stream
    let xml_bytes = xml.as_bytes().to_vec();
    let ef_stream = Stream::new(dictionary! {
        "Type" => "EmbeddedFile",
        "Subtype" => "text/xml",
        "Params" => dictionary! { "Size" => xml_bytes.len() as i64 },
    }, xml_bytes);
    let ef_id = doc.add_object(ef_stream);

    // 2. Filespec dictionary
    let f_str = Object::String(filename.as_bytes().to_vec(), StringFormat::Literal);
    let filespec_id = doc.add_object(dictionary! {
        "Type" => "Filespec",
        "F" => f_str.clone(),
        "UF" => f_str.clone(),
        "Desc" => Object::String(b"Factur-X / ZUGFeRD XML Invoice".to_vec(), StringFormat::Literal),
        "AFRelationship" => af_rel,
        "EF" => dictionary! { "F" => ef_id, "UF" => ef_id },
    });

    // 3. /Names -> /EmbeddedFiles name tree
    let ef_tree_id = doc.add_object(dictionary! {
        "Names" => vec![f_str, Object::Reference(filespec_id)],
    });
    let names_id = doc.add_object(dictionary! { "EmbeddedFiles" => ef_tree_id });

    // 4. Factur-X / ZUGFeRD PDF/A-3b XMP metadata stream
    let xmp = build_xmp(filename, profile);
    let xmp_id = doc.add_object(Stream::new(dictionary! {
        "Type" => "Metadata",
        "Subtype" => "XML",
    }, xmp.into_bytes()));

    // 5. Wire into /Catalog
    let catalog = doc.catalog_mut().map_err(|e| format!("PDF catalog error: {e}"))?;
    catalog.set("Names", names_id);
    catalog.set("AF", vec![Object::Reference(filespec_id)]);
    catalog.set("Metadata", xmp_id);

    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| format!("PDF save error: {e}"))?;
    Ok(out)
}

fn build_xmp(filename: &str, profile: Profile) -> String {
    let level = profile.fx_level();
    format!(r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">
      <pdfaid:part>3</pdfaid:part>
      <pdfaid:conformance>B</pdfaid:conformance>
    </rdf:Description>
    <rdf:Description rdf:about="" xmlns:fx="urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#">
      <fx:DocumentType>INVOICE</fx:DocumentType>
      <fx:DocumentFileName>{filename}</fx:DocumentFileName>
      <fx:Version>1.0</fx:Version>
      <fx:ConformanceLevel>{level}</fx:ConformanceLevel>
    </rdf:Description>
    <rdf:Description rdf:about="" xmlns:pdfaExtension="http://www.aiim.org/pdfa/ns/extension/"
                     xmlns:pdfaSchema="http://www.aiim.org/pdfa/ns/schema#"
                     xmlns:pdfaProperty="http://www.aiim.org/pdfa/ns/property#">
      <pdfaExtension:schemas>
        <rdf:Bag>
          <rdf:li rdf:parseType="Resource">
            <pdfaSchema:schema>Factur-X PDFA Extension Schema</pdfaSchema:schema>
            <pdfaSchema:namespaceURI>urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#</pdfaSchema:namespaceURI>
            <pdfaSchema:prefix>fx</pdfaSchema:prefix>
            <pdfaSchema:property>
              <rdf:Seq>
                <rdf:li rdf:parseType="Resource"><pdfaProperty:name>DocumentFileName</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>Embedded XML filename</pdfaProperty:description></rdf:li>
                <rdf:li rdf:parseType="Resource"><pdfaProperty:name>DocumentType</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>INVOICE</pdfaProperty:description></rdf:li>
                <rdf:li rdf:parseType="Resource"><pdfaProperty:name>Version</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>Factur-X version</pdfaProperty:description></rdf:li>
                <rdf:li rdf:parseType="Resource"><pdfaProperty:name>ConformanceLevel</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>Factur-X conformance level</pdfaProperty:description></rdf:li>
              </rdf:Seq>
            </pdfaSchema:property>
          </rdf:li>
        </rdf:Bag>
      </pdfaExtension:schemas>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#)
}
