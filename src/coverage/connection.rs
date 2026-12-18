//! Network access is selected by the operator. Repository settings can
//! reference a profile but cannot define an address or a credential source.
use super::config::Source;
use crate::{cli::Options, config::plan::Plan};
use krafka::auth::{AuthConfig, TlsConfig};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env, fs,
    net::IpAddr,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connections {
    connections: BTreeMap<String, Profile>,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Profile {
    Kafka {
        brokers: Vec<String>,
        topics: Vec<String>,
        security: String,
        mechanism: Option<String>,
        username_env: Option<String>,
        password_env: Option<String>,
        ca_file: Option<PathBuf>,
    },
    ClickHouse {
        url: String,
        tables: Vec<String>,
        username_env: Option<String>,
        password_env: Option<String>,
        ca_file: Option<PathBuf>,
    },
}

pub struct Broker {
    pub bootstrap: String,
    pub auth: AuthConfig,
    pub local: bool,
}
pub struct Warehouse {
    pub url: String,
    pub credentials: Option<(String, String)>,
    pub ca: Option<Vec<u8>>,
}
pub enum Connection {
    File,
    Kafka(Box<Broker>),
    ClickHouse(Warehouse),
}

pub fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|v| v.is_loopback())
}
fn secret(name: &str) -> Result<String, String> {
    if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Err("Invalid coverage credential variable name".into());
    }
    env::var(name)
        .ok()
        .filter(|v| !v.is_empty() && !v.contains(['\r', '\n']))
        .ok_or_else(|| "A required coverage credential is missing or invalid".into())
}
fn credentials(
    user: Option<String>,
    pass: Option<String>,
) -> Result<Option<(String, String)>, String> {
    match (user, pass) {
        (None, None) => Ok(None),
        (Some(u), Some(p)) => Ok(Some((secret(&u)?, secret(&p)?))),
        _ => Err("Provide both usernameEnv and passwordEnv".into()),
    }
}
fn certificate(dir: &Path, path: Option<PathBuf>) -> Result<Option<Vec<u8>>, String> {
    path.map(|file| {
        fs::read(dir.join(file)).map_err(|_| "Cannot read coverage CA certificate".to_string())
    })
    .transpose()
}

pub fn open(source: &Source, cli: &Options, plan: &Plan) -> Result<Connection, String> {
    let id = match source {
        Source::Jsonl { .. } => return Ok(Connection::File),
        Source::Kafka { connection, .. } | Source::ClickHouse { connection, .. } => connection,
    };
    let path=cli.coverage.connections.clone().or_else(||env::var_os("OPENTP_COVERAGE_CONNECTIONS").map(PathBuf::from))
        .ok_or("Pass --connections FILE or set OPENTP_COVERAGE_CONNECTIONS to a trusted local profile file")?;
    let file = path
        .canonicalize()
        .map_err(|_| "Cannot open the local coverage connections file")?;
    for root in [&plan.root, &cli.root] {
        let root = root
            .canonicalize()
            .map_err(|_| "Cannot verify coverage root")?;
        if file.starts_with(root) {
            return Err("Keep coverage connections outside the plan and application roots".into());
        }
    }
    if !file.is_file() || file.metadata().map_or(true, |m| m.len() > 1_048_576) {
        return Err("Expected a regular connections file of at most 1 MiB".into());
    }
    let dir = file.parent().ok_or("Invalid connections directory")?;
    let doc = crate::config::read(&file).map_err(|_| "Cannot parse coverage connections")?;
    if !doc.merges.is_empty() {
        return Err("Coverage connections do not allow YAML merge keys".into());
    }
    let mut profiles: Connections =
        serde_json::from_value(doc.value).map_err(|_| "Invalid local coverage connections file")?;
    let profile = profiles
        .connections
        .remove(id)
        .ok_or("Missing local profile for the selected coverage source")?;
    match (source, profile) {
        (
            Source::Kafka { topic, .. },
            Profile::Kafka {
                brokers,
                topics,
                security,
                mechanism,
                username_env,
                password_env,
                ca_file,
            },
        ) => {
            if !topics.contains(topic) {
                return Err("Kafka topic is outside the profile allowlist".into());
            }
            let local = security == "plaintext";
            if brokers.is_empty()
                || brokers.iter().any(|b| {
                    b.parse::<ureq::http::uri::Authority>().map_or(true, |uri| {
                        uri.port_u16().is_none_or(|n| n == 0)
                            || uri.host().is_empty()
                            || b.contains(['@', ','])
                            || (local && !loopback(uri.host()))
                    })
                })
            {
                return Err("Expected host:port brokers. Plaintext is limited to loopback".into());
            }
            let auth = if local {
                if username_env.is_some()
                    || password_env.is_some()
                    || mechanism.is_some()
                    || ca_file.is_some()
                {
                    return Err(
                        "Plaintext Kafka test profiles cannot include credentials or TLS settings"
                            .into(),
                    );
                }
                AuthConfig::plaintext()
            } else {
                let mut tls = TlsConfig::new();
                if let Some(pem) = certificate(dir, ca_file)? {
                    tls = tls.with_ca_cert_pem(pem);
                }
                match (
                    security.as_str(),
                    mechanism.as_deref(),
                    credentials(username_env, password_env)?,
                ) {
                    ("tls", None, None) => AuthConfig::ssl(tls),
                    ("sasl_tls", Some("scram_sha_256"), Some((u, p))) => {
                        AuthConfig::sasl_scram_sha256(u, p).with_tls(tls)
                    }
                    ("sasl_tls", Some("scram_sha_512"), Some((u, p))) => {
                        AuthConfig::sasl_scram_sha512(u, p).with_tls(tls)
                    }
                    _ => return Err(
                        "Expected tls or sasl_tls with a supported SCRAM mechanism and credentials"
                            .into(),
                    ),
                }
            };
            Ok(Connection::Kafka(Box::new(Broker {
                bootstrap: brokers.join(","),
                auth,
                local,
            })))
        }
        (
            Source::ClickHouse {
                database, table, ..
            },
            Profile::ClickHouse {
                url,
                tables,
                username_env,
                password_env,
                ca_file,
            },
        ) => {
            if !tables.contains(&format!("{database}.{table}")) {
                return Err("ClickHouse table is outside the profile allowlist".into());
            }
            let uri = url
                .parse::<ureq::http::Uri>()
                .map_err(|_| "Invalid ClickHouse URL")?;
            if !matches!(uri.scheme_str(), Some("https" | "http"))
                || uri.host().is_none()
                || url.contains(['@', '?', '#'])
                || uri.path() != "/"
            {
                return Err(
                    "ClickHouse needs an origin URL without path, credentials or parameters".into(),
                );
            }
            if uri.scheme_str() != Some("https")
                && (!loopback(uri.host().unwrap())
                    || username_env.is_some()
                    || password_env.is_some()
                    || ca_file.is_some())
            {
                return Err(
                    "Use HTTPS for ClickHouse. Only anonymous loopback tests may use HTTP".into(),
                );
            }
            Ok(Connection::ClickHouse(Warehouse {
                url,
                credentials: credentials(username_env, password_env)?,
                ca: certificate(dir, ca_file)?,
            }))
        }
        _ => Err("Coverage connection type does not match the selected source".into()),
    }
}
