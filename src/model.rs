use rust_decimal::Decimal;
use std::collections::BTreeMap;

/// Target e-invoice profile (maps 1:1 to `specs/fields.tsv` bitflags).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Profile { Minimum, BasicWl, Basic, En16931, Extended, XRechnung }

impl Profile {
    pub const fn mask(self) -> u8 {
        match self {
            Self::Minimum => 1 << 0, Self::BasicWl => 1 << 1, Self::Basic => 1 << 2, Self::En16931 => 1 << 3, Self::Extended => 1 << 4,
            Self::XRechnung => 1 << 5
        }
    }

    pub const XRECHNUNG_EXTENSION_URN: &'static str =
        "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0#conformant#urn:xeinkauf.de:kosit:extension:xrechnung_3.0";
    pub const XRECHNUNG_CVD_URN: &'static str =
        "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0#compliant#urn:xeinkauf.de:kosit:xrechnung:cvd_0.9";

    pub const fn urn(self) -> &'static str {
        match self {
            Self::Minimum => "urn:factur-x.eu:1p0:minimum", Self::BasicWl => "urn:factur-x.eu:1p0:basicwl",
            Self::Basic => "urn:cen.eu:en16931:2017#compliant#urn:factur-x.eu:1p0:basic", Self::En16931 => "urn:cen.eu:en16931:2017",
            Self::Extended => "urn:cen.eu:en16931:2017#conformant#urn:factur-x.eu:1p0:extended",
            Self::XRechnung => "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0"
        }
    }

    /// Factur-X / ZUGFeRD XMP `fx:ConformanceLevel` string.
    pub const fn fx_level(self) -> &'static str {
        match self {
            Self::Minimum => "MINIMUM", Self::BasicWl => "BASIC WL", Self::Basic => "BASIC", Self::En16931 => "EN 16931", Self::Extended => "EXTENDED",
            Self::XRechnung => "XRECHNUNG"
        }
    }

    pub fn from_urn(urn: &str) -> Self {
        let u = urn.trim();
        if u.contains("xrechnung") { Self::XRechnung }
        else if u.contains("extended") { Self::Extended }
        else if u.contains("basicwl") { Self::BasicWl }
        else if u.contains("basic") { Self::Basic }
        else if u.contains("minimum") { Self::Minimum }
        else { Self::En16931 }
    }
}

/// Output XML syntax & profile combination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Format { XRechnungCii, XRechnungUbl, Zugferd(Profile), En16931Ubl }

impl Format {
    pub const fn profile(self) -> Profile {
        match self { Self::XRechnungCii | Self::XRechnungUbl => Profile::XRechnung, Self::Zugferd(p) => p, Self::En16931Ubl => Profile::En16931 }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct IdWithScheme { pub value: String, pub scheme: Option<String> }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Invoice {
    pub profile_id: String,
    pub business_process: Option<String>,
    pub id: String,
    pub issue_date: String, // canonical YYYY-MM-DD
    pub due_date: Option<String>,
    pub type_code: String, // e.g. "380" (Invoice), "381" (CreditNote)
    pub currency: String,  // ISO 4217 e.g. "EUR"
    pub tax_currency: Option<String>,
    pub tax_point_date: Option<String>,
    pub tax_point_date_code: Option<String>,
    pub buyer_reference: Option<String>,
    pub project_ref: Option<String>,
    pub contract_ref: Option<String>,
    pub order_ref: Option<String>,
    pub sales_order_ref: Option<String>,
    pub receipt_ref: Option<String>,
    pub despatch_ref: Option<String>,
    pub tender_ref: Option<String>,
    pub invoiced_object_id: Option<String>,
    pub invoiced_object_scheme: Option<String>,
    pub buyer_accounting_ref: Option<String>,
    pub payment_terms: Option<String>,
    pub remittance_info: Option<String>,
    pub mandate_id: Option<String>,
    pub creditor_ref_id: Option<String>,
    pub delivery_date: Option<String>,
    pub period_start: Option<String>,
    pub period_end: Option<String>,
    pub notes: Vec<Note>,
    pub preceding_invoices: Vec<PrecedingInvoice>,
    pub attachments: Vec<Attachment>,
    pub seller: Party,
    pub buyer: Party,
    pub payee: Payee,
    pub tax_rep: TaxRep,
    pub delivery: Delivery,
    pub payments: Vec<PaymentMeans>,
    pub allowances: Vec<AllowanceCharge>,
    pub taxes: Vec<TaxBreakdown>,
    pub totals: Totals,
    pub lines: Vec<Line>,
    pub third_party_payments: Vec<ThirdPartyPayment>,
    pub ext: Option<Box<ExtendedDoc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Note { pub subject_code: Option<String>, pub content: String }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct ThirdPartyPayment { pub id: String, pub amount: Decimal, pub description: String }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct PrecedingInvoice { pub id: String, pub issue_date: Option<String> }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Attachment {
    pub id: String, pub type_code: Option<String>, pub description: Option<String>, pub uri: Option<String>, pub data_base64: Option<String>,
    pub mime_code: Option<String>, pub filename: Option<String>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Party {
    pub name: String, pub trading_name: Option<String>, pub ids: Vec<IdWithScheme>, pub legal_id: Option<String>, pub legal_id_scheme: Option<String>,
    pub vat_id: Option<String>, pub tax_id: Option<String>, pub legal_form: Option<String>, pub endpoint: Option<String>, pub endpoint_scheme: Option<String>,
    pub address: Address, pub contact_name: Option<String>, pub contact_phone: Option<String>, pub contact_email: Option<String>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Payee {
    pub name: Option<String>, pub id: Option<String>, pub id_scheme: Option<String>, pub legal_id: Option<String>, pub legal_id_scheme: Option<String>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct TaxRep { pub name: Option<String>, pub vat_id: Option<String>, pub address: Address }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Delivery { pub name: Option<String>, pub location_id: Option<String>, pub location_scheme: Option<String>, pub address: Address }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Address {
    pub line1: Option<String>, pub line2: Option<String>, pub line3: Option<String>, pub city: Option<String>, pub postcode: Option<String>,
    pub subdivision: Option<String>, pub country: String
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct PaymentMeans {
    pub type_code: String, pub text: Option<String>, pub iban: Option<String>, pub account_name: Option<String>, pub bic: Option<String>,
    pub card_pan: Option<String>, pub card_holder: Option<String>, pub card_network: Option<String>, pub debited_iban: Option<String>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct AllowanceCharge {
    pub is_charge: bool, pub amount: Decimal, pub base_amount: Option<Decimal>, pub percent: Option<Decimal>, pub tax_category: String,
    pub tax_rate: Option<Decimal>, pub reason: Option<String>, pub reason_code: Option<String>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct LineAllowanceCharge {
    pub is_charge: bool, pub amount: Decimal, pub base_amount: Option<Decimal>, pub percent: Option<Decimal>, pub reason: Option<String>,
    pub reason_code: Option<String>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct TaxBreakdown {
    pub taxable_amount: Decimal, pub tax_amount: Decimal, pub category: String, pub rate: Option<Decimal>, pub exemption_reason: Option<String>,
    pub exemption_code: Option<String>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Totals {
    pub line_total: Decimal, pub allowance_total: Option<Decimal>, pub charge_total: Option<Decimal>, pub tax_basis_total: Decimal,
    pub tax_total: Option<Decimal>, pub tax_total_accounting: Option<Decimal>, pub grand_total: Decimal, pub prepaid_total: Option<Decimal>,
    pub rounding_amount: Option<Decimal>, pub due_payable: Decimal
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Classification { pub code: String, pub scheme: Option<String>, pub version: Option<String> }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct ItemAttribute { pub name: String, pub value: String }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Line {
    pub id: String, pub note: Option<String>, pub invoiced_object_id: Option<String>, pub invoiced_object_scheme: Option<String>, pub quantity: Decimal,
    pub unit_code: String, pub net_amount: Decimal, pub order_line_ref: Option<String>, pub accounting_ref: Option<String>, pub period_start: Option<String>,
    pub period_end: Option<String>, pub net_price: Decimal, pub price_discount: Option<Decimal>, pub gross_price: Option<Decimal>,
    pub base_quantity: Option<Decimal>, pub base_quantity_unit: Option<String>, pub tax_category: String, pub tax_rate: Option<Decimal>, pub item_name: String,
    pub item_description: Option<String>, pub seller_item_id: Option<String>, pub buyer_item_id: Option<String>, pub standard_item_id: Option<String>,
    pub standard_item_scheme: Option<String>, pub origin_country: Option<String>, pub allowances: Vec<LineAllowanceCharge>,
    pub classifications: Vec<Classification>, pub attributes: Vec<ItemAttribute>, pub sub_lines: Vec<Line>, pub ext: Option<Box<ExtendedLine>>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct ExtendedDoc {
    pub test_indicator: Option<String>, pub doc_name: Option<String>, pub language_id: Option<String>, pub order_date: Option<String>,
    pub sales_order_date: Option<String>, pub contract_date: Option<String>, pub delivery_note_ref: Option<String>, pub delivery_note_date: Option<String>,
    pub despatch_date: Option<String>, pub receipt_date: Option<String>, pub incoterms_code: Option<String>, pub exchange_source_currency: Option<String>,
    pub exchange_target_currency: Option<String>, pub exchange_rate: Option<Decimal>, pub exchange_rate_date: Option<String>,
    pub discount_basis_date: Option<String>, pub discount_period_measure: Option<Decimal>, pub discount_period_unit: Option<String>,
    pub discount_basis_amount: Option<Decimal>, pub discount_percent: Option<Decimal>, pub discount_amount: Option<Decimal>
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct ExtendedLine {
    pub parent_line_id: Option<String>, pub line_status_code: Option<String>, pub line_status_reason_code: Option<String>, pub order_ref: Option<String>,
    pub order_date: Option<String>, pub quotation_ref: Option<String>, pub quotation_line_ref: Option<String>, pub delivery_note_ref: Option<String>,
    pub delivery_note_line_ref: Option<String>, pub delivery_note_date: Option<String>, pub despatch_ref: Option<String>, pub despatch_date: Option<String>,
    pub package_quantity: Option<Decimal>, pub package_unit_code: Option<String>, pub charge_free_quantity: Option<Decimal>,
    pub charge_free_unit_code: Option<String>, pub serial_id: Option<String>, pub total_allowance_charge: Option<Decimal>,
    pub tax_exemption_reason: Option<String>, pub tax_exemption_code: Option<String>
}

impl Invoice {
    /// Recomputes `BG-23` VAT breakdown and `BG-22` monetary totals per EN 16931 (`BR-CO-10..16`).
    pub fn recalculate(&mut self) {
        let mut by_tax: BTreeMap<(String, Option<Decimal>), Decimal> = BTreeMap::new();
        let mut line_sum = Decimal::ZERO;
        for l in &self.lines {
            let is_non_posting = l.ext.as_ref().and_then(|e| e.line_status_reason_code.as_deref()).is_some_and(|c| matches!(c, "GROUP" | "INFORMATION"));
            if is_non_posting { continue; }
            line_sum += l.net_amount;
            *by_tax.entry((l.tax_category.clone(), l.tax_rate)).or_default() += l.net_amount;
        }
        let (mut allow_sum, mut charge_sum) = (Decimal::ZERO, Decimal::ZERO);
        for ac in &self.allowances {
            let signed = if ac.is_charge { charge_sum += ac.amount; ac.amount } else { allow_sum += ac.amount; -ac.amount };
            *by_tax.entry((ac.tax_category.clone(), ac.tax_rate)).or_default() += signed;
        }
        let prev_ex: BTreeMap<String, (Option<String>, Option<String>)> =
            self.taxes.iter().map(|t| (t.category.clone(), (t.exemption_reason.clone(), t.exemption_code.clone()))).collect();
        let mut tax_sum = Decimal::ZERO;
        self.taxes = by_tax.into_iter().map(|((category, rate), basis)| {
            let basis = basis.round_dp(2);
            let tax = rate.map_or(Decimal::ZERO, |r| (basis * r / Decimal::from(100)).round_dp(2));
            tax_sum += tax;
            let (exemption_reason, exemption_code) = prev_ex.get(&category).cloned().unwrap_or((None, None));
            TaxBreakdown { taxable_amount: basis, tax_amount: tax, category, rate, exemption_reason, exemption_code }
        }).collect();

        let line_total = line_sum.round_dp(2);
        let tax_basis = (line_total - allow_sum.round_dp(2) + charge_sum.round_dp(2)).round_dp(2);
        let grand = (tax_basis + tax_sum).round_dp(2);
        let tp_sum: Decimal = self.third_party_payments.iter().map(|p| p.amount).sum();
        let due = (grand - self.totals.prepaid_total.unwrap_or(Decimal::ZERO) + self.totals.rounding_amount.unwrap_or(Decimal::ZERO) + tp_sum).round_dp(2);

        self.totals.line_total = line_total;
        self.totals.allowance_total = (allow_sum > Decimal::ZERO).then(|| allow_sum.round_dp(2));
        self.totals.charge_total = (charge_sum > Decimal::ZERO).then(|| charge_sum.round_dp(2));
        self.totals.tax_basis_total = tax_basis;
        self.totals.tax_total = Some(tax_sum.round_dp(2));
        self.totals.grand_total = grand;
        self.totals.due_payable = due;
    }
}
