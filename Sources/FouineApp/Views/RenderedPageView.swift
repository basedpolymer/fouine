// RenderedPageView.swift — le Markdown mis en forme et la carte Anki (lot PV2).
// Propriété : A-App.
//
// Une `WKWebView` qui affiche une page ÉCRITE PAR FOUINE (`PreviewHTML`), et
// rien d'autre :
//   · aucun script de la page ne tourne (`allowsContentJavaScript = false`) ;
//     KaTeX est un script de l'APPLICATION, injecté dans un monde à part
//     (`WKContentWorld.defaultClient`) — il voit le DOM, la page ne le voit
//     pas ;
//   · aucune navigation : un lien `http(s)` ou `mailto` s'ouvre dans le
//     navigateur, une capture de carte dans l'application des images, et tout
//     le reste est refusé ;
//   · aucune donnée gardée (`.nonPersistent()`).

import AppKit
import SwiftUI
import WebKit

struct RenderedPageView: NSViewRepresentable {
    let html: String
    /// Ouvre la n-ième capture de la carte (`fouine-image://n`).
    var openImage: (Int) -> Void = { _ in }

    func makeNSView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.defaultWebpagePreferences.allowsContentJavaScript = false
        configuration.websiteDataStore = .nonPersistent()
        if let katex = KaTeXAssets.shared {
            configuration.userContentController.addUserScript(WKUserScript(
                source: katex.script, injectionTime: .atDocumentEnd,
                forMainFrameOnly: true, in: .defaultClient))
        }
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.navigationDelegate = context.coordinator
        view.allowsBackForwardNavigationGestures = false
        view.allowsMagnification = true
        view.underPageBackgroundColor = .textBackgroundColor
        context.coordinator.openImage = openImage
        context.coordinator.show(html, in: view)
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        context.coordinator.openImage = openImage
        // Ne recharger QUE sur un changement de page : `body` est réévalué
        // pour un simple survol de bouton, et un rechargement remonte en haut.
        context.coordinator.show(html, in: view)
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    final class Coordinator: NSObject, WKNavigationDelegate {
        var openImage: (Int) -> Void = { _ in }
        private var shown: String?

        func show(_ html: String, in view: WKWebView) {
            guard html != shown else { return }
            shown = html
            view.loadHTMLString(html, baseURL: nil)
        }

        func webView(_ webView: WKWebView,
                     decidePolicyFor navigationAction: WKNavigationAction,
                     decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            guard navigationAction.navigationType == .linkActivated,
                  let url = navigationAction.request.url else {
                // Le chargement de la page elle-même.
                return decisionHandler(
                    navigationAction.navigationType == .other ? .allow : .cancel)
            }
            switch url.scheme?.lowercased() {
            case "fouine-image":
                if let index = Int(url.host ?? "") { openImage(index) }
            case "http", "https", "mailto":
                NSWorkspace.shared.open(url)
            default:
                break
            }
            decisionHandler(.cancel)
        }
    }
}

/// Un fichier Markdown en mode « Document » : la page mise en forme, mots
/// cherchés compris.
struct MarkdownPreviewView: View {
    let page: PageTextContent
    let terms: [HighlightTerm]
    var identity: HitKey?
    var title: String
    var onCounts: (OccurrenceTally.Counts) -> Void = { _ in }

    @State private var html: String?

    var body: some View {
        ZStack {
            Color(nsColor: .textBackgroundColor)
            if let html {
                RenderedPageView(html: html)
                    .accessibilityLabel(String(localized: "Preview of \(title)"))
                    .accessibilityIdentifier("preview.markdown")
            }
        }
        .task(id: page.renderKey(identity: identity, terms: terms)) {
            let marked = PreviewHTML.marking(MarkdownHTML.body(page.text), terms: terms)
            html = PreviewHTML.page(body: "<article class=\"markdown\">\n"
                                    + marked.html + "\n</article>")
            onCounts(OccurrenceTally.counts(in: marked.visibleText, terms: terms))
        }
    }
}

/// Une carte Anki : recto, verso, réponse du trou en évidence, formules
/// dessinées, capture du cours en grand.
struct AnkiCardPreviewView: View {
    let page: PageTextContent
    let terms: [HighlightTerm]
    var identity: HitKey?
    var title: String
    var onCounts: (OccurrenceTally.Counts) -> Void = { _ in }

    @State private var html: String?

    var body: some View {
        ZStack {
            Color(nsColor: .textBackgroundColor)
            if let html {
                RenderedPageView(html: html, openImage: { index in
                    guard page.images.indices.contains(index) else { return }
                    NSWorkspace.shared.open(page.images[index])
                })
                .accessibilityLabel(String(localized: "Preview of \(title)"))
                .accessibilityIdentifier("preview.card")
            }
        }
        .task(id: page.renderKey(identity: identity, terms: terms) + "|\(page.images)") {
            // Les captures pèsent quelques centaines de kilo-octets : lues hors
            // du fil principal. Une image illisible est simplement absente.
            let urls = page.images
            let sources = await Task.detached(priority: .userInitiated) {
                urls.compactMap(Self.dataURI)
            }.value
            if Task.isCancelled { return }
            let marked = PreviewHTML.marking(
                AnkiCardHTML.body(fields: page.cardFields, images: sources), terms: terms)
            html = PreviewHTML.page(body: marked.html)
            onCounts(OccurrenceTally.counts(in: marked.visibleText, terms: terms))
        }
    }

    /// Une image en `data:`, seule forme que la page accepte. Au-delà de
    /// 12 Mo, ce n'est plus une capture de cours, et elle n'entre pas.
    nonisolated static func dataURI(_ url: URL) -> String? {
        let types = ["png": "image/png", "jpg": "image/jpeg", "jpeg": "image/jpeg",
                     "gif": "image/gif", "webp": "image/webp", "svg": "image/svg+xml",
                     "heic": "image/heic", "tif": "image/tiff", "tiff": "image/tiff"]
        guard let type = types[url.pathExtension.lowercased()],
              let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize,
              size <= 12 << 20,
              let data = try? Data(contentsOf: url) else { return nil }
        return "data:\(type);base64,\(data.base64EncodedString())"
    }
}
