import Foundation
import HuggingFace
import MLX
import MLXHuggingFace
import MLXLMCommon
import MLXVLM
import Tokenizers

actor LocalModel {
    static let shared = LocalModel()
    static let configuration = VLMRegistry.qwen3VL4BInstruct4Bit
    static let name = "Qwen3-VL 4B"
    static let maxPixels = 1_000_000

    private var container: ModelContainer?

    func load(progress: @escaping @Sendable (Double) -> Void) async throws {
        if container != nil { return }
        MLX.Memory.cacheLimit = 256 * 1024 * 1024
        container = try await VLMModelFactory.shared.loadContainer(
            from: #hubDownloader(),
            using: #huggingFaceTokenizerLoader(),
            configuration: LocalModel.configuration,
            progressHandler: { progress($0.fractionCompleted) }
        )
    }

    func mark(system: String, prompt: String, images: [URL]) async throws -> String {
        guard let container else { throw CancellationError() }
        let session = ChatSession(
            container,
            instructions: system,
            generateParameters: GenerateParameters(maxTokens: 2048, temperature: 0),
            processing: UserInput.Processing(maxPixels: LocalModel.maxPixels)
        )
        return try await session.respond(
            to: prompt,
            images: images.map { UserInput.Image(source: .url($0)) },
            videos: [],
            audios: []
        )
    }

    func unload() {
        container = nil
        MLX.Memory.clearCache()
    }
}
