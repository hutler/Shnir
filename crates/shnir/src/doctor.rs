//! Offline checks never consume credentials or use addresses from a project file.
use super::*;

pub(super) fn profile_from_file(file: &Path) -> Result<V> {
    ensure!(file.metadata()?.len() <= 32768, "profile size");
    let value = read(file)?;
    ensure!(shnir_protocol::suite(&value), "profile schema");
    for name in ["shnir", "smelter", "lode"] {
        if let Some(service) = value.get(name) {
            let origin = url::Url::parse(service["origin"].as_str().context("missing origin")?)?;
            ensure!(
                origin.host().is_some() && origin.port() != Some(0),
                "invalid origin"
            );
            if let Some(branch) = service["branch"].as_str() {
                ensure!(branch.split('/').all(shnir_protocol::id), "invalid branch");
            }
        }
    }
    Ok(value)
}
fn fail(mut result: V, code: &str, next: &str) -> V {
    result["ok"] = json!(false);
    result["error"] = json!({"code":code,"next":next});
    result
}
fn network_failure(v: V, err: &reqwest::Error, fallback: &str) -> V {
    use std::error::Error;
    let mut cause: Option<&(dyn Error + 'static)> = Some(err);
    while let Some(e) = cause {
        let tls = e.downcast_ref::<rustls::Error>();
        if let Some(rustls::Error::InvalidCertificate(reason)) = tls {
            match reason {
                rustls::CertificateError::Expired
                | rustls::CertificateError::ExpiredContext { .. } => {
                    return fail(
                        v,
                        "certificate_expired",
                        "verify_clock_and_renew_certificate",
                    );
                }
                rustls::CertificateError::NotValidYet
                | rustls::CertificateError::NotValidYetContext { .. } => {
                    return fail(
                        v,
                        "certificate_not_yet_valid",
                        "verify_clock_and_certificate",
                    );
                }
                _ => {}
            }
        }
        cause = match e
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
        {
            Some(nested) => Some(nested),
            None => e.source(),
        };
    }
    fail(v, "unavailable", fallback)
}
/// The profile is untrusted. Credentials and the expected origin come from the operator.
pub async fn peer(c: &Cli, name: &str, file: &Path, token: Option<&Path>) -> V {
    let mut out =
        json!({"schema_version":1,"product":name,"mode":"online","changed":false,"ok":true});
    let Ok(profile) = profile_from_file(file) else {
        return fail(out, "invalid_profile", "validate_suite_v1");
    };
    let Some(origin) = profile[name]["origin"].as_str() else {
        return fail(out, "not_configured", "check_optional_service");
    };
    if origin.trim_end_matches('/') != c.server.trim_end_matches('/') {
        return fail(out, "origin_mismatch", "verify_server_and_profile");
    }
    let Some(ca) =
        c.ca.as_ref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| reqwest::Certificate::from_pem(&bytes).ok())
    else {
        return fail(out, "invalid_ca", "supply_peer_ca");
    };
    let Ok(client) = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .tls_built_in_root_certs(false)
        .add_root_certificate(ca)
        .timeout(Duration::from_secs(8))
        .build()
    else {
        return fail(out, "invalid_client_config", "check_tls");
    };
    let endpoint = if name == "smelter" { "access" } else { "info" };
    let mut request = client.get(format!(
        "{}/api/v1/{endpoint}",
        origin.trim_end_matches('/')
    ));
    if name == "smelter" {
        let Some(key) = token
            .and_then(|path| fs::read_to_string(path).ok())
            .filter(|s| !s.trim().is_empty() && !s.trim().starts_with("shn_"))
        else {
            return fail(out, "peer_token_required", "supply_smelter_reader_token");
        };
        request = request.bearer_auth(key.trim());
    } else if token.is_some() {
        return fail(out, "unexpected_credential", "omit_peer_token");
    }
    let mut response = match request.send().await {
        Ok(v) => v,
        Err(e) => return network_failure(out, &e, "check_peer_tls_and_network"),
    };
    match response.status().as_u16() {
        200 => (),
        401 | 403 => return fail(out, "access_denied", "verify_peer_credential"),
        500..=599 => return fail(out, "unavailable", "check_peer_health"),
        _ => return fail(out, "incompatible_response", "verify_peer_api_v1"),
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if bytes.len() + chunk.len() <= 32768 => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(None) => break,
            _ => return fail(out, "incompatible_response", "check_peer_response"),
        }
    }
    let body: V = serde_json::from_slice(&bytes).unwrap_or_default();
    if name == "lode" {
        if body["api_version"] != "1" || !body["server_version"].is_string() {
            return fail(out, "unsupported_version", "verify_lode_api_v1");
        }
        out["check"] = json!("info");
    } else {
        if body["role"] != "reader" || !body["ai"].is_boolean() {
            return fail(out, "incompatible_response", "verify_smelter_reader_access");
        }
        out["check"] = json!("reader_access");
    }
    out["api_version"] = json!(1);
    out
}
pub async fn check(c: &Cli, profile: Option<&Path>, online: bool, listen: Option<SocketAddr>) -> V {
    let mut result = json!({"schema_version":1,"product":"shnir","client_version":env!("CARGO_PKG_VERSION"),"mode":if online{"online"}else{"local"},"ok":true,"changed":false});
    let mut project = None;
    if let Some(file) = profile {
        let Ok(v) = profile_from_file(file) else {
            return fail(result, "invalid_profile", "validate_suite_v1");
        };
        if online
            && v["shnir"]["origin"]
                .as_str()
                .map(|s| s.trim_end_matches('/'))
                != Some(c.server.trim_end_matches('/'))
        {
            return fail(result, "origin_mismatch", "verify_server_and_profile");
        }
        project = v["shnir"]["project_id"].as_str().map(str::to_owned);
        result["profile"] = json!({"project":v["project"],"project_id":project,"smelter":v.get("smelter").is_some(),"lode":v.get("lode").is_some(),"integration_status":"configuration_only"});
    }
    if !online {
        if let Some(addr) = listen {
            if std::net::TcpListener::bind(addr).is_err() {
                return fail(result, "listen_unavailable", "check_address_and_port");
            }
            result["port_available"] = json!(true);
        }
        let root = &c.data_dir;
        if !root.exists() {
            result["installation"] = json!("absent");
            return fail(result, "not_initialized", "init");
        }
        if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return fail(result, "invalid_data_dir", "check_data_dir");
        }
        let missing: Vec<_> = ["cert.pem", "key.pem", "shnir.db", "admin.token"]
            .into_iter()
            .filter(|name| {
                !root
                    .join(name)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 0)
            })
            .collect();
        if !missing.is_empty() {
            result["missing"] = json!(missing);
            return fail(
                result,
                "incomplete_installation",
                "verify_existing_files_before_recovery",
            );
        }
        if !shnir_store::has_space(root, 0).unwrap_or(false) {
            return fail(result, "storage_full", "check_disk_space");
        }
        if axum_server::tls_rustls::RustlsConfig::from_pem_file(
            root.join("cert.pem"),
            root.join("key.pem"),
        )
        .await
        .is_err()
        {
            return fail(
                result,
                "invalid_tls_pair",
                "check_certificate_and_private_key",
            );
        }
        result["installation"] = json!("files_present");
        result["next"] = json!("check_online_after_start");
        return result;
    }
    if c.token_file.is_none() {
        return fail(result, "token_file_required", "supply_delegated_token_file");
    }
    let Ok(remote) = Remote::new(c) else {
        return fail(
            result,
            "invalid_client_config",
            "check_origin_ca_and_token_file",
        );
    };
    let request = async |path: &str| {
        let response = remote
            .request(Method::GET, path)
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .ok()?;
        response.json::<V>().await.ok()
    };
    let ready = match remote
        .request(Method::GET, "/health/ready")
        .timeout(Duration::from_secs(8))
        .send()
        .await
    {
        Err(e) => return network_failure(result, &e, "check_server_tls_and_network"),
        Ok(response) => response.json::<V>().await.unwrap_or_default(),
    };
    if ready["ok"] != true {
        return fail(result, "not_ready", "check_storage_and_database");
    }
    result["ready"] = json!(true);
    let Some(identity) = request("/access").await else {
        return fail(result, "unavailable", "check_server_tls_and_network");
    };
    if identity["error"]["code"] == "unauthenticated" {
        return fail(
            result,
            "unauthenticated",
            "verify_token_expiry_and_revocation",
        );
    }
    if !identity["actor_id"].is_string() {
        return fail(result, "incompatible_response", "check_api_version");
    }
    result["identity"] = json!({"actor_id":identity["actor_id"],"role":identity["role"],"project_id":identity["project_id"],"scopes":identity["scopes"]});
    if let Some(p) = project
        && identity["role"] != "admin"
        && identity["project_id"] != p
    {
        return fail(result, "project_mismatch", "use_project_scoped_token");
    }
    let Some(caps) = request("/capabilities").await else {
        return fail(result, "unavailable", "retry_read_only_check");
    };
    let Some(ops) = caps["operations"].as_array() else {
        return fail(result, "capabilities_unavailable", "verify_access");
    };
    result["server_version"] = caps["server_version"].clone();
    result["api_version"] = caps["api_version"].clone();
    result["operations"] = json!(ops);
    if !caps["api_version"].is_null() && caps["api_version"] != 1 {
        return fail(result, "unsupported_version", "check_client_compatibility");
    }
    if caps["server_version"].is_null() {
        result["warning"] = json!("server_version_unknown")
    }
    result
}

pub fn sdk(c: &Cli, root: &Path, project: &str) -> V {
    let mut v = json!({"ok":false,"schema_version":1,"contract_version":1,"mode":"sdk","changed":false,"network":false});
    let Ok(queue) = shnir_sdk::Queue::at(root, project) else {
        return fail(v, "invalid_project", "check_project");
    };
    let ca = c.ca.clone().unwrap_or_else(|| c.data_dir.join("cert.pem"));
    let valid = fs::read(ca)
        .ok()
        .and_then(|b| reqwest::Certificate::from_pem(&b).ok())
        .is_some_and(|cert| {
            Client::builder()
                .tls_built_in_root_certs(false)
                .add_root_certificate(cert)
                .build()
                .is_ok()
        });
    v["tls"] = json!({"ca_loadable":valid,"handshake_checked":false});
    let Ok(state) = queue.status() else {
        return fail(v, "queue_missing", "initialize_sdk_with_consent");
    };
    v["queue"] = state;
    if v["queue"]["consent"] != true {
        return fail(v, "consent_denied", "do_not_send");
    }
    if !valid {
        return fail(v, "invalid_ca", "check_ca_file");
    }
    v["ok"] = json!(true);
    v
}
