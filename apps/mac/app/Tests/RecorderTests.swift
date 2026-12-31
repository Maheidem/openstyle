import AVFoundation
import XCTest
@testable import Openstyle

/// Spike 0.3: from the sound of a device to 16 kHz mono PCM16. No test opens a microphone.
final class RecorderTests: XCTestCase {
    private var file: URL!

    override func setUp() { file = FileManager.default.temporaryDirectory.appending(path: "\(UUID().uuidString).wav") }
    override func tearDown() { try? FileManager.default.removeItem(at: file) }

    private func record(_ play: (Tone) -> Void) throws -> (chunks: [Data], samples: [Int16]) {
        let tone = Tone()
        var chunks: [Data] = []
        let recorder = try Recorder(tone, to: file) { chunks.append($0) }
        try recorder.start()
        play(tone)
        try recorder.stop()
        XCTAssertTrue(tone.stopped)
        let samples = chunks.reduce(Data(), +).withUnsafeBytes { Array($0.bindMemory(to: Int16.self)) }
        return (chunks, samples)
    }

    private func rms(_ s: ArraySlice<Int16>) -> Double { sqrt(s.reduce(0) { $0 + pow(Double($1) / 32_768, 2) } / Double(s.count)) }
    /// Two for each period of the tone.
    private func crossings(_ s: [Int16]) -> Int { zip(s, s.dropFirst()).filter { ($0 < 0) != ($1 < 0) }.count }

    func testEachRateOfADeviceGives16kHzMonoInChunksOf100ms() throws {
        for rate in [16_000.0, 24_000, 44_100, 48_000] {
            try? FileManager.default.removeItem(at: file)
            let (chunks, samples) = try record { $0.play(seconds: 2, rate: rate, levels: [0.5]) }
            XCTAssertEqual(Double(samples.count), 32_000, accuracy: 32, "\(rate): the length stays the same")
            XCTAssertTrue(chunks.dropLast().allSatisfy { $0.count == 3_200 }, "\(rate): 100 ms")
            XCTAssertEqual(Double(crossings(samples)), 1_760, accuracy: 4, "\(rate): the tone stays the same")
            XCTAssertEqual(rms(samples[1_000..<31_000]), 0.5 / 2.0.squareRoot(), accuracy: 0.01, "\(rate): the level stays the same")
        }
    }

    func testTwoChannelsBecomeTheirMean() throws {
        let (_, samples) = try record { $0.play(seconds: 1, rate: 48_000, levels: [0.6, 0.2]) }
        XCTAssertEqual(rms(samples[1_000..<15_000]), 0.4 / 2.0.squareRoot(), accuracy: 0.01)
    }

    /// Issue #170: after a headset connects, the rate changes during the recording.
    func testAnotherDeviceDuringTheRecordingKeepsTheTime() throws {
        let (_, samples) = try record {
            $0.play(seconds: 1, rate: 48_000, levels: [0.5])
            $0.play(seconds: 1, rate: 24_000, levels: [0.5, 0.5])
        }
        XCTAssertEqual(Double(samples.count), 32_000, accuracy: 64)
        XCTAssertEqual(Double(crossings(samples)), 1_760, accuracy: 6)
    }

    func testTheFileIsACanonicalWavWithTheSameSamples() throws {
        let (chunks, samples) = try record { $0.play(seconds: 1, rate: 48_000, levels: [0.5]) }
        let data = try Data(contentsOf: file)
        XCTAssertEqual(data.dropFirst(44), chunks.reduce(Data(), +))
        let n = UInt32(samples.count * 2)
        func number(_ at: Int) -> UInt32 { data[at..<at + 4].reversed().reduce(0) { $0 << 8 | UInt32($1) } }
        XCTAssertEqual(String(decoding: data[0..<4] + data[8..<16] + data[36..<40], as: UTF8.self), "RIFFWAVEfmt data")
        XCTAssertEqual([number(4), number(16), number(24), number(28), number(40)], [36 + n, 16, 16_000, 32_000, n])
        let read = try AVAudioFile(forReading: file) // macOS reads it too
        XCTAssertEqual(read.length, AVAudioFramePosition(samples.count))
        XCTAssertEqual(read.fileFormat.channelCount, 1)
    }

    func testTheFileIsReadableBeforeTheRecordingStops() throws {
        let tone = Tone(), first = expectation(description: "nine chunks")
        first.expectedFulfillmentCount = 9
        first.assertForOverFulfill = false
        let recorder = try Recorder(tone, to: file) { _ in first.fulfill() }
        try recorder.start()
        tone.play(seconds: 1, rate: 48_000, levels: [0.5])
        wait(for: [first], timeout: 5)
        XCTAssertGreaterThanOrEqual(try AVAudioFile(forReading: file).length, 8 * 1_600, "a write can be in progress")
        try recorder.stop()
    }

    /// The end from inside the callback gives a complete file, and each sample one time.
    func testAStopFromInsideTheCallback() throws {
        let tone = Tone(), done = expectation(description: "stopped")
        var chunks: [Data] = [], recorder: Recorder?, fault: Error?
        recorder = try Recorder(tone, to: file) {
            chunks.append($0)
            if chunks.count == 4 { do { try recorder?.stop() } catch { fault = error }; done.fulfill() }
        }
        try recorder?.start()
        tone.play(seconds: 1, rate: 16_000, levels: [0.5])
        wait(for: [done], timeout: 5)
        try recorder?.stop()
        XCTAssertNil(fault)
        XCTAssertEqual(try Data(contentsOf: file).dropFirst(44), chunks.reduce(Data(), +))
    }

    func testNeverWritesOverAFileAndReportsAMicrophoneThatIsNotAllowed() throws {
        let tone = Tone()
        tone.error = AudioError.microphoneNotAllowed
        let recorder = try Recorder(tone, to: file) { _ in }
        XCTAssertThrowsError(try recorder.start()) { XCTAssertEqual($0 as? AudioError, .microphoneNotAllowed) }
        XCTAssertThrowsError(try Recorder(Tone(), to: file) { _ in }, "the file exists")
    }
}
