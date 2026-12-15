//! Live Store search across public, keyless storefront APIs.
//!
//! The bundled catalogue stays what it is: a curated shelf. This module answers
//! the query the shelf cannot — an arbitrary game — by asking a search endpoint
//! for compact hits and remembering only the ones the reader actually saw.
//!
//! Three costs are bounded here, in the host rather than the WebView:
//!
//! * **Bandwidth**: a query returns a page of hits, not a catalogue. Details
//!   are fetched only when a card is opened, through the existing detail path.
//! * **Requests**: identical in-flight queries share one fetch, and answers are
//!   cached with a TTL. Four upstream calls may run at once, the limit already
//!   documented in `docs/frontend/selector-contract.md`.
//! * **Throttling**: one limiter and one 429 policy for every upstream. A
//!   throttled provider is opened for a short window and its last answer is
//!   served instead; search never fails the page because a storefront said no.

use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;
use tauri::{AppHandle, Manager};
use tokio::sync::{OnceCell, Semaphore};

use crate::store::{
    LiveSearchGame, OfferAvailability, ProviderHealth, ProviderStatus, StoreBrowsePage,
    StoreProviderId,
};

const MIN_QUERY_LENGTH: usize = 2;
const MAX_QUERY_LENGTH: usize = 120;
const DEFAULT_LIMIT: usize = 24;
const MAX_LIMIT: usize = 48;
/// Queries are the unit of caching: a typo typed and erased must not cost a
/// second round trip when the reader corrects it.
const CACHE_CAP: usize = 200;
const CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const EMPTY_TTL: Duration = Duration::from_secs(2 * 60);
const MAX_CONCURRENT: usize = 4;
const MAX_ATTEMPTS: usize = 3;
const BREAKER_WINDOW: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const USER_AGENT: &str = "Orivo/0.3 (+https://orivo.io)";

/// The storefront a query is asked of. Both share the cache, coalescing and
/// the limiter; only the endpoints and the shape of their answers differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchKind {
    Steam,
    Nintendo,
}

impl SearchKind {
    fn provider(self) -> StoreProviderId {
        match self {
            Self::Steam => StoreProviderId::Steam,
            Self::Nintendo => StoreProviderId::Nintendo,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::Nintendo => "Nintendo eShop",
        }
    }

    fn breaker_key(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Nintendo => "nintendo",
        }
    }
}

/// What one query resolved to. Empty hits are an answer too: they are cached
/// briefly so a misspelling does not become a request per keystroke.
#[derive(Debug, Clone)]
struct SearchOutcome {
    hits: Vec<Hit>,
    kind: SearchKind,
    health: ProviderHealth,
}

#[derive(Debug, Clone)]
struct Hit {
    provider: StoreProviderId,
    external_id: String,
    title: String,
    cover_url: String,
    hero_url: String,
    landscape_url: String,
    offer_url: String,
    price_minor: Option<i64>,
    currency: Option<String>,
}

struct CacheEntry {
    at: Instant,
    ttl: Duration,
    outcome: Arc<SearchOutcome>,
}

// The network seam. Tests inject a fake so no test in this module reaches a
// storefront; the 429 path needs the status and `Retry-After` to be observable.
#[derive(Debug, Clone)]
struct HttpReply {
    status: u16,
    retry_after_secs: Option<u64>,
    body: Option<serde_json::Value>,
}

#[derive(Debug)]
enum SearchError {
    Transport,
}

trait SearchHttp: Send + Sync {
    fn get_json<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<HttpReply, SearchError>> + Send + 'a>>;

    /// Behind the seam so a test can check the backoff without waiting on it.
    fn pause<'a>(&'a self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move { tokio::time::sleep(duration).await })
    }
}

struct ReqwestSearchHttp {
    client: reqwest::Client,
}

impl ReqwestSearchHttp {
    fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::limited(2))
            .build()
            .map_err(|error| format!("Orivo could not start a store search: {error}"))?;
        Ok(Self { client })
    }
}

impl SearchHttp for ReqwestSearchHttp {
    fn get_json<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<HttpReply, SearchError>> + Send + 'a>> {
        Box::pin(async move {
            let response = self
                .client
                .get(url)
                .send()
                .await
                .map_err(|_| SearchError::Transport)?;
            let status = response.status().as_u16();
            let retry_after_secs = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok());
            if status == 429 {
                return Ok(HttpReply {
                    status,
                    retry_after_secs,
                    body: None,
                });
            }
            if !(200..300).contains(&status) {
                return Ok(HttpReply {
                    status,
                    retry_after_secs,
                    body: None,
                });
            }
            let bytes = response
                .bytes()
                .await
                .map_err(|_| SearchError::Transport)?;
            if bytes.len() > MAX_RESPONSE_BYTES {
                return Ok(HttpReply {
                    status,
                    retry_after_secs,
                    body: None,
                });
            }
            let body = serde_json::from_slice(&bytes).ok();
            Ok(HttpReply {
                status,
                retry_after_secs,
                body,
            })
        })
    }
}

struct SearchService<H: SearchHttp> {
    http: H,
    kind: SearchKind,
    cache: Mutex<HashMap<String, CacheEntry>>,
    order: Mutex<VecDeque<String>>,
    in_flight: Mutex<HashMap<String, Arc<OnceCell<Arc<SearchOutcome>>>>>,
    throttled_until: Mutex<HashMap<&'static str, Instant>>,
    permits: Arc<Semaphore>,
}

impl<H: SearchHttp> SearchService<H> {
    fn new(http: H) -> Self {
        Self::for_kind(http, SearchKind::Steam)
    }

    fn for_kind(http: H, kind: SearchKind) -> Self {
        Self {
            http,
            kind,
            cache: Mutex::new(HashMap::new()),
            order: Mutex::new(VecDeque::new()),
            in_flight: Mutex::new(HashMap::new()),
            throttled_until: Mutex::new(HashMap::new()),
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT)),
        }
    }

    async fn resolve(&self, query: &str, limit: usize, region: &str) -> Arc<SearchOutcome> {
        // Region is part of the key: the same title has a different price in
        // each storefront, and a cached price must never cross a border.
        let key = format!(
            "{}|{}|{}|{}",
            self.kind.breaker_key(),
            region,
            normalize(query),
            limit
        );
        if let Some(outcome) = self.cached(&key) {
            return outcome;
        }
        // One cell per query: a debounced keystroke burst or two quick clicks
        // share the fetch instead of spending two requests on the same answer.
        let cell = {
            let mut flights = self.in_flight.lock().expect("search flight lock");
            flights
                .entry(key.clone())
                .or_insert_with(|| Arc::new(OnceCell::new()))
                .clone()
        };
        let outcome = cell
            .get_or_init(|| async { Arc::new(self.fetch(query, limit, region).await) })
            .await
            .clone();
        self.in_flight
            .lock()
            .expect("search flight lock")
            .remove(&key);
        self.remember(key, outcome.clone());
        outcome
    }

    fn cached(&self, key: &str) -> Option<Arc<SearchOutcome>> {
        let mut cache = self.cache.lock().expect("search cache lock");
        let entry = cache.get(key)?;
        if entry.at.elapsed() >= entry.ttl {
            cache.remove(key);
            return None;
        }
        let mut order = self.order.lock().expect("search cache order lock");
        if let Some(position) = order.iter().position(|item| item == key) {
            if let Some(item) = order.remove(position) {
                order.push_back(item);
            }
        }
        Some(entry.outcome.clone())
    }

    fn remember(&self, key: String, outcome: Arc<SearchOutcome>) {
        let ttl = if outcome.hits.is_empty() {
            EMPTY_TTL
        } else {
            CACHE_TTL
        };
        let mut cache = self.cache.lock().expect("search cache lock");
        cache.insert(
            key.clone(),
            CacheEntry {
                at: Instant::now(),
                ttl,
                outcome,
            },
        );
        let mut order = self.order.lock().expect("search cache order lock");
        order.retain(|item| item != &key);
        order.push_back(key.clone());
        while order.len() > CACHE_CAP {
            if let Some(oldest) = order.pop_front() {
                cache.remove(&oldest);
            }
        }
    }

    async fn fetch(&self, query: &str, limit: usize, region: &str) -> SearchOutcome {
        match self.kind {
            SearchKind::Steam => self.fetch_steam(query, limit).await,
            SearchKind::Nintendo => self.fetch_nintendo(query, limit, region).await,
        }
    }

    async fn fetch_steam(&self, query: &str, limit: usize) -> SearchOutcome {
        let url = format!(
            "https://store.steampowered.com/api/storesearch/?term={}&cc=us&l=en",
            urlencode(query)
        );
        let reply = self.request("steam", &url).await;
        let health = if reply.is_some() {
            ProviderHealth::Available
        } else {
            ProviderHealth::Degraded
        };
        let items: Vec<SteamSearchItem> = reply
            .and_then(|body| serde_json::from_value::<SteamSearchResponse>(body).ok())
            .map(|response| response.items)
            .unwrap_or_default();
        // `storesearch` quotes the app's own price in the requested region.
        // Reading that is cheaper and more honest than a second lookup that
        // would attribute another shop's cheapest deal to Steam.
        let hits = items
            .into_iter()
            .filter(|item| item.id > 0 && !item.name.trim().is_empty())
            .take(limit)
            .map(|item| {
                let id = item.id.to_string();
                let artwork = |asset: &str| {
                    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/{asset}")
                };
                Hit {
                    provider: StoreProviderId::Steam,
                    external_id: id.clone(),
                    title: item.name.trim().to_string(),
                    cover_url: artwork("library_600x900.jpg"),
                    hero_url: artwork("header.jpg"),
                    landscape_url: artwork("capsule_616x353.jpg"),
                    offer_url: format!("https://store.steampowered.com/app/{id}/"),
                    price_minor: item.price.as_ref().map(|price| price.final_minor),
                    currency: item.price.map(|price| price.currency),
                }
            })
            .collect();
        SearchOutcome {
            hits,
            kind: SearchKind::Steam,
            health,
        }
    }

    async fn fetch_nintendo(&self, query: &str, limit: usize, region: &str) -> SearchOutcome {
        // One public, keyless discovery call. The filter keeps the answer to
        // digital Switch games: a 3DS title with no nsuid cannot be sold here.
        let search_url = format!(
            "https://searching.nintendo-europe.com/en/select?q={}&fq=type%3AGAME%20AND%20nsuid_txt%3A*&rows={}&wt=json&fl=title,nsuid_txt,image_url_h16x9_s,image_url_sq_s,url,system_names_txt",
            urlencode(query),
            limit
        );
        let reply = self.request("nintendo", &search_url).await;
        let health = if reply.is_some() {
            ProviderHealth::Available
        } else {
            ProviderHealth::Degraded
        };
        let docs = reply
            .and_then(|body| serde_json::from_value::<NintendoSearchResponse>(body).ok())
            .map(|response| response.response.docs)
            .unwrap_or_default();

        let mut hits = Vec::new();
        let mut ids = Vec::new();
        for doc in docs {
            let title = doc.title.trim().to_string();
            let external_id = doc
                .nsuid_txt
                .first()
                .map(|value| value.trim())
                .filter(|value| {
                    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
                })
                .unwrap_or_default()
                .to_string();
            if title.is_empty() || external_id.is_empty() || ids.contains(&external_id) {
                continue;
            }
            if !doc.system_names_txt.iter().any(|name| {
                name.eq_ignore_ascii_case("Nintendo Switch")
                    || name.eq_ignore_ascii_case("Nintendo Switch 2")
            }) {
                continue;
            }
            // The path comes from the storefront's own index and is turned
            // into a destination by the host, never by the WebView.
            let offer_url = if doc.url.starts_with('/') && !doc.url.starts_with("//") {
                format!("https://www.nintendo.com{}", doc.url)
            } else {
                String::new()
            };
            ids.push(external_id.clone());
            hits.push(Hit {
                provider: StoreProviderId::Nintendo,
                external_id,
                title,
                cover_url: doc.image_url_sq_s.trim().to_string(),
                hero_url: String::new(),
                landscape_url: doc.image_url_h16x9_s.trim().to_string(),
                offer_url,
                price_minor: None,
                currency: None,
            });
            if hits.len() >= limit {
                break;
            }
        }

        // Prices are a second, batched call, not a per-card lookup. A nsuid
        // that is not on sale in this region keeps its card but no price.
        let mut price_answered = true;
        if !hits.is_empty() {
            let price_url = format!(
                "https://api.ec.nintendo.com/v1/price?country={}&lang=en&ids={}",
                urlencode(region),
                ids.join(",")
            );
            let price_reply = self.request("nintendo-price", &price_url).await;
            price_answered = price_reply.is_some();
            let prices = price_reply
                .and_then(|body| serde_json::from_value::<NintendoPriceResponse>(body).ok())
                .map(|response| response.prices)
                .unwrap_or_default()
                .into_iter()
                .map(|price| (price.title_id.to_string(), price))
                .collect::<HashMap<_, _>>();
            for hit in &mut hits {
                if let Some(price) = prices.get(&hit.external_id)
                    && price.sales_status == "onsale"
                    && let Some(amount) = price.regular_price.as_ref()
                    && let Some(minor) = parse_price_minor(&amount.raw_value)
                {
                    hit.price_minor = Some(minor);
                    hit.currency = Some(amount.currency.clone());
                }
            }
        }
        let health = if health == ProviderHealth::Available && !price_answered {
            ProviderHealth::Degraded
        } else {
            health
        };
        SearchOutcome {
            hits,
            kind: SearchKind::Nintendo,
            health,
        }
    }

    /// One request with a bounded retry. 429 honours `Retry-After` when the
    /// store gives it, and opens a short circuit after the last attempt so a
    /// throttled storefront is not asked again on every keystroke.
    async fn request(&self, provider: &'static str, url: &str) -> Option<serde_json::Value> {
        if self.breaker_open(provider) {
            return None;
        }
        let _permit = self.permits.clone().acquire_owned().await.ok()?;
        let mut throttled = false;
        for attempt in 0..MAX_ATTEMPTS {
            match self.http.get_json(url).await {
                Ok(reply) if reply.status == 429 => {
                    throttled = true;
                    if attempt + 1 < MAX_ATTEMPTS {
                        self.pause_after_429(reply.retry_after_secs, attempt).await;
                    }
                }
                Ok(reply) if (200..300).contains(&reply.status) => {
                    self.throttled_until
                        .lock()
                        .expect("search breaker lock")
                        .remove(provider);
                    return reply.body;
                }
                Ok(_) => return None,
                Err(SearchError::Transport) if attempt + 1 < MAX_ATTEMPTS => {
                    self.http
                        .pause(Duration::from_millis(200 * (attempt as u64 + 1)))
                        .await;
                }
                Err(_) => return None,
            }
        }
        if throttled {
            self.throttled_until
                .lock()
                .expect("search breaker lock")
                .insert(provider, Instant::now() + BREAKER_WINDOW);
        }
        None
    }

    async fn pause_after_429(&self, retry_after: Option<u64>, attempt: usize) {
        let duration = retry_after
            .map(|seconds| Duration::from_secs(seconds.min(5)))
            .unwrap_or_else(|| Duration::from_millis(400 * (attempt as u64 + 1)));
        self.http.pause(duration).await;
    }

    fn breaker_open(&self, provider: &'static str) -> bool {
        let mut until = self
            .throttled_until
            .lock()
            .expect("search breaker lock");
        match until.get(provider) {
            Some(at) if Instant::now() < *at => true,
            Some(_) => {
                until.remove(provider);
                false
            }
            None => false,
        }
    }
}

#[derive(Debug, Deserialize)]
struct SteamSearchResponse {
    #[serde(default)]
    items: Vec<SteamSearchItem>,
}

#[derive(Debug, Deserialize)]
struct SteamSearchItem {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    name: String,
    price: Option<SteamSearchPrice>,
}

#[derive(Debug, Deserialize)]
struct SteamSearchPrice {
    #[serde(rename = "final", default)]
    final_minor: i64,
    #[serde(default)]
    currency: String,
}

#[derive(Debug, Deserialize)]
struct NintendoSearchResponse {
    #[serde(default)]
    response: NintendoSearchResults,
}

#[derive(Debug, Default, Deserialize)]
struct NintendoSearchResults {
    #[serde(default)]
    docs: Vec<NintendoDoc>,
}

#[derive(Debug, Deserialize)]
struct NintendoDoc {
    #[serde(default)]
    title: String,
    #[serde(default)]
    nsuid_txt: Vec<String>,
    #[serde(default)]
    image_url_h16x9_s: String,
    #[serde(default)]
    image_url_sq_s: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    system_names_txt: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct NintendoPriceResponse {
    #[serde(default)]
    prices: Vec<NintendoPrice>,
}

#[derive(Debug, Deserialize)]
struct NintendoPrice {
    #[serde(default)]
    title_id: u64,
    #[serde(default)]
    sales_status: String,
    #[serde(default)]
    regular_price: Option<NintendoPriceAmount>,
}

#[derive(Debug, Deserialize)]
struct NintendoPriceAmount {
    #[serde(default)]
    raw_value: String,
    #[serde(default)]
    currency: String,
}

/// The eShop quotes a decimal string, never a float: read the two decimal
/// places as minor units so `69.99` cannot drift into `6998` or `7000`.
fn parse_price_minor(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    let (major, decimals) = raw.split_once('.').unwrap_or((raw, "0"));
    if decimals.is_empty() || decimals.len() > 2 || !decimals.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let major = major.trim().parse::<i64>().ok()?;
    let minor = format!("{decimals:0<2}").parse::<i64>().ok()?;
    Some(major * 100 + minor)
}

fn normalize(value: &str) -> String {
    value.trim().to_lowercase()
}

fn urlencode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn provider_status(provider: StoreProviderId, label: &str, health: ProviderHealth) -> ProviderStatus {
    ProviderStatus {
        provider,
        label: label.to_string(),
        health,
        message: match health {
            ProviderHealth::Available => format!("{label} search is up to date."),
            ProviderHealth::Degraded => format!("{label} could not be reached; showing cached results."),
            _ => format!("{label} search is unavailable."),
        },
        // Search reads a live endpoint, not the derived cache's refresh clock,
        // so there is no honest cache timestamp to put on the status.
        refreshed_at: None,
    }
}

fn statuses_for(outcome: &SearchOutcome) -> Vec<ProviderStatus> {
    vec![provider_status(
        outcome.kind.provider(),
        outcome.kind.label(),
        outcome.health,
    )]
}

fn empty_page(outcome: Option<&SearchOutcome>) -> StoreBrowsePage {
    StoreBrowsePage {
        games: Vec::new(),
        next_cursor: None,
        provider_statuses: outcome.map(statuses_for).unwrap_or_default(),
    }
}

static SEARCH: OnceCell<SearchService<ReqwestSearchHttp>> = OnceCell::const_new();
static NINTENDO_SEARCH: OnceCell<SearchService<ReqwestSearchHttp>> = OnceCell::const_new();

async fn search_service() -> Result<&'static SearchService<ReqwestSearchHttp>, String> {
    SEARCH
        .get_or_try_init(|| async {
            ReqwestSearchHttp::new().map(|http| SearchService::new(http))
        })
        .await
}

async fn nintendo_search_service() -> Result<&'static SearchService<ReqwestSearchHttp>, String> {
    NINTENDO_SEARCH
        .get_or_try_init(|| async {
            ReqwestSearchHttp::new().map(|http| {
                SearchService::for_kind(http, SearchKind::Nintendo)
            })
        })
        .await
}

/// The one command the Store page calls when the query is not empty. Results
/// are written to the derived cache so an opened card has a detail and an
/// offer; nothing here reads the library or returns a secret.
#[tauri::command]
pub async fn search_store(
    app: AppHandle,
    query: String,
    limit: Option<usize>,
    provider: Option<StoreProviderId>,
) -> Result<StoreBrowsePage, String> {
    let trimmed = query.trim();
    if trimmed.len() < MIN_QUERY_LENGTH || trimmed.len() > MAX_QUERY_LENGTH {
        return Ok(empty_page(None));
    }
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let region = crate::store::store_region(&app)?;
    let kind = if provider == Some(StoreProviderId::Nintendo) {
        SearchKind::Nintendo
    } else {
        SearchKind::Steam
    };
    let outcome = if kind == SearchKind::Nintendo {
        nintendo_search_service()
            .await?
            .resolve(trimmed, limit, &region)
            .await
    } else {
        search_service()
            .await?
            .resolve(trimmed, limit, &region)
            .await
    };
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Orivo could not resolve its store cache directory: {error}"))?;
    if outcome.hits.is_empty() {
        // A throttled or offline store must not blank a shelf the reader can
        // still answer locally, and the previous query's rows are no longer
        // an answer to this one.
        let _ = crate::store::remember_live_search_games(&directory, Vec::new(), now_ms());
        let mut page = empty_page(Some(&outcome));
        page.games = if kind == SearchKind::Nintendo {
            crate::store::bundled_search_fallback_for(
                trimmed,
                limit,
                Some(StoreProviderId::Nintendo),
            )
        } else {
            crate::store::bundled_search_fallback(trimmed, limit)
        };
        return Ok(page);
    }

    let live = outcome
        .hits
        .iter()
        .map(|hit| LiveSearchGame {
            provider: hit.provider,
            external_id: hit.external_id.clone(),
            title: hit.title.clone(),
            cover_url: hit.cover_url.clone(),
            hero_url: hit.hero_url.clone(),
            landscape_url: hit.landscape_url.clone(),
            offer_url: hit.offer_url.clone(),
            price_minor: hit.price_minor,
            currency: hit.currency.clone(),
            region: region.clone(),
            verified_at_epoch_ms: hit.price_minor.map(|_| now_ms()),
            availability: OfferAvailability::Available,
        })
        .collect();
    let games = crate::store::remember_live_search_games(&directory, live, now_ms())?;
    Ok(StoreBrowsePage {
        games,
        next_cursor: None,
        provider_statuses: statuses_for(&outcome),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // The crate enables Tokio's sync and time features but not its test macro.
    fn block_on<T>(future: impl Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    #[derive(Default)]
    struct FakeHttp {
        calls: AtomicUsize,
        pauses: Mutex<Vec<Duration>>,
        urls: Mutex<Vec<String>>,
        /// Second list of replies; the last one repeats when exhausted.
        replies: Mutex<Vec<HttpReply>>,
    }

    impl FakeHttp {
        fn with_replies(replies: Vec<HttpReply>) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                pauses: Mutex::new(Vec::new()),
                urls: Mutex::new(Vec::new()),
                replies: Mutex::new(replies),
            })
        }
    }

    impl SearchHttp for Arc<FakeHttp> {
        fn get_json<'a>(
            &'a self,
            url: &'a str,
        ) -> Pin<Box<dyn Future<Output = Result<HttpReply, SearchError>> + Send + 'a>> {
            Box::pin(async move {
                let call = self.calls.fetch_add(1, Ordering::SeqCst);
                self.urls.lock().expect("fake urls").push(url.to_string());
                let replies = self.replies.lock().expect("fake replies");
                Ok(replies.get(call).cloned().unwrap_or_else(|| {
                    HttpReply {
                        status: 200,
                        retry_after_secs: None,
                        body: Some(serde_json::json!({ "items": [] })),
                    }
                }))
            })
        }

        fn pause<'a>(&'a self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
            Box::pin(async move {
                self.pauses.lock().expect("fake pauses").push(duration);
            })
        }
    }

    fn ok(body: serde_json::Value) -> HttpReply {
        HttpReply {
            status: 200,
            retry_after_secs: None,
            body: Some(body),
        }
    }

    fn steam_body() -> serde_json::Value {
        serde_json::json!({ "items": [{
            "id": 1608230,
            "name": "Planet of Lana",
            "price": { "currency": "USD", "final": 499, "initial": 499 }
        }] })
    }

    #[test]
    fn identical_queries_share_one_fetch() {
        block_on(async {
        let http = FakeHttp::with_replies(vec![ok(steam_body())]);
        let service = SearchService::new(http.clone());
        let first = service.resolve("  Hades  ", 24, "US").await;
        let second = service.resolve("hades", 24, "US").await;
        assert_eq!(first.hits.len(), 1);
        assert_eq!(second.hits.len(), 1);
        assert_eq!(first.hits[0].price_minor, Some(499));
        assert_eq!(first.hits[0].currency.as_deref(), Some("USD"));
        // One upstream call for the first query; the cache answers the second.
        assert_eq!(http.calls.load(Ordering::SeqCst), 1);
        assert!(Arc::ptr_eq(&first, &second));
        });
    }

    #[test]
    fn rate_limit_retries_and_honours_retry_after() {
        block_on(async {
        let http = FakeHttp::with_replies(vec![
            HttpReply {
                status: 429,
                retry_after_secs: Some(9),
                body: None,
            },
            ok(steam_body()),
        ]);
        let service = SearchService::new(http.clone());
        let outcome = service.resolve("lana", 24, "US").await;
        assert_eq!(outcome.hits.len(), 1);
        assert_eq!(http.calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            http.pauses.lock().expect("fake pauses").first().copied(),
            Some(Duration::from_secs(5))
        );
        });
    }

    #[test]
    fn repeated_rate_limits_open_the_breaker() {
        block_on(async {
        let throttled = HttpReply {
            status: 429,
            retry_after_secs: None,
            body: None,
        };
        let http = FakeHttp::with_replies(vec![throttled; MAX_ATTEMPTS * 2]);
        let service = SearchService::new(http.clone());
        assert!(service.request("steam", "https://example.invalid").await.is_none());
        let before = http.calls.load(Ordering::SeqCst);
        assert!(service.request("steam", "https://example.invalid").await.is_none());
        assert_eq!(http.calls.load(Ordering::SeqCst), before);
        });
    }

    #[test]
    fn transient_failure_falls_back_to_bundled_games() {
        block_on(async {
        let http = FakeHttp::with_replies(vec![
            HttpReply {
                status: 503,
                retry_after_secs: None,
                body: None,
            };
            MAX_ATTEMPTS
        ]);
        let service = SearchService::new(http.clone());
        let outcome = service.resolve("nothing-matches-this", 24, "US").await;
        assert!(outcome.hits.is_empty());
        assert_eq!(outcome.health, ProviderHealth::Degraded);
        });
    }

    fn nintendo_search_body() -> serde_json::Value {
        serde_json::json!({ "response": { "docs": [
            {
                "title": "The Legend of Zelda: Tears of the Kingdom",
                "nsuid_txt": ["70010000063715"],
                "image_url_h16x9_s": "https://www.nintendo.com/eu/media/h16x9.jpg",
                "image_url_sq_s": "https://www.nintendo.com/eu/media/square.jpg",
                "url": "/en-gb/Games/Zelda-1576884.html",
                "system_names_txt": ["Nintendo Switch"]
            },
            {
                "title": "A game with no digital id",
                "nsuid_txt": [],
                "system_names_txt": ["Nintendo 3DS"],
                "url": "/en-gb/Games/Old.html"
            },
            {
                "title": "A game with a junk id",
                "nsuid_txt": ["not-an-id"],
                "system_names_txt": ["Nintendo Switch"],
                "url": "/en-gb/Games/Junk.html"
            }
        ] } })
    }

    #[test]
    fn nintendo_search_uses_one_discovery_and_one_batched_price_call() {
        block_on(async {
        let http = FakeHttp::with_replies(vec![
            ok(nintendo_search_body()),
            ok(serde_json::json!({ "prices": [{
                "title_id": 70010000063715u64,
                "sales_status": "onsale",
                "regular_price": { "raw_value": "69.99", "currency": "EUR" }
            }] })),
        ]);
        let service = SearchService::for_kind(http.clone(), SearchKind::Nintendo);
        let outcome = service.resolve("zelda", 24, "FR").await;
        assert_eq!(outcome.kind, SearchKind::Nintendo);
        assert_eq!(outcome.health, ProviderHealth::Available);
        assert_eq!(outcome.hits.len(), 1);
        let hit = &outcome.hits[0];
        assert_eq!(hit.provider, StoreProviderId::Nintendo);
        assert_eq!(hit.external_id, "70010000063715");
        assert_eq!(hit.price_minor, Some(6_999));
        assert_eq!(hit.currency.as_deref(), Some("EUR"));
        assert_eq!(hit.landscape_url, "https://www.nintendo.com/eu/media/h16x9.jpg");
        assert_eq!(hit.cover_url, "https://www.nintendo.com/eu/media/square.jpg");
        assert_eq!(hit.offer_url, "https://www.nintendo.com/en-gb/Games/Zelda-1576884.html");
        // Two calls, whatever the number of cards; prices carry the region.
        assert_eq!(http.calls.load(Ordering::SeqCst), 2);
        let urls = http.urls.lock().expect("fake urls");
        assert!(urls[0].contains("fq=type%3AGAME"));
        assert!(urls[1].contains("country=FR"));
        assert!(urls[1].contains("ids=70010000063715"));
        });
    }

    #[test]
    fn nintendo_not_found_keeps_the_card_and_drops_the_price() {
        block_on(async {
        let http = FakeHttp::with_replies(vec![
            ok(nintendo_search_body()),
            ok(serde_json::json!({ "prices": [{
                "title_id": 70010000063715u64,
                "sales_status": "not_found"
            }] })),
        ]);
        let service = SearchService::for_kind(http.clone(), SearchKind::Nintendo);
        let outcome = service.resolve("zelda", 24, "US").await;
        assert_eq!(outcome.hits.len(), 1);
        assert_eq!(outcome.hits[0].price_minor, None);
        assert_eq!(outcome.hits[0].currency, None);
        assert!(http.urls.lock().expect("fake urls")[1].contains("country=US"));
        });
    }

    #[test]
    fn nintendo_price_strings_are_minor_units() {
        assert_eq!(parse_price_minor("69.99"), Some(6_999));
        assert_eq!(parse_price_minor("69.9"), Some(6_990));
        assert_eq!(parse_price_minor("59"), Some(5_900));
        assert_eq!(parse_price_minor("69.999"), None);
        assert_eq!(parse_price_minor(""), None);
    }

    #[test]
    fn at_most_four_upstream_calls_run_at_once() {
        block_on(async {
        struct Slow {
            active: Arc<AtomicUsize>,
            peak: Arc<AtomicUsize>,
        }
        impl SearchHttp for Slow {
            fn get_json<'a>(
                &'a self,
                _url: &'a str,
            ) -> Pin<Box<dyn Future<Output = Result<HttpReply, SearchError>> + Send + 'a>> {
                Box::pin(async {
                    let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                    self.peak.fetch_max(active, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    self.active.fetch_sub(1, Ordering::SeqCst);
                    Ok(ok(serde_json::json!({ "items": [] })))
                })
            }
        }
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let service = Arc::new(SearchService::new(Slow {
            active: active.clone(),
            peak: peak.clone(),
        }));
        let mut tasks = Vec::new();
        for index in 0..8 {
            let service = service.clone();
            tasks.push(tokio::spawn(async move {
                service
                    .request("steam", &format!("https://example.invalid/{index}"))
                    .await
            }));
        }
        for task in tasks {
            assert!(task.await.expect("task").is_some());
        }
        assert!(peak.load(Ordering::SeqCst) <= MAX_CONCURRENT);
        assert!(peak.load(Ordering::SeqCst) > 1);
        });
    }
}
