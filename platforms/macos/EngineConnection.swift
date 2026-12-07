import Foundation
#if canImport(Darwin)
import Darwin
#elseif canImport(Glibc)
import Glibc
#endif

struct EngineEvent: Decodable, Sendable {
    let event: String
    var id: Int?
    var delta: String?
    var full: String?
    var text: String?
    var message: String?
    var needsRecovery: Bool?

    enum CodingKeys: String, CodingKey {
        case event, id, delta, full, text, message
        case needsRecovery = "needs_recovery"
    }
}

private struct EngineRequest: Encodable, Sendable {
    let op: String
    let id: Int
    var pcm: String?
}

enum EngineStderrEvent: Sendable {
    case receivedOutput
    case finished(bytes: Int, capped: Bool)
    case readFailed
}

final class EngineConnection: @unchecked Sendable {
    private let process: Process
    private let input: FileHandle
    private let writer = DispatchQueue(label: "DelphiScribe.engine-input")
    private let receive: @Sendable (EngineEvent) -> Void

    init(
        executable: URL,
        model: URL,
        runtime: URL,
        stderrReport: (@Sendable (EngineStderrEvent) -> Void)? = nil,
        receive: @escaping @Sendable (EngineEvent) -> Void
    ) throws {
        let process = Process()
        let input = Pipe()
        let output = Pipe()
        let errors = stderrReport.map { _ in Pipe() }
        process.executableURL = executable
        process.arguments = ["--model", model.path, "--runtime", runtime.path]
        process.standardInput = input
        process.standardOutput = output
        if let errors { process.standardError = errors }
        else { process.standardError = FileHandle.nullDevice }
        self.process = process
        self.input = input.fileHandleForWriting
        self.receive = receive
        try process.run()

        if let errors, let stderrReport {
            let reader = errors.fileHandleForReading
            DispatchQueue.global(qos: .utility).async {
                Self.drainStderr(reader, report: stderrReport)
            }
        }

        let reader = output.fileHandleForReading
        DispatchQueue.global(qos: .userInitiated).async {
            let decoder = JSONDecoder()
            var pending = Data()
            var reportedFailure = false
            do {
                while let bytes = try Self.receiveBytes(reader) {
                    pending.append(bytes)
                    while let newline = pending.firstIndex(of: 10) {
                        let line = pending[..<newline]
                        pending.removeSubrange(...newline)
                        let event = try decoder.decode(EngineEvent.self, from: Data(line))
                        reportedFailure = reportedFailure || (event.event == "error" && event.id == nil)
                        receive(event)
                    }
                }
                if !reportedFailure {
                    receive(EngineEvent(event: "error", message: "The local decoder stopped. Reload it from the menu."))
                }
            } catch {
                receive(EngineEvent(event: "error", message: "The local decoder connection was interrupted."))
            }
        }
    }

    func command(_ op: String, id: Int) {
        send(EngineRequest(op: op, id: id))
    }

    func audio(_ pcm: Data, id: Int) {
        let packetLimit = 32_000
        for offset in stride(from: pcm.startIndex, to: pcm.endIndex, by: packetLimit) {
            let packet = pcm[offset..<min(offset + packetLimit, pcm.endIndex)]
            send(EngineRequest(op: "audio", id: id, pcm: packet.base64EncodedString()))
        }
    }

    func stop() {
        writer.async { [input] in try? input.close() }
        if process.isRunning { process.terminate() }
    }

    private static func drainStderr(_ handle: FileHandle, report: (EngineStderrEvent) -> Void) {
        let limit = 65_536
        var bytes = 0
        var capped = false
        do {
            while let chunk = try receiveBytes(handle) {
                if bytes == 0 { report(.receivedOutput) }
                // Drain the pipe to keep the decoder moving. Never decode or log its contents.
                let room = limit - bytes
                capped = capped || chunk.count > room
                bytes += min(chunk.count, room)
            }
        } catch {
            report(.readFailed)
        }
        if bytes > 0 { report(.finished(bytes: bytes, capped: capped)) }
    }

    private static func receiveBytes(_ handle: FileHandle) throws -> Data? {
        // A short pipe read must deliver the first ready/text event immediately.
        var buffer = [UInt8](repeating: 0, count: 16_384)
        while true {
            let count = buffer.withUnsafeMutableBytes {
                read(handle.fileDescriptor, $0.baseAddress, $0.count)
            }
            if count > 0 { return Data(buffer.prefix(count)) }
            if count == 0 { return nil }
            if errno != EINTR { throw CocoaError(.fileReadUnknown) }
        }
    }

    private func send(_ request: EngineRequest) {
        writer.async { [input, receive] in
            do {
                var encoded = try JSONEncoder().encode(request)
                encoded.append(10)
                try input.write(contentsOf: encoded)
            } catch {
                receive(EngineEvent(event: "error", id: request.id, message: "The local decoder could not receive audio."))
            }
        }
    }
}
