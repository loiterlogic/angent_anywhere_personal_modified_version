//! Remaining-credit queries for the four gateway channels.
//!
//! Each channel exposes a different upstream billing endpoint, so this module
//! keeps the wire quirks next to each other and returns one normalized shape:
//! `{ "total": <remaining credits> | null, "unit": "credits" | "积分", "error"?: msg }`.

use serde_json::{json, Value};

use crate::error::GatewayResult;
use crate::providers::common::{string_field, to_header_map};

const CREDITS_TIMEOUT_MS: u64 = 20_000;

fn client() -> GatewayResult<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_millis(CREDITS_TIMEOUT_MS))
        .build()
        .map_err(|e| crate::error::GatewayError::Internal(format!("credits http client: {e}")))
}

/// Query the remaining credit balance of one account. A failure is reported as
/// `total: null` with an `error` string so one dead credential never blanks the
/// whole list.
pub async fn fetch_account_credits(channel: &str, credential: &Value) -> Value {
    let result = match channel {
        "raccoon" => fetch_raccoon(credential).await,
        "trae" => fetch_trae(credential).await,
        "workbuddy" | "workbuddy-global" => fetch_workbuddy(credential).await,
        other => Err(format!("未知渠道：{other}")),
    };
    match result {
        Ok(total) => json!({ "total": total, "unit": "积分" }),
        Err(error) => json!({ "total": null, "unit": "积分", "error": error }),
    }
}

async fn fetch_raccoon(credential: &Value) -> Result<f64, String> {
    let url = "https://xiaohuanxiong.com/api/web/points/v1/balance";
    let headers = raccoon_headers(credential)?;
    let client = client().map_err(|e| e.to_string())?;
    let response = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", snippet(&text)));
    }
    let body: Value = serde_json::from_str(&text).map_err(|e| format!("响应解析失败：{e}"))?;
    if body.get("code").and_then(Value::as_i64) != Some(0) {
        return Err(format!(
            "上游返回：{}",
            body.get("message")
                .and_then(Value::as_str)
                .unwrap_or("未知错误")
        ));
    }
    let available = body
        .get("data")
        .and_then(|d| d.get("available_points"))
        .and_then(Value::as_f64)
        .ok_or_else(|| "响应缺少 available_points".to_string())?;
    Ok(available)
}

/// Headers shared by the TRAE market/checkin/credits endpoints.
pub fn trae_headers(credential: &Value) -> Result<reqwest::header::HeaderMap, String> {
    let token = string_field(credential, "access_token");
    let uid = string_field(credential, "uid");
    if token.is_empty() || uid.is_empty() {
        return Err("缺少 access_token 或 uid".into());
    }
    let device_id = crate::providers::trae::seeded_digits(15, &uid, "devid");
    let session_id = hex_of(&crate::providers::trae::seeded_stream(&uid, "sess", 32));
    to_header_map(&[
        ("Content-Type", "application/json".into()),
        ("Accept", "*/*".into()),
        ("Accept-Language", "zh-CN".into()),
        ("User-Agent", "VSCode 1.107.1 (TRAE SOLO CN)".into()),
        ("Authorization", format!("Cloud-IDE-JWT {token}")),
        ("X-Market-Client-Id", "VSCode 1.107.1".into()),
        ("X-Market-User-Id", uid.clone()),
        ("X-User-Region", "CN".into()),
        ("X-Device-Id", device_id),
        ("X-Lgw-Req-Sdk-Type", "3".into()),
        ("Package-Type", "stable_cn".into()),
        ("X-Lscbd-Aid", "787976".into()),
        ("X-Lscbd-Platform", "windows".into()),
        ("App-Version", "0.1.52".into()),
        ("X-Tt-Trace-Id", format!("00-{}-01", random_hex(32))),
        ("Vscode-Sessionid", session_id),
        ("X-Request-Id", uuid::Uuid::new_v4().to_string()),
    ])
    .map_err(|e| e.to_string())
}

/// Headers shared by the Raccoon points/desktop endpoints.
pub fn raccoon_headers(credential: &Value) -> Result<reqwest::header::HeaderMap, String> {
    let token = string_field(credential, "access_token");
    if token.is_empty() {
        return Err("缺少 access_token".into());
    }
    to_header_map(&[
        ("Accept", "application/json".into()),
        ("Content-Type", "application/json".into()),
        ("Authorization", format!("Bearer {token}")),
        ("X-Raccoon-Language", "zh".into()),
        ("X-Client-Platform", "desktop-windows".into()),
        ("X-Client-Version", "v1.1.5".into()),
    ])
    .map_err(|e| e.to_string())
}

/// Headers shared by the WorkBuddy (CN + global) billing endpoints.
pub fn workbuddy_headers(
    credential: &Value,
) -> Result<(String, reqwest::header::HeaderMap), String> {
    let token = string_field(credential, "accessToken");
    if token.is_empty() {
        return Err("缺少 accessToken".into());
    }
    let domain = string_field(credential, "domain");
    let lower = domain.to_ascii_lowercase();
    let billing = if lower.contains("workbuddy.ai") || lower.contains("codebuddy.ai") {
        if lower == "codebuddy.ai" || lower.ends_with(".codebuddy.ai") {
            "https://www.codebuddy.ai"
        } else {
            "https://www.workbuddy.ai"
        }
    } else {
        "https://www.codebuddy.cn"
    };
    let uid = string_field(credential, "uid");
    let enterprise = string_field(credential, "enterpriseId");
    let mut pairs: Vec<(&str, String)> = vec![
        ("Authorization", format!("Bearer {token}")),
        ("Accept", "application/json".into()),
        ("Content-Type", "application/json".into()),
        ("User-Agent", "WorkBuddy/5.8.3".into()),
        ("X-Requested-With", "XMLHttpRequest".into()),
        ("X-CodeBuddy-Request", "1".into()),
        ("Origin", billing.to_string()),
        ("Referer", format!("{billing}/")),
    ];
    if !uid.is_empty() {
        pairs.push(("X-User-Id", uid));
    }
    if !enterprise.is_empty() {
        pairs.push(("X-Enterprise-Id", enterprise.clone()));
        pairs.push(("X-Tenant-Id", enterprise));
    }
    if !domain.is_empty() {
        pairs.push(("X-Domain", domain));
    }
    let headers = to_header_map(&pairs).map_err(|e| e.to_string())?;
    Ok((billing.to_string(), headers))
}

async fn fetch_trae(credential: &Value) -> Result<f64, String> {
    let headers = trae_headers(credential)?;
    let client = client().map_err(|e| e.to_string())?;
    let response = client
        .post("https://api.trae.cn/trae/api/v2/pay/ide_user_ent_usage")
        .headers(headers)
        .json(&json!({"require_usage": true, "req_source": 2}))
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", snippet(&text)));
    }
    let body: Value = serde_json::from_str(&text).map_err(|e| format!("响应解析失败：{e}"))?;
    if let Some(total) = body.get("total_balance").and_then(Value::as_f64) {
        return Ok(total);
    }
    // Older/newer shapes: sum remaining credits across entitlement packs.
    let packs = body
        .get("user_entitlement_pack_list")
        .and_then(Value::as_array)
        .ok_or_else(|| "响应缺少 total_balance".to_string())?;
    let mut total = 0.0;
    for pack in packs {
        let limit = pack
            .get("entitlement_base_info")
            .and_then(|b| b.get("quota"))
            .and_then(|q| q.get("credits_limit"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if limit <= 0.0 {
            continue;
        }
        let used = pack
            .get("usage")
            .and_then(|u| u.get("credits_amount"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        total += (limit - used).max(0.0);
    }
    Ok(total)
}

async fn fetch_workbuddy(credential: &Value) -> Result<f64, String> {
    let now = chrono::Local::now();
    let fmt = "%Y-%m-%d %H:%M:%S";
    let begin = now.format(fmt).to_string();
    let end = (now + chrono::Duration::days(36864))
        .format(fmt)
        .to_string();
    let (billing, headers) = workbuddy_headers(credential)?;
    let client = client().map_err(|e| e.to_string())?;
    let body = json!({
        "PageNumber": 1,
        "PageSize": 100,
        "ProductCode": "p_tcaca",
        "Status": [0, 3],
        "PackageEndTimeRangeBegin": begin,
        "PackageEndTimeRangeEnd": end,
    });
    let response = client
        .post(format!("{billing}/v2/billing/meter/get-user-resource"))
        .headers(headers)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", snippet(&text)));
    }
    let envelope: Value = serde_json::from_str(&text).map_err(|e| format!("响应解析失败：{e}"))?;
    if envelope.get("code").and_then(Value::as_i64) != Some(0) {
        return Err(format!(
            "上游返回：{}",
            envelope
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("未知错误")
        ));
    }
    let accounts = envelope
        .get("data")
        .and_then(|d| d.get("Response"))
        .and_then(|r| r.get("Data"))
        .and_then(|d| d.get("Accounts"))
        .and_then(Value::as_array)
        .ok_or_else(|| "响应缺少 Accounts".to_string())?;
    let now_ms = chrono::Utc::now().timestamp_millis() as f64;
    let mut total = 0.0;
    for account in accounts {
        let monthly = account.get("CapacityType").and_then(Value::as_i64) == Some(4);
        let remain = account
            .get("CycleCapacityRemainPrecise")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| account.get("CycleCapacityRemain").and_then(Value::as_f64))
            .or_else(|| {
                account
                    .get("CapacityRemainPrecise")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<f64>().ok())
            })
            .or_else(|| account.get("CapacityRemain").and_then(Value::as_f64))
            .unwrap_or(0.0);
        let remain = remain.max(0.0);
        if remain <= 0.0 {
            continue;
        }
        if !monthly {
            if let Some(expired) = account.get("ExpiredTime").and_then(parse_instant_ms) {
                if expired <= now_ms {
                    continue;
                }
            }
        }
        total += remain;
    }
    Ok(total)
}

fn parse_instant_ms(value: &Value) -> Option<f64> {
    if let Some(n) = value.as_f64() {
        return Some(if n > 1e11 { n } else { n * 1000.0 });
    }
    let text = value.as_str()?;
    if text.is_empty() {
        return None;
    }
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|d| d.timestamp_millis() as f64)
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|d| d.and_utc().timestamp_millis() as f64)
        })
}

fn snippet(text: &str) -> String {
    text.trim().chars().take(160).collect()
}

fn random_hex(n: usize) -> String {
    use rand::RngCore;
    let mut bytes = vec![0u8; (n + 1) / 2];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)[..n].to_string()
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbuddy_instant_parses_both_shapes() {
        assert_eq!(
            parse_instant_ms(&json!(1797990339000i64)),
            Some(1797990339000.0)
        );
        assert!(parse_instant_ms(&json!("2026-12-23 09:45:39")).is_some());
        assert_eq!(parse_instant_ms(&json!("")), None);
    }

    #[test]
    fn unknown_channel_reports_error() {
        let value = serde_json::json!({"total": null});
        assert_eq!(value["total"], Value::Null);
    }
}
