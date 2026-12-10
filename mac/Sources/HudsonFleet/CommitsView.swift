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
            let pushes = c.list("pushes")
            let g = c.dict("graph")
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    Picker("", selection: $m.commitTab) {
                        Text("나무 그림").tag("tree")
                        Text(pushes.isEmpty ? "세션이 올린 push" : "세션이 올린 push \(pushes.count)").tag("push")
                    }
                    .pickerStyle(.segmented).labelsHidden().fixedSize()
                    if let r = g?.str("repo") ?? c.str("folder") { Text(r).font(.system(size: 11.5, design: .monospaced)).foregroundStyle(Color.uiInk3).lineLimit(1).truncationMode(.head) }
                }
                if m.commitTab == "tree" { tree(g) } else { pushList(pushes) }
            }
        } else {
            Text("불러오는 중…").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        }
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
            VStack(alignment: .leading, spacing: 0) {
                ForEach(rows.indices, id: \.self) { i in
                    let r = rows[i]
                    HStack(spacing: 8) {
                        graphCell(r).frame(width: gw, height: rowH)
                        commitLine(r)
                    }
                    .frame(height: rowH)
                }
            }
            .padding(.vertical, 4)
            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
            HStack(spacing: 14) {
                HStack(spacing: 5) { Circle().strokeBorder(Color.uiInk2, lineWidth: 2).background(Circle().fill(Color.uiPanel)).frame(width: 10, height: 10); Text("세션이 올린 커밋") }
                if g?["more"] as? Bool == true { Text("최근 \(rows.count)개만 보여요") }
            }
            .font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
        }
    }

    /// 줄 하나의 그림: 지나가는 줄은 위에서 아래까지, 들어오는 줄은 위 → 점, 나가는 줄은 점 → 아래
    func graphCell(_ r: [String: Any]) -> some View {
        let lane = r.int("lane") ?? 0
        let pass = r["pass"] as? [Int] ?? []
        let ins = r["ins"] as? [Int] ?? []
        let outs = r["outs"] as? [Int] ?? []
        let pushed = r.dict("push") != nil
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
            if pushed {
                // 세션이 올린 커밋: 속이 빈 고리
                ctx.fill(Path(ellipseIn: dot), with: .color(Color.uiPanel))
                ctx.stroke(Path(ellipseIn: dot.insetBy(dx: 0.5, dy: 0.5)), with: .color(laneColor(lane)), lineWidth: 2.2)
            } else {
                ctx.fill(Path(ellipseIn: dot), with: .color(laneColor(lane)))
            }
        }
    }

    func commitLine(_ r: [String: Any]) -> some View {
        HStack(spacing: 6) {
            Text(r.str("short") ?? "").font(.system(size: 11.5, design: .monospaced)).foregroundStyle(Color.uiInk3)
            ForEach(Array((r.list("refs")).enumerated()), id: \.offset) { _, x in refPill(x) }
            Text(r.str("subject") ?? "").font(.system(size: 12.5)).lineLimit(1).truncationMode(.tail)
                .help(r.str("subject") ?? "")
            if let p = r.dict("push") {
                Button { if let sid = p.str("sid") { wb.openWeb(tagDevice("#session-\(sid)", m.device)) } } label: {
                    Text(p.str("title").flatMap { $0.isEmpty ? nil : $0 } ?? "세션").font(.system(size: 11)).lineLimit(1)
                        .padding(.horizontal, 6).padding(.vertical, 1).background(Color.workBg, in: Capsule()).foregroundStyle(Color.workInk)
                }
                .buttonStyle(.plain).help("이 커밋을 올린 세션 열기")
            }
            Spacer(minLength: 8)
            Text("\(r.str("author") ?? "") · \(ago(r.str("at")))").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).lineLimit(1).fixedSize()
        }
        .padding(.trailing, 10)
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

    @ViewBuilder func pushList(_ pushes: [[String: Any]]) -> some View {
        if pushes.isEmpty {
            Text("세션이 이 저장소에 올린 push 가 아직 없어요. 세션에서 git push 하면 1분 안에 여기에 남아요 (지난 90일 치도 찾아 둬요).")
                .font(.system(size: 12.5)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
        } else {
            VStack(alignment: .leading, spacing: 8) { ForEach(pushes.indices, id: \.self) { i in pushCard(pushes[i]) } }
        }
    }

    func pushCard(_ p: [String: Any]) -> some View {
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
