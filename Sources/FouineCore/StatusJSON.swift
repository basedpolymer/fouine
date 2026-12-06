// StatusJSON.swift — les objets JSON d'ÉTAT que plusieurs surfaces publient.
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
// Propriété : A-Core. Lot MC4 (constat PM-32).
//
// POURQUOI CE FICHIER EXISTE. `disk_budget` était calculé dans
// l'exécutable de la ligne de commande, inaccessible au serveur MCP (constat
// PM-32, 13/09/2026). Le budget a été retiré le 06/12/2026 (lot QF1) ; ce qui
// le remplace — la place libre sur le disque de l'index — se construit ici,
// pour que `status --json`, `doctor --json` et `fouine_status` disent la même
// chose.

import Foundation

public enum StatusJSON {

    // MARK: - Place libre (lot QF1)

    /// L'objet `disk_space` : `free_bytes` et `level` (`ok`, `low`, `tight`).
    /// `nil` quand la place libre n'a pas pu être lue.
    public static func diskSpaceJSON(freeBytes: Int?) -> [String: Any]? {
        guard let free = freeBytes else { return nil }
        return ["free_bytes": free,
                "level": DiskSpace.level(freeBytes: free).rawValue]
    }
}
