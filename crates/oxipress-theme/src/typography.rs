//! Fluid font sizes used by theme.json CSS variables and declarations.
use serde_json::Value;

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

/// `block-supports/typography.php::wp_get_typography_value_and_unit(
/// $raw_value, $options )` with the default 16px root size and the
/// rem/px/em units: `(value rounded to 3 places, unit)`, numbers taken as
/// px and optionally coerced to `coerce_to`. Non-scalar input (PHP's
/// `_doing_it_wrong`), empty values and unparsable ones give `None`.
pub fn wp_get_typography_value_and_unit(
    raw_value: &Value,
    coerce_to: Option<&str>,
) -> Option<(f64, String)> {
    let raw = match raw_value {
        Value::String(raw) => raw.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    // empty(): '', '0', 0 and 0.0.
    if raw.is_empty()
        || raw == "0"
        || matches!(raw_value, Value::Number(n) if n.as_f64() == Some(0.0))
    {
        return None;
    }
    // is_numeric(): only all-digit (optionally dotted) values can then pass
    // the regex below, so a plain float parse decides the same cases.
    let numeric = matches!(raw_value, Value::Number(_)) || raw.parse::<f64>().is_ok();
    let raw = if numeric { format!("{raw}px") } else { raw };
    // /^(\d*\.?\d+)([a-zA-Z]+|%)$/ ($ also matches before a final "\n").
    let subject = raw.strip_suffix('\n').unwrap_or(&raw);
    let bytes = subject.as_bytes();
    let whole = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    let number_end = if bytes.get(whole) == Some(&b'.') {
        let fraction = bytes[whole + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if fraction == 0 {
            return None;
        }
        whole + 1 + fraction
    } else if whole > 0 {
        whole
    } else {
        return None;
    };
    let unit = &subject[number_end..];
    if !(unit == "%" || (!unit.is_empty() && unit.bytes().all(|b| b.is_ascii_alphabetic()))) {
        return None;
    }
    let mut value: f64 = subject[..number_end].parse().ok()?;
    if !matches!(unit, "rem" | "px" | "em") {
        return None;
    }
    let mut unit = unit.to_owned();
    let root_size_value = 16.0;
    if coerce_to == Some("px") && (unit == "em" || unit == "rem") {
        value *= root_size_value;
        unit = "px".to_owned();
    }
    if unit == "px" && matches!(coerce_to, Some("em" | "rem")) {
        value /= root_size_value;
        unit = coerce_to.unwrap_or_default().to_owned();
    }
    if matches!(coerce_to, Some("em" | "rem")) && (unit == "em" || unit == "rem") {
        unit = coerce_to.unwrap_or_default().to_owned();
    }
    Some((round(value), unit))
}

fn enabled(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
        && !value.as_object().is_some_and(|v| v.is_empty())
        && !value.as_array().is_some_and(|v| v.is_empty())
}

/// `block-supports/typography.php::wp_get_computed_fluid_typography_value(
/// $args )`: the `clamp()` expression scaling between the font sizes over
/// the viewport widths, or `None` for unsupported units or equal widths.
pub fn wp_get_computed_fluid_typography_value(
    minimum_viewport_width: &Value,
    maximum_viewport_width: &Value,
    minimum_font_size: &Value,
    maximum_font_size: &Value,
    scale_factor: f64,
) -> Option<String> {
    let min_font = wp_get_typography_value_and_unit(minimum_font_size, None);
    let font_size_unit = min_font
        .as_ref()
        .map_or_else(|| "rem".to_owned(), |(_, unit)| unit.clone());
    let max_font = wp_get_typography_value_and_unit(maximum_font_size, Some(&font_size_unit));
    let ((min, _), (max, _)) = (min_font?, max_font?);
    let (min_rem, min_rem_unit) = wp_get_typography_value_and_unit(minimum_font_size, Some("rem"))?;
    let max_view = wp_get_typography_value_and_unit(maximum_viewport_width, Some(&font_size_unit));
    let min_view = wp_get_typography_value_and_unit(minimum_viewport_width, Some(&font_size_unit));
    let ((min_view, _), (max_view, _)) = (min_view?, max_view?);
    let denominator = max_view - min_view;
    if denominator == 0.0 {
        return None;
    }
    let float = oxipress_php::storage::php_float_string;
    let offset = format!("{}{font_size_unit}", float(round(min_view / 100.0)));
    let linear_factor = 100.0 * ((max - min) / denominator);
    let scaled = round(linear_factor * scale_factor);
    let scaled = if scaled == 0.0 { 1.0 } else { scaled };
    Some(format!(
        "clamp({}, {}{min_rem_unit} + ((1vw - {offset}) * {}), {})",
        scalar(minimum_font_size)?,
        float(min_rem),
        float(scaled),
        scalar(maximum_font_size)?
    ))
}

/// wp_get_typography_font_size_value for version 3 theme.json settings.
pub fn font_size(preset: &Value, settings: &Value, global: &Value) -> Option<String> {
    let size = scalar(&preset["size"])?;
    if preset["fluid"] == false || size.is_empty() || size == "0" {
        return Some(size);
    }
    // wp_parse_args merges settings only at the first level.
    let typography = settings.get("typography").unwrap_or(&global["typography"]);
    let layout = settings.get("layout").unwrap_or(&global["layout"]);
    let fluid = &typography["fluid"];
    if !enabled(fluid) && !enabled(&preset["fluid"]) {
        return Some(size);
    }
    let (preferred, unit) = match wp_get_typography_value_and_unit(&preset["size"], None) {
        Some(value) => value,
        None => return Some(size),
    };
    let default_min_view = Value::String("320px".into());
    let default_max_view = Value::String("1600px".into());
    let default_min_font = Value::String("14px".into());
    let min_view = fluid.get("minViewportWidth").unwrap_or(&default_min_view);
    let max_view = fluid.get("maxViewportWidth").unwrap_or_else(|| {
        if wp_get_typography_value_and_unit(&layout["wideSize"], None).is_some() {
            &layout["wideSize"]
        } else {
            &default_max_view
        }
    });
    let min_limit = fluid
        .get("minFontSize")
        .filter(|v| wp_get_typography_value_and_unit(v, None).is_some())
        .unwrap_or(&default_min_font);
    let limit = wp_get_typography_value_and_unit(min_limit, Some(&unit));
    let explicit_min = preset["fluid"].get("min");
    let explicit_max = preset["fluid"].get("max");
    if explicit_min.is_none()
        && explicit_max.is_none()
        && limit.as_ref().is_some_and(|(limit, _)| preferred <= *limit)
    {
        return Some(size);
    }
    let maximum = explicit_max
        .cloned()
        .unwrap_or_else(|| Value::String(format!("{preferred}{unit}")));
    let minimum = explicit_min.cloned().unwrap_or_else(|| {
        let px = if unit == "px" {
            preferred
        } else {
            preferred * 16.0
        };
        let factor = (1.0 - 0.075 * px.log2()).clamp(0.25, 0.75);
        let calculated = round(preferred * factor);
        let minimum = limit
            .as_ref()
            .map_or(calculated, |(limit, _)| calculated.max(*limit));
        Value::String(format!("{minimum}{unit}"))
    });
    Some(
        wp_get_computed_fluid_typography_value(min_view, max_view, &minimum, &maximum, 1.0)
            .unwrap_or(size),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Expected values from the pinned block-supports/typography.php under PHP.
    #[test]
    fn value_and_unit_follows_wordpress() {
        let parse = |v: Value, coerce: Option<&str>| {
            wp_get_typography_value_and_unit(&v, coerce).map(|(n, u)| (n, u))
        };
        assert_eq!(parse(json!("16px"), Some("rem")), Some((1.0, "rem".into())));
        assert_eq!(parse(json!("2em"), Some("px")), Some((32.0, "px".into())));
        assert_eq!(parse(json!("2em"), Some("rem")), Some((2.0, "rem".into())));
        assert_eq!(parse(json!("16"), None), Some((16.0, "px".into())));
        assert_eq!(parse(json!(16), Some("rem")), Some((1.0, "rem".into())));
        assert_eq!(parse(json!(1.5), Some("rem")), Some((0.094, "rem".into())));
        assert_eq!(parse(json!(".5rem"), Some("px")), Some((8.0, "px".into())));
        assert_eq!(
            parse(json!("12px\n"), Some("rem")),
            Some((0.75, "rem".into()))
        );
        for invalid in [
            json!("16 "),
            json!(" 16"),
            json!("0"),
            json!(0),
            json!("12.px"),
            json!("10%"),
            json!("abc"),
            json!("-5px"),
            json!(null),
        ] {
            assert_eq!(parse(invalid.clone(), None), None, "{invalid}");
        }
    }

    #[test]
    fn computed_fluid_value_follows_wordpress() {
        let clamp = |min_vw, max_vw, min, max| {
            wp_get_computed_fluid_typography_value(
                &json!(min_vw),
                &json!(max_vw),
                &json!(min),
                &json!(max),
                1.0,
            )
        };
        assert_eq!(
            clamp("320px", "1600px", "1.125rem", "1.5rem").as_deref(),
            Some("clamp(1.125rem, 1.125rem + ((1vw - 0.2rem) * 0.469), 1.5rem)")
        );
        assert_eq!(
            clamp("320px", "1280px", "14px", "28px").as_deref(),
            Some("clamp(14px, 0.875rem + ((1vw - 3.2px) * 1.458), 28px)")
        );
        assert_eq!(clamp("320px", "320px", "14px", "28px"), None);
        assert_eq!(
            clamp("20rem", "100rem", "1em", "40px").as_deref(),
            Some("clamp(1em, 1rem + ((1vw - 0.2em) * 1.875), 40px)")
        );
    }
}
