import AVFoundation

/// Changes the sound of a source to 16 kHz mono PCM16, gives it in chunks of 100 ms and writes it to a WAV file.
final class Recorder: @unchecked Sendable {
    static let rate = 16_000.0
    /// 100 ms. Only the last chunk can be shorter.
    static let chunkBytes = 1_600 * 2

    private let source: AudioSource, wav: WavFile, chunk: (Data) -> Void
    /// All state below belongs to this queue. A slow disk does not hold the thread of the sound.
    private let queue = DispatchQueue(label: "openstyle.recorder")
    private static let onQueue = DispatchSpecificKey<ObjectIdentifier>()
    private var converter: AVAudioConverter?
    private var rest = Data()
    private var failure: Error?
    private var done = false

    /// `chunk` runs on the queue of the recorder, in the order of the sound. It may call `stop`.
    init(_ source: AudioSource, to file: URL, chunk: @escaping (Data) -> Void) throws {
        self.source = source
        self.chunk = chunk
        wav = try WavFile(file)
        queue.setSpecific(key: Self.onQueue, value: ObjectIdentifier(self))
    }

    func start() throws {
        try source.start { [weak self] buffer in
            guard let self, let mono = Self.mono(buffer) else { return }
            queue.async { self.take(mono) }
        }
    }

    /// Returns when the file is complete. An error of the disk or of the conversion arrives here. A second stop does nothing.
    func stop() throws {
        source.stop()
        // From inside `chunk`, a wait for the own queue would never end.
        if DispatchQueue.getSpecific(key: Self.onQueue) == ObjectIdentifier(self) { try end() } else { try queue.sync { try end() } }
    }

    private func end() throws {
        if done { return }
        done = true
        finishConverter()
        deliver(all: true)
        if let failure { throw failure }
        try wav.close()
    }

    private func take(_ buffer: AVAudioPCMBuffer) {
        if done { return } // a last buffer that was on its way during the stop
        if converter?.inputFormat != buffer.format {
            finishConverter() // the device changed: first the sound that the old converter still holds
            let output = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: Self.rate, channels: 1, interleaved: true)!
            converter = AVAudioConverter(from: buffer.format, to: output)
            if converter == nil { failure = failure ?? AudioError.format }
        }
        convert(buffer)
        deliver(all: false)
    }

    private func finishConverter() {
        convert(nil)
        converter = nil
    }

    /// `nil` gives the last samples that the converter holds.
    private func convert(_ buffer: AVAudioPCMBuffer?) {
        guard let converter else { return }
        var input = buffer
        while true {
            let output = AVAudioPCMBuffer(pcmFormat: converter.outputFormat, frameCapacity: 4_096)!
            var error: NSError?
            let status = converter.convert(to: output, error: &error) { _, state in
                defer { input = nil }
                state.pointee = input != nil ? .haveData : buffer == nil ? .endOfStream : .noDataNow
                return input
            }
            if let error { failure = failure ?? error }
            if output.frameLength > 0 { rest.append(Data(bytes: output.int16ChannelData![0], count: Int(output.frameLength) * 2)) }
            if status != .haveData { return }
        }
    }

    private func deliver(all: Bool) {
        while rest.count >= Self.chunkBytes || (all && !rest.isEmpty) {
            let part = Data(rest.prefix(Self.chunkBytes))
            rest = Data(rest.dropFirst(part.count))
            do { try wav.append(part) } catch { failure = failure ?? error }
            chunk(part)
        }
    }

    /// A copy with the mean of all channels: the buffer of the source is only valid during the call.
    private static func mono(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        guard let from = buffer.floatChannelData,
              let format = AVAudioFormat(standardFormatWithSampleRate: buffer.format.sampleRate, channels: 1),
              let copy = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: buffer.frameLength) else { return nil }
        let channels = Int(buffer.format.channelCount), step = buffer.stride, to = copy.floatChannelData![0]
        copy.frameLength = buffer.frameLength
        for i in 0..<Int(buffer.frameLength) {
            var sum: Float = 0
            for c in 0..<channels { sum += from[c][i * step] }
            to[i] = sum / Float(channels)
        }
        return copy
    }
}
