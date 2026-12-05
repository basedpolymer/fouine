// PreviewHTML.swift — les pages que l'aperçu fait dessiner à WebKit (lot PV2).
// Propriété : A-App.
//
// Deux formats y passent : le Markdown en mode « Document », mis en forme par
// `MarkdownHTML` (le moteur du guide), et la carte Anki, recto et verso. Tous
// deux gardent ce que l'aperçu Texte savait faire : les mots cherchés sur
// fond de leur couleur, et leur compte dans l'en-tête.
//
// LA PAGE NE PEUT RIEN CHARGER. Son texte vient de l'index, échappé avant
// d'être balisé (`MarkdownHTML.escape`) ; elle n'exécute aucun script à elle,
// et sa politique de contenu refuse toute ressource qui ne serait pas dans la
// page même. Une image Markdown n'est donc jamais chargée — son texte de
// remplacement la nomme —, et une capture de carte y entre en `data:`.

import AppKit
import Foundation
import FouineExtract

enum PreviewHTML {

    /// Rien ne se charge : ni script, ni feuille, ni image, ni police
    /// extérieurs. Les styles et les images de la page sont DANS la page.
    static let contentSecurityPolicy =
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:"

    /// Une page complète. La feuille de KaTeX — polices comprises, ~400 Ko —
    /// n'y entre que s'il y a une formule à dessiner.
    static func page(body: String) -> String {
        var style = MarkdownHTML.stylesheet + stylesheet + markStylesheet
        if body.contains("class=\"math"), let katex = KaTeXAssets.shared {
            style += katex.style
        }
        return """
        <!DOCTYPE html>
        <html><head><meta charset="utf-8">
        <meta http-equiv="Content-Security-Policy" content="\(contentSecurityPolicy)">
        <style>\(style)</style>
        </head><body>
        \(body)
        </body></html>
        """
    }

    // MARK: - Les mots cherchés

    struct Marked {
        let html: String
        /// Le texte qu'on lit à l'écran, morceau par morceau : c'est sur lui
        /// que l'en-tête compte les occurrences, comme l'aperçu Texte compte
        /// sur le texte affiché.
        let visibleText: String
    }

    /// Les occurrences des termes, chacune dans un `<mark>` de sa couleur.
    ///
    /// SEUL LE TEXTE ENTRE LES BALISES est touché : un attribut (`href`, `src`)
    /// ne reçoit jamais de balise. Les formules non plus — un `<mark>` au
    /// milieu d'une source LaTeX la casserait. Une occurrence ne traverse pas
    /// une balise : « **poly**mère » ne compte pas pour « polymère », et
    /// l'aperçu Texte ne le surligne pas davantage.
    static func marking(_ html: String, terms: [HighlightTerm]) -> Marked {
        var out = ""
        var visible: [String] = []
        var inMath = false
        var cursor = html.startIndex
        while cursor < html.endIndex {
            if html[cursor] == "<" {
                let close = html[cursor...].firstIndex(of: ">")
                    .map { html.index(after: $0) } ?? html.endIndex
                let tag = html[cursor..<close]
                if tag.hasPrefix("<span class=\"math") {
                    inMath = true
                } else if inMath, tag == "</span>" {
                    inMath = false
                }
                out += tag
                cursor = close
                continue
            }
            let next = html[cursor...].firstIndex(of: "<") ?? html.endIndex
            let chunk = String(html[cursor..<next])
            cursor = next
            if inMath || terms.isEmpty {
                out += chunk
                if !inMath { visible.append(unescape(chunk)) }
                continue
            }
            let plain = unescape(chunk)
            visible.append(plain)
            var piece = ""
            var from = plain.startIndex
            for mark in TextHighlighter.ranges(in: plain, terms: terms) {
                piece += MarkdownHTML.escape(String(plain[from..<mark.range.lowerBound]))
                piece += "<mark class=\"t\(colorSlot(mark.colorIndex))\">"
                    + MarkdownHTML.escape(String(plain[mark.range])) + "</mark>"
                from = mark.range.upperBound
            }
            piece += MarkdownHTML.escape(String(plain[from...]))
            out += piece
        }
        return Marked(html: out, visibleText: visible.joined(separator: "\n"))
    }

    /// Le texte d'un morceau, entités rendues : `MarkdownHTML.escape` n'en
    /// produit que trois, et `&amp;` se défait en dernier.
    static func unescape(_ text: String) -> String {
        guard text.contains("&") else { return text }
        return text.replacingOccurrences(of: "&lt;", with: "<")
            .replacingOccurrences(of: "&gt;", with: ">")
            .replacingOccurrences(of: "&quot;", with: "\"")
            .replacingOccurrences(of: "&amp;", with: "&")
    }

    private static func colorSlot(_ index: Int) -> Int {
        let count = TermPalette.base.count
        return ((index % count) + count) % count
    }

    // MARK: - Feuilles de style

    /// Les couleurs des mots cherchés : celles de `TermPalette`, résolues en
    /// clair et en sombre — la page ne connaît pas les couleurs du système.
    static let markStylesheet: String = {
        func rgba(_ color: NSColor, _ appearance: NSAppearance.Name) -> String {
            var value = "transparent"
            NSAppearance(named: appearance)?.performAsCurrentDrawingAppearance {
                if let c = color.usingColorSpace(.sRGB) {
                    value = "rgba(\(Int(c.redComponent * 255)), \(Int(c.greenComponent * 255)), "
                        + "\(Int(c.blueComponent * 255)), 0.28)"
                }
            }
            return value
        }
        var light = "mark { color: inherit; font-weight: 600; border-radius: 2px; padding: 0 1px; }\n"
        var dark = ""
        for (slot, color) in TermPalette.base.enumerated() {
            light += "mark.t\(slot) { background: \(rgba(color, .aqua)); }\n"
            dark += "mark.t\(slot) { background: \(rgba(color, .darkAqua)); }\n"
        }
        return light + "@media (prefers-color-scheme: dark) {\n" + dark + "}\n"
    }()

    /// Ce que l'aperçu change à la feuille du guide : une colonne étroite, pas
    /// une page de lecture. Et la carte Anki.
    static let stylesheet = """
    body { max-width: 52em; margin: 0; padding: 14px 18px 40px; font-size: 14px; \
    overflow-wrap: break-word; }
    h1 { font-size: 1.6em; } h2 { margin-top: 1.4em; }
    .image { color: var(--muted); font-style: italic; }
    .image::before { content: "▣ "; font-style: normal; }
    .math { font: .9em/1.4 ui-monospace, "SF Mono", Menlo, monospace; color: var(--muted); }
    .math.display { display: block; margin: .6em 0; }
    .math.rendered { font: inherit; color: inherit; }
    .math.display.rendered { text-align: center; }
    .card { max-width: 42em; }
    .card .front { font-size: 1.12em; }
    .card .flip { border: 0; border-top: 1px dashed var(--rule); margin: 1.1em 0; }
    .card .field { white-space: pre-wrap; margin: 0 0 .9em; }
    .card .cloze { color: #1458c8; font-weight: 600; }
    .card .source { color: var(--muted); font-size: .86em; margin: .2em 0; }
    .card figure { margin: 1em 0 0; }
    .card img { max-width: 100%; border: 1px solid var(--rule); border-radius: 6px; }
    @media (prefers-color-scheme: dark) { .card .cloze { color: #7db4f0; } }
    """
}

// MARK: - La carte Anki

/// Une carte comme Anki la montre au verso : la question, la réponse du trou en
/// évidence, puis le reste des champs et la capture du cours.
///
/// LE PREMIER CHAMP EST LE RECTO, les suivants le verso : c'est l'ordre de
/// tous les types de note d'Anki (Recto/Verso, Texte/Extra). Les noms des
/// champs ne sont pas dans le fichier recopié, et une carte se lit sans eux.
enum AnkiCardHTML {

    /// - Parameter images: les captures, déjà en `data:` ; la n-ième est
    ///   cliquable sous `fouine-image://n`.
    static func body(fields: [String], images: [String]) -> String {
        guard let front = fields.first else { return "" }
        var html = "<div class=\"card\">\n<section class=\"front\">" + field(front) + "</section>\n"
        let back = fields.dropFirst()
        if !back.isEmpty || !images.isEmpty {
            html += "<hr class=\"flip\">\n<section class=\"back\">"
            for text in back { html += field(text) }
            for (index, source) in images.enumerated() {
                html += "<figure><a href=\"fouine-image://\(index)\"><img src=\"\(source)\" alt=\"\"></a></figure>"
            }
            html += "</section>\n"
        }
        return html + "</div>"
    }

    /// Un champ : ses lignes « Source : … » à part, en légende.
    static func field(_ text: String) -> String {
        var main: [String] = []
        var sources: [String] = []
        for line in text.components(separatedBy: "\n") {
            if isSourceLine(line) { sources.append(line) } else { main.append(line) }
        }
        var out = ""
        let body = main.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
        if !body.isEmpty { out += "<div class=\"field\">" + inline(body) + "</div>" }
        for line in sources { out += "<div class=\"source\">" + inline(line) + "</div>" }
        return out
    }

    /// « Source : cours.pdf, p. 15 » — la ligne de traçabilité des cartes.
    static func isSourceLine(_ line: String) -> Bool {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        guard trimmed.hasPrefix("Source") else { return false }
        let rest = trimmed.dropFirst("Source".count).drop { $0 == "s" || $0 == " " }
        return rest.first == ":"
    }

    /// Le texte échappé, formules mises de côté, réponses des trous en
    /// `<span class="cloze">`. Une borne de trou sans sa jumelle — coupée par
    /// une formule — ne produit pas de balise orpheline.
    static func inline(_ text: String) -> String {
        var formulas: [(tex: String, display: Bool)] = []
        let carrier = MarkdownHTML.settingAsideMath(text, into: &formulas)
        var html = ""
        var depth = 0
        for character in MarkdownHTML.escape(carrier) {
            let scalar = character.unicodeScalars.first
            if character.unicodeScalars.count == 1, scalar == MaterializedText.clozeOpen {
                html += "<span class=\"cloze\">"
                depth += 1
            } else if character.unicodeScalars.count == 1, scalar == MaterializedText.clozeClose {
                if depth > 0 { html += "</span>"; depth -= 1 }
            } else {
                html.append(character)
            }
        }
        html += String(repeating: "</span>", count: depth)
        return MarkdownHTML.restoringMath(html, formulas,
                                          clean: MaterializedText.withoutClozeBounds)
    }
}
