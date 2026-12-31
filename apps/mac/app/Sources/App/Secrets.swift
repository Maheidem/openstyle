import Foundation
import Security

/// Keeps the secrets in memory. For the tests and for the check of a build: they never open the Keychain of the person.
final class MemorySecrets: SecretStore, @unchecked Sendable {
    private let lock = NSLock()
    private var all: [String: String] = [:]
    /// The tests set it: the store refuses each change.
    var broken = false

    /// The names that the core asked for.
    var asked: [String] { lock.withLock { names } }
    private var names: [String] = []

    func get(name: String) -> String? { lock.withLock { names.append(name); return all[name] } }
    func set(name: String, value: String?) throws {
        if broken { throw CoreError.Setup(text: "The Keychain did not save the key.") }
        lock.withLock { all[name] = value }
    }
}

/// The Keychain of the person. Each item belongs to this app, so another app has to ask.
final class KeychainSecrets: SecretStore, @unchecked Sendable {
    private let service: String
    private let lock = NSLock()
    /// The model list asks often. `nil` in it: there is no such secret.
    private var known: [String: String?] = [:]

    init(service: String = Bundle.main.bundleIdentifier ?? "com.openstyle.app.native-dev") { self.service = service }

    private func query(_ name: String) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: name]
    }

    func get(name: String) -> String? {
        lock.withLock {
            if let value = known[name] { return value }
            var found: CFTypeRef?
            let status = SecItemCopyMatching(query(name).merging([kSecReturnData: true, kSecMatchLimit: kSecMatchLimitOne]) { $1 } as CFDictionary, &found)
            let value = (found as? Data).flatMap { String(data: $0, encoding: .utf8) }
            // Locked or refused: the next question can work.
            if status == errSecSuccess || status == errSecItemNotFound { known[name] = .some(value) }
            return value
        }
    }

    func set(name: String, value: String?) throws {
        try lock.withLock {
            var status: OSStatus
            if let value {
                let data: [CFString: Any] = [kSecValueData: Data(value.utf8)]
                status = SecItemUpdate(query(name) as CFDictionary, data as CFDictionary)
                if status == errSecItemNotFound { status = SecItemAdd(query(name).merging(data) { $1 } as CFDictionary, nil) }
            } else {
                status = SecItemDelete(query(name) as CFDictionary)
                if status == errSecItemNotFound { status = errSecSuccess }
            }
            guard status == errSecSuccess else {
                known[name] = nil
                let reason = SecCopyErrorMessageString(status, nil) as String? ?? "error \(status)"
                throw CoreError.Setup(text: "The Keychain did not save the key: \(reason)")
            }
            known[name] = .some(value)
        }
    }
}
