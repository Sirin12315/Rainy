use serde_json::{Map, Value};
use std::path::Path;
use unity_rs_core::loader::AssetLoadOptions;
use unity_rs_core::studio::Studio;
use unity_rs_core::type_tree::TypeValue;
use unity_rs_core::unity_version::UnityVersion;

fn detect_unity_version(path: &Path) -> Option<UnityVersion> {
    for anc in path.ancestors() {
        let ggm = anc.join("globalgamemanagers");
        if !ggm.is_file() {
            continue;
        }
        let mut buf = [0u8; 256];
        let mut f = std::fs::File::open(&ggm).ok()?;
        let n = std::io::Read::read(&mut f, &mut buf).ok()?;
        for chunk in buf[..n].split(|&b| b == 0) {
            let Ok(s) = std::str::from_utf8(chunk) else { continue };
            let s: String = s
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .collect::<String>()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '.')
                .collect();
            if let Ok(v) = s.parse::<UnityVersion>() {
                if v.major > 0 {
                    return Some(v);
                }
            }
        }
        return None;
    }
    None
}

pub fn open_studio(path: &Path) -> unity_rs_core::Result<Studio> {
    let opts = AssetLoadOptions {
        unity_version_override: detect_unity_version(path),
        ..Default::default()
    };
    Studio::open_with_options(path, opts)
}

pub fn type_value_to_json(value: &TypeValue) -> Value {
    match value {
        TypeValue::Signed(v) => Value::from(*v),
        TypeValue::Unsigned(v) => Value::from(*v),
        TypeValue::Character(v) => Value::from(*v),
        TypeValue::Float32(v) => serde_json::Number::from_f64(f64::from(*v))
            .map(Value::Number)
            .unwrap_or(Value::Null),
        TypeValue::Float(v) => serde_json::Number::from_f64(*v)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        TypeValue::Boolean(v) => Value::Bool(*v),
        TypeValue::String(v) => Value::String(v.clone()),
        TypeValue::TypelessData { offset, size } => {
            let mut m = Map::new();
            m.insert("offset".into(), Value::from(*offset));
            m.insert("size".into(), Value::from(*size));
            Value::Object(m)
        }
        TypeValue::Array(items) => Value::Array(items.iter().map(type_value_to_json).collect()),
        TypeValue::ByteArray { bytes, .. } => Value::Array(
            bytes
                .iter()
                .take(64)
                .map(|b| Value::from(*b))
                .collect(),
        ),
        TypeValue::Object(fields) => {
            let mut m = Map::new();
            for f in fields {
                m.insert(f.name.clone(), type_value_to_json(&f.value));
            }
            Value::Object(m)
        }
        TypeValue::Map(entries) => Value::Array(
            entries
                .iter()
                .map(|e| {
                    let mut m = Map::new();
                    m.insert("key".into(), type_value_to_json(&e.key));
                    m.insert("value".into(), type_value_to_json(&e.value));
                    Value::Object(m)
                })
                .collect(),
        ),
        other => Value::String(format!("{other:?}")),
    }
}
