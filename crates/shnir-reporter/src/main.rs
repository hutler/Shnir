#![forbid(unsafe_code)]
use anyhow::{Result, ensure};
use clap::Parser;
use reqwest::Client;
use serde_json::{Value as V, json};
use shnir_sdk::{Outcome, Queue, now};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(long)]
    queue: PathBuf,
    #[arg(long)]
    project: String,
    #[arg(long)]
    server: String,
    #[arg(long)]
    ca: PathBuf,
    #[arg(long)]
    token_file: PathBuf,
    /// Maximum total wait for scheduled retries. Zero drains ready records only.
    #[arg(long, default_value_t = 0)]
    wait_seconds: u32,
    #[arg(long,default_value_t=8,value_parser=clap::value_parser!(u64).range(1..=60))]
    timeout: u64,
}
fn retry_after(value: &str) -> Option<i64> {
    let t = value
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
        .or_else(|| {
            httpdate::parse_http_date(value)
                .ok()?
                .duration_since(SystemTime::now())
                .ok()
        })?;
    Some(t.as_millis().min(i64::MAX as u128) as i64)
}
async fn run(a: Args) -> Result<V> {
    let q = Queue::at(&a.queue, &a.project)?;
    let Some(_lock) = q.sender()? else {
        return Ok(json!({"status":"busy","sent":0}));
    };
    let origin = url::Url::parse(&a.server)?;
    ensure!(
        origin.scheme() == "https"
            && origin.host().is_some()
            && origin.username().is_empty()
            && origin.password().is_none()
            && origin.query().is_none()
            && origin.fragment().is_none()
            && origin.path() == "/",
        "invalid_origin"
    );
    let url = origin.join(&format!("/api/v1/projects/{}/events", a.project))?;
    let token = fs::read_to_string(a.token_file)?;
    let ca = reqwest::Certificate::from_pem(&fs::read(a.ca)?)?;
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(a.timeout))
        .tls_built_in_root_certs(false)
        .add_root_certificate(ca)
        .build()?;
    let (mut sent, mut rejected) = (0u32, 0u32);
    let deadline = Instant::now() + Duration::from_secs(a.wait_seconds.into());
    let status = loop {
        if q.status()?["consent"] != true {
            break "disabled";
        }
        let Some(item) = q.next()? else {
            break "drained";
        };
        let wait = item.after.saturating_sub(now());
        if wait > 0 {
            if Instant::now() >= deadline {
                break "retry_pending";
            }
            tokio::time::sleep(Duration::from_millis(wait.min(200) as u64)).await;
            continue;
        }
        if !shnir_protocol::event(&item.event) || item.event.get("attachments").is_some() {
            q.finish(item, Outcome::Reject)?;
            rejected += 1;
            continue;
        }
        if !q.allowed(&item) {
            break "disabled";
        }
        let response = client
            .post(url.clone())
            .bearer_auth(token.trim())
            .json(&item.event)
            .send()
            .await;
        let mut delay = 0;
        if let Ok(resp) = response {
            let code = resp.status();
            if code.is_success() {
                if let Ok(receipt) = resp.json::<V>().await
                    && receipt["event_id"] == item.event["event_id"]
                    && receipt["receipt_id"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
                {
                    q.finish(item, Outcome::Sent)?;
                    sent += 1;
                    continue;
                }
            } else if matches!(code.as_u16(), 401 | 403) {
                break "access_denied";
            } else if code.is_client_error() && !matches!(code.as_u16(), 408 | 425 | 429) {
                q.finish(item, Outcome::Reject)?;
                rejected += 1;
                continue;
            } else if let Some(t) = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(retry_after)
            {
                delay = t
            }
        }
        let jitter = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .subsec_nanos()
            % 250;
        let backoff = (250i64 << item.attempt.min(8)) + i64::from(jitter);
        q.finish(item, Outcome::Retry(delay.max(backoff)))?;
        if Instant::now() >= deadline {
            break "retry_pending";
        }
    };
    Ok(
        json!({"schema_version":1,"status":status,"sent":sent,"rejected":rejected,"queue":q.status()?}),
    )
}
#[tokio::main]
async fn main() -> std::process::ExitCode {
    let v = run(Args::parse())
        .await
        .unwrap_or_else(|_| json!({"status":"invalid_config_or_queue"}));
    println!("{v}");
    match v["status"].as_str() {
        Some("drained" | "disabled" | "busy") => std::process::ExitCode::SUCCESS,
        Some("retry_pending") => 6.into(),
        _ => 1.into(),
    }
}
