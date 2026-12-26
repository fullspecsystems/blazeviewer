// The two small networks that tell speakers apart (task #307), on Core ML: the Swift half of `voice_networks.rs`,
// which calls this **by class name through the Objective-C runtime**, on the job's own thread. ⚠ Keep the names in
// step. What's done with the answers is shared Rust (`speakers.rs` in blaze-app-core).
//
// pyannote's community-1, as FluidInference converted it for Core ML (CC-BY-4.0). The files are downloaded when
// somebody asks for it.
import CoreML
import Foundation

@objc(BlazeVoiceNetworks)
final class VoiceNetworks: NSObject {
    /// Ten seconds at 16 kHz.
    static let samples = 160_000
    /// The moments in them, for the networks.
    static let frames = 589
    /// How loud it is in each band, a hundred times a second.
    private static let (bands, steps) = (80, 998)

    private let voices: MLModel
    private let prints: MLModel

    @objc(openIn:error:) static func open(folder: String) throws -> VoiceNetworks {
        try VoiceNetworks(folder: URL(fileURLWithPath: folder))
    }

    init(folder: URL) throws {
        // Not on the graphics chip: that's a little faster, but takes a gigabyte, and it has pictures to show.
        let settings = MLModelConfiguration()
        settings.computeUnits = .cpuAndNeuralEngine
        let load = { (name: String) in
            try MLModel(contentsOf: folder.appendingPathComponent("\(name).mlmodelc"), configuration: settings)
        }
        voices = try load("Segmentation")
        prints = try load("Embedding")
    }

    /// 32-bit samples of whole windows, one after the other. A byte for each moment: which voices are heard, as a class.
    @objc(whoIn:error:) func who(in sound: Data) throws -> Data {
        let count = sound.count / 4 / Self.samples
        let input = try Self.array([count, 1, Self.samples], sound)
        let answer = try Self.numbers(voices, ["audio": input], "log_probs")
        guard answer.shape.count == 3, answer.shape[0] == count, answer.shape[1] == Self.frames else { throw Self.odd }
        let classes = answer.shape[2]
        return answer.withUnsafeShapedBufferPointer { all, _, strides in
            var likeliest = Data(capacity: count * Self.frames)
            for window in 0..<count {
                for frame in 0..<Self.frames {
                    let at = window * strides[0] + frame * strides[1]
                    let best = (0..<classes).max { all[at + $0 * strides[2]] < all[at + $1 * strides[2]] }
                    likeliest.append(UInt8(best ?? 0))
                }
            }
            return likeliest
        }
    }

    /// One window's bands, and for each voice in it a mark for every moment. The voice prints, one after the other.
    @objc(printsIn:marked:error:) func prints(in window: Data, marked: Data) throws -> Data {
        let input = try Self.array([1, 1, Self.bands, Self.steps], window)
        var found = Data()
        let size = Self.frames * 4
        for at in stride(from: 0, to: marked.count, by: size) {
            let marks = try Self.array([1, Self.frames], marked[(marked.startIndex + at)...].prefix(size))
            let print = try Self.numbers(prints, ["fbank_features": input, "weights": marks], "embedding")
            print.scalars.withUnsafeBufferPointer { found.append(Data(buffer: $0)) }
        }
        return found
    }

    private static func array(_ shape: [Int], _ numbers: Data) throws -> MLMultiArray {
        let array = try MLMultiArray(shape: shape.map { $0 as NSNumber }, dataType: .float32)
        guard numbers.count == array.count * 4 else { throw odd }
        array.withUnsafeMutableBytes { to, _ in _ = numbers.copyBytes(to: to) }
        return array
    }

    private static func numbers(
        _ model: MLModel, _ input: [String: MLMultiArray], _ name: String
    ) throws -> MLShapedArray<Float> {
        let answer = try model.prediction(from: MLDictionaryFeatureProvider(dictionary: input))
        guard let array = answer.featureValue(for: name)?.multiArrayValue else { throw odd }
        return MLShapedArray<Float>(converting: array)
    }

    private static var odd: NSError {
        NSError(
            domain: "BlazeVoiceNetworks", code: 1,
            userInfo: [NSLocalizedDescriptionKey: "The speaker models answered something else"])
    }
}
