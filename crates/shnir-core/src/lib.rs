#![forbid(unsafe_code)]
use regex::Regex;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;
/// Inclusive upper bounds. The final counter covers every longer frame.
pub const FRAME_MS: [u32; 16] = [
    4, 8, 12, 16, 17, 20, 25, 33, 34, 40, 50, 67, 100, 200, 500, 1000,
];

pub fn frame_summary(bins: &[u64; 17]) -> V {
    let count: u64 = bins.iter().sum();
    let rank = |percent: u64| {
        if count == 0 {
            return V::Null;
        }
        let target = (count * percent).div_ceil(100);
        let mut sum = 0;
        let i = bins
            .iter()
            .position(|v| {
                sum += v;
                sum >= target
            })
            .unwrap_or(16);
        json!({"above_ms":i.checked_sub(1).map(|p|FRAME_MS[p]).unwrap_or(0),"through_ms":FRAME_MS.get(i)})
    };
    json!({"frames":count,"p50":rank(50),"p95":rank(95),"p99":rank(99)})
}
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:bearer\s+|(?:password|passwd|secret|api[_-]?key|token|authorization|cookie)\s*[:=]\s*|https?://|shn_)[^\r\n]*|[\w.+-]+@[\w.-]+\.\w+"#).unwrap()
});
static VOLATILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)0x[0-9a-f]+|\b\d+\b").unwrap());
pub fn scrub(s: &str) -> String {
    SECRET.replace_all(s, "[redacted]").into_owned()
}
fn clean(v: &mut V) {
    match v {
        V::String(s) => *s = scrub(s),
        V::Array(a) => a.iter_mut().for_each(clean),
        V::Object(o) => {
            o.retain(|k, _| {
                let s = k.to_ascii_lowercase();
                ![
                    "password",
                    "secret",
                    "token",
                    "api_key",
                    "authorization",
                    "cookie",
                    "email",
                    "key",
                    "passwd",
                ]
                .iter()
                .any(|w| s.contains(w))
                    && !SECRET.is_match(k)
            });
            o.values_mut().for_each(clean)
        }
        _ => {}
    }
}
fn fields(v: &mut V, allowed: &[&str]) {
    if let Some(o) = v.as_object_mut() {
        o.retain(|k, _| allowed.contains(&k.as_str()))
    }
}
/// Closed set of non-identifying cohorts. No free-form adapter strings or paths.
pub fn game_value<'a>(field: &str, value: &'a str) -> Option<&'a str> {
    let numbered = |prefix: &str| {
        value
            .strip_prefix(prefix)
            .is_some_and(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
    };
    let valid = match field {
        "map" => matches!(value, "Entry" | "Arena" | "Cove") || numbered("map-"),
        "content" => numbered("v"),
        "rhi" => matches!(
            value,
            "dx11" | "dx12" | "vulkan" | "metal" | "opengl" | "null"
        ),
        "gpu" => matches!(
            value,
            "nvidia-gtx"
                | "nvidia-rtx20"
                | "nvidia-rtx30"
                | "nvidia-rtx40"
                | "nvidia-rtx50"
                | "amd-rdna1"
                | "amd-rdna2"
                | "amd-rdna3"
                | "amd-rdna4"
                | "intel-arc"
                | "integrated"
                | "software"
                | "other"
        ),
        "ram" => matches!(value, "lt8" | "8-15" | "16-31" | "32-63" | "64plus"),
        "driver" => numbered("branch-"),
        _ => return None,
    };
    Some(if valid { value } else { "unknown" })
}
pub fn sanitize(v: &mut V) {
    fields(
        v,
        &[
            "schema_version",
            "environment",
            "kind",
            "severity",
            "event_id",
            "occurred_at",
            "component",
            "channel",
            "build_id",
            "session_id",
            "fingerprint",
            "reason",
            "message",
            "exception",
            "tags",
            "game",
            "performance",
            "episode_id",
            "breadcrumbs",
            "attachments",
        ],
    );
    if let Some(game) = v.get_mut("game").and_then(V::as_object_mut) {
        game.retain(|name, value| {
            let Some(label) = game_value(name, value.as_str().unwrap_or_default()) else {
                return false;
            };
            *value = json!(label);
            true
        });
    }
    if let Some(tags) = v.get_mut("tags").and_then(V::as_object_mut) {
        for key in ["map", "ue_map"] {
            if let Some(value) = tags.get_mut(key) {
                *value = json!(game_value("map", value.as_str().unwrap_or_default()));
            }
        }
    }
    if let Some(x) = v.get_mut("exception") {
        fields(x, &["type", "module", "message", "frames"]);
        if let Some(frames) = x.get_mut("frames").and_then(V::as_array_mut) {
            for f in frames {
                fields(f, &["module", "function", "file", "line", "rva"]);
                for k in ["file", "module"] {
                    if let Some(s) = f[k].as_str() {
                        f[k] = json!(s.rsplit(['/', '\\']).next());
                    }
                }
            }
        }
    }
    for (k, allowed) in [
        ("breadcrumbs", &["at", "category", "action"][..]),
        ("attachments", &["file_id", "kind", "size", "sha256"][..]),
    ] {
        if let Some(a) = v.get_mut(k).and_then(V::as_array_mut) {
            for x in a {
                fields(x, allowed)
            }
        }
    }
    for key in ["exception", "message", "tags", "breadcrumbs", "reason"] {
        if let Some(x) = v.get_mut(key) {
            clean(x)
        }
    }
}
pub fn title(v: &V) -> String {
    // User comments must not surface in agent-visible titles or search results.
    if v["kind"] == "feedback" {
        return "User feedback".to_string();
    }
    [
        &v["exception"]["type"],
        &v["message"],
        &v["reason"],
        &v["kind"],
    ]
    .into_iter()
    .find_map(V::as_str)
    .unwrap_or("event")
    .chars()
    .take(180)
    .collect()
}
pub fn grouping(v: &V) -> (String, &'static str) {
    let e = &v["exception"];
    let mut symbols = vec![];
    let mut raw = vec![];
    if let Some(a) = e["frames"].as_array() {
        for f in a {
            if f["project"] == false {
                continue;
            }
            let m = f["module"].as_str().unwrap_or_default();
            if ["ntdll.dll", "kernel32.dll", "kernelbase.dll", "libc.so.6"]
                .contains(&m.to_ascii_lowercase().as_str())
            {
                continue;
            }
            if let Some(fun) = f["function"].as_str().filter(|s| !s.is_empty()) {
                if symbols.len() < 5 {
                    symbols.push(json!([m, fun]));
                }
            } else if !f["rva"].is_null() && raw.len() < 5 {
                raw.push(json!([m, f["debug_id"], f["rva"]]));
            }
        }
    }
    let (mode, key) = if let Some(fp) = v.get("fingerprint") {
        ("custom", fp.clone())
    } else if !symbols.is_empty() {
        ("frames", json!(symbols))
    } else if !raw.is_empty() {
        ("provisional", json!([v["build_id"], raw]))
    } else {
        let msg = e["message"]
            .as_str()
            .or(v["message"].as_str())
            .or(v["reason"].as_str())
            .unwrap_or_default();
        (
            "message",
            json!([v["component"], e["module"], VOLATILE.replace_all(msg, "#")]),
        )
    };
    let bytes = json!([1, v["kind"], e["type"], mode, key]).to_string();
    (format!("{:x}", Sha256::digest(bytes)), mode)
}
pub fn transition(old: &str, new: &str) -> bool {
    old == new
        || match old {
            "New" | "Investigating" | "Open" | "Regressed" => {
                matches!(new, "Open" | "Investigating" | "Resolved" | "Ignored")
            }
            "Resolved" | "Ignored" => matches!(new, "Archived" | "Open"),
            "Archived" => new == "Open",
            _ => false,
        }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_and_private() {
        let mut x = json!({"kind":"error","tags":{"secret":"no","public":"bearer dummy"},"stray":1,"exception":{"frames":[{"module":"a","function":"f","file":"C:\\tmp\\a.cpp","line":2}]}});
        sanitize(&mut x);
        assert_eq!(x["tags"], json!({"public":"[redacted]"}));
        assert!(x.get("stray").is_none());
        assert_eq!(x["exception"]["frames"][0]["file"], "a.cpp");
        let k = grouping(&x);
        x["build_id"] = json!("new");
        x["exception"]["frames"][0]["line"] = json!(7);
        assert_eq!(k, grouping(&x));
        x["exception"]["frames"][0]["function"] = json!("g");
        assert_ne!(k, grouping(&x));
    }
}
