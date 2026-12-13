import Foundation
import PencilKit
import SwiftUI

extension Tutor {
    func clockIn() {
        clockOut()
        guard let s = sheet else { return }
        let now = wall
        switch s.current {
        case .slide(let folder, _)?, .attempt(let folder, _)?: clock = (now, now, folder, "slide")
        case .card(let folder, _)?: clock = (now, now, folder, "card")
        case .feedback(let at)?: clock = feedback(at).map { (now, now, $0.folder, "feedback") }
        case nil: break
        }
    }

    func clockOut() {
        guard let c = clock else { return }
        clock = nil
        let seconds = Double(min(wall, c.active + Tutor.idle) - c.at) / 1000
        guard seconds >= 1 else { return }
        let studied = Studied(at: c.at, seconds: seconds.rounded(), folder: c.folder, kind: c.kind)
        Store.logStudied(studied)
        self.studied.append(studied)
    }

    func touch() {
        guard let c = clock else { return }
        if wall - c.active > Tutor.idle { clockIn() } else { clock?.active = wall }
    }

    func paused() {
        clockOut()
    }

    func resumed() {
        if clock == nil, sheet != nil { clockIn() }
    }
}
