// SearchTool.swift — `fouine_search` (D2 § 5.5 n° 1).
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// L'OUTIL CENTRAL, et celui dont le contrat est le plus délicat.
//
// ═══ LE REPLI EST ANNONCÉ, JAMAIS MUET ═══════════════════════════════════════
//
// C'est la règle la plus importante du fichier. Le pire mode de panne d'un
// serveur d'agent n'est pas l'erreur : c'est la réponse plausible et fausse.
// Une recherche qui s'est repliée en flou, ou dont le quorum a relâché le ET,
// rend donc un SUCCÈS qui le DIT (`fuzzy_fallback`, `quorum`, `note`) : une
// erreur ferait croire au modèle que l'index est cassé, un repli silencieux lui
// ferait croire que le corpus dit ce qu'il ne dit pas.
//
// ═══ DEUX FORMES, UN CONTENU (lot AG1) ═══════════════════════════════════════
//
// Le bloc `content` porte la forme TEXTE de `SearchDigest` — les pages sous
// leur document, une ligne chacune — et `structuredContent` sa forme JSON. Le
// premier est ce que lit le modèle (Claude Code, Claude Desktop, Cursor) ; le
// second ce que lit un programme (Code Mode, un client qui valide). Le score
// brut `bm25` n'est plus rendu : `relevance_pct` dit la même chose lisiblement,
// et l'ordre de la liste porte le classement.
//
// ═══ PAGINATION ══════════════════════════════════════════════════════════════
//
// `has_more` est obtenu en demandant UN résultat de plus que la limite, jamais
// en comparant `offset + limit` à un total : les totaux sont approchés au-delà
// de 50 000 pages (C2-09b), et une pagination fondée dessus s'arrêterait trop
// tôt ou boucherait dans le vide. Le curseur porte une empreinte des arguments :
// celui d'une autre requête est refusé en `-32602` (voir `Cursor`).

import Foundation
import FouineCore
import FouineMCPKit

public final class SearchTool: MCPTool {

    public let name = "fouine_search"
    public let title = "Search the Fouine index"
    // LA DESCRIPTION EST LA SEULE DOCUMENTATION QUE LE MODÈLE LIT (constats
    // PM-29 et PM-30) — et il la relit à CHAQUE SESSION (lot AG1). Elle dit
    // donc la syntaxe, la lecture et la citation, en une phrase chacune ; les
    // alias français (`dossier:`, `nom:`, `texte:`, `chemin:`, `pres:`)
    // marchent toujours et sont dans docs/mcp.md, les noms anglais suffisent
    // à un modèle. Mesuré : 947 caractères avant, et 3 018 pour les quatorze
    // paramètres, relus à chaque session dans les applications qui chargent
    // tous les outils d'avance.
    public var description: String {
        "Full-text search of the user's documents (PDFs, scans, slides, recordings, "
        + "notes). Returns matching pages grouped under their document: "
        + "[doc_id] path, then p.N, relevance and snippet. "
        + "Query: words are ANDed, \"exact phrase\", prefix* (4+ letters), "
        + "-word drops documents containing it, near:5 a b; filters folder:X ext:pdf "
        + "name:X (file names only) body:X (page text only) path:X, and -folder: "
        + "-ext: -name: -path: to exclude. Never AND, OR, NOT. "
        + "Read a page with fouine_read_page. Cite \"<file name>, page N\", or the "
        + "slide, picture or time a hit shows instead of the page"
        + (links ? "; then the document's link with &page=N appended." : ".")
    }

    /// Plafond du nombre de hits (D2 § 5.5 : 50 × 800 = 40 000 caractères).
    static let maxLimit = 50
    static let defaultLimit = 10
    static let minSnippetWords = 8
    static let maxSnippetWords = 64

    private let store: ReadOnlyStore
    /// Le lien `fouine://` de chaque document (`fouine mcp --links`) : pour
    /// une application qui l'affiche cliquable, jamais pour un terminal.
    private let links: Bool

    public init(store: ReadOnlyStore, links: Bool = false) {
        self.store = store
        self.links = links
    }

    // MARK: - Schémas

    // PAS DE `$schema` dans le schéma d'ENTRÉE (lot AG1) : il part dans la
    // définition d'outil que le modèle relit à chaque session, et ne lui
    // apprend rien. Le schéma de SORTIE le garde — il ne sert qu'aux clients
    // qui valident, et à Code Mode, qui en tire des types.
    public var inputSchema: [String: Any] {
        [
            "type": "object",
            "additionalProperties": false,
            "required": ["query"],
            "properties": [
                "query": ["type": "string", "minLength": 1, "maxLength": 500]
                    as [String: Any],
                "limit": [
                    "type": "integer", "minimum": 1, "maximum": Self.maxLimit,
                    "default": Self.defaultLimit,
                ] as [String: Any],
                "cursor": [
                    "type": "string",
                    "description": "next_cursor of the previous call; repeat its arguments.",
                ] as [String: Any],
                // `"type": "string"` À CÔTÉ DE CHAQUE `enum` (PM-08) : les
                // clients qui valident de leur côté n'avaient pas de quoi dire
                // « ce doit être une chaîne ».
                "folder": ["type": "string",
                           "description": "Root label (fouine_status lists them)."]
                    as [String: Any],
                "ext": ["type": "string", "description": "Extension, no dot."]
                    as [String: Any],
                "lang": ["type": "string",
                         "description": "Document language, ISO 639-1; und = undetermined."]
                    as [String: Any],
                "source": ["type": "string", "enum": ["native", "ocr", "transcript"],
                           "description": "Origin of the page text."] as [String: Any],
                "since": ["type": "string",
                          "description": "Files modified on or after YYYY-MM-DD."]
                    as [String: Any],
                "fuzzy": [
                    "type": "string", "enum": ["off", "auto", "on"], "default": "auto",
                    "description": "Typo tolerance; auto widens below 20 exact pages.",
                ] as [String: Any],
                "facet": [
                    "type": "string",
                    "enum": ["doc_year", "modified_year", "folder", "ext", "source", "lang"],
                    "description": "Also count results by this (doc_year = date the "
                        + "document carries, modified_year = file date).",
                ] as [String: Any],
                "doc_ids": ["type": "array", "items": ["type": "integer"], "maxItems": 50,
                            "description": "Search within these documents only."]
                    as [String: Any],
                // UN NOMBRE DE MOTS, PLUS UN PLAFOND DE CARACTÈRES (lot AG1).
                // `snippet_chars` coupait un extrait que FTS5 bornait déjà à
                // douze mots (~90 caractères) : le paramètre ne servait à rien,
                // et un modèle qui voulait plus de contexte n'avait que
                // `fouine_read_page`. Ici, il élargit vraiment.
                "snippet_words": [
                    "type": "integer", "minimum": Self.minSnippetWords,
                    "maximum": Self.maxSnippetWords,
                    "default": SearchQuery.agentSnippetWords,
                ] as [String: Any],
                "marks": [
                    "type": "string", "enum": ["guillemets", "brackets", "asterisks", "none"],
                    "default": "guillemets",
                    "description": "Highlight around matched words: «…», [ ], ** ** or none.",
                ] as [String: Any],
            ] as [String: Any],
        ]
    }

    /// Ce que lisent les clients qui valident et Code Mode. Un champ ABSENT
    /// vaut sa valeur ordinaire (`SearchDigest`, règle 2) : c'est dit ici une
    /// fois plutôt que dans chaque réponse.
    public var outputSchema: [String: Any] {
        let document: [String: Any] = [
            "type": "object",
            "required": ["path", "pages"],
            "properties": [
                "path": ["type": "string",
                         "description": "Absolute path; the path inside the volume "
                             + "when unmounted is true."] as [String: Any],
                "pages": ["type": "integer"] as [String: Any],
                "unmounted": ["type": "boolean"] as [String: Any],
                "link": ["type": "string",
                         "description": "fouine:// link (server run with --links); "
                             + "append &page=N."] as [String: Any],
            ] as [String: Any],
        ]
        return [
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "description": "An absent field has its ordinary value: no slide = not "
                + "a slide, no source = native text, no quorum = every page "
                + "carries every word.",
            "required": ["hits", "documents", "total_pages", "total_docs"],
            "properties": [
                "hits": [
                    "type": "array",
                    "items": [
                        "type": "object",
                        "required": ["doc_id", "page", "snippet", "relevance_pct"],
                        "properties": [
                            "doc_id": ["type": "integer"],
                            "page": ["type": "integer"],
                            "snippet": ["type": "string"],
                            "relevance_pct": [
                                "type": "integer",
                                "description": "Score as a share of the best hit of "
                                    + "this reply; not comparable across queries.",
                            ] as [String: Any],
                            "slide": ["type": "integer",
                                      "description": "Slide number: cite it, not the page."],
                            "embedded_image": [
                                "type": "integer",
                                "description": "Nth picture stored in the file, read by "
                                    + "OCR: not a page anyone can find.",
                            ] as [String: Any],
                            "time_seconds": [
                                "type": "integer",
                                "description": "Moment in a recording: cite it, not the page.",
                            ] as [String: Any],
                            "source": ["enum": ["ocr", "transcript"]],
                            "fuzzy_distance": ["type": "integer"],
                            "why": [
                                "type": "object",
                                "description": "Only when the page is not an exact "
                                    + "match: partial (quorum) or fuzzy.",
                                "properties": [
                                    "kind": ["enum": ["exact", "partial", "fuzzy"]],
                                    "terms_found": ["type": "array",
                                                    "items": ["type": "string"]],
                                    "typed": ["type": "string"],
                                    "found": ["type": "string"],
                                    "distance": ["type": "integer"],
                                    "table_of_contents": ["type": "boolean"],
                                ] as [String: Any],
                            ] as [String: Any],
                        ] as [String: Any],
                    ] as [String: Any],
                ] as [String: Any],
                "documents": [
                    "type": "object",
                    "description": "The documents of hits and name_matches, keyed by doc_id.",
                    "additionalProperties": document,
                ] as [String: Any],
                "total_pages": ["type": "integer"] as [String: Any],
                "total_docs": ["type": "integer"] as [String: Any],
                "totals_approximate": [
                    "type": "boolean",
                    "description": "Counts were capped: the real totals are at least these.",
                ] as [String: Any],
                "name_matches": [
                    "type": "array", "items": ["type": "integer"],
                    "description": "doc_ids whose FILE NAME matches (five at most); "
                        + "not pages.",
                ] as [String: Any],
                "note": ["type": "string",
                         "description": "What limits these results."] as [String: Any],
                "quorum": [
                    "type": "boolean",
                    "description": "Fewer than ten pages carried every word: the tail "
                        + "of the list carries only most of them.",
                ] as [String: Any],
                "fuzzy_expanded": [
                    "type": "boolean",
                    "description": "Some hits carry a spelling close to a word asked "
                        + "for, not the word.",
                ] as [String: Any],
                "fuzzy_fallback": [
                    "type": "boolean",
                    "description": "The exact search found nothing; the query was "
                        + "replayed tolerating typos.",
                ] as [String: Any],
                "facets": ["type": "object"] as [String: Any],
                "next_cursor": ["type": "string"] as [String: Any],
                "truncated": [
                    "type": "boolean",
                    "description": "Shortened to fit the size limit.",
                ] as [String: Any],
            ] as [String: Any],
        ]
    }

    // MARK: - Appel

    public func call(arguments: [String: Any]) throws -> ToolResult {
        let text = (arguments["query"] as? String) ?? ""
        let limit = min(Self.maxLimit, max(1, ToolSupport.int(arguments, "limit",
                                                              Self.defaultLimit)))
        let snippetWords = min(Self.maxSnippetWords,
                               max(Self.minSnippetWords,
                                   ToolSupport.int(arguments, "snippet_words",
                                                   SearchQuery.agentSnippetWords)))
        let offset = try ToolSupport.offset(from: arguments)

        // Une requête refusée est une erreur d'OUTIL (`isError`), pas une
        // erreur JSON-RPC (audit A1m-07). La règle du § « Deux régimes » de
        // docs/mcp.md : une erreur de REQUÊTE est ce que le client a mal
        // formé (outil inconnu, argument du mauvais type) ; ici l'argument est
        // une chaîne parfaitement valide, c'est son CONTENU que le modèle doit
        // corriger — `azote OR carbone`, `spec*`, `-biologie` tout seul. Un
        // `-32602` sort de la boucle de l'outil chez plusieurs clients ; un
        // `isError` porte la phrase là où le modèle la lit et réessaie.
        // La CLI fait le même arbitrage : sortie 64 (usage), jamais 1 (panne).
        var plan: (query: SearchQuery, negative: String?)
        do {
            plan = try QueryParser.searchPlan(text, limit: limit + 1, offset: offset)
        } catch let error as QueryError {
            return .failure(
                "fouine_search.query: " + (error.errorDescription ?? "invalid query"))
        }
        // Les filtres d'ARGUMENT s'ajoutent à ceux de la SYNTAXE (`dossier:`,
        // `ext:`) : un client qui écrit les deux obtient l'intersection, ce qui
        // est la seule lecture qui ne surprenne personne.
        if let folder = ToolSupport.string(arguments, "folder") {
            plan.query.folders.append(folder)
        }
        if let ext = ToolSupport.string(arguments, "ext") {
            plan.query.exts.append(ext.lowercased()
                .trimmingCharacters(in: CharacterSet(charactersIn: ".")))
        }
        // Langue du document (lot U2) : un VRAI filtre, appliqué aux deux
        // canaux comme `folder` et `ext`. Les valeurs sont celles que
        // `fouine_status` publierait pour la facette « lang ».
        if let lang = ToolSupport.string(arguments, "lang") {
            plan.query.langs.append(lang.lowercased())
        }
        // Provenance de la PAGE (lot P3) : le seul filtre qui ne porte pas sur
        // le document. « ocr » couvre l'ancienne reconnaissance des bases
        // d'avant D1. Le `default` ne voit que l'ABSENCE du paramètre : toute
        // autre valeur est refusée en amont par l'énumération du schéma.
        switch ToolSupport.string(arguments, "source")?.lowercased() {
        case "ocr": plan.query.sources = PageSource.scanned
        case "native": plan.query.sources = PageSource.typed
        case "transcript": plan.query.sources = PageSource.transcribed
        default: break
        }
        plan.query.inDocIDs = ToolSupport.int64s(arguments, "doc_ids")
        // `since` : même sémantique que `fouine search --since`, et le même
        // arbitrage qu'elle — une date illisible est une ERREUR, pas une
        // recherche sans borne. Filtrer sur rien en silence rendrait une
        // réponse à une question qui n'a pas été posée, et le modèle n'aurait
        // aucun moyen de s'en apercevoir.
        if let since = ToolSupport.string(arguments, "since") {
            guard let after = DateWindow.startOfDay(iso8601: since) else {
                return .failure("fouine_search.since: write the date as YYYY-MM-DD "
                                + "(for example 2025-01-31)")
            }
            plan.query.modifiedAfter = after
        }
        // Le réglage du flou, que la CLI a depuis toujours (`--fuzzy`) : le
        // serveur imposait `auto`, donc une expansion silencieuse sous vingt
        // pages et aucun moyen de la couper.
        if let fuzzy = ToolSupport.string(arguments, "fuzzy"),
           let mode = FuzzyMode(rawValue: fuzzy) {
            plan.query.fuzzy = mode
        }
        plan.query.snippetMarkers = Self.markers(arguments)
        plan.query.snippetWords = snippetWords

        do {
            // `dossier:Xyz` — ou `folder: "Xyz"` — qui ne nomme aucune racine
            // rendait ZÉRO RÉSULTAT, sans un mot : pour un modèle, un corpus
            // qui ne contient rien sur le sujet (idée 5 de l'audit A1). Le
            // message nomme les étiquettes qui existent ; une simple
            // différence de casse est canonisée au passage.
            if !plan.query.folders.isEmpty {
                do {
                    plan.query.folders = try FolderCheck.resolve(
                        plan.query.folders, known: store.roots().map(\.label))
                } catch let error as QueryError {
                    return .failure("fouine_search: "
                                    + (error.errorDescription ?? "unknown folder"))
                }
            }
            // MÊME RÈGLE POUR LES DEUX AUTRES FILTRES QUI SE TROMPENT EN
            // SILENCE (CM-11). `lang: "xx"` et un `doc_ids` inexistant rendaient
            // un SUCCÈS à zéro résultat — pour le modèle, un corpus qui ne
            // traite pas le sujet. Le refus nomme ce qui existe, parce que c'est
            // ce qui lui permet de réessayer tout seul.
            if let refusal = try languageRefusal(plan.query.langs) {
                return .failure(refusal)
            }
            if let refusal = try documentRefusal(plan.query.inDocIDs) {
                return .failure(refusal)
            }
            let facets = try Self.facets(
                key: ToolSupport.string(arguments, "facet"), offset: offset,
                plan: plan, store: store)
            return try lexical(
                plan: plan, rawQuery: text,
                limit: limit, offset: offset,
                arguments: arguments, facets: facets)
        } catch let error as JSONRPCError {
            throw error
        } catch {
            return .failure("cannot search the Fouine index: " + MCPText.describe(error))
        }
    }

    // MARK: - Filtres dont la valeur n'existe pas (CM-11)

    /// `nil` = les langues demandées existent, ou il n'y a rien à contredire.
    ///
    /// ON NE REFUSE QUE CE QU'ON PEUT CONTREDIRE, exactement comme
    /// `FolderCheck` : sur un index dont aucun document ne porte de langue, la
    /// liste est vide et le filtre part tel quel — un refus fondé sur une liste
    /// vide serait un faux positif.
    private func languageRefusal(_ asked: [String]) throws -> String? {
        guard !asked.isEmpty else { return nil }
        let known = try store.knownLanguages()
        guard !known.isEmpty else { return nil }
        let folded = Set(known.map { $0.lowercased() })
        guard let unknown = asked.first(where: { !folded.contains($0.lowercased()) })
        else { return nil }
        return Self.unknownLanguageMessage(unknown, known: known)
    }

    /// `nil` = tous les documents demandés existent.
    private func documentRefusal(_ asked: [Int64]) throws -> String? {
        guard !asked.isEmpty else { return nil }
        let unknown = try store.unknownDocIDs(asked)
        guard !unknown.isEmpty else { return nil }
        return Self.unknownDocumentsMessage(unknown)
    }

    /// La phrase du refus, à part pour être éprouvée sans base.
    ///
    /// Elle est calquée sur `QueryError.unknownFolder` — mêmes guillemets, même
    /// tiret, même « voici les vraies » : c'est le MODÈLE qui la lit, et trois
    /// formulations différentes pour la même faute lui coûteraient un essai de
    /// plus à chaque fois.
    static func unknownLanguageMessage(_ asked: String, known: [String]) -> String {
        "fouine_search: unknown language “\(asked)” — languages in this index: "
        + known.joined(separator: ", ")
    }

    static func unknownDocumentsMessage(_ unknown: [Int64]) -> String {
        "fouine_search: unknown document id(s): "
        + unknown.map(String.init).joined(separator: ", ")
        + " — use fouine_list_documents to find the right ones"
    }

    // MARK: - Canal lexical

    private func lexical(plan: (query: SearchQuery, negative: String?),
                         rawQuery: String,
                         limit: Int, offset: Int,
                         arguments: [String: Any],
                         facets: (name: String, counts: [(String, Int)])?) throws
        -> ToolResult {
        let results = try store.search(plan.query, excludingDocsMatching: plan.negative)
        let hasMore = results.hits.count > limit
        let hits = Array(results.hits.prefix(limit))

        let rows = try documentRows(for: hits.map(\.docID)
                                    + results.nameMatches.map(\.id))
        let notes = [Self.veryCommonWordNote(results.totalsApproximate),
                     Self.fuzzyFallbackNote(results.fuzzyFallback),
                     Self.fuzzyExpandedNote(results.fuzzyExpanded,
                                            fallback: results.fuzzyFallback),
                     Self.quorumNote(results.quorum)].compactMap { $0 }
        let words = HitExplanation.words(ofQuery: rawQuery)
        // Tout ce qui coûte une LECTURE est calculé ici, avant `ToolBudget.fit`
        // qui refabrique la charge utile jusqu'à une dizaine de fois pour la
        // faire tenir : une sonde par essai serait une sonde de trop.
        let extras = try decorations(
            for: hits.map { (docID: $0.docID, page: $0.page, source: $0.source,
                             snippet: $0.snippet) },
            rows: rows, query: plan.query)
        let relevance = HitRelevance.percentages(bm25: hits.map(\.score))

        let digestHits: [SearchDigest.Hit] = hits.enumerated().map { rank, hit in
            let rowid = ToolSupport.rowid(docID: hit.docID, page: hit.page)
            let label = PageLayout.page(hit.page, ext: rows[hit.docID]?.record.ext ?? "",
                                        textPages: extras.textPages[hit.docID])
            return SearchDigest.Hit(
                docID: hit.docID, page: hit.page, snippet: hit.snippet,
                relevancePct: relevance[rank], source: hit.source,
                fuzzyDistance: hit.fuzzyDistance,
                slide: label.slide, embeddedImage: label.embeddedImage,
                timeSeconds: rowid.flatMap { extras.times[$0] },
                explanation: Self.why(words, text: hit.snippet,
                                      fuzzyDistance: hit.fuzzyDistance,
                                      quorum: results.quorum),
                tableOfContents: hit.tableOfContents)
        }
        let documents = Set(rows.keys).map {
            SearchDigest.Document(id: $0, record: rows[$0]?.record, links: links)
        }
        var digest = SearchDigest(
            hits: digestHits, documents: documents,
            nameMatches: results.nameMatches.map(\.id),
            totalPages: results.totalPages, totalDocs: results.totalDocs,
            totalsApproximate: results.totalsApproximate, notes: notes,
            quorum: results.quorum, fuzzyFallback: results.fuzzyFallback,
            fuzzyExpanded: results.fuzzyExpanded, facet: facets)

        // LE PLAFOND porte sur le JSON compté deux fois (`Budget.fitsResponse`) :
        // le bloc texte est plus court que le JSON, la mesure reste prudente.
        // Les extraits d'abord, les pages ensuite ; le curseur suit les pages
        // réellement rendues.
        var chosen: (chars: Int, count: Int) = (Int.max, hits.count)
        let (_, truncated) = ToolBudget.fit(textChars: 800,
                                            count: hits.count) { chars, count in
            chosen = (chars, count)
            var trial = digest
            trial.more = Self.more(hasMore || count < hits.count,
                                   offset: offset + count, arguments: arguments)
            return trial.json(snippetLimit: chars, hitLimit: count)
        }
        digest.hits = Array(digest.hits.prefix(chosen.count))
        digest.truncated = truncated
        digest.more = Self.more(hasMore || chosen.count < hits.count,
                                offset: offset + chosen.count, arguments: arguments)
        let limit = chosen.chars == 800 ? nil : chosen.chars
        return ToolResult(digest.json(snippetLimit: limit),
                          text: digest.text(snippetLimit: limit))
    }

    static func more(_ wanted: Bool, offset: Int,
                     arguments: [String: Any]) -> SearchDigest.More? {
        wanted ? .cursor(Cursor.encode(offset: offset, arguments: arguments)) : nil
    }

    /// Les notes se CUMULENT : un repli sur le lexical et un mot très fréquent
    /// sont deux limites différentes du même résultat, et n'en publier qu'une
    /// cacherait l'autre. Séparateur « · », comme la ligne d'état de la CLI.
    static func notes(_ parts: String?...) -> String? {
        let kept = parts.compactMap { $0 }.filter { !$0.isEmpty }
        return kept.isEmpty ? nil : kept.joined(separator: " · ")
    }

    /// Le mot est partout : le dire au modèle, qui peut ajouter un second terme
    /// de lui-même — ce que l'utilisateur devant sa barre de recherche ne fera
    /// que s'il comprend pourquoi (audit A1m-08).
    static func veryCommonWordNote(_ totalsApproximate: Bool) -> String? {
        totalsApproximate ? SearchAdvice.veryCommonWord : nil
    }

    /// La recherche exacte n'a rien rendu et la requête a été rejouée en
    /// tolérant les fautes (C2-08). Pour un modèle, c'est la différence entre
    /// « le corpus dit ceci » et « le corpus dit quelque chose de proche » : le
    /// mot cité dans sa réponse n'est PAS celui qu'on lui a donné, et chaque hit
    /// porte sa `fuzzy_distance`.
    static func fuzzyFallbackNote(_ fallback: Bool) -> String? {
        fallback ? SearchAdvice.fuzzyFallback : nil
    }

    /// L'expansion floue ORDINAIRE (lot MC2, PM-13) : des résultats portent une
    /// orthographe proche sans que la recherche ait eu à se replier. PAS EN
    /// MÊME TEMPS que le repli, qui dit déjà la même chose en plus fort — deux
    /// phrases sur le même fait feraient croire à deux limites.
    static func fuzzyExpandedNote(_ expanded: Bool, fallback: Bool) -> String? {
        expanded && !fallback ? SearchAdvice.fuzzyExpanded : nil
    }

    /// Moins de dix pages portaient TOUS les mots : la recherche a aussi rendu
    /// celles qui en portent la plupart (lot RK2, RK-04). Pour un modèle, la
    /// différence est celle entre « ces pages répondent à ma question » et
    /// « ces pages en traitent une partie » : la tête de liste porte tout, la
    /// suite non, et rien d'autre dans la réponse ne le dit.
    static func quorumNote(_ quorum: Bool) -> String? {
        quorum ? SearchAdvice.quorum : nil
    }

    /// L'explication d'un hit (A1-08), ou `nil`.
    ///
    /// Calculée sur l'EXTRAIT et non sur la page relue : le coût est nul, et
    /// c'est l'extrait que le modèle a sous les yeux. `SearchDigest` ne la
    /// PUBLIE que quand elle dit autre chose que « exact » (lot AG1) : un hit
    /// exact porte ses mots surlignés dans l'extrait, les répéter coûtait une
    /// trentaine de caractères par page.
    ///
    /// `textIsWholePage: false` : sur un extrait, l'absence d'un mot ne prouve
    /// rien, et un hit lexical porte de toute façon TOUS les mots positifs.
    /// `terms_missing` n'apparaît donc jamais ici.
    ///
    /// `quorum` (PM-14) : la passe de quorum a relâché le ET — une page peut ne
    /// porter que trois des neuf mots. `HitExplanation` rend alors `partial`
    /// avec ce que l'extrait montre, et toujours aucun manque.
    static func why(_ words: [QueryWord], text: String, fuzzyDistance: Int,
                    quorum: Bool = false) -> HitExplanation? {
        HitExplanation(words: words, text: text, fuzzyDistance: fuzzyDistance,
                       textIsWholePage: false, quorum: quorum)
    }

    /// Les lignes `docs` des hits, une sonde par document (clé primaire).
    private func documentRows(for ids: [Int64]) throws -> [Int64: DocRow] {
        var out: [Int64: DocRow] = [:]
        for id in Set(ids) { out[id] = try store.docRow(id: id) }
        return out
    }

    // MARK: - Facettes (PM-16e)

    /// Les valeurs de la facette demandée et leur compte, ou `nil`.
    ///
    /// PREMIÈRE PAGE SEULEMENT : un curseur ne recalcule pas les facettes —
    /// elles portent sur toute la recherche, pas sur la tranche, et les
    /// recompter à chaque page coûterait un balayage complet pour rendre
    /// exactement les mêmes nombres.
    static func facets(key name: String?, offset: Int,
                       plan: (query: SearchQuery, negative: String?),
                       store: ReadOnlyStore) throws
        -> (name: String, counts: [(String, Int)])? {
        guard let name, offset == 0, let key = Self.facetKey(name) else { return nil }
        let counts = try store.facets(plan.query, by: key,
                                      excludingDocsMatching: plan.negative)
        return (name, counts.filter { !$0.0.isEmpty })
    }

    /// `modified_year` PLUTÔT QUE `year` : les deux facettes d'année répondaient
    /// à des questions différentes sous des noms qui ne le disaient pas, et
    /// l'audit a montré qu'on posait l'une en lisant l'autre (`year` compte les
    /// dates du FICHIER — 193 documents « 2026 » pour un corpus de cours de
    /// 2024). Le cœur s'appelle encore `.year` ; le nom exposé au modèle est
    /// celui que la ligne de commande prendra (lot MC3).
    static func facetKey(_ name: String) -> FacetKey? {
        name == "modified_year" ? .year : FacetKey(rawValue: name)
    }

    // MARK: - Ce que chaque hit porte en plus (PM-19, PM-22, PM-24)

    /// Les marqueurs de surlignage demandés (`marks`).
    static func markers(_ arguments: [String: Any]) -> (open: String, close: String) {
        switch ToolSupport.string(arguments, "marks") {
        case "brackets":  return ("[", "]")
        case "asterisks": return ("**", "**")
        case "none":      return ("", "")
        default:          return ("«", "»")
        }
    }

    /// Ce qu'il a fallu LIRE pour habiller les hits — une fois, avant que
    /// `ToolBudget.fit` ne refabrique la charge utile.
    struct Decorations {
        /// Pages de texte des conteneurs qui rangent leurs images après
        /// (`PageLayout.textThenMedia`), par document.
        let textPages: [Int64: Int]
        /// Moment de la page transcrite, en secondes, par rowid.
        let times: [Int64: Int]
    }

    private func decorations(
        for pages: [(docID: Int64, page: Int, source: PageSource, snippet: String)],
        rows: [Int64: DocRow], query: SearchQuery) throws -> Decorations {
        // 1. La frontière diapositives / images incorporées, pour les seuls
        //    documents concernés : une requête, rien pour un PDF.
        let containers = Set(pages.map(\.docID)).filter {
            PageLayout.textThenMedia.contains(
                (rows[$0]?.record.ext ?? "").lowercased())
        }
        let textPages = containers.isEmpty
            ? [:] : try store.textPageCounts(forDocIDs: Array(containers))

        // 2. Le moment d'une page transcrite. L'extrait suffit le plus souvent
        //    (le marqueur qui précède le mot trouvé) ; sinon, et seulement
        //    alors, on relit le DÉBUT de la page — soixante-quatre caractères,
        //    de quoi porter un `[00:01] `.
        var times: [Int64: Int] = [:]
        var unresolved: [Int64] = []
        for page in pages where page.source == .transcript {
            guard let rowid = ToolSupport.rowid(docID: page.docID, page: page.page)
            else { continue }
            if let seconds = TranscriptTime.seconds(
                inSnippet: page.snippet, opening: query.snippetMarkers.open) {
                times[rowid] = seconds
            } else {
                unresolved.append(rowid)
            }
        }
        if !unresolved.isEmpty {
            let heads = try store.pagePreviews(for: unresolved, maxChars: 64)
            for rowid in unresolved {
                if let text = heads[rowid]?.preview,
                   let seconds = TranscriptTime.first(in: text) {
                    times[rowid] = seconds
                }
            }
        }
        return Decorations(textPages: textPages, times: times)
    }
}
