import Foundation

struct Memory: Equatable {
    var stability: Double
    var difficulty: Double
}

struct ConceptState: Equatable {
    var memory: Memory
    var firstDay: Int64
    var lastDay: Int64

    var fadesOn: Int64 { lastDay + Int64(Fsrs().interval(memory.stability)) }
}

struct Fsrs {
    static let weights: [Double] = [0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912, 0.0658, 0.1542]
    static let curve = 0.9
    static let retentions = [0.9, 0.85, 0.8, 0.75]
    static var retention: Double {
        let set = UserDefaults.standard.double(forKey: "retention")
        return retentions.contains(set) ? set : 0.75
    }
    static let maxInterval = 36500

    let w = Fsrs.weights

    static func rating(_ score: Double) -> Double {
        score < 50 ? 1 : min(max(2 + 2 * (score - 50) / 50, 2), 4)
    }

    private func lapsed(_ rating: Double) -> Bool { rating < 1.5 }
    private var decay: Double { -w[20] }
    private var factor: Double { pow(Fsrs.curve, 1 / decay) - 1 }

    func retrievability(_ days: Double, _ stability: Double) -> Double {
        pow(1 + factor * max(days, 0) / stability, decay)
    }

    func interval(_ stability: Double) -> Int {
        let days = stability / factor * (pow(Fsrs.retention, 1 / decay) - 1)
        return min(max(Int(days.rounded()), 1), Fsrs.maxInterval)
    }

    private func initialStability(_ rating: Double) -> Double {
        if lapsed(rating) { return max(w[0], 0.001) }
        let r = min(max(rating, 2), 4)
        let (low, high) = (r.rounded(.down), r.rounded(.up))
        let (a, b) = (max(w[Int(low) - 1], 0.001), max(w[Int(high) - 1], 0.001))
        return exp(log(a) + (log(b) - log(a)) * (r - low))
    }

    private func initialDifficulty(_ rating: Double) -> Double {
        w[4] - exp(w[5] * (rating - 1)) + 1
    }

    private func nextDifficulty(_ difficulty: Double, _ rating: Double) -> Double {
        let delta = -w[6] * (rating - 3)
        let damped = difficulty + delta * (10 - difficulty) / 9
        let reverted = w[7] * initialDifficulty(4) + (1 - w[7]) * damped
        return min(max(reverted, 1), 10)
    }

    private func recalled(_ m: Memory, _ r: Double, _ rating: Double) -> Double {
        let hard = rating < 3 ? pow(w[15], 3 - max(rating, 2)) : 1
        let easy = rating > 3 ? pow(w[16], min(rating, 4) - 3) : 1
        let grows = exp(w[8]) * (11 - m.difficulty) * pow(m.stability, -w[9]) * (exp(w[10] * (1 - r)) - 1)
        return m.stability * (1 + grows * hard * easy)
    }

    private func forgot(_ m: Memory, _ r: Double) -> Double {
        let long = w[11] * pow(m.difficulty, -w[12]) * (pow(m.stability + 1, w[13]) - 1) * exp(w[14] * (1 - r))
        let short = m.stability / exp(w[17] * w[18])
        return min(long, short)
    }

    private func sameDay(_ m: Memory, _ rating: Double) -> Double {
        var grows = exp(w[17] * (rating - 3 + w[18])) * pow(m.stability, -w[19])
        if rating >= 3 { grows = max(grows, 1) }
        return m.stability * grows
    }

    func first(_ rating: Double) -> Memory {
        Memory(stability: initialStability(rating), difficulty: min(max(initialDifficulty(rating), 1), 10))
    }

    func next(_ m: Memory, _ days: Int, _ rating: Double) -> Memory {
        let difficulty = nextDifficulty(m.difficulty, rating)
        let stability: Double
        if days == 0 {
            stability = sameDay(m, rating)
        } else {
            let r = retrievability(Double(days), m.stability)
            stability = lapsed(rating) ? forgot(m, r) : recalled(m, r, rating)
        }
        return Memory(stability: min(max(stability, 0.001), 36500), difficulty: difficulty)
    }
}
