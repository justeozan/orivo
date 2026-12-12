//! Native Steam QR authentication over Valve's public `IAuthenticationService`.
//!
//! One QR approval in the Steam mobile app yields a client-scoped refresh token
//! (`aud` includes `client` and `web`) alongside an access token. Keeping the
//! wire framing self-contained avoids pulling a protobuf code generator for
//! three short messages, and ensures no credential ever enters a WebView.

use crate::steam_account::SteamAccountError;
use serde::Deserialize;
use std::time::Duration;

const BEGIN_QR_ENDPOINT: &str =
    "https://api.steampowered.com/IAuthenticationService/BeginAuthSessionViaQR/v1";
const POLL_STATUS_ENDPOINT: &str =
    "https://api.steampowered.com/IAuthenticationService/PollAuthSessionStatus/v1";
const GENERATE_ACCESS_TOKEN_ENDPOINT: &str =
    "https://api.steampowered.com/IAuthenticationService/GenerateAccessTokenForApp/v1";
const AUTH_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const AUTH_USER_AGENT: &str = "Valve/Steam HTTP Client 1.0";
/// `k_EAuthTokenPlatformType_SteamClient` so the resulting refresh token works
/// for both owned-library sync and desktop client sessions.
const PLATFORM_TYPE_STEAM_CLIENT: u64 = 1;
/// `k_EOSTypeWin10` (Windows 10/11 client identity).
const OS_TYPE_WINDOWS_10: u64 = 16;
const MIN_POLL_INTERVAL_SECS: u64 = 2;
const MAX_POLL_INTERVAL_SECS: u64 = 10;
const MAX_CHALLENGE_URL_LEN: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamQrSession {
    pub client_id: u64,
    pub request_id: Vec<u8>,
    pub challenge_url: String,
    pub interval_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteamQrPollResult {
    Pending {
        challenge_url: String,
    },
    Approved {
        steam_id: String,
        account_name: String,
        refresh_token: String,
        access_token: String,
    },
    Expired,
}

#[derive(Debug, Deserialize)]
struct SteamJwtClaims {
    #[serde(default)]
    sub: String,
}

pub async fn begin_qr_auth() -> Result<SteamQrSession, SteamAccountError> {
    let client = auth_http_client()?;
    let request_bytes = encode_begin_qr_request("Orivo");
    let (eresult, body) = post_protobuf(&client, BEGIN_QR_ENDPOINT, &request_bytes).await?;
    if eresult != 1 {
        return Err(SteamAccountError::InvalidResponse);
    }
    parse_begin_qr_response(&body)
}

pub async fn poll_qr_auth(
    session: &mut SteamQrSession,
) -> Result<SteamQrPollResult, SteamAccountError> {
    let client = auth_http_client()?;
    let request_bytes = encode_poll_request(session.client_id, &session.request_id);
    let (eresult, body) = post_protobuf(&client, POLL_STATUS_ENDPOINT, &request_bytes).await?;
    // EResult 27 = Expired, 2 = Fail, 42 = NoMatch (session gone on Valve's side).
    if matches!(eresult, 2 | 27 | 42) {
        return Ok(SteamQrPollResult::Expired);
    }
    if eresult != 1 {
        return Err(SteamAccountError::InvalidResponse);
    }
    parse_poll_response(session, &body)
}

/// Mint a fresh Web API `access_token` from a stored client `refresh_token`.
/// Lets a single QR sign-in keep syncing the library without re-prompting.
pub async fn generate_access_token(
    refresh_token: &str,
    steam_id: &str,
) -> Result<String, SteamAccountError> {
    let steam_id_num = steam_id
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or(SteamAccountError::InvalidCredential)?;
    let client = auth_http_client()?;
    let request_bytes = encode_generate_access_token_request(refresh_token, steam_id_num);
    let (eresult, body) =
        post_protobuf(&client, GENERATE_ACCESS_TOKEN_ENDPOINT, &request_bytes).await?;
    if eresult != 1 {
        return Err(SteamAccountError::SessionExpired);
    }
    parse_generate_access_token_response(&body)
}

fn auth_http_client() -> Result<reqwest::Client, SteamAccountError> {
    reqwest::Client::builder()
        .timeout(AUTH_REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(AUTH_USER_AGENT)
        .build()
        .map_err(|_| SteamAccountError::Network)
}

async fn post_protobuf(
    client: &reqwest::Client,
    endpoint: &str,
    payload: &[u8],
) -> Result<(u32, Vec<u8>), SteamAccountError> {
    let encoded = base64_encode(payload);
    let response = client
        .post(endpoint)
        .form(&[("input_protobuf_encoded", encoded)])
        .send()
        .await
        .map_err(|_| SteamAccountError::Network)?;

    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(SteamAccountError::RateLimited);
    }
    if !response.status().is_success() {
        return Err(SteamAccountError::InvalidResponse);
    }

    let eresult = response
        .headers()
        .get("x-eresult")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(1);
    let bytes = response
        .bytes()
        .await
        .map_err(|_| SteamAccountError::InvalidResponse)?;
    Ok((eresult, bytes.to_vec()))
}

fn encode_begin_qr_request(device_name: &str) -> Vec<u8> {
    let mut details = Vec::new();
    pb_write_str(&mut details, 1, device_name);
    pb_write_varint(&mut details, 2, PLATFORM_TYPE_STEAM_CLIENT);
    pb_write_varint(&mut details, 3, OS_TYPE_WINDOWS_10);

    let mut out = Vec::new();
    pb_write_str(&mut out, 1, device_name);
    pb_write_varint(&mut out, 2, PLATFORM_TYPE_STEAM_CLIENT);
    pb_write_bytes(&mut out, 3, &details);
    pb_write_str(&mut out, 4, "Client");
    out
}

fn encode_poll_request(client_id: u64, request_id: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    pb_write_varint(&mut out, 1, client_id);
    pb_write_bytes(&mut out, 2, request_id);
    out
}

fn encode_generate_access_token_request(refresh_token: &str, steam_id: u64) -> Vec<u8> {
    let mut out = Vec::new();
    pb_write_str(&mut out, 1, refresh_token);
    pb_write_fixed64(&mut out, 2, steam_id);
    pb_write_varint(&mut out, 3, 0);
    out
}

fn parse_begin_qr_response(raw: &[u8]) -> Result<SteamQrSession, SteamAccountError> {
    let fields = pb_decode(raw)?;
    let client_id = fields
        .first_varint(1)
        .filter(|id| *id > 0)
        .ok_or(SteamAccountError::InvalidResponse)?;
    let challenge_url = fields
        .first_string(2)
        .filter(|url| is_valid_challenge_url(url))
        .ok_or(SteamAccountError::InvalidResponse)?;
    let request_id = fields
        .first_bytes(3)
        .filter(|bytes| !bytes.is_empty())
        .ok_or(SteamAccountError::InvalidResponse)?
        .to_vec();
    let interval_secs = fields
        .first_fixed32_f32(4)
        .map(|seconds| seconds.round().max(0.0) as u64)
        .unwrap_or(5)
        .clamp(MIN_POLL_INTERVAL_SECS, MAX_POLL_INTERVAL_SECS);
    Ok(SteamQrSession {
        client_id,
        request_id,
        challenge_url,
        interval_secs,
    })
}

fn parse_poll_response(
    session: &mut SteamQrSession,
    raw: &[u8],
) -> Result<SteamQrPollResult, SteamAccountError> {
    let fields = pb_decode(raw)?;
    if let Some(new_client_id) = fields.first_varint(1).filter(|id| *id > 0) {
        session.client_id = new_client_id;
    }
    if let Some(new_url) = fields
        .first_string(2)
        .filter(|url| is_valid_challenge_url(url))
    {
        session.challenge_url = new_url;
    }
    if let Some(refresh_token) = fields.first_string(3).filter(|value| !value.is_empty()) {
        let access_token = fields.first_string(4).unwrap_or_default();
        let account_name = fields.first_string(6).unwrap_or_default();
        let steam_id = steam_id_from_jwt(&refresh_token)
            .or_else(|| steam_id_from_jwt(&access_token))
            .ok_or(SteamAccountError::InvalidResponse)?;
        return Ok(SteamQrPollResult::Approved {
            steam_id,
            account_name,
            refresh_token,
            access_token,
        });
    }
    Ok(SteamQrPollResult::Pending {
        challenge_url: session.challenge_url.clone(),
    })
}

fn parse_generate_access_token_response(raw: &[u8]) -> Result<String, SteamAccountError> {
    let fields = pb_decode(raw)?;
    fields
        .first_string(1)
        .filter(|token| !token.is_empty())
        .ok_or(SteamAccountError::SessionExpired)
}

pub fn is_valid_challenge_url(url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_CHALLENGE_URL_LEN {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    parsed.scheme() == "https" && matches!(parsed.host_str(), Some("s.team" | "steamcommunity.com"))
}

pub fn steam_id_from_jwt(jwt: &str) -> Option<String> {
    let payload = jwt.split('.').nth(1)?;
    let decoded = base64url_decode(payload)?;
    let claims = serde_json::from_slice::<SteamJwtClaims>(&decoded).ok()?;
    let sub = claims.sub.trim();
    if sub.is_empty()
        || !sub.bytes().all(|byte| byte.is_ascii_digit())
        || sub.parse::<u64>().ok().filter(|id| *id > 0).is_none()
    {
        return None;
    }
    Some(sub.to_string())
}

// ---------------------------------------------------------------------------
// Minimal protobuf wire codec (standard varint, length-delimited, fixed32/64)
// ---------------------------------------------------------------------------

enum PbValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed32([u8; 4]),
    #[allow(dead_code)]
    Fixed64([u8; 8]),
}

struct PbFields<'a>(Vec<(u32, PbValue<'a>)>);

impl<'a> PbFields<'a> {
    fn first_varint(&self, field: u32) -> Option<u64> {
        self.0.iter().find_map(|(num, value)| match value {
            PbValue::Varint(v) if *num == field => Some(*v),
            _ => None,
        })
    }

    fn first_bytes(&self, field: u32) -> Option<&'a [u8]> {
        self.0.iter().find_map(|(num, value)| match value {
            PbValue::Bytes(bytes) if *num == field => Some(*bytes),
            _ => None,
        })
    }

    fn first_string(&self, field: u32) -> Option<String> {
        let bytes = self.first_bytes(field)?;
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    }

    fn first_fixed32_f32(&self, field: u32) -> Option<f32> {
        self.0.iter().find_map(|(num, value)| match value {
            PbValue::Fixed32(bytes) if *num == field => Some(f32::from_le_bytes(*bytes)),
            _ => None,
        })
    }
}

fn pb_write_raw_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            out.push(byte | 0x80);
        } else {
            out.push(byte);
            break;
        }
    }
}

fn pb_write_varint(out: &mut Vec<u8>, field: u32, value: u64) {
    pb_write_raw_varint(out, ((field as u64) << 3) | 0);
    pb_write_raw_varint(out, value);
}

fn pb_write_fixed64(out: &mut Vec<u8>, field: u32, value: u64) {
    pb_write_raw_varint(out, ((field as u64) << 3) | 1);
    out.extend_from_slice(&value.to_le_bytes());
}

fn pb_write_bytes(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    pb_write_raw_varint(out, ((field as u64) << 3) | 2);
    pb_write_raw_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn pb_write_str(out: &mut Vec<u8>, field: u32, value: &str) {
    pb_write_bytes(out, field, value.as_bytes());
}

fn pb_read_varint(raw: &[u8], cursor: &mut usize) -> Option<u64> {
    let mut result = 0_u64;
    let mut shift = 0_u32;
    while *cursor < raw.len() && shift < 64 {
        let byte = raw[*cursor];
        *cursor += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        if (byte & 0x80) == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}

fn pb_decode(raw: &[u8]) -> Result<PbFields<'_>, SteamAccountError> {
    let mut fields = Vec::new();
    let mut cursor = 0_usize;
    while cursor < raw.len() {
        let tag = pb_read_varint(raw, &mut cursor).ok_or(SteamAccountError::InvalidResponse)?;
        let field = (tag >> 3) as u32;
        let wire_type = (tag & 0x07) as u8;
        let value = match wire_type {
            0 => PbValue::Varint(
                pb_read_varint(raw, &mut cursor).ok_or(SteamAccountError::InvalidResponse)?,
            ),
            1 => {
                let slice = raw
                    .get(cursor..cursor + 8)
                    .ok_or(SteamAccountError::InvalidResponse)?;
                cursor += 8;
                let mut fixed = [0_u8; 8];
                fixed.copy_from_slice(slice);
                PbValue::Fixed64(fixed)
            }
            2 => {
                let len = pb_read_varint(raw, &mut cursor)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or(SteamAccountError::InvalidResponse)?;
                let end = cursor
                    .checked_add(len)
                    .ok_or(SteamAccountError::InvalidResponse)?;
                let slice = raw
                    .get(cursor..end)
                    .ok_or(SteamAccountError::InvalidResponse)?;
                cursor = end;
                PbValue::Bytes(slice)
            }
            5 => {
                let slice = raw
                    .get(cursor..cursor + 4)
                    .ok_or(SteamAccountError::InvalidResponse)?;
                cursor += 4;
                let mut fixed = [0_u8; 4];
                fixed.copy_from_slice(slice);
                PbValue::Fixed32(fixed)
            }
            _ => return Err(SteamAccountError::InvalidResponse),
        };
        fields.push((field, value));
    }
    Ok(PbFields(fields))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf = 0_u32;
    let mut bits = 0_u32;
    for byte in input.bytes() {
        if byte == b'=' {
            break;
        }
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pb_write_fixed32_f32(out: &mut Vec<u8>, field: u32, value: f32) {
        pb_write_raw_varint(out, ((field as u64) << 3) | 5);
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn fake_jwt(sub: &str) -> String {
        let header = base64_encode(br#"{"alg":"EdDSA"}"#).replace('=', "");
        let body = base64_encode(format!(r#"{{"sub":"{sub}","aud":["client","web"]}}"#).as_bytes())
            .replace('+', "-")
            .replace('/', "_")
            .replace('=', "");
        format!("{header}.{body}.sig")
    }

    #[test]
    fn decodes_begin_qr_response_and_clamps_interval() {
        let mut raw = Vec::new();
        pb_write_varint(&mut raw, 1, 9_413_575_111_121_840_937);
        pb_write_str(&mut raw, 2, "https://s.team/q/1/9413575111121840937");
        pb_write_bytes(&mut raw, 3, &[1, 2, 3, 4, 5, 6, 7, 8]);
        pb_write_fixed32_f32(&mut raw, 4, 5.0);

        let session = parse_begin_qr_response(&raw).expect("valid QR response");
        assert_eq!(session.client_id, 9_413_575_111_121_840_937);
        assert_eq!(session.challenge_url, "https://s.team/q/1/9413575111121840937");
        assert_eq!(session.request_id, vec![1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(session.interval_secs, 5);
    }

    #[test]
    fn rejects_untrusted_challenge_url_hosts() {
        assert!(is_valid_challenge_url("https://s.team/q/1/12345"));
        assert!(!is_valid_challenge_url("http://s.team/q/1/12345"));
        assert!(!is_valid_challenge_url("https://evil.example/q/1/12345"));
    }

    #[test]
    fn poll_response_rotates_challenge_and_extracts_approved_session() {
        let mut session = SteamQrSession {
            client_id: 100,
            request_id: vec![9, 9],
            challenge_url: "https://s.team/q/1/100".into(),
            interval_secs: 5,
        };

        let mut rotated = Vec::new();
        pb_write_varint(&mut rotated, 1, 200);
        pb_write_str(&mut rotated, 2, "https://s.team/q/1/200");
        assert_eq!(
            parse_poll_response(&mut session, &rotated).unwrap(),
            SteamQrPollResult::Pending {
                challenge_url: "https://s.team/q/1/200".into(),
            }
        );
        assert_eq!(session.client_id, 200);

        let refresh = fake_jwt("76561199620100869");
        let access = fake_jwt("76561199620100869");
        let mut approved = Vec::new();
        pb_write_str(&mut approved, 3, &refresh);
        pb_write_str(&mut approved, 4, &access);
        pb_write_str(&mut approved, 6, "sizo_ho");

        assert_eq!(
            parse_poll_response(&mut session, &approved).unwrap(),
            SteamQrPollResult::Approved {
                steam_id: "76561199620100869".into(),
                account_name: "sizo_ho".into(),
                refresh_token: refresh,
                access_token: access,
            }
        );
    }

    #[test]
    fn extracts_steam_id_from_jwt_sub_and_rejects_malformed() {
        assert_eq!(
            steam_id_from_jwt(&fake_jwt("76561198000000001")).as_deref(),
            Some("76561198000000001")
        );
        assert_eq!(steam_id_from_jwt(&fake_jwt("not-a-number")), None);
        assert_eq!(steam_id_from_jwt("invalid"), None);
    }
}
