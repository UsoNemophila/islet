//! The plan's usage from Anthropic's usage endpoint, the one Claude Code's
//! `/usage` reads: % used of the 5-hour and weekly limits and this week's
//! share by product. Only with the user's consent (`claude_online`).
//! The request carries Claude Code's own sign-in token, read from
//! `%USERPROFILE%\.claude\.credentials.json` at each request and never kept,
//! saved, logged or refreshed: an expired or missing token means no request
//! (Claude Code renews it when it runs). The endpoint is undocumented; any
//! change in it just falls back to the status line file and local counts.

use std::path::PathBuf;

use crate::limits::{Limit, Limits};

pub const URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// One product's share of this week's usage.
#[derive(Clone, Debug, PartialEq)]
pub struct Product {
    pub name: String,
    /// Share of this week's usage, 0..100.
    pub percent: f32,
    /// The same as % of the weekly limit.
    pub of_limit: f32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Usage {
    pub limits: Limits,
    pub products: Vec<Product>,
}

/// The response body to usage; `fetched_at` (Unix ms) becomes `written_at`.
/// None unless it has at least one of the two limits.
pub fn parse(text: &str, fetched_at: i64) -> Option<Usage> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let limit = |k: &str| {
        let w = v.get(k)?;
        let used = w.get("utilization")?.as_f64().filter(|u| u.is_finite() && *u >= 0.0)?;
        let resets_at = crate::usage::parse_iso(w.get("resets_at")?.as_str()?)?;
        Some(Limit { used: used as f32, resets_at })
    };
    let (five_hour, seven_day) = (limit("five_hour"), limit("seven_day"));
    if five_hour.is_none() && seven_day.is_none() {
        return None;
    }
    let num = |r: &serde_json::Value, k: &str| r.get(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite()).map(|x| x as f32);
    let products = v
        .get("seven_day_breakdown")
        .and_then(|b| b.get("rows"))
        .and_then(|r| r.as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(|r| {
                    let name = r.get("display_name")?.as_str()?.trim();
                    (!name.is_empty()).then(|| Product {
                        name: name.to_string(),
                        percent: num(r, "percent").unwrap_or(0.0),
                        of_limit: num(r, "percent_of_limit").unwrap_or(0.0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Usage { limits: Limits { written_at: fetched_at, five_hour, seven_day }, products })
}

/// The sign-in token from the credentials file's text, if it is there and
/// good for at least another minute at `now` (Unix ms).
pub fn token(credentials: &str, now: i64) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(credentials).ok()?;
    let o = v.get("claudeAiOauth")?;
    let token = o.get("accessToken")?.as_str()?.trim();
    let expires = o.get("expiresAt")?.as_i64()?;
    (!token.is_empty() && expires > now + 60_000).then(|| token.to_string())
}

fn credentials_path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".claude").join(".credentials.json"))
}

/// Read the token fresh from disk (see `token`).
pub fn read_token(now: i64) -> Option<String> {
    token(&std::fs::read_to_string(credentials_path()?).ok()?, now)
}

/// Ask the endpoint once. Must run on a thread with WinRT initialised.
pub fn fetch(now: i64) -> Option<Usage> {
    let token = read_token(now)?;
    let auth = format!("Bearer {token}");
    let body = crate::lyrics::http_get_with(URL, &[("Authorization", &auth), ("anthropic-beta", "oauth-2025-04-20")])?;
    parse(&body, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = r#"{"five_hour":{"utilization":79.0,"resets_at":"2026-11-26T15:19:59.510390+00:00","limit_dollars":null},
"seven_day":{"utilization":68.0,"resets_at":"2026-11-28T08:59:59.510415+00:00"},
"seven_day_opus":null,"extra_usage":{"is_enabled":false},
"seven_day_breakdown":{"as_of":"2026-11-26T13:59:08.532626+00:00","rows":[
{"key":"claude_code","display_name":"Claude Code","percent":92,"percent_of_limit":62},
{"key":"chat","display_name":"Chats","percent":0,"percent_of_limit":0},
{"key":"cowork","display_name":"Cowork","percent":8,"percent_of_limit":6},
{"key":"x","display_name":"  ","percent":1}]}}"#;

    #[test]
    fn reads_limits_and_products() {
        let u = parse(BODY, 1234).unwrap();
        assert_eq!(u.limits.written_at, 1234);
        let five = u.limits.five_hour.unwrap();
        assert_eq!(five.used, 79.0);
        assert_eq!(five.resets_at, crate::usage::civil_ms(2026, 11, 26, 15, 19, 59, 510));
        assert_eq!(u.limits.seven_day.unwrap().used, 68.0);
        let names: Vec<_> = u.products.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Claude Code", "Chats", "Cowork"], "blank names are skipped");
        assert_eq!(u.products[0], Product { name: "Claude Code".into(), percent: 92.0, of_limit: 62.0 });
    }

    #[test]
    fn missing_parts_are_tolerated_but_no_limits_is_nothing() {
        let u = parse(r#"{"five_hour":null,"seven_day":{"utilization":5,"resets_at":"2026-11-28T08:59:59Z"}}"#, 0).unwrap();
        assert_eq!(u.limits.five_hour, None);
        assert!(u.products.is_empty());
        assert_eq!(parse(r#"{"five_hour":null,"seven_day":null}"#, 0), None);
        assert_eq!(parse(r#"{"error":{"type":"authentication_error"}}"#, 0), None);
        assert_eq!(parse("<html>", 0), None);
    }

    #[test]
    fn token_only_while_it_is_good() {
        let f = |tok: &str, exp: i64| format!(r#"{{"claudeAiOauth":{{"accessToken":"{tok}","expiresAt":{exp}}}}}"#);
        assert_eq!(token(&f("abc", 10_000_000), 1_000_000).as_deref(), Some("abc"));
        // Expired, about to expire, or blanked out by Claude Code.
        assert_eq!(token(&f("abc", 1_000_000), 1_000_000), None);
        assert_eq!(token(&f("abc", 1_030_000), 1_000_000), None);
        assert_eq!(token(&f("", 10_000_000), 1_000_000), None);
        assert_eq!(token("{}", 0), None);
        assert_eq!(token("", 0), None);
    }
}
