import SwiftUI
import UIKit

struct Typeset {
    struct Page {
        let image: UIImage
        let width: CGFloat
        let height: CGFloat
    }

    enum Result {
        case page(Page)
        case failed(String)
    }

    private static let queue = DispatchQueue(label: "typst", qos: .userInitiated)
    private static let cache = NSCache<NSString, Box>()

    final class Box {
        let result: Result
        init(_ result: Result) { self.result = result }
    }

    static func key(_ source: String, root: String?, width: CGFloat, size: CGFloat) -> NSString {
        "\(Int(width))|\(Int(size * 10))|\(root ?? "")|\(source)" as NSString
    }

    static func cached(_ source: String, root: String?, width: CGFloat, size: CGFloat) -> Result? {
        cache.object(forKey: key(source, root: root, width: width, size: size))?.result
    }

    static func render(_ source: String, root: String?, width: CGFloat, size: CGFloat) async -> Result {
        let key = key(source, root: root, width: width, size: size)
        if let hit = cache.object(forKey: key) { return hit.result }
        var result = await draw(source, root: root, width: width, size: size)
        for _ in 0..<6 {
            guard case .failed(let error) = result else { break }
            let missing = Packages.missing([error])
            guard !missing.isEmpty else { break }
            var got = false
            for (namespace, name, version) in missing {
                if (try? await Packages.download(namespace, name, version)) != nil { got = true }
            }
            guard got else { break }
            result = await draw(source, root: root, width: width, size: size)
        }
        cache.setObject(Box(result), forKey: key)
        return result
    }

    private static func draw(_ source: String, root: String?, width: CGFloat, size: CGFloat) async -> Result {
        let scale = await MainActor.run { UIScreen.main.scale }
        return await withCheckedContinuation { continuation in
            queue.async {
                let page = source.withCString { src in
                    (root ?? "").withCString { rootPtr in
                        Store.packages.path.withCString { packages in
                            tt_typeset(src, rootPtr, packages, Double(width), Double(size), Double(scale), nil, nil, nil)
                        }
                    }
                }
                defer { tt_free(page) }
                if let error = page.error {
                    continuation.resume(returning: .failed(String(cString: error)))
                    return
                }
                guard let png = page.png else {
                    continuation.resume(returning: .failed("nothing typeset"))
                    return
                }
                let data = Data(bytes: png, count: Int(page.len))
                guard let image = UIImage(data: data, scale: scale) else {
                    continuation.resume(returning: .failed("couldn't draw it"))
                    return
                }
                continuation.resume(returning: .page(Page(image: image, width: CGFloat(page.width), height: CGFloat(page.height))))
            }
        }
    }
}

struct TypstView: View {
    let source: String
    var root: String? = nil
    let width: CGFloat
    var size: CGFloat = 17

    @State private var result: Typeset.Result?

    var body: some View {
        Group {
            switch Typeset.cached(source, root: root, width: width, size: size) ?? result {
            case .page(let page):
                Image(uiImage: page.image)
                    .resizable()
                    .frame(width: page.width, height: page.height)
            case .failed(let why):
                VStack(alignment: .leading, spacing: 6) {
                    Text(source).font(.system(size: size * 0.9, design: .monospaced)).foregroundStyle(Paper.ink)
                    Text(why).font(.caption).foregroundStyle(Paper.red)
                }
                .frame(width: width, alignment: .leading)
            case nil:
                Color.clear.frame(width: width, height: size * 2)
            }
        }
        .task(id: "\(Int(width))|\(size)|\(root ?? "")|\(source)") {
            guard width > 10 else { return }
            result = await Typeset.render(source, root: root, width: width, size: size)
        }
    }
}
