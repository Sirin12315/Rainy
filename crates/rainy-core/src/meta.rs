use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

const UNIT_NAMES_JSON: &str = include_str!("../data/unit_names.json");

fn table() -> &'static HashMap<String, Value> {
    static TABLE: OnceLock<HashMap<String, Value>> = OnceLock::new();
    TABLE.get_or_init(|| serde_json::from_str(UNIT_NAMES_JSON).unwrap_or_default())
}

/// 语言包里的单位名：`(中文, 英文)`。`key` 形如 `ships/<rn>` / `air/<rn>`。
pub fn unit_names(key: &str) -> Option<(String, String)> {
    let arr = table().get(key)?.as_array()?;
    let zh = arr.first().and_then(|x| x.as_str()).unwrap_or("").to_string();
    let en = arr.get(1).and_then(|x| x.as_str()).unwrap_or("").to_string();
    Some((zh, en))
}

pub fn name_count() -> usize {
    table().len()
}
