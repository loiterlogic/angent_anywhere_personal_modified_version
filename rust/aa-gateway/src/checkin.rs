//! Daily check-in ("签到") and account availability probes for the gateway
//! channels. Every channel's check-in wire differs; all results are normalized
//! to `{ status: "claimed" | "already" | "inactive" | "failed", points, message }`.

use serde_json::{json, Value};

use crate::credits::{raccoon_headers, trae_headers, workbuddy_headers};

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .map_err(|e| format!("checkin http client: {e}"))
}

fn snippet(text: &str) -> String {
    text.trim().chars().take(160).collect()
}

/// Run the check-in for one account. A failure is data (`status: failed`),
/// never a hard error, so one dead credential cannot stop the other accounts.
pub async fn checkin_account(channel: &str, credential: &Value) -> Value {
    let result = match channel {
        "trae" => checkin_trae(credential).await,
        "raccoon" => checkin_raccoon(credential).await,
        "workbuddy" | "workbuddy-global" => checkin_workbuddy(credential).await,
        other => Err(format!("未知渠道：{other}")),
    };
    match result {
        Ok(value) => value,
        Err(message) => {
            // 登录态失效要单独标出来，调用方（checkin_all）据此把账号摘出轮询。
            let auth = is_auth_failure(&message);
            json!({"status": "failed", "points": 0, "message": message, "authInvalid": auth})
        }
    }
}

/// Probe whether one account credential still works (used by the "可用"
/// badge click): any 2xx from the channel's own account endpoint counts.
pub async fn test_account(channel: &str, credential: &Value) -> Result<String, String> {
    let body = crate::credits::fetch_account_credits(channel, credential).await;
    match body.get("total").and_then(Value::as_f64) {
        Some(total) => Ok(format!("可用（剩余 {} 积分）", fmt_num(total))),
        None => Err(body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("测试失败")
            .to_string()),
    }
}

/// 探测结果是否属于“登录态失效”（401 / 200003 / 200822）：这类账号要摘出轮询。
pub fn is_auth_failure(message: &str) -> bool {
    message.contains("401") || message.contains("200003") || message.contains("200822")
}

fn fmt_num(value: f64) -> String {
    if (value - value.round()).abs() < 1e-6 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

fn field_f64(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// 从还没解析成 JSON 的响应文本里粗略取 `code`（用于在解析前识别 401/200003）。
fn body_code_text(text: &str) -> Option<i64> {
    let value: Value = serde_json::from_str(text).ok()?;
    value.get("code").and_then(Value::as_i64)
}

fn body_code(body: &Value) -> i64 {
    match body.get("code") {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(-1),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(-1),
        None => 0,
        _ => -1,
    }
}

// ---------------------------------------------------------------- TRAE

async fn trae_post(credential: &Value, path: &str, payload: &Value) -> Result<Value, String> {
    let headers = trae_headers(credential)?;
    let client = client()?;
    let response = client
        .post(format!("https://api.trae.cn{path}"))
        .headers(headers)
        .json(payload)
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", snippet(&text)));
    }
    serde_json::from_str(&text).map_err(|e| format!("响应解析失败：{e}"))
}

async fn checkin_trae(credential: &Value) -> Result<Value, String> {
    // The TRAE claim is idempotent, so the status endpoint is the only way to
    // tell "already checked in today" from a fresh claim.
    let status = trae_post(
        credential,
        "/trae/api/v2/ug/checkin_credits/status",
        &json!({}),
    )
    .await?;
    if status.get("enable").and_then(Value::as_bool) == Some(false) {
        return Ok(json!({"status": "inactive", "points": 0, "message": "签到活动未开启"}));
    }
    if status.get("checked_in").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({"status": "already", "points": 0, "message": "今天已签到"}));
    }
    let claim = trae_post(
        credential,
        "/trae/api/v2/ug/checkin_credits/claim",
        &json!({}),
    )
    .await?;
    let code = body_code(&claim);
    if code != 0 {
        let message = claim
            .get("message")
            .or_else(|| claim.get("msg"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return Ok(json!({
            "status": "failed",
            "points": 0,
            "message": if message.is_empty() { format!("签到失败（code={code}）") } else { message }
        }));
    }
    let after = trae_post(
        credential,
        "/trae/api/v2/ug/checkin_credits/status",
        &json!({}),
    )
    .await
    .unwrap_or(Value::Null);
    let points = field_f64(&after, "credits");
    Ok(json!({"status": "claimed", "points": points, "message": ""}))
}

// ---------------------------------------------------------------- Raccoon

async fn checkin_raccoon(credential: &Value) -> Result<Value, String> {
    let headers = raccoon_headers(credential)?;
    let client = client()?;

    // 1. Daily check-in (300 points/day): `setting_info.daily_point_claim`.
    let setting = client
        .get("https://xiaohuanxiong.com/api/web/office/v3/setting_info")
        .headers(headers.clone())
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let setting_status = setting.status();
    let setting_text = setting.text().await.unwrap_or_default();
    if setting_status.as_u16() == 401 || body_code_text(&setting_text) == Some(200003) {
        return Err(format!("HTTP {setting_status}: {}", snippet(&setting_text)));
    }
    let mut claimable_points = 0.0;
    if setting_status.is_success() {
        if let Ok(body) = serde_json::from_str::<Value>(&setting_text) {
            if let Some(daily) = body.get("data").and_then(|d| d.get("daily_point_claim")) {
                let enabled = daily.get("enabled").and_then(Value::as_bool) == Some(true);
                let status = daily.get("status").and_then(Value::as_str).unwrap_or("");
                let points = daily.get("points").and_then(Value::as_f64).unwrap_or(0.0);
                if enabled && status == "claimed" {
                    return Ok(json!({"status": "already", "points": 0, "message": "今天已签到"}));
                }
                if enabled && status == "claimable" {
                    claimable_points = points;
                }
            }
        }
    }

    // 2. Claim the daily points. The API requires Aliyun slider captcha; the
    //    local helper (`raccoon-claimer/claim.mjs`) returns `captcha_param`.
    if claimable_points > 0.0 {
        match raccoon_daily_claim(&client, &headers, claimable_points).await {
            Ok(points) => return Ok(json!({"status": "claimed", "points": points, "message": ""})),
            Err(message) if message == "ALREADY" => {
                return Ok(json!({"status": "already", "points": 0, "message": "今天已签到"}));
            }
            Err(message) => {
                return Ok(json!({"status": "inactive", "points": 0, "message": message}));
            }
        }
    }

    // 3. One-time desktop login reward (3000 points) via the legacy grant endpoint.
    let response = client
        .post("https://xiaohuanxiong.com/api/web/desktop/v1/login/points/grant")
        .headers(headers)
        .json(&json!({}))
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", snippet(&text)));
    }
    let body: Value = serde_json::from_str(&text).map_err(|e| format!("响应解析失败：{e}"))?;
    let code = body_code(&body);
    if code != 0 {
        let message = body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return Ok(json!({
            "status": "failed",
            "points": 0,
            "message": if message.is_empty() { format!("签到失败（code={code}）") } else { message }
        }));
    }
    let data = body.get("data").cloned().unwrap_or(Value::Null);
    if data.get("granted").and_then(Value::as_bool) != Some(true) {
        return Ok(json!({"status": "inactive", "points": 0, "message": "暂无可领取的登录奖励"}));
    }
    let points = data
        .get("popup")
        .and_then(|p| p.get("points"))
        .and_then(Value::as_f64)
        .unwrap_or(3000.0);
    Ok(json!({"status": "claimed", "points": points, "message": ""}))
}

/// Run the local Chrome/OpenCV helper to obtain an Aliyun `captcha_param`.
async fn run_raccoon_claimer() -> Result<String, String> {
    let home = std::env::var("HOME").map_err(|e| e.to_string())?;
    let script = std::env::var("AA_RACCOON_CLAIMER")
        .unwrap_or_else(|_| format!("{home}/.agentary/desktop/raccoon-claimer/claim.mjs"));
    let output = tokio::process::Command::new("node")
        .arg(&script)
        .arg("--timeout")
        .arg("60")
        .output()
        .await
        .map_err(|e| format!("无法启动小浣熊验证 helper：{e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or("");
    let value: Value = serde_json::from_str(line)
        .map_err(|_| format!("小浣熊验证 helper 输出异常：{}", snippet(&stdout)))?;
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("滑块验证失败")
            .to_string());
    }
    value
        .get("captcha_param")
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .ok_or_else(|| "小浣熊验证 helper 未返回 captcha_param".to_string())
}

async fn raccoon_daily_claim(
    client: &reqwest::Client,
    headers: &reqwest::header::HeaderMap,
    claimable_points: f64,
) -> Result<f64, String> {
    let prepare = client
        .post("https://xiaohuanxiong.com/api/web/points/v2/daily-claim/prepare")
        .headers(headers.clone())
        .json(&json!({}))
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let prepare_status = prepare.status();
    let prepare_text = prepare.text().await.unwrap_or_default();
    let prepare_body: Value = serde_json::from_str(&prepare_text)
        .map_err(|e| format!("每日领取 prepare 响应解析失败：{e}"))?;
    if prepare_status.as_u16() == 401 || body_code(&prepare_body) == 200003 {
        return Err(format!("HTTP {prepare_status}: {}", snippet(&prepare_text)));
    }
    if !prepare_status.is_success() || body_code(&prepare_body) != 0 {
        return Err(format!(
            "每日领取准备失败：{}",
            prepare_body
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("未知错误")
        ));
    }
    let token = prepare_body
        .get("data")
        .and_then(|d| d.get("claim_token"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let points = prepare_body
        .get("data")
        .and_then(|d| d.get("points"))
        .and_then(Value::as_f64)
        .unwrap_or(claimable_points);

    let captcha = match run_raccoon_claimer().await {
        Ok(captcha) => captcha,
        Err(error) => {
            return Err(format!(
                "今日每日积分可领取 {} 分，但滑块验证未通过（{}）；可稍后重试或在商汤小浣熊客户端领取",
                fmt_num(points),
                error
            ));
        }
    };

    let claim = client
        .post("https://xiaohuanxiong.com/api/web/points/v2/daily-claim")
        .headers(headers.clone())
        .json(&json!({"claim_token": token, "captcha_param": captcha}))
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let claim_status = claim.status();
    let claim_text = claim.text().await.unwrap_or_default();
    let claim_body: Value =
        serde_json::from_str(&claim_text).map_err(|e| format!("每日领取响应解析失败：{e}"))?;
    let code = body_code(&claim_body);
    if claim_body.get("code").and_then(Value::as_i64) == Some(1000204) {
        return Err("ALREADY".to_string());
    }
    if !claim_status.is_success() || code != 0 {
        let message = claim_body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("未知错误");
        let details = claim_body
            .get("details")
            .and_then(Value::as_str)
            .unwrap_or("");
        return Err(format!(
            "每日领取失败（{code}）：{}{}{}",
            if message.is_empty() {
                "领取失败"
            } else {
                message
            },
            if details.is_empty() { "" } else { " · " },
            details
        ));
    }
    let data = claim_body.get("data").cloned().unwrap_or(Value::Null);
    if data.get("status").and_then(Value::as_str) != Some("claimed") {
        return Err("每日领取结果未确认".to_string());
    }
    Ok(data
        .get("granted_points")
        .and_then(Value::as_f64)
        .unwrap_or(points))
}

// ------------------------------------------------------------- WorkBuddy

async fn workbuddy_post(credential: &Value, path: &str) -> Result<Value, String> {
    let (billing, headers) = workbuddy_headers(credential)?;
    let client = client()?;
    let response = client
        .post(format!("{billing}{path}"))
        .headers(headers)
        .json(&json!({}))
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", snippet(&text)));
    }
    serde_json::from_str(&text).map_err(|e| format!("响应解析失败：{e}"))
}

async fn checkin_workbuddy(credential: &Value) -> Result<Value, String> {
    let status = workbuddy_post(credential, "/v2/billing/meter/checkin-activity-status").await?;
    if body_code(&status) != 0 {
        let message = status
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return Ok(json!({
            "status": "failed",
            "points": 0,
            "message": if message.is_empty() { "签到状态查询失败".to_string() } else { message }
        }));
    }
    let data = status.get("data").cloned().unwrap_or(Value::Null);
    if data.get("active").and_then(Value::as_bool) == Some(false) {
        return Ok(json!({"status": "inactive", "points": 0, "message": "签到活动未开启"}));
    }
    if data.get("today_checked_in").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({"status": "already", "points": 0, "message": "今天已签到"}));
    }
    let claim = workbuddy_post(credential, "/v2/billing/meter/daily-checkin").await?;
    if body_code(&claim) != 0 {
        let message = claim
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return Ok(json!({
            "status": "failed",
            "points": 0,
            "message": if message.is_empty() { "签到失败".to_string() } else { message }
        }));
    }
    let data = claim.get("data").cloned().unwrap_or(Value::Null);
    Ok(json!({
        "status": "claimed",
        "points": field_f64(&data, "credit"),
        "message": ""
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_num_trims_trailing_zeros() {
        assert_eq!(fmt_num(50.0), "50");
        assert_eq!(fmt_num(12.5), "12.5");
        assert_eq!(fmt_num(0.25), "0.25");
    }

    #[test]
    fn body_code_accepts_numbers_and_strings() {
        assert_eq!(body_code(&json!({"code": 0})), 0);
        assert_eq!(body_code(&json!({"code": "40001"})), 40001);
        assert_eq!(body_code(&json!({})), 0);
    }
}
