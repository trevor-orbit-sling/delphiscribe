import AppKit
import SwiftUI
import AVFoundation
import ApplicationServices
import Darwin
import OSLog

@main
@MainActor
enum DelphiScribe {
    static func main() {
        signal(SIGPIPE, SIG_IGN)
        let app = NSApplication.shared
        let controller = Controller()
        app.delegate = controller
        app.setActivationPolicy(.accessory)
        withExtendedLifetime(controller) { app.run() }
    }
}

@MainActor
private final class Controller: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private struct Session {
        let id: Int
        let target: DictationTarget
        var mayInsert = true
        var recording = true
        var level = 0.0
        var needsRecovery = false
    }

    private let overlay = RecordingOverlay()
    private let shortcut = Shortcut()
    private let diagnostics = Logger(subsystem: "io.delphiscribe.desktop", category: "dictation")
    private var engine: EngineConnection?
    private var ready = false
    private var microphone: Microphone?
    private var session: Session?
    private var engineGeneration = 0
    private var nextID = 1
    private var timer: Timer?
    private var targetPoll = 0
    private var nextFrame: CGRect?
    private var statusItem: NSStatusItem!
    private var status: NSMenuItem!
    private var copy: NSMenuItem!
    private var palette: NSMenu = NSMenu()
    private var particlesItem: NSMenuItem!
    private var raw = ""
    private var chime: NSSound?
    private let models = ModelSettings()
    private var settingsWindow: NSWindow?
    private var activeModel: URL?
    private var chimesItem: NSMenuItem!
    private var statusText: String {
        get { status.title }
        set { status.title = newValue; models.engineStatus = newValue }
    }
    private var verboseDiagnostics = UserDefaults.standard.bool(forKey: "verboseDiagnostics")
    private var microphoneChanges: NSObjectProtocol?
    private var applicationChanges: NSObjectProtocol?
    private var screensLocked: NSObjectProtocol?

    func applicationDidFinishLaunching(_ notification: Notification) {
        configureMenu()
        shortcut.shouldStart = { [weak self] in
            guard let self else { return false }
            let allowed = self.ready && self.session == nil && AXIsProcessTrusted() &&
                AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
            if !allowed {
                self.diagnose("event=shortcut_ignored ready=\(self.ready) session_active=\(self.session != nil)")
            }
            return allowed
        }
        shortcut.active = { [weak self] in self?.session != nil }
        shortcut.onPress = { [weak self] in self?.start() }
        shortcut.onRelease = { [weak self] in self?.finish() }
        shortcut.onCancel = { [weak self] in self?.cancel() }
        applicationChanges = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.checkTarget() }
        }
        screensLocked = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.sessionDidResignActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.markTargetChanged(reason: "session_inactive")
                self?.finish()
            }
        }
        microphoneChanges = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.finish() }
        }
        models.ready = { [weak self] model in
            self?.activeModel = model
            self?.reload()
        }
        models.needsRepair = { [weak self] in
            self?.statusText = "Check the speech model in Settings"
            self?.openSettings()
        }
        let path = ProcessInfo.processInfo.environment["DELPHISCRIBE_LIVE_MODEL"] ?? UserDefaults.standard.string(forKey: "model")
        models.prepare(selected: path.map { URL(fileURLWithPath: $0) }) {
            statusText = "Set up Live English in Settings"
            openSettings()
            if !UserDefaults.standard.bool(forKey: "modelDownloadAttempted") { models.install() }
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        models.cancel()
        microphone?.stop()
        endSession()
        shortcut.detach()
        engine?.stop()
        if let applicationChanges { NSWorkspace.shared.notificationCenter.removeObserver(applicationChanges) }
        if let screensLocked { NSWorkspace.shared.notificationCenter.removeObserver(screensLocked) }
        if let microphoneChanges { NotificationCenter.default.removeObserver(microphoneChanges) }
    }

    func menuWillOpen(_ menu: NSMenu) {
        copy.isEnabled = !raw.isEmpty
        for item in palette.items { item.state = item.title == models.color.rawValue ? .on : .off }
        particlesItem.state = models.particles ? .on : .off
        chimesItem.state = models.sounds ? .on : .off
        attachShortcutIfAllowed()
    }

    private func configureMenu() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        let icon = Bundle.main.url(forResource: "delphiscribe-status", withExtension: "png")
            .flatMap { NSImage(contentsOf: $0) }
        icon?.size = NSSize(width: 16, height: 16)
        icon?.isTemplate = true
        statusItem.button?.image = icon ?? NSImage(systemSymbolName: "waveform", accessibilityDescription: "DelphiScribe")
        statusItem.button?.setAccessibilityLabel("DelphiScribe")
        statusItem.button?.toolTip = "DelphiScribe"
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = self
        status = NSMenuItem(title: "Starting DelphiScribe", action: nil, keyEquivalent: "")
        status.isEnabled = false
        menu.addItem(status)
        menu.addItem(item("Settings…", #selector(openSettings), key: ","))
        menu.addItem(item("Set Up Permissions…", #selector(requestPermissions)))
        menu.addItem(item("Choose Local Model…", #selector(chooseModel)))
        menu.addItem(item("Reload Engine", #selector(reload)))
        let diagnostics = item("Verbose Diagnostics", #selector(toggleDiagnostics(_:)))
        diagnostics.state = verboseDiagnostics ? .on : .off
        menu.addItem(diagnostics)
        menu.addItem(item("Getting Started", #selector(openGuide)))
        menu.addItem(.separator())
        for color in RimColor.allCases {
            palette.addItem(item(color.rawValue, #selector(selectColor(_:))))
        }
        let colors = NSMenuItem(title: "Recording Color", action: nil, keyEquivalent: "")
        colors.submenu = palette
        menu.addItem(colors)
        particlesItem = item("Particles", #selector(toggleParticles(_:)))
        menu.addItem(particlesItem)
        chimesItem = item("Cabin Call Chimes", #selector(toggleChimes(_:)))
        chimesItem.state = models.sounds ? .on : .off
        menu.addItem(chimesItem)
        copy = item("Copy Last Dictation", #selector(copyLast))
        copy.isEnabled = false
        menu.addItem(copy)
        menu.addItem(.separator())
        menu.addItem(item("Quit DelphiScribe", #selector(quit), key: "q"))
        statusItem.menu = menu
    }

    private func item(_ title: String, _ action: Selector, key: String = "") -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = self
        return item
    }

    @objc private func openSettings() {
        if settingsWindow == nil {
            let view = SettingsView(model: models, choose: { [weak self] in self?.chooseModel() },
                                    permissions: { [weak self] in self?.requestPermissions() })
            let window = NSWindow(contentViewController: NSHostingController(rootView: view))
            window.title = "DelphiScribe Settings"
            window.isReleasedWhenClosed = false
            window.center()
            settingsWindow = window
        }
        NSApp.activate(ignoringOtherApps: true)
        settingsWindow?.makeKeyAndOrderFront(nil)
    }

    @objc private func requestPermissions() {
        guard session == nil else { return }
        _ = AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary)
        _ = CGRequestListenEventAccess()
        AVCaptureDevice.requestAccess(for: .audio) { [weak self] _ in
            DispatchQueue.main.async {
                self?.attachShortcutIfAllowed()
                self?.refreshReadyStatus()
            }
        }
        attachShortcutIfAllowed()
    }

    private func attachShortcutIfAllowed() {
        if AXIsProcessTrusted(), CGPreflightListenEventAccess() { _ = shortcut.attach() }
    }

    @objc private func chooseModel() {
        guard session == nil, !models.busy else { return }
        let picker = NSOpenPanel()
        picker.canChooseDirectories = false
        picker.allowsMultipleSelection = false
        picker.message = "Choose the local Parakeet Unified English GGUF file."
        picker.prompt = "Use Model"
        NSApp.activate(ignoringOtherApps: true)
        if picker.runModal() == .OK, let selected = picker.url {
            UserDefaults.standard.set(selected.path, forKey: "model")
            models.prepare(selected: selected) { openSettings() }
        }
    }

    @objc private func reload() {
        guard session == nil else { return }
        ready = false
        engineGeneration += 1
        let generation = engineGeneration
        engine?.stop()
        engine = nil
        let files = FileManager.default
        let env = ProcessInfo.processInfo.environment
        guard let model = activeModel, files.isReadableFile(atPath: model.path) else {
            statusText = "Set up Live English in Settings"
            return
        }
        let executable = env["DELPHISCRIBE_ENGINE"].map { URL(fileURLWithPath: $0) }
            ?? Bundle.main.url(forAuxiliaryExecutable: "delphiscribe-engine")
        let runtime = env["DELPHISCRIBE_RUNTIME"].map { URL(fileURLWithPath: $0, isDirectory: true) }
            ?? Bundle.main.privateFrameworksURL
        guard let executable, let runtime, files.isExecutableFile(atPath: executable.path) else {
            diagnose("event=engine_unavailable reason=decoder_missing")
            statusText = "The local decoder is missing"
            return
        }
        statusText = "Loading local speech model"
        diagnose("event=engine_start")
        let stderrReport: (@Sendable (EngineStderrEvent) -> Void)?
        if verboseDiagnostics {
            stderrReport = { [weak self] event in
                DispatchQueue.main.async {
                    guard let self, self.engineGeneration == generation else { return }
                    switch event {
                    case .receivedOutput:
                        self.diagnose("event=engine_stderr_output")
                    case let .finished(bytes, capped):
                        self.diagnose("event=engine_stderr_finished bytes=\(bytes) capped=\(capped)")
                    case .readFailed:
                        self.diagnose("event=engine_stderr_read_failed")
                    }
                }
            }
        } else {
            stderrReport = nil
        }
        do {
            engine = try EngineConnection(
                executable: executable, model: model, runtime: runtime, stderrReport: stderrReport
            ) { [weak self] event in
                DispatchQueue.main.async {
                    guard let self, self.engineGeneration == generation else { return }
                    self.receive(event)
                }
            }
        } catch {
            diagnose("event=engine_unavailable reason=launch_failed code=\((error as NSError).code)")
            statusText = "The local decoder could not start"
        }
    }

    private func refreshReadyStatus() {
        guard ready else { return }
        if !AXIsProcessTrusted() || !CGPreflightListenEventAccess() ||
            AVCaptureDevice.authorizationStatus(for: .audio) != .authorized {
            statusText = "Set up recording permissions"
        } else if !shortcut.attach() {
            statusText = "Could not register F8"
        } else {
            statusText = "Hold F8 to dictate"
        }
    }

    private func start() {
        guard session == nil, ready, let engine else {
            if ready { statusText = "Focus an accessible text field first" }
            return
        }
        let id = nextID
        nextID = nextID == Int(UInt32.max) ? 1 : nextID + 1
        guard let target = DictationTarget(report: reporter(for: id)) else {
            statusText = "Focus an accessible text field first"
            return
        }
        session = Session(id: id, target: target)
        nextFrame = target.frame
        targetPoll = 0
        engine.command("start", id: id)
        do {
            microphone = try Microphone { [weak self] pcm, level in
                engine.audio(pcm, id: id)
                DispatchQueue.main.async {
                    guard self?.session?.id == id else { return }
                    self?.session?.level = level
                }
            }
        } catch {
            diagnose("event=capture_failed code=\((error as NSError).code)", id: id)
            engine.command("cancel", id: id)
            endSession()
            statusText = error.localizedDescription
            return
        }
        statusText = "Recording locally"
        diagnose("event=capture_started", id: id)
        play("cabin-call-start")
        draw()
        let timer = Timer(timeInterval: 1.0 / 30, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.draw() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    private func finish() {
        guard let current = session, current.recording else { return }
        session?.recording = false
        microphone?.stop()
        microphone = nil
        session?.level = 0
        statusText = "Finishing dictation"
        diagnose("event=capture_stopped", id: current.id)
        engine?.command("finish", id: current.id)
        play("cabin-call-stop")
    }

    private func cancel() {
        guard let id = session?.id else { return }
        session?.recording = false
        microphone?.stop()
        microphone = nil
        engine?.command("cancel", id: id)
        diagnose("event=capture_cancelled", id: id)
        endSession()
        refreshReadyStatus()
    }

    private func receive(_ event: EngineEvent) {
        switch event.event {
        case "ready":
            ready = true
            diagnose("event=engine_ready")
            attachShortcutIfAllowed()
            refreshReadyStatus()
        case "text":
            guard event.id == session?.id, let current = session else { return }
            if let full = event.full, !full.isEmpty { raw = full }
            if let delta = event.delta, !delta.isEmpty,
               !(current.mayInsert && current.target.insert(delta, report: reporter(for: current.id))) {
                markTargetChanged(reason: "insertion_refused")
                statusText = "Dictation available in Copy Last Dictation"
            }
        case "finished":
            guard event.id == session?.id else { return }
            if let text = event.text, !text.isEmpty { raw = text }
            let recover = session?.needsRecovery == true || event.needsRecovery == true
            diagnose("event=dictation_finished recovery=\(recover) engine_recovery=\(event.needsRecovery == true)", id: event.id)
            endSession()
            refreshReadyStatus()
            if recover { statusText = "Dictation available in Copy Last Dictation" }
        case "error":
            if event.id == nil || event.id == session?.id {
                diagnose("event=engine_error scope=\(event.id == nil ? "engine" : "session")", id: event.id)
                session?.recording = false
                microphone?.stop()
                microphone = nil
                if let id = event.id { engine?.command("cancel", id: id) }
                endSession()
                if event.id == nil { ready = false }
                statusText = event.message ?? "The local decoder stopped"
            }
        default:
            break
        }
    }

    private func endSession() {
        timer?.invalidate()
        timer = nil
        session = nil
        nextFrame = nil
        overlay.drawLevel(0, recording: false, color: models.color, particles: models.particles)
        overlay.orderOut(nil)
    }

    private func checkTarget() {
        guard let current = session, current.mayInsert else { return }
        let focus = current.target.focusState
        if focus != .current { markTargetChanged(reason: focus.rawValue) }
    }

    private func markTargetChanged(reason: String) {
        guard let current = session else { return }
        if current.mayInsert { diagnose("event=insertion_disabled reason=\(reason)", id: current.id) }
        session?.mayInsert = false
        session?.needsRecovery = true
        overlay.orderOut(nil)
    }

    private func draw() {
        targetPoll += 1
        if targetPoll == 3 {
            targetPoll = 0
            checkTarget()
            if session?.mayInsert == true { nextFrame = session?.target.frame }
        }
        guard let current = session, current.mayInsert, let nextFrame else {
            overlay.orderOut(nil)
            return
        }
        overlay.place(over: nextFrame)
        overlay.drawLevel(current.level, recording: current.recording, color: models.color, particles: models.particles)
    }

    private func play(_ name: String) {
        guard models.sounds, let url = Bundle.main.url(forResource: name, withExtension: "wav") else { return }
        chime?.stop()
        chime = NSSound(contentsOf: url, byReference: true)
        chime?.volume = 0.55
        chime?.play()
    }

    @objc private func selectColor(_ sender: NSMenuItem) {
        models.color = RimColor(rawValue: sender.title) ?? .ice
    }

    @objc private func toggleParticles(_ sender: NSMenuItem) {
        models.particles.toggle()
        sender.state = models.particles ? .on : .off
    }

    @objc private func toggleChimes(_ sender: NSMenuItem) {
        models.sounds.toggle()
        sender.state = models.sounds ? .on : .off
    }

    @objc private func toggleDiagnostics(_ sender: NSMenuItem) {
        verboseDiagnostics.toggle()
        UserDefaults.standard.set(verboseDiagnostics, forKey: "verboseDiagnostics")
        sender.state = verboseDiagnostics ? .on : .off
        diagnose("event=diagnostics_enabled ready=\(ready) accessibility=\(AXIsProcessTrusted()) input_monitoring=\(CGPreflightListenEventAccess()) microphone=\(AVCaptureDevice.authorizationStatus(for: .audio).rawValue)")
    }

    private func reporter(for id: Int) -> ((String) -> Void)? {
        guard verboseDiagnostics else { return nil }
        return { self.diagnose($0, id: id) }
    }

    private func diagnose(_ message: @autoclosure () -> String, id: Int? = nil) {
        guard verboseDiagnostics else { return }
        let session = id.map { String($0) } ?? "-"
        let line = message()
        diagnostics.notice("engine=\(self.engineGeneration, privacy: .public) session=\(session, privacy: .public) \(line, privacy: .public)")
    }

    @objc private func copyLast() {
        guard !raw.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(raw, forType: .string)
    }

    @objc private func openGuide() {
        if let url = Bundle.main.url(forResource: "Getting Started", withExtension: "html") {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func quit() {
        NSApp.terminate(nil)
    }
}
