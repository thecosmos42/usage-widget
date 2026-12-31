#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use chrono::{Datelike, NaiveDate, Utc};
use serde_json::{json, Value};

const API_BASE: &str = "https://api.anthropic.com";
const API_VERSION: &str = "2026-10-21";
const USER_AGENT: &str = "claude-usage-widget/0.2.0";
const DEFAULT_BUDGET: f64 = 100.0;

fn config_dir() -> Result<std::path::PathBuf> {
    Ok(dirs::home_dir()
        .context("could not determine home directory")?
        .join(".claude-usage-widget"))
}

fn config_path() -> Result<std::path::PathBuf> {
    Ok(config_dir()?.join("config.json"))
}

fn load_config() -> Result<Value> {
    let path = config_path()?;
    if path.exists() {
        let text = std::fs::read_to_string(&path).context("failed to read config.json")?;
        let value: Value = serde_json::from_str(&text).context("config.json is not valid JSON")?;
        Ok(if value.is_object() { value } else { json!({}) })
    } else {
        Ok(json!({}))
    }
}

fn save_config(config: &Value) -> Result<()> {
    std::fs::create_dir_all(config_dir()?).context("failed to create config directory")?;
    let text = serde_json::to_string_pretty(config)?;
    std::fs::write(config_path()?, text).context("failed to write config.json")?;
    Ok(())
}

fn admin_key(config: &Value) -> Option<String> {
    if let Ok(key) = std::env::var("ANTHROPIC_ADMIN_KEY") {
        if !key.trim().is_empty() {
            return Some(key.trim().to_string());
        }
    }
    config
        .get("admin_key")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

struct ApiClient {
    client: reqwest::Client,
    key: String,
}

impl ApiClient {
    fn new(key: String) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .expect("failed to build HTTP client");
        Self { client, key }
    }

    async fn get_paginated(&self, path: &str, params: Vec<(String, String)>) -> Result<Vec<Value>> {
        let mut all: Vec<Value> = Vec::new();
        let mut page_params = params;
        loop {
            let url = format!("{}{}", API_BASE, path);
            let response = self
                .client
                .get(&url)
                .header("x-api-key", &self.key)
                .header("anthropic-version", API_VERSION)
                .query(&page_params)
                .send()
                .await
                .with_context(|| format!("request to {} failed", path))?;
            let status = response.status();
            if status.as_u16() == 401 {
                anyhow::bail!(
                    "401 Unauthorized: a valid Admin API key (sk-ant-admin01-...) is required. \
                     Set the ANTHROPIC_ADMIN_KEY environment variable or \"admin_key\" in \
                     ~/.claude-usage-widget/config.json"
                );
            }
            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                anyhow::bail!("API error {}: {}", status, body);
            }
            let page: Value = response.json().await.context("invalid JSON response")?;
            if let Some(data) = page.get("data").and_then(|d| d.as_array()) {
                all.extend(data.iter().cloned());
            }
            let has_more = page
                .get("has_more")
                .and_then(|h| h.as_bool())
                .unwrap_or(false);
            if !has_more {
                break;
            }
            match page.get("next_page").and_then(|n| n.as_str()) {
                Some(cursor) => {
                    page_params.retain(|(k, _)| k != "starting_after");
                    page_params.push(("starting_after".to_string(), cursor.to_string()));
                }
                None => break,
            }
        }
        Ok(all)
    }
}

fn parse_month(month: &str) -> Result<(i32, u32)> {
    let parts: Vec<&str> = month.split('-').collect();
    if parts.len() != 2 {
        anyhow::bail!("invalid month {:?}, expected YYYY-MM", month);
    }
    let year: i32 = parts[0].parse().context("invalid year in month")?;
    let mon: u32 = parts[1].parse().context("invalid month number")?;
    if !(1..=12).contains(&mon) {
        anyhow::bail!("invalid month number {}", mon);
    }
    Ok((year, mon))
}

fn month_bounds(year: i32, mon: u32) -> (NaiveDate, NaiveDate) {
    let start = NaiveDate::from_ymd_opt(year, mon, 1).expect("valid month start");
    let next = if mon == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1).expect("valid next year")
    } else {
        NaiveDate::from_ymd_opt(year, mon + 1, 1).expect("valid next month")
    };
    (start, next)
}

fn iso_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%dT00:00:00Z").to_string()
}

fn bucket_date(bucket: &Value) -> String {
    bucket
        .get("starting_at")
        .and_then(|d| d.as_str())
        .and_then(|s| s.get(..10))
        .unwrap_or("")
        .to_string()
}

fn as_u64(value: Option<&Value>) -> u64 {
    value.and_then(|v| v.as_u64()).unwrap_or(0)
}

async fn fetch_report(month: Option<String>) -> Result<Value> {
    let config = load_config()?;
    let key = admin_key(&config).context(
        "No Admin API key found. Set the ANTHROPIC_ADMIN_KEY environment variable or add \
         \"admin_key\": \"sk-ant-admin01-...\" to ~/.claude-usage-widget/config.json",
    )?;

    let now = Utc::now();
    let current_month = format!("{}-{:02}", now.year(), now.month());
    let month = month.unwrap_or(current_month.clone());
    let (year, mon) = parse_month(&month)?;
    let (start, next) = month_bounds(year, mon);
    let end = if month == current_month {
        now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    } else {
        iso_date(next)
    };

    let client = ApiClient::new(key);

    let usage_pages = client
        .get_paginated(
            "/v1/organizations/usage_report/messages",
            vec![
                ("bucket_width".to_string(), "1d".to_string()),
                ("group_by[]".to_string(), "model".to_string()),
                ("starting_at".to_string(), iso_date(start)),
                ("ending_at".to_string(), end.clone()),
                ("limit".to_string(), "31".to_string()),
            ],
        )
        .await?;

    let cost_pages = client
        .get_paginated(
            "/v1/organizations/cost_report",
            vec![
                ("group_by[]".to_string(), "description".to_string()),
                ("starting_at".to_string(), iso_date(start)),
                ("ending_at".to_string(), end),
                ("limit".to_string(), "31".to_string()),
            ],
        )
        .await?;

    let mut daily_cost: BTreeMap<String, f64> = BTreeMap::new();
    let mut daily_tokens: BTreeMap<String, u64> = BTreeMap::new();
    let mut model_tokens: BTreeMap<String, u64> = BTreeMap::new();
    let mut model_cost: BTreeMap<String, f64> = BTreeMap::new();
    let mut total_tokens: u64 = 0;
    let mut total_cost: f64 = 0.0;

    for bucket in &usage_pages {
        let date = bucket_date(bucket);
        if let Some(results) = bucket.get("results").and_then(|r| r.as_array()) {
            for r in results {
                let model = r
                    .get("model")
                    .and_then(|m| m.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let mut tokens = as_u64(r.get("uncached_input_tokens"));
                tokens += as_u64(r.get("cache_read_input_tokens"));
                if let Some(cc) = r.get("cache_creation") {
                    tokens += as_u64(cc.get("ephemeral_5m_input_tokens"));
                    tokens += as_u64(cc.get("ephemeral_1h_input_tokens"));
                }
                tokens += as_u64(r.get("output_tokens"));
                *daily_tokens.entry(date.clone()).or_insert(0) += tokens;
                *model_tokens.entry(model).or_insert(0) += tokens;
                total_tokens += tokens;
            }
        }
    }

    for bucket in &cost_pages {
        let date = bucket_date(bucket);
        if let Some(results) = bucket.get("results").and_then(|r| r.as_array()) {
            for r in results {
                let amount_cents: f64 = r
                    .get("amount")
                    .and_then(|a| a.as_str().and_then(|s| s.parse().ok()).or_else(|| a.as_f64()))
                    .unwrap_or(0.0);
                let usd = amount_cents / 100.0;
                let model = if r.get("cost_type").and_then(|t| t.as_str()) == Some("tokens") {
                    r.get("model")
                        .and_then(|m| m.as_str())
                        .unwrap_or("unknown")
                        .to_string()
                } else {
                    "other".to_string()
                };
                *daily_cost.entry(date.clone()).or_insert(0.0) += usd;
                *model_cost.entry(model).or_insert(0.0) += usd;
                total_cost += usd;
            }
        }
    }

    let days_in_month = next.signed_duration_since(start).num_days() as u32;
    let mut daily = Vec::with_capacity(days_in_month as usize);
    for day in 1..=days_in_month {
        let date = format!("{:04}-{:02}-{:02}", year, mon, day);
        daily.push(json!({
            "date": date,
            "cost_usd": daily_cost.get(&date).copied().unwrap_or(0.0),
            "tokens": daily_tokens.get(&date).copied().unwrap_or(0),
        }));
    }

    let mut models: Vec<Value> = model_tokens
        .keys()
        .map(|m| {
            json!({
                "model": m,
                "tokens": model_tokens[m],
                "cost_usd": model_cost.get(m).copied().unwrap_or(0.0),
            })
        })
        .collect();
    for (m, c) in &model_cost {
        if !model_tokens.contains_key(m) {
            models.push(json!({ "model": m, "tokens": 0, "cost_usd": c }));
        }
    }
    models.sort_by(|a, b| {
        let ca = a["cost_usd"].as_f64().unwrap_or(0.0);
        let cb = b["cost_usd"].as_f64().unwrap_or(0.0);
        cb.partial_cmp(&ca).unwrap_or(std::cmp::Ordering::Equal)
    });

    Ok(json!({
        "month": month,
        "total_cost_usd": total_cost,
        "total_tokens": total_tokens,
        "daily": daily,
        "models": models,
        "generated_at": now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    }))
}

#[tauri::command]
async fn get_usage(month: Option<String>) -> std::result::Result<Value, String> {
    fetch_report(month).await.map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn get_budget() -> std::result::Result<f64, String> {
    let config = load_config().map_err(|e| format!("{:#}", e))?;
    Ok(config
        .get("monthly_budget_usd")
        .and_then(|v| v.as_f64())
        .unwrap_or(DEFAULT_BUDGET))
}

#[tauri::command]
fn set_budget(amount: f64) -> std::result::Result<f64, String> {
    let amount = if amount.is_finite() { amount.max(0.0) } else { 0.0 };
    let mut config = load_config().map_err(|e| format!("{:#}", e))?;
    if !config.is_object() {
        config = json!({});
    }
    config["monthly_budget_usd"] = json!(amount);
    save_config(&config).map_err(|e| format!("{:#}", e))?;
    Ok(amount)
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_usage, get_budget, set_budget])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
