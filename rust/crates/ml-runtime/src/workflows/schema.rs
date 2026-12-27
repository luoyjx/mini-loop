//! Small JSON Schema dialect shared by workflow arguments and result artifacts.
use super::{Json, Object, Result, only, required};

// Match Python's enum, const and object equality (True == 1), while keeping
// actual JSON type tests strict. Do not round a large integer through f64.
pub(super) fn equal(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Bool(v), n @ (Json::Int(_) | Json::Float(_)))
        | (n @ (Json::Int(_) | Json::Float(_)), Json::Bool(v)) => n.as_f64() == Some(f64::from(*v)),
        (i @ Json::Int(_), Json::Float(v)) | (Json::Float(v), i @ Json::Int(_)) => {
            if *v == 0.0 {
                i.as_i64() == Some(0)
            } else {
                v.fract() == 0.0 && i.write(super::Style::COMPACT) == format!("{v:.0}")
            }
        }
        (Json::Array(x), Json::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| equal(a, b))
        }
        (Json::Object(x), Json::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|other| equal(v, other)))
        }
        _ => a == b,
    }
}

fn types(schema: &Object) -> Result<&[Json]> {
    match schema.get("type") {
        Some(Json::Null) | None => Ok(&[]),
        Some(Json::Array(v)) if !v.is_empty() => Ok(v),
        Some(v @ Json::Str(_)) => Ok(std::slice::from_ref(v)),
        _ => Err("unsupported schema type".into()),
    }
}

pub(super) fn check(schema: &Object, depth: u8) -> Result<()> {
    if depth > 32 {
        return Err("schema is too deep".into());
    }
    only(
        schema,
        &[
            "type",
            "properties",
            "required",
            "items",
            "enum",
            "const",
            "additionalProperties",
            "title",
            "description",
        ],
    )?;
    for t in types(schema)? {
        if !matches!(
            t.as_str(),
            Some("object" | "array" | "number" | "integer" | "boolean" | "string" | "null")
        ) {
            return Err("unsupported schema type".into());
        }
    }
    for (name, v) in schema.iter() {
        match name {
            "properties" => {
                for (_, child) in required(schema, name)?.iter() {
                    check(
                        child.as_object().ok_or("property must be a schema")?,
                        depth + 1,
                    )?;
                }
            }
            "items" => check(required(schema, name)?, depth + 1)?,
            "required"
                if !v
                    .as_array()
                    .is_some_and(|a| a.iter().all(|f| f.as_str().is_some())) =>
            {
                return Err("required must be a string array".into());
            }
            "enum" if v.as_array().is_none() => return Err("enum must be an array".into()),
            "additionalProperties" if v.as_bool().is_none() => {
                return Err("additionalProperties must be a boolean".into());
            }
            "title" | "description" if v.as_str().is_none() => {
                return Err(format!("{name} must be text"));
            }
            _ => (),
        }
    }
    Ok(())
}

/// A schema must be checked once at definition time, before receiving any data.
pub(super) fn validate(schema: &Object, value: &Json) -> Result<()> {
    let kinds = types(schema)?;
    let matches = |kind: &Json| {
        matches!(
            (kind.as_str(), value),
            (Some("object"), Json::Object(_))
                | (Some("array"), Json::Array(_))
                | (Some("string"), Json::Str(_))
                | (Some("number" | "integer"), Json::Int(_))
                | (Some("number"), Json::Float(_))
                | (Some("boolean"), Json::Bool(_))
                | (Some("null"), Json::Null)
        )
    };
    if !kinds.is_empty() && !kinds.iter().any(matches)
        || schema
            .get("enum")
            .and_then(Json::as_array)
            .is_some_and(|a| !a.iter().any(|v| equal(v, value)))
        || schema.get("const").is_some_and(|v| !equal(v, value))
    {
        return Err("value does not match the declared schema".into());
    }
    if let Some(data) = value.as_object() {
        for field in schema
            .get("required")
            .and_then(Json::as_array)
            .unwrap_or(&[])
        {
            let key = field.as_str().ok_or("invalid required key")?;
            if !data.contains_key(key) {
                return Err(format!("missing required key {key}"));
            }
        }
        let properties = schema.get("properties").and_then(Json::as_object);
        for (key, child) in data.iter() {
            if let Some(nested) = properties
                .and_then(|p| p.get(key))
                .and_then(Json::as_object)
            {
                validate(nested, child)?;
            } else if schema.get("additionalProperties") == Some(&Json::Bool(false)) {
                return Err(format!("unknown key {key}"));
            }
        }
    }
    if let (Some(values), Some(items)) = (
        value.as_array(),
        schema.get("items").and_then(Json::as_object),
    ) {
        for v in values {
            validate(items, v)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_contracts::{Expect, fixture};

    fn parse(s: &str) -> Object {
        Json::parse(s).unwrap().as_object().unwrap().clone()
    }

    #[test]
    fn python_workflow_definitions_and_schemas() {
        let suite = fixture("workflow-validation");
        for row in suite.list("definitions") {
            let definition = parse(row.text("input_json"));
            let result = super::super::dag::Plan::parse(&definition, Object::new());
            assert_eq!(
                result.is_ok(),
                row.text("error").is_empty(),
                "{}",
                row.text("name")
            );
        }
        for row in suite.list("schemas") {
            let result = check(&parse(row.text("schema_json")), 0);
            assert_eq!(result.is_ok(), row.text("error").is_empty(), "{row:?}");
        }
        for row in suite.list("values") {
            let Ok(value) = Json::parse(row.text("value_json")) else {
                // Our wire decoder refuses Python's NaN and Infinity extensions before schema validation.
                assert!(
                    matches!(row.text("value_json"),s if s.contains("NaN") || s.contains("Infinity"))
                );
                continue;
            };
            let result = validate(&parse(row.text("schema_json")), &value);
            assert_eq!(result.is_ok(), row.text("error").is_empty(), "{row:?}");
        }
    }
}
