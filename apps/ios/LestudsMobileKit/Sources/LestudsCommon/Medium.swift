import Foundation

/// The kind of an item, as the Rust core names it.
public enum Medium: String, Codable, CaseIterable, Sendable, Hashable {
    case article, paper, video, book, project, course, podcast

    /// The Tabler icon name for this kind (a file in `Resources/Icons`).
    public var tablerIcon: String {
        switch self {
        case .article: "article"
        case .paper: "file-text"
        case .video: "player-play"
        case .book: "book"
        case .project: "code"
        case .course: "school"
        case .podcast: "headphones"
        }
    }

    /// `Article`, `Paper` and so on, for VoiceOver where the Rust label is not at hand.
    public var title: String { rawValue.capitalized }
}
