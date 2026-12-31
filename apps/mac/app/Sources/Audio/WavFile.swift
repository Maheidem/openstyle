import Foundation

/// A 16 kHz mono PCM16 file with the canonical header of 44 bytes.
/// The header is correct after each write, so a crash loses at most the last chunk.
final class WavFile {
    private let file: FileHandle
    private var bytes: UInt32 = 0

    /// It never writes over a file.
    init(_ url: URL) throws {
        try Self.header(0).write(to: url, options: .withoutOverwriting)
        file = try FileHandle(forUpdating: url)
    }

    func append(_ samples: Data) throws {
        try file.seekToEnd()
        try file.write(contentsOf: samples)
        bytes += UInt32(samples.count)
        try file.seek(toOffset: 0)
        try file.write(contentsOf: Self.header(bytes))
    }

    func close() throws { try file.close() }

    private static func header(_ bytes: UInt32) -> Data {
        var d = Data()
        func text(_ s: String) { d.append(contentsOf: s.utf8) }
        func number<T: FixedWidthInteger>(_ n: T) { withUnsafeBytes(of: n.littleEndian) { d.append(contentsOf: $0) } }
        text("RIFF"); number(36 + bytes); text("WAVE")
        text("fmt "); number(UInt32(16)); number(UInt16(1)); number(UInt16(1)) // PCM, mono
        number(UInt32(16_000)); number(UInt32(32_000)); number(UInt16(2)); number(UInt16(16))
        text("data"); number(bytes)
        return d
    }
}
