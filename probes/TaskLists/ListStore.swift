import Foundation

struct ListItem: Codable, Identifiable {
    let id: UUID
    let title: String
    var completed = false
}

struct ListStore {
    private(set) var items: [ListItem] = []
    private let storageURL: () throws -> URL

    init(storageURL: @escaping () throws -> URL = ListStore.documentsURL) {
        self.storageURL = storageURL
    }

    static func documentsURL() throws -> URL {
        let files = FileManager.default
        do {
            return try files.url(
                for: .documentDirectory, in: .userDomainMask, appropriateFor: nil, create: true
            ).appendingPathComponent("task-list.json")
        } catch {
            let expected = files.urls(for: .documentDirectory, in: .userDomainMask).first?.path ?? "(none)"
            throw StorageFailure(operation: "Documents directory", path: expected, underlying: error)
        }
    }

    mutating func load() throws {
        let url = try storageURL()
        do {
            items = try JSONDecoder().decode([ListItem].self, from: Data(contentsOf: url))
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            items = []
        } catch {
            throw StorageFailure(operation: "Read list", path: url.path, underlying: error)
        }
    }

    mutating func add(_ title: String) throws {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        try save(items + [ListItem(id: UUID(), title: trimmed)])
    }

    mutating func toggle(_ id: UUID) throws {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        var updated = items
        updated[index].completed.toggle()
        try save(updated)
    }

    mutating func delete(at offsets: IndexSet) throws {
        var updated = items
        for index in offsets.sorted(by: >) {
            guard updated.indices.contains(index) else { continue }
            updated.remove(at: index)
        }
        try save(updated)
    }

    private mutating func save(_ updated: [ListItem]) throws {
        let url = try storageURL()
        do {
            try JSONEncoder().encode(updated).write(to: url, options: .atomic)
        } catch {
            throw StorageFailure(operation: "Save list", path: url.path, underlying: error)
        }
        items = updated
    }
}

private struct StorageFailure: LocalizedError {
    let operation: String
    let path: String
    let underlying: Error

    var errorDescription: String? {
        let error = underlying as NSError
        let cause = error.userInfo[NSUnderlyingErrorKey] as? NSError
        let detail = cause.map { ", \($0.domain) \($0.code)" } ?? ""
        return "\(operation) at \(path) (\(error.domain) \(error.code)\(detail))"
    }
}
