//! Human-readable validation corrections; argument values never enter feedback.
use jsonschema::JsonType;
use jsonschema::error::{TypeKind, ValidationError, ValidationErrorKind as Kind};
use serde_json::Value;

/// What a string sent where an object or an array belongs is told: models wrote such a string
/// holding the JSON, and the call's later fields with it.
const STRING_HOLDING_JSON: &str = "; write the value itself as JSON, not a string that holds JSON, and keep the tool's other fields beside it at the top level";

pub(super) fn code(kind: &Kind) -> String {
    let name = match kind {
        Kind::OneOfNotValid { .. } => "oneofnotvalid",
        Kind::OneOfMultipleValid { .. } => "oneofmultiplevalid",
        Kind::Constant { .. } => "constant",
        Kind::BacktrackLimitExceeded { .. } => "backtracklimitexceeded",
        Kind::RegexEngineFailure { .. } => "regexenginefailure",
        Kind::Custom { .. } => "custom",
        Kind::FromUtf8 { .. } => "fromutf8",
        Kind::Referencing(_) => "referencing",
        _ => kind.keyword(),
    };
    name.to_ascii_lowercase()
}

pub(super) fn message(error: &ValidationError<'_>, root: &Value) -> String {
    message_at_depth(error, root, 0)
}

/// A closed object without properties is compiled by the validator as a false subschema.
/// It reports the object location with the extra property's value. Recover only declared
/// structure and bounded field names, never the submitted value.
pub(super) fn closed_object_fields(
    error: &ValidationError<'_>,
    schema: &Value,
    arguments: &Value,
) -> Option<String> {
    if !matches!(error.kind(), Kind::FalseSchema) {
        return None;
    }
    let parent = error.schema_path().as_str().strip_suffix("/additionalProperties")?;
    let declared = schema.pointer(parent)?;
    if declared.get("additionalProperties") != Some(&Value::Bool(false))
        || declared.get("patternProperties").is_some()
        || declared
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|fields| !fields.is_empty())
    {
        return None;
    }
    let path = error.instance_path().as_str();
    let object = arguments.pointer(path)?.as_object()?;
    let fields = object.keys().take(8).cloned().collect::<Vec<_>>();
    if fields.is_empty() {
        return None;
    }
    let listed = names(path, &fields);
    Some(
        format!("additionalproperties: 该对象不接受额外字段，请移除 {listed}。")
            .chars()
            .take(512)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect(),
    )
}

fn message_at_depth(error: &ValidationError<'_>, root: &Value, depth: usize) -> String {
    let actual = shape(error.instance());
    let text = match error.kind() {
        Kind::AdditionalProperties { unexpected } | Kind::UnevaluatedProperties { unexpected } => {
            // The fields the object does take, so a value can move to the right one.
            let parent = error.schema_path().as_str().rsplit_once('/').map_or("", |(p, _)| p);
            let properties = root.pointer(parent).and_then(|s| s["properties"].as_object());
            let extras = names(error.instance_path().as_str(), unexpected);
            if let Some(hint) = byte_paging_hint(unexpected, properties) {
                format!(
                    "remove unexpected field(s) {extras}. Please {hint}. These fields count bytes."
                )
            } else if let Some((field, unit)) = output_limit_hint(unexpected, properties) {
                format!(
                    "remove unexpected field(s) {extras}. This tool's output limit is `{field}` ({unit})."
                )
            } else {
                let taken = properties.filter(|p| !p.is_empty()).map(|properties| {
                    properties
                        .keys()
                        .take(12)
                        .map(|name| format!("`{}`", name.chars().take(64).collect::<String>()))
                        .collect::<Vec<_>>()
                        .join(", ")
                });
                format!(
                    "expected only the fields {}; remove unexpected field(s) {extras}",
                    taken.as_deref().unwrap_or("the schema lists")
                )
            }
        }
        Kind::Required { property } => {
            format!(
                "expected required field {}; the field is missing",
                property.as_str().map_or_else(
                    || property.to_string(),
                    |name| field_path(error.instance_path().as_str(), name)
                )
            )
        }
        Kind::Type { kind } => {
            let expected = root
                .pointer(error.schema_path().as_str())
                .map(|value| value.to_string())
                .unwrap_or_else(|| expected_types(kind));
            let mut text = format!("expected {expected}; received {actual}");
            if actual == "string" && takes_structure(kind) {
                text.push_str(STRING_HOLDING_JSON);
            }
            text
        }
        Kind::OneOfNotValid { context } | Kind::AnyOf { context } => {
            let path = error.schema_path().as_str();
            let variants = root
                .pointer(path)
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .take(6)
                        .map(|v| describe(v, root, 0))
                        .collect::<Vec<_>>()
                        .join(" or ")
                })
                .unwrap_or_else(|| "one of the declared shapes".into());
            let detail = if depth < 2 {
                context
                    .iter()
                    .flatten()
                    .take(3)
                    .map(|issue| {
                        format!(
                            "{}: {}",
                            issue.instance_path(),
                            message_at_depth(issue, root, depth + 1)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            } else {
                String::new()
            };
            format!(
                "expected {variants}; received {actual} matching none of these shapes. {detail}"
            )
        }
        Kind::OneOfMultipleValid { .. } => {
            "expected exactly one declared shape; multiple shapes matched".into()
        }
        Kind::Enum { options } => {
            format!("expected one of {options}; received a different {actual}")
        }
        Kind::Constant { expected_value } => {
            format!("expected {expected_value}; received a different {actual}")
        }
        Kind::MinLength { limit } => {
            format!("expected at least {limit} characters; the string is too short")
        }
        Kind::MaxLength { limit } => {
            format!("expected at most {limit} characters; the string is too long")
        }
        Kind::Minimum { limit } => format!("expected a number >= {limit}; the number is too small"),
        Kind::ExclusiveMinimum { limit } => {
            format!("expected a number > {limit}; the number is too small")
        }
        Kind::Maximum { limit } => format!("expected a number <= {limit}; the number is too large"),
        Kind::ExclusiveMaximum { limit } => {
            format!("expected a number < {limit}; the number is too large")
        }
        Kind::MinItems { limit } => {
            format!("expected at least {limit} items; the array has too few items")
        }
        Kind::MaxItems { limit } => {
            format!("expected at most {limit} items; the array has too many items")
        }
        Kind::UniqueItems => "expected distinct array items; duplicate items were supplied".into(),
        Kind::Format { format } => {
            format!("expected format {format}; the {actual} has an invalid format")
        }
        Kind::Pattern { .. } => {
            "expected a string matching the declared pattern; the string does not match".into()
        }
        _ => format!(
            "expected the declared {} constraint; the {actual} does not satisfy it",
            error.kind().keyword()
        ),
    };
    text.chars().take(512).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn types(kind: &TypeKind) -> Vec<JsonType> {
    match kind {
        TypeKind::Single(single) => vec![*single],
        TypeKind::Multiple(set) => set.iter().collect(),
    }
}

fn expected_types(kind: &TypeKind) -> String {
    types(kind).iter().map(|ty| format!("\"{ty}\"")).collect::<Vec<_>>().join(" or ")
}

/// Whether the value belongs as an object or an array, and never as a string.
fn takes_structure(kind: &TypeKind) -> bool {
    let types = types(kind);
    !types.contains(&JsonType::String)
        && types.iter().any(|ty| matches!(ty, JsonType::Object | JsonType::Array))
}

fn shape(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn field_path(parent: &str, name: &str) -> String {
    format!("{parent}/{}", name.replace('~', "~0").replace('/', "~1"))
}

fn names(parent: &str, values: &[String]) -> String {
    values
        .iter()
        .take(8)
        .map(|name| format!("`{}`", field_path(parent, name).chars().take(128).collect::<String>()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn byte_paging_hint(
    unexpected: &[String],
    properties: Option<&serde_json::Map<String, Value>>,
) -> Option<String> {
    let properties = properties?;
    if !properties.contains_key("offset_bytes") || !properties.contains_key("max_bytes") {
        return None;
    }
    let suggestions = unexpected
        .iter()
        .filter_map(|field| {
            let expected = match field.as_str() {
                "offset_chars" | "offset" => "offset_bytes",
                "max_chars" | "limit" => "max_bytes",
                _ => return None,
            };
            Some(format!("use \u{60}{expected}\u{60} for \u{60}{field}\u{60}"))
        })
        .collect::<Vec<_>>();
    (!suggestions.is_empty()).then(|| suggestions.join(" and "))
}

/// Suggest a unit only for an output-limit mix-up with one unambiguous declared field.
fn output_limit_hint(
    unexpected: &[String],
    properties: Option<&serde_json::Map<String, Value>>,
) -> Option<(&'static str, &'static str)> {
    const LIMITS: &[(&str, &str)] = &[
        ("max_output_bytes", "bytes"),
        ("max_bytes", "bytes"),
        ("max_chars", "characters"),
        ("max_lines", "lines"),
        ("max_results", "results"),
        ("max_entries", "entries"),
        ("max_elements", "elements"),
    ];
    let properties = properties?;
    let budgets = ["max_tokens", "max_output_tokens", "max_completion_tokens"];
    if budgets.iter().any(|name| properties.contains_key(*name)) {
        return None;
    }
    if !unexpected.iter().any(|field| {
        budgets.contains(&field.as_str()) || LIMITS.iter().any(|(name, _)| name == field)
    }) {
        return None;
    }
    let mut candidates = LIMITS.iter().copied().filter(|(name, _)| properties.contains_key(*name));
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

fn describe(schema: &Value, root: &Value, depth: usize) -> String {
    if depth < 4
        && let Some(reference) = schema.get("$ref").and_then(Value::as_str)
        && let Some(target) = reference.strip_prefix('#').and_then(|p| root.pointer(p))
    {
        return describe(target, root, depth + 1);
    }
    if let Some(constant) = schema.get("const") {
        return constant.to_string();
    }
    if schema.get("type").and_then(Value::as_str) == Some("object") {
        let required = schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(8)
            .map(|name| {
                match schema
                    .get("properties")
                    .and_then(|p| p.get(name))
                    .and_then(|p| p.get("const"))
                {
                    Some(constant) => format!("{name}:{constant}"),
                    None => name.to_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        return format!("object {{{required}}}");
    }
    schema.get("type").map_or_else(|| "the declared shape".into(), Value::to_string)
}
