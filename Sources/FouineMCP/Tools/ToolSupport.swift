// ToolSupport.swift — ce que les quatre outils partagent.
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// Les mots des états et la lecture des arguments. Les champs d'une page
// trouvée vivent dans `SearchDigest`, ceux d'une page lue dans `PageReading`,
// ceux d'un document listé dans `DocumentEntry` (FouineCore) : la CLI rend les
// mêmes (lot AG1).

import Foundation
import FouineCore
import FouineMCPKit

enum ToolSupport {

    // MARK: - Étiquettes

    /// Le mot de l'option `state` vers les états de la base ; le sens inverse
    /// est `DocumentEntry.word`, le même vocabulaire à l'entrée et à la sortie.
    static func states(for name: String) -> [DocState]? {
        switch name {
        case "indexed": return [.extracted]
        case "failed":  return [.failed]
        case "skipped": return [.skipped]
        case "pending": return [.discovered]
        default:        return nil          // "any"
        }
    }

    // MARK: - Arguments

    static func int(_ arguments: [String: Any], _ key: String, _ fallback: Int) -> Int {
        (arguments[key] as? NSNumber)?.intValue ?? fallback
    }

    static func double(_ arguments: [String: Any], _ key: String,
                       _ fallback: Double) -> Double {
        (arguments[key] as? NSNumber)?.doubleValue ?? fallback
    }

    static func string(_ arguments: [String: Any], _ key: String) -> String? {
        guard let value = arguments[key] as? String,
              !value.trimmingCharacters(in: .whitespaces).isEmpty else { return nil }
        return value
    }

    static func int64s(_ arguments: [String: Any], _ key: String) -> [Int64] {
        (arguments[key] as? [Any])?.compactMap { ($0 as? NSNumber)?.int64Value } ?? []
    }

    /// Le décalage porté par un curseur, ou 0. Un curseur d'une AUTRE requête
    /// lève une `-32602` : c'est tout l'intérêt de l'empreinte (voir `Cursor`).
    static func offset(from arguments: [String: Any]) throws -> Int {
        guard let token = arguments["cursor"] as? String, !token.isEmpty else {
            return 0
        }
        do { return try Cursor.decode(token, arguments: arguments) }
        catch let failure as Cursor.Failure { throw failure.jsonRPCError }
    }

    /// Une page hors de la plage du rowid structuré ferait CASSER le programme
    /// (`Schema.ftsRowID` a une `precondition`, et c'est délibéré : rendre un
    /// rowid qui appartient à un autre document est pire). Les schémas d'entrée
    /// bornent déjà `page`, mais un seul chemin qui l'oublierait suffirait.
    static func rowid(docID: Int64, page: Int) -> Int64? {
        guard docID >= 0, page >= 0, page <= Schema.maxPage else { return nil }
        return Schema.ftsRowID(docID: docID, page: page)
    }
}

// MARK: - Plafond de réponse

/// Ce qui garantit qu'aucune réponse ne dépasse `Budget.responseCharacters`.
///
/// L'ORDRE DES SACRIFICES EST LE POINT. On raccourcit d'abord les EXTRAITS
/// (garder dix hits courts vaut mieux que trois hits longs : un agent cherche
/// où regarder, pas à lire), puis, seulement si cela ne suffit pas, on retire
/// des éléments. Dans les deux cas la réponse porte `truncated: true` et,
/// quand l'outil pagine, un `next_cursor` : une troncature MUETTE est la pire
/// sortie possible pour un modèle, qui la lit comme « il n'y a rien de plus ».
///
/// La charge utile n'est JAMAIS coupée au milieu de son JSON : on refabrique
/// une charge utile complète et plus petite, on ne tronçonne pas une chaîne
/// sérialisée.
enum ToolBudget {

    /// Refabrique la charge utile jusqu'à ce qu'elle tienne.
    ///
    /// - Parameters:
    ///   - textChars: longueur d'extrait demandée par l'appelant.
    ///   - count: nombre d'éléments à rendre.
    ///   - render: fabrique la charge utile pour un couple (extrait, nombre).
    /// - Returns: la charge utile retenue, et si elle a été raccourcie.
    static func fit(textChars: Int, count: Int,
                    render: (_ textChars: Int, _ count: Int) -> [String: Any])
        -> (payload: [String: Any], truncated: Bool) {
        var attempts: [(Int, Int)] = [(textChars, count)]
        // 1. Les extraits, par moitiés, jusqu'au minimum lisible.
        var chars = textChars
        while chars > 80 {
            chars = max(80, chars / 2)
            attempts.append((chars, count))
        }
        // 2. Puis les éléments, par moitiés, jusqu'à un seul.
        var kept = count
        while kept > 1 {
            kept = max(1, kept / 2)
            attempts.append((chars, kept))
        }

        var last: [String: Any] = [:]
        for (index, attempt) in attempts.enumerated() {
            let payload = render(attempt.0, attempt.1)
            last = payload
            // `fitsResponse` et non `size(of:) <= responseCharacters` : le
            // plafond porte sur le MESSAGE, qui porte la charge utile deux fois
            // (CM-09). C'est la seule ligne du correctif.
            if Budget.fitsResponse(payload) {
                return (payload, index > 0)
            }
        }
        // Un seul élément qui dépasse encore : on le rend quand même, comme
        // `Budget.take` rend toujours son premier élément. Rendre une réponse
        // vide serait pire, et `truncated` le dit.
        return (last, true)
    }
}
