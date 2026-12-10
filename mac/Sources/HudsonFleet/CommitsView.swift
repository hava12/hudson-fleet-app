// 프로젝트 화면의 "커밋 기록": 코드 폴더 저장소의 나무 그림(모든 브랜치 최근 커밋, 가지·합쳐짐) 과 세션이 올린 push 목록.
// 서버 GET /api/project-commits?id= (graph.rows 마다 lane·pass·ins·outs — 줄 하나의 위·아래 반쪽에 그릴 선, 세션이 올린 커밋은 push)
import SwiftUI

/// 나무 그림의 줄 색 (줄 번호를 돌려 씀)
private let laneColors: [Color] = [
    .dyn(0x2563EB, 0x7CA6FF), .dyn(0x16A34A, 0x5BD68A), .dyn(0xD97706, 0xF5B451), .dyn(0x9333EA, 0xC084FC),
    .dyn(0xDB2777, 0xF472B6), .dyn(0x0891B2, 0x5ED3EA), .dyn(0x65A30D, 0xA3E635), .dyn(0xDC2626, 0xF87171),
]
private func laneColor(_ i: Int) -> Color { laneColors[((i % laneColors.count) + laneColors.count) % laneColors.count] }

struct CommitsView: View {
    @EnvironmentObject var wb: WB
    @ObservedObject var m: ProjectModel
    let rowH: CGFloat = 26
    let laneW: CGFloat = 14

    var body: some View {
        if let c = m.commits {
            let all = c.list("pushes")
            let mine = all.filter { $0["mine"] as? Bool != false }
            let shared = c.list("shared")
            let rel = c.str("rel") ?? ""
            let g = c.dict("graph")
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    Picker("", selection: $m.commitTab) {
                        Text("나무 그림").tag("tree")
                        Text(mine.isEmpty ? "세션이 올린 push" : "세션이 올린 push \(mine.count)").tag("push")
                    }
                    .pickerStyle(.segmented).labelsHidden().fixedSize()
                    if let r = g?.str("repo") ?? c.str("folder") { Text(rel.isEmpty ? r : "\(r)/\(rel)").font(.system(size: 11.5, design: .monospaced)).foregroundStyle(Color.uiInk3).lineLimit(1).truncationMode(.head) }
                }
                if !shared.isEmpty || !rel.isEmpty { sharedNote(shared, rel: rel) }
                if m.commitTab == "tree" {
                    tree(g)
                } else {
                    if !shared.isEmpty {
                        Picker("", selection: $m.commitScope) {
                            Text("이 프로젝트 \(mine.count)").tag("mine")
                            Text("저장소 전체 \(all.count)").tag("all")
                        }
                        .pickerStyle(.segmented).labelsHidden().fixedSize()
                    }
                    pushList(shared.isEmpty || m.commitScope == "mine" ? mine : all, rel: rel)
                }
            }
        } else {
            Text("불러오는 중…").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        }
    }

    /// 같은 저장소를 쓰는 프로젝트와 가르는 기준
    func sharedNote(_ shared: [[String: Any]], rel: String) -> some View {
        let names = shared.map { s in (s.str("name") ?? "") + ((s.str("rel") ?? "").isEmpty ? "" : " (\(s.str("rel") ?? ""))") }.joined(separator: " · ")
        let how = !rel.isEmpty ? "하위 폴더 \(rel) 안 파일을 바꾼 커밋만 이 프로젝트 것으로 봐요."
            : "push 할 때 세션이 하던 작업의 프로젝트로 나눠요. 어느 쪽인지 모르면 이 프로젝트에도 보여요."
        return VStack(alignment: .leading, spacing: 2) {
            if !shared.isEmpty { Text("이 저장소를 함께 쓰는 프로젝트: \(names)").font(.system(size: 12, weight: .semibold)).foregroundStyle(Color.uiInk2) }
            Text(how).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    /// 다른 프로젝트 것일 때 붙일 이름
    func otherLabel(_ p: [String: Any], rel: String) -> String? {
        guard p["mine"] as? Bool == false else { return nil }
        return p.dict("owner")?.str("name") ?? (rel.isEmpty ? "다른 프로젝트" : "이 폴더 밖")
    }

    // ── 나무 그림 ──

    @ViewBuilder func tree(_ g: [String: Any]?) -> some View {
        let rows = g?.list("rows") ?? []
        if g == nil {
            Text("코드 폴더를 정하면 그 저장소의 커밋을 나무 그림으로 보여 줘요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        } else if rows.isEmpty {
            Text(g?.str("error") ?? "커밋이 아직 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        } else {
            let lanes = max(1, g?.int("lanes") ?? 1)
            let gw = CGFloat(min(lanes, 12)) * laneW + 10
            let count = { (w: String) in rows.filter { ($0.str("who") ?? "outside") == w }.count }
            let mineN = rows.filter { isMine($0) }.count
            HStack(spacing: 12) {
                Picker("", selection: $m.treeFilter) {
                    Text("모두 \(rows.count)").tag("all")
                    Text("이 프로젝트 \(mineN)").tag("mine")
                    Text("세션 밖 \(count("outside"))").tag("outside")
                }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
                FlowLayout(spacing: 12) {
                    ForEach(whoKinds, id: \.0) { k in
                        let n = count(k.0)
                        if n > 0 { HStack(spacing: 5) { whoMark(k.0).frame(width: 12, height: 12); Text("\(k.1) \(n)") }.help(k.2) }
                    }
                }
                .font(.system(size: 11.5)).foregroundStyle(Color.uiInk2)
            }
            VStack(alignment: .leading, spacing: 0) {
                ForEach(rows.indices, id: \.self) { i in
                    let r = rows[i]
                    HStack(spacing: 8) {
                        graphCell(r).frame(width: gw, height: rowH)
                        commitLine(r)
                    }
                    .frame(height: rowH)
                    .opacity(passes(r) ? 1 : 0.22)
                }
            }
            .padding(.vertical, 4)
            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
            if g?["more"] as? Bool == true { Text("최근 \(rows.count)개만 보여요").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3) }
        }
    }

    /// 커밋 출처: (값, 이름, 설명). 서버 graph.rows 의 who
    let whoKinds: [(String, String, String)] = [
        ("this", "이 프로젝트", "이 프로젝트 작업을 하던 세션이 올린 커밋"),
        ("other", "다른 프로젝트", "이 저장소를 함께 쓰는 다른 프로젝트의 세션이 올린 커밋"),
        ("session", "프로젝트 없는 세션", "세션이 올렸지만 어느 프로젝트 작업인지 모르는 커밋"),
        ("claude", "Claude (세션 모름)", "커밋 끝에 Claude 표시가 있지만 세션 push 기록이 없는 커밋 (다른 컴퓨터·세션 밖에서 올림)"),
        ("outside", "세션 밖", "사람이 직접, 다른 도구, GitHub 웹에서 생긴 커밋"),
    ]
    func isMine(_ r: [String: Any]) -> Bool { r.dict("push")?["mine"] as? Bool == true }
    func passes(_ r: [String: Any]) -> Bool {
        switch m.treeFilter {
        case "mine": return isMine(r)
        case "outside": return (r.str("who") ?? "outside") == "outside"
        default: return true
        }
    }
    /// 출처 표시 (설명 줄의 작은 그림)
    @ViewBuilder func whoMark(_ w: String) -> some View {
        switch w {
        case "this", "session", "other": Circle().strokeBorder(Color.uiInk2, lineWidth: 2).padding(1.5)
        case "claude": Rectangle().fill(Color.uiInk2).frame(width: 7.5, height: 7.5).rotationEffect(.degrees(45))
        default: Circle().fill(Color.uiInk2).padding(2.5)
        }
    }

    /// 줄 하나의 그림: 지나가는 줄은 위에서 아래까지, 들어오는 줄은 위 → 점, 나가는 줄은 점 → 아래
    func graphCell(_ r: [String: Any]) -> some View {
        let lane = r.int("lane") ?? 0
        let pass = r["pass"] as? [Int] ?? []
        let ins = r["ins"] as? [Int] ?? []
        let outs = r["outs"] as? [Int] ?? []
        let who = r.str("who") ?? (r.dict("push") != nil ? "session" : "outside")
        return Canvas { ctx, size in
            let h = size.height, mid = h / 2
            func x(_ l: Int) -> CGFloat { 9 + CGFloat(l) * laneW }
            for j in pass {
                var p = Path(); p.move(to: CGPoint(x: x(j), y: 0)); p.addLine(to: CGPoint(x: x(j), y: h))
                ctx.stroke(p, with: .color(laneColor(j)), lineWidth: 2)
            }
            for j in ins {
                var p = Path(); p.move(to: CGPoint(x: x(j), y: 0))
                p.addCurve(to: CGPoint(x: x(lane), y: mid), control1: CGPoint(x: x(j), y: mid * 0.6), control2: CGPoint(x: x(lane), y: mid * 0.4))
                ctx.stroke(p, with: .color(laneColor(j)), lineWidth: 2)
            }
            for k in outs {
                var p = Path(); p.move(to: CGPoint(x: x(lane), y: mid))
                p.addCurve(to: CGPoint(x: x(k), y: h), control1: CGPoint(x: x(lane), y: mid + (h - mid) * 0.6), control2: CGPoint(x: x(k), y: mid + (h - mid) * 0.4))
                ctx.stroke(p, with: .color(laneColor(k)), lineWidth: 2)
            }
            let dot = CGRect(x: x(lane) - 4.5, y: mid - 4.5, width: 9, height: 9)
            switch who {
            case "this", "session", "other":
                // 세션이 올린 커밋: 속이 빈 고리
                ctx.fill(Path(ellipseIn: dot), with: .color(Color.uiPanel))
                ctx.stroke(Path(ellipseIn: dot.insetBy(dx: 0.5, dy: 0.5)), with: .color(laneColor(lane)), lineWidth: 2.2)
            case "claude":
                // Claude 표시만 있는 커밋: 마름모
                var d = Path()
                d.move(to: CGPoint(x: x(lane), y: mid - 5.5)); d.addLine(to: CGPoint(x: x(lane) + 5.5, y: mid))
                d.addLine(to: CGPoint(x: x(lane), y: mid + 5.5)); d.addLine(to: CGPoint(x: x(lane) - 5.5, y: mid)); d.closeSubpath()
                ctx.fill(d, with: .color(laneColor(lane)))
            default:
                // 세션 밖: 작은 점
                ctx.fill(Path(ellipseIn: dot.insetBy(dx: 1, dy: 1)), with: .color(laneColor(lane)))
            }
        }
    }

    func commitLine(_ r: [String: Any]) -> some View {
        HStack(spacing: 6) {
            Text(r.str("short") ?? "").font(.system(size: 11.5, design: .monospaced)).foregroundStyle(Color.uiInk3)
            ForEach(Array((r.list("refs")).enumerated()), id: \.offset) { _, x in refPill(x) }
            Text(r.str("subject") ?? "").font(.system(size: 12.5)).lineLimit(1).truncationMode(.tail)
                .help(r.str("subject") ?? "")
            if (r.str("who") ?? "") == "claude" {
                Text("Claude").font(.system(size: 11)).padding(.horizontal, 6).padding(.vertical, 1).background(Color.uiChip, in: Capsule()).foregroundStyle(Color.uiInk2)
                    .help("커밋 끝에 Claude 표시가 있지만 어느 세션이 올렸는지 모름")
            }
            if let p = r.dict("push") {
                if (r.str("who") ?? "") == "session" {
                    Text("프로젝트 없음").font(.system(size: 11)).foregroundStyle(Color.uiInk3).help("이 세션이 어느 프로젝트 작업을 하던 중인지 기록이 없어요")
                }
                if let other = otherLabel(p, rel: "") {
                    Text(other).font(.system(size: 11)).lineLimit(1)
                        .padding(.horizontal, 6).padding(.vertical, 1).background(Color.uiChip, in: Capsule()).foregroundStyle(Color.uiInk2)
                        .help("다른 프로젝트의 세션이 올린 커밋")
                } else {
                    Button { if let sid = p.str("sid") { wb.openWeb(tagDevice("#session-\(sid)", m.device)) } } label: {
                        Text(p.str("title").flatMap { $0.isEmpty ? nil : $0 } ?? "세션").font(.system(size: 11)).lineLimit(1)
                            .padding(.horizontal, 6).padding(.vertical, 1).background(Color.workBg, in: Capsule()).foregroundStyle(Color.workInk)
                    }
                    .buttonStyle(.plain).help("이 커밋을 올린 세션 열기")
                }
            }
            Spacer(minLength: 8)
            Text("\(r.str("author") ?? "") · \(ago(r.str("at")))").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).lineLimit(1).fixedSize()
        }
        .padding(.trailing, 10)
        .opacity(r.dict("push")?["mine"] as? Bool == false ? 0.45 : 1)
    }

    func refPill(_ x: [String: Any]) -> some View {
        let kind = x.str("kind") ?? "branch"
        let (bg, ink): (Color, Color) = kind == "tag" ? (.dyn(0xFEF3C7, 0xF59E0B, 1, 0.18), .dyn(0x92400E, 0xFCD34D))
            : kind == "remote" ? (Color.uiChip, Color.uiInk2)
            : (.dyn(0xDBEAFE, 0x3B82F6, 1, 0.2), .dyn(0x1D4ED8, 0x93C5FD))
        return Text(kind == "head" ? "● \(x.str("name") ?? "")" : (x.str("name") ?? "")).font(.system(size: 11, weight: kind == "head" ? .semibold : .regular)).lineLimit(1)
            .padding(.horizontal, 5).padding(.vertical, 1).background(bg, in: RoundedRectangle(cornerRadius: 4)).foregroundStyle(ink)
    }

    // ── 세션이 올린 push ──

    @ViewBuilder func pushList(_ pushes: [[String: Any]], rel: String) -> some View {
        if pushes.isEmpty {
            Text("세션이 이 저장소에 올린 push 가 아직 없어요. 세션에서 git push 하면 1분 안에 여기에 남아요 (지난 90일 치도 찾아 둬요).")
                .font(.system(size: 12.5)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
        } else {
            VStack(alignment: .leading, spacing: 8) { ForEach(pushes.indices, id: \.self) { i in pushCard(pushes[i], rel: rel) } }
        }
    }

    func pushCard(_ p: [String: Any], rel: String) -> some View {
        let commits = p.list("commits")
        let tasks = p.list("tasks")
        let web = p.str("web")
        return VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 8) {
                Text(p.str("ref") ?? "").font(.system(size: 12, weight: .semibold, design: .monospaced))
                    .padding(.horizontal, 6).padding(.vertical, 1).background(Color.dyn(0xDBEAFE, 0x3B82F6, 1, 0.2), in: RoundedRectangle(cornerRadius: 4)).foregroundStyle(Color.dyn(0x1D4ED8, 0x93C5FD))
                Text((p.str("old") ?? "").isEmpty ? "새 브랜치 · 커밋 \(commits.count)개" : "커밋 \(commits.count)개").font(.system(size: 12.5, weight: .semibold))
                if let sid = p.str("sid") {
                    Button { wb.openWeb(tagDevice("#session-\(sid)", m.device)) } label: {
                        Text(p.str("title").flatMap { $0.isEmpty ? nil : $0 } ?? String(sid.prefix(8))).font(.system(size: 11.5)).lineLimit(1)
                            .padding(.horizontal, 7).padding(.vertical, 1).background(Color.workBg, in: Capsule()).foregroundStyle(Color.workInk)
                    }
                    .buttonStyle(.plain).help("이 push 를 한 세션 열기")
                }
                if let other = otherLabel(p, rel: rel) {
                    Text(other).font(.system(size: 11.5)).lineLimit(1)
                        .padding(.horizontal, 7).padding(.vertical, 1).background(Color.uiChip, in: Capsule()).foregroundStyle(Color.uiInk2)
                        .help("이 프로젝트가 아닌 것으로 본 push")
                }
                Spacer()
                Text(ago(p.str("ts"))).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
                if let w = web, let u = URL(string: w + "/commits/" + (p.str("ref") ?? "")) { Link("GitHub", destination: u).font(.system(size: 11.5)) }
            }
            ForEach(Array(commits.prefix(6).enumerated()), id: \.offset) { _, c in
                HStack(spacing: 6) {
                    if let w = web, let sha = c.str("sha"), let u = URL(string: "\(w)/commit/\(sha)") {
                        Link(c.str("short") ?? "", destination: u).font(.system(size: 11.5, design: .monospaced))
                    } else {
                        Text(c.str("short") ?? "").font(.system(size: 11.5, design: .monospaced)).foregroundStyle(Color.uiInk3)
                    }
                    Text(c.str("subject") ?? "").font(.system(size: 12.5)).lineLimit(1)
                }
            }
            if commits.count > 6 { Text("외 \(commits.count - 6)개").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3) }
            if !tasks.isEmpty {
                FlowLayout(spacing: 4) {
                    ForEach(Array(tasks.enumerated()), id: \.offset) { _, t in
                        Button { if let n = t.int("id") { wb.openWeb(tagDevice("#task-\(n)", m.device)) } } label: {
                            Text("#\(t.int("id") ?? 0) \(t.str("text") ?? "")").font(.system(size: 11)).lineLimit(1)
                                .padding(.horizontal, 6).padding(.vertical, 2).background(Color.uiChip, in: RoundedRectangle(cornerRadius: 5)).foregroundStyle(Color.uiInk2)
                        }
                        .buttonStyle(.plain).help("이때 한 작업")
                    }
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
        .opacity(p["mine"] as? Bool == false ? 0.6 : 1)
    }

    /// ISO 시각 → "3분 전" · "어제" · "12월 3일"
    func ago(_ iso: String?) -> String {
        guard let iso, let d = ISO8601DateFormatter().date(from: iso) else { return "" }
        let s = -d.timeIntervalSinceNow
        if s < 60 { return "방금" }
        if s < 3600 { return "\(Int(s / 60))분 전" }
        if s < 86400 { return "\(Int(s / 3600))시간 전" }
        if s < 86400 * 2 { return "어제" }
        if s < 86400 * 7 { return "\(Int(s / 86400))일 전" }
        let f = DateFormatter(); f.locale = Locale(identifier: "ko_KR"); f.dateFormat = "M월 d일"
        return f.string(from: d)
    }
}
