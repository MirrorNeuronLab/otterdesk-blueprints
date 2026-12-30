//! What the comparison means for the reader: the pick and why, what could change it, when to
//! decide and what to ask each supplier. Every sentence comes from calculated values.
//! Supplier drafts never mention the budget, other suppliers or their prices.
use crate::py::{self, Obj, list, text, truthy};
use crate::quotes;
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use serde_json::{Value, json};

const MAX_SUPPLIERS: usize = 12;
const MAX_QUESTIONS: usize = 8;

pub fn money(x: f64, code: &str) -> String {
    format!("{code} {}", py::grouped(x, 2))
}

fn plain(x: f64) -> String {
    py::format_g(x, 12)
}

fn weekend(day: NaiveDate) -> bool {
    matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
}

/// Move by business days; public holidays are not known here.
pub fn business_days(from: NaiveDate, days: i64) -> NaiveDate {
    let step = Duration::days(days.signum());
    let (mut day, mut left) = (from, days.abs().min(5000));
    while left > 0 {
        day += step;
        if !weekend(day) {
            left -= 1;
        }
    }
    day
}

fn property(inputs: &Value) -> bool {
    matches!(inputs["purchase_type"].as_str(), Some("property" | "rental_property"))
}

/// A requirement in words, such as `at least 64 GB RAM`.
pub fn requirement(key: &str, required: &Value, code: &str) -> String {
    let amount = |v: &Value| py::to_float(v).map(plain).unwrap_or_else(|| text(v));
    match key {
        "budget" => return format!("your budget of {}", py::to_float(required).map(|x| money(x, code)).unwrap_or_else(|| text(required))),
        "landed_cost_inputs_present" => return "a price".into(),
        "quote_current" => return "a quote that is still valid".into(),
        "currency_matches" => return format!("a price in {code}"),
        "needed_by" => return format!("delivery by {}", text(required)),
        "available_for_purchase_required" => return "current availability".into(),
        _ if key.starts_with("must_have_") => return text(required),
        _ => {}
    }
    if let Some(name) = key.strip_suffix("_required") {
        return format!("{}{}", if truthy(required) { "" } else { "no " }, name.replace('_', " "));
    }
    let (bound, name) = match (key.strip_prefix("min_"), key.strip_prefix("max_")) {
        (Some(name), _) => ("at least", name),
        (_, Some(name)) => ("at most", name),
        _ => return format!("{}: {}", key.replace('_', " "), text(required)),
    };
    let size = py::to_float(required);
    if let Some(gb) = size.filter(|x| name == "storage_tb" && *x < 1.0) {
        return format!("{bound} {} GB storage", plain(gb * 1000.0));
    }
    if name == "warranty_years" {
        return format!("{bound} {} year{} of warranty", amount(required), if size == Some(1.0) { "" } else { "s" });
    }
    let (unit, name) = match name {
        "gpu_vram_gb" => (" GB", "GPU memory".to_string()),
        "system_ram_gb" => (" GB", "RAM".into()),
        "storage_tb" => (" TB", "storage".into()),
        "lead_time_business_days" => (" business days", "of lead time".into()),
        other => ("", other.replace('_', " ")),
    };
    format!("{bound} {}{unit} {name}", amount(required))
}

/// The supplier and the item, without saying either twice.
pub fn option_name(comparison: &Value) -> String {
    let label = text(py::or(&comparison["label"], &comparison["candidate_id"]));
    let vendor = py::text_or_empty(&comparison["vendor"]);
    if vendor.is_empty() || label.to_lowercase().contains(&vendor.to_lowercase()) { label } else { format!("{label} ({vendor})") }
}

fn and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

struct Option_<'a> {
    row: &'a Value,
    id: String,
    name: String,
    eligible: bool,
    price: Option<f64>,
    upfront: Option<f64>,
    lifetime: Option<f64>,
    not_quoted: Vec<String>,
    not_met: Vec<String>,
    not_stated: Vec<String>,
}

fn read_option<'a>(row: &'a Value, code: &str, property: bool) -> Option_<'a> {
    let priced = if property { !row["asking_price"].is_null() } else { row["price_stated"] == true };
    let value = |v: &Value| py::to_float(v).filter(|_| priced);
    let (mut not_met, mut not_stated) = (vec![], vec![]);
    if property {
        for (key, passed) in py::dict(&row["hard_constraint_checks"]) {
            if passed != true {
                not_met.push(key.replace('_', " "));
            }
        }
    }
    for item in list(&row["requirement_results"]) {
        let words = requirement(&text(&item["key"]), &item["required"], code);
        match item["result"].as_str() {
            Some("not_met") => not_met.push(words),
            // The price comes first: nothing else settles an option without one.
            Some("not_stated") if item["key"] == "landed_cost_inputs_present" => not_stated.insert(0, words),
            Some("not_stated") => not_stated.push(words),
            _ => {}
        }
    }
    Option_ {
        row,
        id: text(&row["candidate_id"]),
        name: option_name(row),
        eligible: truthy(&row["hard_constraints_passed"]),
        price: if property { value(&row["asking_price"]) } else { value(&row["tco"]["base_purchase_price"]) },
        upfront: value(&row["known_upfront_cost"]),
        lifetime: if property {
            value(&row["known_five_year_cost_before_financing_utilities_and_resale"])
        } else {
            value(&row["tco"]["risk_adjusted_npv_tco"])
        },
        not_quoted: if priced { list(&row["costs_not_quoted"]).iter().map(text).collect() } else { vec![] },
        not_met,
        not_stated,
    }
}

impl Option_<'_> {
    fn status(&self) -> &'static str {
        if self.eligible {
            "Met"
        } else if self.not_met.is_empty() {
            "Needs evidence"
        } else {
            "Unmet"
        }
    }

    /// One line on what holds this option back, or what is still open on it.
    fn note(&self) -> String {
        let mut parts = vec![];
        if !self.not_met.is_empty() {
            parts.push(format!("Misses: {}", and(&self.not_met)));
        }
        if !self.not_stated.is_empty() {
            parts.push(format!("Not stated: {}", and(&self.not_stated)));
        }
        if !self.not_quoted.is_empty() {
            parts.push(format!("Not quoted: {}", and(&self.not_quoted)));
        }
        if parts.is_empty() { "Meets every checked requirement".into() } else { parts.join(". ") }
    }

    /// How the upfront cost moves for each unit of price: tax scales it when tax is estimated.
    fn tax_factor(&self) -> f64 {
        if self.row["tax_basis"] == "estimated" { 1.0 + py::to_float(&self.row["tax_rate"]).unwrap_or(0.0) } else { 1.0 }
    }

    fn valid_until(&self) -> Option<NaiveDate> {
        quotes::date(&py::text_or_empty(&self.row["quote_valid_until"]))
    }
}

/// Price reduction the runner-up needs, counting the resale value a lower price also lowers.
fn price_cut(next: &Option_, gap: f64) -> Option<f64> {
    let method = &next.row["tco_methodology"];
    let n = |k: &str| py::to_float(&method[k]).unwrap_or(0.0);
    let resale = n("residual_value_percent") / (1.0 + n("discount_rate")).powf(n("horizon_years"));
    let slope = next.tax_factor() - resale;
    let cut = gap / slope;
    (slope > 0.0 && next.price.is_some_and(|p| cut < p)).then_some(cut)
}

/// The option that wins under each named cost scenario, when it is not the pick.
fn scenario_changes(eligible: &[&Option_]) -> Vec<String> {
    let lead = eligible[0];
    let scenarios = list(&lead.row["scenario_analysis"]);
    let mut out = vec![];
    for (index, scenario) in scenarios.iter().enumerate() {
        let cost = |o: &Option_| py::to_float(&o.row["scenario_analysis"][index]["risk_adjusted_npv_tco"]);
        let winner = eligible.iter().filter_map(|o| cost(o).map(|c| (c, *o))).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, winner)) = winner.filter(|(low, w)| w.id != lead.id && cost(lead).is_some_and(|c| *low < c)) {
            out.push(format!("{} becomes cheapest in the \"{}\" scenario.", winner.name, text(&scenario["name"])));
        }
    }
    if out.is_empty() && !scenarios.is_empty() {
        out.push(format!("The pick stays the same in all {} cost scenarios.", scenarios.len()));
    }
    out
}

/// Questions one option leaves open for its supplier.
fn questions(option: &Option_, inputs: &Value, code: &str) -> Vec<String> {
    let row = option.row;
    let mut out: Vec<String> = list(&row["quote_questions"]).iter().map(text).collect();
    if option.price.is_none() {
        let units = py::to_float(&inputs["quantity"]).filter(|q| *q > 1.0).map(|q| format!(" for {} units", plain(q))).unwrap_or_default();
        out.push(format!("What is your price{units}, and what does it include?"));
    }
    let needed = &inputs["needed_by"];
    let (mut confirm, mut offer): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for item in list(&row["requirement_results"]) {
        let (key, result) = (text(&item["key"]), text(&item["result"]));
        let words = requirement(&key, &item["required"], code);
        out.extend(match (key.as_str(), result.as_str()) {
            (_, "met") | ("landed_cost_inputs_present", _) => None,
            ("budget", "not_met") => Some("Is this your best price, including any volume discount?".to_string()),
            ("budget", _) => None,
            ("quote_current", _) => Some(format!("Your quote was valid until {}. Can you reissue it?", text(&row["quote_valid_until"]))),
            ("currency_matches", _) => Some(format!("Can you quote in {code}?")),
            ("needed_by", _) => Some(format!("Can you deliver by {}?", text(needed))),
            ("available_for_purchase_required", _) => Some("Is it in stock, and when could you ship it?".into()),
            (_, "not_stated") => {
                confirm.push(words);
                None
            }
            _ => {
                offer.push(words);
                None
            }
        });
    }
    if !offer.is_empty() {
        out.push(format!("Do you offer a version with {}?", and(&offer)));
    }
    if !confirm.is_empty() {
        out.push(format!("Can you confirm that it meets this: {}?", confirm.join("; ")));
    }
    if option.price.is_none() || option.not_quoted.iter().any(|c| c == "shipping") {
        out.push("What is the total delivery cost?".into());
    }
    if option.not_quoted.iter().any(|c| c == "sales tax") {
        out.push("What sales tax applies, if any?".into());
    }
    if truthy(needed) && row["delivery_estimate"].is_null() && !out.iter().any(|q| q.contains("deliver by")) {
        out.push(format!("Can you deliver by {}?", text(needed)));
    }
    if row["warranty_years"].is_null() && !out.iter().any(|q| q.contains("warranty")) {
        out.push("What warranty and support are included?".into());
    }
    if !truthy(&row["quote_valid_until"]) {
        out.push("How long is your price valid?".into());
    }
    let mut out = py::unique_strings(out);
    out.truncate(MAX_QUESTIONS);
    out
}

/// A message to paste into an email. Nothing is sent.
pub fn draft(supplier: &str, subject: &str, questions: &[String]) -> String {
    let numbered: Vec<String> = questions.iter().enumerate().map(|(i, q)| format!("{}. {q}", i + 1)).collect();
    format!("Hello {supplier},\n\nBefore we decide on {subject}, could you please help with the following?\n\n{}\n\nPlease reply with an updated written quote. Thank you.",
        numbered.join("\n"))
}

fn supplier_questions(options: &[Option_], inputs: &Value, code: &str) -> Vec<Value> {
    let mut groups: Vec<(String, Vec<&Option_>)> = vec![];
    for option in options {
        let vendor = py::text_or_empty(&option.row["vendor"]);
        let supplier = if vendor.is_empty() { option.name.clone() } else { vendor };
        match groups.iter_mut().find(|(name, _)| name.to_lowercase() == supplier.to_lowercase()) {
            Some((_, members)) => members.push(option),
            None => groups.push((supplier, vec![option])),
        }
    }
    groups
        .into_iter()
        .take(MAX_SUPPLIERS)
        .filter_map(|(supplier, members)| {
            let label = |o: &Option_| text(py::or(&o.row["label"], &o.row["candidate_id"]));
            let several = members.len() > 1;
            let asked: Vec<String> = members
                .iter()
                .flat_map(|o| questions(o, inputs, code).into_iter().map(|q| if several { format!("{}: {q}", label(o)) } else { q }).collect::<Vec<_>>())
                .collect();
            let subject = members.iter().map(|o| label(o)).collect::<Vec<_>>();
            (!asked.is_empty()).then(|| json!({"supplier": supplier, "candidate_ids": members.iter().map(|o| o.id.clone()).collect::<Vec<_>>(),
                "questions": asked, "draft": draft(&supplier, &and(&subject), &asked)}))
        })
        .collect()
}

/// The request as it was read, so a wrong reading is easy to spot.
fn understood(inputs: &Value, request: &Value, code: &str) -> Vec<Value> {
    let inferred = list(&request["inferred_fields"]);
    let mut rows = vec![];
    let mut put = |field: &str, label: &str, value: String| {
        let how = if inferred.iter().any(|f| f == field) { "Read from your description" } else { "" };
        rows.push(json!({"label": label, "value": value, "note": how}));
    };
    let buying = py::text_or_empty(&inputs["item_description"]);
    put("item_description", "Buying", if py::chars(&buying) > 300 { format!("{}…", py::cut(&buying, 299)) } else { buying });
    if let Some(q) = py::to_float(&inputs["quantity"]) {
        put("quantity", "Quantity", plain(q));
    }
    put("budget", "All-in budget", py::to_float(&inputs["budget"]).map(|b| money(b, code)).unwrap_or_else(|| "Not set, so no option was checked against one".into()));
    if truthy(&inputs["needed_by"]) {
        put("needed_by", "Needed by", text(&inputs["needed_by"]));
    }
    let (words, checked): (Vec<_>, Vec<_>) = py::dict(&inputs["constraints"])
        .into_iter()
        .filter(|(_, v)| !v.is_null() && v != "")
        .partition(|(k, _)| k.starts_with("must_have_"));
    let say = |items: Vec<(String, Value)>| items.iter().map(|(k, v)| requirement(k, v, code)).collect::<Vec<_>>().join("; ");
    put("constraints", "Must-haves checked", if checked.is_empty() { "None".into() } else { say(checked) });
    if !words.is_empty() {
        put("", "Must-haves to confirm with suppliers", say(words));
    }
    if truthy(&inputs["priorities"]) {
        put("", "Priorities (not scored)", list(&inputs["priorities"]).iter().map(text).collect::<Vec<_>>().join("; "));
    }
    put("", "Compared as of", text(&request["as_of"]));
    rows
}

pub fn market(state: &Value) -> Value {
    let (inputs, request) = (&state["inputs"], &state["request"]);
    let property = property(inputs);
    let code = text(py::or(&state["comparison_currency"], &json!("USD")));
    let options: Vec<Option_> = list(&state["candidate_comparisons"]).iter().map(|c| read_option(c, &code, property)).collect();
    let eligible: Vec<&Option_> = options.iter().filter(|o| o.eligible).collect();
    let years = if property { 5.0 } else {
        options.first().and_then(|o| py::to_float(&o.row["tco_methodology"]["horizon_years"])).unwrap_or(3.0)
    };
    let span = format!("{} year{}", plain(years), if years == 1.0 { "" } else { "s" });
    let cash = |x: f64| money(x, &code);
    let as_of = quotes::date(&text(&request["as_of"]));
    let (mut reasons, mut changes): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let mut decide_by = Value::Null;
    let mut closest = Value::Null;
    let (status, headline) = if let Some(lead) = eligible.first() {
        let row = lead.row;
        if let Some(upfront) = lead.upfront {
            let tax = match row["tax_basis"].as_str() {
                Some("estimated") => format!(" This includes sales tax estimated at {}%.", plain(py::round2(py::to_float(&row["tax_rate"]).unwrap_or(0.0) * 100.0))),
                _ => String::new(),
            };
            let open = if lead.not_quoted.is_empty() { String::new() } else { format!(", before {}, which the supplier has not quoted", and(&lead.not_quoted)) };
            reasons.push(format!("Upfront cost is {}{open}.{tax}", cash(upfront)));
            if let Some(budget) = py::to_float(&inputs["budget"]) {
                reasons.push(format!("That is {} under your budget of {}.", cash(budget - upfront), cash(budget)));
            }
        }
        let next = eligible.get(1).copied();
        if let Some((next, gap)) = next.and_then(|n| Some((n, n.lifetime? - lead.lifetime?))) {
            reasons.push(if gap < 0.005 {
                format!("It costs the same as {} over {span}, so compare terms and fit.", next.name)
            } else {
                format!("It costs {} less than {} over {span}.", cash(gap), next.name)
            });
            if let Some(extra) = lead.upfront.zip(next.upfront).map(|(a, b)| a - b).filter(|d| *d >= 0.01) {
                reasons.push(format!("It needs {} more upfront than {}.", cash(extra), next.name));
            }
            if !lead.not_quoted.is_empty() {
                changes.push(format!("{} has not quoted {}. It stays cheapest unless that adds more than {}.",
                    lead.name, and(&lead.not_quoted), cash(gap / lead.tax_factor())));
            }
            if let Some(cut) = price_cut(next, gap).filter(|_| !property && gap >= 0.005) {
                let share = next.price.filter(|p| *p > 0.0).map(|p| format!(" ({}%)", plain(py::round_to(cut / p * 100.0, 1)))).unwrap_or_default();
                changes.push(format!("{} would need to cut its price by {}{share} to match.", next.name, cash(cut)));
            }
        }
        let cheaper = options.iter().filter(|o| !o.eligible && o.upfront.zip(lead.upfront).is_some_and(|(a, b)| a < b));
        if let Some(other) = cheaper.min_by(|a, b| a.upfront.unwrap_or(0.0).total_cmp(&b.upfront.unwrap_or(0.0))) {
            if other.not_met.is_empty() {
                changes.push(format!("{} is cheaper upfront at {}, and could qualify if it confirms {}.",
                    other.name, cash(other.upfront.unwrap_or(0.0)), and(&other.not_stated)));
            } else {
                reasons.push(format!("{} is cheaper upfront at {}, but misses: {}.", other.name, cash(other.upfront.unwrap_or(0.0)), and(&other.not_met)));
            }
        }
        if eligible.len() > 1 {
            changes.extend(scenario_changes(&eligible));
        }
        let mut dates = vec![];
        if let Some(valid) = lead.valid_until() {
            dates.push((valid, "the quote expires after that day".to_string()));
        }
        if let (Some(needed), Some(days)) = (quotes::date(&py::text_or_empty(&inputs["needed_by"])), py::to_float(&row["lead_time_business_days"])) {
            dates.push((business_days(needed, -(days as i64)), format!("order by then to have it by {needed}")));
        }
        if let Some((day, why)) = dates.into_iter().filter(|(d, _)| as_of.is_none_or(|t| *d >= t)).min_by_key(|(d, _)| *d) {
            decide_by = json!({"date": day.to_string(), "reason": why});
        }
        // Requirements in free words are asked, not checked, so the claim stays limited to the rest.
        let open = !lead.not_stated.is_empty();
        let needs = if open { "the requirements I could check" } else { "your requirements" };
        let headline = match (options.len(), eligible.len()) {
            (1, _) => format!("{} meets {needs}, but there is nothing to compare it with.", lead.name),
            (n, 1) => format!("{} is the only one of {n} options that meets {needs}.", lead.name),
            _ => format!("{} costs the least over {span} of the {} options that meet {needs}.", lead.name, eligible.len()),
        };
        if open {
            reasons.insert(0, format!("The quote does not confirm this must-have: {}. Ask before you choose it.", and(&lead.not_stated)));
        }
        ("ready", headline)
    } else if options.is_empty() {
        reasons.push("No file held a supplier and a price that could be read.".into());
        reasons.push("Add a quotes.csv with Supplier, Item and Price columns, or quotes as PDF, Word or Excel files, then start a new run.".into());
        ("no_options", "There are no priced options to compare yet.".into())
    } else {
        let near = options
            .iter()
            .min_by(|a, b| {
                (a.not_met.len(), a.not_stated.len()).cmp(&(b.not_met.len(), b.not_stated.len()))
                    .then(a.lifetime.unwrap_or(f64::MAX).total_cmp(&b.lifetime.unwrap_or(f64::MAX)))
            })
            .expect("options");
        closest = json!({"candidate_id": near.id, "option": near.name, "not_met": near.not_met, "not_stated": near.not_stated});
        let count = |n: usize| if n == options.len() { "All".to_string() } else { n.to_string() };
        let (unpriced, missed) = (options.iter().filter(|o| o.price.is_none()).count(), options.iter().filter(|o| !o.not_met.is_empty()).count());
        if unpriced > 0 {
            reasons.push(format!("{} of the {} options have no price yet.", count(unpriced), options.len()));
        }
        if missed > 0 {
            reasons.push(format!("{} of the {} options miss a requirement.", count(missed), options.len()));
        }
        reasons.push("Get the answers below, add them to your quotes and start a new run.".into());
        if near.not_met.is_empty() {
            ("needs_information", format!("No option is ready to choose. {} is closest and still has to state {}.", near.name, and(&near.not_stated)))
        } else {
            ("no_match", format!("No option meets every requirement. {} comes closest, but misses: {}.", near.name, and(&near.not_met)))
        }
    };
    if truthy(&state["options_omitted"]) {
        changes.push(format!("{} more options were found than can be compared at once. Split the list to see them.", text(&state["options_omitted"])));
    }
    let rows: Vec<Value> = options.iter().map(|o| {
        let number = |x: Option<f64>| x.map(py::float).unwrap_or(Value::Null);
        json!({"candidate_id": o.id, "option": o.name, "supplier": o.row["vendor"], "status": o.status(), "price": number(o.price),
            "upfront_cost": number(o.upfront), "lifetime_cost": number(o.lifetime), "not_met": o.not_met, "not_stated": o.not_stated,
            "not_quoted": o.not_quoted, "note": o.note(), "delivery_estimate": o.row["delivery_estimate"],
            "valid_until": o.row["quote_valid_until"], "source": o.row["source_ref"], "source_locator": o.row["source_locator"]})
    }).collect();
    json!({
        "schema_version": "otterdesk.procurement.decision_support.v1", "status": status, "headline": headline, "currency": code,
        "reasons": reasons, "what_could_change": changes, "decide_by": decide_by, "closest_option": closest,
        "lifetime_label": format!("{}-year cost", plain(years)), "options": rows,
        "supplier_questions": if property { vec![] } else { supplier_questions(&options, inputs, &code) },
        "request_as_read": understood(inputs, request, &code), "reading_notes": list(&request["notes"]),
        "files": list(&state["quote_files"]),
    })
}

fn cents(value: &Value) -> Option<f64> {
    py::to_float(value)
}

/// The same help for a structured quote case, from its assessed packet.
pub fn case(packet: &Value) -> Value {
    let requirements = &packet["requirements"];
    let code = py::text_or_empty(&requirements["currency"]);
    let outcomes = list(&packet["quote_outcomes"]);
    let title = {
        let t = py::text_or_empty(&requirements["title"]);
        if t.is_empty() { "this purchase".to_string() } else { t }
    };
    let name = |o: &Value| text(py::or(&o["supplier_name"], &o["supplier_id"]));
    let (mut reasons, mut changes): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let mut decide_by = Value::Null;
    let required_by = &requirements["delivery_required_by"];
    if let Some(lead) = outcomes.iter().find(|o| !o["supplier_id"].is_null() && o["supplier_id"] == packet["selected_supplier_id"]) {
        let cost = &lead["cost"];
        if let (Some(cap), Some(cash)) = (cents(&requirements["cash_cap"]), cents(&cost["cash_due_at_order"])) {
            reasons.push(format!("Cash due at order is {} under your {} cap.", money(cap - cash, &code), money(cap, &code)));
        }
        let horizon = |o: &Value| cents(&o["cost"]["known_cost_over_comparison_horizon"]);
        let next = outcomes.iter().filter(|o| truthy(&o["comparable"]) && o["supplier_id"] != lead["supplier_id"])
            .filter_map(|o| horizon(o).map(|c| (c, o))).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((gap, next)) = next.zip(horizon(lead)).map(|((c, o), ours)| (c - ours, o)).filter(|(g, _)| *g >= 0.01) {
            changes.push(format!("{} would need to lower its total by {} to match.", name(next), money(gap, &code)));
        }
        if truthy(required_by) && lead["delivery"]["status"] != "PASS" {
            changes.push(format!("{} has not confirmed delivery by {}.", name(lead), text(required_by)));
        }
        if let Some(day) = quotes::date(&py::text_or_empty(&lead["quote_expires"])) {
            decide_by = json!({"date": day.to_string(), "reason": format!("the {} quote is valid until then", name(lead))});
        }
    }
    let mut asks = vec![];
    for outcome in outcomes {
        let mut asked: Vec<String> = vec![];
        if outcome["outcome"] != "RECEIVED" {
            asked.push(format!("Can you send a written quote for {title}, including delivery, tax and support?"));
        } else {
            if outcome["validity"] == "EXPIRED" {
                asked.push(format!("Your quote was valid until {}. Can you reissue it?", text(&outcome["quote_expires"])));
            } else if outcome["validity"] == "UNKNOWN" {
                asked.push("How long is your quote valid?".into());
            }
            for item in list(&outcome["cost"]["unknown_or_unquantified_cost_items"]) {
                asked.extend(match item.as_str() {
                    Some("unit_price") => Some("What is your unit price?".to_string()),
                    Some("shipping") => Some("What is the total delivery cost?".into()),
                    Some("tax") => Some("What sales tax applies, if any?".into()),
                    Some("required_support") => Some("What does the required support cost, and when is it billed?".into()),
                    _ => None,
                });
            }
            for (key, result) in py::dict(&outcome["fit"]["checks"]) {
                let wanted = if key == "quantity" { &requirements["quantity"] } else { &requirements["mandatory"][&key] };
                if result != "PASS" {
                    asked.push(format!("Can you quote {} of at least {}?", key.replace('_', " "), text(wanted)));
                }
            }
            if truthy(required_by) && outcome["delivery"]["status"] != "PASS" {
                asked.push(format!("Can you deliver by {}?", text(required_by)));
            }
        }
        if !asked.is_empty() {
            let supplier = name(outcome);
            asks.push(json!({"supplier": supplier, "candidate_ids": [outcome["supplier_id"]], "questions": asked, "draft": draft(&supplier, &title, &asked)}));
        }
    }
    json!({
        "schema_version": "otterdesk.procurement.decision_support.v1", "currency": code, "reasons": reasons, "what_could_change": changes,
        "decide_by": decide_by, "supplier_questions": asks,
    })
}

/// `quote_comparison.csv`: one row per option for a spreadsheet.
pub fn comparison_csv(artifact: &Value) -> String {
    let mut rows: Vec<Vec<Value>> = vec![];
    if artifact["procurement_case"].is_object() {
        rows.push(["Supplier", "Status", "Cash due at order", "Known cost over the term", "Currency", "Quote valid until", "Source"].map(Value::from).to_vec());
        for o in list(&artifact["procurement_case"]["quote_outcomes"]) {
            rows.push(vec![py::or(&o["supplier_name"], &o["supplier_id"]).clone(), if truthy(&o["comparable"]) { "Comparable" } else { "Not comparable" }.into(),
                o["cost"]["cash_due_at_order"].clone(), o["cost"]["known_cost_over_comparison_horizon"].clone(), o["cost"]["currency"].clone(),
                o["quote_expires"].clone(), list(&o["evidence_refs"]).iter().map(text).collect::<Vec<_>>().join(", ").into()]);
        }
    } else {
        let support = &artifact["decision_support"];
        let label = text(py::or(&support["lifetime_label"], &json!("Lifetime cost")));
        rows.push(vec!["Option".into(), "Supplier".into(), "Status".into(), "Price".into(), "Upfront cost".into(), label.into(), "Currency".into(),
            "Quote valid until".into(), "Estimated delivery".into(), "Notes".into(), "Source".into()]);
        for o in list(&support["options"]) {
            let mut row = vec![o["option"].clone(), o["supplier"].clone(), status_words(o).into()];
            row.extend(["price", "upfront_cost", "lifetime_cost"].map(|k| o[k].clone()));
            row.push(support["currency"].clone());
            row.extend(["valid_until", "delivery_estimate", "note"].map(|k| o[k].clone()));
            row.push(source(o).into());
            rows.push(row);
        }
    }
    rows.iter().map(|r| r.iter().map(csv_cell).collect::<Vec<_>>().join(",") + "\r\n").collect()
}

pub fn source(option: &Value) -> String {
    let file = py::text_or_empty(&option["source"]);
    let at = py::text_or_empty(&option["source_locator"]);
    let file = file.strip_prefix("local:").unwrap_or(&file).to_string();
    if at.starts_with("row") || at.starts_with("column") { format!("{file}, {at}") } else { file }
}

pub fn status_words(option: &Value) -> &'static str {
    match option["status"].as_str() {
        Some("Met") if truthy(&option["not_stated"]) => "Meets what I could check",
        Some("Met") => "Meets requirements",
        Some("Unmet") => "Misses a requirement",
        _ => "Needs information",
    }
}

/// Supplier text must stay text: a spreadsheet runs cells that start like a formula.
fn csv_cell(value: &Value) -> String {
    let mut cell = py::text_or_empty(value);
    if value.is_string() && value.as_str().is_some_and(|s| s.parse::<f64>().is_err()) && cell.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        cell.insert(0, '\'');
    }
    if cell.contains([',', '"', '\n', '\r']) { format!("\"{}\"", cell.replace('"', "\"\"")) } else { cell }
}

/// `supplier_questions.md`: one message per supplier.
pub fn questions_markdown(support: &Value) -> String {
    let asks = list(&support["supplier_questions"]);
    let mut lines = vec!["# Questions for suppliers".to_string(), "".into()];
    if asks.is_empty() {
        lines.push("No open questions came out of this comparison.".into());
    } else {
        lines.push("Drafts to copy and send yourself. Nothing has been sent. They leave out your budget and other suppliers' prices.".into());
    }
    for ask in asks {
        lines.extend(["".into(), format!("## {}", crate::case::escape(&text(&ask["supplier"]))), "".into()]);
        // Indented text stays literal, whatever a supplier's name contains.
        lines.extend(text(&ask["draft"]).lines().map(|l| if l.is_empty() { String::new() } else { format!("    {l}") }));
    }
    lines.push("".into());
    lines.join("\n")
}

/// The slice of this help the report writer may use; supplier drafts and file names stay out.
pub fn for_narrative(support: &Value) -> Value {
    let mut out = Obj::new();
    for key in ["status", "headline", "reasons", "what_could_change", "decide_by"] {
        out.insert(key.into(), support[key].clone());
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn business_days_skip_weekends() {
        let friday = NaiveDate::from_ymd_opt(2027, 1, 8).unwrap();
        assert_eq!(business_days(friday, 1).to_string(), "2027-01-11");
        assert_eq!(business_days(friday, -5).to_string(), "2027-01-01");
        assert_eq!(business_days(friday, 0), friday);
    }

    #[test]
    fn requirements_read_as_words() {
        assert_eq!(requirement("min_system_ram_gb", &json!(64.0), "USD"), "at least 64 GB RAM");
        assert_eq!(requirement("min_warranty_years", &json!(1), "USD"), "at least 1 year of warranty");
        assert_eq!(requirement("min_storage_tb", &json!(0.512), "USD"), "at least 512 GB storage");
        assert_eq!(requirement("max_width_cm", &json!(140.0), "USD"), "at most 140 width cm");
        assert_eq!(requirement("budget", &json!(5000), "EUR"), "your budget of EUR 5,000.00");
        assert_eq!(requirement("local_pickup_required", &json!(true), "USD"), "local pickup");
    }

    #[test]
    fn spreadsheet_cells_never_become_formulas() {
        assert_eq!(csv_cell(&json!("=HYPERLINK(\"x\")")), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(csv_cell(&json!("-12.50")), "-12.50");
        assert_eq!(csv_cell(&json!(-3.5)), "-3.5");
        assert_eq!(csv_cell(&Value::Null), "");
    }
}
