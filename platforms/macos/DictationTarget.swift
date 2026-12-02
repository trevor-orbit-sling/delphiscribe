import AppKit
import ApplicationServices

@MainActor
struct DictationTarget {
    let pid: pid_t
    private let app: AXUIElement
    private let window: AXUIElement
    private let field: AXUIElement?
    private let terminal: Bool

    init?() {
        guard let front = NSWorkspace.shared.frontmostApplication,
              front.processIdentifier != getpid() else { return nil }
        let app = AXUIElementCreateApplication(front.processIdentifier)
        AXUIElementSetMessagingTimeout(app, 0.08)
        guard let window = Self.element(app, "AXFocusedWindow") else { return nil }
        pid = front.processIdentifier
        self.app = app
        self.window = window
        field = Self.element(app, "AXFocusedUIElement")
        terminal = [
            "com.apple.Terminal", "com.googlecode.iterm2", "com.mitchellh.ghostty",
            "net.kovidgoyal.kitty", "org.alacritty", "dev.warp.Warp-Stable", "com.github.wez.wezterm"
        ].contains(front.bundleIdentifier ?? "")
    }

    var isCurrent: Bool {
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
              let current = Self.element(app, "AXFocusedWindow"),
              CFEqual(window, current) else { return false }
        if let field {
            guard let currentField = Self.element(app, "AXFocusedUIElement") else { return false }
            return CFEqual(field, currentField)
        }
        return true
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

    func insert(_ delta: String) -> Bool {
        guard isCurrent, !delta.isEmpty, let field,
              let role = Self.value(field, "AXRole") as? String,
              (Self.value(field, "AXSubrole") as? String) != "AXSecureTextField" else { return false }

        let editable = ["AXTextArea", "AXTextField", "AXComboBox"].contains(role)
        guard editable || terminal else { return false }

        let forbidden = delta.unicodeScalars.contains { scalar in
            CharacterSet.controlCharacters.contains(scalar) && (terminal || scalar.value != 10)
        }
        guard !forbidden else { return false }

        let text = fitAtCursor(delta, field: field, allowRead: editable && !terminal)
        var canReplace: DarwinBoolean = false
        if !terminal,
           AXUIElementIsAttributeSettable(field, "AXSelectedText" as CFString, &canReplace) == .success,
           canReplace.boolValue,
           isCurrent {
            let result = AXUIElementSetAttributeValue(field, "AXSelectedText" as CFString, text as CFString)
            return result == .success
        }

        // Never synthesize Return or another control key, including in terminals.
        guard !text.isEmpty, !text.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains),
              let source = CGEventSource(stateID: .privateState) else { return false }

        // Recheck after AX reads and construct the full dispatch before typing any part.
        var events: [(CGEvent, CGEvent)] = []
        var packet = [UniChar]()
        for character in text {
            let units = Array(String(character).utf16)
            guard units.count <= 16 else { return false }
            if packet.count + units.count > 16 {
                guard let pair = Self.textEvents(source, packet) else { return false }
                events.append(pair)
                packet.removeAll(keepingCapacity: true)
            }
            packet.append(contentsOf: units)
        }
        if !packet.isEmpty {
            guard let pair = Self.textEvents(source, packet) else { return false }
            events.append(pair)
        }
        guard isCurrent else { return false }
        for (down, up) in events {
            down.postToPid(pid)
            up.postToPid(pid)
        }
        return true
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
