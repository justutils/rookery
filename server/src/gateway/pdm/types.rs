//! The description of PDM, and the answers of the nodes with its fields and its types.

use std::sync::LazyLock;

use axum::http::Method;
use serde_json::{Map as Object, Number, Value, json};

use super::super::core::calls;

/// What a value looks like.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Bool,
    Int,
    Number,
    Text,
    Nothing,
    /// The description does not say.
    Unknown,
    List(Box<Kind>),
    Object(Vec<Field>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub optional: bool,
    /// The name goes on with a number, such as `net0`.
    numbered: bool,
    pub kind: Kind,
}

impl Field {
    fn has(&self, name: &str) -> bool {
        if !self.numbered {
            return self.name == name;
        }
        let number = name.strip_prefix(&self.name);
        number.is_some_and(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
    }
}

/// A call of PDM.
pub struct Described {
    pub method: Method,
    pub path: String,
    pub params: Vec<Field>,
    pub returns: Kind,
}

impl Described {
    pub fn param(&self, name: &str) -> Option<&Field> {
        self.params.iter().find(|field| field.has(name))
    }
}

static ALL: LazyLock<Vec<Described>> = LazyLock::new(|| {
    let calls: Vec<Value> = serde_json::from_str(include_str!("../pdm-calls.json"))
        .expect("the description of PDM is part of the program");
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let described = calls.iter().map(|call| Described {
        method: text(&call["method"]).parse().unwrap_or_default(),
        path: text(&call["path"]),
        params: match read(&call["params"]) {
            Kind::Object(fields) => fields,
            _ => Vec::new(),
        },
        returns: read(&call["returns"]),
    });
    described.collect()
});

pub fn described(method: &Method, path: &str) -> Option<&'static Described> {
    ALL.iter()
        .find(|call| call.method == *method && call.path == path)
}

/// Whether PDM has a call at this address.
pub fn exists(method: &Method, parts: &[String]) -> bool {
    let mut calls = ALL.iter().filter(|call| call.method == *method);
    calls.any(|call| calls::places(&call.path, parts).is_some())
}

/// Reads the short form of the file. A choice between objects stays unknown.
fn read(value: &Value) -> Kind {
    match value {
        Value::Array(items) => Kind::List(Box::new(items.first().map_or(Kind::Unknown, read))),
        Value::Object(fields) if !fields.contains_key("|") => {
            let field = |(name, kind): (&String, &Value)| {
                let short = name.trim_end_matches('?');
                let plain = short.trim_end_matches('#');
                Field {
                    name: plain.to_owned(),
                    optional: short != name,
                    numbered: plain != short,
                    kind: read(kind),
                }
            };
            Kind::Object(fields.iter().map(field).collect())
        }
        Value::String(short) => match short.as_str() {
            "b" => Kind::Bool,
            "i" => Kind::Int,
            "n" => Kind::Number,
            "s" => Kind::Text,
            "0" => Kind::Nothing,
            _ => Kind::Unknown,
        },
        _ => Kind::Unknown,
    }
}

/// Gives a value of a node the type of the description, and drops the fields that are not
/// there. An optional field with something else inside is left out.
pub fn cast(value: &mut Value, kind: &Kind) -> Result<(), String> {
    let new = match kind {
        Kind::Unknown => return Ok(()),
        Kind::Nothing => Some(Value::Null),
        Kind::Bool => to_bool(value).map(Value::Bool),
        Kind::Int => to_int(value).map(Value::Number),
        Kind::Number => to_number(value).map(Value::Number),
        Kind::Text => to_text(value).map(Value::String),
        Kind::List(kind) => {
            let list = value.as_array_mut().ok_or("the node did not send a list")?;
            return list.iter_mut().try_for_each(|one| cast(one, kind));
        }
        Kind::Object(fields) => {
            let old = value.as_object_mut();
            let old = std::mem::take(old.ok_or("the node did not send an object")?);
            *value = Value::Object(object(old, fields)?);
            return Ok(());
        }
    };
    *value = new.ok_or("the node sent a value of another type")?;
    Ok(())
}

fn object(old: Object<String, Value>, fields: &[Field]) -> Result<Object<String, Value>, String> {
    let mut new = Object::new();
    for (name, mut value) in old {
        let Some(field) = fields.iter().find(|field| field.has(&name)) else {
            continue;
        };
        if !value.is_null() && cast(&mut value, &field.kind).is_ok() {
            new.insert(name, value);
        }
    }
    // Proxmox VE has none for a repository with an absolute path, and PDM needs the list.
    if fields.iter().any(|field| field.name == "Components") {
        new.entry("Components").or_insert_with(|| json!([]));
    }
    let mut needed = fields.iter().filter(|field| !field.optional);
    match needed.find(|field| !new.contains_key(&field.name)) {
        Some(field) => Err(format!("the node did not send '{}'", field.name)),
        None => Ok(new),
    }
}

/// Proxmox VE has 1 and 0, and an empty text where Perl has nothing.
pub fn to_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(yes) => Some(*yes),
        Value::Number(number) => match number.as_i64()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        Value::String(text) => match text.to_ascii_lowercase().as_str() {
            "1" | "on" | "yes" | "true" => Some(true),
            "" | "0" | "off" | "no" | "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn to_number(value: &Value) -> Option<Number> {
    match value {
        Value::Number(number) => Some(number.clone()),
        Value::String(text) => match text.parse::<i64>() {
            Ok(number) => Some(number.into()),
            Err(_) => Number::from_f64(text.parse().ok()?),
        },
        _ => None,
    }
}

/// A part of a byte or of a second has no place here.
#[allow(clippy::cast_possible_truncation)]
pub fn to_int(value: &Value) -> Option<Number> {
    let number = to_number(value)?;
    if number.is_i64() || number.is_u64() {
        return Some(number);
    }
    let whole = number.as_f64()?.trunc();
    (whole.abs() < 9e15).then(|| Number::from(whole as i64))
}

fn to_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// What is wrong with the text of a parameter, and its form in Proxmox VE.
pub fn param(text: &str, kind: &Kind) -> Result<String, &'static str> {
    match kind {
        Kind::Bool if text.is_empty() => Err("Expected boolean value."),
        Kind::Bool => match to_bool(&json!(text)) {
            Some(yes) => Ok(u8::from(yes).to_string()),
            None => Err("Expected boolean value."),
        },
        Kind::Int if text.parse::<i64>().is_err() => Err("Expected integer value."),
        Kind::Number if text.parse::<f64>().is_err() => Err("Expected number value."),
        _ => Ok(text.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cast(mut value: Value, kind: Value) -> Result<Value, String> {
        super::cast(&mut value, &read(&kind))?;
        Ok(value)
    }

    #[test]
    fn booleans_and_numbers_get_their_type() {
        let kind = json!([{ "a": "b", "b": "b", "c": "i", "d": "n", "e": "s", "f?": ["s"] }]);
        let sent = json!([
            { "a": 1, "b": "", "c": "102", "d": "0.5", "e": 2048 },
            { "a": "0", "b": true, "c": 12.7, "d": 3, "e": "x", "f": ["y", 1] },
        ]);
        let wanted = json!([
            { "a": true, "b": false, "c": 102, "d": 0.5, "e": "2048" },
            { "a": false, "b": true, "c": 12, "d": 3, "e": "x", "f": ["y", "1"] },
        ]);
        assert_eq!(cast(sent, kind), Ok(wanted));
        assert_eq!(cast(json!("anything"), json!("0")), Ok(Value::Null));
        assert_eq!(cast(json!({ "x": 1 }), json!("?")), Ok(json!({ "x": 1 })));
    }

    /// A line such as `deb http://192.0.2.10/debs ./` has no components.
    #[test]
    fn flat_repository_has_no_components() {
        let path = "/nodes/{node}/apt/repositories";
        let kind = &described(&Method::GET, path).unwrap().returns;
        let repository = json!({ "Enabled": 1, "FileType": "list", "Suites": ["./"],
            "Types": ["deb"], "URIs": ["http://192.0.2.10/debs"] });
        let mut answer = json!({ "digest": "x", "errors": [], "infos": [], "standard-repos": [],
            "files": [{ "file-type": "list", "repositories": [repository] }] });
        super::cast(&mut answer, kind).unwrap();
        assert_eq!(
            answer["files"][0]["repositories"][0]["Components"],
            json!([])
        );
    }

    #[test]
    fn only_the_fields_of_the_description_stay() {
        let kind = json!({ "a?": "i", "b?": "b", "net#?": "s" });
        let sent = json!({ "a": null, "b": "maybe", "c": 1, "net": "x", "net0": "x", "net12": "x",
                           "netx": "x", "net1x": "x" });
        assert_eq!(cast(sent, kind), Ok(json!({ "net0": "x", "net12": "x" })));
    }

    #[test]
    fn a_missing_field_is_never_invented() {
        let kind = json!([{ "name": "s", "size": "i" }]);
        for sent in [
            json!([{ "name": "x" }]),
            json!([{ "name": "x", "size": null }]),
            json!([{ "name": "x", "size": "big" }]),
        ] {
            let text = "the node did not send 'size'";
            assert_eq!(cast(sent, kind.clone()), Err(text.to_owned()));
        }
        assert!(cast(json!(null), kind).is_err());
    }

    #[test]
    fn parameters_become_those_of_proxmox_ve() {
        for (text, kind, wanted) in [
            ("true", Kind::Bool, Some("1")),
            ("off", Kind::Bool, Some("0")),
            ("maybe", Kind::Bool, None),
            ("", Kind::Bool, None),
            ("5", Kind::Int, Some("5")),
            ("5.5", Kind::Int, None),
            ("5.5", Kind::Number, Some("5.5")),
            ("x y", Kind::Text, Some("x y")),
        ] {
            assert_eq!(param(text, &kind).ok().as_deref(), wanted, "{text}");
        }
    }
}
