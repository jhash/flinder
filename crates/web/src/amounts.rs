const MAX_AMOUNT: i64 = 1_000_000;

pub fn group_thousands(amount: i64) -> String {
    let digits = amount.unsigned_abs().to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if amount < 0 { "-" } else { "" };
    format!("{sign}{grouped}")
}

pub fn parse_money(text: &str) -> Result<i64, &'static str> {
    let cleaned: String = text
        .trim()
        .trim_start_matches(['$', '€', '£', '¥'])
        .chars()
        .filter(|c| *c != ',' && !c.is_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Err("Enter an amount, like 25.");
    }
    if cleaned.starts_with('-') && cleaned[1..].chars().all(|c| c.is_ascii_digit()) {
        return Err("Can't be negative.");
    }
    if !cleaned.chars().all(|c| c.is_ascii_digit()) {
        return Err("Use whole dollars, like 25.");
    }
    match cleaned.parse::<i64>() {
        Ok(amount) if amount <= MAX_AMOUNT => Ok(amount),
        _ => Err("That's too large."),
    }
}

pub fn currency_symbol(code: &str) -> &str {
    match code {
        "USD" | "CAD" | "AUD" | "NZD" | "MXN" | "SGD" | "HKD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        "JPY" | "CNY" => "¥",
        other => other,
    }
}

pub fn money_in(amount: i64, currency: &str) -> String {
    let symbol = currency_symbol(currency);
    let sign = if amount < 0 { "-" } else { "" };
    let digits = group_thousands(amount.abs());
    if symbol.chars().count() > 1 {
        format!("{sign}{symbol} {digits}")
    } else {
        format!("{sign}{symbol}{digits}")
    }
}

pub fn nudge(text: &str, delta: i64) -> String {
    let current = parse_money(text).unwrap_or(0);
    group_thousands(current.saturating_add(delta).clamp(0, MAX_AMOUNT))
}

pub fn tidy(text: &str) -> String {
    parse_money(text).map_or_else(|_| text.to_string(), group_thousands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_and_steppers_nudge_amounts() {
        assert_eq!(nudge("1,200", 5), "1,205");
        assert_eq!(nudge("995", 10), "1,005");
        assert_eq!(nudge("", 5), "5");
        assert_eq!(nudge("3", -5), "0");
        assert_eq!(nudge("lots", 10), "10");
        assert_eq!(nudge("1000000", 10), "1,000,000");
    }

    #[test]
    fn leaving_a_field_tidies_valid_amounts_only() {
        assert_eq!(tidy("1200"), "1,200");
        assert_eq!(tidy(" $75 "), "75");
        assert_eq!(tidy("12.5"), "12.5");
        assert_eq!(tidy(""), "");
    }

    #[test]
    fn amounts_group_thousands_for_display() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(25), "25");
        assert_eq!(group_thousands(1200), "1,200");
        assert_eq!(group_thousands(1234567), "1,234,567");
        assert_eq!(group_thousands(-1500), "-1,500");
    }

    #[test]
    fn money_parses_what_people_type() {
        assert_eq!(parse_money("75"), Ok(75));
        assert_eq!(parse_money(" 1,200 "), Ok(1200));
        assert_eq!(parse_money("$1,200"), Ok(1200));
        assert_eq!(parse_money("0"), Ok(0));
        assert_eq!(parse_money(""), Err("Enter an amount, like 25."));
        assert_eq!(parse_money("  "), Err("Enter an amount, like 25."));
        assert_eq!(parse_money("-5"), Err("Can't be negative."));
        assert_eq!(parse_money("12.50"), Err("Use whole dollars, like 25."));
        assert_eq!(parse_money("lots"), Err("Use whole dollars, like 25."));
        assert_eq!(
            parse_money("99999999999999999999"),
            Err("That's too large.")
        );
        assert_eq!(parse_money("1000001"), Err("That's too large."));
    }

    #[test]
    fn currency_symbols_prefix_amounts() {
        assert_eq!(currency_symbol("USD"), "$");
        assert_eq!(currency_symbol("CAD"), "$");
        assert_eq!(currency_symbol("EUR"), "€");
        assert_eq!(currency_symbol("GBP"), "£");
        assert_eq!(currency_symbol("JPY"), "¥");
        assert_eq!(currency_symbol("CHF"), "CHF");
        assert_eq!(money_in(1200, "USD"), "$1,200");
        assert_eq!(money_in(-40, "EUR"), "-€40");
        assert_eq!(money_in(5, "CHF"), "CHF 5");
    }
}
