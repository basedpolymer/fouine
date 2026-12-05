// DocumentEntry.swift — un document LISTÉ, dans les deux formes (lot AG1).
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// `fouine_list_documents` et `fouine list` rendent la MÊME ligne et les MÊMES
// clés, tirées d'ici : le texte pour un modèle ou un terminal, le JSON pour un
// programme. Un champ absent vaut sa valeur ordinaire : `state` n'est dit que
// hors `indexed`, `ocr_pages` qu'au-dessus de zéro, `doc_date` que quand le
// document en porte une, `unmounted` que quand son volume est débranché.
//
// UN chemin par document : l'absolu quand le volume est monté, le chemin DANS
// le volume sinon (`unmounted: true` le dit). Le chemin relatif au volume,
// sans `/` initial, ne veut rien dire hors de Fouine.

import Foundation

public enum DocumentEntry {

    /// Le mot ANGLAIS d'un état, celui de l'option `state` des deux surfaces :
    /// une ligne lue doit pouvoir être redemandée avec le mot qu'elle porte.
    public static func word(_ state: DocState) -> String {
        switch state {
        case .discovered: return "pending"
        case .extracted:  return "indexed"
        case .failed:     return "failed"
        case .skipped:    return "skipped"
        }
    }

    /// `AAAA-MM-JJ`, en UTC : un client n'est pas forcément sur cette machine,
    /// et une date de fichier n'a pas besoin de son heure.
    public static func day(_ epoch: Double) -> String {
        let civil = DocumentDate.civil(epoch)
        return String(format: "%04d-%02d-%02d", civil.year, civil.month, civil.day)
    }

    /// Les chemins absolus d'une page de listage, UN point de montage résolu
    /// par volume : `VolumeResolver.mountPoint` énumère les volumes montés à
    /// chaque appel, et une page porte un ou deux volumes, jamais cinq cents.
    public static func absolutePaths(_ rows: [DocumentListing]) -> [Int64: String] {
        var mounts: [String: URL?] = [:]
        var paths: [Int64: String] = [:]
        for row in rows {
            let mount = mounts[row.volUUID]
                ?? VolumeResolver.mountPoint(forVolumeUUID: row.volUUID)
            mounts[row.volUUID] = mount
            guard let mount else { continue }
            paths[row.id] = (row.relPath.isEmpty
                ? mount : mount.appendingPathComponent(row.relPath)).path
        }
        return paths
    }

    /// Un document : `[id] chemin · N p. · modified AAAA-MM-JJ`, puis ce qui
    /// sort de l'ordinaire. `links` ajoute le lien `fouine://` du DOCUMENT,
    /// sans page : un listage désigne des documents.
    public static func make(_ row: DocumentListing, absolutePath: String?,
                            ocrPages: Int, links: Bool)
        -> (json: [String: Any], line: String) {
        let modified = day(row.mtime)
        let path = absolutePath ?? row.relPath
        var json: [String: Any] = [
            "doc_id": row.id,
            "path": path,
            "pages": row.nPages,
            "modified": modified,
        ]
        var parts = ["[\(row.id)] \(path)", "\(row.nPages) p.", "modified \(modified)"]
        if absolutePath == nil {
            json["unmounted"] = true
            parts.append("volume not mounted")
        }
        // La date INSCRITE DANS LE DOCUMENT (schéma v9) : rien à voir avec
        // celle du fichier.
        if let date = row.docDate.map(day) {
            json["doc_date"] = date
            parts.append("dated \(date)")
        }
        if ocrPages > 0 {
            json["ocr_pages"] = ocrPages
            parts.append("\(ocrPages) OCR page\(ocrPages == 1 ? "" : "s")")
        }
        if row.state != .extracted {
            let state = word(row.state)
            json["state"] = state
            parts.append(state + (row.err.map { ": " + $0 } ?? ""))
        }
        if let err = row.err { json["error"] = err }
        if links {
            json["link"] = DeepLink.link(absolutePath: absolutePath, docID: row.id,
                                         page: nil).absoluteString
        }
        return (json, parts.joined(separator: " · "))
    }
}
