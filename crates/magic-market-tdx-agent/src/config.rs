use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use thiserror::Error;

type OptionGroup = (&'static str, &'static [(&'static str, &'static str)]);
const GROUPS: &[OptionGroup] = &[
    (
        "Connection and authentication",
        &[
            ("--server-uri", "HTTPS URI or http://127.0.0.1:PORT"),
            (
                "--auth-token-env",
                "Environment variable NAME holding the token",
            ),
        ],
    ),
    (
        "Frame limits and timing",
        &[
            (
                "--max-frame-bytes",
                "Largest accepted monitor frame in bytes",
            ),
            ("--queue-capacity", "Maximum queued frames"),
            ("--connect-timeout-ms", "Server connection deadline"),
            ("--command-timeout-ms", "Command response deadline"),
            ("--heartbeat-interval-ms", "Idle heartbeat interval"),
            ("--reconnect-delay-ms", "Delay before retrying"),
            ("--shutdown-timeout-ms", "Monitor shutdown deadline"),
        ],
    ),
    (
        "TLS",
        &[
            ("--tls-domain", "Expected server name"),
            ("--tls-ca", "Server CA file"),
            ("--tls-cert", "Client certificate file"),
            ("--tls-key", "Client private key file"),
        ],
    ),
];

pub(crate) fn print_help() {
    println!("TDX Agent  |  Forward local observations to gRPC\n");
    println!("  magic-market-tdx-agent [--check-config] OPTIONS");
    println!("  magic-market-tdx-agent -h | --help\n");
    println!("Supply every option below once as --name VALUE. Times are in milliseconds.");
    println!("Use --check-config to validate options and token format without connecting.");
    println!("This skips TLS files, monitor files and server authentication.");
    for (title, options) in GROUPS {
        println!("\n{title}");
        for (name, hint) in *options {
            println!("  {name:<25}  {hint}");
        }
    }
    println!("\nFor loopback HTTP, use - for all four TLS values.");
    println!("HTTPS requires all four TLS values. Pass only the token variable name.");
    println!("Startup reads magic-market-monitor-server.args.json beside the agent.");
}

#[derive(Clone, Debug)]
pub(crate) struct AgentConfig {
    pub(crate) server_uri: String,
    pub(crate) auth_token: String,
    pub(crate) max_frame_bytes: usize,
    pub(crate) queue_capacity: usize,
    pub(crate) connect_timeout: Duration,
    pub(crate) command_timeout: Duration,
    pub(crate) heartbeat_interval: Duration,
    pub(crate) reconnect_delay: Duration,
    pub(crate) shutdown_timeout: Duration,
    pub(crate) tls: Option<ClientTlsFiles>,
}

#[derive(Clone, Debug)]
pub(crate) struct ClientTlsFiles {
    pub(crate) domain: String,
    pub(crate) ca: PathBuf,
    pub(crate) certificate: PathBuf,
    pub(crate) private_key: PathBuf,
}

impl AgentConfig {
    pub(crate) fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Self, ConfigError> {
        let mut arguments = arguments.into_iter();
        let mut values = BTreeMap::new();
        let switches = || {
            GROUPS
                .iter()
                .flat_map(|(_, options)| *options)
                .map(|(key, _)| *key)
        };
        while let Some(switch) = arguments.next() {
            if !switches().any(|key| key == switch) {
                return Err(ConfigError::UnknownSwitch);
            }
            let value = arguments
                .next()
                .filter(|value| !switches().any(|key| key == value))
                .ok_or_else(|| ConfigError::MissingValue(switch.clone()))?;
            if values.insert(switch.clone(), value).is_some() {
                return Err(ConfigError::DuplicateSwitch(switch));
            }
        }
        for switch in switches() {
            if !values.contains_key(switch) {
                return Err(ConfigError::MissingSwitch(switch.to_owned()));
            }
        }
        let server_uri = required(&values, "--server-uri")?.to_owned();
        let uri = server_uri
            .parse::<tonic::codegen::http::Uri>()
            .map_err(|_| {
                ConfigError::Invalid("invalid --server-uri, expected a server address".into())
            })?;
        let authority = uri
            .authority()
            .filter(|a| !a.host().is_empty() && !a.as_str().contains('@'))
            .ok_or_else(|| {
                ConfigError::Invalid("--server-uri needs a host without credentials".into())
            })?;
        // The URI parser also returns None for a malformed explicit port.
        if authority.as_str() != authority.host() && !matches!(authority.port_u16(), Some(1..)) {
            return Err(ConfigError::Invalid(
                "--server-uri port must be in 1..=65535".into(),
            ));
        }
        let is_loopback_http = uri.scheme_str() == Some("http")
            && matches!(authority.host(), "127.0.0.1" | "[::1]")
            && authority.port_u16().is_some();
        if !server_uri.starts_with("https://") && !is_loopback_http {
            return Err(ConfigError::Invalid(
                "--server-uri requires HTTPS or loopback HTTP with a port".to_owned(),
            ));
        }
        let token_environment = required(&values, "--auth-token-env")?;
        let auth_token =
            std::env::var(token_environment).map_err(|_| ConfigError::MissingSecretEnvironment)?;
        if auth_token.is_empty() || auth_token.chars().any(char::is_whitespace) {
            return Err(ConfigError::Invalid(
                "authentication token must be non-empty and contain no whitespace".to_owned(),
            ));
        }
        let tls_domain = required(&values, "--tls-domain")?;
        let tls_ca = required(&values, "--tls-ca")?;
        let tls_cert = required(&values, "--tls-cert")?;
        let tls_key = required(&values, "--tls-key")?;
        let tls = match (tls_domain, tls_ca, tls_cert, tls_key) {
            ("-", "-", "-", "-") if is_loopback_http => None,
            (domain, ca, certificate, private_key)
                if !is_loopback_http
                    && [domain, ca, certificate, private_key]
                        .iter()
                        .all(|value| !value.trim().is_empty() && *value != "-") =>
            {
                Some(ClientTlsFiles {
                    domain: domain.to_owned(),
                    ca: PathBuf::from(ca),
                    certificate: PathBuf::from(certificate),
                    private_key: PathBuf::from(private_key),
                })
            }
            _ => {
                return Err(ConfigError::Invalid(
                    "set --tls-domain, --tls-ca, --tls-cert and --tls-key for HTTPS or use '-' for all four with loopback HTTP".to_owned(),
                ));
            }
        };
        Ok(Self {
            server_uri,
            auth_token,
            max_frame_bytes: positive_usize(&values, "--max-frame-bytes")?,
            queue_capacity: positive_usize(&values, "--queue-capacity")?,
            connect_timeout: positive_duration(&values, "--connect-timeout-ms")?,
            command_timeout: positive_duration(&values, "--command-timeout-ms")?,
            heartbeat_interval: positive_duration(&values, "--heartbeat-interval-ms")?,
            reconnect_delay: positive_duration(&values, "--reconnect-delay-ms")?,
            shutdown_timeout: positive_duration(&values, "--shutdown-timeout-ms")?,
            tls,
        })
    }
}

fn required<'a>(values: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, ConfigError> {
    values
        .get(key)
        .map(String::as_str)
        .ok_or_else(|| ConfigError::MissingSwitch(key.to_owned()))
}

fn positive_usize(values: &BTreeMap<String, String>, key: &str) -> Result<usize, ConfigError> {
    let value = required(values, key)?
        .parse::<usize>()
        .map_err(|_| ConfigError::Invalid(format!("{key} must be a positive integer")))?;
    if value == 0 || u32::try_from(value).is_err() {
        return Err(ConfigError::Invalid(format!(
            "{key} must be positive and no larger than u32::MAX"
        )));
    }
    Ok(value)
}

fn positive_duration(
    values: &BTreeMap<String, String>,
    key: &str,
) -> Result<Duration, ConfigError> {
    let value = required(values, key)?
        .parse::<u64>()
        .map_err(|_| ConfigError::Invalid(format!("{key} must be positive milliseconds")))?;
    if value == 0 {
        return Err(ConfigError::Invalid(format!(
            "{key} must be positive milliseconds"
        )));
    }
    Ok(Duration::from_millis(value))
}

#[derive(Debug, Error)]
pub(crate) enum ConfigError {
    #[error("unknown option, use --name VALUE and pass the token only via the environment")]
    UnknownSwitch,
    #[error("duplicate switch {0}")]
    DuplicateSwitch(String),
    #[error("missing value for {0}")]
    MissingValue(String),
    #[error("missing required switch {0}")]
    MissingSwitch(String),
    #[error("set the environment variable named by --auth-token-env before starting")]
    MissingSecretEnvironment,
    #[error("invalid configuration: {0}")]
    Invalid(String),
}
