#![forbid(unsafe_code)]
use jsonschema::Validator;
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Value as V, json};
use std::sync::LazyLock;

pub static OPS: LazyLock<Vec<V>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../schemas/v1/operations.json")).unwrap()
});
fn validator(s: &V) -> Validator {
    jsonschema::options()
        .should_validate_formats(true)
        .build(s)
        .expect("bundled v1 schema")
}
static IO: LazyLock<Vec<(Validator, Validator)>> = LazyLock::new(|| {
    OPS.iter()
        .map(|o| {
            (
                validator(&o["input_schema"]),
                validator(&o["output_schema"]),
            )
        })
        .collect()
});
pub fn valid(name: &str, v: &V, output: bool) -> bool {
    OPS.iter().position(|o| o["name"] == name).is_some_and(|i| {
        if output {
            IO[i].1.is_valid(v)
        } else {
            IO[i].0.is_valid(v)
        }
    })
}
/// Validate before removing the device name from a tracker export.
/// NullRHI exercises game logic without rendering any frames.
pub fn gpu_device(name: &str) -> bool {
    let compact: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    !compact.is_empty() && name.chars().count() <= 256 && !compact.contains("nullrhi")
}

pub fn id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}
pub fn suite(v: &V) -> bool {
    static CHECK: LazyLock<Validator> = LazyLock::new(|| {
        validator(&serde_json::from_str(include_str!("../../../schemas/v1/suite.json")).unwrap())
    });
    CHECK.is_valid(v)
}
pub fn build(v: &V) -> bool {
    static CHECK: LazyLock<Validator> = LazyLock::new(|| {
        validator(&serde_json::from_str(include_str!("../../../schemas/v1/build.json")).unwrap())
    });
    CHECK.is_valid(v)
}
pub fn event(v: &V) -> bool {
    static CHECK: LazyLock<Validator> = LazyLock::new(|| {
        validator(&serde_json::from_str(include_str!("../../../schemas/v1/event.json")).unwrap())
    });
    CHECK.is_valid(v)
        && (v["kind"] != "performance"
            || v["performance"]["bins"]
                .as_array()
                .is_some_and(|bins| bins.iter().all(V::is_u64)))
        && chrono::DateTime::parse_from_rfc3339(v["occurred_at"].as_str().unwrap_or_default())
            .is_ok()
}
// Consume every object through the same visitor, including nested unknown fields.
struct Unique(V);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Parse;
        impl<'de> Visitor<'de> for Parse {
            type Value = Unique;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut m: M) -> Result<Unique, M::Error> {
                let mut o = serde_json::Map::new();
                while let Some((k, Unique(v))) = m.next_entry::<String, Unique>()? {
                    if o.insert(k, v).is_some() {
                        return Err(M::Error::custom("duplicate key"));
                    }
                }
                Ok(Unique(V::Object(o)))
            }
            fn visit_seq<S: SeqAccess<'de>>(self, mut s: S) -> Result<Unique, S::Error> {
                let mut a = vec![];
                while let Some(Unique(v)) = s.next_element()? {
                    a.push(v)
                }
                Ok(Unique(V::Array(a)))
            }
            fn visit_bool<E>(self, x: bool) -> Result<Unique, E> {
                Ok(Unique(json!(x)))
            }
            fn visit_i64<E>(self, x: i64) -> Result<Unique, E> {
                Ok(Unique(json!(x)))
            }
            fn visit_u64<E>(self, x: u64) -> Result<Unique, E> {
                Ok(Unique(json!(x)))
            }
            fn visit_f64<E>(self, x: f64) -> Result<Unique, E> {
                Ok(Unique(json!(x)))
            }
            fn visit_str<E>(self, x: &str) -> Result<Unique, E> {
                Ok(Unique(json!(x)))
            }
            fn visit_unit<E>(self) -> Result<Unique, E> {
                Ok(Unique(V::Null))
            }
        }
        d.deserialize_any(Parse)
    }
}
pub fn parse(bytes: &[u8]) -> anyhow::Result<V> {
    Ok(serde_json::from_slice::<Unique>(bytes)?.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixtures() {
        for name in ["event", "build", "receipt", "attachment", "error", "suite"] {
            let load = |dir: &str| {
                parse(
                    &std::fs::read(format!(
                        "{}/../../{dir}/{name}.json",
                        env!("CARGO_MANIFEST_DIR")
                    ))
                    .unwrap(),
                )
                .unwrap()
            };
            let v = load("examples");
            assert!(validator(&load("schemas/v1")).is_valid(&v));
            assert_eq!(parse(v.to_string().as_bytes()).unwrap(), v);
            if name == "event" {
                let mut e = v;
                e["future"] = json!(true);
                e["game"] = json!({"map":"map-003","driver":"branch-551","gpu":"unknown","content":"v002","rhi":"dx12","ram":"8-15"});
                assert!(event(&e));
                for (k, x) in [
                    ("game", json!({"serial":"123"})),
                    ("game", json!({"map":"C:/Project/Map"})),
                    ("game", json!({"gpu":"serial-123"})),
                    ("game", json!({"ram":"16384"})),
                    ("schema_version", json!(2)),
                    ("occurred_at", json!("badZ")),
                    ("event_id", json!("a".repeat(129))),
                ] {
                    let mut b = e.clone();
                    b[k] = x;
                    assert!(!event(&b));
                }
            }
        }
        assert!(parse(br#"{"a":[{"x":1,"x":2}]}"#).is_err());
    }
    #[test]
    fn contracts() {
        for o in OPS.iter() {
            assert!(matches!(
                o["effect"].as_str(),
                Some("read" | "proposal" | "spend")
            ));
            assert_eq!(o["transports"], json!(["cli", "rest", "mcp"]));
            assert!(!valid(
                o["name"].as_str().unwrap(),
                &json!({"cmd":"run"}),
                false
            ));
        }
        assert!(valid(
            "get_context",
            &json!({"project_id":"tide","issue_id":"i1"}),
            false
        ));
        assert!(!valid("delete", &json!({}), false));
    }
}
