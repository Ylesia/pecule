#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]
//! Runs the recorded cases of `tests/golden/` and compares every figure.

use std::{collections::BTreeSet, fs, str::FromStr};

use rust_decimal::Decimal;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

/// Arguments of a case, by name.
pub struct Input<'a>(pub &'a Value);

impl Input<'_> {
    pub fn get<T: DeserializeOwned>(&self, name: &str) -> T {
        self.try_get(name)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    /// For the recorded calls that may be refused.
    pub fn try_get<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        let value = self.0.get(name).ok_or("missing in the golden file")?;
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())
    }
}

/// "0" and "0.00" are the same amount; see [`same_number`] for the other numbers.
fn differences(path: &str, found: &Value, expected: &Value, out: &mut Vec<String>) {
    match (found, expected) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
            for key in keys {
                let (a, b) = (a.get(key), b.get(key));
                match (a, b) {
                    (Some(a), Some(b)) => differences(&format!("{path}.{key}"), a, b, out),
                    _ => out.push(format!("{path}.{key}: found {a:?}, expected {b:?}")),
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (index, (a, b)) in a.iter().zip(b).enumerate() {
                differences(&format!("{path}[{index}]"), a, b, out);
            }
        }
        _ if found == expected || same_number(found, expected) => {}
        _ => out.push(format!("{path}: found {found}, expected {expected}")),
    }
}

fn same_number(found: &Value, expected: &Value) -> bool {
    let number = |value: &Value| match value {
        Value::String(text) => Decimal::from_str(text).ok(),
        Value::Number(number) => Decimal::from_str(&number.to_string()).ok(),
        _ => None,
    };
    matches!((number(found), number(expected)), (Some(a), Some(b))
        if a == b || (a.scale().max(b.scale()) > LONG && (a - b).abs() < NEGLIGIBLE))
}

/// Results that the other program does not round (1/3) have 28 digits there and 28 decimals here.
/// With more decimals than this, the last digits may differ, by less than a millionth of a
/// millionth of a euro. Rounded figures must be identical.
const LONG: u32 = 12;
const NEGLIGIBLE: Decimal = Decimal::from_parts(1, 0, 0, false, 12);

/// `value` with the results of its methods beside its fields.
pub fn with<T: Serialize>(value: &T, more: Value) -> Value {
    let mut whole = serde_json::to_value(value).unwrap();
    let (Value::Object(fields), Value::Object(more)) = (&mut whole, more) else {
        panic!("two objects expected");
    };
    fields.extend(more);
    whole
}

/// Calls `function` on every case of `path`. Its error stands for a refusal of the input.
pub fn check<T: Serialize>(path: &str, function: impl Fn(Input) -> Result<T, String>) {
    let text = fs::read_to_string(format!("tests/golden/{path}.json")).expect(path);
    let golden: Value = serde_json::from_str(&text).unwrap();
    let cases = golden["cases"].as_array().unwrap();
    assert!(!cases.is_empty(), "{path}: no case");
    let mut failures = Vec::new();
    for case in cases {
        let mut found = Vec::new();
        match (function(Input(&case["input"])), case.get("expected")) {
            (Ok(value), Some(expected)) => {
                let value = serde_json::to_value(value).unwrap();
                differences("", &value, expected, &mut found);
            }
            (Err(_), None) => {}
            (Ok(_), None) => found.push("accepted, but the reference refuses it".to_owned()),
            (Err(error), Some(_)) => found.push(format!("refused: {error}")),
        }
        failures.extend(
            found
                .into_iter()
                .map(|text| format!("{} {text}", case["name"])),
        );
    }
    assert!(
        failures.is_empty(),
        "{path}: {} differences\n{}",
        failures.len(),
        failures
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// Fails when a recorded file of `folder` is not checked by the test file `source`.
pub fn assert_all_checked(folder: &str, source: &str) {
    for entry in fs::read_dir(format!("tests/golden/{folder}")).unwrap() {
        let name = entry
            .unwrap()
            .path()
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(
            source.contains(&format!("\"{folder}/{name}\"")),
            "{folder}/{name} is not checked"
        );
    }
}
