// 묻는 창 (웹의 HF.ask 와 같은 쓰임): 제목 · 설명 · 칸(한 줄 글 · 여러 줄 글 · 고르기) · 확인 단추. async 로 답(칸의 값들)을 받는다, 취소면 nil
import SwiftUI

struct AskField: Identifiable {
    enum Kind { case text, multiline, options([(value: String, label: String, disabled: Bool)]) }
    let id = UUID()
    let label: String
    var value: String
    var kind: Kind = .text
    var placeholder = ""
}

final class AskRequest: Identifiable {
    let id = UUID()
    let title: String
    let body: String
    let ok: String
    let danger: Bool
    var fields: [AskField]
    let wide: Bool
    fileprivate var cont: CheckedContinuation<[String]?, Never>?
    init(title: String, body: String, ok: String, danger: Bool, fields: [AskField], wide: Bool) {
        self.title = title; self.body = body; self.ok = ok; self.danger = danger; self.fields = fields; self.wide = wide
    }
}

@MainActor final class Asker: ObservableObject {
    @Published var current: AskRequest?

    func ask(_ title: String, _ body: String = "", ok: String = "확인", danger: Bool = false, fields: [AskField] = [], wide: Bool = false) async -> [String]? {
        // 시험: HF_ASK_AUTO=1 이면 창을 띄우지 않고 기본값으로 확인한 것처럼 (물은 제목은 표준 오류로)
        if ProcessInfo.processInfo.environment["HF_ASK_AUTO"] != nil {
            FileHandle.standardError.write("ask: \(title) → \(fields.map(\.value))\n".data(using: .utf8)!)
            return fields.map(\.value)
        }
        if let c = current { finish(c, nil) }
        let r = AskRequest(title: title, body: body, ok: ok, danger: danger, fields: fields, wide: wide)
        return await withCheckedContinuation { cont in
            r.cont = cont
            current = r
        }
    }

    func finish(_ r: AskRequest, _ values: [String]?) {
        let c = r.cont
        r.cont = nil
        if current?.id == r.id { current = nil }
        c?.resume(returning: values)
    }
}

/// 묻는 창의 칸 값들 (@State 매크로 없이)
final class AskValues: ObservableObject {
    @Published var v: [String]
    init(_ v: [String]) { self.v = v }
}

struct AskSheet: View {
    let req: AskRequest
    let done: ([String]?) -> Void
    @StateObject private var vals: AskValues

    init(req: AskRequest, done: @escaping ([String]?) -> Void) {
        self.req = req
        self.done = done
        _vals = StateObject(wrappedValue: AskValues(req.fields.map(\.value)))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(req.title).font(.system(size: 15, weight: .semibold))
            if !req.body.isEmpty {
                ScrollView { Text(req.body).font(.system(size: 12.5)).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled) }
                    .frame(maxHeight: 170)
            }
            ForEach(Array(req.fields.enumerated()), id: \.element.id) { i, f in
                VStack(alignment: .leading, spacing: 4) {
                    Text(f.label).font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary).lineLimit(2)
                    switch f.kind {
                    case .text:
                        TextField(f.placeholder, text: $vals.v[i]).textFieldStyle(.roundedBorder)
                    case .multiline:
                        TextEditor(text: $vals.v[i])
                            .font(.system(size: 13, design: req.wide ? .monospaced : .default))
                            .frame(minHeight: req.wide ? 320 : 70)
                            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.secondary.opacity(0.3)))
                    case .options(let opts):
                        Picker("", selection: $vals.v[i]) {
                            ForEach(opts, id: \.value) { o in Text(o.label).tag(o.value).disabled(o.disabled) }
                        }
                        .labelsHidden()
                    }
                }
            }
            HStack {
                Spacer()
                Button("취소") { done(nil) }.keyboardShortcut(.cancelAction)
                Button(req.ok) { done(vals.v) }
                    .keyboardShortcut(.defaultAction)
                    .tint(req.danger ? .red : .accentColor)
            }
        }
        .padding(20)
        .frame(width: req.wide ? 680 : 460)
    }
}

extension View {
    /// 이 화면에 묻는 창을 붙인다
    func asker(_ a: Asker) -> some View {
        sheet(item: Binding(get: { a.current }, set: { if $0 == nil, let c = a.current { a.finish(c, nil) } })) { r in
            AskSheet(req: r) { v in a.finish(r, v) }
        }
    }
}
