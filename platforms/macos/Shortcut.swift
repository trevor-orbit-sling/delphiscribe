import AppKit
import Carbon

@MainActor
final class Shortcut {
    private var tap: CFMachPort?
    private var source: CFRunLoopSource?
    private var pressed = false
    private var escapePressed = false

    var shouldStart: () -> Bool = { false }
    var active: () -> Bool = { false }
    var onPress: () -> Void = {}
    var onRelease: () -> Void = {}
    var onCancel: () -> Void = {}

    func attach() -> Bool {
        if tap != nil { return true }
        let events = (1 << CGEventType.keyDown.rawValue) | (1 << CGEventType.keyUp.rawValue)
        let pointer = Unmanaged.passUnretained(self).toOpaque()
        guard let port = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: CGEventMask(events),
            callback: Self.handle,
            userInfo: pointer
        ), let runLoop = CFMachPortCreateRunLoopSource(nil, port, 0) else { return false }
        tap = port
        source = runLoop
        CFRunLoopAddSource(CFRunLoopGetMain(), runLoop, .commonModes)
        CGEvent.tapEnable(tap: port, enable: true)
        return true
    }

    func detach() {
        if let tap { CFMachPortInvalidate(tap) }
        if let source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
        tap = nil
        source = nil
        pressed = false
        escapePressed = false
    }

    private nonisolated static let handle: CGEventTapCallBack = { _, type, event, pointer in
        guard let pointer else { return Unmanaged.passUnretained(event) }
        let shortcut = Unmanaged<Shortcut>.fromOpaque(pointer).takeUnretainedValue()
        let consume = MainActor.assumeIsolated { shortcut.consume(type, event) }
        return consume ? nil : Unmanaged.passUnretained(event)
    }

    private func consume(_ type: CGEventType, _ event: CGEvent) -> Bool {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
            pressed = false
            escapePressed = false
            DispatchQueue.main.async { [weak self] in self?.onRelease() }
            return false
        }
        let key = event.getIntegerValueField(.keyboardEventKeycode)
        let down = type == .keyDown
        if key == kVK_Escape {
            if !down, escapePressed {
                escapePressed = false
                return true
            }
            if down, active() {
                escapePressed = true
                DispatchQueue.main.async { [weak self] in self?.onCancel() }
                return true
            }
        }
        guard key == kVK_F8 else { return false }
        if !down {
            guard pressed else { return false }
            pressed = false
            DispatchQueue.main.async { [weak self] in self?.onRelease() }
            return true
        }
        if pressed { return true }
        let modifiers: CGEventFlags = [.maskAlternate, .maskCommand, .maskControl, .maskShift]
        guard event.flags.intersection(modifiers).isEmpty,
              event.getIntegerValueField(.keyboardEventAutorepeat) == 0,
              shouldStart() else { return false }
        pressed = true
        DispatchQueue.main.async { [weak self] in self?.onPress() }
        return true
    }
}
