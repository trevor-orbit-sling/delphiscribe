import Foundation
import CryptoKit
import SwiftUI

struct LiveModel: Decodable {
    let filename: String
    let url: URL
    let bytes: Int64
    let sha256: String

    func verify(_ file: URL) throws -> Bool {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        guard try handle.seekToEnd() == UInt64(bytes) else { return false }
        try handle.seek(toOffset: 0)
        var digest = SHA256()
        while let data = try handle.read(upToCount: 1 << 20), !data.isEmpty {
            try Task.checkCancellation()
            digest.update(data: data)
        }
        return digest.finalize().map { String(format: "%02x", $0) }.joined() == sha256
    }
}

@MainActor
final class ModelSettings: ObservableObject {
    enum State: Equatable {
        case missing, checking, downloading(Int), verifying, downloaded, local(String), failed(String), cancelled
    }

    @Published private(set) var state = State.checking
    @Published var color = RimColor(rawValue: UserDefaults.standard.string(forKey: "rimColor") ?? "") ?? .ice {
        didSet { UserDefaults.standard.set(color.rawValue, forKey: "rimColor") }
    }
    @Published var particles = UserDefaults.standard.bool(forKey: "particles") {
        didSet { UserDefaults.standard.set(particles, forKey: "particles") }
    }
    @Published var sounds = !UserDefaults.standard.bool(forKey: "muteChimes") {
        didSet { UserDefaults.standard.set(!sounds, forKey: "muteChimes") }
    }
    @Published var engineStatus = "Starting DelphiScribe"
    var ready: ((URL) -> Void)?
    var needsRepair: (() -> Void)?
    private let spec: LiveModel?
    private let folder: URL
    private var task: URLSessionDownloadTask?
    private var monitor: Timer?
    private var verification: Task<Void, Never>?
    private var generation = 0

    init() {
        spec = Bundle.main.url(forResource: "live-english", withExtension: "json")
            .flatMap { try? Data(contentsOf: $0) }
            .flatMap { try? JSONDecoder().decode(LiveModel.self, from: $0) }
        folder = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/DelphiScribe/models", isDirectory: true)
    }

    var busy: Bool { task != nil || verification != nil }

    /// Preserve models selected or placed by hand in earlier versions.
    func prepare(selected: URL?, needsSetup: () -> Void) {
        guard !busy else { return }
        guard let spec else {
            state = .failed("The speech model catalog is missing. Reinstall DelphiScribe.")
            needsSetup()
            return
        }
        let files = FileManager.default
        let managed = destination(spec)
        let legacy = folder.appendingPathComponent(spec.filename)
        if let local = selected ?? (files.fileExists(atPath: managed.path) ? nil : legacy),
           local.standardizedFileURL != managed.standardizedFileURL, files.isReadableFile(atPath: local.path) {
            state = .local(local.lastPathComponent)
            ready?(local)
        } else if files.fileExists(atPath: managed.path) {
            state = .checking
            verify(managed, spec: spec, installing: false)
        } else {
            state = .missing
            needsSetup()
        }
    }

    func install() {
        guard !busy, let spec else { return }
        UserDefaults.standard.set(true, forKey: "modelDownloadAttempted")
        generation += 1
        let attempt = generation
        let directory = destination(spec).deletingLastPathComponent()
        let partial = directory.appendingPathComponent(UUID().uuidString + ".partial")
        do { try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true) }
        catch { state = .failed("Couldn’t create the model folder. Check your free space and try again."); return }
        state = .downloading(0)
        let transfer = URLSession.shared.downloadTask(with: spec.url) { [weak self] url, response, error in
            // URLSession releases its temporary file when this callback returns.
            let staged = Result<Void, Error> {
                guard error == nil, let url, let http = response as? HTTPURLResponse,
                      (200..<300).contains(http.statusCode) else { throw URLError(.badServerResponse) }
                try FileManager.default.moveItem(at: url, to: partial)
            }
            Task { @MainActor in
                guard let self, self.generation == attempt else {
                    try? FileManager.default.removeItem(at: partial)
                    return
                }
                self.stopMonitor()
                self.task = nil
                switch staged {
                case .success:
                    self.state = .verifying
                    self.verify(partial, spec: spec, installing: true)
                case .failure:
                    try? FileManager.default.removeItem(at: partial)
                    self.state = .failed("Download failed. Check your connection and free space, then try again.")
                }
            }
        }
        task = transfer
        monitor = Timer.scheduledTimer(withTimeInterval: 0.2, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.task === transfer else { return }
                let percent = Int(min(100, 100 * transfer.countOfBytesReceived / spec.bytes))
                if self.state != .downloading(percent) { self.state = .downloading(percent) }
            }
        }
        transfer.resume()
    }

    func cancel() {
        generation += 1
        task?.cancel()
        task = nil
        verification?.cancel()
        verification = nil
        stopMonitor()
        state = .cancelled
    }

    private func stopMonitor() {
        monitor?.invalidate()
        monitor = nil
    }

    private func destination(_ spec: LiveModel) -> URL {
        folder.appendingPathComponent("verified", isDirectory: true).appendingPathComponent(spec.filename)
    }

    private func verify(_ file: URL, spec: LiveModel, installing: Bool) {
        let attempt = generation
        let check = Task.detached(priority: .utility) { try spec.verify(file) }
        verification = Task {
            defer { if installing { try? FileManager.default.removeItem(at: file) } }
            let result = await withTaskCancellationHandler(operation: { await check.result }, onCancel: { check.cancel() })
            guard generation == attempt, !Task.isCancelled else { return }
            verification = nil
            do {
                guard try result.get() else {
                    state = .failed("Model verification failed. Download the model again.")
                    if !installing { needsRepair?() }
                    return
                }
                let final = destination(spec)
                if installing {
                    let files = FileManager.default
                    if files.fileExists(atPath: final.path) { _ = try files.replaceItemAt(final, withItemAt: file) }
                    else { try files.moveItem(at: file, to: final) }
                    UserDefaults.standard.removeObject(forKey: "model")
                }
                state = .downloaded
                ready?(final)
            } catch {
                state = .failed("Couldn’t read or install the model. Check free space and try again.")
                if !installing { needsRepair?() }
            }
        }
    }
}
