use crate::{Error, model::*};
use quick_xml::{Writer, events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event}};
use rust_decimal::Decimal;
use std::io::Cursor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Syntax { Cii, Ubl }

include!(concat!(env!("OUT_DIR"), "/fields_gen.rs"));

/// Detect XML syntax (`CrossIndustryInvoice` => CII, `Invoice`/`CreditNote` => UBL).
pub fn detect_syntax(xml: &str) -> crate::Result<Syntax> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| Error::Xml(e.to_string()))?;
    match doc.root_element().tag_name().name() {
        "CrossIndustryInvoice" => Ok(Syntax::Cii), "Invoice" | "CreditNote" => Ok(Syntax::Ubl),
        other => Err(Error::UnsupportedFormat(format!("XML root element <{other}>")))
    }
}

/// Read any CII or UBL XML into the canonical `Invoice` model using `specs/fields.tsv`.
pub fn read_xml(xml: &str) -> crate::Result<Invoice> { Ok(read_xml_inner(xml, false)?.0) }

/// Read any CII or UBL XML together with concrete per-instance XML path source locations.
pub fn read_xml_with_sources(xml: &str) -> crate::Result<(Invoice, std::collections::BTreeMap<String, String>)> { read_xml_inner(xml, true) }

fn read_xml_inner(xml: &str, track: bool) -> crate::Result<(Invoice, std::collections::BTreeMap<String, String>)> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| Error::Xml(e.to_string()))?;
    let root = doc.root_element();
    let syn = match root.tag_name().name() {
        "CrossIndustryInvoice" => Syntax::Cii, "Invoice" | "CreditNote" => Syntax::Ubl,
        other => return Err(Error::UnsupportedFormat(format!("XML root element <{other}>")))
    };

    let mut inv = Invoice::default();
    let mut map = std::collections::BTreeMap::new();
    let mut sources = track.then_some(&mut map);
    read_doc(root, syn, &mut inv, sources.as_deref_mut().map(|m| ("", m)));
    if syn == Syntax::Cii {
        let mut dext = ExtendedDoc::default();
        read_doc_ext(root, syn, &mut dext, sources.as_deref_mut().map(|m| ("ext", m)));
        if dext != ExtendedDoc::default() { inv.ext = Some(Box::new(dext)); }
        if let Some(c) = inv.tax_point_date_code.as_deref() {
            inv.tax_point_date_code = Some(match c { "5" => "3", "29" => "35", "72" => "432", other => other }.into());
        }
    }

    match syn { Syntax::Cii => read_cii_groups(root, &mut inv, &mut sources), Syntax::Ubl => read_ubl_groups(root, &mut inv, &mut sources) }

    Ok((inv, map))
}

fn has_attachment_data(att: &Attachment) -> bool {
    !att.id.is_empty() || att.description.is_some() || att.uri.is_some() || att.data_base64.is_some() || att.filename.is_some()
}

fn src_opt<'a>(
    s: &'a mut Option<&mut std::collections::BTreeMap<String, String>>, pfx: &'a str) -> Option<(&'a str, &'a mut std::collections::BTreeMap<String, String>)> {
    s.as_deref_mut().map(|m| (pfx, m))
}

fn read_cii_groups(root: roxmltree::Node<'_, '_>, inv: &mut Invoice, sources: &mut Option<&mut std::collections::BTreeMap<String, String>>) {
    if let Some(ed) = child(root, "ExchangedDocument") {
        for n in children(ed, "IncludedNote") {
            if let Some(content) = get_text(n, "ram:Content") { inv.notes.push(Note { subject_code: get_text(n, "ram:SubjectCode"), content }); }
        }
    }
    let Some(tx) = child(root, "SupplyChainTradeTransaction") else { return };

    // Lines (BG-25..BG-32)
    for li in children(tx, "IncludedSupplyChainTradeLineItem") {
        let lpfx = format!("lines[{}]", inv.lines.len());
        let mut line = Line::default();
        read_line(li, Syntax::Cii, &mut line, src_opt(sources, &lpfx));
        let mut lext = ExtendedLine::default();
        read_line_ext(li, Syntax::Cii, &mut lext, src_opt(sources, &format!("{lpfx}.ext")));
        if lext != ExtendedLine::default() { line.ext = Some(Box::new(lext)); }
        // Fallback base_quantity on GrossPriceProductTradePrice if absent on NetPrice
        if line.base_quantity.is_none() {
            line.base_quantity = get_dec(li, "ram:SpecifiedLineTradeAgreement/ram:GrossPriceProductTradePrice/ram:BasisQuantity");
            line.base_quantity_unit = get_attr(li, "ram:SpecifiedLineTradeAgreement/ram:GrossPriceProductTradePrice/ram:BasisQuantity", "unitCode");
        }
        if let Some(prod) = child(li, "SpecifiedTradeProduct") {
            for cls in children(prod, "DesignatedProductClassification") {
                let mut c = Classification::default();
                read_classification(cls, Syntax::Cii, &mut c, src_opt(sources, &format!("{lpfx}.classifications[{}]", line.classifications.len())));
                if !c.code.is_empty() { line.classifications.push(c); }
            }
            for ch in children(prod, "ApplicableProductCharacteristic") {
                let mut a = ItemAttribute::default();
                read_item_attr(ch, Syntax::Cii, &mut a, src_opt(sources, &format!("{lpfx}.attributes[{}]", line.attributes.len())));
                if !a.name.is_empty() { line.attributes.push(a); }
            }
        }
        if let Some(ls) = child(li, "SpecifiedLineTradeSettlement") {
            for ac in children(ls, "SpecifiedTradeAllowanceCharge") {
                let mut a = LineAllowanceCharge::default();
                a.is_charge = get_text(ac, "ram:ChargeIndicator/udt:Indicator").as_deref() == Some("true");
                read_line_allowance(ac, Syntax::Cii, &mut a, src_opt(sources, &format!("{lpfx}.allowances[{}]", line.allowances.len())));
                line.allowances.push(a);
            }
        }
        inv.lines.push(line);
    }

    // Header Trade Agreement: Seller/Buyer IDs + BG-24 Attachments
    if let Some(ag) = child(tx, "ApplicableHeaderTradeAgreement") {
        if let Some(sp) = child(ag, "SellerTradeParty") { read_cii_party_ids(sp, &mut inv.seller.ids); }
        if let Some(bp) = child(ag, "BuyerTradeParty") { read_cii_party_ids(bp, &mut inv.buyer.ids); }
        for ard in children(ag, "AdditionalReferencedDocument") {
            let tc = get_text(ard, "ram:TypeCode");
            if matches!(tc.as_deref(), Some("50") | Some("130")) { continue; }
            let mut att = Attachment::default();
            read_attachment(ard, Syntax::Cii, &mut att, src_opt(sources, &format!("attachments[{}]", inv.attachments.len())));
            if has_attachment_data(&att) { inv.attachments.push(att); }
        }
    }

    // Header Trade Delivery: BT-71 ShipTo ID/GlobalID
    if let Some(ship) = eval_node(tx, "ram:ApplicableHeaderTradeDelivery/ram:ShipToTradeParty") {
        let (id, scheme) = read_cii_single_id(ship);
        inv.delivery.location_id = id;
        inv.delivery.location_scheme = scheme;
    }

    // Header Trade Settlement
    if let Some(st) = child(tx, "ApplicableHeaderTradeSettlement") {
        inv.creditor_ref_id = get_text(st, "ram:CreditorReferenceID");
        inv.remittance_info = get_text(st, "ram:PaymentReference");
        inv.mandate_id = get_text(st, "ram:SpecifiedTradePaymentTerms/ram:DirectDebitMandateID");
        if let Some(pp) = child(st, "PayeeTradeParty") {
            let (id, scheme) = read_cii_single_id(pp);
            inv.payee.id = id;
            inv.payee.id_scheme = scheme;
        }
        for pm in children(st, "SpecifiedTradeSettlementPaymentMeans") {
            let mut p = PaymentMeans::default();
            read_payment(pm, Syntax::Cii, &mut p, src_opt(sources, &format!("payments[{}]", inv.payments.len())));
            inv.payments.push(p);
        }
        for tt in children(st, "ApplicableTradeTax") {
            if inv.tax_point_date.is_none() { inv.tax_point_date = get_text(tt, "ram:TaxPointDate/udt:DateString").map(|d| norm_date(&d)); }
            let mut t = TaxBreakdown::default();
            read_tax(tt, Syntax::Cii, &mut t, src_opt(sources, &format!("taxes[{}]", inv.taxes.len())));
            inv.taxes.push(t);
        }
        for ac in children(st, "SpecifiedTradeAllowanceCharge") {
            let mut a = AllowanceCharge::default();
            a.is_charge = get_text(ac, "ram:ChargeIndicator/udt:Indicator").as_deref() == Some("true");
            read_allowance(ac, Syntax::Cii, &mut a, src_opt(sources, &format!("allowances[{}]", inv.allowances.len())));
            inv.allowances.push(a);
        }
        for prec in children(st, "InvoiceReferencedDocument") {
            let mut p = PrecedingInvoice::default();
            read_preceding(prec, Syntax::Cii, &mut p, src_opt(sources, &format!("preceding_invoices[{}]", inv.preceding_invoices.len())));
            if !p.id.is_empty() { inv.preceding_invoices.push(p); }
        }
        if let Some(sum) = child(st, "SpecifiedTradeSettlementHeaderMonetarySummation") {
            for tta in children(sum, "TaxTotalAmount") {
                let Ok(val) = text_of(tta).parse::<Decimal>() else { continue };
                let cid = tta.attribute("currencyID").map(str::trim);
                if inv.tax_currency.as_deref().is_some() && cid == inv.tax_currency.as_deref() { inv.totals.tax_total_accounting = Some(val); }
                else { inv.totals.tax_total = Some(val); }
            }
        }
    }
}

fn read_ubl_groups(root: roxmltree::Node<'_, '_>, inv: &mut Invoice, sources: &mut Option<&mut std::collections::BTreeMap<String, String>>) {
    inv.tax_point_date = get_text(root, "cbc:TaxPointDate").map(|d| norm_date(&d));

    for n in children(root, "Note") {
        let raw = text_of(n);
        let (subject_code, content) = parse_ubl_note(&raw);
        inv.notes.push(Note { subject_code, content });
    }
    for br in children(root, "BillingReference") {
        let mut p = PrecedingInvoice::default();
        read_preceding(br, Syntax::Ubl, &mut p, src_opt(sources, &format!("preceding_invoices[{}]", inv.preceding_invoices.len())));
        if !p.id.is_empty() { inv.preceding_invoices.push(p); }
    }
    for adr in children(root, "AdditionalDocumentReference") {
        if get_text(adr, "cbc:DocumentTypeCode").as_deref() == Some("130") { continue; }
        let mut att = Attachment::default();
        read_attachment(adr, Syntax::Ubl, &mut att, src_opt(sources, &format!("attachments[{}]", inv.attachments.len())));
        if has_attachment_data(&att) { inv.attachments.push(att); }
    }

    // Seller & Buyer PartyIdentifications (SEPA schemeID => BT-90 CreditorReferenceID)
    if let Some(sp) = eval_node(root, "cac:AccountingSupplierParty/cac:Party") {
        for pi in children(sp, "PartyIdentification") {
            if let Some(id_node) = child(pi, "ID") {
                let val = text_of(id_node);
                let scheme = id_node.attribute("schemeID").map(|s| s.trim().to_string());
                if scheme.as_deref() == Some("SEPA") { inv.creditor_ref_id = Some(val); }
                else if !val.is_empty() { inv.seller.ids.push(IdWithScheme { value: val, scheme }); }
            }
        }
    }
    if let Some(bp) = eval_node(root, "cac:AccountingCustomerParty/cac:Party") {
        for pi in children(bp, "PartyIdentification") {
            if let Some(id_node) = child(pi, "ID") {
                let val = text_of(id_node);
                let scheme = id_node.attribute("schemeID").map(|s| s.trim().to_string());
                if !val.is_empty() { inv.buyer.ids.push(IdWithScheme { value: val, scheme }); }
            }
        }
    }
    if let Some(pp) = child(root, "PayeeParty") {
        for pi in children(pp, "PartyIdentification") {
            if let Some(id_node) = child(pi, "ID") {
                let val = text_of(id_node);
                let scheme = id_node.attribute("schemeID").map(|s| s.trim().to_string());
                if scheme.as_deref() == Some("SEPA") { if inv.creditor_ref_id.is_none() { inv.creditor_ref_id = Some(val); } }
                else if !val.is_empty() {
                    inv.payee.id = Some(val);
                    inv.payee.id_scheme = scheme;
                }
            }
        }
    }
    if let Some(loc_id) = eval_node(root, "cac:Delivery/cac:DeliveryLocation/cbc:ID") {
        let val = text_of(loc_id);
        if !val.is_empty() {
            inv.delivery.location_id = Some(val);
            inv.delivery.location_scheme = loc_id.attribute("schemeID").map(|s| s.trim().to_string());
        }
    }

    for pm in children(root, "PaymentMeans") {
        if inv.remittance_info.is_none() { inv.remittance_info = get_text(pm, "cbc:PaymentID"); }
        if inv.mandate_id.is_none() { inv.mandate_id = get_text(pm, "cac:PaymentMandate/cbc:ID"); }
        let mut p = PaymentMeans::default();
        read_payment(pm, Syntax::Ubl, &mut p, src_opt(sources, &format!("payments[{}]", inv.payments.len())));
        p.card_network = get_text(pm, "cac:CardAccount/cbc:NetworkID");
        inv.payments.push(p);
    }

    for tt in children(root, "TaxTotal") {
        let has_subs = children(tt, "TaxSubtotal").next().is_some();
        if let Some(ta) = child(tt, "TaxAmount") {
            if let Ok(val) = text_of(ta).parse::<Decimal>() {
                let cid = ta.attribute("currencyID").map(str::trim);
                if !has_subs && inv.tax_currency.as_deref().is_some() && cid == inv.tax_currency.as_deref() {
                    inv.totals.tax_total_accounting = Some(val);
                } else { inv.totals.tax_total = Some(val); }
            }
        }
        for sub in children(tt, "TaxSubtotal") {
            let mut t = TaxBreakdown::default();
            read_tax(sub, Syntax::Ubl, &mut t, src_opt(sources, &format!("taxes[{}]", inv.taxes.len())));
            inv.taxes.push(t);
        }
    }

    for ac in children(root, "AllowanceCharge") {
        let mut a = AllowanceCharge::default();
        a.is_charge = get_text(ac, "cbc:ChargeIndicator").as_deref() == Some("true");
        read_allowance(ac, Syntax::Ubl, &mut a, src_opt(sources, &format!("allowances[{}]", inv.allowances.len())));
        inv.allowances.push(a);
    }

    for pp in children(root, "PrepaidPayment") {
        let (Some(id), Some(amount), Some(description)) = (get_text(pp, "cbc:ID"), get_dec(pp, "cbc:PaidAmount"), get_text(pp, "cbc:InstructionID")) else {
            continue;
        };
        inv.third_party_payments.push(ThirdPartyPayment { id, amount, description });
    }

    for li in children(root, "InvoiceLine").chain(children(root, "CreditNoteLine")) {
        let lpfx = format!("lines[{}]", inv.lines.len());
        inv.lines.push(read_ubl_line(li, &lpfx, sources));
    }
}

fn read_ubl_line(li: roxmltree::Node<'_, '_>, pfx: &str, sources: &mut Option<&mut std::collections::BTreeMap<String, String>>) -> Line {
    let mut line = Line::default();
    read_line(li, Syntax::Ubl, &mut line, src_opt(sources, pfx));
    for ac in children(li, "AllowanceCharge") {
        let mut a = LineAllowanceCharge::default();
        a.is_charge = get_text(ac, "cbc:ChargeIndicator").as_deref() == Some("true");
        read_line_allowance(ac, Syntax::Ubl, &mut a, src_opt(sources, &format!("{pfx}.allowances[{}]", line.allowances.len())));
        line.allowances.push(a);
    }
    if let Some(item) = child(li, "Item") {
        for cls in children(item, "CommodityClassification") {
            let mut c = Classification::default();
            read_classification(cls, Syntax::Ubl, &mut c, src_opt(sources, &format!("{pfx}.classifications[{}]", line.classifications.len())));
            if !c.code.is_empty() { line.classifications.push(c); }
        }
        for prop in children(item, "AdditionalItemProperty") {
            let mut a = ItemAttribute::default();
            read_item_attr(prop, Syntax::Ubl, &mut a, src_opt(sources, &format!("{pfx}.attributes[{}]", line.attributes.len())));
            if !a.name.is_empty() { line.attributes.push(a); }
        }
    }
    for sub in children(li, "SubInvoiceLine") {
        let spfx = format!("{pfx}.sub_lines[{}]", line.sub_lines.len());
        line.sub_lines.push(read_ubl_line(sub, &spfx, sources));
    }
    line
}

fn read_cii_party_ids(party: roxmltree::Node<'_, '_>, out: &mut Vec<IdWithScheme>) {
    for n in children(party, "ID") { let v = text_of(n); if !v.is_empty() { out.push(IdWithScheme { value: v, scheme: None }); } }
    for n in children(party, "GlobalID") {
        let v = text_of(n);
        if !v.is_empty() { out.push(IdWithScheme { value: v, scheme: n.attribute("schemeID").map(|s| s.trim().to_string()) }); }
    }
}

fn read_cii_single_id(party: roxmltree::Node<'_, '_>) -> (Option<String>, Option<String>) {
    if let Some(n) = child(party, "GlobalID") {
        let v = text_of(n);
        if !v.is_empty() { return (Some(v), n.attribute("schemeID").map(|s| s.trim().to_string())); }
    }
    if let Some(n) = child(party, "ID") { let v = text_of(n); if !v.is_empty() { return (Some(v), None); } }
    (None, None)
}

/// Write a canonical `Invoice` into CII or UBL XML using `specs/fields.tsv` + XSD ordering.
pub fn write_xml(inv: &Invoice, format: Format) -> crate::Result<String> {
    let syn = match format { Format::XRechnungCii | Format::Zugferd(_) => Syntax::Cii, Format::XRechnungUbl | Format::En16931Ubl => Syntax::Ubl };
    let profile = format.profile();
    let mask = profile.mask();
    let cur = if inv.currency.is_empty() { "EUR" } else { inv.currency.as_str() };
    let is_cn = inv.type_code.trim() == "381";

    let mut effective = inv.clone();
    let keep_xr_sub = profile == Profile::XRechnung && (inv.profile_id.contains("extension:xrechnung") || inv.profile_id.contains("xrechnung:cvd"));
    if !keep_xr_sub { effective.profile_id = profile.urn().to_string(); }
    if syn == Syntax::Cii {
        if let Some(c) = effective.tax_point_date_code.as_deref() {
            effective.tax_point_date_code = Some(match c { "3" => "5", "35" => "29", "432" => "72", other => other }.into());
        }
    }
    if matches!(format, Format::XRechnungCii | Format::XRechnungUbl) && effective.business_process.is_none() {
        effective.business_process = Some("urn:fdc:peppol.eu:2017:poacc:billing:01:1.0".into());
    }

    let mut root = match (syn, is_cn) {
        (Syntax::Cii, _) => XmlNode::with_attrs("rsm:CrossIndustryInvoice", vec![
            ("xmlns:rsm", "urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100"),
            ("xmlns:ram", "urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100"),
            ("xmlns:qdt", "urn:un:unece:uncefact:data:standard:QualifiedDataType:100"),
            ("xmlns:udt", "urn:un:unece:uncefact:data:standard:UnqualifiedDataType:100"),
        ]),
        (Syntax::Ubl, false) => XmlNode::with_attrs("ubl:Invoice", vec![
            ("xmlns:ubl", "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2"),
            ("xmlns:cac", "urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"),
            ("xmlns:cbc", "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2"),
        ]),
        (Syntax::Ubl, true) => XmlNode::with_attrs("ubl:CreditNote", vec![
            ("xmlns:ubl", "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2"),
            ("xmlns:cac", "urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"),
            ("xmlns:cbc", "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2"),
        ]),
    };
    root.is_credit_note = is_cn;

    match syn { Syntax::Cii => write_cii_groups(&effective, cur, mask, &mut root), Syntax::Ubl => write_ubl_groups(&effective, cur, mask, is_cn, &mut root) }
    write_doc(&effective, syn, cur, mask, &mut root);
    if let Some(ext) = &effective.ext { write_doc_ext(ext, syn, cur, mask, &mut root); }

    root.sort_xsd();
    let mut w = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
    w.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None))).map_err(|e| Error::Xml(e.to_string()))?;
    root.write_to(&mut w).map_err(|e| Error::Xml(e.to_string()))?;
    String::from_utf8(w.into_inner().into_inner()).map_err(|e| Error::Xml(e.to_string()))
}

fn write_cii_groups(inv: &Invoice, cur: &str, mask: u8, root: &mut XmlNode) {
    let syn = Syntax::Cii;
    let non_min = (mask & !Profile::Minimum.mask()) != 0;
    let has_lines = (mask & (Profile::Basic.mask() | Profile::En16931.mask() | Profile::Extended.mask() | Profile::XRechnung.mask())) != 0;
    let has_en = (mask & (Profile::En16931.mask() | Profile::Extended.mask() | Profile::XRechnung.mask())) != 0;

    // CII XSD requires ApplicableHeaderTradeDelivery even if empty
    root.ensure_path("rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeDelivery");

    if non_min {
        let ed = root.ensure_path("rsm:ExchangedDocument");
        for note in &inv.notes {
            let mut n = XmlNode::new("ram:IncludedNote");
            n.set_text("ram:Content", &note.content, None, syn);
            if let Some(sc) = &note.subject_code { n.set_text("ram:SubjectCode", sc, None, syn); }
            ed.children.push(n);
        }
    }

    if has_lines {
        let tx = root.ensure_path("rsm:SupplyChainTradeTransaction");
        for line in &inv.lines {
            let mut ln = XmlNode::new("ram:IncludedSupplyChainTradeLineItem");
            write_line(line, syn, cur, mask, &mut ln);
            ln.set_text("ram:SpecifiedLineTradeSettlement/ram:ApplicableTradeTax/ram:TypeCode", "VAT", None, syn);
            if let Some(ext) = &line.ext { write_line_ext(ext, syn, cur, mask, &mut ln); }
            if has_en && (!line.classifications.is_empty() || !line.attributes.is_empty()) {
                let prod = ln.ensure_path("ram:SpecifiedTradeProduct");
                for c in &line.classifications {
                    let mut cn = XmlNode::new("ram:DesignatedProductClassification");
                    write_classification(c, syn, cur, mask, &mut cn);
                    prod.children.push(cn);
                }
                for a in &line.attributes {
                    let mut an = XmlNode::new("ram:ApplicableProductCharacteristic");
                    write_item_attr(a, syn, cur, mask, &mut an);
                    prod.children.push(an);
                }
            }
            if !line.allowances.is_empty() {
                let ls = ln.ensure_path("ram:SpecifiedLineTradeSettlement");
                for ac in &line.allowances {
                    let mut n = XmlNode::new("ram:SpecifiedTradeAllowanceCharge");
                    n.set_text("ram:ChargeIndicator/udt:Indicator", if ac.is_charge { "true" } else { "false" }, None, syn);
                    write_line_allowance(ac, syn, cur, mask, &mut n);
                    ls.children.push(n);
                }
            }
            tx.children.push(ln);
        }
    }

    // Seller & Buyer IDs + BG-24 Attachments
    if non_min {
        let ag = root.ensure_path("rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeAgreement");
        if !inv.seller.ids.is_empty() {
            let sp = ag.ensure_path("ram:SellerTradeParty");
            write_cii_party_ids(&inv.seller.ids, sp);
        }
        if !inv.buyer.ids.is_empty() {
            let bp = ag.ensure_path("ram:BuyerTradeParty");
            write_cii_party_ids(&inv.buyer.ids, bp);
        }
        if has_en {
            for att in &inv.attachments {
                let mut n = XmlNode::new("ram:AdditionalReferencedDocument");
                if att.type_code.is_none() { n.set_text("ram:TypeCode", "916", None, syn); }
                write_attachment(att, syn, cur, mask, &mut n);
                ag.children.push(n);
            }
            if inv.project_ref.is_some() { ag.set_text("ram:SpecifiedProcuringProject/ram:Name", "Project reference", None, syn); }
        }
        if let Some(loc_id) = &inv.delivery.location_id {
            let ship = root.ensure_path("rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeDelivery/ram:ShipToTradeParty");
            write_cii_single_id(loc_id, inv.delivery.location_scheme.as_deref(), ship);
        }
    }

    // Settlement
    let st = root.ensure_path("rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeSettlement");
    if non_min {
        if let Some(cid) = &inv.creditor_ref_id { st.set_text("ram:CreditorReferenceID", cid, None, syn); }
        if let Some(rem) = &inv.remittance_info { st.set_text("ram:PaymentReference", rem, None, syn); }
        if let Some(mid) = &inv.mandate_id { st.set_text("ram:SpecifiedTradePaymentTerms/ram:DirectDebitMandateID", mid, None, syn); }
        if let Some(pid) = &inv.payee.id {
            let pp = st.ensure_path("ram:PayeeTradeParty");
            write_cii_single_id(pid, inv.payee.id_scheme.as_deref(), pp);
        }
        for pm in &inv.payments {
            let mut n = XmlNode::new("ram:SpecifiedTradeSettlementPaymentMeans");
            write_payment(pm, syn, cur, mask, &mut n);
            st.children.push(n);
        }
        for (i, tax) in inv.taxes.iter().enumerate() {
            let mut n = XmlNode::new("ram:ApplicableTradeTax");
            n.set_text("ram:TypeCode", "VAT", None, syn);
            write_tax(tax, syn, cur, mask, &mut n);
            if i == 0 {
                if let Some(tpd) = &inv.tax_point_date {
                    let d = fmt_date(tpd, syn);
                    n.set_text("ram:TaxPointDate/udt:DateString[@format=102]", &d, None, syn);
                }
            }
            st.children.push(n);
        }
        for ac in &inv.allowances {
            let mut n = XmlNode::new("ram:SpecifiedTradeAllowanceCharge");
            n.set_text("ram:ChargeIndicator/udt:Indicator", if ac.is_charge { "true" } else { "false" }, None, syn);
            write_allowance(ac, syn, cur, mask, &mut n);
            n.set_text("ram:CategoryTradeTax/ram:TypeCode", "VAT", None, syn);
            st.children.push(n);
        }
        for prec in &inv.preceding_invoices {
            let mut n = XmlNode::new("ram:InvoiceReferencedDocument");
            write_preceding(prec, syn, cur, mask, &mut n);
            st.children.push(n);
        }
    }
    // BT-110 + BT-111 TaxTotalAmount(s)
    let sum = st.ensure_path("ram:SpecifiedTradeSettlementHeaderMonetarySummation");
    if let Some(tt) = inv.totals.tax_total {
        let mut n = XmlNode::with_attrs("ram:TaxTotalAmount", vec![("currencyID", cur)]);
        n.text = Some(fmt_dec(tt));
        sum.children.push(n);
    }
    if let (Some(tt_acc), Some(tcur)) = (inv.totals.tax_total_accounting, &inv.tax_currency) {
        let mut n = XmlNode::with_attrs("ram:TaxTotalAmount", vec![("currencyID", tcur.as_str())]);
        n.text = Some(fmt_dec(tt_acc));
        sum.children.push(n);
    }
}

fn write_ubl_groups(inv: &Invoice, cur: &str, mask: u8, is_cn: bool, root: &mut XmlNode) {
    let syn = Syntax::Ubl;
    if inv.sales_order_ref.is_some() && inv.order_ref.is_none() { root.set_text("cac:OrderReference/cbc:ID", "NA", None, syn); }
    if let Some(tpd) = &inv.tax_point_date { root.set_text("cbc:TaxPointDate", &fmt_date(tpd, syn), None, syn); }
    for note in &inv.notes {
        let mut n = XmlNode::new("cbc:Note");
        n.text = Some(match &note.subject_code { Some(c) => format!("#{c}#{}", note.content), None => note.content.clone() });
        root.children.push(n);
    }
    for prec in &inv.preceding_invoices {
        let mut n = XmlNode::new("cac:BillingReference");
        write_preceding(prec, syn, cur, mask, &mut n);
        root.children.push(n);
    }
    for att in &inv.attachments {
        let mut n = XmlNode::new("cac:AdditionalDocumentReference");
        write_attachment(att, syn, cur, mask, &mut n);
        root.children.push(n);
    }

    // Seller & Buyer PartyIdentifications + BT-90 SEPA CreditorReferenceID
    if !inv.seller.ids.is_empty() || inv.creditor_ref_id.is_some() {
        let sp = root.ensure_path("cac:AccountingSupplierParty/cac:Party");
        for id in &inv.seller.ids { sp.children.push(make_ubl_party_id(&id.value, id.scheme.as_deref())); }
        if let Some(cid) = &inv.creditor_ref_id { sp.children.push(make_ubl_party_id(cid, Some("SEPA"))); }
    }
    if !inv.buyer.ids.is_empty() {
        let bp = root.ensure_path("cac:AccountingCustomerParty/cac:Party");
        for id in &inv.buyer.ids { bp.children.push(make_ubl_party_id(&id.value, id.scheme.as_deref())); }
    }
    if let Some(pid) = &inv.payee.id {
        let pp = root.ensure_path("cac:PayeeParty");
        pp.children.push(make_ubl_party_id(pid, inv.payee.id_scheme.as_deref()));
    }
    if let Some(loc_id) = &inv.delivery.location_id {
        let loc = root.ensure_path("cac:Delivery/cac:DeliveryLocation");
        loc.set_text("cbc:ID", loc_id, None, syn);
        if let Some(sc) = &inv.delivery.location_scheme { loc.set_attr("cbc:ID", "schemeID", sc, syn); }
    }

    // PaymentMeans (attach BT-83 PaymentID & BT-89 PaymentMandate to appropriate entry)
    let dd_idx = inv.payments.iter().position(|p| matches!(p.type_code.trim(), "49" | "59")).unwrap_or(0);
    for (idx, pm) in inv.payments.iter().enumerate() {
        let mut n = XmlNode::new("cac:PaymentMeans");
        write_payment(pm, syn, cur, mask, &mut n);
        if pm.card_pan.is_some() {
            let net = pm.card_network.as_deref().unwrap_or("mapped-from-cii");
            n.set_text("cac:CardAccount/cbc:NetworkID", net, None, syn);
        }
        if idx == 0 { if let Some(rem) = &inv.remittance_info { n.set_text("cbc:PaymentID", rem, None, syn); } }
        if idx == dd_idx { if let Some(mid) = &inv.mandate_id { n.set_text("cac:PaymentMandate/cbc:ID", mid, None, syn); } }
        root.children.push(n);
    }

    for ac in &inv.allowances {
        let mut n = XmlNode::new("cac:AllowanceCharge");
        n.set_text("cbc:ChargeIndicator", if ac.is_charge { "true" } else { "false" }, None, syn);
        write_allowance(ac, syn, cur, mask, &mut n);
        n.set_text("cac:TaxCategory/cac:TaxScheme/cbc:ID", "VAT", None, syn);
        root.children.push(n);
    }

    // BT-110 + BG-23 TaxTotal (document currency) + optional BT-111 TaxTotal (accounting currency)
    if inv.totals.tax_total.is_some() || !inv.taxes.is_empty() {
        let mut tt = XmlNode::new("cac:TaxTotal");
        let val = inv.totals.tax_total.unwrap_or_else(|| inv.taxes.iter().map(|t| t.tax_amount).sum());
        tt.set_text("cbc:TaxAmount", &fmt_dec(val), Some(cur), syn);
        for tax in &inv.taxes {
            let mut sub = XmlNode::new("cac:TaxSubtotal");
            write_tax(tax, syn, cur, mask, &mut sub);
            sub.set_text("cac:TaxCategory/cac:TaxScheme/cbc:ID", "VAT", None, syn);
            tt.children.push(sub);
        }
        root.children.push(tt);
    }
    if let (Some(tt_acc), Some(tcur)) = (inv.totals.tax_total_accounting, &inv.tax_currency) {
        let mut tt2 = XmlNode::new("cac:TaxTotal");
        tt2.set_text("cbc:TaxAmount", &fmt_dec(tt_acc), Some(tcur.as_str()), syn);
        root.children.push(tt2);
    }

    for tp in &inv.third_party_payments {
        let mut n = XmlNode::new("cac:PrepaidPayment");
        n.set_text("cbc:ID", &tp.id, None, syn);
        n.set_text("cbc:PaidAmount", &fmt_dec(tp.amount), Some(cur), syn);
        n.set_text("cbc:InstructionID", &tp.description, None, syn);
        root.children.push(n);
    }

    let line_tag = if is_cn { "cac:CreditNoteLine" } else { "cac:InvoiceLine" };
    for line in &inv.lines { root.children.push(write_ubl_line(line, line_tag, cur, mask, is_cn)); }
}

fn write_ubl_line(line: &Line, tag: &str, cur: &str, mask: u8, is_cn: bool) -> XmlNode {
    let syn = Syntax::Ubl;
    let mut ln = XmlNode::new(tag);
    ln.is_credit_note = is_cn;
    write_line(line, syn, cur, mask, &mut ln);
    if let (Some(gp), None) = (line.gross_price, line.price_discount) {
        let diff = (gp - line.net_price).max(Decimal::ZERO);
        ln.set_text("cac:Price/cac:AllowanceCharge[cbc:ChargeIndicator=false]/cbc:Amount", &fmt_dec(diff), Some(cur), syn);
    }
    ln.set_text("cac:Item/cac:ClassifiedTaxCategory/cac:TaxScheme/cbc:ID", "VAT", None, syn);
    for ac in &line.allowances {
        let mut n = XmlNode::new("cac:AllowanceCharge");
        n.set_text("cbc:ChargeIndicator", if ac.is_charge { "true" } else { "false" }, None, syn);
        write_line_allowance(ac, syn, cur, mask, &mut n);
        ln.children.push(n);
    }
    if !line.classifications.is_empty() || !line.attributes.is_empty() {
        let item = ln.ensure_path("cac:Item");
        for c in &line.classifications {
            let mut cn = XmlNode::new("cac:CommodityClassification");
            write_classification(c, syn, cur, mask, &mut cn);
            item.children.push(cn);
        }
        for a in &line.attributes {
            let mut an = XmlNode::new("cac:AdditionalItemProperty");
            write_item_attr(a, syn, cur, mask, &mut an);
            item.children.push(an);
        }
    }
    for sub in &line.sub_lines { ln.children.push(write_ubl_line(sub, "cac:SubInvoiceLine", cur, mask, false)); }
    ln
}

fn write_cii_party_ids(ids: &[IdWithScheme], party: &mut XmlNode) { for id in ids { write_cii_single_id(&id.value, id.scheme.as_deref(), party); } }

fn write_cii_single_id(value: &str, scheme: Option<&str>, party: &mut XmlNode) {
    let mut n = if let Some(sc) = scheme { XmlNode::with_attrs("ram:GlobalID", vec![("schemeID", sc)]) } else { XmlNode::new("ram:ID") };
    n.text = Some(value.to_string());
    party.children.push(n);
}

fn make_ubl_party_id(value: &str, scheme: Option<&str>) -> XmlNode {
    let mut pi = XmlNode::new("cac:PartyIdentification");
    let mut id = XmlNode::new("cbc:ID");
    if let Some(sc) = scheme { id.set_own_attr("schemeID", sc); }
    id.text = Some(value.to_string());
    pi.children.push(id);
    pi
}

// --- Declarative Path Reader (roxmltree) ---

fn local(tag: &str) -> &str { tag.split_once(':').map_or(tag, |(_, r)| r) }
fn child<'a, 'd>(n: roxmltree::Node<'a, 'd>, name: &str) -> Option<roxmltree::Node<'a, 'd>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}
fn children<'a, 'd>(n: roxmltree::Node<'a, 'd>, name: &'static str) -> impl Iterator<Item = roxmltree::Node<'a, 'd>> {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == name)
}
fn text_of(n: roxmltree::Node<'_, '_>) -> String { n.text().unwrap_or("").trim().to_string() }

fn split_segments(path: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (i, b) in path.bytes().enumerate() {
        match b {
            b'[' => depth += 1,
            b']' => depth = depth.saturating_sub(1),
            b'/' if depth == 0 => {
                out.push(&path[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&path[start..]);
    out
}

fn eval_node<'a, 'd>(root: roxmltree::Node<'a, 'd>, path: &str) -> Option<roxmltree::Node<'a, 'd>> {
    for alt in path.split('|') {
        let alt = strip_tail_attr(alt).0;
        let mut cur = vec![root];
        for seg in split_segments(alt) {
            let (raw_tag, pred) = split_pred(seg);
            let tag = local(raw_tag);
            let mut next = Vec::new();
            for node in cur {
                for ch in node.children().filter(|c| c.is_element() && c.tag_name().name() == tag) {
                    if pred.map_or(true, |p| matches_pred(ch, p)) { next.push(ch); }
                }
            }
            cur = next;
            if cur.is_empty() { break; }
        }
        if let Some(found) = cur.into_iter().next() { return Some(found); }
    }
    None
}

fn strip_tail_attr(path: &str) -> (&str, Option<&str>) {
    if let Some(pos) = path.rfind('@') { if !path[pos..].contains(']') && !path[pos..].contains('/') { return (&path[..pos], Some(&path[pos + 1..])); } }
    (path, None)
}

fn split_pred(seg: &str) -> (&str, Option<&str>) { match seg.split_once('[') { Some((tag, rest)) => (tag, rest.strip_suffix(']')), None => (seg, None) } }

fn matches_pred(node: roxmltree::Node<'_, '_>, pred: &str) -> bool {
    let Some((lhs, rhs)) = pred.split_once('=') else { return true; };
    if let Some(attr) = lhs.strip_prefix('@') { node.attribute(attr).is_some_and(|v| v.trim() == rhs) }
    else if let (p, Some(attr)) = strip_tail_attr(lhs) { eval_node(node, p).and_then(|c| c.attribute(attr)).is_some_and(|v| v.trim() == rhs) }
    else { eval_node(node, lhs).is_some_and(|c| text_of(c) == rhs) }
}

fn roxml_xpath(node: roxmltree::Node<'_, '_>, attr: Option<&str>) -> String {
    let mut parts = Vec::new();
    for anc in node.ancestors() {
        if !anc.is_element() { continue; }
        let name = anc.tag_name().name();
        let idx = anc.parent().and_then(|p| {
            let (mut same, mut pos) = (0usize, 0usize);
            for c in p.children().filter(|c| c.is_element() && c.tag_name().name() == name) { same += 1; if c == anc { pos = same; } }
            (same > 1).then_some(pos)
        });
        parts.push(match idx { Some(i) => format!("{name}[{i}]"), None => name.to_string() });
    }
    parts.reverse();
    match attr { Some(a) => format!("/{}/@{a}", parts.join("/")), None => format!("/{}", parts.join("/")) }
}

fn record_src(out: &mut std::collections::BTreeMap<String, String>, pfx: &str, field: &str, root: roxmltree::Node<'_, '_>, path: &str, attr: Option<&str>) {
    let (p, tail_attr) = strip_tail_attr(path);
    if let Some(n) = eval_node(root, p) {
        let key = if pfx.is_empty() { field.to_string() } else { format!("{pfx}.{field}") };
        out.insert(key, roxml_xpath(n, attr.or(tail_attr)));
    }
}

fn get_text(root: roxmltree::Node<'_, '_>, path: &str) -> Option<String> {
    if let (p, Some(attr)) = strip_tail_attr(path) {
        return eval_node(root, p).and_then(|n| n.attribute(attr)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    eval_node(root, path).map(text_of).filter(|s| !s.is_empty())
}

fn get_raw_text(root: roxmltree::Node<'_, '_>, path: &str) -> Option<String> {
    eval_node(root, path).and_then(|n| n.text()).map(str::to_string).filter(|s| !s.trim().is_empty())
}

fn get_attr(root: roxmltree::Node<'_, '_>, path: &str, attr: &str) -> Option<String> {
    eval_node(root, path).and_then(|n| n.attribute(attr)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn get_dec(root: roxmltree::Node<'_, '_>, path: &str) -> Option<Decimal> { get_text(root, path).and_then(|s| s.parse::<Decimal>().ok()) }

fn norm_date(s: &str) -> String {
    let s = s.trim();
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) { format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8]) } else { s.to_string() }
}

fn fmt_date(s: &str, syn: Syntax) -> String { match syn { Syntax::Cii => s.replace('-', ""), Syntax::Ubl => norm_date(s) } }

fn fmt_dec(d: Decimal) -> String { d.normalize().to_string() }

fn parse_ubl_note(s: &str) -> (Option<String>, String) {
    if let Some(rest) = s.strip_prefix('#') {
        if let Some((code, body)) = rest.split_once('#') {
            if !code.is_empty() && code.len() <= 5 && code.chars().all(|c| c.is_ascii_alphanumeric()) { return (Some(code.to_string()), body.to_string()); }
        }
    }
    (None, s.to_string())
}

// --- Declarative Path Writer (`XmlNode` + Canonical XSD Order) ---

#[derive(Debug, Default)]
pub struct XmlNode { pub tag: String, pub attrs: Vec<(String, String)>, pub text: Option<String>, pub children: Vec<XmlNode>, pub is_credit_note: bool }

impl XmlNode {
    pub fn new(tag: &str) -> Self { Self { tag: tag.to_string(), ..Default::default() } }
    pub fn with_attrs(tag: &str, attrs: Vec<(&str, &str)>) -> Self {
        Self { tag: tag.into(), attrs: attrs.into_iter().map(|(k, v)| (k.into(), v.into())).collect(), ..Default::default() }
    }

    fn pick_alt<'a>(&self, path: &'a str) -> &'a str {
        let mut it = path.split('|');
        let first = it.next().unwrap_or(path);
        if self.is_credit_note { it.next().unwrap_or(first) } else { first }
    }

    pub fn ensure_path(&mut self, path: &str) -> &mut XmlNode {
        let is_cn = self.is_credit_note;
        let path = self.pick_alt(path);
        let mut cur = self;
        for seg in split_segments(path) {
            let (tag, pred) = split_pred(seg);
            let idx = cur.children.iter().position(|c| c.tag == tag && pred.map_or(true, |p| c.matches_pred(p)));
            let idx = match idx {
                Some(i) => i,
                None => {
                    let mut node = XmlNode::new(tag);
                    node.is_credit_note = is_cn;
                    if let Some(p) = pred { node.apply_pred(p); }
                    cur.children.push(node);
                    cur.children.len() - 1
                }
            };
            cur = &mut cur.children[idx];
        }
        cur
    }

    fn matches_pred(&self, pred: &str) -> bool {
        let Some((lhs, rhs)) = pred.split_once('=') else { return true; };
        if let Some(attr) = lhs.strip_prefix('@') { self.attrs.iter().any(|(k, v)| k == attr && v == rhs) }
        else if let (p, Some(attr)) = strip_tail_attr(lhs) {
            let mut cur = self;
            for seg in split_segments(p) { match cur.children.iter().find(|c| c.tag == seg) { Some(c) => cur = c, None => return false } }
            cur.attrs.iter().any(|(k, v)| k == attr && v == rhs)
        } else {
            let mut cur = self;
            for seg in split_segments(lhs) { match cur.children.iter().find(|c| c.tag == seg) { Some(c) => cur = c, None => return false } }
            cur.text.as_deref() == Some(rhs)
        }
    }

    fn apply_pred(&mut self, pred: &str) {
        let Some((lhs, rhs)) = pred.split_once('=') else { return; };
        if let Some(attr) = lhs.strip_prefix('@') { self.set_own_attr(attr, rhs); }
        else if let (p, Some(attr)) = strip_tail_attr(lhs) { self.ensure_path(p).set_own_attr(attr, rhs); } else {
            let leaf = self.ensure_path(lhs);
            leaf.text = Some(rhs.to_string());
        }
    }

    fn set_own_attr(&mut self, k: &str, v: &str) {
        if let Some((_, val)) = self.attrs.iter_mut().find(|(ak, _)| ak == k) { *val = v.into(); } else { self.attrs.push((k.into(), v.into())); }
    }

    pub fn set_text(&mut self, path: &str, val: &str, cur: Option<&str>, _syn: Syntax) {
        let path = self.pick_alt(path).to_string();
        if let (p, Some(attr)) = strip_tail_attr(&path) { self.ensure_path(p).set_own_attr(attr, val); return; }
        let leaf = self.ensure_path(&path);
        leaf.text = Some(val.to_string());
        if let Some(c) = cur { leaf.set_own_attr("currencyID", c); }
    }

    pub fn set_attr(&mut self, path: &str, attr: &str, val: &str, _syn: Syntax) {
        let path = self.pick_alt(path).to_string();
        self.ensure_path(&path).set_own_attr(attr, val);
    }

    pub fn sort_xsd(&mut self) {
        if let Some(order) = xsd_order(&self.tag) { self.children.sort_by_key(|c| order.iter().position(|&t| t == c.tag).unwrap_or(usize::MAX)); }
        for c in &mut self.children { c.sort_xsd(); }
    }

    fn write_to<W: std::io::Write>(&self, w: &mut Writer<W>) -> quick_xml::Result<()> {
        let mut start = BytesStart::new(self.tag.as_str());
        for (k, v) in &self.attrs { start.push_attribute((k.as_str(), v.as_str())); }
        if self.children.is_empty() && self.text.is_none() { w.write_event(Event::Empty(start))?; } else {
            w.write_event(Event::Start(start))?;
            if let Some(t) = &self.text { w.write_event(Event::Text(BytesText::new(t)))?; }
            for c in &self.children { c.write_to(w)?; }
            w.write_event(Event::End(BytesEnd::new(self.tag.as_str())))?;
        }
        Ok(())
    }
}

/// Canonical XSD child-element sequence per complex element (CII D16B/D22B & UBL 2.1).
fn xsd_order(parent: &str) -> Option<&'static [&'static str]> {
    Some(match parent {
        // --- UN/CEFACT CII ---
        "rsm:CrossIndustryInvoice" => &["rsm:ExchangedDocumentContext", "rsm:ExchangedDocument", "rsm:SupplyChainTradeTransaction"],
        "rsm:ExchangedDocumentContext" => {
            &["ram:TestIndicator", "ram:BusinessProcessSpecifiedDocumentContextParameter", "ram:GuidelineSpecifiedDocumentContextParameter"]
        }
        "rsm:ExchangedDocument" => &[
            "ram:ID", "ram:Name", "ram:TypeCode", "ram:IssueDateTime", "ram:CopyIndicator", "ram:LanguageID", "ram:IncludedNote",
            "ram:EffectiveSpecifiedPeriod",
        ],
        "rsm:SupplyChainTradeTransaction" => &[
            "ram:IncludedSupplyChainTradeLineItem", "ram:ApplicableHeaderTradeAgreement", "ram:ApplicableHeaderTradeDelivery",
            "ram:ApplicableHeaderTradeSettlement",
        ],
        "ram:IncludedSupplyChainTradeLineItem" => &[
            "ram:AssociatedDocumentLineDocument", "ram:SpecifiedTradeProduct", "ram:SpecifiedLineTradeAgreement", "ram:SpecifiedLineTradeDelivery",
            "ram:SpecifiedLineTradeSettlement",
        ],
        "ram:AssociatedDocumentLineDocument" => &["ram:LineID", "ram:ParentLineID", "ram:LineStatusCode", "ram:LineStatusReasonCode", "ram:IncludedNote"],
        "ram:SpecifiedTradeProduct" => &[
            "ram:ID", "ram:GlobalID", "ram:SellerAssignedID", "ram:BuyerAssignedID", "ram:IndustryAssignedID", "ram:ModelID", "ram:Name", "ram:Description",
            "ram:BatchID", "ram:BrandName", "ram:ModelName", "ram:ApplicableProductCharacteristic", "ram:DesignatedProductClassification",
            "ram:IndividualTradeProductInstance", "ram:OriginTradeCountry", "ram:ManufacturerTradeParty", "ram:IncludedReferencedProduct",
        ],
        "ram:SpecifiedLineTradeAgreement" => &[
            "ram:ApplicableTradeDeliveryTerms", "ram:SellerOrderReferencedDocument", "ram:BuyerOrderReferencedDocument", "ram:QuotationReferencedDocument",
            "ram:ContractReferencedDocument", "ram:AdditionalReferencedDocument", "ram:GrossPriceProductTradePrice", "ram:NetPriceProductTradePrice",
            "ram:ItemSellerTradeParty", "ram:UltimateCustomerOrderReferencedDocument",
        ],
        "ram:SpecifiedLineTradeDelivery" => &[
            "ram:BilledQuantity", "ram:ChargeFreeQuantity", "ram:PackageQuantity", "ram:PerPackageUnitQuantity", "ram:ShipToTradeParty",
            "ram:UltimateShipToTradeParty", "ram:ActualDeliverySupplyChainEvent", "ram:DespatchAdviceReferencedDocument",
            "ram:ReceivingAdviceReferencedDocument", "ram:DeliveryNoteReferencedDocument",
        ],
        "ram:SpecifiedTradeSettlementLineMonetarySummation" => &[
            "ram:LineTotalAmount", "ram:ChargeTotalAmount", "ram:AllowanceTotalAmount", "ram:TaxTotalAmount", "ram:GrandTotalAmount",
            "ram:TotalAllowanceChargeAmount",
        ],
        "ram:GrossPriceProductTradePrice" => &["ram:ChargeAmount", "ram:BasisQuantity", "ram:AppliedTradeAllowanceCharge"],
        "ram:NetPriceProductTradePrice" => &["ram:ChargeAmount", "ram:BasisQuantity"],
        "ram:AppliedTradeAllowanceCharge" => {
            &["ram:ChargeIndicator", "ram:CalculationPercent", "ram:BasisAmount", "ram:ActualAmount", "ram:ReasonCode", "ram:Reason"]
        }
        "ram:SpecifiedLineTradeSettlement" => &[
            "ram:ApplicableTradeTax", "ram:BillingSpecifiedPeriod", "ram:SpecifiedTradeAllowanceCharge", "ram:SpecifiedTradeSettlementLineMonetarySummation",
            "ram:AdditionalReferencedDocument", "ram:ReceivableSpecifiedTradeAccountingAccount",
        ],
        "ram:ApplicableHeaderTradeAgreement" => &[
            "ram:BuyerReference", "ram:SellerTradeParty", "ram:BuyerTradeParty", "ram:SalesAgentTradeParty", "ram:BuyerTaxRepresentativeTradeParty",
            "ram:SellerTaxRepresentativeTradeParty", "ram:ProductEndUserTradeParty", "ram:ApplicableTradeDeliveryTerms", "ram:SellerOrderReferencedDocument",
            "ram:BuyerOrderReferencedDocument", "ram:QuotationReferencedDocument", "ram:ContractReferencedDocument", "ram:AdditionalReferencedDocument",
            "ram:BuyerAgentTradeParty", "ram:SpecifiedProcuringProject", "ram:UltimateCustomerOrderReferencedDocument",
        ],
        "ram:ApplicableHeaderTradeDelivery" => &[
            "ram:RelatedSupplyChainConsignment", "ram:ShipToTradeParty", "ram:UltimateShipToTradeParty", "ram:ShipFromTradeParty",
            "ram:ActualDeliverySupplyChainEvent", "ram:DespatchAdviceReferencedDocument", "ram:ReceivingAdviceReferencedDocument",
            "ram:DeliveryNoteReferencedDocument",
        ],
        "ram:SellerTradeParty" | "ram:BuyerTradeParty" | "ram:PayeeTradeParty" | "ram:ShipToTradeParty" | "ram:SellerTaxRepresentativeTradeParty" => &[
            "ram:ID", "ram:GlobalID", "ram:Name", "ram:Description", "ram:SpecifiedLegalOrganization", "ram:DefinedTradeContact", "ram:PostalTradeAddress",
            "ram:URIUniversalCommunication", "ram:SpecifiedTaxRegistration",
        ],
        "ram:SpecifiedLegalOrganization" => &["ram:ID", "ram:TradingBusinessName"],
        "ram:SpecifiedProcuringProject" => &["ram:ID", "ram:Name"],
        "ram:DefinedTradeContact" => &["ram:PersonName", "ram:DepartmentName", "ram:TelephoneUniversalCommunication", "ram:EmailURIUniversalCommunication"],
        "ram:PostalTradeAddress" => {
            &["ram:PostcodeCode", "ram:LineOne", "ram:LineTwo", "ram:LineThree", "ram:CityName", "ram:CountryID", "ram:CountrySubDivisionName"]
        }
        "ram:AdditionalReferencedDocument" => &[
            "ram:IssuerAssignedID", "ram:URIID", "ram:LineID", "ram:TypeCode", "ram:Name", "ram:AttachmentBinaryObject", "ram:ReferenceTypeCode",
            "ram:FormattedIssueDateTime",
        ],
        "ram:InvoiceReferencedDocument" => &["ram:IssuerAssignedID", "ram:FormattedIssueDateTime"],
        "ram:ApplicableHeaderTradeSettlement" => &[
            "ram:CreditorReferenceID", "ram:PaymentReference", "ram:TaxCurrencyCode", "ram:InvoiceCurrencyCode", "ram:InvoiceIssuerReference",
            "ram:InvoicerTradeParty", "ram:InvoiceeTradeParty", "ram:PayeeTradeParty", "ram:PayerTradeParty", "ram:TaxApplicableTradeCurrencyExchange",
            "ram:SpecifiedTradeSettlementPaymentMeans", "ram:ApplicableTradeTax", "ram:BillingSpecifiedPeriod", "ram:SpecifiedTradeAllowanceCharge",
            "ram:SpecifiedLogisticsServiceCharge", "ram:SpecifiedTradePaymentTerms", "ram:SpecifiedTradeSettlementHeaderMonetarySummation",
            "ram:SpecifiedFinancialAdjustment", "ram:InvoiceReferencedDocument", "ram:ReceivableSpecifiedTradeAccountingAccount", "ram:SpecifiedAdvancePayment",
        ],
        "ram:SpecifiedTradeSettlementPaymentMeans" => &[
            "ram:TypeCode", "ram:Information", "ram:ApplicableTradeSettlementFinancialCard", "ram:PayerPartyDebtorFinancialAccount",
            "ram:PayeePartyCreditorFinancialAccount", "ram:PayeeSpecifiedCreditorFinancialInstitution",
        ],
        "ram:ApplicableTradeSettlementFinancialCard" => &["ram:ID", "ram:CardholderName"],
        "ram:PayeePartyCreditorFinancialAccount" => &["ram:IBANID", "ram:AccountName", "ram:ProprietaryID"],
        "ram:ApplicableTradeTax" | "ram:CategoryTradeTax" => &[
            "ram:CalculatedAmount", "ram:TypeCode", "ram:ExemptionReason", "ram:BasisAmount", "ram:CategoryCode", "ram:ExemptionReasonCode", "ram:TaxPointDate",
            "ram:DueDateTypeCode", "ram:RateApplicablePercent",
        ],
        "ram:SpecifiedTradeAllowanceCharge" => {
            &["ram:ChargeIndicator", "ram:CalculationPercent", "ram:BasisAmount", "ram:ActualAmount", "ram:ReasonCode", "ram:Reason", "ram:CategoryTradeTax"]
        }
        "ram:SpecifiedTradePaymentTerms" => &[
            "ram:Description", "ram:DueDateDateTime", "ram:DirectDebitMandateID", "ram:PartialPaymentAmount", "ram:ApplicableTradePaymentPenaltyTerms",
            "ram:ApplicableTradePaymentDiscountTerms", "ram:PayeeTradeParty",
        ],
        "ram:ApplicableTradePaymentDiscountTerms" => {
            &["ram:BasisDateTime", "ram:BasisPeriodMeasure", "ram:BasisAmount", "ram:CalculationPercent", "ram:ActualDiscountAmount"]
        }
        "ram:TaxApplicableTradeCurrencyExchange" => &["ram:SourceCurrencyCode", "ram:TargetCurrencyCode", "ram:ConversionRate", "ram:ConversionRateDateTime"],
        "ram:SpecifiedTradeSettlementHeaderMonetarySummation" => &[
            "ram:LineTotalAmount", "ram:ChargeTotalAmount", "ram:AllowanceTotalAmount", "ram:TaxBasisTotalAmount", "ram:TaxTotalAmount", "ram:RoundingAmount",
            "ram:GrandTotalAmount", "ram:TotalPrepaidAmount", "ram:DuePayableAmount",
        ],
        "ram:BillingSpecifiedPeriod" => &["ram:StartDateTime", "ram:EndDateTime"],

        // --- OASIS UBL 2.1 ---
        "ubl:Invoice" => &[
            "cbc:CustomizationID", "cbc:ProfileID", "cbc:ID", "cbc:IssueDate", "cbc:DueDate", "cbc:InvoiceTypeCode", "cbc:Note", "cbc:TaxPointDate",
            "cbc:DocumentCurrencyCode", "cbc:TaxCurrencyCode", "cbc:AccountingCost", "cbc:BuyerReference", "cac:InvoicePeriod", "cac:OrderReference",
            "cac:BillingReference", "cac:DespatchDocumentReference", "cac:ReceiptDocumentReference", "cac:OriginatorDocumentReference",
            "cac:ContractDocumentReference", "cac:AdditionalDocumentReference", "cac:ProjectReference", "cac:AccountingSupplierParty",
            "cac:AccountingCustomerParty", "cac:PayeeParty", "cac:TaxRepresentativeParty", "cac:Delivery", "cac:PaymentMeans", "cac:PaymentTerms",
            "cac:PrepaidPayment", "cac:AllowanceCharge", "cac:TaxTotal", "cac:LegalMonetaryTotal", "cac:InvoiceLine",
        ],
        "ubl:CreditNote" => &[
            "cbc:CustomizationID", "cbc:ProfileID", "cbc:ID", "cbc:IssueDate", "cbc:TaxPointDate", "cbc:CreditNoteTypeCode", "cbc:Note",
            "cbc:DocumentCurrencyCode", "cbc:TaxCurrencyCode", "cbc:AccountingCost", "cbc:BuyerReference", "cac:InvoicePeriod", "cac:OrderReference",
            "cac:BillingReference", "cac:DespatchDocumentReference", "cac:ReceiptDocumentReference", "cac:ContractDocumentReference",
            "cac:AdditionalDocumentReference", "cac:OriginatorDocumentReference", "cac:AccountingSupplierParty", "cac:AccountingCustomerParty",
            "cac:PayeeParty", "cac:TaxRepresentativeParty", "cac:Delivery", "cac:PaymentMeans", "cac:PaymentTerms", "cac:AllowanceCharge", "cac:TaxTotal",
            "cac:LegalMonetaryTotal", "cac:CreditNoteLine",
        ],
        "cac:Party" => {
            &["cbc:EndpointID", "cac:PartyIdentification", "cac:PartyName", "cac:PostalAddress", "cac:PartyTaxScheme", "cac:PartyLegalEntity", "cac:Contact"]
        }
        "cac:PayeeParty" => &["cac:PartyIdentification", "cac:PartyName", "cac:PartyLegalEntity"],
        "cac:TaxRepresentativeParty" => &["cac:PartyName", "cac:PostalAddress", "cac:PartyTaxScheme"],
        "cac:PostalAddress" | "cac:Address" => {
            &["cbc:StreetName", "cbc:AdditionalStreetName", "cbc:CityName", "cbc:PostalZone", "cbc:CountrySubentity", "cac:AddressLine", "cac:Country"]
        }
        "cac:Delivery" => &["cbc:ActualDeliveryDate", "cac:DeliveryLocation", "cac:DeliveryParty"],
        "cac:DeliveryLocation" => &["cbc:ID", "cac:Address"],
        "cac:PartyTaxScheme" => &["cbc:CompanyID", "cac:TaxScheme"],
        "cac:PartyLegalEntity" => &["cbc:RegistrationName", "cbc:CompanyID", "cbc:CompanyLegalForm"],
        "cac:Contact" => &["cbc:Name", "cbc:Telephone", "cbc:ElectronicMail"],
        "cac:OrderReference" => &["cbc:ID", "cbc:SalesOrderID"],
        "cac:BillingReference" => &["cac:InvoiceDocumentReference"],
        "cac:InvoiceDocumentReference" => &["cbc:ID", "cbc:IssueDate"],
        "cac:AdditionalDocumentReference" => &["cbc:ID", "cbc:DocumentTypeCode", "cbc:DocumentDescription", "cac:Attachment"],
        "cac:DocumentReference" => &["cbc:ID", "cbc:DocumentTypeCode"],
        "cac:Attachment" => &["cbc:EmbeddedDocumentBinaryObject", "cac:ExternalReference"],
        "cac:InvoicePeriod" => &["cbc:StartDate", "cbc:EndDate", "cbc:DescriptionCode"],
        "cac:PaymentMeans" => {
            &["cbc:PaymentMeansCode", "cbc:PaymentDueDate", "cbc:PaymentID", "cac:CardAccount", "cac:PayeeFinancialAccount", "cac:PaymentMandate"]
        }
        "cac:CardAccount" => &["cbc:PrimaryAccountNumberID", "cbc:NetworkID", "cbc:HolderName"],
        "cac:PaymentMandate" => &["cbc:ID", "cac:PayerFinancialAccount"],
        "cac:PayeeFinancialAccount" => &["cbc:ID", "cbc:Name", "cac:FinancialInstitutionBranch"],
        "cac:AllowanceCharge" => &[
            "cbc:ChargeIndicator", "cbc:AllowanceChargeReasonCode", "cbc:AllowanceChargeReason", "cbc:MultiplierFactorNumeric", "cbc:Amount", "cbc:BaseAmount",
            "cac:TaxCategory",
        ],
        "cac:TaxTotal" => &["cbc:TaxAmount", "cac:TaxSubtotal"],
        "cac:TaxSubtotal" => &["cbc:TaxableAmount", "cbc:TaxAmount", "cac:TaxCategory"],
        "cac:TaxCategory" | "cac:ClassifiedTaxCategory" => &["cbc:ID", "cbc:Percent", "cbc:TaxExemptionReasonCode", "cbc:TaxExemptionReason", "cac:TaxScheme"],
        "cac:LegalMonetaryTotal" => &[
            "cbc:LineExtensionAmount", "cbc:TaxExclusiveAmount", "cbc:TaxInclusiveAmount", "cbc:AllowanceTotalAmount", "cbc:ChargeTotalAmount",
            "cbc:PrepaidAmount", "cbc:PayableRoundingAmount", "cbc:PayableAmount",
        ],
        "cac:InvoiceLine" | "cac:CreditNoteLine" | "cac:SubInvoiceLine" => &[
            "cbc:ID", "cbc:Note", "cbc:InvoicedQuantity", "cbc:CreditedQuantity", "cbc:LineExtensionAmount", "cbc:AccountingCost", "cac:InvoicePeriod",
            "cac:OrderLineReference", "cac:DocumentReference", "cac:AllowanceCharge", "cac:Item", "cac:Price", "cac:SubInvoiceLine",
        ],
        "cac:PrepaidPayment" => &["cbc:ID", "cbc:PaidAmount", "cbc:InstructionID"],
        "cac:Item" => &[
            "cbc:Description", "cbc:Name", "cac:BuyersItemIdentification", "cac:SellersItemIdentification", "cac:StandardItemIdentification",
            "cac:OriginCountry", "cac:CommodityClassification", "cac:ClassifiedTaxCategory", "cac:AdditionalItemProperty",
        ],
        "cac:Price" => &["cbc:PriceAmount", "cbc:BaseQuantity", "cac:AllowanceCharge"],
        _ => return None,
    })
}
