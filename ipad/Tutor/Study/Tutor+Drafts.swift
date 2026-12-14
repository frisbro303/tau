import Foundation
import PencilKit
import SwiftUI

extension Tutor {
    func drafted() {
        touch()
        draftSave?.cancel()
        draftSave = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 800_000_000)
            guard !Task.isCancelled else { return }
            self?.saveDraft()
        }
    }

    func saveDraft() {
        guard let ref = sheet?.current?.card else { return }
        let url = Store.draftURL(ref)
        if canvas.empty { try? FileManager.default.removeItem(at: url) } else { try? canvas.canvas.drawing.dataRepresentation().write(to: url, options: .atomic) }
    }

    func removeDraft(_ ref: ConceptRef) {
        draftSave?.cancel()
        try? FileManager.default.removeItem(at: Store.draftURL(ref))
    }
}
