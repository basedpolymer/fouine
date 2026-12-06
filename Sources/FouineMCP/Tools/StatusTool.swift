// StatusTool.swift — `fouine_status` (D2 § 5.5 n° 5).
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// LE PREMIER OUTIL, et celui qu'un agent doit appeler avant les trois autres :
// il répond à « qu'est-ce que Fouine sait, au juste ? ». Un modèle qui apprend
// qu'il reste 139 638 pages en file d'OCR n'interprétera pas le silence de
// l'index comme une absence de documents.
//
// CE QUI COÛTE CHER, ET COMMENT ON L'ÉVITE. Trois sources ont été mesurées
// avant d'écrire ce fichier :
//
//   · `SELECT count(*) FROM page_fts` : **16,50 s** à froid sur la base de
//     production (contre 0,130 s sur la table d'ombre `page_fts_docsize`,
//     ×127). `stats()` ne l'appelle plus depuis le correctif C2-03 — c'est
//     vérifié en lisant `GRDBStore.stats`, pas supposé ;
//   · `launchctl print` : jusqu'à **500 ms** de délai de garde. La sonde de
//     l'agent est donc mise en cache 60 s, et l'appelant peut la couper par
//     `include_agent: false` ;
//   · l'ensemble de la charge utile est mis en cache **60 s**. Un agent qui
//     appelle `fouine_status` trois fois dans la même minute — ce qu'il fait —
//     paie une seule fois.
//
// CE QU'ON NE MET PAS DANS LA SORTIE : aucun titre de document, aucun extrait,
// aucun chemin de fichier indexé. Les chemins de RACINES y sont, parce que
// c'est ce que l'utilisateur a explicitement déclaré à Fouine et ce qui
// explique un résultat manquant.

import Foundation
import FouineCore
import FouineMCPKit

public final class StatusTool: MCPTool {

    public let name = "fouine_status"
    public let title = "Fouine index status"
    // PLUS « CALL THIS FIRST » (lot AG1) : un agent qui veut chercher cherche,
    // et la recherche refuse d'elle-même un dossier inconnu en nommant les
    // vrais. L'état sert quand un résultat surprend — c'est là qu'il évite de
    // conclure « le corpus n'en parle pas » sur un disque débranché.
    public let description =
        "State of the Fouine index: documents and pages, roots (and whether their "
        + "disk is mounted), pages still waiting for OCR, free disk space when it runs low, background "
        + "agent. Call it when a search finds less than expected, before "
        + "concluding that a folder has nothing on the subject."

    private let store: ReadOnlyStore
    private let launchdProbe: () -> LaunchdAgentResult
    private let freeDiskBytes: () -> Int?
    private let cacheTTL: TimeInterval
    private let now: () -> Date

    private let mutex = NSLock()
    private var cached: (payload: [String: Any], at: Date)?
    private var cachedAgent: (json: [String: Any], at: Date)?

    /// - Parameters:
    ///   - launchdProbe: injectée pour les tests, qui ne doivent ni lancer
    ///     `launchctl` ni dépendre de l'agent installé sur la machine.
    public init(store: ReadOnlyStore,
                launchdProbe: @escaping () -> LaunchdAgentResult = { LaunchdAgentProbe.run(timeout: 0.5) },
                freeDiskBytes: (() -> Int?)? = nil,
                cacheTTL: TimeInterval = 60,
                now: @escaping () -> Date = Date.init) {
        self.store = store
        self.launchdProbe = launchdProbe
        // Injectée pour les tests, qui ne doivent pas dépendre de la place
        // libre de la machine qui les fait tourner.
        self.freeDiskBytes = freeDiskBytes
            ?? { [url = store.databaseURL] in DiskSpace.freeBytes(at: url) }
        self.cacheTTL = cacheTTL
        self.now = now
    }

    // MARK: - Schémas

    public var inputSchema: [String: Any] {
        [
            "type": "object",
            "additionalProperties": false,
            "properties": [
                "include_roots": ["type": "boolean", "default": true] as [String: Any],
                "include_agent": [
                    "type": "boolean", "default": true,
                    "description": "The background agent report; up to 500 ms cold.",
                ] as [String: Any],
            ] as [String: Any],
        ]
    }

    public var outputSchema: [String: Any] {
        [
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "description": "An absent field has its ordinary value: no write_lock = "
                + "nobody is writing, no scope = the whole index is served.",
            "required": ["documents", "pages_indexed", "ocr_queue", "database"],
            "properties": [
                "database": ["type": "string"] as [String: Any],
                "documents": ["type": "integer"] as [String: Any],
                "pages_indexed": ["type": "integer"] as [String: Any],
                "ocr_queue": ["type": "integer",
                              "description": "Scanned pages not searchable yet."]
                    as [String: Any],
                "scope": [
                    "type": "object",
                    "description": "Only these roots are served (fouine mcp --folders); "
                        + "documents counts them, pages_indexed the whole index.",
                    "properties": [
                        "folders": ["type": "array",
                                    "items": ["type": "string"]] as [String: Any],
                    ] as [String: Any],
                ] as [String: Any],
                "roots": [
                    "type": "array",
                    "items": [
                        "type": "object",
                        "properties": [
                            "label": ["type": "string"],
                            "path": ["type": "string"],
                            "unmounted": ["type": "boolean"],
                            "disabled": ["type": "boolean"],
                        ] as [String: Any],
                    ] as [String: Any],
                ] as [String: Any],
                "database_bytes": ["type": "integer"],
                "disk_space": [
                    "type": "object",
                    "description": "Present only when the index's disk has less than 5 GB free "
                        + "(low) or less than 1 GB (tight).",
                    "properties": [
                        "level": ["enum": ["low", "tight"]],
                        "free_bytes": ["type": "integer"],
                    ] as [String: Any],
                ] as [String: Any],
                "write_lock": [
                    "type": "object",
                    "description": "Another Fouine process is writing; reads still work.",
                    "properties": [
                        "role": ["type": "string"],
                        "pid": ["type": "integer"],
                        "since": ["type": "string"],
                    ] as [String: Any],
                ] as [String: Any],
                "agent": [
                    "type": "object",
                    "properties": [
                        "healthy": ["type": "boolean"],
                        "summary": ["type": "string"],
                    ] as [String: Any],
                ] as [String: Any],
            ] as [String: Any],
        ]
    }

    // MARK: - Appel

    public func call(arguments: [String: Any]) throws -> ToolResult {
        let includeRoots = (arguments["include_roots"] as? NSNumber)?.boolValue ?? true
        let includeAgent = (arguments["include_agent"] as? NSNumber)?.boolValue ?? true

        var payload: [String: Any]
        do { payload = try snapshot() }
        catch {
            // Une panne de LECTURE est une erreur d'OUTIL, pas une erreur
            // JSON-RPC : le client garde sa session, et le message dit ce qui
            // se passe (base verrouillée, disque parti, fichier tronqué).
            return .failure("cannot read the Fouine index: " + MCPText.describe(error))
        }
        if !includeRoots { payload.removeValue(forKey: "roots") }
        if includeAgent { payload["agent"] = agentJSON() }
        // HORS DU CACHE, délibérément. C'est le champ le plus volatil de la
        // sortie — et le seul dont un agent se serve pour décider s'il doit
        // réessayer. Le coût est la lecture d'un fichier de soixante octets.
        if let lock = writeLockJSON() { payload["write_lock"] = lock }
        return ToolResult(payload, text: Self.text(payload))
    }

    /// La forme des modèles : cinq lignes au plus.
    ///
    ///     5849 documents · 476885 pages · 0 pages waiting for OCR
    ///     index /Users/…/fouine.db: 2.83 GB
    ///     roots: Livres /Users/mathis/Livres · Archives (volume not mounted)
    ///     agent: registered but silent (no report for 15 min) — …
    ///     being written by the agent (pid 706) since 2026-12-05T14:08:15Z
    static func text(_ payload: [String: Any]) -> String {
        var lines: [String] = []
        let documents = payload["documents"] as? Int ?? 0
        let pages = payload["pages_indexed"] as? Int ?? 0
        let queue = payload["ocr_queue"] as? Int ?? 0
        lines.append("\(documents) documents · \(pages) pages · "
                     + "\(queue) pages waiting for OCR")
        if let scope = payload["scope"] as? [String: Any],
           let folders = scope["folders"] as? [String] {
            lines.append("scope: only " + folders.joined(separator: ", ")
                         + " (documents counts them, pages the whole index)")
        }
        var index = "index " + (payload["database"] as? String ?? "?")
        if let bytes = payload["database_bytes"] as? Int {
            index += ": " + DiskSpace.human(bytes)
        }
        lines.append(index)
        // Une ligne de plus SEULEMENT quand la place manque.
        if let disk = payload["disk_space"] as? [String: Any],
           let sentence = DiskSpace.sentence(
               freeBytes: disk["free_bytes"] as? Int,
               indexBytes: payload["database_bytes"] as? Int ?? 0) {
            lines.append(sentence)
        }
        if let roots = payload["roots"] as? [[String: Any]], !roots.isEmpty {
            lines.append("roots: " + roots.map { root in
                var out = (root["label"] as? String ?? "?") + " "
                    + (root["path"] as? String ?? "")
                if root["unmounted"] as? Bool == true { out += " (volume not mounted)" }
                if root["disabled"] as? Bool == true { out += " (disabled)" }
                return out
            }.joined(separator: " · "))
        }
        if let agent = payload["agent"] as? [String: Any],
           let summary = agent["summary"] as? String {
            lines.append("agent: " + summary)
        }
        if let lock = payload["write_lock"] as? [String: Any] {
            lines.append("being written by \(lock["role"] as? String ?? "?") "
                         + "(pid \(lock["pid"] as? Int ?? 0))"
                         + ((lock["since"] as? String).map { " since " + $0 } ?? "")
                         + "; reads still work")
        }
        return lines.joined(separator: "\n")
    }

    // MARK: - Instantané

    private func snapshot() throws -> [String: Any] {
        mutex.lock()
        if let cached, now().timeIntervalSince(cached.at) < cacheTTL {
            let payload = cached.payload
            mutex.unlock()
            return payload
        }
        mutex.unlock()

        let stats = try store.stats()
        let pages = stats["pages_indexed"] ?? 0

        // LE PÉRIMÈTRE (lot IG1). `documents` devient le compte DANS le
        // périmètre : annoncer 1 883 documents quand on n'en sert que 412 ferait
        // conclure au modèle que sa recherche a manqué quelque chose.
        // `pages_indexed` reste celui de tout l'index, et `scope` le DIT.
        let served = try store.servedFolders()
        var payload: [String: Any] = [
            "database": store.databaseURL.path,
            "documents": served == nil
                ? (stats["docs_total"] ?? 0)
                : try store.countDocuments(DocumentFilter()),
            "pages_indexed": pages,
            "ocr_queue": try store.ocrQueueLength(),
            "roots": try rootsJSON(),
            "database_bytes": stats["db_bytes"] ?? 0,
        ]
        // La place libre (lot QF1, remplace `disk_budget`), PUBLIÉE SEULEMENT
        // QUAND ELLE MANQUE : un champ absent vaut « rien à signaler », comme
        // `write_lock` (lot AG1).
        if let disk = StatusJSON.diskSpaceJSON(freeBytes: freeDiskBytes()),
           disk["level"] as? String != DiskSpace.Level.ok.rawValue {
            payload["disk_space"] = disk
        }
        if let served { payload["scope"] = ["folders": served] }

        mutex.lock()
        cached = (payload, now())
        mutex.unlock()
        return payload
    }

    // MARK: - Morceaux

    /// Les racines, avec leur chemin ABSOLU — `docs.rel_path` est relatif au
    /// volume et ne veut rien dire pour un client. Volume démonté : `path` est
    /// nul et `volume_mounted` faux, ce qui explique un index qui paraît
    /// incomplet.
    private func rootsJSON() throws -> [[String: Any]] {
        try store.roots().map { root in
            let mounted = VolumeResolver.mountPoint(forVolumeUUID: root.volUUID) != nil
            let absolute = try? VolumeResolver.absolutePath(volUUID: root.volUUID,
                                                            relPath: root.relPath)
            // Un champ absent vaut sa valeur ordinaire (lot AG1) : monté,
            // activé. Volume démonté : le chemin DANS le volume.
            var out: [String: Any] = [
                "label": root.label,
                "path": absolute?.path ?? root.relPath,
            ]
            if !mounted { out["unmounted"] = true }
            if !root.enabled { out["disabled"] = true }
            return out
        }
    }

    /// Le détenteur de `fouine.lock`, lu dans le fichier.
    ///
    /// Le fichier est TRONQUÉ à la libération : vide veut dire libre. Un
    /// détenteur dont le processus a disparu (plantage, `kill -9`) est rendu
    /// `held: false` — on ne nomme jamais un détenteur incertain, c'est la même
    /// règle que `LockHolder.parse`.
    private func writeLockJSON() -> [String: Any]? {
        guard let data = FileManager.default.contents(atPath: store.lockFileURL.path),
              !data.isEmpty,
              let holder = LockHolder.parse(String(decoding: data, as: UTF8.self)),
              holder.isAlive
        else { return nil }
        return [
            "role": holder.role.rawValue,
            "pid": Int(holder.pid),
            "since": ISO8601DateFormatter().string(from: holder.since),
        ]
    }

    /// L'agent d'arrière-plan : `launchctl` croisé avec `agent_status`, comme
    /// `fouine doctor`. Cache 60 s à lui seul, parce que la sonde coûte jusqu'à
    /// 5 s et que rien n'oblige à la payer au rythme de l'instantané.
    private func agentJSON() -> [String: Any] {
        mutex.lock()
        if let cachedAgent, now().timeIntervalSince(cachedAgent.at) < cacheTTL {
            let json = cachedAgent.json
            mutex.unlock()
            return json
        }
        mutex.unlock()

        let status = try? store.agentStatus()
        let report = LaunchdAgentProbe.evaluate(result: launchdProbe(),
                                                status: status ?? nil,
                                                now: now())
        // DEUX CLÉS (lot AG1) : le verdict et la phrase, qui porte le geste.
        // Les quinze champs du rapport — état launchd, pid, code de sortie… —
        // sont ceux de `fouine doctor` ; un modèle n'en tirait rien de plus.
        var summary = report.displayText
        // Ce que l'agent DIT qu'il fait, en anglais (audit A1m-10) : la phase,
        // et le détail quand il y en a un (« walking the folders: M2SU »).
        if let status {
            let detail = status.detail.isEmpty
                ? "" : ": " + AgentStatusDetail.english(status.detail)
            summary += " — \(status.phase.english)\(detail)"
        }
        let json: [String: Any] = ["healthy": report.isHealthy, "summary": summary]

        mutex.lock()
        cachedAgent = (json, now())
        mutex.unlock()
        return json
    }
}
