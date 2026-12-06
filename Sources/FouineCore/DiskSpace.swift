// DiskSpace.swift — « reste-t-il de la place pour l'index ? » (lot QF1).
// Propriété : A-Core.
//
// CE QUI A ÉTÉ RETIRÉ, ET POURQUOI. Jusqu'au 06/12/2026, `status`, `doctor` et
// `fouine_status` comparaient le poids de l'index à un BUDGET — le critère P5
// de la SPEC, 2,5 Go puis 10 Go le matin même —, avec un pourcentage, une
// projection en pages et un avertissement dès 80 %. Rien ne s'arrêtait à
// 100 % : c'était un chiffre arbitraire qui produisait de fausses alertes
// (« 113 % du budget » pour une base de 2,83 Go en bonne santé). Le
// propriétaire l'a fait retirer.
//
// Ce qui peut VRAIMENT gêner, c'est un disque qui se remplit. L'application le
// surveillait déjà (lot MO-03, `DiskSpaceNotice`) ; la règle est maintenant
// ici, et les trois surfaces — application, ligne de commande, serveur MCP —
// la lisent au même endroit.

import Foundation

public enum DiskSpace {

    /// Ce qu'il y a à dire de la place libre — le plus souvent, rien.
    public enum Level: String, Sendable {
        /// 5 Go ou plus : silence.
        case ok
        /// Sous `lowFreeBytes` : on dit le reste, sans alarme.
        case low
        /// Sous `tightFreeBytes` : on le dit, avec le geste.
        case tight
    }

    /// Sous ce reste, on parle (5 × 10⁹ octets, comptés comme le Finder) :
    /// c'est vers ce seuil que macOS commence lui-même à prévenir.
    public static let lowFreeBytes = 5_000_000_000
    /// Sous ce reste, on parle fort : le système n'est plus loin de refuser
    /// d'écrire.
    public static let tightFreeBytes = 1_000_000_000

    public static func level(freeBytes: Int) -> Level {
        if freeBytes < tightFreeBytes { return .tight }
        if freeBytes < lowFreeBytes { return .low }
        return .ok
    }

    /// La place libre sur le volume qui porte `url`, telle que macOS la promet
    /// à une écriture importante (`volumeAvailableCapacityForImportantUsage` :
    /// le système compte dedans ce qu'il peut purger lui-même, c'est le
    /// chiffre du Finder). `nil` si le fichier n'existe pas ou si le volume ne
    /// répond pas : une phrase fausse vaut moins que rien.
    public static func freeBytes(at url: URL) -> Int? {
        let values = try? url.resourceValues(
            forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        guard let free = values?.volumeAvailableCapacityForImportantUsage else { return nil }
        return Int(clamping: free)
    }

    /// Des octets décimaux (10³), comme le Finder : « 2.83 GB », « 812.4 MB ».
    /// Les zéros finals tombent : « 3 GB », « 800 MB ».
    public static func human(_ bytes: Int) -> String {
        let value = Double(bytes)
        if value < 1e6 { return String(format: "%.0f kB", value / 1e3) }
        if value < 1e9 { return trimmed(String(format: "%.1f", value / 1e6)) + " MB" }
        return trimmed(String(format: "%.2f", value / 1e9)) + " GB"
    }

    private static func trimmed(_ number: String) -> String {
        var text = number
        while text.hasSuffix("0") { text.removeLast() }
        if text.hasSuffix(".") { text.removeLast() }
        return text
    }

    /// La phrase de la ligne de commande et du serveur MCP, en anglais, ou
    /// `nil` quand il n'y a rien à dire. Le geste est dedans quand la place
    /// manque vraiment : dire « 0.8 GB » sans dire quoi faire ne renseigne
    /// personne.
    public static func sentence(freeBytes: Int?, indexBytes: Int) -> String? {
        guard let free = freeBytes else { return nil }
        switch level(freeBytes: free) {
        case .ok:
            return nil
        case .low:
            return "\(human(free)) left on the index's disk; the index uses \(human(indexBytes))"
        case .tight:
            return "only \(human(free)) left on the index's disk and the index uses "
                + "\(human(indexBytes)): Fouine may run out of room. Free up some space, "
                + "or remove folders you no longer need (`fouine maintain --vacuum` "
                + "gives back the space the index no longer uses)"
        }
    }
}
