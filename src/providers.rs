use crate::Result;
use clap::{Args, ValueEnum};
use serde_json::{json, Value};
use std::{env, net::IpAddr, time::Duration};
use url::{Host, Url};

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum Provider {
    Ollama,
    OpenaiCompatible,
    Anthropic,
}

#[derive(Args, Clone)]
pub struct ProviderOptions {
    #[arg(long, value_enum)]
    provider: Provider,
    #[arg(long)]
    model: String,
    #[arg(long)]
    base_url: Option<String>,
    /// Read this environment variable for the API key.
    #[arg(long)]
    api_key_env: Option<String>,
    /// Allow the request to go to a remote HTTPS endpoint.
    #[arg(long)]
    allow_remote: bool,
    #[arg(long, default_value_t = 90.0)]
    timeout: f64,
}

fn loopback(host: Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => IpAddr::from(ip).is_loopback(),
        Host::Ipv6(ip) => IpAddr::from(ip).is_loopback(),
    }
}

fn endpoint(options: &ProviderOptions) -> Result<(Url, bool)> {
    let (base, suffix) = match options.provider {
        Provider::Ollama => (
            options
                .base_url
                .as_deref()
                .unwrap_or("http://127.0.0.1:11434"),
            "api/chat",
        ),
        Provider::OpenaiCompatible => (
            options
                .base_url
                .as_deref()
                .ok_or("openai-compatible requires base_url with its API prefix, such as /v1")?,
            "chat/completions",
        ),
        Provider::Anthropic => (
            options
                .base_url
                .as_deref()
                .unwrap_or("https://api.anthropic.com"),
            "v1/messages",
        ),
    };
    if base.len() > 4096
        || base.trim() != base
        || base.contains('\\')
        || base.chars().any(char::is_control)
    {
        return Err("Invalid provider URL".into());
    }
    let mut url = Url::parse(base).map_err(|_| "Invalid provider URL")?;
    let host = url.host().ok_or("Invalid provider URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "Provider URL must be an HTTP(S) URL without credentials, query, or fragment".into(),
        );
    }
    let local = loopback(host);
    if !local && !options.allow_remote {
        return Err("Remote provider access requires --allow-remote".into());
    }
    if !local && url.scheme() != "https" {
        return Err("Remote provider URLs must use HTTPS".into());
    }
    url.set_path(&format!("{}/{}", url.path().trim_end_matches('/'), suffix));
    Ok((url, local))
}

fn key(name: Option<&str>) -> Result<Option<String>> {
    let Some(name) = name else { return Ok(None) };
    let mut chars = name.chars();
    if !chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        || !chars.all(|c| c == '_' || c.is_alphanumeric())
    {
        return Err("api_key_env must be an environment variable name".into());
    }
    let value = env::var(name)
        .map_err(|_| "The configured API key environment variable is unset or empty")?;
    if value.is_empty() {
        return Err("The configured API key environment variable is unset or empty".into());
    }
    if value.contains(['\r', '\n']) || value.len() > 16_384 {
        return Err("The configured API key has an invalid value".into());
    }
    Ok(Some(value))
}

fn extract(provider: Provider, data: Value) -> Result<String> {
    let unexpected = "Provider returned an unexpected response shape";
    let missing = "Provider returned no text; verify the selected model supports text chat";
    if !data.is_object() {
        return Err(unexpected.into());
    }
    if data.get("error").is_some() || (provider == Provider::Anthropic && data["type"] == "error") {
        return Err("Provider returned an error response".into());
    }
    let text = match provider {
        Provider::Ollama => data
            .pointer("/message/content")
            .ok_or(unexpected)?
            .as_str()
            .ok_or(missing)?
            .to_owned(),
        Provider::OpenaiCompatible => data
            .pointer("/choices/0/message/content")
            .ok_or(unexpected)?
            .as_str()
            .ok_or(missing)?
            .to_owned(),
        Provider::Anthropic => {
            let mut output = String::new();
            for block in data["content"].as_array().ok_or(unexpected)? {
                if block["type"] == "text" {
                    output.push_str(block["text"].as_str().ok_or(unexpected)?);
                }
            }
            output
        }
    };
    if text.trim().is_empty() {
        return Err("Provider returned empty text; verify the selected model and try again".into());
    }
    if text.chars().count() > 1_000_000 {
        return Err("Provider response text exceeds the configured size limit".into());
    }
    Ok(text)
}

pub fn generate(options: &ProviderOptions, request: &str) -> Result<String> {
    let model = options.model.trim();
    if model.is_empty() || options.model.chars().count() > 512 {
        return Err("Model must be a non-empty string of at most 512 characters".into());
    }
    if !options.timeout.is_finite() || options.timeout <= 0.0 || options.timeout > 600.0 {
        return Err("timeout must be greater than 0 and at most 600 seconds".into());
    }
    if request.trim().is_empty() || request.len() > 1_000_000 - 4096 {
        return Err("Request is empty or exceeds the configured size limit".into());
    }
    let (url, local) = endpoint(options)?;
    let key = key(options.api_key_env.as_deref())?;
    let mut payload = json!({"model":model, "messages":[{"role":"user","content":request}]});
    if options.provider != Provider::Anthropic {
        payload["stream"] = json!(false);
    }
    if options.provider != Provider::Ollama {
        let field = if options.provider == Provider::OpenaiCompatible
            && url.host_str() == Some("api.openai.com")
        {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        payload[field] = json!(4096);
    }
    let body = serde_json::to_vec(&payload)?;
    if body.len() > 1_000_000 {
        return Err("Request exceeds the configured size limit".into());
    }
    let mut config = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs_f64(options.timeout)));
    if local {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config.build().into();
    let mut req = agent
        .post(url.as_str())
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("User-Agent", "prompt-forge-harness/1");
    if options.provider == Provider::Anthropic {
        req = req.header("anthropic-version", "2023-06-01");
        if let Some(key) = key {
            req = req.header("x-api-key", &key);
        }
    } else if let Some(key) = key {
        req = req.header("Authorization", &format!("Bearer {key}"));
    }
    let mut response = req.send(&body).map_err(|error| match error {
        ureq::Error::Timeout(_) => "Provider request timed out",
        _ => "Could not reach provider",
    })?;
    let status = response.status();
    if status.is_redirection() {
        return Err("Provider redirects are not followed".into());
    }
    if !status.is_success() {
        return Err(format!("Provider request failed with HTTP {}", status.as_u16()).into());
    }
    let media_type = response
        .headers()
        .get("Content-Type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if media_type != "application/json" && !media_type.ends_with("+json") {
        return Err("Provider returned a non-JSON response".into());
    }
    let raw = response
        .body_mut()
        .with_config()
        .limit(2_000_000)
        .read_to_vec()
        .map_err(|error| match error {
            ureq::Error::BodyExceedsLimit(_) => {
                "Provider response exceeds the configured size limit"
            }
            _ => "Could not read provider response",
        })?;
    extract(
        options.provider,
        serde_json::from_slice(&raw).map_err(|_| "Provider returned invalid JSON")?,
    )
}
