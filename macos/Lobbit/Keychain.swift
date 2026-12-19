import Foundation
import Security

/// Small wrapper around generic-password Keychain items. Holds the device identity and the
/// storage key; nothing else leaves the app's data folder.
enum Keychain {
    private static let service = "dev.lobbit"

    static func read(_ account: String) -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var result: AnyObject?
        guard SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess else {
            return nil
        }
        return result as? Data
    }

    @discardableResult
    static func write(_ account: String, _ data: Data) -> Bool {
        delete(account)
        let item: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecValueData as String: data,
        ]
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }

    static func delete(_ account: String) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        SecItemDelete(query as CFDictionary)
    }
}

/// The app's two secrets, kept together in one Keychain item so that macOS asks at most once
/// when a new build (with a new code signature) first reads them.
struct Secrets: Codable {
    var identity: String
    var storageKey: Data

    private static let account = "secrets"

    /// Load the combined item; migrate the two items older builds wrote; or create new secrets.
    static func load() throws -> Secrets {
        if let data = Keychain.read(account),
           let secrets = try? JSONDecoder().decode(Secrets.self, from: data),
           secrets.storageKey.count == 32 {
            return secrets
        }
        let identity: String
        if let data = Keychain.read("identity"), let pem = String(data: data, encoding: .utf8) {
            identity = pem
        } else {
            identity = try generateIdentityPem()
        }
        let key: Data
        if let stored = Keychain.read("storage-key"), stored.count == 32 {
            key = stored
        } else {
            key = generateStorageKey()
        }
        let secrets = Secrets(identity: identity, storageKey: key)
        if secrets.save() {
            Keychain.delete("identity")
            Keychain.delete("storage-key")
        }
        return secrets
    }

    @discardableResult
    func save() -> Bool {
        guard let data = try? JSONEncoder().encode(self) else { return false }
        return Keychain.write(Self.account, data)
    }
}
