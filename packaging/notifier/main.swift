import AppKit
import UserNotifications

struct Note {
    let title: String
    let body: String
    let group: String
    let url: String?

    init(title: String, body: String, group: String, url: String?) {
        self.title = title
        self.body = body
        self.group = group
        self.url = url
    }

    init?(arguments: [String]) {
        var values: [String: String] = [:]
        var rest = arguments.dropFirst()[...]
        while let flag = rest.popFirst() {
            guard flag.hasPrefix("--"), let value = rest.popFirst() else { return nil }
            values[String(flag.dropFirst(2))] = value
        }
        guard let title = values["title"], let body = values["body"] else { return nil }
        self.title = title
        self.body = body
        group = values["group"] ?? ""
        url = values["url"]
    }
}

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("flinder-notify: \(message)\n".utf8))
    exit(1)
}

func after(_ seconds: Double, _ action: @escaping () -> Void) {
    DispatchQueue.main.asyncAfter(deadline: .now() + seconds, execute: action)
}

final class Delegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    let center = UNUserNotificationCenter.current()

    func applicationWillFinishLaunching(_ notification: Notification) {
        center.delegate = self
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        if CommandLine.arguments.dropFirst() == ["--setup"] {
            setUp()
            return
        }
        guard let note = Note(arguments: CommandLine.arguments) else {
            after(10) { exit(0) }
            return
        }
        center.getNotificationSettings { settings in
            switch settings.authorizationStatus {
            case .authorized, .provisional:
                self.post(note)
            case .notDetermined:
                fail("notifications are not set up yet: run scripts/notifier and click Allow")
            default:
                fail("notifications are off for Flinder in System Settings > Notifications")
            }
        }
    }

    func setUp() {
        center.requestAuthorization(options: [.alert, .sound]) { granted, _ in
            guard granted else {
                fail("notifications are off for Flinder: turn them on in System Settings > Notifications > Flinder")
            }
            self.post(Note(title: "Flinder", body: "Price alerts will show up here.", group: "setup", url: nil))
        }
    }

    func post(_ note: Note) {
        let content = UNMutableNotificationContent()
        content.title = note.title
        content.body = note.body
        content.threadIdentifier = note.group
        content.sound = .default
        if let url = note.url {
            content.userInfo = ["url": url]
        }
        let request = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
        center.add(request) { error in
            if let error {
                fail(error.localizedDescription)
            }
            exit(0)
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        if let text = response.notification.request.content.userInfo["url"] as? String,
           let url = URL(string: text) {
            NSWorkspace.shared.open(url)
        }
        completionHandler()
        after(1) { exit(0) }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        completionHandler([.banner, .list, .sound])
    }
}

let app = NSApplication.shared
let delegate = Delegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
