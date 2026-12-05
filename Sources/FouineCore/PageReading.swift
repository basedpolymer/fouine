// PageReading.swift — lire le TEXTE d'une page indexée, une fois pour toutes
// les surfaces (constat PM-18). Propriété : A-Core.
//
// POURQUOI CE FICHIER EXISTE. `fouine_read_page` savait rendre le texte d'une
// page depuis le palier 4 ; la ligne de commande, non. Un agent qui n'a que le
// shell — un autre modèle par sa CLI, un script — pouvait donc chercher sans
// jamais lire ce qu'il avait trouvé. La commande manquante est `fouine read`,
// et l'audit a posé sa condition : elle doit PARTAGER son implémentation avec
// l'outil MCP, sinon les deux dériveront comme `score` et `bm25`, qui sont le
// même nombre sous deux noms dans le même produit (PM-16b).
//
// CE QUE ÇA NE REND PAS : le fichier d'origine. Comme l'outil, on rend le texte
// que Fouine a extrait ou reconnu, c'est-à-dire ce qui est déjà en base.
// `absPath` est fourni ; ouvrir le PDF est l'affaire de l'utilisateur.
//
// LA PAGE VIDE N'EST PAS UNE ERREUR. Une page qui existe (`page ≤ pageCount`)
// mais dont `page_fts` ne porte rien est une page image en attente de
// reconnaissance : elle est rendue en SUCCÈS, texte vide, avec une note qui
// l'explique. Ce qui est une erreur, c'est de demander une page que le document
// n'a PAS — et le message le dit avec le nombre de pages qu'il a vraiment.
//
// LA NOTE DIFFÈRE D'UNE SURFACE À L'AUTRE, et c'est le seul écart : le geste
// d'un assistant est `fouine_status.ocr_queue`, celui d'un humain au terminal
// est `fouine status`. Tout le reste — lecture, découpe, contexte, clés — est
// un seul chemin.

import Foundation
import PDFKit

/// Le texte d'une page indexée, son contexte et de quoi le citer.
public struct PageReading {

    /// Une page lue : la page demandée, ou l'une de ses voisines.
    public struct Page {
        public let docID: Int64
        public let number: Int
        public let relPath: String
        public let absPath: String?
        public let folder: String
        public let ext: String
        /// Tranche lue, déjà bornée par `maxChars`.
        public let text: String
        /// Décalage de cette tranche dans la page.
        public let offset: Int
        /// Longueur de la page ENTIÈRE.
        public let totalChars: Int
        public let source: PageSource
        public let engine: OCREngineID
        public let ocrConfidence: Double?
        /// Ce que la page a de particulier — aucun texte indexé, pour l'instant.
        public let note: String?
        /// Le numéro IMPRIMÉ sur la page, quand il diffère de son rang
        /// (`PDFPage.label`, lot MC4, constat PM-20). `nil` partout ailleurs :
        /// voir `PDFPageLabels`.
        public let pageLabel: String?
        /// Ce que la page DÉSIGNE quand ce n'est pas une page (`PageLayout`,
        /// `TranscriptTime`) : calculé ici depuis le lot AG1, pour les deux
        /// surfaces, qui le refaisaient chacune de leur côté.
        public var slide: Int? = nil
        public var embeddedImage: Int? = nil
        /// Le moment de la page dans l'enregistrement — son PREMIER marqueur
        /// `[MM:SS]`, puisqu'il n'y a pas ici d'extrait qui désignerait un
        /// paragraphe plus loin.
        public var timeSeconds: Int? = nil

        public var chars: Int { text.count }
        public var truncated: Bool { offset + text.count < totalChars }
        public var nextOffset: Int? { truncated ? offset + text.count : nil }

        /// Le lien `fouine://` qui rouvre Fouine sur cette page (et à ce
        /// moment d'un enregistrement). Passe par `DeepLink`, point unique du
        /// dépôt : les surfaces qui émettent un lien doivent en émettre le même.
        public var link: String {
            DeepLink.link(absolutePath: absPath, docID: docID,
                          page: number, time: timeSeconds).absoluteString
        }

        /// LA FORME COURTE (lot AG1) : le texte, et seulement ce qui change sa
        /// lecture. L'agent connaît déjà le document — il vient de le trouver —,
        /// et la lecture rendait 735 caractères de cartouche pour 1 246 de
        /// texte. Un champ absent vaut sa valeur ordinaire : pas de `source` =
        /// texte natif, pas de `next_offset` = page complète.
        ///
        /// `textLimit` raccourcit la tranche SANS rien recalculer d'autre :
        /// c'est ce dont le plafond de réponse du serveur MCP a besoin
        /// (`ToolBudget.fit` refabrique une charge utile plus petite), et
        /// `next_offset` suit la tranche réellement rendue.
        public func json(textLimit: Int? = nil) -> [String: Any] {
            let body = slice(textLimit)
            var out: [String: Any] = ["page": number, "text": body]
            if let pageLabel { out["page_label"] = pageLabel }
            if let slide { out["slide"] = slide }
            if let embeddedImage { out["embedded_image"] = embeddedImage }
            if let timeSeconds { out["time_seconds"] = timeSeconds }
            if source != .native { out["source"] = SearchDigest.label(source) }
            if let ocrConfidence {
                out["ocr_confidence"] = JSONNumber.rounded(ocrConfidence, places: 2)
            }
            if let note { out["note"] = note }
            if let next = next(after: body) {
                out["next_offset"] = next
                out["total_chars"] = totalChars
            }
            return out
        }

        /// `p.330/1200 · printed "xi" · ocr 93%`
        func header(pageCount: Int) -> String {
            var parts = ["p.\(number)" + (pageCount > 0 ? "/\(pageCount)" : "")]
            if let pageLabel { parts.append("printed \"\(pageLabel)\"") }
            if let place = SearchDigest.place(slide: slide,
                                              embeddedImage: embeddedImage,
                                              timeSeconds: timeSeconds) {
                parts.append(place)
            }
            if source == .ocrAccurate {
                parts.append("ocr" + (ocrConfidence.map {
                    " \(Int(($0 * 100).rounded()))%"
                } ?? ""))
            }
            return parts.joined(separator: " · ")
        }

        func slice(_ limit: Int?) -> String {
            limit.map { String(text.prefix(max(0, $0))) } ?? text
        }

        func next(after body: String) -> Int? {
            let read = offset + body.count
            return read < totalChars ? read : nil
        }
    }

    public let page: Page
    /// Nombre de pages du document (`docs.n_pages`).
    public let pageCount: Int
    /// Les voisines, LES PLUS PROCHES D'ABORD : p−1, p+1, p−2, p+2.
    public let context: [Page]

    /// L'objet complet, clés de `fouine_read_page` et de `fouine read --json`.
    /// `keptContext` sert au même plafond de réponse que `textLimit`.
    /// `links` : le lien `fouine://` de la page, pour une application qui
    /// l'affiche cliquable (voir `SearchDigest`).
    public func json(textLimit: Int? = nil, keptContext: Int? = nil,
                     links: Bool = false) -> [String: Any] {
        var out = page.json(textLimit: textLimit)
        out["doc_id"] = page.docID
        out["page_count"] = pageCount
        if links { out["link"] = page.link }
        let kept = context.prefix(keptContext ?? context.count)
        if !kept.isEmpty {
            out["context"] = kept.map { $0.json(textLimit: textLimit) }
        }
        return out
    }

    /// LA FORME DES MODÈLES : une ligne d'en-tête, le texte tel quel — sans
    /// les échappements du JSON —, puis les voisines.
    ///
    ///     [782] Chimie tout-en-un.pdf · p.330/1200 · ocr 93%
    ///     …texte…
    ///     (1 234 characters left: offset=8000)
    ///     --- p.331
    ///     …texte…
    ///
    /// - Parameter continuation: la façon de demander la suite, propre à
    ///   chaque surface (`offset=N` au serveur, `--offset N` à la CLI).
    public func text(textLimit: Int? = nil, keptContext: Int? = nil,
                     links: Bool = false,
                     continuation: (Int) -> String) -> String {
        let name = (page.relPath as NSString).lastPathComponent
        var lines = ["[\(page.docID)] \(name) · " + page.header(pageCount: pageCount)]
        if links { lines.append("link: " + page.link) }
        let body = page.slice(textLimit)
        lines.append(body)
        if let note = page.note { lines.append("(\(note))") }
        if let next = page.next(after: body) {
            lines.append("(\(page.totalChars - next) characters left: "
                         + continuation(next) + ")")
        }
        for neighbour in context.prefix(keptContext ?? context.count) {
            lines.append("--- " + neighbour.header(pageCount: 0))
            lines.append(neighbour.slice(textLimit))
            if let note = neighbour.note { lines.append("(\(note))") }
        }
        return lines.joined(separator: "\n")
    }

    // MARK: - Refus

    /// Ce qui n'est pas une page vide mais une demande impossible. Les phrases
    /// sont celles de l'outil MCP : un même refus, un même texte.
    public enum Failure: Error, CustomStringConvertible {
        case unknownDocument(Int64)
        case pageOutOfRange(page: Int, docID: Int64, pageCount: Int)
        case unaddressablePage(Int)

        public var description: String {
            switch self {
            case .unknownDocument(let id):
                return "no document \(id) in this index"
            case .pageOutOfRange(let page, let docID, let count):
                return "no page \(page) in document \(docID) "
                     + "(it has \(count) pages)"
            case .unaddressablePage(let page):
                return "page \(page) is outside the range this index can "
                     + "address (1…\(Schema.maxPage))"
            }
        }
    }

    // MARK: - Notes

    /// La page existe, mais rien n'en a été indexé : image en attente de
    /// reconnaissance, page blanche, ou texte sous le seuil d'indexation.
    public static let assistantMissingTextNote =
        "this page carries no indexed text — it may be an image waiting for OCR "
        + "(see fouine_status.ocr_queue)"

    /// La même chose, avec le geste d'un humain au terminal.
    public static let commandMissingTextNote =
        "this page carries no indexed text — it may be an image waiting for OCR "
        + "(see `fouine status`)"

    // MARK: - Chargement

    /// Voisines d'une page, les plus proches d'abord. L'ordre compte quand un
    /// budget en retire : on garde ce qui éclaire le plus la page demandée.
    public static func contextPages(around page: Int, count: Int,
                                    pageCount: Int) -> [Int] {
        guard count > 0 else { return [] }
        var out: [Int] = []
        for delta in 1...count {
            if page - delta >= 1 { out.append(page - delta) }
            if pageCount == 0 || page + delta <= pageCount { out.append(page + delta) }
        }
        return out
    }

    /// Lit une page et ses voisines. TROIS requêtes au plus, quel que soit le
    /// contexte demandé : le document, les tranches de texte (la page et ses
    /// voisines ensemble), les métadonnées de page.
    ///
    /// Les voisines sont lues depuis leur DÉBUT (décalage 0) : la même tranche
    /// que la page demandée n'aurait aucun sens ailleurs.
    /// - Parameter pageLabels: lire le numéro IMPRIMÉ des pages d'un PDF
    ///   (`PDFPage.label`). Ouvre le fichier, ce qu'aucune autre lecture de
    ///   page ne fait : ~1,3 s pour un livre de 428 pages, acceptable pour UNE
    ///   lecture et inacceptable par hit — d'où l'absence de ce champ dans
    ///   `fouine_search`. Faux dans les tests qui n'ont pas de fichier.
    public static func load(store: GRDBStore, docID: Int64, page: Int,
                            maxChars: Int, offset: Int = 0,
                            contextPages context: Int = 0,
                            missingTextNote: String = assistantMissingTextNote,
                            pageLabels: Bool = true)
        throws -> PageReading {

        guard let row = try store.docRow(id: docID) else {
            throw Failure.unknownDocument(docID)
        }
        let pageCount = row.record.nPages
        guard page <= pageCount || pageCount == 0 else {
            throw Failure.pageOutOfRange(page: page, docID: docID,
                                         pageCount: pageCount)
        }
        guard page >= 1, page <= Schema.maxPage else {
            throw Failure.unaddressablePage(page)
        }

        let neighbours = contextPages(around: page, count: context,
                                      pageCount: pageCount)
        let rowid = Schema.ftsRowID(docID: docID, page: page)
        let chars = max(1, maxChars)
        let start = max(0, offset)
        let mainSlice = try store.pagePreviews(for: [rowid], maxChars: chars,
                                               offset: start)[rowid]
        let neighbourRowids = neighbours.map {
            Schema.ftsRowID(docID: docID, page: $0)
        }
        let neighbourSlices = try store.pagePreviews(for: neighbourRowids,
                                                     maxChars: chars)
        let meta = try store.pageMeta(
            for: ([page] + neighbours).map { (docID: docID, page: $0) })

        let absPath = (try? VolumeResolver.absolutePath(
            volUUID: row.record.volUUID, relPath: row.record.relPath))?.path

        // UNE seule ouverture du PDF pour la page ET son contexte : le coût est
        // celui du document, pas celui de la page (piège n°1 du renderer).
        let labels = pageLabels
            ? PDFPageLabels.read(path: absPath, ext: row.record.ext,
                                 pages: [page] + neighbours)
            : [:]

        // Ce que chaque page DÉSIGNE (lot MC2, rapatrié ici au lot AG1) : une
        // requête pour la frontière diapositives / images incorporées, rien
        // pour un PDF.
        let textPages = PageLayout.textThenMedia.contains(row.record.ext.lowercased())
            ? try store.textPageCounts(forDocIDs: [docID])[docID] : nil

        func make(_ number: Int,
                  _ slice: (relPath: String, preview: String, totalChars: Int)?,
                  offset: Int) -> Page {
            let pageMeta = meta[Schema.ftsRowID(docID: docID, page: number)]
            let label = PageLayout.page(number, ext: row.record.ext,
                                        textPages: textPages)
            let source = pageMeta?.source ?? .native
            return Page(
                docID: docID, number: number, relPath: row.record.relPath,
                absPath: absPath, folder: row.record.topFolder,
                ext: row.record.ext,
                text: slice?.preview ?? "", offset: offset,
                totalChars: slice?.totalChars ?? 0,
                source: source,
                engine: pageMeta?.engine ?? .none,
                ocrConfidence: pageMeta?.conf,
                note: slice == nil ? missingTextNote : nil,
                pageLabel: labels[number],
                slide: label.slide, embeddedImage: label.embeddedImage,
                timeSeconds: source == .transcript
                    ? slice.flatMap { TranscriptTime.first(in: $0.preview) } : nil)
        }

        return PageReading(
            page: make(page, mainSlice, offset: start),
            pageCount: pageCount,
            context: zip(neighbours, neighbourRowids).map { number, id in
                make(number, neighbourSlices[id], offset: 0)
            })
    }
}

// MARK: - Le numéro IMPRIMÉ sur la page (lot MC4, constat PM-20)

/// `PDFPage.label`, lu à la LECTURE et jamais stocké.
///
/// CE QUE ÇA RÉSOUT, ET CE QUE ÇA NE RÉSOUT PAS. Mesuré le 13/09/2026 sur 25
/// PDF de plus de douze pages : **11 (44 %)** rendent pour le rang 12 une
/// étiquette différente — `XII`, `xiii`, `4`, `2`… c'est-à-dire un vrai
/// décalage de préliminaires, et citer « page 12 » y désigne autre chose que ce
/// que le lecteur trouvera. Le champ le dit.
///
/// LE CAS QUI RESTE OUVERT : un livre dont le numéro n'est imprimé que dans
/// l'en-tête courant, sans dictionnaire `/PageLabels` dans le PDF. PDFKit rend
/// alors le RANG (mesuré : document 811, rang 233 → étiquette « 233 », alors
/// que le texte de la page commence par « 234 »). Aucune lecture de métadonnée
/// ne peut le corriger ; le lien, lui, reste juste dans tous les cas.
///
/// COÛT : l'ouverture du document. C'est tenable pour UNE lecture de page et
/// pas pour dix hits — d'où l'absence de ce champ dans `fouine_search`.
public enum PDFPageLabels {

    /// Les étiquettes des pages demandées, par numéro de page, **sans** celles
    /// qui répètent le rang : une étiquette « 12 » pour la page 12 n'apprend
    /// rien et un modèle la recopierait comme une précision.
    public static func read(path: String?, ext: String,
                            pages: [Int]) -> [Int: String] {
        guard ext.lowercased() == "pdf", let path, !pages.isEmpty,
              FileManager.default.fileExists(atPath: path) else { return [:] }
        // Rouvert ET relâché, comme `FouinePageRenderer` : `PDFDocument` retient
        // tout ce qu'il analyse (piège n°1, mesuré à 1 515 Mo sur un fil).
        return autoreleasepool { () -> [Int: String] in
            guard let document = PDFDocument(url: URL(fileURLWithPath: path)) else {
                return [:]
            }
            var out: [Int: String] = [:]
            for page in Set(pages) where page >= 1 && page <= document.pageCount {
                guard let label = document.page(at: page - 1)?.label,
                      !label.isEmpty, label != String(page) else { continue }
                out[page] = label
            }
            return out
        }
    }
}
