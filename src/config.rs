//! Connection settings read from the plugin's settings page.

use openidea_plugin::host;

#[derive(Clone, Debug)]
pub struct Config {
    pub endpoint: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
    pub session_token: String,
    pub timeout_ms: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            endpoint: "http://localhost:9000".into(),
            region: "us-east-1".into(),
            access_key: String::new(),
            secret_key: String::new(),
            session_token: String::new(),
            timeout_ms: 30_000,
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let endpoint = host::setting_string("endpoint")
            .map(|s| s.trim().trim_end_matches('/').to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "http://localhost:9000".into());
        let region = host::setting_string("region")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "us-east-1".into());
        let timeout_ms = host::setting_number("timeoutMs")
            .map(|n| n.round() as u32)
            .unwrap_or(30_000)
            .clamp(1_000, 300_000);
        Self {
            endpoint,
            region,
            access_key: host::setting_string("accessKey").unwrap_or_default(),
            secret_key: host::setting_string("secretKey").unwrap_or_default(),
            session_token: host::setting_string("sessionToken").unwrap_or_default(),
            timeout_ms,
        }
    }

    /// Whether enough is configured to compute a signature.
    pub fn has_credentials(&self) -> bool {
        !self.access_key.is_empty() && !self.secret_key.is_empty()
    }

    /// `(scheme, authority)` of the endpoint, e.g. `("http", "localhost:9000")`.
    pub fn endpoint_parts(&self) -> (String, String) {
        match self.endpoint.split_once("://") {
            Some((scheme, rest)) => {
                let authority = rest
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or(rest)
                    .to_owned();
                (scheme.to_ascii_lowercase(), authority)
            }
            None => ("http".into(), self.endpoint.clone()),
        }
    }
}
