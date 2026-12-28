use crate::http::{check_status, read_limited};
use crate::{ApiError, AuthError, HttpOptions, Result};
use photos_protocol::endpoints::{AUTH, PHOTOS_PACKAGE};
use rand::RngCore;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const PLAY_SERVICES_SIGNATURE: &str = "38918a453d07199354f8b19af05ec6562ced5788";
const PHOTOS_SIGNATURE: &str = "24bb24c05e47e0aefa68a58a766179d9b613a600";
const PHOTOS_SCOPES: &str = "oauth2:openid https://www.googleapis.com/auth/mobileapps.native https://www.googleapis.com/auth/photos.native";

/// Long-lived secret of one account. Only ever stored in the operating
/// system's credential store; `Debug` does not print it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credential {
    email: String,
    params: BTreeMap<String, String>,
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credential(<redacted>)")
    }
}

impl Credential {
    fn new(email: String, master_token: String, android_id: String) -> Self {
        let params = [
            ("androidId", android_id.as_str()),
            ("app", PHOTOS_PACKAGE),
            ("callerPkg", PHOTOS_PACKAGE),
            ("callerSig", PHOTOS_SIGNATURE),
            ("client_sig", PHOTOS_SIGNATURE),
            ("device_country", "us"),
            ("Email", email.as_str()),
            ("google_play_services_version", "240913000"),
            ("lang", "en_US"),
            ("oauth2_foreground", "1"),
            ("operatorCountry", "us"),
            ("sdk_version", "33"),
            ("service", PHOTOS_SCOPES),
            ("source", "android"),
            ("Token", master_token.as_str()),
        ];
        let params = params.into_iter().map(|(key, value)| (key.to_owned(), value.to_owned())).collect();
        Self { email, params }
    }

    /// Accepts the `androidId=…&Token=…` form used by gotohp and gpmc.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.len() > 32 * 1024 {
            return Err(AuthError::InvalidToken.into());
        }
        let params: BTreeMap<String, String> = url::form_urlencoded::parse(text.as_bytes()).into_owned().collect();
        if params.contains_key("token_binding_alias") {
            return Err(AuthError::TokenBound.into());
        }
        let present = |key: &str| params.get(key).is_some_and(|value| !value.is_empty());
        if !["androidId", "Email", "Token", "client_sig", "callerSig", "service"].into_iter().all(present) {
            return Err(AuthError::InvalidToken.into());
        }
        Ok(Self { email: params["Email"].clone(), params })
    }

    pub fn email(&self) -> &str {
        &self.email
    }

    pub(crate) fn language(&self) -> &str {
        self.params.get("lang").map_or("en_US", String::as_str)
    }
}

fn parse_answer(body: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(body)
        .lines()
        .filter_map(|line| line.trim().split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

fn refusal(code: &str) -> ApiError {
    ApiError::Auth(match code {
        "BadAuthentication" => AuthError::Rejected,
        "NeedsBrowser" => AuthError::NeedsBrowser,
        "MissingDroidguard" => AuthError::DeviceRejected,
        _ => AuthError::Unexpected,
    })
}

async fn post_auth(client: &Client, url: String, agent: &str, form: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    let response = client
        .post(url)
        .timeout(Duration::from_secs(30))
        .header("User-Agent", agent)
        .header("app", PHOTOS_PACKAGE)
        .header("device", form.get("androidId").map_or("", String::as_str))
        .form(form)
        .send()
        .await
        .map_err(|error| ApiError::from_reqwest(&error))?;
    let status = response.status();
    // Refusals arrive as 400 or 403 with an `Error=` line.
    if status.is_success() || matches!(status.as_u16(), 400 | 401 | 403) {
        let answer = parse_answer(&read_limited(response, 64 * 1024).await?);
        if let Some(code) = answer.get("Error") {
            return Err(refusal(code));
        }
        return match status.as_u16() {
            200..=299 => Ok(answer),
            400 => Err(ApiError::Http(400)),
            _ => Err(AuthError::Rejected.into()),
        };
    }
    check_status(response).map(|_| BTreeMap::new())
}

/// Turns the `oauth_token` cookie of Google's device setup page into a
/// credential. The token can be used once.
pub async fn exchange_setup_token(token: &str, options: &HttpOptions) -> Result<Credential> {
    let token = token.trim();
    let token = token.strip_prefix("oauth_token=").unwrap_or(token);
    if !(16..=8192).contains(&token.len()) || token.contains(['\r', '\n', ' ']) {
        return Err(AuthError::InvalidToken.into());
    }
    let mut id = [0u8; 8];
    rand::rng().fill_bytes(&mut id);
    let android_id = hex::encode(id);
    let form = [
        ("accountType", "HOSTED_OR_GOOGLE"),
        ("Email", "oauth-token@example.com"),
        ("has_permission", "1"),
        ("add_account", "1"),
        ("ACCESS_TOKEN", "1"),
        ("Token", token),
        ("service", "ac2dm"),
        ("source", "android"),
        ("androidId", android_id.as_str()),
        ("device_country", "us"),
        ("operatorCountry", "us"),
        ("lang", "en"),
        ("sdk_version", "17"),
        ("google_play_services_version", "240913000"),
        ("client_sig", PLAY_SERVICES_SIGNATURE),
        ("callerSig", PLAY_SERVICES_SIGNATURE),
        ("droidguard_results", "dummy123"),
    ];
    let form = form.into_iter().map(|(key, value)| (key.to_owned(), value.to_owned())).collect();
    let url = format!("{}{AUTH}", options.endpoints.setup_auth);
    let answer = post_auth(&options.client()?, url, "GoogleAuth/1.4", &form).await.map_err(|error| match error {
        // No account is signed in yet, so it is the pasted value that is wrong or used.
        ApiError::Auth(AuthError::Rejected) => AuthError::InvalidToken.into(),
        other => other,
    })?;
    let field = |key: &str| answer.get(key).filter(|value| !value.is_empty()).cloned().ok_or(AuthError::Unexpected);
    let email = field("Email")?;
    if !email.contains('@') {
        return Err(AuthError::Unexpected.into());
    }
    Ok(Credential::new(email, field("Token")?, android_id))
}

#[derive(Clone)]
pub(crate) struct Bearer {
    pub token: String,
    expires_at_s: u64,
}

impl Bearer {
    pub fn is_fresh(&self) -> bool {
        // Renewed a minute early so a long queue does not hit the expiry.
        self.expires_at_s > now_s() + 60
    }
}

pub(crate) fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs())
}

pub(crate) async fn renew(client: &Client, options: &HttpOptions, credential: &Credential) -> Result<Bearer> {
    let mut form = credential.params.clone();
    form.insert("app".into(), PHOTOS_PACKAGE.into());
    form.insert("callerPkg".into(), PHOTOS_PACKAGE.into());
    // These two make the server answer with a token encrypted for a device.
    form.remove("it_caveat_types");
    form.remove("assertion_jwt");
    let url = format!("{}{AUTH}", options.endpoints.auth);
    let answer = post_auth(client, url, "GoogleAuth/1.4 (Pixel XL PQ2A.190205.001); gzip", &form).await?;
    if answer.get("TokenEncrypted").is_some_and(|value| value == "1") {
        return Err(AuthError::TokenBound.into());
    }
    let token = answer.get("Auth").filter(|value| !value.is_empty()).cloned().ok_or(AuthError::Unexpected)?;
    let expires_at_s = answer.get("Expiry").and_then(|value| value.parse().ok()).ok_or(AuthError::Unexpected)?;
    Ok(Bearer { token, expires_at_s })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_not_printed() {
        let credential = Credential::new("me@example.com".into(), "aas_et/secret".into(), "abc".into());
        let printed = format!("{credential:?}");
        assert!(!printed.contains("secret") && !printed.contains("example.com"));
    }

    #[test]
    fn parses_exported_credentials() {
        let text = "androidId=1&Email=a%40example.com&Token=t&client_sig=s&callerSig=s&service=x";
        assert_eq!(Credential::parse(text).unwrap().email(), "a@example.com");
        assert_eq!(Credential::parse("androidId=1").unwrap_err(), AuthError::InvalidToken.into());
        assert_eq!(Credential::parse(&format!("{text}&token_binding_alias=k")).unwrap_err(), AuthError::TokenBound.into());
    }
}
