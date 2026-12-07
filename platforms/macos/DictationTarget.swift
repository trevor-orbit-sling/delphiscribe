import AppKit
import ApplicationServices

@MainActor
struct DictationTarget {
    enum FocusState: String {
        case current, appChanged, windowUnavailable, windowChanged, fieldUnavailable, fieldChanged
    }

    private let pid: pid_t
    private let app: AXUIElement
    private let window: AXUIElement
    private let field: AXUIElement?
    private let terminal: Bool

    init?(report: ((String) -> Void)? = nil) {
        guard let front = NSWorkspace.shared.frontmostApplication,
              front.processIdentifier != getpid() else {
            report?("event=target_unavailable reason=no_external_frontmost_app")
            return nil
        }
        let bundle = front.bundleIdentifier
        let app = AXUIElementCreateApplication(front.processIdentifier)
        AXUIElementSetMessagingTimeout(app, 0.08)
        guard let window = Self.element(app, "AXFocusedWindow") else {
            report?("event=target_unavailable reason=window_unavailable bundle=\(Self.identifier(bundle))")
            return nil
        }
        let field = Self.element(app, "AXFocusedUIElement")
        pid = front.processIdentifier
        self.app = app
        self.window = window
        self.field = field
        terminal = [
            "com.apple.Terminal", "com.googlecode.iterm2", "com.mitchellh.ghostty",
            "net.kovidgoyal.kitty", "org.alacritty", "dev.warp.Warp-Stable", "com.github.wez.wezterm"
        ].contains(bundle ?? "")
        report?("event=target_captured bundle=\(Self.identifier(bundle)) field_present=\(field != nil) terminal=\(terminal)")
    }

    var focusState: FocusState {
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else { return .appChanged }
        guard let current = Self.element(app, "AXFocusedWindow") else { return .windowUnavailable }
        guard CFEqual(window, current) else { return .windowChanged }
        if let field {
            guard let currentField = Self.element(app, "AXFocusedUIElement") else { return .fieldUnavailable }
            guard CFEqual(field, currentField) else { return .fieldChanged }
        }
        return .current
    }

    var frame: CGRect? {
        guard let position = Self.value(window, "AXPosition"),
              let dimensions = Self.value(window, "AXSize"),
              CFGetTypeID(position) == AXValueGetTypeID(),
              CFGetTypeID(dimensions) == AXValueGetTypeID(),
              let primary = NSScreen.screens.first else { return nil }
        var point = CGPoint.zero
        var size = CGSize.zero
        guard AXValueGetValue(position as! AXValue, .cgPoint, &point),
              AXValueGetValue(dimensions as! AXValue, .cgSize, &size),
              size.width > 24, size.height > 24 else { return nil }
        return CGRect(x: point.x, y: primary.frame.maxY - point.y - size.height, width: size.width, height: size.height)
    }

    func insert(_ delta: String, report: ((String) -> Void)? = nil) -> Bool {
        let focus = focusState
        guard focus == .current else {
            report?("event=insertion_refused stage=initial_focus reason=\(focus.rawValue)")
            return false
        }
        guard !delta.isEmpty, let field else {
            report?("event=insertion_refused stage=field reason=\(field == nil ? "field_unavailable" : "empty_delta")")
            return false
        }
        guard let role = Self.value(field, "AXRole") as? String else {
            report?("event=insertion_refused stage=field reason=role_unavailable")
            return false
        }
        let subrole = Self.value(field, "AXSubrole") as? String
        report?("event=field_examined role=\(Self.identifier(role)) subrole=\(Self.identifier(subrole))")
        guard subrole != "AXSecureTextField" else {
            report?("event=insertion_refused stage=field reason=secure_field")
            return false
        }

        let editable = ["AXTextArea", "AXTextField", "AXComboBox"].contains(role)
        guard editable || terminal else {
            report?("event=insertion_refused stage=field reason=unsupported_role")
            return false
        }

        let forbidden = delta.unicodeScalars.contains { scalar in
            CharacterSet.controlCharacters.contains(scalar) && (terminal || scalar.value != 10)
        }
        guard !forbidden else {
            report?("event=insertion_refused stage=validation reason=control_character")
            return false
        }

        let text = fitAtCursor(delta, field: field, allowRead: editable && !terminal)
        if !terminal {
            var canReplace: DarwinBoolean = false
            let query = AXUIElementIsAttributeSettable(field, "AXSelectedText" as CFString, &canReplace)
            report?("event=ax_selected_text_query code=\(query.rawValue) settable=\(canReplace.boolValue)")
            if query == .success, canReplace.boolValue {
                let focus = focusState
                if focus == .current {
                    let result = AXUIElementSetAttributeValue(field, "AXSelectedText" as CFString, text as CFString)
                    report?("event=ax_selected_text_write code=\(result.rawValue) delivery=\(result == .success ? "accepted" : "failed")")
                    return result == .success
                }
                report?("event=ax_write_skipped reason=\(focus.rawValue)")
            }
        }

        // Never synthesize Return or another control key, including in terminals.
        guard !text.isEmpty, !text.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else {
            report?("event=insertion_refused stage=unicode reason=unsupported_text")
            return false
        }
        guard let source = CGEventSource(stateID: .privateState) else {
            report?("event=insertion_refused stage=unicode reason=event_source_unavailable")
            return false
        }

        // Recheck after AX reads and construct the full dispatch before typing any part.
        var events: [(CGEvent, CGEvent)] = []
        var packet = [UniChar]()
        for character in text {
            let units = Array(String(character).utf16)
            guard units.count <= 16 else {
                report?("event=insertion_refused stage=unicode reason=character_exceeds_event_limit")
                return false
            }
            if packet.count + units.count > 16 {
                guard let pair = Self.textEvents(source, packet) else {
                    report?("event=insertion_refused stage=unicode reason=event_creation_failed")
                    return false
                }
                events.append(pair)
                packet.removeAll(keepingCapacity: true)
            }
            packet.append(contentsOf: units)
        }
        if !packet.isEmpty {
            guard let pair = Self.textEvents(source, packet) else {
                report?("event=insertion_refused stage=unicode reason=event_creation_failed")
                return false
            }
            events.append(pair)
        }
        let dispatchFocus = focusState
        guard dispatchFocus == .current else {
            report?("event=insertion_refused stage=dispatch_focus reason=\(dispatchFocus.rawValue)")
            return false
        }
        for (down, up) in events {
            down.postToPid(pid)
            up.postToPid(pid)
        }
        report?("event=unicode_insert delivery=dispatched")
        return true
    }

    private static func identifier(_ value: String?) -> String {
        guard let value, !value.isEmpty, value.utf8.count <= 128,
              value.utf8.allSatisfy({
                  (48...57).contains($0) || (65...90).contains($0) || (97...122).contains($0) ||
                      $0 == 45 || $0 == 46 || $0 == 95
              }) else { return "unavailable" }
        return value
    }

    private func fitAtCursor(_ delta: String, field: AXUIElement, allowRead: Bool) -> String {
        guard allowRead, let first = delta.first, !first.isWhitespace,
              !",.!?:;)]}".contains(first),
              let prior = Self.precedingCharacter(field),
              !prior.isWhitespace, !"([{".contains(prior) else { return delta }
        return " " + delta
    }

    private static func precedingCharacter(_ field: AXUIElement) -> Character? {
        guard let selection = value(field, "AXSelectedTextRange"),
              CFGetTypeID(selection) == AXValueGetTypeID() else { return nil }
        var selected = CFRange()
        guard AXValueGetValue(selection as! AXValue, .cfRange, &selected),
              selected.location > 0 else { return nil }

        var range = CFRange(location: max(0, selected.location - 4), length: min(4, selected.location))
        guard let request = AXValueCreate(.cfRange, &range) else { return nil }
        var result: CFTypeRef?
        guard AXUIElementCopyParameterizedAttributeValue(field, "AXStringForRange" as CFString, request, &result) == .success,
              let nearby = result as? String else { return nil }
        return nearby.last
    }

    private static func textEvents(_ source: CGEventSource, _ units: [UniChar]) -> (CGEvent, CGEvent)? {
        guard let down = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
              let up = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false) else { return nil }
        units.withUnsafeBufferPointer {
            down.keyboardSetUnicodeString(stringLength: $0.count, unicodeString: $0.baseAddress)
            up.keyboardSetUnicodeString(stringLength: $0.count, unicodeString: $0.baseAddress)
        }
        down.flags = []
        up.flags = []
        return (down, up)
    }

    private static func element(_ element: AXUIElement, _ attribute: String) -> AXUIElement? {
        guard let value = value(element, attribute), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return (value as! AXUIElement)
    }

    private static func value(_ element: AXUIElement, _ attribute: String) -> CFTypeRef? {
        var result: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, attribute as CFString, &result) == .success else { return nil }
        return result
    }
}
