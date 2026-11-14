import Foundation
import Darwin
import Security

private let anchor = "com.apple/000.auraclash.guard"
private let rootPath = "/Library/Application Support/AuraClashGuard"
private let socketPath = "/var/run/io.github.auraclash.guard.sock"
private let helperPath = "/Library/PrivilegedHelperTools/io.github.auraclash.guard"
private let serviceName = "io.github.auraclash.guard"
private let plistPath = "/Library/LaunchDaemons/io.github.auraclash.guard.plist"

struct GuardError: Error { let code: String; init(_ code: String) { self.code = code } }
struct GuardPolicy: Codable, Equatable {
    let endpoint: String
    let port: UInt16
    let tun: String
    func validate() throws {
        guard port > 0, (tun.isEmpty || tun.range(of: #"^utun[0-9]{1,3}$"#, options: .regularExpression) != nil),
              publicIP(endpoint) else { throw GuardError("INVALID_POLICY") }
    }
    func rules(_ tx: String, blocked: Bool) throws -> String {
        try validate()
        guard UUID(uuidString: tx) != nil else { throw GuardError("INVALID_TRANSACTION") }
        let label = "aura-" + tx.lowercased()
        var lines = ["pass out quick on lo0 all no state label \"\(label).loop\""]
        for (i, destination) in ["255.255.255.255", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"].enumerated() {
            lines.append("pass out quick inet proto udp from any port 68 to \(destination) port 67 no state label \"\(label).dhcp\(i)\"")
        }
        for (i, destination) in ["fe80::/10", "ff02::/16"].enumerated() {
            for (j, kind) in [133, 135, 136].enumerated() {
                lines.append("pass out quick inet6 proto ipv6-icmp from any to \(destination) icmp6-type \(kind) no state label \"\(label).nd\(i * 3 + j)\"")
            }
        }
        if !blocked {
            let family = endpoint.contains(":") ? "inet6" : "inet"
            if !tun.isEmpty { lines.append("pass out quick on \(tun) all no state label \"\(label).tun\"") }
            lines += [
                "pass out quick \(family) proto tcp from any to \(endpoint) port \(port) flags any no state label \"\(label).tcp\"",
                "pass out quick \(family) proto udp from any to \(endpoint) port \(port) no state label \"\(label).udp\""
            ]
        }
        lines.append("block drop out quick all label \"\(label).deny\"")
        return lines.joined(separator: "\n") + "\n"
    }
}
func publicIP(_ text: String) -> Bool {
    guard !text.isEmpty, text.utf8.count <= 45, text.utf8.allSatisfy({ (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0) || $0 == 46 || $0 == 58 }) else { return false }
    var v4 = in_addr()
    if inet_pton(AF_INET, text, &v4) == 1 {
        let n = UInt32(bigEndian: v4.s_addr)
        let a = n >> 24, b = (n >> 16) & 255, c = (n >> 8) & 255
        return !(a == 0 || a == 10 || a == 127 || a >= 224 || (a == 169 && b == 254)
            || (a == 172 && b >= 16 && b <= 31) || (a == 192 && b == 168)
            || (a == 100 && b >= 64 && b <= 127) || (a == 198 && (b == 18 || b == 19))
            || (a == 192 && b == 0 && (c == 0 || c == 2)) || (a == 198 && b == 51 && c == 100)
            || (a == 203 && b == 0 && c == 113))
    }
    var v6 = in6_addr()
    guard inet_pton(AF_INET6, text, &v6) == 1 else { return false }
    let bytes = withUnsafeBytes(of: &v6) { Array($0) }
    if bytes.prefix(10).allSatisfy({ $0 == 0 }) && bytes[10] == 255 && bytes[11] == 255 { return false }
    return bytes[0] & 0xe0 == 0x20 && !(bytes[0] == 0x20 && bytes[1] == 0x01 && bytes[2] == 0x0d && bytes[3] == 0xb8)
}
struct Journal: Codable {
    var version = 1
    var transaction: String
    var owner: UInt32
    var phase: String
    var policy: GuardPolicy
    var tokens: [String]
    var boot: String
    var error: String?
}
struct Request: Codable {
    let version: Int
    let action: String
    let transaction: String?
    let policy: GuardPolicy?
    let resetConnections: Bool?
}
struct Reply: Codable {
    var protocolVersion = 1
    var ok: Bool
    var installed = true
    var armed: Bool
    var blocked: Bool
    var phase: String
    var transaction: String?
    var error: String?
}
protocol GuardBackend {
    var now: TimeInterval { get }
    var boot: String { get }
    func load() throws -> Journal?
    func save(_ journal: Journal?) throws
    func pf(_ args: [String], _ input: String?) throws -> String
    func hasInterface(_ name: String) -> Bool
}
final class GuardEngine {
    let backend: GuardBackend
    var journal: Journal?
    var lastBeat: TimeInterval = 0
    var deadline: TimeInterval = 0
    init(_ backend: GuardBackend) throws {
        self.backend = backend
        self.journal = try backend.load()
    }
    func preflight() throws {
        let root = try backend.pf(["-sr"], nil).split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        guard root == [#"anchor "com.apple/*" all"#] else { throw GuardError("PF_ROOT_CONFLICT") }
        let siblings = try backend.pf(["-a", "com.apple", "-s", "Anchors"], nil)
            .split(separator: "\n").map { String($0).trimmingCharacters(in: .whitespaces).components(separatedBy: "/").last! }
        guard !siblings.contains(where: { !$0.isEmpty && $0 < "000.auraclash.guard" }) else { throw GuardError("PF_ANCHOR_ORDER_CONFLICT") }
    }
    func putRules(_ j: Journal, blocked: Bool) throws {
        let rules = try j.policy.rules(j.transaction, blocked: blocked)
        _ = try backend.pf(["-a", anchor, "-nf", "-"], rules)
        _ = try backend.pf(["-a", anchor, "-f", "-"], rules)
        try verify(j, blocked: blocked)
    }
    func verify(_ j: Journal, blocked: Bool) throws {
        try preflight()
        guard try backend.pf(["-si"], nil).contains("Status: Enabled") else { throw GuardError("PF_DISABLED") }
        let actual = try backend.pf(["-a", anchor, "-sr"], nil).split(separator: "\n").filter { !$0.isEmpty }
        let label = "aura-" + j.transaction.lowercased()
        let control = [".loop"] + (0..<4).map { ".dhcp\($0)" } + (0..<6).map { ".nd\($0)" }
        let suffixes = control + (blocked ? [] : j.policy.tun.isEmpty ? [".tcp", ".udp"] : [".tun", ".tcp", ".udp"]) + [".deny"]
        guard actual.count == suffixes.count else { throw GuardError("PF_READBACK_FAILED") }
        for (line, suffix) in zip(actual, suffixes) {
            guard line.contains("label \"\(label)\(suffix)\""), line.contains("quick") else { throw GuardError("PF_READBACK_FAILED") }
        }
        guard actual.last!.hasPrefix("block drop out quick all") else { throw GuardError("PF_READBACK_FAILED") }
        if !blocked {
            let offset = control.count + (j.policy.tun.isEmpty ? 0 : 1)
            guard (j.policy.tun.isEmpty || actual[control.count].contains("on \(j.policy.tun) ")), actual[offset].contains(j.policy.endpoint), actual[offset + 1].contains(j.policy.endpoint) else {
                throw GuardError("PF_READBACK_FAILED")
            }
        }
    }
    func token() throws -> String {
        let output = try backend.pf(["-E"], nil)
        guard let match = output.range(of: #"Token\s*:\s*[0-9]+"#, options: .regularExpression),
              let value = output[match].split(separator: ":").last?.trimmingCharacters(in: .whitespaces),
              !value.isEmpty else { throw GuardError("PF_TOKEN_UNAVAILABLE") }
        return value
    }
    func startup() throws {
        guard var j = journal else { return }
        if j.boot != backend.boot { j.tokens = []; j.boot = backend.boot }
        j.phase = "blocked"; j.error = "REVERIFY_REQUIRED"
        try backend.save(j); journal = j
        try preflight()
        if j.tokens.isEmpty { j.tokens.append(try token()); journal = j; try backend.save(j) }
        try putRules(j, blocked: true)
    }
    func reply(_ owner: UInt32) -> Reply {
        guard let j = journal else { return Reply(ok: true, armed: false, blocked: false, phase: "idle") }
        guard j.owner == owner || owner == 0 else { return Reply(ok: false, armed: false, blocked: false, phase: "owned-by-other-user", error: "OWNER_MISMATCH") }
        var valid = false
        if j.phase != "preparing" && j.phase != "releasing" { valid = (try? verify(j, blocked: j.phase == "blocked")) != nil }
        return Reply(ok: valid, armed: valid, blocked: j.phase == "blocked" || !valid, phase: valid ? j.phase : "recovery-needed",
                     transaction: j.transaction, error: valid ? j.error : "PF_READBACK_FAILED")
    }
    func checkOwner(_ request: Request, _ owner: UInt32) throws -> Journal {
        guard let j = journal, j.owner == owner || owner == 0 else { throw GuardError("OWNER_MISMATCH") }
        guard request.transaction == j.transaction else { throw GuardError("STALE_TRANSACTION") }
        return j
    }
    func block(_ error: String) throws {
        guard var j = journal else { return }
        if j.phase == "blocked", (try? verify(j, blocked: true)) != nil { return }
        j.phase = "blocked"; j.error = error
        try backend.save(j); journal = j
        try putRules(j, blocked: true)
        _ = try backend.pf(["-F", "states"], nil)
    }
    func tick() {
        guard let j = journal else { return }
        if (j.phase == "trial" && backend.now >= deadline)
            || (j.phase == "armed" && backend.now - lastBeat > 15)
            || (j.phase != "blocked" && !j.policy.tun.isEmpty && !backend.hasInterface(j.policy.tun)) || (try? verify(j, blocked: j.phase == "blocked")) == nil {
            try? block("HEARTBEAT_OR_POLICY_LOST")
        }
    }
    func handle(_ r: Request, owner: UInt32) -> Reply {
        var mutating = false
        do {
            guard r.version == 1 else { throw GuardError("PROTOCOL_UNSUPPORTED") }
            switch r.action {
            case "inspect": return reply(owner)
            case "arm":
                guard let policy = r.policy, r.resetConnections == true else { throw GuardError("CONSENT_REQUIRED") }
                try policy.validate()
                guard policy.tun.isEmpty || backend.hasInterface(policy.tun) else { throw GuardError("TUN_UNAVAILABLE") }
                try preflight()
                if journal != nil { _ = try checkOwner(r, owner) }
                var j = Journal(transaction: UUID().uuidString, owner: owner, phase: "preparing", policy: policy,
                                tokens: journal?.tokens ?? [], boot: backend.boot, error: nil)
                try backend.save(j); journal = j
                mutating = true
                if j.tokens.isEmpty { j.tokens.append(try token()); journal = j; try backend.save(j) }
                try putRules(j, blocked: true)
                _ = try backend.pf(["-F", "states"], nil)
                try putRules(j, blocked: false)
                j.phase = "trial"; try backend.save(j); journal = j
                deadline = backend.now + 120; lastBeat = backend.now
            case "commit":
                var j = try checkOwner(r, owner)
                mutating = true
                guard j.phase == "trial", backend.now < deadline else { throw GuardError("TRIAL_EXPIRED") }
                try verify(j, blocked: false)
                j.phase = "armed"; j.error = nil; try backend.save(j); journal = j; lastBeat = backend.now
            case "heartbeat":
                let j = try checkOwner(r, owner)
                guard j.phase == "armed" else { throw GuardError("REVERIFY_REQUIRED") }
                try verify(j, blocked: false); lastBeat = backend.now
            case "block":
                _ = try checkOwner(r, owner); try block("CLIENT_REQUESTED_BLOCK")
            case "release":
                var j = try checkOwner(r, owner)
                j.phase = "releasing"; try backend.save(j); journal = j
                _ = try backend.pf(["-a", anchor, "-F", "rules"], nil)
                guard try backend.pf(["-a", anchor, "-sr"], nil).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                    throw GuardError("PF_RELEASE_FAILED")
                }
                while let value = j.tokens.last {
                    guard let token = UInt64(value), token > 0 else { throw GuardError("INVALID_PF_TOKEN") }
                    do { _ = try backend.pf(["-X", value], nil) } catch {
                        let references = try backend.pf(["-s", "References"], nil)
                        guard !references.split(whereSeparator: { !$0.isNumber }).contains(Substring(value)) else { throw error }
                    }
                    j.tokens.removeLast(); try backend.save(j); journal = j
                }
                try backend.save(nil); journal = nil
            default: throw GuardError("ACTION_UNSUPPORTED")
            }
            return reply(owner)
        } catch {
            let code = (error as? GuardError)?.code ?? "GUARD_IO_FAILED"
            if mutating && r.action != "release" && r.action != "heartbeat" && journal != nil { try? block(code) }
            var result = reply(owner); result.ok = false; result.error = code
            return result
        }
    }
}

// All privileged paths and executables are fixed; no request carries a shell command or file path.
final class SystemBackend: GuardBackend {
    var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
    var boot: String {
        var size = 0
        guard sysctlbyname("kern.bootsessionuuid", nil, &size, nil, 0) == 0 else { return "unknown" }
        var bytes = [CChar](repeating: 0, count: size)
        guard sysctlbyname("kern.bootsessionuuid", &bytes, &size, nil, 0) == 0 else { return "unknown" }
        return String(cString: bytes)
    }
    init() throws {
        try fixedDirectory(rootPath)
    }
    func load() throws -> Journal? {
        let path = rootPath + "/journal.json"
        guard FileManager.default.fileExists(atPath: path) else { return nil }
        try ownedFile(path)
        let data = try Data(contentsOf: URL(fileURLWithPath: path))
        let j = try JSONDecoder().decode(Journal.self, from: data)
        guard j.version == 1, UUID(uuidString: j.transaction) != nil, j.tokens.count <= 8 else { throw GuardError("JOURNAL_INVALID") }
        try j.policy.validate()
        return j
    }
    func save(_ journal: Journal?) throws {
        let path = rootPath + "/journal.json"
        guard let journal else {
            if FileManager.default.fileExists(atPath: path) { try FileManager.default.removeItem(atPath: path) }
            return
        }
        let data = try JSONEncoder().encode(journal)
        let temp = rootPath + "/" + UUID().uuidString + ".tmp"
        guard FileManager.default.createFile(atPath: temp, contents: data, attributes: [.posixPermissions: 0o600]) else { throw GuardError("JOURNAL_WRITE_FAILED") }
        defer { try? FileManager.default.removeItem(atPath: temp) }
        let fd = Darwin.open(temp, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else { throw GuardError("JOURNAL_WRITE_FAILED") }
        defer { Darwin.close(fd) }
        guard fsync(fd) == 0, Darwin.rename(temp, path) == 0 else { throw GuardError("JOURNAL_WRITE_FAILED") }
        let dir = Darwin.open(rootPath, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
        if dir >= 0 { _ = fsync(dir); Darwin.close(dir) }
    }
    func pf(_ args: [String], _ input: String?) throws -> String { try command("/sbin/pfctl", args, input) }
    func hasInterface(_ name: String) -> Bool { if_nametoindex(name) != 0 }
}
func command(_ executable: String, _ args: [String], _ input: String? = nil) throws -> String {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable); process.arguments = args
    let out = Pipe(), err = Pipe(), incoming = Pipe()
    process.standardOutput = out; process.standardError = err
    if input != nil { process.standardInput = incoming } else { process.standardInput = FileHandle.nullDevice }
    try process.run()
    if let input { incoming.fileHandleForWriting.write(Data(input.utf8)); try incoming.fileHandleForWriting.close() }
    let deadline = ProcessInfo.processInfo.systemUptime + 5
    while process.isRunning && ProcessInfo.processInfo.systemUptime < deadline { Thread.sleep(forTimeInterval: 0.01) }
    if process.isRunning { process.terminate(); throw GuardError("SYSTEM_COMMAND_TIMEOUT") }
    let output = out.fileHandleForReading.readDataToEndOfFile() + err.fileHandleForReading.readDataToEndOfFile()
    guard process.terminationStatus == 0, output.count <= 262144 else { throw GuardError("SYSTEM_COMMAND_FAILED") }
    return String(decoding: output, as: UTF8.self)
}
func ownedFile(_ path: String) throws {
    var info = stat()
    guard lstat(path, &info) == 0, info.st_uid == 0, info.st_mode & 0o022 == 0,
          info.st_mode & S_IFMT == S_IFREG else { throw GuardError("UNSAFE_SERVICE_FILE") }
}
func fixedDirectory(_ path: String) throws {
    if !FileManager.default.fileExists(atPath: path) {
        try FileManager.default.createDirectory(atPath: path, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    }
    var info = stat()
    guard lstat(path, &info) == 0, info.st_uid == 0, info.st_mode & S_IFMT == S_IFDIR, info.st_mode & 0o077 == 0 else { throw GuardError("UNSAFE_SERVICE_DIRECTORY") }
}
func signingRequirement(_ team: String, _ identifier: String) -> String {
    // Restrict privileged IPC to Developer ID Application builds, not development certificates.
    return "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"\(team)\" and identifier \"\(identifier)\""
}
func ownTeam() throws -> String {
    var code: SecCode?
    guard SecCodeCopySelf([], &code) == errSecSuccess, let code else { throw GuardError("SIGNATURE_REQUIRED") }
    var info: CFDictionary?
    var staticCode: SecStaticCode?
    guard SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode,
          SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
          let dictionary = info as? [String: Any], let team = dictionary[kSecCodeInfoTeamIdentifier as String] as? String,
          team.range(of: #"^[A-Z0-9]{10}$"#, options: .regularExpression) != nil else { throw GuardError("DEVELOPER_ID_REQUIRED") }
    var requirement: SecRequirement?
    guard SecRequirementCreateWithString(signingRequirement(team, serviceName) as CFString, [], &requirement) == errSecSuccess,
          SecCodeCheckValidity(code, SecCSFlags(rawValue: kSecCSStrictValidate), requirement) == errSecSuccess else { throw GuardError("SIGNATURE_REQUIRED") }
    return team
}
func authenticate(_ fd: Int32, team: String) throws -> UInt32 {
    var uid: uid_t = 0, gid: gid_t = 0
    guard getpeereid(fd, &uid, &gid) == 0 else { throw GuardError("CALLER_DENIED") }
    var token = audit_token_t()
    var length = socklen_t(MemoryLayout.size(ofValue: token))
    guard getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &length) == 0 else { throw GuardError("CALLER_DENIED") }
    let audit = withUnsafeBytes(of: &token) { Data($0) }
    var code: SecCode?
    let attributes = [kSecGuestAttributeAudit as String: audit] as CFDictionary
    guard SecCodeCopyGuestWithAttributes(nil, attributes, [], &code) == errSecSuccess, let code else { throw GuardError("CALLER_DENIED") }
    var requirement: SecRequirement?
    let text = signingRequirement(team, "io.github.auraclash")
    guard SecRequirementCreateWithString(text as CFString, [], &requirement) == errSecSuccess,
          SecCodeCheckValidity(code, SecCSFlags(rawValue: kSecCSStrictValidate), requirement) == errSecSuccess else { throw GuardError("CALLER_DENIED") }
    return uid
}
func install() throws {
    let team = try ownTeam()
    let source = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
    guard source.path.contains(".app/Contents/MacOS/") else { throw GuardError("SIGNED_BUNDLE_REQUIRED") }
    for directory in ["/Library/PrivilegedHelperTools", "/Library/LaunchDaemons"] {
        var st = stat()
        guard lstat(directory, &st) == 0, st.st_uid == 0, st.st_mode & S_IFMT == S_IFDIR, st.st_mode & 0o022 == 0 else { throw GuardError("UNSAFE_INSTALL_DIRECTORY") }
    }
    if FileManager.default.fileExists(atPath: rootPath + "/journal.json") { throw GuardError("RELEASE_BEFORE_UPDATE") }
    let temp = helperPath + "." + UUID().uuidString
    try FileManager.default.copyItem(atPath: source.path, toPath: temp)
    defer { try? FileManager.default.removeItem(atPath: temp) }
    guard chown(temp, 0, 0) == 0, chmod(temp, 0o755) == 0 else { throw GuardError("INSTALL_FAILED") }
    _ = try command("/usr/bin/codesign", ["--verify", "--strict", "-R", signingRequirement(team, serviceName), temp])
    _ = try? command("/bin/launchctl", ["bootout", "system", plistPath])
    guard rename(temp, helperPath) == 0 else { throw GuardError("INSTALL_FAILED") }
    let plist: [String: Any] = ["Label": serviceName, "ProgramArguments": [helperPath, "--serve"], "RunAtLoad": true,
                              "KeepAlive": true, "ProcessType": "Background", "Umask": 63]
    let data = try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
    try data.write(to: URL(fileURLWithPath: plistPath), options: .atomic)
    guard chown(plistPath, 0, 0) == 0, chmod(plistPath, 0o644) == 0 else { throw GuardError("INSTALL_FAILED") }
    _ = try command("/bin/launchctl", ["bootstrap", "system", plistPath])
}
func serve() throws {
    let team = try ownTeam()
    try ownedFile(helperPath)
    let engine = try GuardEngine(SystemBackend())
    try engine.startup()
    var existing = stat()
    if lstat(socketPath, &existing) == 0 {
        guard existing.st_uid == 0, existing.st_mode & S_IFMT == S_IFSOCK else { throw GuardError("SOCKET_CONFLICT") }
        _ = unlink(socketPath)
    }
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else { throw GuardError("SOCKET_FAILED") }
    defer { Darwin.close(fd); _ = unlink(socketPath) }
    var addr = sockaddr_un(); addr.sun_family = sa_family_t(AF_UNIX)
    let path = Array(socketPath.utf8) + [0]
    withUnsafeMutableBytes(of: &addr.sun_path) { buffer in buffer.copyBytes(from: path) }
    addr.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
    let bound = withUnsafePointer(to: &addr) { pointer in pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
    guard bound == 0, chmod(socketPath, 0o666) == 0, listen(fd, 8) == 0 else { throw GuardError("SOCKET_FAILED") }
    signal(SIGPIPE, SIG_IGN)
    while true {
        engine.tick()
        var item = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        guard poll(&item, 1, 1000) > 0 else { continue }
        let client = accept(fd, nil, nil)
        if client < 0 { continue }
        defer { Darwin.close(client) }
        var timeout = timeval(tv_sec: 2, tv_usec: 0)
        _ = setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout.size(ofValue: timeout)))
        var reply: Reply
        do {
            let owner = try authenticate(client, team: team)
            var data = Data(), chunk = [UInt8](repeating: 0, count: 4096)
            while !data.contains(10) && data.count <= 65536 {
                let n = recv(client, &chunk, chunk.count, 0)
                if n <= 0 { throw GuardError("REQUEST_INCOMPLETE") }
                data.append(contentsOf: chunk.prefix(n))
            }
            guard data.count <= 65536, let end = data.firstIndex(of: 10), end == data.count - 1 else { throw GuardError("REQUEST_INVALID") }
            let request = try JSONDecoder().decode(Request.self, from: data.prefix(end))
            reply = engine.handle(request, owner: owner)
        } catch { reply = Reply(ok: false, armed: false, blocked: true, phase: "denied", error: (error as? GuardError)?.code ?? "REQUEST_INVALID") }
        if let data = try? JSONEncoder().encode(reply) {
            let output = data + Data([10])
            _ = output.withUnsafeBytes { send(client, $0.baseAddress, output.count, 0) }
        }
    }
}

final class FakeBackend: GuardBackend {
    var now: TimeInterval = 100
    var boot = "boot-1"
    var stored: Journal?
    var rules = ""
    var enabled = false
    var failure: String?
    var calls: [[String]] = []
    var root = #"anchor "com.apple/*" all"# + "\n"
    var interface = true
    var siblings = "100.InternetSharing\n"
    func load() throws -> Journal? { stored }
    func save(_ j: Journal?) throws { if failure == "save" { throw GuardError("DISK_FAILED") }; stored = j }
    func hasInterface(_ name: String) -> Bool { interface }
    func pf(_ args: [String], _ input: String?) throws -> String {
        calls.append(args)
        if failure == args.joined(separator: " ") { throw GuardError("FAKE_FAILURE") }
        if args == ["-sr"] { return root }
        if args == ["-a", "com.apple", "-s", "Anchors"] { return siblings }
        if args == ["-s", "References"] { return enabled ? "Token: 1234\n" : "" }
        if args == ["-E"] { enabled = true; return "Token : 1234\n" }
        if args == ["-si"] { return enabled ? "Status: Enabled\n" : "Status: Disabled\n" }
        if args == ["-a", anchor, "-nf", "-"] { return "" }
        if args == ["-a", anchor, "-f", "-"] { rules = input!; return "" }
        if args == ["-a", anchor, "-sr"] { return rules }
        if args == ["-a", anchor, "-F", "rules"] { rules = ""; return "" }
        if args.first == "-X" { enabled = false; return "" }
        return ""
    }
}
func selfTest() throws {
    func check(_ value: Bool, _ message: String) throws { if !value { throw GuardError("TEST_FAILED:" + message) } }
    var requirement: SecRequirement?
    try check(SecRequirementCreateWithString(signingRequirement("ABCDEFGHIJ", serviceName) as CFString, [], &requirement) == errSecSuccess, "Developer ID requirement syntax")
    let policy = GuardPolicy(endpoint: "8.8.8.8", port: 443, tun: "utun7")
    for ip in ["127.0.0.1", "198.18.0.1", "192.0.2.1", "100.64.0.1", "::1", "::ffff:8.8.8.8", "2001:db8::1", "8.8.8.8\npass all", "8.8.8.8\u{0}\npass all"] {
        try check(!publicIP(ip), "unsafe endpoint")
    }
    try check(publicIP("2606:4700:4700::1111"), "public IPv6")
    let bad = GuardPolicy(endpoint: "8.8.8.8", port: 443, tun: "utun7\npass all")
    try check((try? bad.validate()) == nil, "interface injection")
    func arm(_ engine: GuardEngine, _ tx: String? = nil) -> Reply {
        engine.handle(Request(version: 1, action: "arm", transaction: tx, policy: policy, resetConnections: true), owner: 501)
    }
    let fake = FakeBackend(), engine = try GuardEngine(FakeBackend())
    _ = engine
    let e = try GuardEngine(fake)
    let trial = arm(e)
    try check(trial.ok && trial.phase == "trial", "trial")
    let tx = trial.transaction!
    try check(e.handle(Request(version: 1, action: "commit", transaction: tx, policy: nil, resetConnections: nil), owner: 501).phase == "armed", "commit")
    fake.now += 20; e.tick()
    try check(e.journal?.phase == "blocked" && !fake.rules.contains(".tcp"), "heartbeat fail-closed")
    try check(!e.handle(Request(version: 1, action: "release", transaction: "stale", policy: nil, resetConnections: nil), owner: 501).ok, "stale transaction")
    try check(!e.handle(Request(version: 1, action: "release", transaction: tx, policy: nil, resetConnections: nil), owner: 502).ok, "owner isolation")
    fake.failure = "-a " + anchor + " -F rules"
    try check(!e.handle(Request(version: 1, action: "release", transaction: tx, policy: nil, resetConnections: nil), owner: 501).ok && e.journal != nil, "retryable release")
    fake.failure = nil
    try check(e.handle(Request(version: 1, action: "release", transaction: tx, policy: nil, resetConnections: nil), owner: 501).ok && e.journal == nil, "release")
    let root = FakeBackend(); root.root = "pass out quick all\n"
    try check(!arm(try GuardEngine(root)).ok && !root.calls.contains(["-E"]), "preserve custom root rules")
    let restart = FakeBackend(); let first = try GuardEngine(restart); _ = arm(first)
    let resumed = try GuardEngine(restart); try resumed.startup()
    try check(resumed.journal?.phase == "blocked" && !restart.rules.contains(".tcp"), "restart fail-closed")
    let disk = FakeBackend(); disk.failure = "save"
    try check(!arm(try GuardEngine(disk)).ok && !disk.calls.contains(["-E"]), "write-ahead journal")
    let missing = FakeBackend(); missing.interface = false
    try check(!arm(try GuardEngine(missing)).ok, "missing TUN")
    let timeout = FakeBackend(); let te = try GuardEngine(timeout); let t = arm(te)
    timeout.now += 121; te.tick()
    try check(!te.handle(Request(version: 1, action: "commit", transaction: t.transaction, policy: nil, resetConnections: nil), owner: 501).ok, "expired trial")
    let denied = FakeBackend(); let de = try GuardEngine(denied); let dt = arm(de)
    let prior = denied.rules
    _ = de.handle(Request(version: 1, action: "arm", transaction: dt.transaction, policy: policy, resetConnections: true), owner: 502)
    try check(denied.rules == prior, "other user cannot mutate an existing guard")
    let consent = FakeBackend()
    try check(!GuardEngine(consent).handle(Request(version: 1, action: "arm", transaction: nil, policy: policy, resetConnections: false), owner: 501).ok && consent.calls.isEmpty, "scope consent")
    let ordered = FakeBackend(); ordered.siblings = "000.aaa-first\n"
    try check(!arm(try GuardEngine(ordered)).ok && !ordered.calls.contains(["-E"]), "anchor precedence")
    let shape = FakeBackend(); let se = try GuardEngine(shape); _ = arm(se)
    shape.rules += "pass out quick all\n"; se.tick()
    try check(se.journal?.phase == "blocked" && !shape.rules.contains(".tcp"), "tampered readback blocks")
    let reboot = FakeBackend(); let re = try GuardEngine(reboot); _ = arm(re); reboot.boot = "boot-2"
    let secondBoot = try GuardEngine(reboot); try secondBoot.startup()
    try check(secondBoot.journal?.phase == "blocked" && secondBoot.journal?.boot == "boot-2", "boot identity")
    print("PASS: guard policy, consent, owner/transaction checks, startup, timeout, readback and recovery fault tests")
}
@main struct Main {
    static func main() {
        do {
            let action = CommandLine.arguments.dropFirst().first ?? ""
            if action == "--self-test" { try selfTest(); return }
            if action == "--identity" { print(try ownTeam()); return }
            guard geteuid() == 0 else { throw GuardError("ADMINISTRATOR_REQUIRED") }
            switch action {
            case "--serve": try serve()
            case "--install": try install()
            case "--recover":
                _ = try? command("/bin/launchctl", ["bootout", "system", plistPath])
                let backend = try SystemBackend()
                let engine: GuardEngine?
                var partial = false
                do { engine = try GuardEngine(backend) } catch {
                    let path = rootPath + "/journal.json"
                    var info = stat()
                    if lstat(path, &info) == 0 {
                        guard rename(path, rootPath + "/journal.corrupt." + UUID().uuidString) == 0 else { throw GuardError("RECOVERY_BACKUP_FAILED") }
                    }
                    _ = try backend.pf(["-a", anchor, "-F", "rules"], nil)
                    guard try backend.pf(["-a", anchor, "-sr"], nil).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { throw GuardError("RECOVERY_FAILED") }
                    engine = nil; partial = true
                }
                if let engine, let j = engine.journal {
                    let result = engine.handle(Request(version: 1, action: "release", transaction: j.transaction, policy: nil, resetConnections: nil), owner: 0)
                    guard result.ok else { throw GuardError(result.error ?? "RECOVERY_FAILED") }
                }
                _ = try command("/bin/launchctl", ["bootstrap", "system", plistPath])
                if partial { throw GuardError("PARTIAL_RECOVERY_PF_REFERENCE_UNKNOWN") }
                print("RECOVERED")
            case "--uninstall":
                let backend = try SystemBackend()
                guard try backend.load() == nil else { throw GuardError("RELEASE_BEFORE_UNINSTALL") }
                try ownedFile(plistPath); try ownedFile(helperPath)
                _ = try command("/bin/launchctl", ["bootout", "system", plistPath])
                try FileManager.default.removeItem(atPath: plistPath)
                try FileManager.default.removeItem(atPath: helperPath)
            default: throw GuardError("ACTION_UNSUPPORTED")
            }
        } catch {
            fputs(((error as? GuardError)?.code ?? "GUARD_FAILED") + "\n", stderr)
            exit(1)
        }
    }
}
