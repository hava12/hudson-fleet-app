//! 남은 사용량: Claude Code 와 Codex 의 사용 한도(5시간·주간 등)가 얼마나 찼는지.
//!
//! - Claude Code: `claude -p` 에 `/usage` 를 보내 받은 글을 읽는다. Claude Code 가 바로 답하는 명령이라 모델을 부르지 않고(비용 0),
//!   `--no-session-persistence` 로 대화 기록도 남기지 않는다. MCP 서버는 띄우지 않고(`--strict-mcp-config`), 이름은 숨기는 이름으로.
//!   글 모양: `Current session: 8% used · resets Dec 5 at 8am (Asia/Seoul)` (한 줄에 한도 하나)
//! - Codex: 공식 통로(`codex app-server`)의 `account/rateLimits/read`. 창마다 쓴 비율·길이(분)·초기화 시각(유닉스 초)
//!
//! 한도마다 {label, used(%), resets_at(유닉스 초) 또는 resets(글)} 를 낸다.

use serde_json::{Value, json};
use std::{path::Path, process::Command, time::Duration};

/// Claude Code `/usage` 를 묻는다 → {ok, limits: [...], plan?, note?}
pub fn claude(bin: &str, home: &Path) -> Value {
    let mut cmd = Command::new(bin);
    cmd.args(["-p", "--output-format", "json", "--no-session-persistence", "--strict-mcp-config", "-n", crate::live::INTERNAL, "/usage"])
        .current_dir(home);
    for k in crate::runner::SESSION_VARS {
        cmd.env_remove(k);
    }
    let out = match crate::output_within(&mut cmd, Duration::from_secs(25)) {
        Ok(Some(o)) => o,
        Ok(None) => return json!({ "ok": false, "note": "Claude Code 가 답하지 않았어요 (시간 초과)" }),
        Err(e) => return json!({ "ok": false, "note": format!("Claude Code 를 실행하지 못했어요: {e}") }),
    };
    let text = serde_json::from_slice::<Value>(&out.stdout)
        .ok()
        .and_then(|v| v["result"].as_str().map(String::from))
        .unwrap_or_else(|| String::from_utf8_lossy(&out.stdout).into_owned());
    parse_claude(&text, crate::now())
}

/// `/usage` 글에서 한도 줄을 읽는다. 읽을 줄이 없으면(API 키 사용 등) 첫 줄을 note 로
pub fn parse_claude(text: &str, now: i64) -> Value {
    let mut limits = Vec::new();
    for line in text.lines().map(str::trim) {
        let Some((head, rest)) = line.split_once(": ") else { continue };
        let Some((pct, tail)) = rest.split_once("% used") else { continue };
        let Ok(used) = pct.trim().parse::<f64>() else { continue };
        let resets = tail.trim_start_matches([' ', '·']).trim().strip_prefix("resets ").map(|r| r.trim().to_string());
        limits.push(json!({
            "label": claude_label(head),
            "used": used.round().clamp(0.0, 100.0) as i64,
            "resets": resets.as_deref().map(|r| korean_reset(r, now)),
        }));
    }
    if limits.is_empty() {
        let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("사용량을 읽지 못했어요");
        return json!({ "ok": false, "note": crate::records::cut(first, 160) });
    }
    let plan = text.lines().next().filter(|l| l.contains("subscription")).map(|_| "구독");
    json!({ "ok": true, "limits": limits, "plan": plan })
}

/// "Current session" → "세션 (5시간)", "Current week (all models)" → "이번 주", "Current week (Fable)" → "이번 주 · Fable"
fn claude_label(head: &str) -> String {
    let h = head.trim();
    if h.eq_ignore_ascii_case("current session") {
        return "5시간".into();
    }
    if let Some(rest) = h.strip_prefix("Current week") {
        let inner = rest.trim().trim_start_matches('(').trim_end_matches(')').trim();
        return if inner.is_empty() || inner.eq_ignore_ascii_case("all models") { "이번 주".into() } else { format!("이번 주 · {inner}") };
    }
    h.to_string()
}

/// "Dec 5 at 8am (Asia/Seoul)" → "12/5 08:00" (오늘이면 "오늘 08:00"). 못 읽으면 그대로
fn korean_reset(r: &str, now: i64) -> String {
    let core = r.split(" (").next().unwrap_or(r).trim();
    let parts: Vec<&str> = core.split_whitespace().collect();
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let parse = || -> Option<(u32, u32, u32, u32)> {
        // 꼴: [Mon] D at H[:MM]am  또는  H[:MM]pm (오늘)
        let (month, day, time) = match parts.as_slice() {
            [m, d, "at", t] => (MONTHS.iter().position(|x| m.to_lowercase().starts_with(x))? as u32 + 1, d.trim_end_matches(',').parse().ok()?, *t),
            [t] => (0, 0, *t),
            _ => return None,
        };
        let t = time.to_lowercase();
        let (hm, pm) = if let Some(x) = t.strip_suffix("pm") { (x.to_string(), true) } else { (t.strip_suffix("am")?.to_string(), false) };
        let (h, m) = match hm.split_once(':') {
            Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
            None => (hm.parse::<u32>().ok()?, 0),
        };
        let h = match (h, pm) {
            (12, false) => 0,
            (12, true) => 12,
            (h, true) => h + 12,
            (h, false) => h,
        };
        Some((month, day, h, m))
    };
    match parse() {
        Some((0, _, h, m)) => format!("오늘 {h:02}:{m:02}"),
        Some((mo, d, h, m)) => {
            let (_, tm, td) = today(now);
            if (mo, d) == (tm, td) { format!("오늘 {h:02}:{m:02}") } else { format!("{mo}/{d} {h:02}:{m:02}") }
        }
        None => r.to_string(),
    }
}

/// 이 Mac 의 오늘 (년, 월, 일)
fn today(now: i64) -> (i32, u32, u32) {
    #[cfg(unix)]
    {
        let t = now as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if !unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
            return (tm.tm_year + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32);
        }
    }
    let _ = now;
    (0, 0, 0)
}

/// Codex `account/rateLimits/read` 답 → {ok, limits, plan?}
pub fn codex_from(res: &Value) -> Value {
    let snap = &res["rateLimits"];
    let mut limits = Vec::new();
    for key in ["primary", "secondary"] {
        let w = &snap[key];
        let Some(used) = w["usedPercent"].as_i64() else { continue };
        limits.push(json!({
            "label": window_label(w["windowDurationMins"].as_i64()),
            "used": used.clamp(0, 100),
            "resets_at": w["resetsAt"].as_i64(),
        }));
    }
    if limits.is_empty() {
        return json!({ "ok": false, "note": "Codex 가 사용량을 알려 주지 않았어요" });
    }
    json!({ "ok": true, "limits": limits, "plan": snap["planType"].as_str() })
}

/// 창 길이(분) → "5시간" · "이번 주" · "N일"
fn window_label(mins: Option<i64>) -> String {
    match mins {
        Some(m) if (m - 10080).abs() <= 60 => "이번 주".into(),
        Some(m) if m % 1440 == 0 && m >= 1440 => format!("{}일", m / 1440),
        Some(m) if m % 60 == 0 && m > 0 => format!("{}시간", m / 60),
        Some(m) if m > 0 => format!("{m}분"),
        _ => "한도".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_claude_usage_text() {
        let text = "You are currently using your subscription to power your Claude Code usage\n\n\
            Current session: 8% used · resets Dec 5 at 8am (Asia/Seoul)\n\
            Current week (all models): 61% used · resets Dec 7 at 11:30pm (Asia/Seoul)\n\
            Current week (Fable): 0% used · resets Dec 7 at 12am (Asia/Seoul)\n\n\
            What's contributing to your usage?\nLast 24h · 2052 requests · 6 sessions\n  95%  Start fresh when you switch tasks";
        let v = parse_claude(text, 0);
        assert_eq!(v["ok"], true);
        assert_eq!(v["plan"], "구독");
        let l = v["limits"].as_array().unwrap();
        assert_eq!(l.len(), 3, "아래 설명 줄(95% …)은 한도가 아니다");
        assert_eq!((l[0]["label"].as_str(), l[0]["used"].as_i64(), l[0]["resets"].as_str()), (Some("5시간"), Some(8), Some("12/5 08:00")));
        assert_eq!((l[1]["label"].as_str(), l[1]["used"].as_i64(), l[1]["resets"].as_str()), (Some("이번 주"), Some(61), Some("12/7 23:30")));
        assert_eq!((l[2]["label"].as_str(), l[2]["resets"].as_str()), (Some("이번 주 · Fable"), Some("12/7 00:00")));
        let none = parse_claude("You are using an API key. Costs are billed to your Console account.", 0);
        assert_eq!(none["ok"], false);
        assert!(none["note"].as_str().unwrap().contains("API key"));
        assert_eq!(korean_reset("3pm (Asia/Seoul)", 0), "오늘 15:00");
        assert_eq!(korean_reset("someday", 0), "someday");
    }

    #[test]
    fn reads_codex_rate_limits() {
        let res = json!({ "rateLimits": { "planType": "prolite",
            "primary": { "usedPercent": 3, "windowDurationMins": 10080, "resetsAt": 1796917940 },
            "secondary": { "usedPercent": 40, "windowDurationMins": 300, "resetsAt": 1796400000 } } });
        let v = codex_from(&res);
        assert_eq!(v["ok"], true);
        assert_eq!(v["plan"], "prolite");
        assert_eq!(v["limits"][0], json!({ "label": "이번 주", "used": 3, "resets_at": 1796917940 }));
        assert_eq!(v["limits"][1]["label"], "5시간");
        assert_eq!(codex_from(&json!({ "rateLimits": { "primary": null } }))["ok"], false);
        assert_eq!(window_label(Some(1440)), "1일");
    }
}
