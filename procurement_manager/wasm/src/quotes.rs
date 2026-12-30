//! Supplier quotes from spreadsheets, tables and labelled documents. Reading is
//! deterministic and conservative: a value that cannot be read exactly stays missing and
//! becomes a question for the supplier. Quote text is never sent to the model.
use crate::inputs::{normalize_label, public_research_url, split_label};
use crate::py::{self, Obj, text};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

const MAX_OPTIONS: usize = 60;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static pattern")
}

static AMOUNT_RE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)(-\s*)?([$€£]|\b(?:usd|eur|gbp|cad|aud)\s*)?\s*(\d[\d.,]*)\s*([km]\b)?(\s*(?:usd|eur|gbp|cad|aud)\b)?"));
static RANGE_RE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^[^\d]*\d[\d.,]*\s*[km]?\s*(?:-|–|—|to)\s*(?:[$€£]|usd|eur|gbp)?\s*\d"));
static THOUSANDS_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\d{1,3}(?:([.,])\d{3})+$"));
static PER_UNIT_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^\s*(?:each\b|per\b|/|apiece\b|a (?:unit|seat|piece)\b)"));
static PER_PERIOD_RE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^\s*(?:(?:per|a|each|/)\s*(?:month|mo|year|yr|quarter|week)\b|monthly\b|yearly\b|annually\b)"));
static MEASURE_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)(\d+(?:\.\d+)?)[\s-]*(gb|tb|years?|yrs?|months?)\b"));
static DURATION_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\d+(?:\.\d+)?"));
static QUOTE_TITLE_RE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^(?:(?:sales|price|official|formal|your)\s+)?(?:quote|quotation|estimate|proposal|pro[ -]?forma)\b"));
static LETTERHEAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)^(?:(?:quote|quotation|estimate|proposal)\s+(?:from|by)\s+)?(.*?)(?:\s*[-–—|:]?\s*(?:sales\s+|price\s+)?(?:quote|quotation|estimate|proposal))?$")
});
static VALID_UNTIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\bvalid\s+(?:until|through|till)\s+(\d{4}-\d{2}-\d{2}|[a-z]{3,9}\s+\d{1,2},?\s+\d{4}|\d{1,2}\s+[a-z]{3,9}\s+\d{4})")
});
static VALID_FOR_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\bvalid\s+for\s+(\d{1,3})\s+days\b"));
static TIME_WORD_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\b(?:day|week|month)s?\b"));
static CODE_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\b(usd|eur|gbp|cad|aud)\b"));

/// One written number. `5,800.00`, `5.800,00` and `5800` are exact; `5.800` could be five or
/// five thousand, so it is not read.
fn parse_number(token: &str) -> Option<f64> {
    let token = token.trim_end_matches(['.', ',']);
    let plain = match (token.rfind(','), token.rfind('.')) {
        (Some(comma), Some(dot)) => {
            let (group, decimal) = if comma > dot { ('.', ',') } else { (',', '.') };
            if token.matches(decimal).count() > 1 {
                return None;
            }
            token.replace(group, "").replace(decimal, ".")
        }
        (Some(_), None) if THOUSANDS_RE.is_match(token) => token.replace(',', ""),
        (Some(comma), None) if token.matches(',').count() == 1 && token.len() - comma <= 3 => token.replace(',', "."),
        (None, Some(_)) if THOUSANDS_RE.is_match(token) => {
            if token.matches('.').count() == 1 {
                return None;
            }
            token.replace('.', "")
        }
        (Some(_), None) => return None,
        _ => token.to_string(),
    };
    plain.parse().ok()
}

struct Token {
    value: Option<f64>,
    marked: bool,
    end: usize,
}

fn tokens(source: &str) -> Vec<Token> {
    AMOUNT_RE
        .captures_iter(source)
        .map(|c| {
            let scale = match c.get(4).map(|m| m.as_str().to_lowercase()).as_deref() {
                Some("k") => 1_000.0,
                Some("m") => 1_000_000.0,
                _ => 1.0,
            };
            Token {
                value: if c.get(1).is_some() { None } else { parse_number(&c[3]).map(|x| x * scale) },
                marked: c.get(2).is_some() || c.get(5).is_some(),
                end: c.get(0).expect("match").end(),
            }
        })
        .collect()
}

/// A quoted amount, or nothing when the cell is empty, unclear or holds several numbers.
pub fn amount(source: &str) -> Option<f64> {
    let lowered = source.trim().to_lowercase();
    if ["included", "free", "waived", "no charge", "none"].iter().any(|w| lowered.starts_with(w)) {
        return Some(0.0);
    }
    if lowered.contains('%') {
        return None;
    }
    let found = tokens(&lowered);
    let marked: Vec<&Token> = found.iter().filter(|t| t.marked).collect();
    match (marked.as_slice(), found.as_slice()) {
        ([one], _) => one.value,
        ([], [one]) => one.value,
        _ => None,
    }
    .map(py::round2)
}

#[derive(Debug, PartialEq)]
pub enum Budget {
    Total(f64),
    PerUnit(f64),
    /// No amount, or an amount per month or year.
    Unclear,
}

/// A budget as people write it: `$40k`, `1.5M`, `$5,000 to $7,000` (the ceiling).
pub fn budget(source: &str) -> Budget {
    let found = tokens(source);
    let Some(first) = found.iter().find(|t| t.marked).or(found.first()) else { return Budget::Unclear };
    let chosen = if RANGE_RE.is_match(source) && found.len() > 1 { &found[1] } else { first };
    let rest = &source[chosen.end..];
    match chosen.value.map(py::round2) {
        Some(_) if PER_PERIOD_RE.is_match(rest) => Budget::Unclear,
        Some(x) if PER_UNIT_RE.is_match(rest) => Budget::PerUnit(x),
        Some(x) => Budget::Total(x),
        None => Budget::Unclear,
    }
}

pub fn currency_code(source: &str) -> Option<&'static str> {
    if let Some(code) = CODE_RE.find(source) {
        return match code.as_str().to_lowercase().as_str() {
            "usd" => Some("USD"),
            "eur" => Some("EUR"),
            "gbp" => Some("GBP"),
            "cad" => Some("CAD"),
            _ => Some("AUD"),
        };
    }
    if source.contains('€') { Some("EUR") } else if source.contains('£') { Some("GBP") } else { None }
}

/// Dates that read one way only. `03/04/2027` could be March or April, so it is not read.
pub fn date(source: &str) -> Option<NaiveDate> {
    let trimmed = source.trim().trim_end_matches('.');
    let head = trimmed.split('T').next().unwrap_or(trimmed);
    let iso = head.split_whitespace().next().unwrap_or("");
    NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok().or_else(|| {
        ["%B %d, %Y", "%b %d, %Y", "%B %d %Y", "%b %d %Y", "%d %B %Y", "%d %b %Y"]
            .iter()
            .find_map(|format| NaiveDate::parse_from_str(trimmed, format).ok())
    })
}

/// A technical quantity such as `24 GB GPU memory`, in the units requirements use.
pub fn measure(source: &str) -> Option<(&'static str, f64)> {
    let lowered = source.to_lowercase();
    let mut found = MEASURE_RE.captures_iter(&lowered);
    let (one, more) = (found.next()?, found.next());
    if more.is_some() {
        return None;
    }
    let value: f64 = one[1].parse().ok()?;
    let unit = &one[2];
    let any = |words: &[&str]| words.iter().any(|w| lowered.contains(w));
    let size = unit == "gb" || unit == "tb";
    let gigabytes = if unit == "tb" { value * 1000.0 } else { value };
    if any(&["warranty"]) && !size {
        Some(("warranty_years", if unit.starts_with('m') { py::round2(value / 12.0) } else { value }))
    } else if !size {
        None
    } else if any(&["gpu", "vram", "graphics"]) {
        Some(("gpu_vram_gb", gigabytes))
    } else if any(&["storage", "ssd", "disk", "nvme", "drive"]) {
        Some(("storage_tb", gigabytes / 1000.0))
    } else if any(&["ram", "memory"]) {
        Some(("system_ram_gb", gigabytes))
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Vendor, Item, UnitPrice, Price, Total, Quantity, Shipping, Setup, Tax, AnnualSupport, MonthlySupport,
    AnnualSoftware, MonthlySoftware, Warranty, LeadTime, DeliveryDate, ValidUntil, QuoteDate, Link, Available,
    Currency, Notes, Term, Ignored,
}

fn field(label: &str) -> Option<Field> {
    use Field::*;
    let normalized = normalize_label(label);
    let words: Vec<&str> = normalized
        .split(' ')
        .filter(|w| !matches!(*w, "usd" | "eur" | "gbp" | "cad" | "aud" | "estimated" | "est" | "the" | "years" | "months" | "weeks" | "days" | "business"))
        .collect();
    Some(match words.join(" ").as_str() {
        "supplier" | "vendor" | "seller" | "provider" | "company" | "supplier name" | "vendor name" => Vendor,
        "item" | "product" | "option" | "model" | "description" | "configuration" | "plan" | "product name"
        | "item description" | "name" | "option name" => Item,
        "unit price" | "price per unit" | "price each" | "unit cost" | "cost per unit" | "price per seat"
        | "price per user" | "each" | "rate" => UnitPrice,
        "price" | "quoted price" | "quote" | "quote subtotal" | "subtotal" | "sub total" | "base price"
        | "purchase price" | "list price" | "net price" | "quoted amount" | "amount" | "cost" | "line total"
        | "extended price" => Price,
        "total" | "grand total" | "total price" | "quote total" | "total cost" | "total due" | "amount due" => Total,
        "quantity" | "qty" | "units" | "seats" | "users" => Quantity,
        "shipping" | "freight" | "delivery" | "delivery cost" | "delivery fee" | "shipping cost"
        | "shipping and handling" | "shipping handling" => Shipping,
        "setup" | "installation" | "implementation" | "onboarding" | "setup fee" | "setup cost"
        | "installation fee" | "installation cost" | "implementation fee" => Setup,
        "tax" | "sales tax" | "vat" | "gst" | "tax amount" | "tax rate" | "sales tax rate" => Tax,
        "annual support" | "support per year" | "yearly support" | "annual maintenance" | "maintenance per year"
        | "annual support cost" => AnnualSupport,
        "monthly support" | "support per month" => MonthlySupport,
        "annual license" | "license per year" | "annual subscription" | "subscription per year"
        | "annual software" | "annual fee" | "annual licence" | "price per year" => AnnualSoftware,
        "monthly license" | "monthly subscription" | "subscription per month" | "monthly fee" | "price per month"
        | "monthly price" => MonthlySoftware,
        "warranty" | "warranty period" | "warranty length" => Warranty,
        "lead time" | "delivery time" | "delivery lead time" => LeadTime,
        "delivery date" | "delivers by" | "delivery by" | "ship date" => DeliveryDate,
        "valid until" | "quote valid until" | "expires" | "expiry" | "expiry date" | "quote expiry" | "expiration"
        | "expiration date" | "valid through" | "quote expires" => ValidUntil,
        "quote date" | "date" | "quoted on" | "issued" | "date issued" => QuoteDate,
        "link" | "url" | "source url" | "website" | "product link" => Link,
        "available" | "in stock" | "availability" | "stock" | "stock status" => Available,
        "currency" => Currency,
        "notes" | "note" | "comments" | "conditions" => Notes,
        "payment terms" | "payment" | "returns" | "return policy" | "cancellation" | "cancellation terms" | "renewal"
        | "renewal terms" | "contract term" | "support" => Term,
        "quote number" | "quote no" | "reference" | "prepared by" | "prepared for" | "contact" | "email" | "phone"
        | "address" | "customer" | "bill to" | "ship to" | "attn" => Ignored,
        _ => return None,
    })
}

type Cells = Vec<(String, String)>;

fn blank(value: &str) -> bool {
    matches!(
        value.trim().to_lowercase().as_str(),
        "" | "-" | "–" | "—" | "n/a" | "na" | "nan" | "tbd" | "tba" | "unknown" | "not quoted" | "not stated" | "?"
    )
}

/// RFC 4180 records with the delimiter the header uses.
fn csv_rows(source: &str) -> Vec<Vec<String>> {
    let head: String = source.lines().find(|l| !l.trim().is_empty()).unwrap_or("").into();
    let delimiter = [',', ';', '\t'].into_iter().max_by_key(|d| (head.matches(*d).count(), *d == ',')).expect("delimiters");
    let (mut rows, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut chars = source.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            c if c == delimiter && !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    row.push(cell);
    rows.push(row);
    rows.into_iter()
        .map(|r| r.into_iter().map(|c| c.trim().to_string()).collect::<Vec<_>>())
        .filter(|r| r.iter().any(|c| !c.is_empty()))
        .collect()
}

/// Markdown tables, and the lines outside them. Spreadsheets and PDFs arrive in this form.
fn markdown_tables(source: &str) -> (Vec<Vec<Vec<String>>>, Vec<&str>) {
    let (mut tables, mut table, mut rest) = (vec![], vec![], vec![]);
    for line in source.lines() {
        let line = line.trim();
        if line.starts_with('|') && line.len() > 1 {
            if line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                continue;
            }
            let protected = line.trim_matches('|').replace("\\|", "\u{1}");
            table.push(protected.split('|').map(|c| c.replace('\u{1}', "|").trim().to_string()).collect());
        } else {
            if !table.is_empty() {
                tables.push(std::mem::take(&mut table));
            }
            rest.push(line);
        }
    }
    if !table.is_empty() {
        tables.push(table);
    }
    (tables, rest)
}

/// Text recognition returns tables as HTML. The reader works on Markdown tables, so a label that
/// spans columns keeps its amount in the last one.
pub fn html_tables(source: &str) -> String {
    static TABLE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?is)<table\b[^>]*>(.*?)</table>"));
    static ROW: LazyLock<Regex> = LazyLock::new(|| regex(r"(?is)<tr\b[^>]*>(.*?)</tr>"));
    static CELL: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?is)<t[hd]\b([^>]*)>(.*?)</t[hd]>"#));
    static SPAN: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)colspan\s*=\s*["']?(\d{1,2})"#));
    static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)<[^>]*>"));
    TABLE
        .replace_all(source, |table: &regex::Captures| {
            let rows = ROW.captures_iter(&table[1]).map(|row| {
                let mut line = String::from("|");
                for cell in CELL.captures_iter(&row[1]) {
                    let words = TAG.replace_all(&cell[2], " ");
                    let plain = [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")]
                        .iter()
                        .fold(words.into_owned(), |text, (code, letter)| text.replace(code, letter));
                    let span = SPAN.captures(&cell[1]).and_then(|c| c[1].parse().ok()).unwrap_or(1usize).max(1);
                    line += &format!(" {} |{}", plain.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "\\|"), "  |".repeat(span - 1));
                }
                line
            });
            format!("\n{}\n", rows.collect::<Vec<_>>().join("\n"))
        })
        .into_owned()
}

fn zip(header: &[String], row: &[String]) -> Cells {
    header.iter().cloned().zip(row.iter().cloned()).filter(|(k, v)| !k.is_empty() && !blank(v)).collect()
}

enum Table {
    Options(Vec<(String, Cells)>),
    Labels(Cells),
    Lines(Vec<String>, Vec<Vec<String>>),
    Other,
}

fn classify(rows: &[Vec<String>]) -> Table {
    let is = |cell: &String, wanted: &[Field]| field(cell).is_some_and(|f| wanted.contains(&f));
    let price = [Field::Price, Field::UnitPrice, Field::Total, Field::AnnualSoftware, Field::MonthlySoftware];
    // A title may sit above the header, so the header is the first row that names columns.
    let header = rows.iter().take(10).position(|r| {
        r.len() > 2 && r.iter().filter(|c| field(c).is_some()).count() >= 2 && r.iter().any(|c| is(c, &price))
    });
    if let Some(at) = header {
        let columns = &rows[at];
        let body = &rows[at + 1..];
        if columns.iter().any(|c| is(c, &[Field::Vendor])) {
            let options = body
                .iter()
                .enumerate()
                .map(|(i, r)| (format!("row {}", at + i + 2), zip(columns, r)))
                .filter(|(_, cells)| cells.iter().any(|(k, _)| is(k, &[Field::Vendor])))
                .collect();
            return Table::Options(options);
        }
        if columns.iter().any(|c| is(c, &[Field::Item])) {
            return Table::Lines(columns.clone(), body.to_vec());
        }
    }
    let labels = rows.iter().filter(|r| r.first().is_some_and(|c| field(c).is_some())).count();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if labels >= 1 && width == 2 {
        return Table::Labels(rows.iter().filter(|r| r.len() == 2 && !blank(&r[1])).map(|r| (r[0].clone(), r[1].clone())).collect());
    }
    // Suppliers across the top, terms down the side.
    if labels >= 2 && width >= 3 && rows[0].first().is_some_and(|c| c.is_empty() || is(c, &[Field::Vendor]) || field(c).is_none()) {
        let options = (1..width)
            .filter(|j| rows[0].get(*j).is_some_and(|c| !blank(c)))
            .map(|j| {
                let mut cells: Cells = vec![("Supplier".into(), rows[0][j].clone())];
                cells.extend(rows[1..].iter().filter(|r| r.get(j).is_some_and(|c| !blank(c))).map(|r| (r[0].clone(), r[j].clone())));
                (format!("column {}", j + 1), cells)
            })
            .collect();
        return Table::Options(options);
    }
    Table::Other
}

/// Line items of one quote: their sum is the price, and total rows keep their own meaning.
fn line_items(columns: &[String], body: &[Vec<String>], labels: &mut Cells) {
    let (mut names, mut counts, mut units) = (vec![], vec![], vec![]);
    let mut sum = Some(0.0);
    for row in body {
        let cells = zip(columns, row);
        let get = |f: Field| cells.iter().find(|(k, _)| field(k) == Some(f)).map(|(_, v)| v.as_str());
        let item = get(Field::Item).unwrap_or("").to_string();
        if let Some(f) = field(&item).filter(|f| !matches!(f, Field::Item | Field::Notes | Field::Term)) {
            let last = row.iter().rev().find(|c| !blank(c)).cloned().unwrap_or_default();
            if f != Field::Vendor && last != item {
                labels.push((item, last));
            }
            continue;
        }
        let stated = get(Field::Quantity).and_then(amount);
        let quantity = stated.unwrap_or(1.0);
        let value = get(Field::Price)
            .or(get(Field::Total))
            .and_then(amount)
            .or_else(|| get(Field::UnitPrice).and_then(amount).map(|x| x * quantity));
        if item.is_empty() && value.is_none() {
            continue;
        }
        sum = sum.zip(value).map(|(a, b)| a + b);
        names.push(item);
        counts.push(stated);
        units.push(get(Field::UnitPrice).map(String::from));
    }
    if names.is_empty() {
        return;
    }
    if !labels.iter().any(|(k, _)| field(k) == Some(Field::Item)) {
        let more = if names.len() > 1 { format!(" and {} more", names.len() - 1) } else { String::new() };
        labels.push(("Item".into(), format!("{}{more}", names[0])));
    }
    let known = |f: Field| labels.iter().any(|(k, _)| field(k) == Some(f));
    let count = counts[0].filter(|_| counts.iter().all(|c| *c == counts[0]) && !known(Field::Quantity));
    let unit = units[0].clone().filter(|_| units.len() == 1 && !known(Field::UnitPrice));
    labels.extend(count.map(|c| ("Quantity".into(), py::format_g(c, 12))));
    labels.extend(unit.map(|u| ("Unit price".into(), u)));
    if let Some(sum) = sum.filter(|_| !labels.iter().any(|(k, _)| field(k) == Some(Field::Price))) {
        labels.push(("Subtotal".into(), format!("{sum:.2}")));
    }
}

fn slug(source: &str) -> String {
    let joined = normalize_label(source).replace(' ', "-");
    py::cut(&joined, 60).trim_matches('-').to_string()
}

fn duration(label: &str, value: &str, words: &[(&str, f64)]) -> Option<f64> {
    let source = format!("{value} {label}").to_lowercase();
    let longest = DURATION_RE.find_iter(value).filter_map(|m| m.as_str().parse::<f64>().ok()).reduce(f64::max)?;
    let from = |text: &str| words.iter().find(|(w, _)| text.contains(w)).map(|(_, scale)| *scale);
    let scale = from(&value.to_lowercase()).or_else(|| from(&source)).unwrap_or(1.0);
    Some(py::round2(longest * scale))
}

fn scalar(value: &str) -> Value {
    match value.trim().to_lowercase().as_str() {
        "yes" | "true" | "y" => true.into(),
        "no" | "false" | "n" => false.into(),
        _ => value.trim().parse::<f64>().map(py::float).unwrap_or_else(|_| py::cut(value.trim(), 300).into()),
    }
}

/// `Delivery: 10 business days` is a lead time and `Delivery: January 15, 2027` a date, not a
/// ten dollar charge.
fn delivery_terms(cells: &Cells) -> Cells {
    cells
        .iter()
        .map(|(k, v)| {
            let marked = tokens(v).iter().any(|t| t.marked);
            let label = match field(k) {
                Some(Field::Shipping) if marked => k.as_str(),
                Some(Field::Shipping) if date(v.trim_start_matches("by ")).is_some() => "Delivery date",
                Some(Field::Shipping) if TIME_WORD_RE.is_match(v) => "Lead time",
                _ => k.as_str(),
            };
            let value = if label == "Delivery date" { v.trim_start_matches("by ") } else { v };
            (label.to_string(), value.to_string())
        })
        .collect()
}

/// Turn one supplier's labelled values into a comparison candidate.
fn candidate(cells: &Cells, source_ref: &Value, locator: &str, asked: Option<f64>) -> Option<Obj> {
    let cells = &delivery_terms(cells);
    let raw = |f: Field| cells.iter().find(|(k, _)| field(k) == Some(f)).map(|(k, v)| (k.as_str(), v.as_str()));
    let get = |f: Field| raw(f).map(|(_, v)| v);
    let vendor = py::cut(get(Field::Vendor).unwrap_or(""), 120);
    let item = py::cut(get(Field::Item).unwrap_or(""), 160);
    if vendor.is_empty() && item.is_empty() {
        return None;
    }
    let mut questions: Vec<String> = vec![];
    let mut money = |f: Field, name: &str| {
        let value = get(f)?;
        let read = amount(value);
        if read.is_none() && !(f == Field::Tax && value.contains('%')) {
            questions.push(format!("Your quote gives the {name} as \"{}\". What is the exact amount?", py::cut(value, 80)));
        }
        read
    };
    let (unit, price, total) = (money(Field::UnitPrice, "unit price"), money(Field::Price, "price"), money(Field::Total, "total"));
    let (shipping, setup, tax) = (money(Field::Shipping, "shipping cost"), money(Field::Setup, "setup cost"), money(Field::Tax, "tax"));
    let support = money(Field::AnnualSupport, "annual support cost").or_else(|| money(Field::MonthlySupport, "monthly support cost").map(|x| x * 12.0));
    let software = money(Field::AnnualSoftware, "annual fee").or_else(|| money(Field::MonthlySoftware, "monthly fee").map(|x| x * 12.0));
    let quantity = get(Field::Quantity).and_then(amount).filter(|q| *q > 0.0);
    let used = quantity.or(asked).unwrap_or(1.0);
    let extended = unit.map(|u| py::round2(u * used));
    let known = shipping.unwrap_or(0.0) + setup.unwrap_or(0.0) + tax.unwrap_or(0.0);
    let same = |a: f64, b: f64| (a - b).abs() <= 1.0f64.max(b.abs() * 0.001);
    let mut other = None;
    let mut inclusive = false;
    // A subscription has no purchase price; its yearly fee carries the cost.
    let mut base = price.or(extended).or_else(|| total.is_none().then_some(0.0).filter(|_| software.is_some()));
    if let (Some(p), Some(e)) = (price, extended) {
        if !same(p, e) && !same(p, unit.unwrap_or(p)) {
            questions.push(format!("Your unit price times {} comes to {}, but the price shown is {}. Which is right?",
                py::format_g(used, 12), py::grouped(e, 2), py::grouped(p, 2)));
        } else if used > 1.0 && same(p, unit.unwrap_or(-1.0)) {
            base = Some(e);
        }
    }
    match (base, total) {
        (None, Some(total)) => {
            inclusive = true;
            base = Some(py::round2(total - known)).filter(|b| *b >= 0.0);
            if shipping.is_none() || tax.is_none() {
                questions.push("Does your quoted total include sales tax, shipping and setup?".into());
            }
        }
        (Some(b), Some(total)) if !same(b + known, total) => {
            let difference = py::round2(total - b - known);
            questions.push(format!("Your listed amounts add up to {}, but your total is {}. What explains the difference?",
                py::grouped(b + known, 2), py::grouped(total, 2)));
            if difference > 0.0 {
                other = Some(difference);
            }
        }
        _ => {}
    }
    if unit.is_some() && quantity.is_none() && asked.is_none() {
        questions.push("Your quote gives a unit price without a quantity. How many units does it cover?".into());
    } else if unit.is_none() && price.is_some() && quantity.is_none() && used > 1.0 {
        questions.push(format!("Is your price the total for all {} units?", py::format_g(used, 12)));
    }
    if let (Some(q), Some(a)) = (quantity, asked) {
        if !same(q, a) {
            questions.push(format!("Your quote covers {} units. Can you requote for {}?", py::format_g(q, 12), py::format_g(a, 12)));
        }
    }

    let mut specs = Obj::new();
    let mut terms = Obj::new();
    let mut notes = vec![];
    for (label, value) in cells {
        match field(label) {
            Some(Field::Notes) => notes.push(Value::from(py::cut(value, 300))),
            Some(Field::Term) => {
                terms.insert(normalize_label(label).replace(' ', "_"), py::cut(value, 300).into());
            }
            Some(_) => {}
            None if specs.len() < 40 => {
                let plain = value.trim().parse::<f64>().is_ok();
                let unit = normalize_label(label).split(' ').find(|w| matches!(*w, "gb" | "tb")).map(String::from);
                let source = match unit {
                    Some(unit) if plain => format!("{value} {unit} {label}"),
                    _ => format!("{value} {label}"),
                };
                match measure(&source) {
                    Some((key, size)) => specs.insert(key.into(), py::float(size)),
                    None => specs.insert(py::cut(&normalize_label(label).replace(' ', "_"), 60), scalar(value)),
                };
            }
            None => {}
        }
    }
    // `TravelBook 14, 16 GB RAM, 512 GB SSD` states its own specifications.
    for (key, size) in get(Field::Item).unwrap_or("").split([',', ';', '(', ')', '/', '|']).filter_map(measure) {
        if !specs.contains_key(key) && key != "warranty_years" {
            specs.insert(key.into(), py::float(size));
        }
    }
    let stock = get(Field::Available);
    let available = stock.map(|s| {
        let s = s.to_lowercase();
        !["no", "out of stock", "unavailable", "back", "discontinued", "false"].iter().any(|w| s.starts_with(w))
    });
    let code = get(Field::Currency)
        .and_then(currency_code)
        .or_else(|| cells.iter().filter(|(k, _)| field(k).is_some()).find_map(|(k, v)| currency_code(k).or_else(|| currency_code(v).filter(|_| amount(v).is_some()))));
    let days = [("week", 5.0), ("month", 21.0), ("day", 1.0)];
    let years = [("month", 1.0 / 12.0), ("year", 1.0), ("yr", 1.0)];
    let number = |x: Option<f64>| x.map(py::float).unwrap_or(Value::Null);
    let day = |f: Field| get(f).map(|v| date(v).map(|d| d.to_string()).unwrap_or_else(|| py::cut(v, 60))).map(Value::from).unwrap_or(Value::Null);
    let label = if item.is_empty() { vendor.clone() } else { item.clone() };
    let mut out = json!({
        "candidate_id": slug(&format!("{vendor} {item}")), "name": label,
        "vendor": if vendor.is_empty() { Value::Null } else { vendor.into() },
        "source_type": "supplier_quote", "source_ref": source_ref, "source_locator": locator,
        "quantity": number(quantity.or(asked)), "unit_price": number(unit), "quote_subtotal": number(base),
        "shipping_cost": number(shipping), "setup_cost": number(setup), "other_acquisition_cost": number(other),
        "sales_tax_estimate": number(tax.or(inclusive.then_some(0.0))),
        "annual_support_cost": number(support), "annual_software_cost": number(software),
        "warranty_years": number(raw(Field::Warranty).and_then(|(k, v)| duration(k, v, &years))),
        "lead_time_business_days": number(raw(Field::LeadTime).and_then(|(k, v)| duration(k, v, &days))),
        "delivery_date": day(Field::DeliveryDate), "quote_valid_until": day(Field::ValidUntil), "observed_at": day(Field::QuoteDate),
        "source_url": get(Field::Link).map(|u| public_research_url(u.trim())).unwrap_or_default(),
        "available_for_purchase": available.unwrap_or(true),
        "availability_status": stock.unwrap_or("Offered in the supplier's quote"),
        "currency": code, "specifications": specs, "commercial_terms": terms, "disclosures": notes, "quote_questions": questions,
    });
    if let Some(rate) = get(Field::Tax).filter(|t| t.contains('%')) {
        out["tax_rate"] = rate.into();
    }
    Some(py::dict(&out))
}

/// `Warranty: 3 years. Payment terms: Net 30.` holds two labelled values.
fn sentences(line: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for part in line.split(". ") {
        let starts = split_label(part.trim()).is_some_and(|(k, _)| field(k).is_some());
        match out.last_mut() {
            Some(last) if !starts => {
                last.push_str(". ");
                last.push_str(part);
            }
            _ => out.push(part.trim().to_string()),
        }
    }
    out
}

fn undecorated(line: &str) -> &str {
    line.trim().trim_matches(['#', '*', '_', ' '])
}

/// A quote says so in a title line, not only somewhere in its prose.
fn titled_quote(lines: &[&str]) -> bool {
    lines.iter().map(|l| undecorated(l)).any(|l| {
        let named = LETTERHEAD_RE.captures(l).is_some_and(|c| c[1].len() < l.len());
        py::chars(l) <= 80 && (QUOTE_TITLE_RE.is_match(l) || named)
    })
}

/// The supplier named at the top of its own quote.
fn letterhead(lines: &[&str]) -> Option<String> {
    let top = lines.iter().map(|l| undecorated(l)).filter(|l| !l.is_empty()).take(3);
    for line in top {
        let name = LETTERHEAD_RE.captures(line).map(|c| c[1].trim().to_string()).unwrap_or_default();
        if name.is_empty() || QUOTE_TITLE_RE.is_match(&name) {
            continue;
        }
        let plain = name.chars().any(char::is_alphabetic) && py::chars(&name) <= 60 && !name.contains(':');
        let sentence = name.ends_with(['.', ',', '?', '!']) && !name.ends_with("Inc.") && !name.ends_with("Co.") && !name.ends_with("Ltd.");
        let other = field(&name).is_some() || date(&name).is_some() || tokens(&name).iter().any(|t| t.marked);
        return (plain && !sentence && !other).then_some(name);
    }
    None
}

fn money_field(label: &str) -> Option<Field> {
    field(label).filter(|f| matches!(f, Field::Price | Field::Total | Field::Shipping | Field::Setup | Field::Tax))
}

/// The amounts of a quote whose table lost its columns, as many PDFs do. Nothing is paired by
/// position alone: each line must multiply out, and the parts must add up to the total.
fn flowed_quote(lines: &[&str]) -> Option<(Vec<Vec<String>>, Cells)> {
    let same = |a: f64, b: f64| (a - b).abs() < 0.011;
    // Amounts in reading order, each with the line it stands on.
    let mut run: Vec<(usize, usize, Token)> = vec![];
    for (i, line) in lines.iter().enumerate() {
        for found in AMOUNT_RE.captures_iter(line).zip(tokens(line)) {
            run.push((i, found.0.get(0).expect("match").start(), found.1));
        }
    }
    let mut items = vec![];
    let mut sum = 0.0;
    let mut at = 0;
    let mut end = 0;
    while at + 2 < run.len() {
        let (q, u, a) = (&run[at], &run[at + 1], &run[at + 2]);
        let read = q.2.value.zip(u.2.value).zip(a.2.value).filter(|((n, unit), whole)| {
            !q.2.marked && u.2.marked && a.2.marked && *n >= 1.0 && n.fract() == 0.0 && same(n * unit, *whole)
        });
        let Some(((count, unit), whole)) = read else {
            at += 1;
            continue;
        };
        let beside = lines[q.0][..q.1].trim();
        let above = lines[..q.0].iter().rev().map(|l| undecorated(l)).find(|l| !l.is_empty()).unwrap_or("");
        let name = if beside.is_empty() { above } else { beside };
        if name.is_empty() || field(name).is_some() || !name.chars().any(char::is_alphabetic) {
            return None;
        }
        items.push(vec![name.to_string(), py::format_g(count, 12), format!("{unit:.2}"), format!("{whole:.2}")]);
        sum += whole;
        end = a.0;
        at += 3;
    }
    if items.is_empty() {
        return None;
    }
    // The summary: `Shipping $120.00` on one line, or a run of labels and then their amounts.
    let mut summary: Vec<(String, f64)> = vec![];
    let mut waiting: Vec<String> = vec![];
    let mut next = 0;
    for line in lines[end + 1..].iter().map(|l| undecorated(l)).filter(|l| !l.is_empty()) {
        let found = tokens(line);
        let label = AMOUNT_RE.find(line).map(|m| line[..m.start()].trim().trim_end_matches(':')).unwrap_or(line);
        let value = found.first().filter(|t| found.len() == 1 && t.marked).and_then(|t| t.value);
        match (money_field(label), value) {
            (Some(_), Some(value)) => summary.push((label.to_string(), value)),
            (Some(_), None) if found.is_empty() => waiting.push(label.to_string()),
            (None, Some(value)) if label.is_empty() && next < waiting.len() => {
                summary.push((waiting[next].clone(), value));
                next += 1;
            }
            _ => {}
        }
    }
    let of = |wanted: Field| summary.iter().find(|(k, _)| field(k) == Some(wanted)).map(|(_, v)| *v);
    let parts: f64 = summary.iter().filter(|(k, _)| matches!(field(k), Some(Field::Shipping | Field::Setup | Field::Tax))).map(|(_, v)| v).sum();
    let proven = next == waiting.len()
        && of(Field::Price).is_none_or(|x| same(x, sum))
        && of(Field::Total).map_or(summary.is_empty(), |x| same(x, sum + parts));
    proven.then(|| {
        let labels = summary.iter().filter(|(k, _)| field(k) != Some(Field::Price)).map(|(k, v)| (k.clone(), format!("{v:.2}"))).collect();
        (items, labels)
    })
}

/// Rows that each carry their own terms and no total are alternatives, not parts of one order.
fn alternatives(columns: &[String], body: &[Vec<String>]) -> bool {
    let has = |wanted: Field| columns.iter().any(|c| field(c) == Some(wanted));
    let summed = body.iter().any(|r| r.iter().any(|c| money_field(c).is_some()));
    let terms = columns.iter().any(|c| match field(c) {
        Some(f) => matches!(f, Field::LeadTime | Field::Warranty | Field::Available | Field::DeliveryDate | Field::ValidUntil),
        None => !c.is_empty(),
    });
    body.len() > 1 && !summed && !has(Field::Quantity) && !has(Field::Total) && terms
}

/// Every supplier option one document holds.
fn options(document: &Value, asked: Option<f64>) -> Vec<Obj> {
    let body = py::text_or_empty(&document["text"]);
    let source_ref = &document["source_ref"];
    let make = |(locator, cells): (String, Cells)| candidate(&cells, source_ref, &locator, asked);
    if document["suffix"] == ".csv" {
        let mut rows = csv_rows(&body);
        // A shortened file ends mid-row; half a price is worse than none.
        if py::list(&document["warnings"]).iter().any(|w| w == "text_truncated") {
            rows.pop();
        }
        return match classify(&rows) {
            Table::Options(found) => found.into_iter().filter_map(make).collect(),
            Table::Labels(cells) if priced(&cells) => make(("file".into(), cells)).into_iter().collect(),
            Table::Lines(columns, body) => body
                .iter()
                .enumerate()
                .map(|(i, r)| (format!("row {}", i + 2), zip(&columns, r)))
                .filter_map(make)
                .collect(),
            _ => vec![],
        };
    }
    let (tables, lines) = markdown_tables(&body);
    let parts: Vec<String> = lines.iter().flat_map(|l| sentences(l)).collect();
    let mut labels: Cells = parts
        .iter()
        .filter_map(|l| split_label(l.trim_start_matches(['-', '*', '•', '#', ' ']).trim()))
        .map(|(k, v)| (k.trim_matches(['*', '_', ' ']).to_string(), v.trim().trim_matches(['*', '_', ' ']).to_string()))
        .filter(|(_, v)| !blank(v))
        .collect();
    let mut found = vec![];
    let mut items = vec![];
    for table in &tables {
        match classify(table) {
            Table::Options(rows) => found.extend(rows.into_iter().filter_map(make)),
            Table::Labels(cells) => labels.extend(cells),
            Table::Lines(columns, body) => items.push((columns, body)),
            Table::Other => {}
        }
    }
    if !found.is_empty() {
        return found;
    }
    let known = |labels: &Cells, f: Field| labels.iter().any(|(k, _)| field(k) == Some(f));
    if !known(&labels, Field::Vendor) && titled_quote(&lines) {
        labels.extend(letterhead(&lines).map(|name| ("Supplier".into(), name)));
    }
    if !known(&labels, Field::ValidUntil) {
        let issued = labels.iter().find(|(k, _)| field(k) == Some(Field::QuoteDate)).and_then(|(_, v)| date(v));
        let days = VALID_FOR_RE.captures(&body).and_then(|c| c[1].parse().ok()).map(chrono::Days::new);
        let until = VALID_UNTIL_RE.captures(&body).and_then(|c| date(&c[1])).or_else(|| issued.zip(days).and_then(|(d, n)| d.checked_add_days(n)));
        labels.extend(until.map(|d| ("Valid until".into(), d.to_string())));
    }
    if let ([(columns, body)], true) = (items.as_slice(), known(&labels, Field::Vendor)) {
        if alternatives(columns, body) {
            let shared = |row: &Cells| labels.iter().filter(|(k, _)| field(k).is_none_or(|f| !row.iter().any(|(r, _)| field(r) == Some(f)))).cloned().collect::<Cells>();
            return body
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let mut cells = zip(columns, r);
                    let more = shared(&cells);
                    cells.extend(more);
                    (format!("table row {}", i + 1), cells)
                })
                .filter(|(_, cells)| priced(cells))
                .filter_map(make)
                .collect();
        }
    }
    for (columns, body) in &items {
        line_items(columns, body, &mut labels);
    }
    let amounts = [Field::Price, Field::UnitPrice, Field::Total, Field::AnnualSoftware, Field::MonthlySoftware];
    if known(&labels, Field::Vendor) && !amounts.iter().any(|f| known(&labels, *f)) {
        if let Some((rows, summary)) = flowed_quote(&lines) {
            labels.extend(summary);
            line_items(&["Item", "Qty", "Unit price", "Amount"].map(String::from), &rows, &mut labels);
        } else if titled_quote(&lines) && AMOUNT_RE.captures_iter(&body).any(|c| c.get(2).is_some()) {
            return vec![];
        }
    }
    let named = known(&labels, Field::Vendor);
    if named && priced(&labels) { make(("document".into(), labels)).into_iter().collect() } else { vec![] }
}

/// A labelled document counts as a quote when it carries commercial terms, not only a name.
fn priced(cells: &Cells) -> bool {
    use Field::*;
    cells.iter().any(|(k, _)| {
        field(k).is_some_and(|f| matches!(f, UnitPrice | Price | Total | AnnualSoftware | MonthlySoftware | ValidUntil | LeadTime))
    })
}

pub fn is_quote(document: &Value) -> bool {
    let suffix = text(&document["suffix"]);
    suffix != ".json" && !options(document, None).is_empty()
}

/// Read the folder: comparison candidates, and what each file was used for.
pub fn read(documents: &[Value], warnings: &[Value], request_name: &Value, quantity: &Value, compare: bool) -> Value {
    let case = documents.iter().any(|d| d["name"] == "procurement_case.json");
    let asked = py::to_float(quantity).filter(|q| *q > 0.0);
    let mut candidates: Vec<Value> = vec![];
    let mut files = vec![];
    for document in documents {
        let name = py::text_or_empty(&document["name"]);
        let lowered = name.to_lowercase();
        let suffix = text(&document["suffix"]);
        let (used_as, note) = if &document["name"] == request_name {
            ("Purchase request".to_string(), "")
        } else if lowered == "procurement_case.json" {
            ("Structured quote case".into(), "")
        } else if lowered == "readme.md" {
            ("Not used".into(), "Read-me files are skipped.")
        } else if !py::truthy(&document["text"]) {
            ("Not readable".into(), "No text could be extracted. Add the figures to a quotes.csv row.")
        } else if suffix == ".json" {
            let parsed = serde_json::from_str::<Value>(&text(&document["text"])).unwrap_or(Value::Null);
            match (py::list(&parsed["candidates"]).len(), parsed["analysis"].is_object()) {
                (0, false) => ("Background".into(), ""),
                (0, true) => ("Cost assumptions".into(), ""),
                (count, false) => (count_label(count), ""),
                (count, true) => (format!("{} and cost assumptions", count_label(count)), ""),
            }
        } else if case {
            ("Background".into(), "The structured quote case is compared instead.")
        } else if !compare {
            ("Background".into(), "Property options are read from JSON files only.")
        } else {
            let found = options(document, asked);
            if found.is_empty() && titled_quote(&markdown_tables(&text(&document["text"])).1) {
                ("Not compared".into(), "This looks like a quote, but its supplier or amounts could not be read exactly. Add them as a quotes.csv row or as \"Supplier:\" and \"Price:\" lines.")
            } else if found.is_empty() {
                ("Background".into(), "No supplier and price were found. To compare it, add a quotes.csv row or \"Supplier:\" and \"Price:\" lines.")
            } else {
                let label = count_label(found.len());
                candidates.extend(found.into_iter().map(Value::Object));
                (label, "")
            }
        };
        files.push(json!({"name": name, "used_as": used_as, "note": note}));
    }
    for warning in warnings.iter().filter(|w| w["status"] == "failed") {
        let path = py::text_or_empty(&warning["path"]);
        files.push(json!({"name": path.rsplit('/').next().unwrap_or(""), "used_as": "Not readable",
            "note": "The file could not be converted. Add the figures to a quotes.csv row."}));
    }
    let total = candidates.len();
    candidates.truncate(MAX_OPTIONS);
    let mut seen: Vec<String> = vec![];
    for candidate in &mut candidates {
        let base = text(&candidate["candidate_id"]);
        let mut id = if base.is_empty() { "quote".to_string() } else { base.clone() };
        let mut next = 2;
        while seen.contains(&id) {
            id = format!("{base}-{next}");
            next += 1;
        }
        candidate["candidate_id"] = id.clone().into();
        seen.push(id);
    }
    json!({"candidates": candidates, "files": files, "options_found": total})
}

fn count_label(count: usize) -> String {
    format!("{count} option{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(name: &str, suffix: &str, text: &str) -> Value {
        json!({"name": name, "suffix": suffix, "text": text, "source_ref": format!("local:{name}")})
    }

    fn read_one(name: &str, suffix: &str, text: &str) -> Vec<Value> {
        py::list(&read(&[document(name, suffix, text)], &[], &Value::Null, &Value::Null, true)["candidates"]).to_vec()
    }

    #[test]
    fn amounts_are_exact_or_missing() {
        for (source, expected) in [
            ("$5,800.00", Some(5800.0)), ("5.800,50 €", Some(5800.5)), ("5800", Some(5800.0)), ("12,50", Some(12.5)),
            ("$40k", Some(40000.0)), ("Included", Some(0.0)), ("$3,000 (36 months)", Some(3000.0)), ("5.800", None),
            ("TBD", None), ("12 x 500", None), ("-500", None), ("", None), ("not included", None), ("8.25%", None),
        ] {
            assert_eq!(amount(source), expected, "{source}");
        }
    }

    #[test]
    fn budgets_use_the_ceiling_and_refuse_unit_prices() {
        assert_eq!(budget("$40k"), Budget::Total(40000.0));
        assert_eq!(budget("$5,000 to $7,000 all in"), Budget::Total(7000.0));
        assert_eq!(budget("$40,000 cash due at order."), Budget::Total(40000.0));
        assert_eq!(budget("1.5M USD"), Budget::Total(1500000.0));
        assert_eq!(budget("$1,500 per laptop"), Budget::PerUnit(1500.0));
        assert_eq!(budget("$40/month"), Budget::Unclear);
        assert_eq!(budget("to be agreed"), Budget::Unclear);
    }

    #[test]
    fn sheets_give_one_option_per_row() {
        let found = read_one("quotes.csv", ".csv",
            "Team laptops\nSupplier,Item,Qty,Unit price (USD),Shipping,Warranty (months),RAM (GB),Lead time,Valid until\nNorthwind,\"Pro 14, grey\",12,\"$1,450.00\",Included,36,32,2-3 weeks,2027-01-31\nContoso,Air 13,12,1290,TBD,1 year,16,5 days,\n");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0]["quote_subtotal"], 17400.0);
        assert_eq!(found[0]["name"], "Pro 14, grey");
        assert_eq!((&found[0]["shipping_cost"], &found[0]["warranty_years"]), (&json!(0.0), &json!(3.0)));
        assert_eq!((&found[0]["lead_time_business_days"], &found[0]["specifications"]["system_ram_gb"]), (&json!(15.0), &json!(32.0)));
        assert_eq!((&found[1]["shipping_cost"], &found[1]["quote_valid_until"]), (&Value::Null, &Value::Null));
        assert_eq!((&found[0]["currency"], &found[0]["source_locator"]), (&json!("USD"), &json!("row 3")));
    }

    #[test]
    fn suppliers_may_run_across_the_top() {
        let found = read_one("compare.xlsx", ".xlsx",
            "## Sheet1\n|  | Northwind | Contoso |\n| --- | --- | --- |\n| Price | 900 | 850 |\n| Shipping | 20 | NaN |\n| Colour | red | blue |\n");
        assert_eq!(found.len(), 2);
        assert_eq!((&found[1]["vendor"], &found[1]["quote_subtotal"], &found[1]["shipping_cost"]), (&json!("Contoso"), &json!(850.0), &Value::Null));
        assert_eq!(found[0]["specifications"]["colour"], "red");
    }

    #[test]
    fn line_items_are_added_and_checked_against_the_total() {
        let quote = |total: &str| format!("Supplier: Fabrikam\nQuote date: 2026-12-01\n\n| Item | Qty | Unit price | Amount |\n| --- | --- | --- | --- |\n| Desk | 10 | 400.00 | 4,000.00 |\n| Arm | 10 | 90.00 | 900.00 |\n| Shipping | | | 150.00 |\n| Sales tax | | | 306.25 |\n| Total | | | {total} |\n");
        let found = &read_one("fabrikam.pdf", ".pdf", &quote("5,356.25"))[0];
        assert_eq!((&found["quote_subtotal"], &found["shipping_cost"], &found["sales_tax_estimate"]), (&json!(4900.0), &json!(150.0), &json!(306.25)));
        assert_eq!((&found["name"], &found["quantity"]), (&json!("Desk and 1 more"), &json!(10.0)));
        assert_eq!(found["quote_questions"], json!([]));
        // An unexplained difference raises the cost and becomes a question.
        let found = &read_one("fabrikam.pdf", ".pdf", &quote("5,606.25"))[0];
        assert_eq!(found["other_acquisition_cost"], 250.0);
        assert!(text(&found["quote_questions"][0]).contains("5,356.25") && text(&found["quote_questions"][0]).contains("5,606.25"));
    }

    const FLOWED: &str = "Harbor Computers\n\n210 Quay Street\nsales desk\n\nQuotation HC-2207\n\nDate: December 28, 2026\n\nDescription\n\nQty Unit price\n\nAmount\n\nTravelBook 14 laptop, 16 GB RAM, 512 GB SSD, 1.3 kg\n\n12\n\n$1,190.00 $14,280.00\n\nSubtotal\n\nShipping\n\nSales tax\n\nTotal\n\n$14,280.00\n\n$120.00\n\n$1,071.00\n\n$15,471.00\n\nDelivery: 10 business days after order. Warranty: 3 years on-site. Payment terms: Net 30.\nThis quote is valid for 30 days.\n";

    #[test]
    fn a_pdf_that_lost_its_columns_is_read_when_the_sums_prove_it() {
        let found = &read_one("harbor.pdf", ".pdf", FLOWED)[0];
        assert_eq!((&found["vendor"], &found["quantity"], &found["unit_price"]), (&json!("Harbor Computers"), &json!(12.0), &json!(1190.0)));
        assert_eq!((&found["quote_subtotal"], &found["shipping_cost"], &found["sales_tax_estimate"]), (&json!(14280.0), &json!(120.0), &json!(1071.0)));
        assert_eq!((&found["lead_time_business_days"], &found["warranty_years"], &found["quote_valid_until"]), (&json!(10.0), &json!(3.0), &json!("2027-01-27")));
        assert_eq!((&found["specifications"]["system_ram_gb"], &found["specifications"]["storage_tb"]), (&json!(16.0), &json!(0.512)));
        assert_eq!(found["quote_questions"], json!([]));
        // One line per row reads the same.
        let rows = "Harbor Computers\nQuote 7\nDesk 10 $400.00 $4,000.00\nLamp 5 $20.00 $100.00\nShipping $50.00\nTotal $4,150.00\n";
        let found = &read_one("rows.pdf", ".pdf", rows)[0];
        assert_eq!((&found["name"], &found["quote_subtotal"], &found["shipping_cost"]), (&json!("Desk and 1 more"), &json!(4100.0), &json!(50.0)));
    }

    #[test]
    fn a_photographed_quote_is_read_from_its_recognized_table() {
        let text = html_tables("# Harbor Computers\n\n## Quotation HC-2207\n\nValid until: January 22, 2027\n\n<table>\n<thead><tr><th>Description</th><th>Qty</th><th>Unit price</th><th>Amount</th></tr></thead>\n<tbody><tr><td>TravelBook 14 &amp; dock, 16 GB RAM</td><td>12</td><td>$1,190.00</td><td>$14,280.00</td></tr>\n<tr><td colspan=\"3\">Shipping</td><td>$120.00</td></tr><tr><td colspan=\"3\">Total</td><td>$14,400.00</td></tr></tbody></table>\n\nDelivery: 10 business days after order.");
        let found = &read_one("harbor.png", ".png", &text)[0];
        assert_eq!((&found["vendor"], &found["name"]), (&json!("Harbor Computers"), &json!("TravelBook 14 & dock, 16 GB RAM")));
        assert_eq!((&found["quantity"], &found["quote_subtotal"], &found["shipping_cost"]), (&json!(12.0), &json!(14280.0), &json!(120.0)));
        assert_eq!(found["quote_questions"], json!([]));
    }

    #[test]
    fn amounts_that_do_not_add_up_are_never_paired() {
        for (from, to) in [("$15,471.00", "$15,971.00"), ("$1,190.00 $14,280.00", "$1,190.00 $14,820.00"), ("\n\n$120.00", "")] {
            let changed = FLOWED.replace(from, to);
            let result = read(&[document("harbor.pdf", ".pdf", &changed)], &[], &Value::Null, &Value::Null, true);
            assert_eq!(result["candidates"], json!([]), "{to}");
            assert_eq!(result["files"][0]["used_as"], "Not compared");
        }
    }

    #[test]
    fn models_offered_side_by_side_stay_separate() {
        let found = read_one("summit.pdf", ".pdf",
            "Summit IT\nQuote S-19, valid until January 15, 2027\n| Model | RAM | Unit price | Shipping | Warranty |\n| --- | --- | --- | --- | --- |\n| Note A | 8 GB | $890.00 | $95.00 | 1 year |\n| Note B | 16 GB | $1,240.00 | $95.00 | 2 years |\n");
        assert_eq!(found.len(), 2);
        assert_eq!((&found[1]["vendor"], &found[1]["name"], &found[1]["unit_price"]), (&json!("Summit IT"), &json!("Note B"), &json!(1240.0)));
        assert_eq!((&found[1]["quote_valid_until"], &found[1]["specifications"]["system_ram_gb"]), (&json!("2027-01-15"), &json!(16.0)));
    }

    #[test]
    fn a_heading_names_the_supplier_only_on_a_quote() {
        let name = |text: &str| read_one("q.txt", ".txt", text).first().map(|c| c["vendor"].clone());
        assert_eq!(name("Quote from Summit IT\nItem: Laptop\nPrice: $900\n"), Some(json!("Summit IT")));
        assert_eq!(name("Summit IT - Quotation\nItem: Laptop\nPrice: $900\n"), Some(json!("Summit IT")));
        assert_eq!(name("QUOTATION\nSummit IT Inc.\nItem: Laptop\nPrice: $900\n"), Some(json!("Summit IT Inc.")));
        assert_eq!(name("Meeting notes\nThe quote was high.\nItem: Laptop\nPrice: $900\n"), None);
        assert_eq!(name("Quote 12\nTo: Contoso\nItem: Laptop\nPrice: $900\n"), None);
    }

    #[test]
    fn delivery_time_is_not_a_delivery_charge() {
        let found = |line: &str| read_one("q.txt", ".txt", &format!("Supplier: Litware\nPrice: $980\n{line}\n"))[0].clone();
        let days = found("Delivery: 10 business days");
        assert_eq!((&days["shipping_cost"], &days["lead_time_business_days"]), (&Value::Null, &json!(10.0)));
        assert_eq!(found("Delivery: by January 15, 2027")["delivery_date"], "2027-01-15");
        assert_eq!(found("Delivery: $25 in 3 days")["shipping_cost"], 25.0);
    }

    #[test]
    fn a_total_alone_is_all_in_but_questioned() {
        let found = &read_one("q.txt", ".txt", "Vendor: Litware\nProduct: Scanner\nTotal: $980\nShipping: $30\n")[0];
        assert_eq!((&found["quote_subtotal"], &found["sales_tax_estimate"]), (&json!(950.0), &json!(0.0)));
        assert!(text(&found["quote_questions"][0]).contains("include sales tax"));
    }

    #[test]
    fn prose_is_background_and_says_how_to_be_compared() {
        let result = read(&[document("notes.md", ".md", "Supplier: Fabrikam\nWe liked the demo.")], &[], &Value::Null, &Value::Null, true);
        assert_eq!(result["files"][0]["used_as"], "Background");
        assert!(text(&result["files"][0]["note"]).contains("quotes.csv"));
    }

    #[test]
    fn measures_convert_to_requirement_units() {
        assert_eq!(measure("24 GB GPU memory"), Some(("gpu_vram_gb", 24.0)));
        assert_eq!(measure("512 GB SSD"), Some(("storage_tb", 0.512)));
        assert_eq!(measure("36 months warranty"), Some(("warranty_years", 3.0)));
        assert_eq!(measure("64 GB RAM and 2 TB SSD"), None);
        assert_eq!(measure("quiet"), None);
    }
}
