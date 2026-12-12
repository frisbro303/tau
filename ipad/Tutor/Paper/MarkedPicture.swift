import PencilKit
import SwiftUI
import UIKit

struct MarkedPicture: View {
    let picture: Picture
    let marks: [Mark]

    static func plain(_ typst: String) -> String {
        typst.replacingOccurrences(of: "\\/", with: "/").replacingOccurrences(of: "$", with: "").replacingOccurrences(of: "\\", with: "")
    }

    var body: some View {
        let image = UIImage(contentsOfFile: Store.work.appendingPathComponent(picture.file).path)
        GeometryReader { geo in
            let k = geo.size.width / picture.width
            ZStack(alignment: .topLeading) {
                if let image {
                    Image(uiImage: image).resizable().frame(width: geo.size.width, height: geo.size.height)
                }
                ForEach(Array(marks.enumerated()), id: \.offset) { _, mark in
                    if mark.line >= picture.first && mark.line < picture.first + picture.lines {
                        let y = (CGFloat(mark.line - picture.first) + 0.5) * Paper.spacing * k
                        Text(mark.ok ? "✓" : "✗")
                            .font(.system(size: 26 * k, weight: .bold))
                            .foregroundStyle(Paper.red)
                            .position(x: 15 * k, y: y)
                        if !mark.note.isEmpty {
                            Text(MarkedPicture.plain(mark.note))
                                .font(.custom("Bradley Hand", size: max(15, 17 * k)))
                                .foregroundStyle(Paper.red)
                                .padding(.horizontal, 6)
                                .background(Color.white.opacity(0.8))
                                .frame(maxWidth: geo.size.width * 0.38, alignment: .trailing)
                                .position(x: geo.size.width * 0.80, y: y)
                        }
                    }
                }
            }
        }
        .aspectRatio(picture.width / (Double(picture.lines) * Paper.spacing + 4), contentMode: .fit)
        .overlay(Rectangle().stroke(Color.black.opacity(0.08)))
    }
}
