// 프로젝트 구조도의 큰 그림 둘 — 네이티브 (웹 fleet.js 의 sysSvg·erdSvg 와 같은 놓는 법)
// 시스템 구성도: C4 컨테이너 그림 모양. 배치 영역(점선 경계) 안에 구성요소 상자 (사람·DB 원통·바깥 시스템 회색·나머지 파란 상자),
//               부르는 쪽 → 불리는 쪽 화살표와 잇는 방법. 고르면 그 상자와 이어진 선만 도드라진다.
// 데이터 구조: 까마귀발 표기 ERD. 부모 테이블이 왼쪽, 자식이 오른쪽 층, 관계가 없는 테이블은 아래에.
// 둘 다 [−]·[+]·[맞춤] 과 오므리기로 크기를 바꾸고, 상자를 누르면 오른쪽 자세히.
import AppKit
import SwiftUI
import WebKit

// MARK: - 글자 폭

func textW(_ s: String, _ f: NSFont) -> CGFloat { (s as NSString).size(withAttributes: [.font: f]).width }

/// 낱말 단위로 줄을 나누고 maxLines 를 넘으면 끝에 … (한 낱말이 너무 길면 글자 단위로)
func wrapLines(_ str: String, _ f: NSFont, _ maxW: CGFloat, _ maxLines: Int) -> [String] {
    var lines: [String] = []
    var cur = ""
    for w in str.split(whereSeparator: \.isWhitespace).map(String.init) {
        let next = cur.isEmpty ? w : "\(cur) \(w)"
        if textW(next, f) <= maxW { cur = next; continue }
        if !cur.isEmpty { lines.append(cur) }
        cur = ""
        var piece = ""
        for ch in w {
            if textW(piece + String(ch), f) > maxW, !piece.isEmpty { lines.append(piece); piece = "" }
            piece.append(ch)
        }
        cur = piece
    }
    if !cur.isEmpty { lines.append(cur) }
    if lines.count > maxLines {
        var keep = Array(lines.prefix(maxLines))
        var last = keep[maxLines - 1]
        while !last.isEmpty, textW(last + "…", f) > maxW { last.removeLast() }
        keep[maxLines - 1] = last + "…"
        return keep
    }
    return lines
}

// MARK: - 크기 바꾸기 (배율은 그림마다 기억)

@MainActor final class ZoomState: ObservableObject {
    @Published var zoom: [String: CGFloat] = [:]
    /// 그림 칸의 폭 ([맞춤] 에 씀) · 방금 복사한 것 (단추 글자를 잠깐 바꿈)
    var width: CGFloat = 800
    @Published var copied: String?
    var fitted: Set<String> = []
}

struct ZoomControls: View {
    @ObservedObject var z: ZoomState
    let key: String
    let fit: () -> Void
    var body: some View {
        let cur = z.zoom[key] ?? 1
        HStack(spacing: 4) {
            Button("−") { z.zoom[key] = max(0.3, cur - 0.1) }.controlSize(.small)
            Text("\(Int((cur * 100).rounded()))%").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).frame(width: 40)
            Button("+") { z.zoom[key] = min(2, cur + 0.1) }.controlSize(.small)
            Button("맞춤", action: fit).controlSize(.small)
        }
    }
}

/// 그림을 배율대로 키워 두 방향으로 스크롤. 처음 한 번은 폭에 맞춘다 (50%~100%)
struct ZoomBox<C: View>: View {
    @ObservedObject var z: ZoomState
    let key: String
    let W: CGFloat
    let H: CGFloat
    @ViewBuilder let content: () -> C
    @GestureState private var pinch: CGFloat = 1

    var body: some View {
        let s = (z.zoom[key] ?? 1) * pinch
        GeometryReader { g in
            ScrollView([.horizontal, .vertical]) {
                content()
                    .frame(width: W, height: H, alignment: .topLeading)
                    .scaleEffect(s, anchor: .topLeading)
                    .frame(width: W * s, height: H * s, alignment: .topLeading)
            }
            .onAppear {
                z.width = g.size.width
                if !z.fitted.contains(key) { z.fitted.insert(key); z.zoom[key] = max(0.5, min(1, (g.size.width - 4) / W)) }
            }
            .onChange(of: g.size.width) { _, w in z.width = w }
        }
        .frame(height: min(max(H * (z.zoom[key] ?? 1) + 16, 200), 720))
        .background(Color.dyn(0xFBFBFC, 0x18191B), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.uiLine))
        .gesture(MagnificationGesture().updating($pinch) { v, st, _ in st = v }.onEnded { v in z.zoom[key] = max(0.3, min(2, (z.zoom[key] ?? 1) * v)) })
    }
}

// MARK: - 시스템 구성도

let sysKindName = ["person": "사람", "client": "화면·앱", "web": "웹 서버", "api": "API", "service": "서비스", "worker": "백그라운드", "cli": "명령줄", "db": "데이터베이스", "cache": "캐시", "queue": "큐", "storage": "파일 저장소", "external": "바깥 시스템"]
let zoneKindName = ["user": "사용자 쪽", "device": "기기", "server": "서버", "cloud": "클라우드", "external": "바깥"]

func sysKind(_ c: [String: Any], layerName: String) -> String {
    if let k = c.str("kind") { return k }
    let t = "\(c.str("name") ?? "") \(c.str("tech") ?? "") \(c.str("desc") ?? "")".lowercased()
    let ln = layerName.lowercased()
    let has = { (s: String, re: String) in s.range(of: re, options: .regularExpression) != nil }
    if has(t, "redis|memcache|캐시") { return "cache" }
    if has(t, "sqlite|postgres|mysql|maria|mongo|dynamo|firestore|데이터베이스|database|db") { return "db" }
    if has(ln, "바깥|외부|external|third") { return "external" }
    if has(t, "파일|file|storage|s3|저장소"), has(ln, "저장|바깥|data|데이터") { return "storage" }
    if has(ln, "화면|ui|web|웹|front|브라우저|browser") || has(t, "화면|브라우저|tauri|react|vue|svelte") { return "client" }
    if has(t, "cli|명령") { return "cli" }
    return "service"
}

final class SysItem {
    let c: [String: Any]
    let id: String
    let layerId: String
    let kind: String
    var name: [String] = []
    var meta = ""
    var desc: [String] = []
    var top: CGFloat = 0, w: CGFloat = 200, h: CGFloat = 0, x: CGFloat = 0, y: CGFloat = 0
    var col = 0, row = 0
    init(_ c: [String: Any], layer: [String: Any]) {
        self.c = c; id = c.str("id") ?? UUID().uuidString; layerId = layer.str("id") ?? ""; kind = sysKind(c, layerName: layer.str("name") ?? "")
    }
    var rect: CGRect { CGRect(x: x, y: y, width: w, height: h) }
}

final class SysEdge {
    let a: SysItem, b: SysItem
    let label: String?
    let sa: String, sb: String
    var pa = CGPoint.zero, pb = CGPoint.zero, c1 = CGPoint.zero, c2 = CGPoint.zero
    var labelRect: CGRect?
    init(_ a: SysItem, _ b: SysItem, _ label: String?, _ sa: String, _ sb: String) { self.a = a; self.b = b; self.label = label; self.sa = sa; self.sb = sb }
}

struct SysZoneBox { let name: String; let kind: String; let rect: CGRect }
struct SysLayout { let items: [SysItem]; let zones: [SysZoneBox]; let edges: [SysEdge]; let W: CGFloat; let H: CGFloat; let legacy: Bool }

let sysNameFont = NSFont.systemFont(ofSize: 13.5, weight: .semibold)
let sysMetaFont = NSFont.systemFont(ofSize: 11.5)
let sysDescFont = NSFont.systemFont(ofSize: 12)

func sysLayout(_ mm: [String: Any]) -> SysLayout {
    let dev = mm.dict("dev") ?? [:]
    let layers = dev.list("layers")
    var items: [SysItem] = []
    for l in layers { for c in l.list("components") { items.append(SysItem(c, layer: l)) } }
    let zones = dev.list("zones")
    let legacy = zones.isEmpty
    // 열: 사람(경계 없음) → 배치 영역들 (예전 그림은 층) → 영역이 없는 것
    var cols: [(zone: (String, String)?, items: [SysItem])] = []
    let people = items.filter { $0.kind == "person" && (legacy || $0.c.str("zone") == nil) }
    var placed = Set(people.map(\.id))
    if !people.isEmpty { cols.append((nil, people)) }
    if legacy {
        for l in layers {
            let its = items.filter { $0.layerId == (l.str("id") ?? "") && !placed.contains($0.id) }
            if !its.isEmpty { cols.append(((l.str("name") ?? "", ""), its)); its.forEach { placed.insert($0.id) } }
        }
    } else {
        for z in zones {
            let its = items.filter { $0.c.str("zone") == z.str("id") && !placed.contains($0.id) }
            if !its.isEmpty { cols.append(((z.str("name") ?? "", z.str("kind") ?? ""), its)); its.forEach { placed.insert($0.id) } }
        }
    }
    let rest = items.filter { !placed.contains($0.id) }
    if !rest.isEmpty { cols.append((("그 밖", ""), rest)) }
    // 상자 크기
    let tw: CGFloat = 176
    for it in items {
        it.name = wrapLines(it.c.str("name") ?? "", sysNameFont, tw, 2)
        var meta = "[\([sysKindName[it.kind], it.c.str("tech")].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))]"
        // 넘치면 끝을 한 글자씩 줄이고 "…]" 로 닫는다 (닫는 표시는 매번 떼고 다시 붙임)
        while meta.count > 3, textW(meta, sysMetaFont) > tw {
            var core = meta.hasSuffix("…]") ? String(meta.dropLast(2)) : String(meta.dropLast(1))
            core.removeLast()
            meta = core + "…]"
        }
        it.meta = meta
        it.desc = wrapLines(it.c.str("desc") ?? "", sysDescFont, tw, 3)
        it.top = it.kind == "person" ? 34 : (it.kind == "db" || it.kind == "cache") ? 10 : 0
        it.h = it.top + 12 + CGFloat(it.name.count) * 17 + 3 + 15 + (it.desc.isEmpty ? 0 : 4 + CGFloat(it.desc.count) * 15) + 12
    }
    let byId = Dictionary(items.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
    let links = dev.list("links").filter { byId[$0.str("from") ?? ""] != nil && byId[$0.str("to") ?? ""] != nil }
    // 층(흐름 차례): 부르는 쪽이 왼쪽, 불리는 쪽이 오른쪽. 돌고 도는 연결은 끊고 가장 긴 길로
    var out: [String: [String]] = [:]
    for k in links where k.str("from") != k.str("to") { out[k.str("from") ?? "", default: []].append(k.str("to") ?? "") }
    let prio = { (it: SysItem) in it.kind == "person" ? 0 : it.kind == "client" ? 1 : 2 }
    let order = items.enumerated().sorted { (prio($0.element), $0.offset) < (prio($1.element), $1.offset) }.map(\.element)
    var back = Set<String>()
    var state: [String: Int] = [:]
    func dfs(_ id: String) {
        state[id] = 1
        for nx in out[id] ?? [] {
            if state[nx] == 1 { back.insert("\(id)>\(nx)") } else if state[nx] == nil { dfs(nx) }
        }
        state[id] = 2
    }
    for it in order where state[it.id] == nil { dfs(it.id) }
    var rank: [String: Int] = Dictionary(items.map { ($0.id, 0) }, uniquingKeysWith: { a, _ in a })
    for _ in items.indices {
        var moved = false
        for (a, list) in out { for b in list where !back.contains("\(a)>\(b)") && (rank[b] ?? 0) < (rank[a] ?? 0) + 1 { rank[b] = (rank[a] ?? 0) + 1; moved = true } }
        if !moved { break }
    }
    // 영역마다 층별 줄기 → 전체 줄기 차례
    var seq: [[SysItem]] = []
    var colRange: [Range<Int>] = []
    for col in cols {
        let rs = Array(Set(col.items.map { rank[$0.id] ?? 0 })).sorted()
        let start = seq.count
        for r in rs { seq.append(col.items.filter { (rank[$0.id] ?? 0) == r }) }
        colRange.append(start..<seq.count)
    }
    for (ci, sub) in seq.enumerated() { for it in sub { it.col = ci } }
    // 줄기 안 차례: 이어진 상자의 평균 자리로 몇 번 맞춰 선이 덜 엇갈리게
    var nb: [String: [SysItem]] = [:]
    for k in links { if let a = byId[k.str("from") ?? ""], let b = byId[k.str("to") ?? ""] { nb[a.id, default: []].append(b); nb[b.id, default: []].append(a) } }
    var pos: [String: CGFloat] = [:]
    func index() { for sub in seq { for (i, it) in sub.enumerated() { pos[it.id] = sub.count > 1 ? CGFloat(i) / CGFloat(sub.count - 1) : 0.5 } } }
    index()
    for sweep in 0..<8 {
        let idxs = sweep % 2 == 1 ? Array(seq.indices.reversed()) : Array(seq.indices)
        for si in idxs {
            let bc = { (it: SysItem) -> CGFloat in
                let o = (nb[it.id] ?? []).filter { $0.col != it.col }
                return o.isEmpty ? (pos[it.id] ?? 0) : o.reduce(0) { $0 + (pos[$1.id] ?? 0) } / CGFloat(o.count)
            }
            seq[si] = seq[si].enumerated().map { (bc($0.element), $0.offset, $0.element) }.sorted { ($0.0, $0.1) < ($1.0, $1.1) }.map(\.2)
            index()
        }
    }
    for sub in seq { for (i, it) in sub.enumerated() { it.row = i } }
    // 자리: 영역은 위를 맞추고, 영역 안 줄기는 가운데를 맞춘다
    let INNER: CGFloat = 76, Y0: CGFloat = 24, gapY: CGFloat = 22, padX: CGFloat = 18, head: CGFloat = 34, gapX: CGFloat = 110
    var x: CGFloat = 24
    var zoneBoxes: [SysZoneBox] = []
    var colH: [CGFloat] = []
    for (ci, col) in cols.enumerated() {
        let subs = Array(seq[colRange[ci]])
        let pad: CGFloat = col.zone != nil ? padX : 0
        let top = Y0 + (col.zone != nil ? head + 6 : 0)
        let hs = subs.map { s in s.reduce(0) { $0 + $1.h } + gapY * CGFloat(s.count - 1) }
        let tallest = hs.max() ?? 0
        for (k, sub) in subs.enumerated() {
            var y = top + (tallest - hs[k]) / 2
            for it in sub { it.x = x + pad + CGFloat(k) * (200 + INNER); it.y = y.rounded(); y += it.h + gapY }
        }
        let w = CGFloat(subs.count) * 200 + CGFloat(max(subs.count - 1, 0)) * INNER + pad * 2
        let h = top - Y0 + tallest + (col.zone != nil ? 18 : 0)
        colH.append(h)
        if let z = col.zone { zoneBoxes.append(SysZoneBox(name: z.0, kind: z.1, rect: CGRect(x: x, y: Y0, width: w, height: h))) }
        x += w + gapX
    }
    let H = max(120, colH.max() ?? 0) + Y0 * 2 + 10
    for (ci, col) in cols.enumerated() where col.zone == nil {
        let off = (H - Y0 * 2 - 10 - colH[ci]) / 2
        for it in col.items { it.y += max(0, off) }
    }
    let W = max(360, x - gapX + 24 + 60)
    // 선: 어느 옆으로 나가고 들어올지 정하고, 한 옆에 여럿이면 고르게 나눈다
    func side(_ a: SysItem, _ b: SysItem) -> (String, String) {
        if a.col < b.col { return ("r", "l") }
        if a.col > b.col { return ("l", "r") }
        if abs(a.row - b.row) == 1 { return b.row > a.row ? ("b", "t") : ("t", "b") }
        return ("r", "r")
    }
    var edges: [SysEdge] = []
    var ends: [String: [(e: SysEdge, it: SysItem, other: SysItem, isA: Bool, s: String)]] = [:]
    for k in links {
        guard let a = byId[k.str("from") ?? ""], let b = byId[k.str("to") ?? ""] else { continue }
        let (sa, sb) = side(a, b)
        let e = SysEdge(a, b, k.str("label"), sa, sb)
        edges.append(e)
        ends["\(a.id)|\(sa)", default: []].append((e, a, b, true, sa))
        ends["\(b.id)|\(sb)", default: []].append((e, b, a, false, sb))
    }
    for (_, list0) in ends {
        let vert = list0[0].s == "l" || list0[0].s == "r"
        let list = list0.sorted { p, q in vert ? (p.other.y + p.other.h / 2) < (q.other.y + q.other.h / 2) : (p.other.x + p.other.w / 2) < (q.other.x + q.other.w / 2) }
        for (i, en) in list.enumerated() {
            let it = en.it
            let f = CGFloat(i + 1) / CGFloat(list.count + 1)
            let bodyTop = it.y + it.top
            let pt: CGPoint = switch en.s {
            case "r": CGPoint(x: it.x + it.w, y: bodyTop + (it.h - it.top) * f)
            case "l": CGPoint(x: it.x, y: bodyTop + (it.h - it.top) * f)
            case "b": CGPoint(x: it.x + it.w * f, y: it.y + it.h)
            default: CGPoint(x: it.x + it.w * f, y: it.y + (it.kind == "person" ? 0 : it.top))
            }
            if en.isA { en.e.pa = pt } else { en.e.pb = pt }
        }
    }
    let dir: [String: CGPoint] = ["r": CGPoint(x: 1, y: 0), "l": CGPoint(x: -1, y: 0), "b": CGPoint(x: 0, y: 1), "t": CGPoint(x: 0, y: -1)]
    var taken = items.map(\.rect)
    let labFont = NSFont.systemFont(ofSize: 11.5)
    for e in edges {
        let dist = hypot(e.pb.x - e.pa.x, e.pb.y - e.pa.y)
        let kk = max(28, min(120, dist / 2.4))
        let da = dir[e.sa] ?? .zero, db = dir[e.sb] ?? .zero
        e.c1 = CGPoint(x: e.pa.x + da.x * kk, y: e.pa.y + da.y * kk)
        e.c2 = CGPoint(x: e.pb.x + db.x * kk, y: e.pb.y + db.y * kk)
        guard let label = e.label, !label.isEmpty else { continue }
        let at = { (t: CGFloat) -> CGPoint in
            let u = 1 - t
            return CGPoint(x: u * u * u * e.pa.x + 3 * u * u * t * e.c1.x + 3 * u * t * t * e.c2.x + t * t * t * e.pb.x,
                           y: u * u * u * e.pa.y + 3 * u * u * t * e.c1.y + 3 * u * t * t * e.c2.y + t * t * t * e.pb.y)
        }
        let lw = textW(label, labFont) + 10, lh: CGFloat = 17
        let hit = { (r: CGRect) in taken.contains { r.insetBy(dx: -2, dy: -2).intersects($0) } }
        var cand: [CGRect] = []
        for t in [0.5, 0.42, 0.58, 0.34, 0.66, 0.26, 0.74, 0.18, 0.82] as [CGFloat] {
            for dy in [0, -12, 12, -24, 24] as [CGFloat] { let p = at(t); cand.append(CGRect(x: p.x - lw / 2, y: p.y + dy - lh / 2, width: lw, height: lh)) }
        }
        let over = { (r: CGRect) in taken.reduce(0) { a, q in let i = r.intersection(q); return a + (i.isNull ? 0 : i.width * i.height) } }
        let sp = cand.first { !hit($0) } ?? cand.min { over($0) < over($1) } ?? cand[0]
        taken.append(sp)
        e.labelRect = sp
    }
    return SysLayout(items: items, zones: zoneBoxes, edges: edges, W: W, H: H, legacy: legacy)
}

struct SysDiagramView: View {
    @ObservedObject var m: ProjectModel
    @StateObject private var z = ZoomState()

    var body: some View {
        let mm = m.mm ?? [:]
        let L = sysLayout(mm)
        VStack(alignment: .leading, spacing: 8) {
            if let s = mm.dict("dev")?.str("summary") { Text(s).font(.system(size: 13)).foregroundStyle(Color.uiInk2).fixedSize(horizontal: false, vertical: true) }
            HStack(spacing: 8) {
                let stack = mm.dict("dev")?["stack"] as? [String] ?? []
                FlowLayout(spacing: 4) { ForEach(stack, id: \.self) { smallChip($0) } }
                Spacer()
                Text("구성요소 \(L.items.count)개 · 연결 \(L.edges.count)개").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                ZoomControls(z: z, key: "sys") { z.zoom["sys"] = max(0.5, min(1, (z.width - 4) / L.W)) }
            }
            if L.legacy {
                Text("배치 영역(어디서 도는지)을 넣기 전에 그린 그림이라 층을 영역처럼 보여 줘요. [다시 그리기]를 누르면 실제 배치 영역과 사람·바깥 시스템까지 그려요.").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            }
            ZoomBox(z: z, key: "sys", W: L.W, H: L.H) {
                ZStack(alignment: .topLeading) {
                    SysCanvas(L: L, m: m)
                    ForEach(L.items, id: \.id) { it in
                        Color.clear.contentShape(Rectangle()).frame(width: it.w, height: it.h).position(x: it.x + it.w / 2, y: it.y + it.h / 2)
                            .onTapGesture { m.pick(it.id) }
                            .help("\(it.c.str("name") ?? "") \(it.meta)\(it.c.str("desc").map { ": \($0)" } ?? "")")
                    }
                }
            }
            sysLegend
        }
    }

    var sysLegend: some View {
        HStack(spacing: 16) {
            legendItem("사람") { ZStack { Circle().fill(Color.dyn(0x0D3F7A, 0x8FB9EA)).frame(width: 9, height: 9).offset(y: -4); Capsule().fill(Color.dyn(0x0D3F7A, 0x8FB9EA)).frame(width: 18, height: 9).offset(y: 5) } }
            legendItem("이 시스템의 구성요소") { RoundedRectangle(cornerRadius: 3).fill(Color.dyn(0x1F63C6, 0x2F77DE)).frame(width: 26, height: 14) }
            legendItem("데이터베이스") { Capsule().fill(Color.dyn(0x1F63C6, 0x2F77DE)).frame(width: 22, height: 14) }
            legendItem("바깥 시스템") { RoundedRectangle(cornerRadius: 3).fill(Color.dyn(0x8B9099, 0x6B7079)).frame(width: 26, height: 14) }
            legendItem("배치 영역(어디서 도는지)") { RoundedRectangle(cornerRadius: 3).strokeBorder(Color.dyn(0x8A94A6, 0x5D687B), style: StrokeStyle(lineWidth: 1, dash: [3, 2])).frame(width: 26, height: 14) }
            legendItem("부르는 쪽 → 불리는 쪽") { Image(systemName: "arrow.right").font(.system(size: 11)).foregroundStyle(Color.dyn(0x5F6672, 0x9399A5)) }
        }
        .font(.system(size: 12)).foregroundStyle(Color.uiInk2)
    }

    func legendItem<V: View>(_ t: String, @ViewBuilder _ glyph: () -> V) -> some View {
        HStack(spacing: 6) { glyph().frame(width: 28, height: 18); Text(t) }
    }
}

/// 시스템 구성도 그리기 (영역 → 선 → 상자 → 선 이름)
struct SysCanvas: View {
    let L: SysLayout
    @ObservedObject var m: ProjectModel

    var body: some View {
        let sel = m.sel
        let ids = Set(L.items.map(\.id))
        let selIsNode = sel.map { ids.contains($0) } ?? false
        var hlNodes = Set<String>()
        var hlEdges = Set<ObjectIdentifier>()
        if let s = sel {
            if selIsNode {
                hlNodes.insert(s)
                for e in L.edges where e.a.id == s || e.b.id == s { hlEdges.insert(ObjectIdentifier(e)); hlNodes.insert(e.a.id); hlNodes.insert(e.b.id) }
            } else {
                for it in L.items where it.c.strs("features").contains(s) { hlNodes.insert(it.id) }
            }
        }
        let focus = !hlNodes.isEmpty
        let issues = { (id: String) in m.findings.filter { $0.str("comp") == id } }
        return Canvas { ctx, _ in
            // 배치 영역
            for zb in L.zones {
                let p = Path(roundedRect: zb.rect, cornerRadius: 12)
                ctx.fill(p, with: .color(zb.kind == "external" ? Color.uiInk.opacity(0.025) : Color(red: 0.12, green: 0.37, blue: 1).opacity(0.035)))
                ctx.stroke(p, with: .color(Color.dyn(0x8A94A6, 0x5D687B)), style: StrokeStyle(lineWidth: 1.2, dash: [6, 4]))
                ctx.draw(Text(zb.name).font(.system(size: 13, weight: .semibold)).foregroundColor(Color.dyn(0x2B2F36, 0xC8CCD3)), at: CGPoint(x: zb.rect.minX + 14, y: zb.rect.minY + 17), anchor: .leading)
                if let k = zoneKindName[zb.kind] {
                    ctx.draw(Text("[\(k)]").font(.system(size: 11.5)).foregroundColor(Color.dyn(0x6A6F77, 0x8D929A)), at: CGPoint(x: zb.rect.maxX - 12, y: zb.rect.minY + 17), anchor: .trailing)
                }
            }
            // 선
            let lineC = Color.dyn(0x5F6672, 0x9399A5)
            for e in L.edges {
                let on = hlEdges.contains(ObjectIdentifier(e))
                var p = Path()
                p.move(to: e.pa)
                let tip = e.pb
                p.addCurve(to: tip, control1: e.c1, control2: e.c2)
                let c = on ? Color.waitC : lineC
                var g = ctx
                g.opacity = focus && !on ? 0.12 : 1
                g.stroke(p, with: .color(c), lineWidth: on ? 2.2 : 1.4)
                // 화살촉: 끝에서 들어오는 방향
                let dx = tip.x - e.c2.x, dy = tip.y - e.c2.y
                let len = max(hypot(dx, dy), 0.001)
                let ux = dx / len, uy = dy / len
                var head = Path()
                head.move(to: tip)
                head.addLine(to: CGPoint(x: tip.x - ux * 9 - uy * 4.5, y: tip.y - uy * 9 + ux * 4.5))
                head.addLine(to: CGPoint(x: tip.x - ux * 9 + uy * 4.5, y: tip.y - uy * 9 - ux * 4.5))
                head.closeSubpath()
                g.fill(head, with: .color(c))
            }
            // 상자
            for it in L.items { drawNode(&ctx, it, sel: sel == it.id, hl: hlNodes.contains(it.id), dim: focus && !hlNodes.contains(it.id), issues: issues(it.id)) }
            // 선 이름
            for e in L.edges {
                guard let r = e.labelRect, let label = e.label else { continue }
                let on = hlEdges.contains(ObjectIdentifier(e))
                var g = ctx
                g.opacity = focus && !on ? 0.12 : 1
                let box = Path(roundedRect: r, cornerRadius: 4)
                g.fill(box, with: .color(Color.dyn(0xFFFFFF, 0x202020)))
                g.stroke(box, with: .color(on ? Color.waitC : Color.dyn(0xE3E5E8, 0x303236)), lineWidth: 1)
                g.draw(Text(label).font(.system(size: 11.5)).foregroundColor(Color.dyn(0x3B4048, 0xBFC3CB)), at: CGPoint(x: r.midX, y: r.midY))
            }
        }
    }

    func drawNode(_ ctx: inout GraphicsContext, _ it: SysItem, sel: Bool, hl: Bool, dim: Bool, issues: [[String: Any]]) {
        var g = ctx
        g.opacity = dim ? 0.35 : 1
        g.translateBy(x: it.x, y: it.y)
        let bw = it.w, bh = it.h
        let ext = it.kind == "external"
        let fill: Color = it.kind == "person" ? .dyn(0x0D3F7A, 0x8FB9EA) : ext ? .dyn(0x8B9099, 0x6B7079) : .dyn(0x1F63C6, 0x2F77DE)
        let edge: Color = sel || hl ? Color.waitC : it.kind == "person" ? .dyn(0x0A3263, 0x8FB8EB) : ext ? .dyn(0x757A83, 0x81868F) : .dyn(0x174FA3, 0x1C60C7)
        let lw: CGFloat = sel ? 3 : hl ? 2 : 1
        var body = Path()
        var rim: Path?
        switch it.kind {
        case "person":
            g.fill(Path(ellipseIn: CGRect(x: bw / 2 - 17, y: 0, width: 34, height: 34)), with: .color(fill))
            g.stroke(Path(ellipseIn: CGRect(x: bw / 2 - 17, y: 0, width: 34, height: 34)), with: .color(edge), lineWidth: lw)
            body = Path(roundedRect: CGRect(x: 0, y: it.top, width: bw, height: bh - it.top), cornerRadius: 22)
        case "db", "cache":
            let ry: CGFloat = 9
            body.move(to: CGPoint(x: 0, y: ry))
            body.addCurve(to: CGPoint(x: bw, y: ry), control1: CGPoint(x: 0, y: -ry / 3), control2: CGPoint(x: bw, y: -ry / 3))
            body.addLine(to: CGPoint(x: bw, y: bh - ry))
            body.addCurve(to: CGPoint(x: 0, y: bh - ry), control1: CGPoint(x: bw, y: bh + ry / 3), control2: CGPoint(x: 0, y: bh + ry / 3))
            body.closeSubpath()
            var r = Path()
            r.move(to: CGPoint(x: 0, y: ry))
            r.addCurve(to: CGPoint(x: bw, y: ry), control1: CGPoint(x: 0, y: ry * 2.3), control2: CGPoint(x: bw, y: ry * 2.3))
            rim = r
        case "storage":
            body.move(to: CGPoint(x: 0, y: 8))
            body.addQuadCurve(to: CGPoint(x: 6, y: 2), control: CGPoint(x: 0, y: 2))
            body.addLine(to: CGPoint(x: bw * 0.38, y: 2))
            body.addLine(to: CGPoint(x: bw * 0.38 + 8, y: 10))
            body.addLine(to: CGPoint(x: bw - 6, y: 10))
            body.addQuadCurve(to: CGPoint(x: bw, y: 16), control: CGPoint(x: bw, y: 10))
            body.addLine(to: CGPoint(x: bw, y: bh - 6))
            body.addQuadCurve(to: CGPoint(x: bw - 6, y: bh), control: CGPoint(x: bw, y: bh))
            body.addLine(to: CGPoint(x: 6, y: bh))
            body.addQuadCurve(to: CGPoint(x: 0, y: bh - 6), control: CGPoint(x: 0, y: bh))
            body.closeSubpath()
        case "queue":
            body = Path(roundedRect: CGRect(x: 0, y: 0, width: bw, height: bh), cornerRadius: min(26, bh / 2))
        default:
            body = Path(roundedRect: CGRect(x: 0, y: 0, width: bw, height: bh), cornerRadius: it.kind == "client" ? 4 : 10)
            if it.kind == "client" { var r = Path(); r.move(to: CGPoint(x: 0, y: 14)); r.addLine(to: CGPoint(x: bw, y: 14)); rim = r }
        }
        g.fill(body, with: .color(fill))
        g.stroke(body, with: .color(edge), lineWidth: lw)
        if let rim { g.stroke(rim, with: .color(.white.opacity(0.55)), lineWidth: 1.2) }
        var ty = it.top + 12 + 13
        for line in it.name {
            g.draw(Text(line).font(.system(size: 13.5, weight: .semibold)).foregroundColor(.white), at: CGPoint(x: bw / 2, y: ty - 4.5))
            ty += 17
        }
        g.draw(Text(it.meta).font(.system(size: 11.5)).foregroundColor(.white.opacity(0.82)), at: CGPoint(x: bw / 2, y: ty + 1 - 4))
        ty += 19
        for line in it.desc {
            g.draw(Text(line).font(.system(size: 12)).foregroundColor(.white.opacity(0.95)), at: CGPoint(x: bw / 2, y: ty + 1 - 4))
            ty += 15
        }
        // 오른쪽 위: 작업 상태 점 · 보안 문제 수 · 새로 생김
        var rx = bw - 10
        let stt = m.status(it.id)
        if stt != "none" {
            let dot = Path(ellipseIn: CGRect(x: rx - 4.5, y: it.top + 5.5, width: 9, height: 9))
            let c: Color = switch stt { case "done": .dyn(0x2EA043, 0x37C050); case "doing": .dyn(0xFFD33D, 0xFFDC66); case "stopped": .dyn(0xF85149, 0xFA7770); default: .white }
            g.fill(dot, with: .color(c))
            g.stroke(dot, with: .color(stt == "todo" ? Color.dyn(0xC7CCD3, 0x40454A) : .white), lineWidth: 1.5)
            rx -= 14
        }
        if !issues.isEmpty {
            let t = "보안 \(issues.count)"
            let w = textW(t, NSFont.systemFont(ofSize: 10, weight: .bold)) + 10
            let r = CGRect(x: rx - w + 4, y: it.top + 3, width: w, height: 14)
            g.fill(Path(roundedRect: r, cornerRadius: 7), with: .color(issues.contains { $0.str("severity") == "high" } ? Color.dyn(0xFFD8D4, 0x41221F) : Color.dyn(0xFFF3F2, 0x321A18)))
            g.draw(Text(t).font(.system(size: 10, weight: .bold)).foregroundColor(Color.dyn(0xB3261E, 0xD62D24)), at: CGPoint(x: r.midX, y: r.midY))
        }
        if m.isNew(it.id) { g.draw(Text("새로").font(.system(size: 10.5, weight: .bold)).foregroundColor(Color.dyn(0xFFCF9E, 0x5C442C)), at: CGPoint(x: 10, y: it.top + 10), anchor: .leading) }
    }
}

// MARK: - 데이터 구조 (ERD)

let erdTints: [UInt32] = [0xE9EFFF, 0xE6F6EC, 0xFFF1DC, 0xF1E9FF, 0xFFE8EC, 0xE2F4F7, 0xF1F1E4]
let erdMono = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)
let erdBold = NSFont.systemFont(ofSize: 13.5, weight: .semibold)
let erdRow: CGFloat = 22, erdHead: CGFloat = 34, erdGapX: CGFloat = 120, erdGapY: CGFloat = 26, erdMaxH: CGFloat = 1300

func fkParts(_ fk: String) -> (String, String) {
    guard let i = fk.lastIndex(of: ".") else { return (fk, "") }
    return (String(fk[..<i]), String(fk[fk.index(after: i)...]))
}

final class ErdNode {
    let t: [String: Any]
    let id: String
    let name: String
    let rows: [[String: Any]]
    let kx: CGFloat
    let w: CGFloat
    let h: CGFloat
    var x: CGFloat = 0, y: CGFloat = 0
    init(_ t: [String: Any], keysOnly: Bool) {
        self.t = t; id = t.str("id") ?? UUID().uuidString; name = t.str("name") ?? ""
        let cols = t.list("columns")
        rows = keysOnly ? cols.filter { $0.bool("pk") == true || $0.str("fk") != nil } : cols
        kx = rows.contains { $0.bool("pk") == true && $0.str("fk") != nil } ? 54 : 38
        let group = t.str("group")
        var ww = max(180, textW(name, erdBold) + 36 + (group.map { textW($0, NSFont.systemFont(ofSize: 11.5)) + 16 } ?? 0))
        for c in rows { ww = max(ww, kx + textW("\(c.str("name") ?? "")\(c.bool("null") == true ? "?" : "")", erdMono) + 22 + textW(c.str("type") ?? "", erdMono) + 12) }
        w = ceil(min(440, ww))
        h = erdHead + CGFloat(rows.count) * erdRow + (rows.isEmpty ? 0 : 6)
    }
    var rect: CGRect { CGRect(x: x, y: y, width: w, height: h) }
    func rowY(_ col: String) -> CGFloat {
        guard let i = rows.firstIndex(where: { $0.str("name") == col }) else { return y + erdHead / 2 }
        return y + erdHead + 3 + CGFloat(i) * erdRow + erdRow / 2
    }
}

struct ErdEdge { let child: ErdNode; let col: [String: Any]; let parent: ErdNode; let pcol: String }
struct ErdLayout { let nodes: [ErdNode]; let edges: [ErdEdge]; let W: CGFloat; let H: CGFloat; let loneY: CGFloat? }

func erdLayout(_ erd: [String: Any], keysOnly: Bool) -> ErdLayout {
    let nodes = erd.list("tables").map { ErdNode($0, keysOnly: keysOnly) }
    let byName = Dictionary(nodes.map { ($0.name, $0) }, uniquingKeysWith: { a, _ in a })
    var edges: [ErdEdge] = []
    for n in nodes { for c in n.t.list("columns") { if let fk = c.str("fk") { let (pt, pc) = fkParts(fk); if let p = byName[pt] { edges.append(ErdEdge(child: n, col: c, parent: p, pcol: pc)) } } } }
    var linked = Set<String>()
    for e in edges { linked.insert(e.child.id); linked.insert(e.parent.id) }
    let main = nodes.filter { linked.contains($0.id) }
    let lone = nodes.filter { !linked.contains($0.id) }
    // 층: 자식은 부모보다 오른쪽 (돌고 도는 관계는 테이블 수에서 멈춤)
    var rank: [String: Int] = Dictionary(main.map { ($0.id, 0) }, uniquingKeysWith: { a, _ in a })
    for _ in main.indices {
        var moved = false
        for e in edges where e.child !== e.parent {
            let r = (rank[e.parent.id] ?? 0) + 1
            if r > (rank[e.child.id] ?? 0), r < main.count { rank[e.child.id] = r; moved = true }
        }
        if !moved { break }
    }
    let R = main.map { rank[$0.id] ?? 0 }.max() ?? -1
    var cols: [[ErdNode]] = R < 0 ? [] : (0...R).map { r in main.filter { (rank[$0.id] ?? 0) == r } }
    var nb: [String: [ErdNode]] = [:]
    for e in edges where e.child !== e.parent { nb[e.child.id, default: []].append(e.parent); nb[e.parent.id, default: []].append(e.child) }
    var pos: [String: CGFloat] = [:]
    func index() { for c in cols { for (i, n) in c.enumerated() { pos[n.id] = c.count > 1 ? CGFloat(i) / CGFloat(c.count - 1) : 0.5 } } }
    index()
    for sweep in 0..<6 {
        let order = sweep % 2 == 1 ? Array(cols.indices.reversed()) : Array(cols.indices)
        for r in order {
            let bc = { (n: ErdNode) -> CGFloat in
                let o = (nb[n.id] ?? []).filter { (rank[$0.id] ?? 0) != r }
                return o.isEmpty ? (pos[n.id] ?? 0) : o.reduce(0) { $0 + (pos[$1.id] ?? 0) } / CGFloat(o.count)
            }
            cols[r] = cols[r].enumerated().map { (bc($0.element), $0.offset, $0.element) }.sorted { ($0.0, $0.1) < ($1.0, $1.1) }.map(\.2)
            index()
        }
    }
    // 너무 긴 층은 여러 줄기로
    var sub: [[ErdNode]] = []
    for c in cols {
        var cur: [ErdNode] = [], hh: CGFloat = 0
        for n in c { if !cur.isEmpty, hh + n.h > erdMaxH { sub.append(cur); cur = []; hh = 0 }; cur.append(n); hh += n.h + erdGapY }
        if !cur.isEmpty { sub.append(cur) }
    }
    let heights = sub.map { c in c.reduce(0) { $0 + $1.h } + erdGapY * CGFloat(c.count - 1) }
    let Hm = heights.max() ?? 0
    var x: CGFloat = 24
    for (i, c) in sub.enumerated() {
        let w = c.map(\.w).max() ?? 0
        var y = 24 + (Hm - heights[i]) / 2
        for n in c { n.x = x; n.y = y.rounded(); y += n.h + erdGapY }
        x += w + erdGapX
    }
    var W: CGFloat = sub.isEmpty ? 0 : x - erdGapX + 24
    var bottom: CGFloat = sub.isEmpty ? 0 : 24 + Hm
    var loneY: CGFloat?
    if !lone.isEmpty {
        let maxW = max(W, 1000)
        var lx: CGFloat = 24, ly = bottom + (sub.isEmpty ? 24 : 64), rowH: CGFloat = 0
        loneY = sub.isEmpty ? nil : ly - 16
        for n in lone {
            if lx > 24, lx + n.w > maxW { lx = 24; ly += rowH + erdGapY; rowH = 0 }
            n.x = lx; n.y = ly; lx += n.w + 36; rowH = max(rowH, n.h)
            W = max(W, lx - 36 + 24)
        }
        bottom = ly + rowH
    }
    return ErdLayout(nodes: nodes, edges: edges, W: max(W + 72, 320), H: bottom + 28, loneY: loneY)
}

struct ErdView: View {
    @ObservedObject var m: ProjectModel
    @StateObject private var z = ZoomState()

    var body: some View {
        if let ed = m.map?.dict("erd")?.dict("data") {
            let tables = ed.list("tables")
            if tables.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text(ed.str("summary") ?? "데이터베이스를 찾지 못했어요.").font(.system(size: 13))
                    Text("이 코드 폴더에서 데이터베이스 스키마를 찾지 못했어요. 스키마가 다른 저장소에 있으면 코드 폴더를 그쪽으로 바꿔 다시 그려 주세요.").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                }
            } else { diagram(ed) }
        } else {
            Text("[데이터 구조 그리기]를 누르면 에이전트가 코드 폴더의 스키마(SQL·마이그레이션·ORM 모델)를 읽고(고치지 않아요) 테이블·컬럼·키·관계를 흔히 쓰는 ERD(까마귀발 표기)로 그려요. 구조도를 먼저 그려 두면 테이블마다 읽고 쓰는 구성요소를 이어 보여 줘요. 그릴 때마다 에이전트를 한 번 써요.")
                .font(.system(size: 12.5)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
        }
    }

    func diagram(_ ed: [String: Any]) -> some View {
        let L = erdLayout(ed, keysOnly: m.erdKeys)
        return VStack(alignment: .leading, spacing: 8) {
            if let s = ed.str("summary") { Text(s).font(.system(size: 13)).foregroundStyle(Color.uiInk2).fixedSize(horizontal: false, vertical: true) }
            HStack(spacing: 8) {
                Text([ed.str("db"), "테이블 \(ed.list("tables").count)개", "관계 \(L.edges.count)개"].compactMap { $0 }.joined(separator: " · ")).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                Spacer()
                Toggle("키만 보기", isOn: $m.erdKeys).toggleStyle(.checkbox).font(.system(size: 12))
                ZoomControls(z: z, key: "erd") { z.zoom["erd"] = max(0.5, min(1, (z.width - 4) / L.W)) }
                Button(z.copied == "m" ? "복사했어요" : "Mermaid 복사") { copyText(erdMermaid(ed)); flash("m") }.controlSize(.small).help("Mermaid erDiagram — GitHub·Notion 에 붙이면 그림이 돼요")
                Button(z.copied == "d" ? "복사했어요" : "DBML 복사") { copyText(erdDbml(ed)); flash("d") }.controlSize(.small).help("DBML — dbdiagram.io 에 붙이면 그림이 돼요")
            }
            if let n = ed["new"] as? [String], !n.isEmpty { Text("지난번보다 새로 생긴 테이블: \(n.joined(separator: ", "))").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            if let g = ed["gone"] as? [String], !g.isEmpty { Text("지난번에서 빠진 테이블: \(g.joined(separator: ", "))").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            ZoomBox(z: z, key: "erd", W: L.W, H: L.H) {
                ZStack(alignment: .topLeading) {
                    ErdCanvas(L: L, sel: m.sel)
                    ForEach(L.nodes, id: \.id) { n in
                        Color.clear.contentShape(Rectangle()).frame(width: n.w, height: n.h).position(x: n.x + n.w / 2, y: n.y + n.h / 2)
                            .onTapGesture { m.pick(n.id) }
                            .help("\(n.name) 테이블\(n.t.str("desc").map { ": \($0)" } ?? "")")
                    }
                }
            }
            HStack(spacing: 16) {
                Text("‖ 꼭 하나"); Text("o| 없거나 하나"); Text("o< 없거나 여럿")
                Text("── DB 외래 키"); Text("- - 코드로만 잇는 관계"); Text("name? NULL 허용")
            }
            .font(.system(size: 12)).foregroundStyle(Color.uiInk2)
        }
    }

    func flash(_ k: String) {
        z.copied = k
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { if z.copied == k { z.copied = nil } }
    }
}

struct ErdCanvas: View {
    let L: ErdLayout
    let sel: String?
    @Environment(\.colorScheme) var scheme

    var body: some View {
        let selIsNode = sel.map { s in L.nodes.contains { $0.id == s } } ?? false
        var hl = Set<String>()
        if selIsNode, let s = sel {
            hl.insert(s)
            for e in L.edges where e.child.id == s || e.parent.id == s { hl.insert(e.child.id); hl.insert(e.parent.id) }
        }
        let groups = Array(NSOrderedSet(array: L.nodes.compactMap { $0.t.str("group") })) as? [String] ?? []
        let dark = scheme == .dark
        return Canvas { ctx, _ in
            let lineC = Color.dyn(0x8D95A3, 0x616978), markC = Color.dyn(0x6F7786, 0x7F8695), blue = Color.workC
            for e in L.edges {
                let c = e.child, p = e.parent
                let cy = c.rowY(e.col.str("name") ?? ""), py = p.rowY(e.pcol)
                var px: CGFloat, cx: CGFloat, dp: CGFloat, dc: CGFloat
                if c === p { px = p.x + p.w; cx = px; dp = 1; dc = 1 }
                else if c.x >= p.x + p.w { px = p.x + p.w; dp = 1; cx = c.x; dc = -1 }
                else if c.x + c.w <= p.x { px = p.x; dp = -1; cx = c.x + c.w; dc = 1 }
                else { px = p.x + p.w; cx = c.x + c.w; dp = 1; dc = 1 }
                let k = dp == dc ? 48 + min(80, abs(cy - py) / 6) : max(36, abs(cx - px) / 2.2)
                let on = selIsNode && (sel == c.id || sel == p.id)
                var g = ctx
                g.opacity = selIsNode && !on ? 0.15 : 1
                var path = Path()
                path.move(to: CGPoint(x: px, y: py))
                path.addCurve(to: CGPoint(x: cx, y: cy), control1: CGPoint(x: px + dp * k, y: py), control2: CGPoint(x: cx + dc * k, y: cy))
                let declared = e.col.bool("declared") == true
                g.stroke(path, with: .color(on ? blue : lineC), style: StrokeStyle(lineWidth: on ? 2 : 1.4, dash: declared ? [] : [5, 4]))
                let one = e.col.bool("unique") == true || (e.col.bool("pk") == true && c.t.list("columns").filter { $0.bool("pk") == true }.count == 1)
                for (x, y, d, kind) in [(px, py, dp, e.col.bool("null") == true ? "zone" : "one"), (cx, cy, dc, one ? "zone" : "many")] {
                    var mk = Path()
                    var ring: CGFloat?
                    if kind == "many" {
                        let t = x + d * 13
                        mk.move(to: CGPoint(x: t, y: y)); mk.addLine(to: CGPoint(x: x, y: y - 7))
                        mk.move(to: CGPoint(x: t, y: y)); mk.addLine(to: CGPoint(x: x, y: y + 7))
                        ring = x + d * 19
                    } else {
                        mk.move(to: CGPoint(x: x + d * 8, y: y - 7)); mk.addLine(to: CGPoint(x: x + d * 8, y: y + 7))
                        if kind == "one" { mk.move(to: CGPoint(x: x + d * 13, y: y - 7)); mk.addLine(to: CGPoint(x: x + d * 13, y: y + 7)) } else { ring = x + d * 17 }
                    }
                    g.stroke(mk, with: .color(on ? blue : markC), lineWidth: on ? 2 : 1.5)
                    if let r = ring {
                        let circ = Path(ellipseIn: CGRect(x: r - 4, y: y - 4, width: 8, height: 8))
                        g.fill(circ, with: .color(Color.dyn(0xFFFFFF, 0x202020)))
                        g.stroke(circ, with: .color(on ? blue : markC), lineWidth: on ? 2 : 1.5)
                    }
                }
            }
            if let ly = L.loneY {
                ctx.draw(Text("관계가 없는 테이블").font(.system(size: 12.5, weight: .semibold)).foregroundColor(Color.uiInk3), at: CGPoint(x: 24, y: ly - 4), anchor: .leading)
            }
            for n in L.nodes {
                var g = ctx
                g.opacity = selIsNode && !hl.contains(n.id) ? 0.35 : 1
                g.translateBy(x: n.x, y: n.y)
                let box = Path(roundedRect: CGRect(x: 0, y: 0, width: n.w, height: n.h), cornerRadius: 8)
                g.fill(box, with: .color(Color.dyn(0xFFFFFF, 0x202020)))
                let gi = n.t.str("group").flatMap { groups.firstIndex(of: $0) } ?? 0
                let tint = Color(nsColor: NSColor(hex: erdTints[gi % erdTints.count]))
                var headP = Path()
                headP.move(to: CGPoint(x: 0, y: erdHead)); headP.addLine(to: CGPoint(x: 0, y: 8))
                headP.addQuadCurve(to: CGPoint(x: 8, y: 0), control: .zero)
                headP.addLine(to: CGPoint(x: n.w - 8, y: 0))
                headP.addQuadCurve(to: CGPoint(x: n.w, y: 8), control: CGPoint(x: n.w, y: 0))
                headP.addLine(to: CGPoint(x: n.w, y: erdHead)); headP.closeSubpath()
                g.fill(headP, with: .color(tint.opacity(dark ? 0.16 : 1)))
                g.draw(Text(n.name).font(.system(size: 13.5, weight: .semibold)).foregroundColor(Color.uiInk), at: CGPoint(x: 12, y: 17), anchor: .leading)
                if let gr = n.t.str("group") { g.draw(Text(gr).font(.system(size: 11.5)).foregroundColor(Color.uiInk3), at: CGPoint(x: n.w - 10, y: 17), anchor: .trailing) }
                for (i, c) in n.rows.enumerated() {
                    let y = erdHead + 3 + CGFloat(i) * erdRow
                    if i % 2 == 1 { g.fill(Path(CGRect(x: 1, y: y, width: n.w - 2, height: erdRow)), with: .color(Color.dyn(0xF6F7F9, 0x21242A))) }
                    let pk = c.bool("pk") == true, fk = c.str("fk") != nil, uq = !pk && !fk && c.bool("unique") == true
                    var kt = Text("")
                    if pk { kt = kt + Text("PK").foregroundColor(Color.dyn(0xA3620A, 0xEFC48B)) }
                    if fk { kt = kt + Text(pk ? " FK" : "FK").foregroundColor(blue) }
                    if uq { kt = kt + Text("UQ").foregroundColor(Color.dyn(0x6B7280, 0x858B99)) }
                    if pk || fk || uq { g.draw(kt.font(.system(size: 10, weight: .bold, design: .monospaced)), at: CGPoint(x: 10, y: y + erdRow / 2), anchor: .leading) }
                    g.draw(Text("\(c.str("name") ?? "")\(c.bool("null") == true ? "?" : "")").font(.system(size: 12, weight: pk ? .bold : .regular, design: .monospaced)).foregroundColor(Color.uiInk), at: CGPoint(x: n.kx, y: y + erdRow / 2), anchor: .leading)
                    g.draw(Text(c.str("type") ?? "").font(.system(size: 12, design: .monospaced)).foregroundColor(Color.uiInk3), at: CGPoint(x: n.w - 10, y: y + erdRow / 2), anchor: .trailing)
                }
                let on = sel == n.id
                g.stroke(box, with: .color(on || hl.contains(n.id) ? blue : Color.dyn(0xC9CED6, 0x3E4249)), lineWidth: on ? 2 : 1)
            }
        }
    }
}

/// 다른 도구에 붙여 넣기: Mermaid erDiagram (GitHub·Notion 이 그려 줌)
func erdMermaid(_ erd: [String: Any]) -> String {
    let id = { (s: String) -> String in let r = s.replacingOccurrences(of: "[^A-Za-z0-9_-]", with: "_", options: .regularExpression); return r.isEmpty ? "x" : r }
    let ty = { (s: String?) in (s ?? "unknown").replacingOccurrences(of: "[^A-Za-z0-9_()\\[\\]-]", with: "_", options: .regularExpression) }
    var out = ["erDiagram"]
    let tables = erd.list("tables")
    for t in tables {
        for c in t.list("columns") {
            guard let fk = c.str("fk") else { continue }
            let (pt, _) = fkParts(fk)
            let one = c.bool("unique") == true || (c.bool("pk") == true && t.list("columns").filter { $0.bool("pk") == true }.count == 1)
            out.append("  \(id(pt)) \(c.bool("null") == true ? "|o" : "||")\(c.bool("declared") == true ? "--" : "..")\(one ? "o|" : "o{") \(id(t.str("name") ?? "")) : \"\(c.str("name") ?? "")\"")
        }
    }
    for t in tables {
        out.append("  \(id(t.str("name") ?? "")) {")
        for c in t.list("columns") {
            let keys = [c.bool("pk") == true ? "PK" : nil, c.str("fk") != nil ? "FK" : nil, c.bool("unique") == true && c.bool("pk") != true ? "UK" : nil].compactMap { $0 }.joined(separator: ", ")
            let note = c.str("note").map { " \"\($0.replacingOccurrences(of: "\"", with: "'"))\"" } ?? ""
            out.append("    \(ty(c.str("type"))) \(id(c.str("name") ?? ""))\(keys.isEmpty ? "" : " \(keys)")\(note)")
        }
        out.append("  }")
    }
    return out.joined(separator: "\n")
}

/// DBML (dbdiagram.io)
func erdDbml(_ erd: [String: Any]) -> String {
    let nm = { (s: String) in s.range(of: "^[A-Za-z_][A-Za-z0-9_]*$", options: .regularExpression) != nil ? s : "\"\(s.replacingOccurrences(of: "\"", with: ""))\"" }
    let q = { (s: String) in "'\(s.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "'", with: "\\'"))'" }
    var out: [String] = []
    for t in erd.list("tables") {
        out.append("Table \(nm(t.str("name") ?? ""))\(t.str("desc").map { " [note: \(q($0))]" } ?? "") {")
        for c in t.list("columns") {
            var set: [String] = []
            if c.bool("pk") == true { set.append("pk") }
            if c.bool("unique") == true, c.bool("pk") != true { set.append("unique") }
            if c.bool("null") != true, c.bool("pk") != true { set.append("not null") }
            if let fk = c.str("fk") { let (pt, pc) = fkParts(fk); set.append("ref: > \(nm(pt)).\(nm(pc))") }
            if let n = c.str("note") { set.append("note: \(q(n))") }
            var type = "unknown"
            if let ty = c.str("type") {
                let compact = ty.replacingOccurrences(of: ",\\s*", with: ",", options: .regularExpression)
                type = compact.range(of: "^[A-Za-z0-9_(),]+$", options: .regularExpression) != nil ? compact : "\"\(ty.replacingOccurrences(of: "\"", with: ""))\""
            }
            out.append("  \(nm(c.str("name") ?? "")) \(type)\(set.isEmpty ? "" : " [\(set.joined(separator: ", "))]")")
        }
        out.append("}")
        out.append("")
    }
    return out.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines) + "\n"
}

/// 고른 테이블 자세히 (오른쪽)
struct ErdDetail: View {
    @ObservedObject var m: ProjectModel

    var body: some View {
        let ed = m.map?.dict("erd")?.dict("data")
        let tables = ed?.list("tables") ?? []
        if let t = tables.first(where: { $0.str("id") == m.sel }) {
            let name = t.str("name") ?? ""
            let cols = t.list("columns")
            let byName = Dictionary(tables.map { ($0.str("name") ?? "", $0) }, uniquingKeysWith: { a, _ in a })
            let outs = cols.filter { $0.str("fk") != nil }
            let ins: [([String: Any], [String: Any])] = tables.flatMap { x in x.list("columns").filter { c in c.str("fk").map { fkParts($0).0 == name } ?? false }.map { (c: $0, other: x) } }.map { ($0.c, $0.other) }
            let uses = t.strs("comps").compactMap { cid in m.comps.first { $0.str("id") == cid } }
            HStack(alignment: .firstTextBaseline) {
                Text(name).font(.system(size: 15, weight: .bold))
                Spacer()
                Button("닫기") { m.sel = nil }.controlSize(.small).keyboardShortcut(.cancelAction)
            }
            Text("테이블\(t.str("group").map { " · \($0)" } ?? "") · 컬럼 \(cols.count)개").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            if let d = t.str("desc") { Text(d).font(.system(size: 13)).fixedSize(horizontal: false, vertical: true) }
            Text("컬럼").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 6)
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 4) {
                GridRow { ForEach(["키", "이름", "타입", "NULL", "설명"], id: \.self) { Text($0).font(.system(size: 11.5, weight: .semibold)).foregroundStyle(Color.uiInk3) } }
                ForEach(cols.indices, id: \.self) { i in
                    let c = cols[i]
                    GridRow {
                        Text([c.bool("pk") == true ? "PK" : nil, c.str("fk") != nil ? "FK" : nil, c.bool("unique") == true && c.bool("pk") != true ? "UQ" : nil].compactMap { $0 }.joined(separator: " "))
                            .font(.system(size: 10.5, weight: .bold, design: .monospaced)).foregroundStyle(Color.dyn(0xA3620A, 0xEFC48B))
                        Text(c.str("name") ?? "").font(.system(size: 12, design: .monospaced))
                        Text(c.str("type") ?? "").font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk3)
                        Text(c.bool("null") == true ? "허용" : "").font(.system(size: 12))
                        Text([c.str("fk").map { "→ \($0)\(c.bool("declared") == true ? "" : " (코드로 이음)")" }, c.str("note")].compactMap { $0 }.joined(separator: " · ")).font(.system(size: 12)).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            if !outs.isEmpty {
                Text("가리키는 테이블").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 6)
                ForEach(outs.indices, id: \.self) { i in
                    let c = outs[i]
                    let other = byName[fkParts(c.str("fk") ?? "").0]
                    HStack(spacing: 6) {
                        if let o = other { jumpPill(o.str("name") ?? "") { m.pick(o.str("id")) } }
                        Text("\(c.str("name") ?? "") → \(c.str("fk") ?? "")").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                    }
                }
            }
            if !ins.isEmpty {
                Text("이 테이블을 가리키는 테이블").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 6)
                ForEach(ins.indices, id: \.self) { i in
                    HStack(spacing: 6) {
                        jumpPill(ins[i].1.str("name") ?? "") { m.pick(ins[i].1.str("id")) }
                        Text("\(ins[i].1.str("name") ?? "").\(ins[i].0.str("name") ?? "")").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                    }
                }
            }
            if !uses.isEmpty {
                Text("읽고 쓰는 구성요소").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 6)
                FlowLayout(spacing: 4) { ForEach(uses.indices, id: \.self) { i in jumpPill(uses[i].str("name") ?? "") { m.pick(uses[i].str("id"), tab: "dev") } } }
            }
            let files = t.strs("files")
            if !files.isEmpty {
                Text("정의한 곳").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 6)
                FlowLayout(spacing: 4) { ForEach(files, id: \.self) { fileChip($0) } }
            }
        } else {
            Text("고른 테이블이 그림에 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
            Button("닫기") { m.sel = nil }.controlSize(.small)
        }
    }
}

// MARK: - HTML 로 저장 (웹 화면과 같은 문서)

/// 보이지 않는 웹 화면을 띄워 웹과 같은 문서(그림 SVG·표)를 만들고 코드 폴더의 docs/architecture.html 에 저장한다
@MainActor final class MapExporter: NSObject, WKNavigationDelegate {
    static let shared = MapExporter()
    private var views: [String: WKWebView] = [:]
    private var ready: CheckedContinuation<Void, Never>?

    /// 앱 비밀 값이 바뀌면 옛 값을 담은 화면을 버린다 (다음 저장 때 새로 연다)
    func forget() { views.removeAll() }

    func export(_ pid: Int, force: Bool = false, device: String? = nil) async throws -> String {
        let v = try await webView(device)
        let r = try await v.callAsyncJavaScript("return await window.hfExportMap(pid, force)", arguments: ["pid": pid, "force": force], contentWorld: .page)
        guard let path = r as? String else { throw NSError(domain: "hf", code: 1, userInfo: [NSLocalizedDescriptionKey: "문서를 만들지 못했어요"]) }
        return path
    }

    /// 기기마다 하나 (다른 Mac 의 프로젝트는 그 Mac 의 기록으로 문서를 만들고 그 Mac 의 코드 폴더에 저장)
    private func webView(_ device: String?) async throws -> WKWebView {
        let key = device ?? ""
        if let v = views[key], (try? await v.evaluateJavaScript("typeof window.hfExportMap")) as? String == "function" { return v }
        let v = WKWebView(frame: CGRect(x: 0, y: 0, width: 1200, height: 800), configuration: WKWebViewConfiguration())
        v.navigationDelegate = self
        views[key] = v
        v.load(URLRequest(url: Server.shared.webURL("#para", body: true, device: device)))
        await withCheckedContinuation { c in ready = c }
        for _ in 0..<50 {
            if (try? await v.evaluateJavaScript("typeof window.hfExportMap")) as? String == "function" { return v }
            try? await Task.sleep(nanoseconds: 200_000_000)
        }
        throw NSError(domain: "hf", code: 2, userInfo: [NSLocalizedDescriptionKey: "문서를 만들 화면을 열지 못했어요"])
    }

    nonisolated func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        Task { @MainActor in ready?.resume(); ready = nil }
    }
    nonisolated func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        Task { @MainActor in ready?.resume(); ready = nil }
    }
    nonisolated func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        Task { @MainActor in ready?.resume(); ready = nil }
    }
}
