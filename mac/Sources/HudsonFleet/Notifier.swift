// 알림: 서버의 알림 우체통(/api/notes)을 2초마다 가져가 앱 이름으로 띄우고, 누르면 그 화면(세션 탭 등)으로 간다.
// 앱이 가져가는 동안 서버는 osascript 알림을 따로 띄우지 않는다 (누를 곳이 없던 알림).
import AppKit
import UserNotifications

struct NoteItem: Decodable { let id: UInt64; let title: String; let body: String?; let target: String? }
struct NotesReply: Decodable { let last: UInt64; let notes: [NoteItem] }

@MainActor final class Notifier: NSObject, UNUserNotificationCenterDelegate {
    static let shared = Notifier()
    /// 누른 알림의 갈 곳 (웹 주소의 #…: "#session-<id>" · "#live" · "#flows")
    var open: ((String) -> Void)?
    private var last: UInt64?
    private var ready = false

    func setUp() {
        guard !ready else { return }
        ready = true
        let c = UNUserNotificationCenter.current()
        c.delegate = self
        c.requestAuthorization(options: [.alert, .sound]) { _, _ in }
    }

    /// 새 알림을 가져와 띄운다. 앱이 막 켜졌을 때는 지난 알림을 띄우지 않고 번호만 받는다
    func poll() async {
        setUp()
        let path = last.map { "/api/notes?after=\($0)" } ?? "/api/notes"
        guard let r = try? await Server.shared.get(path, as: NotesReply.self, timeout: 5) else { return }
        let first = last == nil
        last = r.last
        if first { return }
        for n in r.notes { post(n) }
    }

    private func post(_ n: NoteItem) {
        let c = UNMutableNotificationContent()
        c.title = n.title
        c.body = n.body ?? ""
        if let t = n.target { c.userInfo = ["target": t]; c.threadIdentifier = t }
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "hf-\(n.id)", content: c, trigger: nil))
    }

    // 누르면: 앱을 앞으로, 그 화면으로
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler done: @escaping () -> Void) {
        let target = response.notification.request.content.userInfo["target"] as? String
        Task { @MainActor in
            NSApp.activate(ignoringOtherApps: true)
            NSApp.windows.first { $0.isVisible || $0.isMiniaturized }?.makeKeyAndOrderFront(nil)
            if let target { Notifier.shared.open?(target) }
            done()
        }
    }

    // 앱이 앞에 있어도 띄운다 (다른 탭을 보고 있을 수 있으므로)
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void) {
        done([.banner, .list])
    }
}
