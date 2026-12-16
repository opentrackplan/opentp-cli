//! Only on-disk checks may send requests. Environment access is explicit and
//! interpolation completes before any cache lookup or network operation.
use super::rules::{fail, pass};
use crate::model::{entries, text};
use indexmap::IndexSet;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::LazyLock,
    time::{Duration, Instant},
};
use ureq::Agent;

#[derive(Default)]
pub struct Client {
    cache: RefCell<HashMap<String, (Instant, Value)>>,
    agents: RefCell<HashMap<u64, Agent>>,
}
pub struct Request {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Value>,
    pub timeout: u64,
}
pub enum Failure {
    Timeout,
    Network(String),
}
impl Client {
    pub fn call(&self, value: &Value, config: &Value, context: &Value, params: &Value) -> Value {
        self.execute(
            value,
            config,
            context,
            params,
            |k| std::env::var(k).ok(),
            |r| self.send(r),
        )
    }
    fn send(&self, r: &Request) -> Result<(u16, Value), Failure> {
        let mut agents = self.agents.borrow_mut();
        let agent = agents.entry(r.timeout).or_insert_with(|| {
            Agent::new_with_config(
                Agent::config_builder()
                    .http_status_as_error(false)
                    .timeout_global(Some(Duration::from_millis(r.timeout)))
                    .build(),
            )
        });
        let mut builder = ureq::http::Request::builder()
            .method(r.method.as_str())
            .uri(r.url.as_str());
        for (k, v) in &r.headers {
            builder = builder.header(k, v)
        }
        let req = builder
            .body(r.body.as_ref().map(Value::to_string).unwrap_or_default())
            .map_err(|e| Failure::Network(e.to_string()))?;
        let mut response = agent.run(req).map_err(|e| match e {
            ureq::Error::Timeout(_) => Failure::Timeout,
            _ => Failure::Network(e.to_string()),
        })?;
        let status = response.status();
        let body = if status.is_success() {
            Value::Null
        } else {
            response.body_mut().read_json().unwrap_or_default()
        };
        Ok((status.as_u16(), body))
    }
    pub fn execute(
        &self,
        value: &Value,
        config: &Value,
        context: &Value,
        params: &Value,
        env: impl Fn(&str) -> Option<String>,
        mut send: impl FnMut(&Request) -> Result<(u16, Value), Failure>,
    ) -> Value {
        static VARIABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{([^}]+)\}").unwrap());
        let Some(url) = config["url"].as_str().filter(|s| !s.is_empty()) else {
            return fail("WEBHOOK_MISSING_URL", r#"Webhook binding requires "url""#);
        };
        let permissions = env("OPENTP_WEBHOOK_ENV").unwrap_or_default();
        let allowed: HashSet<_> = permissions
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|v| !v.is_empty())
            .collect();
        let mut denied = IndexSet::new();
        let mut interpolate = |s: &str| {
            VARIABLE
                .replace_all(s, |c: &regex::Captures<'_>| {
                    if allowed.contains(&c[1]) {
                        env(&c[1]).unwrap_or_default()
                    } else {
                        denied.insert(c[1].to_owned());
                        String::new()
                    }
                })
                .into_owned()
        };
        let url = interpolate(url);
        let mut headers: Vec<_> = entries(&config["headers"])
            .map(|(k, v)| (k.clone(), interpolate(text(v))))
            .collect();
        if !denied.is_empty() {
            let vars: Vec<_> = denied.into_iter().collect();
            return fail(
                "WEBHOOK_ENV_NOT_ALLOWED",
                format!(
                    "Webhook check uses environment variables that OPENTP_WEBHOOK_ENV does not allow: {}. No request was sent (set OPENTP_WEBHOOK_ENV={} in the environment of the run to allow them)",
                    vars.join(", "),
                    vars.join(",")
                ),
            );
        }
        if !headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        {
            headers.push(("Content-Type".into(), "application/json".into()))
        }
        let method = config["method"].as_str().unwrap_or("POST");
        let timeout = config["timeout"].as_u64().unwrap_or(5000);
        let retries = config["retries"].as_u64().unwrap_or(0);
        let ttl = config["cache"].as_u64().unwrap_or(0);
        let cache_key =
            (ttl > 0).then(|| json!([url, context["fieldPath"], value, params]).to_string());
        if let Some(key) = &cache_key
            && let Some((expires, result)) = self.cache.borrow().get(key)
            && *expires > Instant::now()
        {
            return result.clone();
        }
        let body=(method!="GET").then(||json!({"field":context["fieldName"],"value":value,"params":params,"context":{"eventKey":context["eventKey"],"fieldPath":context["fieldPath"]}}));
        let request = Request {
            url,
            method: method.into(),
            headers,
            body,
            timeout,
        };
        let mut delay = Duration::from_millis(100);
        for attempt in 0..=retries {
            let result = match send(&request) {
                Ok((200..=299, _)) => pass(),
                Ok((status, body)) => {
                    let message = ["error", "message"]
                        .into_iter()
                        .find_map(|k| body[k].as_str().filter(|v| !v.is_empty()))
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("Webhook returned {status}"));
                    fail("WEBHOOK_VALIDATION_FAILED", message)
                }
                Err(_) if attempt < retries => {
                    std::thread::sleep(delay);
                    delay = delay.saturating_mul(2);
                    continue;
                }
                Err(Failure::Timeout) => {
                    return fail(
                        "WEBHOOK_TIMEOUT",
                        format!("Webhook timeout after {timeout}ms"),
                    );
                }
                Err(Failure::Network(s)) => {
                    return fail("WEBHOOK_ERROR", format!("Webhook error: {s}"));
                }
            };
            if let Some(key) = cache_key
                && let Some(expiry) = Instant::now().checked_add(Duration::from_millis(ttl))
            {
                self.cache
                    .borrow_mut()
                    .insert(key, (expiry, result.clone()));
            }
            return result;
        }
        unreachable!()
    }
}
