import Foundation

/// Secrets in memory, for tests and development. Phase 0 has no other store: the Keychain and
/// the `api_keys` table of the released app wait for a decision of the owner.
final class MemorySecrets: SecretStore, @unchecked Sendable {
    private let lock = NSLock()
    private var all: [String: String] = [:]

    /// The names that the core asked for.
    var asked: [String] { lock.withLock { names } }
    private var names: [String] = []

    func get(name: String) -> String? { lock.withLock { names.append(name); return all[name] } }
    func set(name: String, value: String?) { lock.withLock { all[name] = value } }
}
