// KaTeXAssets.swift — les formules de l'aperçu, sans réseau (lot PV2).
// Propriété : A-App.
//
// Les cartes Anki du propriétaire portent presque toutes une formule
// (`\(x_{n+1} = x_n - \dfrac{f(x_n)}{f'(x_n)}\)`), et l'aperçu les montrait en
// LaTeX brut. KaTeX (MIT) les dessine : son script, sa feuille de style et ses
// polices voyagent dans le bundle (`Packaging/bundle.sh` → `Resources/katex/`),
// tels que publiés sur npm (THIRD_PARTY_LICENSES.md).
//
// RIEN NE VIENT DU RÉSEAU, NI DU DISQUE, PENDANT LE RENDU. La page de l'aperçu
// interdit tout chargement (`PreviewHTML.contentSecurityPolicy`) : les polices
// y entrent en `data:` dans la feuille de style, et le script n'est pas un
// `<script>` de la page — la page n'exécute rien — mais un script de
// l'APPLICATION, injecté dans un monde à part (`RenderedPageView`).
//
// Hors de Fouine.app (tests, `swift run`), le dossier n'existe pas : les
// formules restent alors en LaTeX, dans la police du code.

import Foundation

enum KaTeXAssets {

    struct Loaded {
        /// KaTeX, l'extension mhchem (`\ce{H2O}`), puis l'appel qui dessine
        /// chaque `.math` de la page.
        let script: String
        /// La feuille de style de KaTeX, polices comprises.
        let style: String
    }

    /// Lu une fois par lancement : ~300 Ko de script, ~400 Ko de polices.
    static let shared: Loaded? = folder().flatMap(load(from:))

    /// Le dossier `katex` d'une copie de Fouine, s'il est complet.
    static func folder(bundle: Bundle = .main) -> URL? {
        guard let url = bundle.resourceURL?
            .appendingPathComponent("katex", isDirectory: true),
              FileManager.default.fileExists(
                atPath: url.appendingPathComponent("katex.min.js").path)
        else { return nil }
        return url
    }

    static func load(from folder: URL) -> Loaded? {
        guard let katex = try? String(
                contentsOf: folder.appendingPathComponent("katex.min.js"), encoding: .utf8),
              let css = try? String(
                contentsOf: folder.appendingPathComponent("katex.min.css"), encoding: .utf8)
        else { return nil }
        // mhchem est un complément : sans lui, `\ce{…}` s'affiche en erreur
        // rouge et le reste des formules se dessine quand même.
        let mhchem = (try? String(contentsOf: folder.appendingPathComponent("mhchem.min.js"),
                                  encoding: .utf8)) ?? ""
        let style = inliningFonts(css, fonts: folder.appendingPathComponent("fonts"))
        return Loaded(script: katex + "\n;\n" + mhchem + "\n;\n" + renderCall,
                      style: style)
    }

    /// Chaque `.math` reçoit son dessin ; une formule fautive s'affiche en
    /// rouge (`throwOnError: false`) au lieu d'arrêter les suivantes. `trust`
    /// reste faux : ni `\href`, ni `\url`, ni `\includegraphics`.
    static let renderCall = """
    (function () {
      if (typeof katex === "undefined") { return; }
      document.querySelectorAll(".math").forEach(function (element) {
        try {
          katex.render(element.textContent, element, {
            displayMode: element.classList.contains("display"),
            throwOnError: false, strict: "ignore", trust: false
          });
          element.classList.add("rendered");
        } catch (error) {}
      });
    })();
    """

    /// Chaque police en `data:`, et seulement sa forme woff2 : la feuille
    /// publiée nomme aussi le woff et le ttf, que WebKit n'irait chercher que
    /// si le woff2 manquait — et qui ne sont pas livrés.
    static func inliningFonts(_ css: String, fonts: URL) -> String {
        guard let expression = try? NSRegularExpression(
            pattern: #"url\(fonts/([A-Za-z0-9_\-]+)\.woff2\) format\("woff2"\)(?:,url\(fonts/[^)]+\) format\("[a-z]+"\))*"#)
        else { return css }
        var out = ""
        var cursor = css.startIndex
        for match in expression.matches(in: css, range: NSRange(css.startIndex..., in: css)) {
            guard let whole = Range(match.range, in: css),
                  let name = Range(match.range(at: 1), in: css) else { continue }
            out += css[cursor..<whole.lowerBound]
            let file = fonts.appendingPathComponent(String(css[name]) + ".woff2")
            if let data = try? Data(contentsOf: file) {
                out += "url(data:font/woff2;base64,\(data.base64EncodedString())) format(\"woff2\")"
            } else {
                out += css[whole]
            }
            cursor = whole.upperBound
        }
        out += css[cursor...]
        return out
    }
}
