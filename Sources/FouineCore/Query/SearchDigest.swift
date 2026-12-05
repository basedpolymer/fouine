// SearchDigest.swift — la forme COURTE d'une page de résultats, pour un agent
// (lot AG1). Propriété : A-Core.
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// CE QUE ÇA RÉPARE. Mesuré le 05/12/2026 sur la base de production : une
// recherche de dix pages rendait 7 906 caractères au serveur MCP, dont 856
// d'extraits. Chaque page trouvée portait trois fois son chemin (`path`
// relatif au volume, `abs_path`, `link` encodé), deux fois son score (`bm25`,
// `relevance_pct`), et sept champs à leur valeur par défaut (`engine: "none"`,
// `fuzzy_distance: 0`, `slide: null`…). Un agent payait ~2 000 jetons pour
// apprendre où regarder.
//
// LES TROIS RÈGLES DE CETTE FORME.
//
//  1. UN CHEMIN PAR DOCUMENT, ABSOLU. Les pages renvoient à leur document par
//     `doc_id` ; le document dit son chemin une fois. Un volume démonté rend
//     le chemin DANS le volume, et `unmounted: true` le dit.
//  2. UN CHAMP ABSENT VAUT SA VALEUR ORDINAIRE. Pas de `slide` = pas une
//     diapositive ; pas de `source` = texte natif ; pas de `quorum` = chaque
//     page porte tous les mots. Les descriptions d'outil le disent une fois,
//     au lieu que chaque réponse le répète dix fois.
//  3. LE TEXTE ET LE JSON DISENT LA MÊME CHOSE. Le texte est ce que lit un
//     modèle (bloc `content` du serveur, sortie ordinaire de `fouine search`) ;
//     le JSON est ce que lit un programme (`structuredContent`, Code Mode,
//     `--json`). Les deux sortent d'ici, d'un seul objet.
//
// LE LIEN `fouine://` n'est rendu que sur demande (`links`) : il ne sert qu'à
// une application qui l'affiche cliquable, et coûtait ~150 caractères par page
// dans un terminal où personne ne clique dessus. Il est alors PAR DOCUMENT et
// sans page ; la page s'ajoute en `&page=N`.

import Foundation

public struct SearchDigest {

    /// Un document cité par la réponse, une fois.
    public struct Document {
        public let id: Int64
        /// Chemin absolu quand le volume est monté, chemin DANS le volume
        /// sinon (`mounted` faux).
        public let path: String
        public let mounted: Bool
        public let pages: Int
        /// Lien `fouine://` SANS page, ou `nil` quand on n'en veut pas.
        public let link: String?

        public init(id: Int64, path: String, mounted: Bool, pages: Int,
                    link: String? = nil) {
            self.id = id
            self.path = path
            self.mounted = mounted
            self.pages = pages
            self.link = link
        }

        /// Depuis la ligne `docs` : le volume est résolu ici, une fois.
        public init(id: Int64, record: DocRecord?, links: Bool) {
            let absolute = record.flatMap {
                try? VolumeResolver.absolutePath(volUUID: $0.volUUID,
                                                 relPath: $0.relPath).path
            }
            self.init(id: id,
                      path: absolute ?? record?.relPath ?? "",
                      mounted: absolute != nil || record == nil,
                      pages: record?.nPages ?? 0,
                      link: links
                        ? DeepLink.link(absolutePath: absolute, docID: id,
                                        page: nil).absoluteString
                        : nil)
        }

        func json() -> [String: Any] {
            var out: [String: Any] = ["path": path, "pages": pages]
            if !mounted { out["unmounted"] = true }
            if let link { out["link"] = link }
            return out
        }

        /// `[782] /Users/…/livre.pdf (1200 p.)`
        func line() -> String {
            var out = "[\(id)] \(path) (\(pages) p.)"
            if !mounted { out += " — volume not mounted" }
            return out
        }
    }

    /// Une page trouvée.
    public struct Hit {
        public let docID: Int64
        public let page: Int
        public let snippet: String
        public let relevancePct: Int
        public let source: PageSource
        public let fuzzyDistance: Int
        public let slide: Int?
        public let embeddedImage: Int?
        public let timeSeconds: Int?
        /// `HitExplanation`, GARDÉE SEULEMENT quand elle dit ce que le reste ne
        /// dit pas : une page partielle (quorum) ou approchée (flou). Un
        /// `exact` répète les mots surlignés dans l'extrait.
        public let explanation: HitExplanation?
        public let tableOfContents: Bool

        public init(docID: Int64, page: Int, snippet: String, relevancePct: Int,
                    source: PageSource, fuzzyDistance: Int,
                    slide: Int? = nil, embeddedImage: Int? = nil,
                    timeSeconds: Int? = nil,
                    explanation: HitExplanation? = nil,
                    tableOfContents: Bool = false) {
            self.docID = docID
            self.page = page
            self.snippet = snippet
            self.relevancePct = relevancePct
            self.source = source
            self.fuzzyDistance = fuzzyDistance
            self.slide = slide
            self.embeddedImage = embeddedImage
            self.timeSeconds = timeSeconds
            self.explanation = explanation
            self.tableOfContents = tableOfContents
        }

        /// L'explication qui mérite une place : tout sauf `exact`, ou une
        /// table des matières reculée par le classement.
        var telling: HitExplanation? {
            guard let explanation else { return nil }
            if case .exact = explanation, !tableOfContents { return nil }
            return explanation
        }

        func json(snippetLimit: Int?) -> [String: Any] {
            var out: [String: Any] = [
                "doc_id": docID,
                "page": page,
                "snippet": snippetLimit.map { String(snippet.prefix($0)) } ?? snippet,
                "relevance_pct": relevancePct,
            ]
            if let slide { out["slide"] = slide }
            if let embeddedImage { out["embedded_image"] = embeddedImage }
            if let timeSeconds { out["time_seconds"] = timeSeconds }
            if source != .native { out["source"] = SearchDigest.label(source) }
            if fuzzyDistance > 0 { out["fuzzy_distance"] = fuzzyDistance }
            if let telling {
                out["why"] = HitExplanation.json(telling,
                                                 tableOfContents: tableOfContents)
            }
            return out
        }

        /// `  p.330 100% …extrait… [ocr]`
        func line(snippetLimit: Int?) -> String {
            var head = "  p.\(page)"
            if let place = SearchDigest.place(slide: slide,
                                              embeddedImage: embeddedImage,
                                              timeSeconds: timeSeconds) {
                head += " (\(place))"
            }
            let text = (snippetLimit.map { String(snippet.prefix($0)) } ?? snippet)
                .replacingOccurrences(of: "\r\n", with: " ")
                .replacingOccurrences(of: "\n", with: " ")
            var tags: [String] = []
            if source == .ocrAccurate { tags.append("ocr") }
            switch telling {
            case .partial?: tags.append("partial")
            case .fuzzy(_, let found, _)?: tags.append("close spelling: \(found)")
            default:
                if fuzzyDistance > 0 { tags.append("close spelling") }
            }
            if tableOfContents { tags.append("contents page") }
            let tail = tags.isEmpty ? "" : " [" + tags.joined(separator: ", ") + "]"
            return "\(head) \(relevancePct)% \(text)\(tail)"
        }
    }

    /// Comment demander la suite : un curseur (serveur) ou un décalage (CLI).
    public enum More {
        case cursor(String)
        case offset(Int)
    }

    public var hits: [Hit]
    /// Les documents des hits ET des noms trouvés, chacun une fois.
    public var documents: [Int64: Document]
    /// Les documents dont le NOM DE FICHIER répond (`name_matches`), par id.
    public var nameMatches: [Int64]
    public var totalPages: Int
    public var totalDocs: Int
    public var totalsApproximate: Bool
    public var notes: [String]
    public var quorum: Bool
    public var fuzzyFallback: Bool
    public var fuzzyExpanded: Bool
    /// La facette demandée, valeurs dans l'ordre du cœur.
    public var facet: (name: String, counts: [(String, Int)])?
    public var more: More?
    public var truncated: Bool
    /// Temps moteur, publié par la CLI seulement (le banc de performance le lit).
    public var elapsedMS: Double?

    public init(hits: [Hit], documents: [Document], nameMatches: [Int64] = [],
                totalPages: Int, totalDocs: Int, totalsApproximate: Bool = false,
                notes: [String] = [], quorum: Bool = false,
                fuzzyFallback: Bool = false, fuzzyExpanded: Bool = false,
                facet: (name: String, counts: [(String, Int)])? = nil,
                more: More? = nil, truncated: Bool = false,
                elapsedMS: Double? = nil) {
        self.hits = hits
        var map: [Int64: Document] = [:]
        for document in documents { map[document.id] = document }
        self.documents = map
        self.nameMatches = nameMatches
        self.totalPages = totalPages
        self.totalDocs = totalDocs
        self.totalsApproximate = totalsApproximate
        self.notes = notes
        self.quorum = quorum
        self.fuzzyFallback = fuzzyFallback
        self.fuzzyExpanded = fuzzyExpanded
        self.facet = facet
        self.more = more
        self.truncated = truncated
        self.elapsedMS = elapsedMS
    }

    // MARK: - JSON

    /// La forme des programmes. `snippetLimit` sert au plafond de réponse du
    /// serveur (`ToolBudget.fit`), qui raccourcit les extraits avant de
    /// retirer des pages.
    public func json(snippetLimit: Int? = nil, hitLimit: Int? = nil) -> [String: Any] {
        let kept = hitLimit.map { Array(hits.prefix($0)) } ?? hits
        var cited: [String: Any] = [:]
        for id in Self.order(kept.map(\.docID) + nameMatches) {
            if let document = documents[id] { cited[String(id)] = document.json() }
        }
        var out: [String: Any] = [
            "total_pages": totalPages,
            "total_docs": totalDocs,
            "hits": kept.map { $0.json(snippetLimit: snippetLimit) },
            "documents": cited,
        ]
        if totalsApproximate { out["totals_approximate"] = true }
        if !notes.isEmpty { out["note"] = notes.joined(separator: " · ") }
        if quorum { out["quorum"] = true }
        if fuzzyFallback { out["fuzzy_fallback"] = true }
        if fuzzyExpanded { out["fuzzy_expanded"] = true }
        if !nameMatches.isEmpty { out["name_matches"] = nameMatches }
        if let facet {
            var counts: [String: Int] = [:]
            for (value, count) in facet.counts where !value.isEmpty {
                counts[value] = count
            }
            out["facets"] = [facet.name: counts]
        }
        if truncated || kept.count < hits.count { out["truncated"] = true }
        switch more {
        case .cursor(let token)?: out["next_cursor"] = token
        case .offset(let next)?: out["next_offset"] = next
        case nil: break
        }
        if let elapsedMS {
            out["elapsed_ms"] = JSONNumber.rounded(elapsedMS, places: 2)
        }
        return out
    }

    // MARK: - Texte

    /// La forme des modèles : les pages groupées sous leur document, dans
    /// l'ordre du classement.
    ///
    ///     607 pages in 121 documents
    ///     [782] /Users/…/Chimie tout-en-un.pdf (1200 p.)
    ///       p.330 100% …«enthalpie» «libre» électrochimique… [ocr]
    ///     more: cursor="eyJ…"
    public func text(snippetLimit: Int? = nil) -> String {
        var lines: [String] = [headline()]
        lines += notes.map { "note: " + $0 }
        if !nameMatches.isEmpty {
            lines.append("file names that match:")
            for id in nameMatches {
                if let document = documents[id] { lines.append(document.line()) }
            }
        }
        if !nameMatches.isEmpty, !hits.isEmpty { lines.append("pages:") }
        for id in Self.order(hits.map(\.docID)) {
            if let document = documents[id] {
                lines.append(document.line())
                if let link = document.link { lines.append("  link: " + link) }
            }
            for hit in hits where hit.docID == id {
                lines.append(hit.line(snippetLimit: snippetLimit))
            }
        }
        if let facet, !facet.counts.isEmpty {
            lines.append("facet \(facet.name): " + facet.counts
                .filter { !$0.0.isEmpty }
                .map { "\($0.0) \($0.1)" }.joined(separator: " · "))
        }
        if truncated { lines.append("(shortened to fit the size limit)") }
        switch more {
        case .cursor(let token)?: lines.append("more: cursor=\"\(token)\"")
        case .offset(let next)?: lines.append("more: --offset \(next)")
        case nil: break
        }
        return lines.joined(separator: "\n")
    }

    private func headline() -> String {
        let pages = totalsApproximate
            ? "more than \(Self.grouped(totalPages)) pages"
            : "\(totalPages) page\(totalPages == 1 ? "" : "s")"
        let docs = totalsApproximate
            ? "more than \(Self.grouped(totalDocs)) documents"
            : "\(totalDocs) document\(totalDocs == 1 ? "" : "s")"
        var out = "\(pages) in \(docs)"
        if let elapsedMS { out += String(format: " (%.0f ms)", elapsedMS) }
        return out
    }

    // MARK: - Morceaux partagés

    /// `ocr` et non `ocr_accurate` : le mot du filtre d'entrée (`source: ocr`),
    /// pour qu'un modèle relance la requête avec ce qu'il vient de lire.
    public static func label(_ source: PageSource) -> String {
        switch source {
        case .native: return "native"
        case .ocrAccurate: return "ocr"
        case .transcript: return "transcript"
        }
    }

    /// Ce que « page N » désigne quand ce n'est pas une page : `slide 12`,
    /// `picture 117 in the file`, `at 12:40`. `nil` pour une page.
    public static func place(slide: Int?, embeddedImage: Int?,
                             timeSeconds: Int?) -> String? {
        if let slide { return "slide \(slide)" }
        if let embeddedImage { return "picture \(embeddedImage) in the file" }
        if let timeSeconds { return "at " + clock(timeSeconds) }
        return nil
    }

    /// `12:40`, ou `1:02:05` au-delà d'une heure.
    public static func clock(_ seconds: Int) -> String {
        let h = seconds / 3600, m = (seconds % 3600) / 60, s = seconds % 60
        return h > 0 ? String(format: "%d:%02d:%02d", h, m, s)
                     : String(format: "%d:%02d", m, s)
    }

    static func grouped(_ count: Int) -> String {
        let formatter = NumberFormatter()
        formatter.numberStyle = .decimal
        formatter.groupingSeparator = " "
        return formatter.string(from: NSNumber(value: count)) ?? "\(count)"
    }

    /// Les identifiants dans l'ordre de leur première apparition.
    static func order(_ ids: [Int64]) -> [Int64] {
        var seen = Set<Int64>()
        return ids.filter { seen.insert($0).inserted }
    }
}
