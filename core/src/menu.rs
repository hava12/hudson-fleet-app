//! 터미널 화면에 뜬 고르기 메뉴 읽기 (바로 답하기): Claude Code·Codex 가 허락을 묻거나 보기 질문을 띄우면,
//! 화면 아래쪽의 안내 줄("Enter to select · Esc to cancel" 등) 위로 보기(❯ 1. Yes …)와 질문·명령·설명을 읽어 낸다.
//!
//! 화면 모양은 Claude Code 2.1 전체 화면 모드에서 실제로 뜬 것을 따른다 (시험의 화면 참고):
//! - 보기 질문(AskUserQuestion): `☐ 머리` (질문이 여럿이면 `← ☐ A ☐ B ✔ Submit →`) · 질문 · `❯ 1. 보기` 와 그 아래 설명 줄 · `Type something.` · `Chat about this`
//! - 허락: 머리(`Bash command`, `Create file` …) · 설명 · `╌╌` 사이의 명령이나 파일 내용 · `Do you want to proceed?` · `❯ 1. Yes` … `No` (긴 보기는 다음 줄로 넘어감)
//! - 폴더 믿기: 번호 없는 보기 `❯ No, exit` / `Yes, I trust this folder`
//! - Codex: `› 1. Yes, proceed (y)` 처럼 고른 표시가 `›`

use serde::Serialize;

/// 보기 하나
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Opt {
    /// 1부터 (번호 없는 메뉴는 차례)
    pub n: usize,
    /// 화면에 적힌 그대로 (넘어간 줄은 이어 붙임)
    pub label: String,
    /// 보기 아래 설명 (보기 질문)
    pub desc: String,
    /// pick: 고르면 끝 · type: 고른 뒤 글을 적음 (Type something) · no: 거절 (뒤에 다르게 시킬 말을 넣을 수 있음) · chat: 대화로 답하기
    pub kind: String,
}

/// 화면에 뜬 메뉴
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Menu {
    /// permission(허락) · question(보기 질문) · trust(폴더 믿기) · choice(그 밖의 고르기)
    pub kind: String,
    /// 머리: 허락은 `Bash command`·`Create file` 같은 것, 보기 질문은 `☐` 뒤의 머리
    pub head: String,
    /// 질문 (보기 바로 위의 `?` 로 끝나는 줄)
    pub question: String,
    /// 설명 줄들 (머리·질문 빼고)
    pub detail: Vec<String>,
    /// `╌╌` 사이의 명령이나 파일 내용
    pub code: Vec<String>,
    /// 질문이 여럿일 때 탭들 (`Color`, `Season`, `Submit`)
    pub tabs: Vec<String>,
    pub options: Vec<Opt>,
    /// 지금 고른 보기 (0부터)
    pub selected: usize,
    /// 이 메뉴를 가리키는 값: 답할 때 화면의 메뉴가 그새 바뀌지 않았는지 본다
    pub sig: String,
}

/// 메뉴 안내 줄인지 (아래쪽 몇 줄에서 찾는다)
fn is_hint(l: &str) -> bool {
    let l = l.to_lowercase();
    // Antigravity(agy) 의 맨 아래 상태 줄 "esc to cancel      auto · Gemini …" 은 일하는 중에도 떠서 안내 줄이 아니다
    if l.trim_start().starts_with("esc to cancel") && l.contains("   ") {
        return false;
    }
    ["enter to select", "enter to confirm", "esc to cancel", "to navigate", "↑/↓ navigate", "enter continue", "press enter"].iter().any(|k| l.contains(k))
}

/// 가로줄인지 (─ 실선, ╌ 점선, ━·▔ 등)
fn is_rule(l: &str) -> bool {
    let t = l.trim();
    t.chars().count() >= 8 && t.chars().all(|c| matches!(c, '─' | '━' | '╌' | '┄' | '▔' | '═' | '-'))
}

fn is_dashed(l: &str) -> bool {
    let t = l.trim();
    t.chars().count() >= 8 && t.chars().all(|c| matches!(c, '╌' | '┄'))
}

fn indent(l: &str) -> usize {
    l.chars().take_while(|c| *c == ' ').count()
}

/// `❯ 1. Yes` · `  2. No` · `› 1. Yes, proceed (y)` → (고른 표시가 있나, 번호, 글, 글이 시작하는 칸)
fn numbered(l: &str) -> Option<(bool, usize, String, usize)> {
    let ind = indent(l);
    let rest: String = l.chars().skip(ind).collect();
    let (marked, rest2, mlen) = match rest.chars().next() {
        Some('❯' | '›' | '>') => {
            let after: String = rest.chars().skip(1).collect();
            let sp = after.chars().take_while(|c| *c == ' ').count();
            (true, after.chars().skip(sp).collect::<String>(), 1 + sp)
        }
        _ => (false, rest.clone(), 0),
    };
    let digits: String = rest2.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 2 {
        return None;
    }
    let after: String = rest2.chars().skip(digits.len()).collect();
    let text = after.strip_prefix(". ")?;
    let n: usize = digits.parse().ok()?;
    let text = text.trim().to_string();
    if text.is_empty() {
        return None;
    }
    // 고른 표시가 없는 줄은 표시 자리(2칸)만큼 더 들여 있다: 글 시작 칸은 같다
    let col = ind + mlen + digits.len() + 2;
    Some((marked, n, text, col))
}

fn opt_kind(label: &str) -> String {
    let l = label.to_lowercase();
    if l.starts_with("type something") {
        "type"
    } else if l.starts_with("chat about this") {
        "chat"
    } else if l == "no" || l.starts_with("no,") || l.starts_with("no ") {
        "no"
    } else {
        "pick"
    }
    .to_string()
}

/// FNV-1a: 메뉴를 가리키는 짧은 값
fn sig_of(parts: &[&str]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for p in parts {
        for b in p.as_bytes() {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
        h = (h ^ 0x1f).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// 안내 줄 없이 끝나는 답 확인 화면이면 그 끝(마지막 보기 다음 줄)
fn review_end(lines: &[&str]) -> Option<usize> {
    let last = (0..lines.len()).rev().find(|i| !lines[*i].trim().is_empty())?;
    numbered(lines[last])?;
    let lo = last.saturating_sub(6);
    if !(lo..=last).any(|i| numbered(lines[i]).is_some_and(|(m, ..)| m)) {
        return None;
    }
    let up = last.saturating_sub(24);
    (up..last).any(|i| lines[i].contains("✔ Submit") || lines[i].trim().to_lowercase().starts_with("review your answers")).then_some(last + 1)
}

/// 화면 글자(줄마다)에서 메뉴를 읽는다. 메뉴가 없으면 None
pub fn parse(screen: &str) -> Option<Menu> {
    let lines: Vec<&str> = screen.lines().collect();
    // 1. 안내 줄: 아래에서 글이 있는 4줄 안
    let mut hint = None;
    for (seen, i) in (0..lines.len()).rev().filter(|i| !lines[*i].trim().is_empty()).enumerate() {
        if seen >= 4 {
            break;
        }
        if is_hint(lines[i]) {
            hint = Some(i);
            break;
        }
    }
    // 안내 줄이 없는 메뉴: 질문이 여럿인 보기 질문의 마지막 "Review your answers" (맨 아래가 고른 표시가 있는 번호 보기)
    let f = match hint {
        Some(f) => f,
        None => review_end(&lines)?,
    };
    let footer = lines.get(f).map(|l| l.to_lowercase()).unwrap_or_default();
    let lo = f.saturating_sub(40);
    // 2. 번호 보기: 안내 줄 바로 위의 마지막 묶음 (1 부터 차례로)
    let mut first = None;
    {
        let mut want: Option<usize> = None;
        for i in (lo..f).rev() {
            if let Some((_, n, _, _)) = numbered(lines[i]) {
                match want {
                    None => want = Some(n),
                    Some(w) if n + 1 == w => want = Some(n),
                    Some(_) => break,
                }
                if n == 1 {
                    first = Some(i);
                    break;
                }
            }
        }
    }
    let mut options: Vec<Opt> = Vec::new();
    let mut marks: Vec<bool> = Vec::new();
    let mut extra: Vec<Vec<String>> = Vec::new();
    let top_of_options;
    if let Some(o1) = first {
        top_of_options = o1;
        let mut col = 0;
        for l in &lines[o1..f] {
            if let Some((m, n, text, c)) = numbered(l) {
                options.push(Opt { n, label: text, desc: String::new(), kind: String::new() });
                marks.push(m);
                extra.push(Vec::new());
                col = c;
            } else if l.trim().is_empty() || is_rule(l) || is_hint(l) {
                continue;
            } else if indent(l) >= col.saturating_sub(1)
                && let Some(e) = extra.last_mut()
            {
                e.push(l.trim().to_string());
            }
        }
    } else {
        // 번호 없는 보기 (폴더 믿기): 고른 표시 줄과, 그 위아래로 글 시작 칸이 같은 줄들
        let agy = footer.contains("↑/↓ navigate");
        let m = (lo..f).rev().find(|i| {
            let t = lines[*i].trim_start();
            (t.starts_with("❯ ") || t.starts_with("› ") || (agy && t.starts_with("> "))) && t.chars().count() > 2
        })?;
        let col = indent(lines[m]) + 2;
        let sib = |i: usize| -> bool {
            let l = lines[i];
            !l.trim().is_empty() && !is_rule(l) && (i == m || (indent(l) == col && !is_hint(l)))
        };
        let mut a = m;
        while a > lo && sib(a - 1) {
            a -= 1;
        }
        let mut b = m;
        while b + 1 < f && sib(b + 1) {
            b += 1;
        }
        top_of_options = a;
        for (k, i) in (a..=b).enumerate() {
            let t = lines[i].trim_start();
            let label = t.trim_start_matches(['❯', '›', '>']).trim().to_string();
            options.push(Opt { n: k + 1, label, desc: String::new(), kind: String::new() });
            marks.push(i == m);
            extra.push(Vec::new());
        }
    }
    if options.is_empty() {
        return None;
    }
    // 3. 보기 위: 위쪽 실선(─)까지, 길어야 16줄
    let mut top = top_of_options.saturating_sub(16);
    let mut above_rule = String::new();
    for i in (top..top_of_options).rev() {
        let l = lines[i];
        if is_rule(l) && !is_dashed(l) {
            top = i + 1;
            // agy: 실선 바로 위의 짧은 머리 줄 ("Command", "Edit file" …)
            if let Some(h) = lines[..i].iter().rev().find(|x| !x.trim().is_empty()) {
                let t = h.trim();
                if t.chars().count() <= 30 && !t.starts_with(['>', '●', '❯', '⏺', '└']) && !is_rule(t) {
                    above_rule = t.to_string();
                }
            }
            break;
        }
        let t = l.trim_start();
        // 대화 줄(⏺ 답, ❯ 내 말)을 만나면 거기까지
        if t.starts_with('⏺') || (t.starts_with("❯ ") && numbered(l).is_none()) {
            top = i + 1;
            break;
        }
    }
    let mut block: Vec<String> = Vec::new();
    let mut code: Vec<String> = Vec::new();
    let mut fenced = false;
    let mut agy_code = false;
    for l in &lines[top..top_of_options] {
        if is_dashed(l) {
            fenced = !fenced;
            continue;
        }
        // agy 허락: "Requesting permission for:" 아래 들여 쓴 줄들이 명령·파일
        if l.trim() == "Requesting permission for:" {
            agy_code = true;
            continue;
        }
        if agy_code {
            if l.starts_with("  ") && !l.trim().is_empty() {
                code.push(l.trim().to_string());
                continue;
            }
            if !l.trim().is_empty() {
                agy_code = false;
            }
        }
        if l.trim().is_empty() || is_rule(l) {
            continue;
        }
        if fenced {
            code.push(l.trim_end().trim_start_matches(' ').to_string());
        } else {
            block.push(l.trim().to_string());
        }
    }
    // 보기 질문의 탭 줄: ☐ Fruit · ← ☐ Color ☐ Season ✔ Submit →
    let mut tabs = Vec::new();
    let mut head = String::new();
    if let Some(p) = block.iter().position(|l| l.contains('☐') || l.contains('☒') || l.contains("✔ Submit")) {
        let t = block.remove(p);
        let t = t.replace(['←', '→'], " ");
        tabs = t.split(['☐', '☒', '✔']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        head = tabs.first().cloned().unwrap_or_default();
    }
    // 답 확인 화면: 질문은 "Review your answers", 나머지(● 질문 · → 답)는 설명으로
    let review = block.iter().position(|l| l.to_lowercase().starts_with("review your answers"));
    let qi = review.or_else(|| block.iter().rposition(|l| l.ends_with('?')));
    let question = match qi {
        Some(i) => block.remove(i),
        None => String::new(),
    };
    block.retain(|l| !l.starts_with("Tip:"));
    let all = format!("{} {} {}", block.join(" "), question, options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase();
    let kind = if all.contains("trust this folder") {
        "trust"
    } else if !tabs.is_empty() || footer.contains("enter to select") {
        "question"
    } else if question.starts_with("Do you want") || question.starts_with("Would you like") || footer.contains("tab to amend") || options[0].label.starts_with("Yes") {
        "permission"
    } else {
        "choice"
    };
    // 허락의 머리(`Bash command` 등)는 질문 위의 첫 줄. Codex 처럼 질문이 맨 위면 머리가 없다
    if head.is_empty() && kind == "permission" && !above_rule.is_empty() && footer.contains("↑/↓ navigate") {
        head = above_rule.clone();
    } else if head.is_empty() && kind == "permission" && qi.is_some_and(|i| i > 0) && !block.is_empty() {
        head = block.remove(0);
    }
    // 보기 아래 줄: 보기 질문은 설명, 그 밖은 넘어간 보기 글
    for (o, e) in options.iter_mut().zip(extra) {
        if e.is_empty() {
            continue;
        }
        if kind == "question" {
            o.desc = e.join(" ");
        } else {
            o.label = format!("{} {}", o.label, e.join(" "));
        }
    }
    for o in options.iter_mut() {
        o.kind = opt_kind(&o.label);
    }
    let selected = marks.iter().position(|m| *m).unwrap_or(0);
    let labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
    let mut parts = vec![kind, head.as_str(), question.as_str()];
    parts.extend(labels.iter());
    let code_join = code.join("\n");
    parts.push(&code_join);
    let sig = sig_of(&parts);
    Some(Menu { kind: kind.into(), head, question, detail: block, code, tabs, options, selected, sig })
}

#[cfg(test)]
mod tests {

    // Antigravity CLI 1.5.25 (agy) 에서 실제로 뜬 화면
    const AGY_PERM: &str = "\
────────────────────────────────────────────────────────────
> Use the shell to run exactly this command: rm nothing.txt

● Ran (rm nothing.txt) (ctrl+o to expand)

Command
────────────────────────────────────────────────────────────────────────────────────────────────────

Requesting permission for:
   rm nothing.txt

Run this command?
> 1. Yes, run command
  2. Yes, and always allow in this conversation for commands that start with 'rm nothing.txt'
  3. Yes, and always allow for commands that start with 'rm nothing.txt' (Persist to settings.json)
  4. No, cancel

  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command
esc to cancel                                                 accept-edits · Gemini 4 Hydrogen · low
";
    const AGY_TRUST: &str = "\
Accessing workspace:

/private/tmp/work

Do you trust the contents of this project?

Antigravity CLI requires permission to read, edit, and execute files here.

> Yes, I trust this folder
  No, exit

  ↑/↓ Navigate · enter Confirm
                                                                             Gemini 4 Hydrogen · low
";
    const AGY_WORKING: &str = "\
  Antigravity CLI 1.5.25
  Gemini 4 Hydrogen (Low)
────────────────────────────────────────────────────────────
> Reply with exactly the word PONG.
⣾  Generating...
└ Tip: Use /context to see what files are in the conversation.
────────────────────────────────────────────────────────────────────────────────────────────────────
> Auto mode: edits & safe commands auto-approved (shift+tab to cycle)
────────────────────────────────────────────────────────────────────────────────────────────────────
esc to cancel                                                         auto · Gemini 4 Hydrogen · low
";
    const AGY_IDLE: &str = "\
> Reply with exactly the word PONG.

  PONG

────────────────────────────────────────────────────────────────────────────────────────────────────
> Auto mode: edits & safe commands auto-approved (shift+tab to cycle)
────────────────────────────────────────────────────────────────────────────────────────────────────
? for shortcuts                                                       auto · Gemini 4 Hydrogen · low
";

    #[test]
    fn reads_agy_menus() {
        let m = parse(AGY_PERM).expect("허락 메뉴");
        assert_eq!(m.kind, "permission");
        assert_eq!(m.head, "Command");
        assert_eq!(m.question, "Run this command?");
        assert_eq!(m.code, ["rm nothing.txt"]);
        assert_eq!(m.options.len(), 4);
        assert_eq!(m.options[0].label, "Yes, run command");
        assert_eq!(m.options[3].label, "No, cancel");
        assert_eq!(m.options[3].kind, "no");
        assert_eq!(m.selected, 0);
        let t = parse(AGY_TRUST).expect("폴더 믿기");
        assert_eq!(t.kind, "trust");
        assert_eq!(t.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Yes, I trust this folder", "No, exit"]);
        assert_eq!(t.question, "Do you trust the contents of this project?");
        assert!(parse(AGY_WORKING).is_none(), "일하는 중의 '> 내 말'·'esc to cancel' 은 메뉴가 아니다");
        assert!(parse(AGY_IDLE).is_none());
    }

    use super::*;

    // Claude Code 2.1.333 전체 화면 모드에서 실제로 뜬 화면 (앞뒤 줄은 줄임)
    const ASK: &str = "\
❯ Use the AskUserQuestion tool exactly once to ask me which fruit I like
────────────────────────────────────────────────────────────────
 ☐ Fruit

Which fruit do you like?

❯ 1. Apple
     red and crunchy
  2. Banana
     soft and sweet
  3. Type something.
────────────────────────────────────────────────────────────────
  4. Chat about this

Enter to select · ↑/↓ to navigate · Esc to cancel";

    const ASK2: &str = "\
────────────────────────────────────────────────────────────────
←  ☐ Color  ☐ Season  ✔ Submit  →

What is your favorite color?

❯ 1. Red
     A bold, warm color
  2. Blue
     A cool, calm color
  3. Type something.
────────────────────────────────────────────────────────────────
  4. Chat about this

Enter to select · Tab/Arrow keys to navigate · Esc to cancel";

    const BASH: &str = "\
❯ Run exactly this shell command with the Bash tool and nothing else: /usr/bin/true hf-menu-lab

  Running /usr/bin/true with hf-menu-lab argument
  ⎿  $ /usr/bin/true hf-menu-lab

────────────────────────────────────────────────────────────────
 Bash command
 Tip: auto mode handles these prompts for you — choose \"switch to auto mode\" below
 Run /usr/bin/true with hf-menu-lab argument
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 /usr/bin/true hf-menu-lab
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 This command requires approval

 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don’t ask again for: /usr/bin/true hf-menu-lab *
   3. Yes, and switch to auto mode · auto mode handles these prompts for you
   4. No

 Esc to cancel · Tab to amend";

    const WRITE: &str = "\
⏺ Write(menu-lab-tmp.txt)

────────────────────────────────────────────────────────────────
 Create file
 menu-lab-tmp.txt
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
  1 hi
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 Do you want to create menu-lab-tmp.txt?
 ❯ 1. Yes
   2. Yes, and switch to accept edits (auto-approve file edits and common file commands) for this
      session (shift+tab)
   3. No

 Esc to cancel · Tab to amend";

    const TRUST: &str = "\
────────────────────────────────────────────────────────────────
 Accessing workspace:

 /Users/someone/dev/project

 Quick safety check: Is this a project you created or one you trust? (Like your own code, a
 well-known open source project, or work from your team). If not, take a moment to review what's in
 this folder first.

 Claude Code'll be able to read, edit, and execute files here.

 Security guide

   No, exit
 ❯ Yes, I trust this folder

 Enter to confirm · Esc to cancel";

    const CODEX: &str = "\
Would you like to run the following command?

  $ npm run build

› 1. Yes, proceed (y)
  2. Yes, and don't ask again for this command (a)
  3. No, and tell Codex what to do differently (esc)

Press enter to confirm or esc to cancel";

    // 질문 두 개에 다 답한 뒤 (안내 줄이 없다)
    const REVIEW: &str = "\
────────────────────────────────────────────────────────────────
←  ☒ Color  ☒ Season  ✔ Submit  →

Review your answers

 ● What is your favorite color?
   → Blue
 ● What is your favorite season?
   → Summer

❯ 1. Submit answers
  2. Cancel
";

    #[test]
    fn reads_the_review_screen_without_hint_line() {
        let m = parse(REVIEW).unwrap();
        assert_eq!(m.kind, "question");
        assert_eq!(m.question, "Review your answers");
        assert_eq!(m.detail, vec!["● What is your favorite color?", "→ Blue", "● What is your favorite season?", "→ Summer"]);
        assert_eq!(m.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), vec!["Submit answers", "Cancel"]);
        // 대화 끝에 번호 목록이 있어도 메뉴가 아니다
        assert!(parse("⏺ 할 일:\n  1. 빌드\n  2. 배포\n").is_none());
    }

    // 앱의 기존 시험에 있던 Codex 화면
    const CODEX_TRUST: &str = "› 1. Trust and continue\n  2. Back\n\n  enter continue · esc back\n";
    const CODEX_MKDIR: &str = "  $ mkdir /x\n› 1. Yes, proceed (y)\n  2. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n";

    #[test]
    fn reads_other_codex_menus() {
        let m = parse(CODEX_TRUST).unwrap();
        assert_eq!(m.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), vec!["Trust and continue", "Back"]);
        let m = parse(CODEX_MKDIR).unwrap();
        assert_eq!(m.kind, "permission");
        assert_eq!(m.detail, vec!["$ mkdir /x"]);
        assert_eq!(m.options[1].kind, "no");
        // 대화 글 속 비슷한 말은 메뉴가 아니다
        assert!(parse("⏺ (press Esc to cancel in menus)\n\n\n1\n2\n3\n4\n5\n6\n❯ Try \"fix lint\"\n⏵⏵ auto mode on (shift+tab to cycle)").is_none());
    }

    const IDLE: &str = "\
⏺ 배포할게요.
────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────
  ⏸ manual mode on · ? for shortcuts";

    #[test]
    fn reads_a_question_with_descriptions() {
        let m = parse(ASK).unwrap();
        assert_eq!(m.kind, "question");
        assert_eq!(m.head, "Fruit");
        assert_eq!(m.question, "Which fruit do you like?");
        let l: Vec<_> = m.options.iter().map(|o| (o.label.as_str(), o.desc.as_str(), o.kind.as_str())).collect();
        assert_eq!(l, vec![("Apple", "red and crunchy", "pick"), ("Banana", "soft and sweet", "pick"), ("Type something.", "", "type"), ("Chat about this", "", "chat")]);
        assert_eq!(m.selected, 0);
        assert!(m.tabs == vec!["Fruit".to_string()]);
    }

    #[test]
    fn reads_tabs_of_several_questions() {
        let m = parse(ASK2).unwrap();
        assert_eq!(m.kind, "question");
        assert_eq!(m.tabs, vec!["Color", "Season", "Submit"]);
        assert_eq!(m.question, "What is your favorite color?");
        assert_eq!(m.options[1].label, "Blue");
        assert_eq!(m.options[1].desc, "A cool, calm color");
    }

    #[test]
    fn reads_a_command_permission() {
        let m = parse(BASH).unwrap();
        assert_eq!(m.kind, "permission");
        assert_eq!(m.head, "Bash command");
        assert_eq!(m.question, "Do you want to proceed?");
        assert_eq!(m.code, vec!["/usr/bin/true hf-menu-lab"]);
        assert!(m.detail.contains(&"Run /usr/bin/true with hf-menu-lab argument".to_string()), "{:?}", m.detail);
        assert!(!m.detail.iter().any(|d| d.starts_with("Tip:")));
        assert_eq!(m.options.len(), 4);
        assert_eq!(m.options[1].label, "Yes, and don’t ask again for: /usr/bin/true hf-menu-lab *");
        assert_eq!(m.options[3].kind, "no");
        assert_eq!(m.selected, 0);
    }

    #[test]
    fn joins_wrapped_option_text() {
        let m = parse(WRITE).unwrap();
        assert_eq!(m.kind, "permission");
        assert_eq!(m.head, "Create file");
        assert_eq!(m.detail, vec!["menu-lab-tmp.txt"]);
        assert_eq!(m.code, vec!["1 hi"]);
        assert_eq!(m.options[1].label, "Yes, and switch to accept edits (auto-approve file edits and common file commands) for this session (shift+tab)");
        assert_eq!(m.options.len(), 3);
    }

    #[test]
    fn reads_options_without_numbers() {
        let m = parse(TRUST).unwrap();
        assert_eq!(m.kind, "trust");
        let l: Vec<_> = m.options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(l, vec!["No, exit", "Yes, I trust this folder"]);
        assert_eq!(m.selected, 1);
    }

    #[test]
    fn reads_codex_approval() {
        let m = parse(CODEX).unwrap();
        assert_eq!(m.kind, "permission");
        assert_eq!(m.question, "Would you like to run the following command?");
        assert_eq!(m.detail, vec!["$ npm run build"]);
        assert_eq!(m.options[2].kind, "no");
        assert_eq!(m.selected, 0);
    }

    #[test]
    fn no_menu_when_idle_and_sig_follows_the_menu() {
        assert!(parse(IDLE).is_none());
        assert!(parse("").is_none());
        let a = parse(ASK).unwrap();
        // 고른 보기만 바뀌면 같은 메뉴, 보기가 바뀌면 다른 메뉴
        let moved = ASK.replace("❯ 1. Apple", "  1. Apple").replace("  2. Banana", "❯ 2. Banana");
        let b = parse(&moved).unwrap();
        assert_eq!(b.selected, 1);
        assert_eq!(a.sig, b.sig);
        assert_ne!(a.sig, parse(ASK2).unwrap().sig);
    }
}
