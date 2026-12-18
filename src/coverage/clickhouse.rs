//! Finite read-only projection. All identifiers and values have typed slots.
//! A successful status alone cannot prove that a streamed SELECT completed.
use super::{
    End, Session,
    config::{Source, seconds},
    connection::Warehouse,
    jsonl, now,
    report::stamp,
};
use std::{io::BufReader, time::Duration};
use ureq::{
    Agent,
    tls::{Certificate, TlsConfig},
};

fn client(ca: Option<&[u8]>) -> Result<Agent, String> {
    let mut cfg = Agent::config_builder()
        .max_redirects(0)
        .proxy(None)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)));
    if let Some(pem) = ca {
        let cert = Certificate::from_pem(pem).map_err(|_| "Invalid ClickHouse CA certificate")?;
        cfg = cfg.tls_config(TlsConfig::builder().root_certs([cert].into()).build());
    }
    Ok(cfg.build().into())
}

pub(super) fn run(s: &mut Session<'_>, connection: Warehouse) -> Result<End, String> {
    let Source::ClickHouse {
        database,
        table,
        timestamp,
        columns,
        since,
        ..
    } = &s.request.source
    else {
        unreachable!()
    };
    let field = s.request.routing.field.as_ref();
    if field.is_some_and(|k| !columns.contains(k)) {
        return Err("ClickHouse columns must include the target routing field".into());
    }
    for pair in &s.plan.pairs {
        for shape in &pair.versions {
            for field in shape.fields.keys() {
                if !columns.iter().any(|c| c == field) {
                    return Err(format!(
                        "Missing ClickHouse projection for plan field '{field}'. Include all effective fields or select a smaller scope"
                    ));
                }
            }
        }
    }
    let duration = s
        .request
        .options
        .since
        .as_ref()
        .or(since.as_ref())
        .ok_or("ClickHouse requires --since or a configured since duration")?;
    let end = now();
    let start = end - seconds(duration)? * 1000;
    if start < 0 {
        return Err("ClickHouse --since predates the Unix epoch".into());
    }
    s.source_info["timestampFrom"] = stamp(start).into();
    s.source_info["timestampUntil"] = stamp(end).into();

    let mut params = vec![
        ("param_db".to_string(), database.clone()),
        ("param_table".into(), table.clone()),
        ("param_ts".into(), timestamp.clone()),
        ("param_start".into(), start.to_string()),
        ("param_end".into(), end.to_string()),
        ("output_format_json_quote_64bit_integers".into(), "0".into()),
    ];
    let slots = columns
        .iter()
        .enumerate()
        .map(|(i, name)| {
            params.push((format!("param_c{i}"), name.to_string()));
            format!("{{c{i}:Identifier}}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut sql = format!(
        "SELECT {slots} FROM {{db:Identifier}}.{{table:Identifier}} \
        WHERE {{ts:Identifier}} >= fromUnixTimestamp64Milli({{start:Int64}}, 'UTC') \
        AND {{ts:Identifier}} < fromUnixTimestamp64Milli({{end:Int64}}, 'UTC')"
    );
    let limit = s.request.options.limit;
    if let Some(n) = limit {
        sql.push_str(" LIMIT {count:UInt64}");
        params.push(("param_count".into(), n.to_string()));
        s.source_info["ordering"] = "unspecified".into();
    }
    sql.push_str(" FORMAT JSONEachRow");
    let agent = client(connection.ca.as_deref())?;
    let mut request = agent
        .post(&connection.url)
        .header("Accept-Encoding", "identity")
        .query_pairs(params);
    if let Some((user, pass)) = connection.credentials {
        request = request
            .header("X-ClickHouse-User", user)
            .header("X-ClickHouse-Key", pass);
    }
    let response = request
        .send(sql.as_str())
        .map_err(|_| "ClickHouse request failed. Check URL, TLS, credentials and read access")?;
    if response.status() != 200
        || response
            .headers()
            .contains_key("X-ClickHouse-Exception-Code")
    {
        return Err(format!(
            "ClickHouse query failed (HTTP {}). Check projection, permissions and timestamp column",
            response.status().as_u16()
        ));
    }
    if response
        .headers()
        .get("Content-Encoding")
        .is_some_and(|v| v != "identity")
        || response
            .headers()
            .get("X-ClickHouse-Format")
            .is_some_and(|v| v != "JSONEachRow")
    {
        return Err("Unexpected ClickHouse response encoding or format".into());
    }
    let end = jsonl::stream(BufReader::new(response.into_body().into_reader()), s, true)?;
    match limit {
        Some(n) if s.state.totals.traffic.records > n => {
            Err("ClickHouse returned more rows than requested".into())
        }
        Some(n) if s.state.totals.traffic.records == n && end == End::Exhausted => Ok(End::Limit),
        _ => Ok(end),
    }
}
