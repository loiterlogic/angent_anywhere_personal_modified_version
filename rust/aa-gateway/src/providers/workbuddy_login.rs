//! WorkBuddy (CN + global) web login.
//!
//! Mirrors the `dsh-connect-workbuddy` plugin's `src/oauth.ts` flow:
//! 1. `POST {base}/v2/plugin/auth/state?platform=workbuddy` → `{state, authUrl}`
//! 2. browser opens `authUrl` (falls back to `{base}/login?platform=workbuddy&state=…`)
//! 3. poll `GET {base}/v2/plugin/auth/token?state=…` until `code == 0`
//! 4. `GET {base}/v2/plugin/account` (Bearer) for uid / nickname / uin
//!
//! The CN base is `https://www.codebuddy.cn` (the host the plugin uses for
//! OAuth); the global base is `https://www.workbuddy.ai`.

use std::time::Duration;

use serde_json::{json, Value};

use super::common::jwt_exp_ms;
use super::common::now_ms;

const CN_OAUTH_BASE: &str = "https://www.codebuddy.cn";
const GLOBAL_OAUTH_BASE: &str = "https://www.workbuddy.ai";
const AUTH_STATE_PATH: &str = "/v2/plugin/auth/state";
const AUTH_TOKEN_PATH: &str = "/v2/plugin/auth/token";
const ACCOUNT_PATH: &str = "/v2/plugin/account";
const POLL_INTERVAL: Duration = Duration::from_millis(1500);
const POLL_TIMEOUT: Duration = Duration::from_secs(600);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// OAuth base host for a channel id (`workbuddy` → CN, `workbuddy-global` → global).
pub fn oauth_base(channel: &str) -> Option<&'static str> {
    match channel {
        "workbuddy" => Some(CN_OAUTH_BASE),
        "workbuddy-global" => Some(GLOBAL_OAUTH_BASE),
        _ => None,
    }
}

fn login_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|e| format!("workbuddy login client: {e}"))
}

/// Start a login: request a state from upstream and return the URL the user
/// opens in the browser plus a task that resolves to the credential blob.
///
/// The returned credential has the same flat shape the gateway stores for
/// WorkBuddy accounts (`accessToken`, `refreshToken`, `expiresAt` in ms,
/// `domain`, `uid`, `nickname`, optional `uin`).
pub async fn start_web_login(
    channel: &str,
) -> Result<(tokio::task::JoinHandle<Result<Value, String>>, String), String> {
    let base = oauth_base(channel).ok_or_else(|| format!("该渠道不支持网页登录：{channel}"))?;
    let client = login_client()?;
    let response = client
        .post(format!("{base}{AUTH_STATE_PATH}?platform=workbuddy"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body("{}")
        .send()
        .await
        .map_err(|e| format!("请求登录状态失败：{e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "登录状态接口 HTTP {status}：{}",
            text.chars().take(200).collect::<String>()
        ));
    }
    let document: Value =
        serde_json::from_str(&text).map_err(|e| format!("登录状态响应解析失败：{e}"))?;
    if document.get("code").and_then(Value::as_i64) != Some(0) {
        return Err(format!(
            "登录状态接口返回错误：{}",
            document
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("未知错误")
        ));
    }
    let data = document.get("data").cloned().unwrap_or(Value::Null);
    let state = first_string(&data, &["state", "State"]);
    if state.is_empty() {
        return Err("登录状态接口没有返回 state".into());
    }
    let auth_url = first_string(&data, &["authUrl", "auth_url", "url", "Url"]);
    let auth_url = if auth_url.is_empty() {
        format!("{base}/login?platform=workbuddy&state={state}")
    } else {
        auth_url
    };
    let base_owned = base.to_string();
    let handle = tokio::spawn(async move { poll_login(&client, &base_owned, &state).await });
    Ok((handle, auth_url))
}

/// Poll the token endpoint until the user finishes logging in in the browser.
async fn poll_login(client: &reqwest::Client, base: &str, state: &str) -> Result<Value, String> {
    let deadline = now_ms() + POLL_TIMEOUT.as_millis() as i64;
    loop {
        let response = client
            .get(format!("{base}{AUTH_TOKEN_PATH}?state={state}"))
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| format!("轮询登录结果失败：{e}"))?;
        let text = response.text().await.unwrap_or_default();
        if let Ok(document) = serde_json::from_str::<Value>(&text) {
            // 11217 is the "still waiting for the browser" code; any other
            // non-zero code from the envelope would be a hard failure.
            let code = document.get("code").and_then(Value::as_i64).unwrap_or(-1);
            if code == 0 {
                return finish_login(client, base, &document).await;
            }
            if code != 11217 {
                let message = document
                    .get("msg")
                    .and_then(Value::as_str)
                    .unwrap_or("未知错误");
                if !message.is_empty() {
                    return Err(format!("登录失败：{message}"));
                }
            }
        }
        if now_ms() >= deadline {
            return Err("登录超时，请重新发起网页登录".into());
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Pull the token out of the poll response and enrich it with the profile.
async fn finish_login(
    client: &reqwest::Client,
    base: &str,
    document: &Value,
) -> Result<Value, String> {
    let data = document.get("data").cloned().unwrap_or(Value::Null);
    let access_token = first_string(&data, &["accessToken", "access_token", "AccessToken"]);
    if access_token.is_empty() {
        return Err("登录响应缺少 accessToken".into());
    }
    let refresh_token = first_string(&data, &["refreshToken", "refresh_token", "RefreshToken"]);
    let domain = first_string(&data, &["domain", "Domain"]);
    let expires_at_ms = token_expiry_ms(&data, &access_token);

    let mut profile = Value::Null;
    for path in [ACCOUNT_PATH, "/v2/plugin/login/account"] {
        let Ok(response) = client
            .get(format!("{base}{path}"))
            .header("Authorization", format!("Bearer {access_token}"))
            .header("Accept", "application/json")
            .header("X-Domain", domain.clone())
            .send()
            .await
        else {
            continue;
        };
        let Ok(text) = response.text().await else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if value.get("code").and_then(Value::as_i64) != Some(0) {
            continue;
        }
        let candidate = value.get("data").cloned().unwrap_or(Value::Null);
        if !first_string(&candidate, &["uid", "Uid", "userId", "UserID"]).is_empty() {
            profile = candidate;
            break;
        }
    }
    let jwt = jwt_claims(&access_token);
    let uid = {
        let from_profile = first_string(&profile, &["uid", "Uid", "userId", "UserID"]);
        if from_profile.is_empty() {
            first_string(&jwt, &["sub", "Sub"])
        } else {
            from_profile
        }
    };
    if uid.is_empty() {
        return Err("无法识别账号：登录响应里没有账号资料，令牌里也没有 uid".into());
    }
    let nickname = {
        let from_profile = first_string(&profile, &["nickname", "NickName", "ScreenName"]);
        if !from_profile.is_empty() {
            from_profile
        } else {
            let n = first_string(&jwt, &["nickname", "NickName"]);
            if n.is_empty() {
                first_string(&jwt, &["preferred_username", "preferredUsername"])
            } else {
                n
            }
        }
    };
    let uin = {
        let from_profile = first_string(&profile, &["uin", "Uin"]);
        if from_profile.is_empty() {
            first_string(&jwt, &["uin"])
        } else {
            from_profile
        }
    };
    let domain = if domain.is_empty() {
        if base.contains("workbuddy.ai") {
            "www.workbuddy.ai".to_string()
        } else {
            "www.codebuddy.cn".to_string()
        }
    } else {
        domain
    };
    let mut credential = json!({
        "accessToken": access_token,
        "refreshToken": refresh_token,
        "expiresAt": expires_at_ms,
        "domain": domain,
        "uid": uid,
    });
    if !nickname.is_empty() {
        credential["nickname"] = Value::String(nickname);
    }
    if !uin.is_empty() {
        credential["uin"] = Value::String(uin);
    }
    Ok(credential)
}

fn token_expiry_ms(data: &Value, access_token: &str) -> i64 {
    if let Some(expires_at) = data.get("expiresAt").and_then(Value::as_f64) {
        if expires_at > 0.0 {
            return if expires_at > 1e12 {
                expires_at as i64
            } else {
                (expires_at * 1000.0) as i64
            };
        }
    }
    if let Some(expires_in) = data.get("expiresIn").and_then(Value::as_f64) {
        if expires_in > 0.0 {
            return now_ms() + (expires_in * 1000.0) as i64;
        }
    }
    jwt_exp_ms(access_token).unwrap_or(0)
}

fn first_string(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        match value.get(*key) {
            Some(Value::String(text)) if !text.trim().is_empty() => return text.trim().to_string(),
            Some(Value::Number(number)) => return number.to_string(),
            _ => {}
        }
    }
    String::new()
}

/// Best-effort JWT payload decode (used for uid/nickname fallback).
fn jwt_claims(token: &str) -> Value {
    use base64::Engine;
    let Some(payload) = token.split('.').nth(1) else {
        return Value::Null;
    };
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload));
    decoded
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    #[test]
    fn oauth_bases_match_channels() {
        assert_eq!(oauth_base("workbuddy"), Some(CN_OAUTH_BASE));
        assert_eq!(oauth_base("workbuddy-global"), Some(GLOBAL_OAUTH_BASE));
        assert_eq!(oauth_base("raccoon"), None);
    }

    #[test]
    fn falls_back_to_jwt_identity() {
        // header.payload.signature — payload carries sub / preferred_username.
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"sub":"u-1","preferred_username":"tester"}"#);
        let token = format!("h.{payload}.s");
        let claims = jwt_claims(&token);
        assert_eq!(first_string(&claims, &["sub"]), "u-1");
        assert_eq!(first_string(&claims, &["preferred_username"]), "tester");
    }

    #[test]
    fn expiry_prefers_explicit_then_ttl() {
        let token = "h.eyJleHAiOjQxMDI0NDQ4MDB9.s";
        assert_eq!(
            token_expiry_ms(&json!({"expiresAt": 1800422958i64}), token),
            1800422958000
        );
        let ttl = token_expiry_ms(&json!({"expiresIn": 60}), token);
        assert!(ttl > now_ms());
    }
}
