//! Epic Games Store account connector.
//!
//! Epic publishes an OAuth flow its own launcher uses: a sign-in page redirects
//! to `/id/api/redirect`, which answers with a one-time authorization code in
//! plain JSON. Orivo reads that code inside the dedicated, capability-free
//! sign-in window, exchanges it for a token in Rust, and keeps the result in
//! the system keychain. No password, no cookie and no Orivo server take part.
//!
//! The client credentials below are the ones the Epic Games Launcher itself
//! presents; they identify the application, not the user, and are public.

use crate::sources::{
    self, SourceError, SourceLibrary, SourceLibraryGame, SourcePlatform, SourceProvider,
    StoredSourceCredential,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const PROVIDER: SourceProvider = SourceProvider::Epic;
const CLIENT_ID: &str = "34a02cf8f4414e29b15921876da36f9a";
const CLIENT_SECRET: &str = "daafbccc737745039dffe53d94fc76cf";
const REDIRECT_URL: &str = "https://www.epicgames.com/id/api/redirect?clientId=34a02cf8f4414e29b15921876da36f9a&responseType=code";
const OAUTH_TOKEN_ENDPOINT: &str =
    "https://account-public-service-prod.ol.epicgames.com/account/api/oauth/token";
/// Issues a single-use exchange code (valid ~300 s) for launching an owned
/// Epic game with `-AUTH_TYPE=exchangecode` without running the Epic launcher.
const OAUTH_EXCHANGE_ENDPOINT: &str =
    "https://account-public-service-prod.ol.epicgames.com/account/api/oauth/exchange";
/// Epic's entitlement list is platform-scoped. The Windows list is the whole
/// library — nearly every Epic game ships a Windows build — and the Mac list is
/// exactly the subset that has a native macOS build. Asking for both is how
/// Orivo can say "runs natively on this Mac" without guessing.
const LAUNCHER_ASSETS_ENDPOINT: &str =
    "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/public/assets";
const WINDOWS_PLATFORM: &str = "Windows";
/// Everything the account owns, whatever it runs on. The Windows asset list
/// misses a game held without a Windows build: Fall Guys claimed in the Epic
/// Games Store app on a phone or on a console is in the account and not in
/// that list. Paged by cursor.
const LIBRARY_ITEMS_ENDPOINT: &str =
    "https://library-service.live.use1a.on.epicgames.com/library/api/public/items";
/// A real library is a few pages; this only stops a cursor that never ends.
const MAX_LIBRARY_PAGES: usize = 50;
const MAC_PLATFORM: &str = "Mac";
const CATALOG_HOST: &str = "https://catalog-public-service-prod06.ol.epicgames.com";
/// Epic answers a bulk catalog request per namespace. Keeping the batch small
/// avoids a request URL long enough for the service to reject outright.
const CATALOG_BATCH_SIZE: usize = 30;
const MAX_AUTHORIZATION_CODE_LENGTH: usize = 256;

/// Read the one-time authorization code Epic prints as JSON once sign-in
/// completes. This runs only in the capability-free sign-in window and returns
/// one short string, never the page.
pub const AUTHORIZATION_EXTRACTION_SCRIPT: &str = r#"
(() => {
  const body = document.body ? document.body.innerText : '';
  let code = '';
  try {
    const payload = JSON.parse(body);
    if (payload && typeof payload.authorizationCode === 'string') {
      code = payload.authorizationCode;
    }
  } catch (error) {
    const match = /"authorizationCode"\s*:\s*"([A-Za-z0-9]+)"/.exec(body);
    code = match ? match[1] : '';
  }
  return JSON.stringify({ code });
})()
"#;

/// Android's WebView answers neither `WebviewWindow::url` nor an eval callback
/// once the sign-in window has navigated away from its first page, so the code
/// can only travel back through a navigation. The page asks for a host that
/// resolves nowhere; the navigation handler reads the code and blocks the load,
/// so the request never leaves the device.
const ANDROID_RELAY_HOST: &str = "orivo.invalid";
const ANDROID_RELAY_PATH: &str = "/epic-authorization";

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub const ANDROID_RELAY_SCRIPT: &str = r#"
(() => {
  if (window.__orivoEpicRelay) {
    return;
  }
  window.__orivoEpicRelay = true;
  const relay = () => {
    if (location.pathname !== '/id/api/redirect') {
      return true;
    }
    const body = document.body ? document.body.innerText : '';
    const match = /"authorizationCode"\s*:\s*"([A-Za-z0-9]+)"/.exec(body);
    if (!match) {
      return false;
    }
    location.replace('https://orivo.invalid/epic-authorization?code=' + encodeURIComponent(match[1]));
    return true;
  };
  let attempts = 0;
  const timer = setInterval(() => {
    attempts += 1;
    if (relay() || attempts >= 40) {
      clearInterval(timer);
    }
  }, 250);
})()
"#;

/// Read the code back out of the relay navigation. The same validation as the
/// eval path applies: the page only ever hands over one short opaque string.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn authorization_code_from_relay_url(url: &reqwest::Url) -> Option<String> {
    if url.scheme() != "https"
        || url.host_str() != Some(ANDROID_RELAY_HOST)
        || url.path() != ANDROID_RELAY_PATH
    {
        return None;
    }
    let code = url
        .query_pairs()
        .find(|(key, _)| key == "code")
        .map(|(_, value)| value.into_owned())?;
    let code = code.trim();
    (!code.is_empty()
        && code.len() <= MAX_AUTHORIZATION_CODE_LENGTH
        && code.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    .then(|| code.to_string())
}

pub fn login_url() -> String {
    format!(
        "https://www.epicgames.com/id/login?redirectUrl={}",
        urlencode(REDIRECT_URL)
    )
}

/// The exact page a code may be read from. Sign-in itself roams across Epic's
/// identity hosts and any embedded challenge; extraction does not.
pub fn is_authorization_page(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some("www.epicgames.com") | Some("epicgames.com")
        )
        && url.path() == "/id/api/redirect"
}

pub fn authorization_code_from_eval(result: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Payload {
        #[serde(default)]
        code: String,
    }

    let payload = serde_json::from_str::<serde_json::Value>(result)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| result.to_string());
    let payload = serde_json::from_str::<Payload>(&payload).ok()?;
    let code = payload.code.trim();
    (!code.is_empty()
        && code.len() <= MAX_AUTHORIZATION_CODE_LENGTH
        && code.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    .then(|| code.to_string())
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    account_id: String,
    #[serde(default, rename = "displayName")]
    display_name: String,
}

/// Exchange the one-time code for a credential and persist it. The exchange is
/// performed before anything is written, so a rejected code can never replace a
/// working connection.
pub async fn connect(code: String) -> Result<StoredSourceCredential, SourceError> {
    let credential = request_token(&[
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("token_type", "eg1"),
    ])
    .await?;
    sources::save_credential(PROVIDER, &credential)?;
    Ok(credential)
}

async fn request_token(form: &[(&str, &str)]) -> Result<StoredSourceCredential, SourceError> {
    let client = sources::http_client(PROVIDER)?;
    let response = client
        .post(OAUTH_TOKEN_ENDPOINT)
        .basic_auth(CLIENT_ID, Some(CLIENT_SECRET))
        .form(form)
        .send()
        .await
        .map_err(|_| SourceError::Network(PROVIDER))?;
    if !response.status().is_success() {
        return Err(match response.status() {
            reqwest::StatusCode::BAD_REQUEST | reqwest::StatusCode::UNAUTHORIZED => {
                SourceError::InvalidCredential(PROVIDER)
            }
            status => sources::error_for_status(PROVIDER, status),
        });
    }
    let payload = response
        .json::<TokenResponse>()
        .await
        .map_err(|_| SourceError::UnexpectedResponse(PROVIDER))?;
    if payload.access_token.is_empty() {
        return Err(SourceError::UnexpectedResponse(PROVIDER));
    }
    Ok(StoredSourceCredential::OAuth {
        account_id: payload.account_id,
        account_label: sources::normalize_text(&payload.display_name, 120)
            .unwrap_or_else(|| "Epic Games account".to_string()),
        access_token: payload.access_token,
        refresh_token: payload.refresh_token,
        expires_at_ms: sources::expiry_from_seconds(payload.expires_in),
    })
}

async fn active_oauth() -> Result<(String, String), SourceError> {
    let credential = sources::require_credential(PROVIDER)?;
    let current = if !credential.needs_refresh() {
        credential
    } else {
        let refresh_token = credential
            .refresh_token()
            .ok_or(SourceError::SessionExpired(PROVIDER))?
            .to_owned();
        let refreshed = request_token(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.as_str()),
            ("token_type", "eg1"),
        ])
        .await
        .map_err(|error| match error {
            SourceError::InvalidCredential(provider) => SourceError::SessionExpired(provider),
            other => other,
        })?;
        sources::save_credential(PROVIDER, &refreshed)?;
        refreshed
    };
    match current {
        StoredSourceCredential::OAuth {
            access_token,
            account_id,
            ..
        } if !access_token.is_empty() => Ok((access_token, account_id)),
        _ => Err(SourceError::InvalidCredential(PROVIDER)),
    }
}

/// Return a usable access token, refreshing first when the stored one is close
/// to expiry. A refresh that Epic rejects is reported as an expired session so
/// the user is told to reconnect rather than shown a generic failure.
async fn access_token() -> Result<String, SourceError> {
    Ok(active_oauth().await?.0)
}

/// One-time launch credentials issued by Epic's OAuth exchange endpoint.
/// Kept strictly in Rust; its `Debug` impl redacts `exchange_code` so logs,
/// error messages, or Sentry breadcrumbs can never leak it.
#[derive(Clone, PartialEq, Eq)]
pub struct EpicLaunchAuth {
    exchange_code: String,
    pub account_id: String,
    pub display_name: String,
}

impl EpicLaunchAuth {
    #[cfg(test)]
    pub(crate) fn for_test(
        exchange_code: impl Into<String>,
        account_id: impl Into<String>,
        display_name: impl Into<String>,
    ) -> Self {
        Self {
            exchange_code: exchange_code.into(),
            account_id: account_id.into(),
            display_name: display_name.into(),
        }
    }

    pub(crate) fn exchange_code(&self) -> &str {
        &self.exchange_code
    }
}

impl std::fmt::Debug for EpicLaunchAuth {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EpicLaunchAuth")
            .field("exchange_code", &"[REDACTED]")
            .field("account_id", &self.account_id)
            .field("display_name", &self.display_name)
            .finish()
    }
}

#[derive(Deserialize)]
struct ExchangeCodeResponse {
    #[serde(default)]
    code: String,
}

fn parse_exchange_code(body: &[u8]) -> Option<String> {
    let payload = serde_json::from_slice::<ExchangeCodeResponse>(body).ok()?;
    let code = payload.code.trim();
    (!code.is_empty()
        && code.len() <= MAX_AUTHORIZATION_CODE_LENGTH
        && code.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    .then(|| code.to_string())
}

/// Request a single-use launch exchange code from Epic using the player's
/// stored keychain OAuth session. Never returns secrets across IPC.
pub async fn request_launch_auth() -> Result<EpicLaunchAuth, SourceError> {
    let token = access_token().await?;
    let credential = sources::require_credential(PROVIDER)?;
    let (account_id, display_name) = match credential {
        StoredSourceCredential::OAuth {
            account_id,
            account_label,
            ..
        } => (account_id, account_label),
        StoredSourceCredential::Session { .. } => {
            return Err(SourceError::InvalidCredential(PROVIDER));
        }
    };
    let client = sources::http_client(PROVIDER)?;
    let response = client
        .get(OAUTH_EXCHANGE_ENDPOINT)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| SourceError::Network(PROVIDER))?;
    if !response.status().is_success() {
        return Err(match response.status() {
            reqwest::StatusCode::UNAUTHORIZED => SourceError::SessionExpired(PROVIDER),
            status => sources::error_for_status(PROVIDER, status),
        });
    }
    let body = response
        .bytes()
        .await
        .map_err(|_| SourceError::UnexpectedResponse(PROVIDER))?;
    let exchange_code =
        parse_exchange_code(&body).ok_or(SourceError::UnexpectedResponse(PROVIDER))?;
    Ok(EpicLaunchAuth {
        exchange_code,
        account_id,
        display_name,
    })
}

/// Where the current Windows build of one owned game can be downloaded from.
/// Asked with the player's own session, like the library itself: Epic only
/// answers for a game the account owns.
pub async fn build_location(
    namespace: &str,
    catalog_item_id: &str,
    app_name: &str,
) -> Result<crate::epic_download::BuildLocation, SourceError> {
    let token = access_token().await?;
    let client = sources::http_client(PROVIDER)?;
    let url = crate::epic_download::manifest_api_url(WINDOWS_PLATFORM, namespace, catalog_item_id, app_name);
    let response = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| SourceError::Network(PROVIDER))?;
    if !response.status().is_success() {
        return Err(sources::error_for_status(PROVIDER, response.status()));
    }
    let body = response
        .bytes()
        .await
        .map_err(|_| SourceError::UnexpectedResponse(PROVIDER))?;
    crate::epic_download::parse_build_location(&body).map_err(|_| SourceError::UnexpectedResponse(PROVIDER))
}

const DATA_STORAGE_HOST: &str = "https://datastorage-public-service-liveegs.live.use1a.on.epicgames.com";

/// Authenticated Epic session held in memory for one cloud-save sync so the
/// system keychain is read once rather than once per API call. Never exposed
/// across IPC; `Debug` redacts the bearer token.
#[derive(Clone)]
pub struct CloudSaveSession {
    token: String,
    account_id: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for CloudSaveSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CloudSaveSession")
            .field("token", &"[REDACTED]")
            .field("account_id", &self.account_id)
            .finish()
    }
}

impl CloudSaveSession {
    pub async fn open() -> Result<Self, SourceError> {
        let (token, account_id) = active_oauth().await?;
        if account_id.is_empty() || !account_id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(SourceError::InvalidCredential(PROVIDER));
        }
        let client = sources::http_client(PROVIDER)?;
        Ok(Self {
            token,
            account_id,
            client,
        })
    }

    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// The folder template Epic's catalog gives a game's cloud saves, such as
    /// `{appdata}/../locallow/Studio/Game/{EpicID}/`. `None` when the game has
    /// no cloud saves.
    pub async fn template(
        &self,
        namespace: &str,
        catalog_item_id: &str,
        app_name: &str,
    ) -> Result<Option<String>, SourceError> {
        let asset = LauncherAsset {
            app_name: app_name.to_string(),
            catalog_item_id: catalog_item_id.to_string(),
            namespace: namespace.to_string(),
        };
        let mut items =
            fetch_catalog_items(&self.client, &self.token, namespace, &[asset]).await?;
        Ok(items
            .remove(catalog_item_id)
            .and_then(|mut item| item.custom_attributes.remove("CloudSaveFolder"))
            .map(|attribute| attribute.value.trim().to_string())
            .filter(|value| !value.is_empty()))
    }

    /// What the account's cloud holds for one game.
    pub async fn listing(&self, app_name: &str) -> Result<Vec<u8>, SourceError> {
        if !crate::catalog::is_valid_provider_reference(app_name) {
            return Err(SourceError::UnexpectedResponse(PROVIDER));
        }
        let response = self
            .client
            .get(format!(
                "{DATA_STORAGE_HOST}/api/v1/access/egstore/savesync/{}/{app_name}/",
                self.account_id
            ))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|_| SourceError::Network(PROVIDER))?;
        if !response.status().is_success() {
            return Err(sources::error_for_status(PROVIDER, response.status()));
        }
        let body = response
            .bytes()
            .await
            .map_err(|_| SourceError::UnexpectedResponse(PROVIDER))?;
        Ok(body.to_vec())
    }

    /// Ask Epic's data-storage service for short-lived S3 `writeLink`s for one
    /// batch of cloud save paths (relative to `{account_id}/{app_name}/`).
    pub async fn write_links(
        &self,
        app_name: &str,
        files: &[String],
    ) -> Result<Vec<u8>, SourceError> {
        if !crate::catalog::is_valid_provider_reference(app_name) {
            return Err(SourceError::UnexpectedResponse(PROVIDER));
        }
        let response = self
            .client
            .post(format!(
                "{DATA_STORAGE_HOST}/api/v1/access/egstore/savesync/{}/{app_name}/",
                self.account_id
            ))
            .bearer_auth(&self.token)
            .json(&serde_json::json!({ "files": files }))
            .send()
            .await
            .map_err(|_| SourceError::Network(PROVIDER))?;
        if !response.status().is_success() {
            return Err(sources::error_for_status(PROVIDER, response.status()));
        }
        let body = response
            .bytes()
            .await
            .map_err(|_| SourceError::UnexpectedResponse(PROVIDER))?;
        Ok(body.to_vec())
    }
}

#[derive(Debug, Deserialize)]
struct LauncherAsset {
    #[serde(default, rename = "appName")]
    app_name: String,
    #[serde(default, rename = "catalogItemId")]
    catalog_item_id: String,
    #[serde(default)]
    namespace: String,
}

#[derive(Debug, Default, Deserialize)]
struct LibraryPage {
    #[serde(default)]
    records: Vec<LauncherAsset>,
    #[serde(default, rename = "responseMetadata")]
    metadata: LibraryPageMetadata,
}

#[derive(Debug, Default, Deserialize)]
struct LibraryPageMetadata {
    #[serde(default, rename = "nextCursor")]
    next_cursor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct CatalogItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    developer: String,
    #[serde(default, rename = "keyImages")]
    key_images: Vec<CatalogImage>,
    #[serde(default)]
    categories: Vec<CatalogCategory>,
    #[serde(default, rename = "customAttributes")]
    custom_attributes: BTreeMap<String, CatalogAttribute>,
}

#[derive(Debug, Default, Deserialize)]
struct CatalogAttribute {
    #[serde(default)]
    value: String,
}

#[derive(Debug, Deserialize)]
struct CatalogImage {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    url: String,
}

#[derive(Debug, Deserialize)]
struct CatalogCategory {
    #[serde(default)]
    path: String,
}

pub async fn fetch_library() -> Result<SourceLibrary, SourceError> {
    let token = access_token().await?;
    let client = sources::http_client(PROVIDER)?;
    let assets = fetch_assets(&client, &token, WINDOWS_PLATFORM).await?;
    let on_windows = assets
        .iter()
        .map(|asset| asset.app_name.clone())
        .collect::<BTreeSet<_>>();
    // An enhancement like the Mac list: when the library service does not
    // answer, the Windows list is still the library it always was.
    let owned_elsewhere = fetch_owned_records(&client, &token).await.unwrap_or_default();
    // Native-Mac is an enhancement to a library, never a precondition for one:
    // if Epic will not answer for the Mac platform right now, every game simply
    // goes unmarked rather than the sync failing.
    //
    // `ok()` rather than `unwrap_or_default()`: an empty set and a refused
    // request are not the same answer. Collapsing them wrote
    // `native_mac = false` on every entitlement, so one 503 relabelled a whole
    // library "Windows only" until the user happened to sync again.
    let native_mac = fetch_assets(&client, &token, MAC_PLATFORM)
        .await
        .ok()
        .map(|assets| {
            assets
                .into_iter()
                .map(|asset| asset.app_name)
                .collect::<BTreeSet<_>>()
        });
    // Locally installed games are joined in by app name, which is exactly the
    // `source_id` the catalog already stores for an Epic entry. Reading
    // `statuses()` also picks up games Orivo installed itself on macOS/Android.
    let installations = crate::epic_install::statuses();

    // Group by namespace: Epic's bulk catalog endpoint is namespace-scoped, so
    // one request per namespace batch replaces one request per game.
    let mut by_namespace: BTreeMap<String, Vec<LauncherAsset>> = BTreeMap::new();
    let mut library = SourceLibrary::default();
    let mut seen = BTreeSet::new();
    // Epic can hold one game under two app names in a namespace (Fall Guys
    // has two), and the library service returns both. The Windows list comes
    // first, so its record is the one kept.
    let mut titles = BTreeSet::new();
    for asset in assets.into_iter().chain(owned_elsewhere) {
        // `ue` is the Unreal Engine marketplace namespace: plugins and assets,
        // never games. Everything else is decided by the catalog categories.
        if asset.namespace.is_empty() || asset.namespace == "ue" || asset.app_name.is_empty() {
            continue;
        }
        if !seen.insert((asset.namespace.clone(), asset.app_name.clone())) {
            continue;
        }
        by_namespace
            .entry(asset.namespace.clone())
            .or_default()
            .push(asset);
    }

    for (namespace, assets) in by_namespace {
        for batch in assets.chunks(CATALOG_BATCH_SIZE) {
            // Metadata is an enhancement. A namespace Epic will not describe
            // right now must not remove those games from the library.
            let items = fetch_catalog_items(&client, &token, &namespace, batch)
                .await
                .unwrap_or_default();
            for asset in batch {
                let Some(item) = items.get(&asset.catalog_item_id) else {
                    continue;
                };
                if !is_game(item) {
                    continue;
                }
                let mut game = library_game(
                    &namespace,
                    asset,
                    item,
                    native_mac.as_ref().map(|set| set.contains(&asset.app_name)),
                    installations.get(&asset.app_name).cloned(),
                );
                if !first_of_its_title(&mut titles, &namespace, &game.title) {
                    continue;
                }
                if !on_windows.contains(&asset.app_name) {
                    game.platforms = only_found_elsewhere(game.native_mac);
                }
                library.push(PROVIDER, game);
            }
        }
    }

    library.sort_by_title();
    Ok(library)
}

/// Whether this is the first record of its game: same namespace, same title
/// give or take case and punctuation.
fn first_of_its_title(titles: &mut BTreeSet<(String, String)>, namespace: &str, title: &str) -> bool {
    titles.insert((namespace.to_string(), crate::store_choices::normalise(title)))
}

/// The platforms of a game the Windows list does not have: the Mac when the
/// Mac list has it, nothing claimed otherwise.
fn only_found_elsewhere(native_mac: Option<bool>) -> Vec<SourcePlatform> {
    if native_mac == Some(true) {
        vec![SourcePlatform::Macos]
    } else {
        Vec::new()
    }
}

async fn fetch_owned_records(
    client: &reqwest::Client,
    token: &str,
) -> Result<Vec<LauncherAsset>, SourceError> {
    let mut records = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_LIBRARY_PAGES {
        let mut request = client
            .get(LIBRARY_ITEMS_ENDPOINT)
            .query(&[("includeMetadata", "true")])
            .bearer_auth(token);
        if let Some(cursor) = &cursor {
            request = request.query(&[("cursor", cursor.as_str())]);
        }
        let response = request.send().await.map_err(|_| SourceError::Network(PROVIDER))?;
        if !response.status().is_success() {
            return Err(sources::error_for_status(PROVIDER, response.status()));
        }
        let page = response
            .json::<LibraryPage>()
            .await
            .map_err(|_| SourceError::UnexpectedResponse(PROVIDER))?;
        records.extend(page.records);
        match page.metadata.next_cursor.filter(|next| !next.is_empty()) {
            Some(next) if cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
            _ => break,
        }
    }
    Ok(records)
}

async fn fetch_assets(
    client: &reqwest::Client,
    token: &str,
    platform: &str,
) -> Result<Vec<LauncherAsset>, SourceError> {
    let response = client
        .get(format!("{LAUNCHER_ASSETS_ENDPOINT}/{platform}"))
        .query(&[("label", "Live")])
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| SourceError::Network(PROVIDER))?;
    if !response.status().is_success() {
        return Err(sources::error_for_status(PROVIDER, response.status()));
    }
    response
        .json::<Vec<LauncherAsset>>()
        .await
        .map_err(|_| SourceError::UnexpectedResponse(PROVIDER))
}

async fn fetch_catalog_items(
    client: &reqwest::Client,
    token: &str,
    namespace: &str,
    batch: &[LauncherAsset],
) -> Result<BTreeMap<String, CatalogItem>, SourceError> {
    // The namespace is interpolated into the path, so it is checked against the
    // same opaque grammar the catalog uses before it can shape a request.
    if !crate::catalog::is_valid_provider_reference(namespace) {
        return Ok(BTreeMap::new());
    }
    let mut query = vec![
        ("includeDLCDetails", "false".to_string()),
        ("includeMainGameDetails", "false".to_string()),
        ("country", "US".to_string()),
        ("locale", "en-US".to_string()),
    ];
    for asset in batch {
        if crate::catalog::is_valid_provider_reference(&asset.catalog_item_id) {
            query.push(("id", asset.catalog_item_id.clone()));
        }
    }
    let response = client
        .get(format!(
            "{CATALOG_HOST}/catalog/api/shared/namespace/{namespace}/bulk/items"
        ))
        .query(&query)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| SourceError::Network(PROVIDER))?;
    if !response.status().is_success() {
        return Err(sources::error_for_status(PROVIDER, response.status()));
    }
    response
        .json::<BTreeMap<String, CatalogItem>>()
        .await
        .map_err(|_| SourceError::UnexpectedResponse(PROVIDER))
}

/// Epic's entitlement list also carries add-ons, engine builds and the store's
/// own applications. Only entries the catalog itself files under `games`, and
/// that are not an add-on, belong in a game library.
fn is_game(item: &CatalogItem) -> bool {
    let mut is_game = false;
    for category in &item.categories {
        match category.path.as_str() {
            "games" => is_game = true,
            "addons" | "digitalextras" | "plugins" | "engines" | "assets" | "projects" => {
                return false;
            }
            _ => {}
        }
    }
    is_game
}

fn library_game(
    namespace: &str,
    asset: &LauncherAsset,
    item: &CatalogItem,
    native_mac: Option<bool>,
    install: Option<crate::epic_install::EpicInstallStatus>,
) -> SourceLibraryGame {
    SourceLibraryGame {
        native_mac,
        // Every entitlement in this library came out of Epic's *Windows* asset
        // list, so the Windows build is not an inference — it is where the game
        // was found. The Mac list adds the second row when it answered.
        platforms: if native_mac == Some(true) {
            vec![SourcePlatform::Windows, SourcePlatform::Macos]
        } else {
            vec![SourcePlatform::Windows]
        },
        install: install.map(Into::into),
        source_id: asset.app_name.clone(),
        // The Epic launcher URI needs all three parts, so the launch reference
        // keeps them joined rather than storing three loose fields.
        launch_ref: format!("{}:{}:{}", namespace, asset.catalog_item_id, asset.app_name),
        title: item.title.clone(),
        description: sources::normalize_html_text(&item.description, 600),
        // Epic's bulk catalog carries no genre — `categories` files an entry as
        // `games`, not as an RPG — so the library takes none from here. The
        // studio used to be put in this field for want of anything better,
        // which is how "Ubisoft Montréal" ended up billed as a genre.
        genre: None,
        developer: (!item.developer.trim().is_empty()).then(|| item.developer.clone()),
        cover_url: key_image(item, &["DieselGameBoxTall", "OfferImageTall", "Thumbnail"]),
        // Epic ships the wordmark apart from the artwork precisely so a client
        // can lay one over the other. Orivo now does, so it is worth taking —
        // as a logo. It is still never a wallpaper: a transparent PNG makes a
        // terrible one, and no wallpaper reads better than a bad one.
        logo_url: key_image(item, &["DieselGameBoxLogo"]),
        hero_url: key_image(item, &["DieselGameBox", "OfferImageWide"]),
        landscape_url: key_image(item, &["DieselGameBox", "OfferImageWide"]),
        play_time_seconds: 0,
        last_played_at: None,
    }
}

fn key_image(item: &CatalogItem, preference: &[&str]) -> Option<String> {
    preference.iter().find_map(|wanted| {
        item.key_images
            .iter()
            .find(|image| image.kind == *wanted && !image.url.is_empty())
            .map(|image| image.url.clone())
    })
}

fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_read_only_from_epics_own_redirect_page() {
        let redirect =
            reqwest::Url::parse("https://www.epicgames.com/id/api/redirect?clientId=x").unwrap();
        let login = reqwest::Url::parse("https://www.epicgames.com/id/login").unwrap();
        let lookalike =
            reqwest::Url::parse("https://epicgames.com.evil.example/id/api/redirect").unwrap();

        assert!(is_authorization_page(&redirect));
        assert!(!is_authorization_page(&login));
        assert!(!is_authorization_page(&lookalike));
    }

    #[test]
    fn a_code_is_read_only_from_the_relay_navigation_orivo_owns() {
        let relay =
            reqwest::Url::parse("https://orivo.invalid/epic-authorization?code=abc123").unwrap();
        let elsewhere =
            reqwest::Url::parse("https://evil.example/epic-authorization?code=abc123").unwrap();
        let insecure =
            reqwest::Url::parse("http://orivo.invalid/epic-authorization?code=abc123").unwrap();

        assert!(ANDROID_RELAY_SCRIPT.contains(&format!(
            "https://{ANDROID_RELAY_HOST}{ANDROID_RELAY_PATH}?code="
        )));
        assert_eq!(
            authorization_code_from_relay_url(&relay).as_deref(),
            Some("abc123")
        );
        assert!(authorization_code_from_relay_url(&elsewhere).is_none());
        assert!(authorization_code_from_relay_url(&insecure).is_none());
        assert!(
            authorization_code_from_relay_url(
                &reqwest::Url::parse("https://orivo.invalid/epic-authorization?code=a%20b")
                    .unwrap()
            )
            .is_none()
        );
    }

    #[test]
    fn accepts_direct_and_json_wrapped_authorization_results() {
        let direct = r#"{"code":"6a1f2b3c4d5e6f7a8b9c0d1e2f3a4b5c"}"#;
        let wrapped = serde_json::to_string(direct).unwrap();

        assert_eq!(
            authorization_code_from_eval(direct).as_deref(),
            Some("6a1f2b3c4d5e6f7a8b9c0d1e2f3a4b5c")
        );
        assert_eq!(
            authorization_code_from_eval(&wrapped).as_deref(),
            Some("6a1f2b3c4d5e6f7a8b9c0d1e2f3a4b5c")
        );
        assert!(authorization_code_from_eval(r#"{"code":""}"#).is_none());
        assert!(authorization_code_from_eval(r#"{"code":"a b"}"#).is_none());
        assert!(authorization_code_from_eval("not json").is_none());
    }

    #[test]
    fn only_catalog_games_reach_the_library() {
        let game = CatalogItem {
            categories: vec![CatalogCategory {
                path: "games".into(),
            }],
            ..CatalogItem::default()
        };
        let add_on = CatalogItem {
            categories: vec![
                CatalogCategory {
                    path: "games".into(),
                },
                CatalogCategory {
                    path: "addons".into(),
                },
            ],
            ..CatalogItem::default()
        };
        let application = CatalogItem {
            categories: vec![CatalogCategory {
                path: "applications".into(),
            }],
            ..CatalogItem::default()
        };

        assert!(is_game(&game));
        assert!(!is_game(&add_on));
        assert!(!is_game(&application));
    }

    #[test]
    fn builds_a_three_part_launch_reference_the_epic_client_understands() {
        let asset = LauncherAsset {
            app_name: "Sugar".into(),
            catalog_item_id: "a1b2c3".into(),
            namespace: "d5241c".into(),
        };
        let item = CatalogItem {
            title: "Fall Guys".into(),
            key_images: vec![CatalogImage {
                kind: "DieselGameBoxTall".into(),
                url: "https://cdn1.epicgames.com/tall.png".into(),
            }],
            categories: vec![CatalogCategory {
                path: "games".into(),
            }],
            ..CatalogItem::default()
        };

        let game = library_game("d5241c", &asset, &item, Some(false), None);
        assert_eq!(game.source_id, "Sugar");
        assert_eq!(game.launch_ref, "d5241c:a1b2c3:Sugar");
        assert_eq!(
            game.cover_url.as_deref(),
            Some("https://cdn1.epicgames.com/tall.png")
        );
        assert!(crate::catalog::is_valid_provider_reference(
            &game.launch_ref
        ));
        assert_eq!(game.native_mac, Some(false));
        assert!(game.install.is_none());
    }

    #[test]
    fn a_game_owned_without_a_windows_build_comes_from_the_library_service() {
        let page: LibraryPage = serde_json::from_str(
            r#"{"responseMetadata":{"nextCursor":"abc"},"records":[
                {"namespace":"0a2d9f6403244d12969e11da6713137b","catalogItemId":"50118b7f954e450f8823df1614b24e80","appName":"0a2d9f6403244d12969e11da6713137b","productId":"x","sandboxName":"Live","recordType":"APPLICATION"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(page.metadata.next_cursor.as_deref(), Some("abc"));
        assert_eq!(page.records.len(), 1);
        assert_eq!(page.records[0].catalog_item_id, "50118b7f954e450f8823df1614b24e80");
        // Not in the Windows list: no Windows build is claimed for it.
        assert_eq!(only_found_elsewhere(None), Vec::<SourcePlatform>::new());
        assert_eq!(only_found_elsewhere(Some(false)), Vec::<SourcePlatform>::new());
        assert_eq!(only_found_elsewhere(Some(true)), vec![SourcePlatform::Macos]);
        // Fall Guys is two app names in one namespace: one card.
        let mut titles = BTreeSet::new();
        assert!(first_of_its_title(&mut titles, "50118b7f", "Fall Guys"));
        assert!(!first_of_its_title(&mut titles, "50118b7f", "Fall Guys"));
        assert!(!first_of_its_title(&mut titles, "50118b7f", "FALL GUYS™"));
        // Another namespace is another game, whatever its name.
        assert!(first_of_its_title(&mut titles, "other", "Fall Guys"));
        // The last page has no cursor, and that is not an error.
        let last: LibraryPage = serde_json::from_str(r#"{"records":[]}"#).unwrap();
        assert!(last.metadata.next_cursor.is_none());
    }

    /// A refused Mac request is not the same answer as an empty one. Collapsing
    /// the two wrote `native_mac = false` on every entitlement, so a single 503
    /// during a sync relabelled a whole library "Windows only" and it stayed
    /// that way until the user manually synced again.
    #[test]
    fn a_failed_mac_lookup_leaves_the_platform_unknown_rather_than_windows_only() {
        let asset = LauncherAsset {
            app_name: "Sugar".into(),
            catalog_item_id: "a1b2c3".into(),
            namespace: "d5241c".into(),
        };
        let item = CatalogItem {
            categories: vec![CatalogCategory {
                path: "games".into(),
            }],
            ..CatalogItem::default()
        };

        let game = library_game("d5241c", &asset, &item, None, None);
        assert_eq!(game.native_mac, None);
    }

    #[test]
    fn a_mac_entitlement_and_a_running_download_travel_with_the_library_record() {
        let asset = LauncherAsset {
            app_name: "Sugar".into(),
            catalog_item_id: "a1b2c3".into(),
            namespace: "d5241c".into(),
        };
        let item = CatalogItem {
            title: "Fall Guys".into(),
            categories: vec![CatalogCategory {
                path: "games".into(),
            }],
            ..CatalogItem::default()
        };
        let install = crate::epic_install::EpicInstallStatus {
            app_name: "Sugar".into(),
            state: crate::epic_install::EpicInstallState::Installing,
            percent: 42,
            installed_bytes: 42,
            total_bytes: 100,
            install_path: Some("/Users/Shared/Epic/Fall Guys".into()),
        };

        let game = library_game("d5241c", &asset, &item, Some(true), Some(install));
        assert_eq!(game.native_mac, Some(true));
        let install = game.install.unwrap();
        assert!(install.installing);
        assert!(!install.installed);
        assert_eq!(install.percent, 42);
    }

    #[test]
    fn the_login_url_carries_an_encoded_redirect() {
        let url = login_url();
        assert!(url.starts_with("https://www.epicgames.com/id/login?redirectUrl=https%3A%2F%2F"));
        assert!(!url.contains("redirectUrl=https://"));
    }

    #[test]
    fn parses_valid_exchange_codes_and_redacts_them_in_debug_output() {
        assert_eq!(
            parse_exchange_code(br#"{"expiresInSeconds":300,"code":"0123456789abcdef"}"#),
            Some("0123456789abcdef".into())
        );
        assert_eq!(parse_exchange_code(br#"{"code":""}"#), None);
        assert_eq!(parse_exchange_code(br#"{"code":"bad code"}"#), None);
        assert_eq!(parse_exchange_code(br#"{"code":"bad\nline"}"#), None);

        let secret = "SuperSecretExchangeCode987654";
        let auth = EpicLaunchAuth::for_test(secret, "acct-1", "Sam");
        let debug = format!("{auth:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains(secret));
    }
}
