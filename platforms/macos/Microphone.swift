import AVFoundation
import Foundation

enum MicrophoneFailure: LocalizedError {
    case unavailable, conversion

    var errorDescription: String? {
        switch self {
        case .unavailable: "No working microphone is available."
        case .conversion: "Could not convert the microphone audio."
        }
    }
}

private final class AudioDelivery: @unchecked Sendable {
    private let lock = NSLock()
    private var stopped = false

    func forward(_ operation: () -> Void) {
        lock.lock()
        defer { lock.unlock() }
        if !stopped { operation() }
    }

    func stop() {
        lock.lock()
        stopped = true
        lock.unlock()
    }
}

@MainActor
final class Microphone {
    private let engine = AVAudioEngine()
    private let delivery = AudioDelivery()

    init(receive: @escaping @Sendable (Data, Double) -> Void) throws {
        let input = engine.inputNode
        let source = input.outputFormat(forBus: 0)
        guard source.sampleRate > 0, source.channelCount > 0 else {
            throw MicrophoneFailure.unavailable
        }
        guard let target = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true),
              let converter = AVAudioConverter(from: source, to: target) else {
            throw MicrophoneFailure.conversion
        }
        converter.primeMethod = .none
        let delivery = self.delivery
        input.installTap(onBus: 0, bufferSize: 1_024, format: source) { buffer, _ in
            delivery.forward {
                let expectedFrames = ceil(Double(buffer.frameLength) * target.sampleRate / source.sampleRate)
                guard let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: AVAudioFrameCount(expectedFrames + 64)) else {
                    return
                }
                var supplied = false
                var failure: NSError?
                let status = converter.convert(to: output, error: &failure) { _, state in
                    guard !supplied else {
                        state.pointee = .noDataNow
                        return nil
                    }
                    supplied = true
                    state.pointee = .haveData
                    return buffer
                }
                guard status != .error, failure == nil, output.frameLength > 0,
                      let samples = output.int16ChannelData?[0] else {
                    return
                }
                let frames = Int(output.frameLength)
                let pcm = Data(bytes: samples, count: frames * MemoryLayout<Int16>.size)
                let energy = UnsafeBufferPointer(start: samples, count: frames).reduce(0.0) { energy, sample in
                    let normalized = Double(sample) / 32_768
                    return energy + normalized * normalized
                }
                receive(pcm, min(1, sqrt(energy / Double(frames)) * 5))
            }
        }
        engine.prepare()
        do {
            try engine.start()
        } catch {
            input.removeTap(onBus: 0)
            throw error
        }
    }

    func stop() {
        // Block new packets before finish is queued on the decoder pipe.
        delivery.stop()
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
    }
}
