//! 터미널 모드 따라가기: 프로그램이 켜고 끈 터미널 모드(대체 화면·마우스 보고·붙여넣기·창 초점·키보드 방식 등)를 출력에서 읽어 둔다.
//!
//! 지난 출력은 끝 512KB 만 남기 때문에(서버·터미널 지기), Codex 처럼 처음 한 번만 모드를 켜는 전체 화면 프로그램은
//! 다시 붙은 화면(앱을 다시 켬·다른 Mac)이 그 모드를 모른다 → 휠이 프로그램에 가지 않아 스크롤이 안 되고, 붙여넣기·키도 달라진다.
//! 그래서 남긴 출력이 시작되는 때의 모드를 따로 들고 있다가, 지난 출력을 다시 틀 때 앞에 그 모드를 켜는 신호를 붙인다.

/// 따라가는 DEC 모드 (`CSI ? n h/l`): 커서 키 · 커서 보이기 · 대체 화면 · 마우스 보고와 그 방식 · 창 초점 · 대체 스크롤 · 붙여넣기
const TRACKED: [u16; 16] = [1, 25, 47, 1047, 1049, 9, 1000, 1001, 1002, 1003, 1004, 1005, 1006, 1007, 1015, 2004];
const ALT: [u16; 3] = [47, 1047, 1049];
/// 끝나지 않은 이스케이프를 다음 조각까지 들고 있는 크기 (넘으면 버린다)
const CARRY_MAX: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Modes {
    /// 모드 → 켜짐 (프로그램이 정한 것만)
    dec: Vec<(u16, bool)>,
    /// 키패드 응용 모드 (`ESC =` · `ESC >`)
    keypad: bool,
    /// kitty 키보드 방식 쌓기 (`CSI > 깃발 u` 로 쌓고 `CSI < n u` 로 뺀다)
    kitty: Vec<u32>,
    /// 조각 끝에서 끝나지 않은 이스케이프
    carry: Vec<u8>,
}

impl Modes {
    /// Codex(0.17x)가 켤 때 정하는 모드 (모드를 따라가기 전부터 떠 있던 Codex 터미널에 쓴다)
    pub fn codex() -> Self {
        let mut m = Self::default();
        m.feed(b"\x1b[?2004h\x1b[>7u\x1b[?1004h\x1b[?1049h\x1b[?1007l\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h\x1b[?25h");
        m
    }

    fn set(&mut self, mode: u16, on: bool) {
        if !TRACKED.contains(&mode) {
            return;
        }
        match self.dec.iter_mut().find(|(m, _)| *m == mode) {
            Some(e) => e.1 = on,
            None => self.dec.push((mode, on)),
        }
    }

    fn get(&self, mode: u16) -> Option<bool> {
        self.dec.iter().find(|(m, _)| *m == mode).map(|e| e.1)
    }

    /// 출력 한 조각을 읽는다 (조각 사이에 걸친 이스케이프도 이어서)
    pub fn feed(&mut self, data: &[u8]) {
        let joined;
        let d: &[u8] = if self.carry.is_empty() {
            data
        } else {
            let mut c = std::mem::take(&mut self.carry);
            c.extend_from_slice(data);
            joined = c;
            &joined
        };
        let mut i = 0;
        while i < d.len() {
            let Some(off) = d[i..].iter().position(|&b| b == 0x1b) else { break };
            i += off;
            match self.sequence(&d[i..]) {
                Some(n) => i += n,
                None => {
                    // 조각 끝에서 끝나지 않음: 다음 조각과 이어 읽는다
                    if d.len() - i <= CARRY_MAX {
                        self.carry = d[i..].to_vec();
                    }
                    return;
                }
            }
        }
    }

    /// ESC 로 시작하는 한 덩어리를 읽고 그 길이 (끝나지 않았으면 None)
    fn sequence(&mut self, d: &[u8]) -> Option<usize> {
        let &kind = d.get(1)?;
        match kind {
            b'c' => {
                let carry = std::mem::take(&mut self.carry);
                *self = Self { carry, ..Self::default() };
                Some(2)
            }
            b'=' => {
                self.keypad = true;
                Some(2)
            }
            b'>' => {
                self.keypad = false;
                Some(2)
            }
            b'[' => {
                let mut j = 2;
                while j < d.len() && (0x30..=0x3f).contains(&d[j]) {
                    j += 1;
                }
                let params = &d[2..j];
                while j < d.len() && (0x20..=0x2f).contains(&d[j]) {
                    j += 1;
                }
                let &fin = d.get(j)?;
                let inter = &d[2 + params.len()..j];
                self.csi(params, inter, fin);
                Some(j + 1)
            }
            // OSC · DCS · APC · PM · SOS: BEL 이나 ESC \ 까지 건너뛴다 (안의 글자를 모드로 잘못 읽지 않게)
            b']' | b'P' | b'_' | b'^' | b'X' => {
                let mut j = 2;
                loop {
                    match d.get(j)? {
                        0x07 => return Some(j + 1),
                        0x1b if d.get(j + 1)? == &b'\\' => return Some(j + 2),
                        _ => j += 1,
                    }
                }
            }
            _ => Some(2),
        }
    }

    fn csi(&mut self, params: &[u8], inter: &[u8], fin: u8) {
        let lead = params.first().copied();
        let nums = || -> Vec<u32> {
            let body = if matches!(lead, Some(b'?' | b'>' | b'<' | b'=')) { &params[1..] } else { params };
            std::str::from_utf8(body).unwrap_or("").split(';').filter_map(|s| s.parse().ok()).collect()
        };
        match (lead, inter, fin) {
            (Some(b'?'), [], b'h' | b'l') => {
                for n in nums() {
                    if let Ok(m) = u16::try_from(n) {
                        self.set(m, fin == b'h');
                    }
                }
            }
            (Some(b'>'), [], b'u') => {
                self.kitty.push(nums().first().copied().unwrap_or(0));
                if self.kitty.len() > 16 {
                    self.kitty.remove(0);
                }
            }
            (Some(b'<'), [], b'u') => {
                let n = nums().first().copied().unwrap_or(1).max(1) as usize;
                let keep = self.kitty.len().saturating_sub(n);
                self.kitty.truncate(keep);
            }
            (Some(b'='), [], b'u') => {
                let v = nums();
                let (flags, how) = (v.first().copied().unwrap_or(0), v.get(1).copied().unwrap_or(1));
                let top = self.kitty.last().copied().unwrap_or(0);
                let new = match how {
                    2 => top | flags,
                    3 => top & !flags,
                    _ => flags,
                };
                match self.kitty.last_mut() {
                    Some(t) => *t = new,
                    None => self.kitty.push(new),
                }
            }
            // DECSTR (부드러운 초기화): 입력 모드를 되돌린다 (화면은 그대로)
            (None, [b'!'], b'p') => {
                self.dec.retain(|(m, _)| ALT.contains(m));
                self.keypad = false;
            }
            _ => {}
        }
    }

    /// 이 모드를 화면에 다시 켜는 신호 (대체 화면을 먼저: 들어가면 그 화면이 지워지므로 다른 모드보다 앞에)
    pub fn prefix(&self) -> Vec<u8> {
        let mut out = String::new();
        if ALT.iter().any(|m| self.get(*m) == Some(true)) {
            out.push_str("\x1b[?1049h");
        }
        for (m, on) in &self.dec {
            if ALT.contains(m) {
                continue;
            }
            out.push_str(&format!("\x1b[?{m}{}", if *on { 'h' } else { 'l' }));
        }
        if self.keypad {
            out.push_str("\x1b=");
        }
        for f in &self.kitty {
            out.push_str(&format!("\x1b[>{f}u"));
        }
        out.into_bytes()
    }
}

/// 지난 출력 `buf` 의 끝 `keep` 바이트를 다시 틀 것: 그 시작 때의 모드를 켜는 신호 + 그 출력.
/// `base` 는 `buf` 맨 앞의 모드. 시작이 이스케이프나 글자 중간이면 다음 ESC 부터 튼다 (64KB 안에 있으면, 깨진 글자가 보이지 않게)
pub fn replay(base: &Modes, buf: &[u8], keep: usize) -> Vec<u8> {
    let mut start = buf.len().saturating_sub(keep);
    let mut m = base.clone();
    m.feed(&buf[..start]);
    // ESC 에서, 없으면 줄바꿈 다음에서 시작 (글자 중간이면 깨진 글자가 보인다)
    if (start > 0 || base != &Modes::default())
        && let Some(k) = buf[start..].iter().take(64 * 1024).position(|&b| b == 0x1b || b == b'\n')
    {
        let k = if buf[start + k] == b'\n' { k + 1 } else { k };
        m.feed(&buf[start..start + k]);
        start += k;
    }
    // 시작에 걸친 덩어리는 버리고 새로 시작한다 (prefix 를 정한 뒤 이어지는 출력이 그대로 다시 읽히므로)
    m.carry.clear();
    let mut out = m.prefix();
    out.extend_from_slice(&buf[start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_modes_across_chunks() {
        let mut m = Modes::default();
        m.feed(b"hello \x1b[?1049h\x1b[?10");
        m.feed(b"00;1006h text \x1b]0;title \x1b[?2004h inside osc\x07 \x1b[>7u\x1b=");
        assert_eq!(m.get(1049), Some(true));
        assert_eq!(m.get(1000), Some(true));
        assert_eq!(m.get(1006), Some(true));
        assert_eq!(m.get(2004), None, "OSC 안의 글자는 모드가 아니다");
        assert_eq!(m.kitty, vec![7]);
        assert!(m.keypad);
        let p = String::from_utf8(m.prefix()).unwrap();
        assert!(p.starts_with("\x1b[?1049h"), "{p:?}");
        assert!(p.contains("\x1b[?1000h") && p.contains("\x1b[?1006h") && p.contains("\x1b=") && p.contains("\x1b[>7u"), "{p:?}");
        // 끄기·빼기·초기화
        m.feed(b"\x1b[?1000l\x1b[<u\x1b>");
        assert_eq!(m.get(1000), Some(false));
        assert!(m.kitty.is_empty() && !m.keypad);
        m.feed(b"\x1bc");
        assert_eq!(m, Modes::default());
    }

    #[test]
    fn codex_modes_match_what_codex_sends() {
        let m = Modes::codex();
        for (mode, on) in [(1049, true), (1000, true), (1002, true), (1003, true), (1006, true), (1004, true), (2004, true), (1007, false)] {
            assert_eq!(m.get(mode), Some(on), "{mode}");
        }
        assert_eq!(m.kitty, vec![7]);
    }

    #[test]
    fn replays_with_the_modes_at_its_start() {
        // 처음에 모드를 켜고, 그 뒤로 512KB 넘게 출력 → 끝만 틀어도 모드를 켜는 신호가 앞에
        let mut buf = b"\x1b[?1049h\x1b[?1003h\x1b[?1006h".to_vec();
        for _ in 0..2000 {
            buf.extend_from_slice("\x1b[H\x1b[2K한글 줄 그리기 0123456789 abcdefghij\r\n".repeat(10).as_bytes());
        }
        let keep = 512 * 1024;
        assert!(buf.len() > keep);
        let out = replay(&Modes::default(), &buf, keep);
        let s = String::from_utf8_lossy(&out[..40]);
        assert!(s.starts_with("\x1b[?1049h\x1b[?1003h\x1b[?1006h\x1b["), "{s:?}");
        // 시작을 ESC 에 맞춰 글자가 깨지지 않는다
        assert!(std::str::from_utf8(&out).is_ok());
        // 남긴 앞부분이 잘려 나간 경우: base 가 그 모드를 들고 있다
        let mut base = Modes::default();
        base.feed(&buf[..1000]);
        let out2 = replay(&base, &buf[1000..], keep);
        assert!(out2.starts_with(b"\x1b[?1049h"));
        // 처음부터 다 남아 있으면 그대로 (앞에 붙는 것 없음)
        let small = b"\x1b[?2004hhi".to_vec();
        assert_eq!(replay(&Modes::default(), &small, keep), small);
        // ESC 가 없는 출력(셸의 긴 글)은 줄바꿈 다음부터: 한글 글자 중간에서 자르지 않는다
        let mut plain = b"\x1b[?1000h".to_vec();
        for i in 0..40000 {
            plain.extend_from_slice(format!("한글 {i} 줄\n").as_bytes());
        }
        for cut in [keep, keep + 1, keep + 2] {
            let out = replay(&Modes::default(), &plain, cut);
            assert!(out.starts_with(b"\x1b[?1000h"), "{cut}");
            let rest = &out[b"\x1b[?1000h".len()..];
            assert!(std::str::from_utf8(rest).is_ok() && rest.starts_with("한글".as_bytes()), "{cut}");
        }
    }
}
