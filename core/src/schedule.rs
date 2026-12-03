//! 예약 시각: Job·워크플로우 파일의 `schedule = "..."` 을 읽어 다음에 돌 시각을 구한다 (이 Mac 의 시간대 기준).
//!
//! 적는 법 (모두 24시간제):
//! - `매일 09:00` · `평일 09:00` (월~금) · `주말 10:30` (토·일) · `매주 월 09:00` · `매주 월,수,금 18:00`
//! - `매시 정각` · `매시 15분` · `30분마다` (매시 0분부터 30분 간격) · `2시간마다` (0시부터 2시간 간격, 정각)
//! - cron 다섯 칸 `분 시 일 월 요일` (예: `0 9 * * 1-5`, `*/15 * * * *`). 요일은 0(일)~6(토), 7 도 일요일

/// 해석한 예약. 칸마다 그 값이 맞으면 true.
#[derive(Clone, Debug)]
pub struct Schedule {
    pub text: String,
    min: [bool; 60],
    hour: [bool; 24],
    dom: [bool; 32],
    mon: [bool; 13],
    dow: [bool; 7],
    /// 일·요일 칸이 '*' 인지 (cron 처럼 둘 다 정했으면 둘 중 하나만 맞아도 된다)
    dom_any: bool,
    dow_any: bool,
}

const DAYS: [(&str, usize); 7] = [("일", 0), ("월", 1), ("화", 2), ("수", 3), ("목", 4), ("금", 5), ("토", 6)];

/// `schedule` 글을 해석한다. 읽지 못하면 고칠 방법을 담은 오류.
pub fn parse(text: &str) -> Result<Schedule, String> {
    let t = text.trim();
    let cron = to_cron(t).ok_or_else(|| {
        format!("예약 \"{t}\" 을 읽지 못함. \"매일 09:00\", \"평일 09:00\", \"매주 월 09:00\", \"30분마다\", \"매시 정각\" 이나 cron \"0 9 * * 1-5\" 처럼 적어요")
    })?;
    from_cron(t, &cron)
}

/// 쉬운 말 → cron 다섯 칸. 이미 cron 이면 그대로.
fn to_cron(t: &str) -> Option<String> {
    let words: Vec<&str> = t.split_whitespace().collect();
    let hm = |s: &str| -> Option<(u32, u32)> {
        let (h, m) = s.split_once(':')?;
        let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
        (h < 24 && m < 60).then_some((h, m))
    };
    match words.as_slice() {
        ["매일", at] => hm(at).map(|(h, m)| format!("{m} {h} * * *")),
        ["평일", at] => hm(at).map(|(h, m)| format!("{m} {h} * * 1-5")),
        ["주말", at] => hm(at).map(|(h, m)| format!("{m} {h} * * 0,6")),
        ["매주", days, at] => {
            let (h, m) = hm(at)?;
            let mut ds = Vec::new();
            for d in days.split(',') {
                let d = d.trim().trim_end_matches("요일");
                ds.push(DAYS.iter().find(|(n, _)| *n == d)?.1.to_string());
            }
            Some(format!("{m} {h} * * {}", ds.join(",")))
        }
        ["매시", "정각"] => Some("0 * * * *".into()),
        ["매시", m] => {
            let m: u32 = m.strip_suffix('분')?.parse().ok()?;
            (m < 60).then(|| format!("{m} * * * *"))
        }
        [one] if one.ends_with("분마다") => {
            let n: u32 = one.strip_suffix("분마다")?.parse().ok()?;
            (1..60).contains(&n).then(|| format!("*/{n} * * * *"))
        }
        [one] if one.ends_with("시간마다") => {
            let n: u32 = one.strip_suffix("시간마다")?.parse().ok()?;
            (1..24).contains(&n).then(|| format!("0 */{n} * * *"))
        }
        [_, _, _, _, _] => Some(t.to_string()),
        _ => None,
    }
}

fn from_cron(text: &str, cron: &str) -> Result<Schedule, String> {
    let f: Vec<&str> = cron.split_whitespace().collect();
    if f.len() != 5 {
        return Err(format!("예약 \"{text}\": cron 은 다섯 칸(분 시 일 월 요일)이에요"));
    }
    let bad = |what: &str| format!("예약 \"{text}\": {what} 칸을 읽지 못함");
    let mut s = Schedule {
        text: text.to_string(),
        min: [false; 60],
        hour: [false; 24],
        dom: [false; 32],
        mon: [false; 13],
        dow: [false; 7],
        dom_any: f[2] == "*",
        dow_any: f[4] == "*",
    };
    field(f[0], 0, 59, &mut s.min).ok_or_else(|| bad("분"))?;
    field(f[1], 0, 23, &mut s.hour).ok_or_else(|| bad("시"))?;
    field(f[2], 1, 31, &mut s.dom).ok_or_else(|| bad("일"))?;
    field(f[3], 1, 12, &mut s.mon).ok_or_else(|| bad("월"))?;
    let mut dow8 = [false; 8];
    field(f[4], 0, 7, &mut dow8).ok_or_else(|| bad("요일"))?;
    for (i, on) in dow8.iter().enumerate() {
        if *on {
            s.dow[i % 7] = true;
        }
    }
    Ok(s)
}

/// cron 칸 하나: `*`, `5`, `1-5`, `1,3,5`, `*/15`, `0-30/10`
fn field(spec: &str, lo: usize, hi: usize, out: &mut [bool]) -> Option<()> {
    for part in spec.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, st)) => (r, st.parse::<usize>().ok().filter(|n| *n > 0)?),
            None => (part, 1),
        };
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().ok()?, b.parse().ok()?)
        } else {
            let v: usize = range.parse().ok()?;
            (v, if part.contains('/') { hi } else { v })
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            out[v] = true;
            v += step;
        }
    }
    Some(())
}

/// 이 Mac 의 시간대로 본 (분, 시, 일, 월, 요일)
fn local(t: i64) -> (usize, usize, usize, usize, usize) {
    #[cfg(unix)]
    unsafe {
        let tt: libc::time_t = t as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&tt, &mut tm);
        (tm.tm_min as usize, tm.tm_hour as usize, tm.tm_mday as usize, tm.tm_mon as usize + 1, tm.tm_wday as usize)
    }
    #[cfg(not(unix))]
    {
        let m = t.rem_euclid(86400);
        ((m / 60 % 60) as usize, (m / 3600) as usize, 1, 1, 0)
    }
}

impl Schedule {
    fn day_ok(&self, dom: usize, dow: usize) -> bool {
        match (self.dom_any, self.dow_any) {
            (true, true) => true,
            (false, true) => self.dom[dom],
            (true, false) => self.dow[dow],
            (false, false) => self.dom[dom] || self.dow[dow],
        }
    }

    /// t(유닉스 초) 보다 뒤의 첫 실행 시각. 400일 안에 없으면 None.
    pub fn next_after(&self, t: i64) -> Option<i64> {
        let mut m = (t.div_euclid(60) + 1) * 60;
        let end = t + 400 * 86400;
        while m <= end {
            let (mi, h, d, mo, wd) = local(m);
            if !self.mon[mo] || !self.day_ok(d, wd) || !self.hour[h] {
                // 다음 정시로 건너뛴다
                m += (60 - mi as i64) * 60;
                continue;
            }
            if self.min[mi] {
                return Some(m);
            }
            m += 60;
        }
        None
    }
}

/// last 이후 now 까지 지난 예약 시각을 본다.
/// fire: now 에서 grace 초 안에 지난 마지막 시각 (지금 돌릴 것). missed: 그보다 앞서 지나간 수 (앱이 꺼져 있거나 잠자던 동안)
pub struct Due {
    pub fire: Option<i64>,
    pub missed: usize,
    pub last_missed: Option<i64>,
}

pub fn due(s: &Schedule, last: i64, now: i64, grace: i64) -> Due {
    let mut passed = Vec::new();
    let mut t = last;
    while let Some(n) = s.next_after(t) {
        if n > now || passed.len() >= 10_000 {
            break;
        }
        passed.push(n);
        t = n;
    }
    let fire = passed.last().copied().filter(|n| now - n <= grace);
    if fire.is_some() {
        passed.pop();
    }
    Due { fire, missed: passed.len(), last_missed: passed.last().copied() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plain_words_and_cron() {
        let ok = [
            ("매일 09:00", "0 9 * * *"),
            ("평일 9:30", "30 9 * * 1-5"),
            ("주말 10:05", "5 10 * * 0,6"),
            ("매주 월,수요일 18:00", "0 18 * * 1,3"),
            ("매시 정각", "0 * * * *"),
            ("매시 15분", "15 * * * *"),
            ("30분마다", "*/30 * * * *"),
            ("2시간마다", "0 */2 * * *"),
            ("0 9 * * 1-5", "0 9 * * 1-5"),
        ];
        for (text, want) in ok {
            assert_eq!(to_cron(text).as_deref(), Some(want), "{text}");
            assert!(parse(text).is_ok(), "{text}");
        }
        for bad in ["매일", "매일 25:00", "매주 몰 09:00", "0분마다", "61 * * * *", "* * * *", "아무 때나", "*/0 * * * *"] {
            assert!(parse(bad).is_err(), "{bad} 는 오류여야 함");
        }
        assert!(parse("매일 9시").unwrap_err().contains("매일 09:00"));
    }

    #[test]
    fn finds_the_next_time() {
        let now = 1_796_230_703; // 2026-12-02 16:58:23 UTC
        // 매일 09:00: 24시간 안, 이 Mac 시간대로 9시 0분
        let s = parse("매일 09:00").unwrap();
        let n = s.next_after(now).unwrap();
        assert!(n > now && n <= now + 86400);
        let (mi, h, ..) = local(n);
        assert_eq!((mi, h), (0, 9));
        // 바로 다음 것은 정확히 하루 뒤 (서머타임이 없는 날)
        assert_eq!(s.next_after(n).unwrap() - n, 86400);
        // 30분마다: 30분 안, 0분이나 30분
        let s = parse("30분마다").unwrap();
        let n = s.next_after(now).unwrap();
        assert!(n - now <= 1800 && n % 60 == 0);
        assert!(matches!(local(n).0, 0 | 30));
        // 평일 09:00 은 토·일에 돌지 않는다
        let s = parse("평일 09:00").unwrap();
        let mut t = now;
        for _ in 0..10 {
            t = s.next_after(t).unwrap();
            assert!((1..=5).contains(&local(t).4));
        }
        // 지난 예약: 방금 지난 것은 돌리고, 그 앞은 놓친 것으로
        let s = parse("30분마다").unwrap();
        let first = s.next_after(now).unwrap();
        let d = due(&s, now, first + 10, 120);
        assert_eq!((d.fire, d.missed), (Some(first), 0));
        let d = due(&s, now, first + 3 * 1800 + 10, 120);
        assert_eq!((d.fire, d.missed, d.last_missed), (Some(first + 3 * 1800), 3, Some(first + 2 * 1800)));
        // 오래전에 지나간 것만 있으면 돌리지 않는다
        let d = due(&s, now, first + 600, 120);
        assert_eq!((d.fire, d.missed), (None, 1));
        assert_eq!(due(&s, now, now + 5, 120).missed, 0);
        // 2월 30일은 없다
        assert!(parse("0 0 30 2 *").unwrap().next_after(now).is_none());
    }
}
