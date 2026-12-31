import CryptoKit
import Foundation
import Security

/// Keeps the secrets in memory. For the tests and for the check of a build: they never open the Keychain of the person.
final class MemorySecrets: SecretStore, @unchecked Sendable {
    private let lock = NSLock()
    private var all: [String: String] = [:]
    /// The tests set it: the store refuses each change.
    var broken = false
    /// Only the secrets whose name starts so.
    var brokenFor: String?

    /// The names that the core asked for.
    var asked: [String] { lock.withLock { names } }
    private var names: [String] = []

    func get(name: String) throws -> String? {
        lock.withLock { names.append(name) }
        if broken || brokenFor.map(name.hasPrefix) == true { throw CoreError.Setup(text: "The Keychain does not answer.") }
        return lock.withLock { all[name] }
    }
    func set(name: String, value: String?) throws {
        if broken { throw CoreError.Setup(text: "The Keychain did not save the key.") }
        lock.withLock { all[name] = value }
    }
}

/// The four calls of the Keychain. A test gives its own.
struct Keychain {
    var copy: (CFDictionary, UnsafeMutablePointer<CFTypeRef?>?) -> OSStatus = SecItemCopyMatching
    var add: (CFDictionary, UnsafeMutablePointer<CFTypeRef?>?) -> OSStatus = SecItemAdd
    var update: (CFDictionary, CFDictionary) -> OSStatus = SecItemUpdate
    var delete: (CFDictionary) -> OSStatus = SecItemDelete
}

/// The Keychain of the person. Each item belongs to this app, so another app has to ask. Each data folder has its own items.
final class KeychainSecrets: SecretStore, @unchecked Sendable {
    private let service: String, keychain: Keychain
    private let lock = NSLock()
    /// The model list asks often. `nil` in it: there is no such secret.
    private var known: [String: String?] = [:]

    init(_ dir: URL, service: String = Bundle.main.bundleIdentifier ?? "com.openstyle.app.native-dev", keychain: Keychain = Keychain()) {
        // `realpath` needs a path that exists. Else the first start would use another name than the next ones.
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let real = realpath(dir.path, nil)
        defer { free(real) }
        let path = real.map { String(cString: $0) } ?? dir.path
        let folder = SHA256.hash(data: Data(path.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()
        (self.service, self.keychain) = ("\(service).\(folder)", keychain)
    }

    private func query(_ name: String) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: name]
    }

    /// Only "not found" is no secret. All else is an error, and then nobody takes an older key.
    func get(name: String) throws -> String? {
        try lock.withLock {
            if let value = known[name] { return value }
            var found: CFTypeRef?
            let status = keychain.copy(query(name).merging([kSecReturnData: true, kSecMatchLimit: kSecMatchLimitOne]) { $1 } as CFDictionary, &found)
            if status == errSecItemNotFound {
                known[name] = .some(nil)
                return nil
            }
            guard status == errSecSuccess, let value = (found as? Data).flatMap({ String(data: $0, encoding: .utf8) }) else {
                throw Self.fault("The Keychain does not give the key", status)
            }
            known[name] = .some(value)
            return value
        }
    }

    /// After an error the old value stays, here and in the Keychain.
    func set(name: String, value: String?) throws {
        try lock.withLock {
            var status: OSStatus
            if let value {
                let data: [CFString: Any] = [kSecValueData: Data(value.utf8)]
                status = keychain.update(query(name) as CFDictionary, data as CFDictionary)
                if status == errSecItemNotFound { status = keychain.add(query(name).merging(data) { $1 }.merging([kSecAttrAccessible: kSecAttrAccessibleWhenUnlockedThisDeviceOnly]) { $1 } as CFDictionary, nil) }
            } else {
                status = keychain.delete(query(name) as CFDictionary)
                if status == errSecItemNotFound { status = errSecSuccess }
            }
            guard status == errSecSuccess else { throw Self.fault("The Keychain did not save the key", status) }
            known[name] = .some(value)
        }
    }

    private static func fault(_ text: String, _ status: OSStatus) -> CoreError {
        .Setup(text: "\(text): \(SecCopyErrorMessageString(status, nil) as String? ?? "error \(status)")")
    }
}
