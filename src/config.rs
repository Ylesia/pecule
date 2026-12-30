//! Configuration, read once from the environment. No value is ever printed or logged.

use std::net::{IpAddr, SocketAddr};

use hmac::{Hmac, KeyInit, Mac};
use ipnet::IpNet;
use jiff::tz::TimeZone;
use lettre::message::Mailbox;
use sha2::Sha256;

const AGENT_DB_PASSWORD: &str = "AGENT_DB_PASSWORD";
const AGENT_ALLOWED_HOSTS: &str = "AGENT_ALLOWED_HOSTS";
/// Shortest secret key accepted in prod.
const MIN_SECRET_LEN: usize = 32;
/// Start of the example keys written in this repository: refused in prod.
const EXAMPLE_SECRET_PREFIX: &str = "dev-only";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("{0} is not set")]
    Missing(&'static str),
    #[error("{name} is not valid: expected {expected}")]
    Invalid {
        name: &'static str,
        expected: &'static str,
    },
    #[error(
        "PECULE_SECRET_KEY is an example value or is shorter than {MIN_SECRET_LEN} characters. \
         Create one with: openssl rand -hex 32"
    )]
    WeakSecret,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Dev,
    Prod,
}

/// Key used to sign what the browser sends back. It has no `Debug`, so it cannot reach a log.
#[derive(Clone)]
pub struct SecretKey(String);

impl SecretKey {
    /// Keyed hash of `parts`, in hexadecimal. `purpose` keeps the uses of the key apart.
    pub fn sign(&self, purpose: &str, parts: &[&str]) -> String {
        let parts: Vec<_> = parts.iter().map(|part| part.as_bytes()).collect();
        hex(&self.derive(purpose, &parts))
    }

    /// The same, as bytes.
    pub fn derive(&self, purpose: &str, parts: &[&[u8]]) -> [u8; 32] {
        // HMAC accepts a key of any length, so this never fails.
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(self.0.as_bytes()) else {
            unreachable!("HMAC accepts keys of any length")
        };
        for part in std::iter::once(&purpose.as_bytes()).chain(parts) {
            // The length first: ("ab", "c") and ("a", "bc") give different signatures.
            mac.update(&(part.len() as u64).to_be_bytes());
            mac.update(part);
        }
        mac.finalize().into_bytes().into()
    }
}

/// Key of a price source, or password of the mail server. No `Debug` either.
#[derive(Clone)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(key: String) -> Self {
        Self(key)
    }

    /// Only to send it to the server it belongs to.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// How the mails travel to the mail server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encryption {
    /// In clear: for a server on the same machine.
    None,
    StartTls,
    Tls,
}

impl Encryption {
    const fn usual_port(self) -> u16 {
        match self {
            Self::None => 25,
            Self::StartTls => 587,
            Self::Tls => 465,
        }
    }
}

/// Where the mails go.
#[derive(Clone)]
pub struct MailServer {
    pub host: String,
    pub port: u16,
    pub encryption: Encryption,
    /// User name and password.
    pub login: Option<(String, ApiKey)>,
    pub from: Mailbox,
    /// Who receives the alerts and the reminders.
    pub recipients: Vec<Mailbox>,
}

pub struct Config {
    pub environment: Environment,
    pub secret_key: SecretKey,
    pub allowed_hosts: Vec<String>,
    pub secure_cookies: bool,
    pub trusted_proxies: Vec<IpNet>,
    pub time_zone: TimeZone,
    pub listen: SocketAddr,
    /// Without it, the prices of crypto assets are typed by hand.
    pub coinmarketcap_key: Option<ApiKey>,
    /// Off unless asked: Yahoo publishes no official address for its prices.
    pub is_yahoo_on: bool,
    /// Without it, the alerts are only in the log.
    pub mail: Option<MailServer>,
    /// Password of the database role of the agent server. Without it, agents have no access.
    pub agent_db_password: Option<ApiKey>,
    /// Address of the site without its last slash, for the links in the mails.
    pub public_url: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Reads the settings through `lookup`, so tests need no real environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |name: &str| filled(lookup(name));
        let environment = match get("PECULE_ENV").as_deref() {
            Some("dev") => Environment::Dev,
            // Without a value, the strict mode.
            None | Some("prod") => Environment::Prod,
            Some(_) => return Err(invalid("PECULE_ENV", "dev or prod")),
        };
        let secret = get("PECULE_SECRET_KEY").ok_or(ConfigError::Missing("PECULE_SECRET_KEY"))?;
        if environment == Environment::Prod
            && (secret.len() < MIN_SECRET_LEN || secret.starts_with(EXAMPLE_SECRET_PREFIX))
        {
            return Err(ConfigError::WeakSecret);
        }
        let switch = |name: &'static str, default: bool| match get(name).as_deref() {
            None => Ok(default),
            Some("true" | "1") => Ok(true),
            Some("false" | "0") => Ok(false),
            Some(_) => Err(invalid(name, "true or false")),
        };
        let trusted_proxies = list(get("PECULE_TRUSTED_PROXIES"))
            .map(|entry| {
                parse_network(&entry).ok_or(invalid(
                    "PECULE_TRUSTED_PROXIES",
                    "IP addresses or networks separated by commas",
                ))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            environment,
            secret_key: SecretKey(secret),
            allowed_hosts: list(get("PECULE_ALLOWED_HOSTS"))
                .map(|host| host.to_ascii_lowercase())
                .collect(),
            secure_cookies: switch("PECULE_SECURE_COOKIES", environment == Environment::Prod)?,
            trusted_proxies,
            time_zone: time_zone(get("TZ"))?,
            listen: listen(get("PECULE_LISTEN"))?,
            coinmarketcap_key: get("COINMARKETCAP_API_KEY").map(ApiKey::new),
            is_yahoo_on: switch("PECULE_YAHOO_PRICES", false)?,
            mail: mail_server(get)?,
            agent_db_password: get(AGENT_DB_PASSWORD).map(ApiKey::new),
            public_url: get("PECULE_URL").map(public_url).transpose()?,
        })
    }

    pub fn is_trusted_proxy(&self, address: IpAddr) -> bool {
        self.trusted_proxies
            .iter()
            .any(|network| network.contains(&address))
    }
}

/// Settings of the server for the agents. It has no secret key: it opens no session.
pub struct AgentConfig {
    /// Host names that the agents use to reach it.
    pub allowed_hosts: Vec<String>,
    pub time_zone: TimeZone,
    pub listen: SocketAddr,
}

impl AgentConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |name: &str| filled(lookup(name));
        let allowed_hosts: Vec<_> = list(get(AGENT_ALLOWED_HOSTS)).collect();
        // Without a name, the protocol library would accept them all.
        if allowed_hosts.is_empty() {
            return Err(ConfigError::Missing(AGENT_ALLOWED_HOSTS));
        }
        Ok(Self {
            allowed_hosts,
            time_zone: time_zone(get("TZ"))?,
            listen: listen(get("PECULE_LISTEN"))?,
        })
    }
}

fn filled(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn time_zone(name: Option<String>) -> Result<TimeZone, ConfigError> {
    TimeZone::get(name.as_deref().unwrap_or("Europe/Paris"))
        .map_err(|_| invalid("TZ", "a time zone such as Europe/Paris"))
}

fn listen(address: Option<String>) -> Result<SocketAddr, ConfigError> {
    address
        .unwrap_or_else(|| "0.0.0.0:8000".to_owned())
        .parse()
        .map_err(|_| invalid("PECULE_LISTEN", "an address and a port"))
}

fn mail_server(get: impl Fn(&str) -> Option<String>) -> Result<Option<MailServer>, ConfigError> {
    let Some(host) = get("SMTP_HOST") else {
        return Ok(None);
    };
    let encryption = match get("SMTP_TLS").as_deref() {
        None | Some("starttls") => Encryption::StartTls,
        Some("tls") => Encryption::Tls,
        Some("none") => Encryption::None,
        Some(_) => return Err(invalid("SMTP_TLS", "starttls, tls or none")),
    };
    let port = match get("SMTP_PORT") {
        Some(port) => port
            .parse()
            .map_err(|_| invalid("SMTP_PORT", "a port number"))?,
        None => encryption.usual_port(),
    };
    let address = |name: &'static str, text: &str| {
        text.parse::<Mailbox>()
            .map_err(|_| invalid(name, "mail addresses such as someone@example.com"))
    };
    let from = get("MAIL_FROM").unwrap_or_else(|| "pecule@localhost".to_owned());
    Ok(Some(MailServer {
        host,
        port,
        encryption,
        login: get("SMTP_USER")
            .map(|user| (user, ApiKey(get("SMTP_PASSWORD").unwrap_or_default()))),
        from: address("MAIL_FROM", &from)?,
        recipients: list(get("MAIL_ALERTS_TO"))
            .map(|recipient| address("MAIL_ALERTS_TO", &recipient))
            .collect::<Result<_, _>>()?,
    }))
}

fn public_url(url: String) -> Result<String, ConfigError> {
    let is_web = url.starts_with("https://") || url.starts_with("http://");
    if !is_web || url.contains(char::is_whitespace) {
        return Err(invalid("PECULE_URL", "https://pecule.example.com"));
    }
    Ok(url.trim_end_matches('/').to_owned())
}

/// For the commands that need nothing else from the settings.
pub fn agent_db_password() -> Option<ApiKey> {
    filled(std::env::var(AGENT_DB_PASSWORD).ok()).map(ApiKey::new)
}

pub fn database_url() -> Result<String, ConfigError> {
    std::env::var("DATABASE_URL").map_err(|_| ConfigError::Missing("DATABASE_URL"))
}

const fn invalid(name: &'static str, expected: &'static str) -> ConfigError {
    ConfigError::Invalid { name, expected }
}

fn list(value: Option<String>) -> impl Iterator<Item = String> {
    value
        .unwrap_or_default()
        .split(',')
        .map(|entry| entry.trim().to_owned())
        .filter(|entry| !entry.is_empty())
        .collect::<Vec<_>>()
        .into_iter()
}

fn parse_network(entry: &str) -> Option<IpNet> {
    entry
        .parse::<IpNet>()
        .ok()
        .or_else(|| entry.parse::<IpAddr>().ok().map(IpNet::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    fn read(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        Config::from_lookup(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        })
    }

    #[test]
    fn prod_is_the_default_and_has_strict_settings() {
        let config = read(&[("PECULE_SECRET_KEY", KEY)]).unwrap();
        assert_eq!(config.environment, Environment::Prod);
        assert!(config.secure_cookies);
        assert!(config.trusted_proxies.is_empty());
        assert_eq!(config.time_zone.iana_name(), Some("Europe/Paris"));
    }

    #[test]
    fn prod_refuses_a_missing_short_or_example_secret() {
        let missing = read(&[]).err();
        assert_eq!(missing, Some(ConfigError::Missing("PECULE_SECRET_KEY")));
        let example = format!("{EXAMPLE_SECRET_PREFIX}-{KEY}");
        for secret in ["short", example.as_str()] {
            let error = read(&[("PECULE_SECRET_KEY", secret)]).err();
            assert_eq!(error, Some(ConfigError::WeakSecret));
        }
        assert!(read(&[("PECULE_ENV", "dev"), ("PECULE_SECRET_KEY", &example)]).is_ok());
    }

    #[test]
    fn a_wrong_value_is_an_error_not_a_default() {
        for (name, value) in [
            ("PECULE_ENV", "production"),
            ("PECULE_SECURE_COOKIES", "yes"),
            ("PECULE_YAHOO_PRICES", "on"),
            ("PECULE_TRUSTED_PROXIES", "proxy"),
            ("TZ", "Mars/Base"),
            ("PECULE_LISTEN", "8000"),
        ] {
            let error = read(&[("PECULE_SECRET_KEY", KEY), (name, value)]).err();
            assert!(
                matches!(error, Some(ConfigError::Invalid { name: found, .. }) if found == name),
                "{name}: {error:?}"
            );
        }
    }

    #[test]
    fn the_agent_server_needs_its_host_names() {
        let read = |hosts: Option<&str>| {
            let lookup = |name: &str| hosts.filter(|_| name == AGENT_ALLOWED_HOSTS);
            AgentConfig::from_lookup(|name| lookup(name).map(ToOwned::to_owned))
        };
        let missing = Some(ConfigError::Missing(AGENT_ALLOWED_HOSTS));
        assert_eq!(read(None).err(), missing);
        assert_eq!(read(Some(" , ")).err(), missing);
        let config = read(Some("mcp.example.com, localhost")).unwrap();
        assert_eq!(config.allowed_hosts, ["mcp.example.com", "localhost"]);
    }

    #[test]
    fn proxies_can_be_addresses_or_networks() {
        let config = read(&[
            ("PECULE_SECRET_KEY", KEY),
            ("PECULE_TRUSTED_PROXIES", "203.0.113.7, 198.51.100.0/24"),
        ])
        .unwrap();
        assert!(config.is_trusted_proxy("203.0.113.7".parse().unwrap()));
        assert!(config.is_trusted_proxy("198.51.100.9".parse().unwrap()));
        assert!(!config.is_trusted_proxy("203.0.113.8".parse().unwrap()));
    }

    #[test]
    fn a_signature_depends_on_purpose_and_on_every_part() {
        let key = SecretKey(KEY.to_owned());
        let reference = key.sign("csrf", &["ab", "c"]);
        assert_eq!(reference, key.sign("csrf", &["ab", "c"]));
        assert_ne!(reference, key.sign("setup", &["ab", "c"]));
        assert_ne!(reference, key.sign("csrf", &["a", "bc"]));
    }

    #[test]
    fn mails_are_encrypted_unless_asked_otherwise() {
        let mail = |vars: &[(&str, &str)]| {
            let vars: Vec<_> = [("PECULE_SECRET_KEY", KEY)]
                .into_iter()
                .chain(vars.iter().copied())
                .collect();
            read(&vars).map(|config| config.mail)
        };
        assert!(mail(&[]).unwrap().is_none());
        let server = mail(&[
            ("SMTP_HOST", "mail.example.com"),
            ("MAIL_ALERTS_TO", "a@example.com, b@example.com"),
        ]);
        let server = server.unwrap().unwrap();
        assert_eq!(
            (server.encryption, server.port),
            (Encryption::StartTls, 587)
        );
        assert_eq!(server.recipients.len(), 2);
        assert!(server.login.is_none());
        let wrong = mail(&[("SMTP_HOST", "mail.example.com"), ("SMTP_TLS", "yes")]);
        assert!(wrong.is_err());
        let wrong = mail(&[("SMTP_HOST", "mail.example.com"), ("MAIL_ALERTS_TO", "me")]);
        assert!(wrong.is_err());
    }

    #[test]
    fn the_address_of_the_site_has_no_last_slash() {
        let url = |url: &str| {
            read(&[("PECULE_SECRET_KEY", KEY), ("PECULE_URL", url)]).map(|config| config.public_url)
        };
        let expected = Some("https://pecule.example.com".to_owned());
        assert_eq!(url("https://pecule.example.com/").unwrap(), expected);
        assert!(url("pecule.example.com").is_err());
    }
}
