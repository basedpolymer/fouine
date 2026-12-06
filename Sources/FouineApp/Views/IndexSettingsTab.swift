// IndexSettingsTab.swift — l'onglet Réglages ▸ Index (IX3, ex-fenêtre « Votre
// index » d'IX2). Propriété : A-App. SPEC §5.6, amendements du 12/09/2026 et
// du 23/10/2026.
//
// POURQUOI UN ONGLET ET PLUS UNE FENÊTRE. Demande du propriétaire du
// 23/10/2026 : « Votre index » rejoint les réglages. Une fenêtre de plus à
// retrouver dans le menu Fenêtre, pour un public qui cherche tout dans ⌘, ;
// l'état et les comptes y côtoient maintenant les réglages qui les gouvernent.
// « Détails… » sous la carte ouvre cet onglet (`openSettings(on: .index)`).
//
// CE QU'IL DIT, DANS CET ORDRE. Ce que fait Fouine — l'état complet, nom du
// document, barre et « 312 / 1 200 pages » compris, et les deux gestes de
// l'état ; ce que l'index contient — comptes, documents illisibles, nouveautés
// depuis la dernière visite, place disque ; les pages scannées sans texte
// lisible, s'il y en a, SANS geste (une relecture en masse rend le même
// résultat, `ScannedPagesWithoutText`).
//
// L'interrupteur « Mettre l'index à jour automatiquement » n'est PLUS ici : il
// est allé en tête de Réglages ▸ Indexation ▸ « Quand mettre à jour
// automatiquement », au-dessus des trois conditions qu'il gouverne. Dans la
// fenêtre, une phrase renvoyait de l'un à l'autre ; dans une même fenêtre de
// réglages, ils se tiennent.
//
// La vue ne décide de rien : `IndexStatus`, `IndexDetailsActivity`,
// `DocumentCountAffordance`, `DiskSpaceNotice`, `ScannedPagesWithoutText` et
// `IndexAction.needsMainWindow` sont purs et testés.
//
// MISE EN PAGE. Celle des autres onglets — `ScrollView`, titres en `.headline`,
// séparateurs — et non le `Form` groupé de l'ancienne fenêtre : six onglets
// d'une même fenêtre doivent se ressembler. Les liens portent leur couleur
// explicitement : `.link` sortait en blanc sur un fond qui n'est pas celui
// d'une fenêtre ordinaire (BU-04).

import SwiftUI
import AppKit

/// Ce que la section « Ce que fait Fouine » présente comme geste, et s'il
/// répond encore.
///
/// POURQUOI UN TYPE (PI-07). La fenêtre rendait `status.primaryAction` brut :
/// le bouton « Stop » restait cliquable, et recliquable, sans tourniquet, alors
/// que la carte désarme le sien dès le clic. Seul `IndexCardSummary` sait qu'un
/// arrêt a été demandé et n'a pas encore abouti (`isStopping`, ST1) — l'état
/// publié, lui, a déjà perdu son geste. On réutilise donc le résumé de la
/// carte, et ce qui reste propre à l'onglet tient en une ligne, ici, où ça se
/// teste : une vue ne se teste pas.
struct IndexDetailsActivity: Equatable {

    /// Le résumé de la carte, pour la seule chose que l'état ne dit pas.
    let summary: IndexCardSummary

    /// Le bouton à présenter : celui de la carte quand elle en a un — donc
    /// « Stop » pendant un arrêt —, et sinon celui de l'état. Le second terme
    /// n'est pas un détail : la carte écarte « Lire les pages scannées… »
    /// (elle ouvre une feuille de budget), cet onglet le porte.
    let action: IndexAction?

    /// L'arrêt demandé, pas encore abouti : le bouton reste là, désarmé, avec
    /// un tourniquet à côté de la phrase.
    var isStopping: Bool { summary.isStopping }

    init(status: IndexStatus, disk: DiskSpaceNotice, indexing: IndexingState) {
        summary = IndexCardSummary(
            status: status, disk: disk,
            stopping: indexing.running && indexing.cancelled)
        action = summary.action ?? status.primaryAction
    }
}

struct IndexSettingsTab: View {
    @EnvironmentObject private var app: AppModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                activity
                Divider()
                holdings
                if let scans = app.scannedPagesWithoutText {
                    Divider()
                    scannedPages(scans)
                }
                Spacer(minLength: 0)
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        // À l'affichage, on relit TOUT ce que l'onglet montre : la fenêtre a pu
        // rester fermée des heures, et la sonde de statut ne relit ni les
        // comptes ni la santé à chaque battement.
        //
        // `start()` d'abord : des réglages ouverts au lancement peuvent
        // paraître avant que l'index soit ouvert, et `start()` attend
        // l'ouverture en cours au lieu d'en rejouer une (BU-02).
        .task {
            await app.start()
            guard app.isReady else { return }
            await app.refreshStats()
            countsRefresh.noteRead(at: Date())
            await app.refreshAgentActivity()
            await app.refreshHealth()
        }
        // PENDANT UNE MISE À JOUR, LES COMPTES SUIVENT (lot MN2). Au rythme de
        // la sonde du modèle, qui republie l'état de l'index, et selon
        // `IndexCountsRefresh` : une relecture toutes les dix secondes au plus,
        // et une à la fin. Onglet quitté, la vue n'existe plus : rien ne relit.
        .onChange(of: app.indexStatus) { status in
            guard countsRefresh.shouldRead(working: status.isWorking, now: Date())
            else { return }
            Task { await app.refreshStats() }
        }
    }

    @State private var countsRefresh = IndexCountsRefresh()

    private var status: IndexStatus { app.indexStatus }

    private var activityDecision: IndexDetailsActivity {
        IndexDetailsActivity(
            status: status,
            disk: DiskSpaceNotice.decide(freeBytes: app.diskFreeBytes,
                                         indexBytes: app.indexBytes),
            indexing: app.indexing)
    }

    // MARK: - Ce que fait Fouine

    private var activity: some View {
        let decision = activityDecision

        return VStack(alignment: .leading, spacing: 8) {
            Text("What Fouine is doing").font(.headline)

            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: status.symbol)
                    .foregroundStyle(status.tint.color)
                    .accessibilityHidden(true)      // la phrase le dit déjà
                sentence(Text(verbatim: IndexStatusText.headline(status))
                    .font(.body.weight(.medium)))
            }
            .accessibilityIdentifier("indexDetails.status")

            // La ligne COMPLÈTE, nom du document compris : la carte l'a laissée
            // ici, c'est ici qu'on vient la lire.
            if let detail = IndexStatusText.detail(status) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    // Le tourniquet de l'arrêt, comme dans la carte (ST1,
                    // PI-07) : la barre continue de dire ce qui se fait, c'est
                    // ici qu'il faut dire que le clic a été pris et qu'on attend.
                    if decision.isStopping {
                        ProgressView()
                            .controlSize(.small)
                            .accessibilityHidden(true)  // la phrase le dit déjà
                    }
                    sentence(Text(verbatim: detail)
                        .foregroundStyle(.secondary))
                }
            }

            // La barre n'existe plus qu'ici (IX3) : on vient la voir, elle ne
            // bouge plus à côté des résultats.
            if let bar = IndexCardSummary.bar(for: status) {
                VStack(alignment: .leading, spacing: 4) {
                    // Le titre de l'état en libellé parlé (PI-13) : la barre
                    // déterminée a sa ligne « 312 / 1 200 pages » juste dessous,
                    // l'indéterminée n'avait rien.
                    IndexProgressBar(bar: bar,
                                     indeterminateLabel: IndexStatusText.headline(status))
                    if case .working(_, let progress?, _, _) = status, progress.isDeterminate {
                        Text(verbatim: IndexStatusText.progressLine(progress))
                            .font(.callout.monospacedDigit())
                            .foregroundStyle(.secondary)
                            // « 1 203 / 4 000 » groupé à l'espace fine se
                            // prononce « un, deux cent trois » : VoiceOver lit
                            // des nombres nus.
                            .accessibilityLabel(Text(verbatim: AccessibilityText.progressLine(progress)))
                    }
                }
            }

            if decision.action != nil || status.secondaryAction != nil {
                actions(decision)
            }
        }
    }

    /// Le geste de l'état en bouton, le second en lien — « Lire les pages
    /// scannées… » compris, que la carte ne porte plus. L'un SOUS l'autre :
    /// côte à côte, deux libellés français ne tiennent pas (BU-04).
    private func actions(_ decision: IndexDetailsActivity) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if let action = decision.action {
                Button(IndexStatusText.label(action)) { perform(action) }
                    .buttonStyle(.borderedProminent)
                    // Un « Stop » déjà cliqué ne se reclique pas (ST1, PI-07).
                    .disabled(decision.isStopping)
                    .accessibilityIdentifier("indexDetails.action")
            }
            if let action = status.secondaryAction {
                Button(IndexStatusText.label(action)) { perform(action) }
                    .buttonStyle(.link)
                    .foregroundStyle(.tint)
                    .accessibilityIdentifier("indexDetails.secondary")
            }
        }
        .padding(.top, 2)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// Un geste qui s'accroche à la fenêtre principale la ramène d'abord :
    /// sans elle, « Lire les pages scannées… » n'ouvrirait aucune feuille.
    private func perform(_ action: IndexAction) {
        if action.needsMainWindow { MainWindow.show(openWindow) }
        app.performIndexAction(action)
    }

    // MARK: - Ce que contient l'index

    private var holdings: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("What the index holds").font(.headline)

            countsRow

            if unreadableCount > 0 {
                VStack(alignment: .leading, spacing: 3) {
                    Button {
                        openWindow(id: "unreadable")
                    } label: {
                        // « 23 non lus » se lisait comme vingt-trois messages
                        // en attente (AP-18) : on nomme la chose.
                        Text("\(unreadableCount) unreadable documents")
                    }
                    .buttonStyle(.link)
                    .foregroundStyle(.tint)
                    .help("Shows the documents Fouine found in your folders but could not read.")
                    .accessibilityIdentifier("indexDetails.unreadable")
                    // Ce que c'est, dans les mots de l'en-tête de la fenêtre
                    // qu'il ouvre : deux phrases pour le même échec se liraient
                    // comme deux échecs.
                    sentence(Text("These files are in your folders, but Fouine could not read them. Your files are untouched.")
                        .font(.caption)
                        .foregroundStyle(.secondary))
                }
            }

            // « Depuis votre dernière visite » (UX-06), sans croix : on ouvre
            // cet onglet pour lire, la nouvelle n'y gêne rien.
            if let added = app.sinceLastVisitPages {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: "sparkles")
                        .foregroundStyle(Color.accentColor)
                        .accessibilityHidden(true)
                    sentence(Text("Since your last visit: \(added) new page(s)"))
                }
                .accessibilityIdentifier("indexDetails.sinceLastVisit")
            }

            // La place disque dès qu'elle se fait rare (MO-03) : ici les deux
            // seuils, la carte ne garde que le second.
            if let disk = DiskSpaceNotice.decide(freeBytes: app.diskFreeBytes,
                                                 indexBytes: app.indexBytes).text {
                sentence(Text(verbatim: disk))
                    .accessibilityIdentifier("indexDetails.diskSpace")
            }
        }
    }

    /// La ligne des comptes, qui est aussi le geste « Tous vos documents »
    /// (PR-06), décidée par `DocumentCountAffordance` avec son rôle
    /// d'accessibilité : un bouton dit « bouton », un texte reste un texte
    /// statique (BU-15) — et dans les deux cas les comptes sont ANNONCÉS.
    @ViewBuilder
    private var countsRow: some View {
        let affordance = DocumentCountAffordance.decide(
            documents: app.stats.isEmpty ? nil : (app.stats["docs_total"] ?? 0),
            pages: app.stats.isEmpty ? nil : (app.stats["pages_indexed"] ?? 0))
        if affordance.isGesture {
            Button {
                openWindow(id: AllDocumentsCommands.windowID)
            } label: {
                Text(verbatim: affordance.label)
            }
            .buttonStyle(.link)
            .foregroundStyle(.tint)
            .help(affordance.help ?? "")
            .accessibilityLabel(affordance.accessibilityLabel)
            .accessibilityValue(countsSpoken)
            .accessibilityHint("Opens the list of every document Fouine has indexed.")
            .accessibilityIdentifier("indexDetails.stats")
        } else {
            Text(verbatim: affordance.label)
                // Deux nombres groupés à l'espace fine insécable : lus tels
                // quels, ils deviennent une suite de nombres sans rapport.
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(countsSpoken)
                .accessibilityAddTraits(.isStaticText)
                .accessibilityIdentifier("indexDetails.stats")
        }
    }

    /// Les documents que Fouine n'a pas pu lire (UX-16) : les deux états
    /// d'échec comptent pour la même chose aux yeux du lecteur — son document
    /// n'est pas dans l'index. Rien quand il n'y en a pas.
    private var unreadableCount: Int {
        (app.stats["docs_failed"] ?? 0) + (app.stats["docs_skipped"] ?? 0)
    }

    private var countsSpoken: String {
        guard !app.stats.isEmpty else {
            return String(localized: "Statistics unavailable")
        }
        return String(localized: "\(AccessibilityText.documents(app.stats["docs_total"] ?? 0)), \(AccessibilityText.indexedPages(app.stats["pages_indexed"] ?? 0))")
    }

    // MARK: - Pages scannées sans texte lisible

    private func scannedPages(_ scans: ScannedPagesWithoutText) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Scanned pages without readable text").font(.headline)
            ForEach(scans.lines, id: \.title) { line in
                VStack(alignment: .leading, spacing: 2) {
                    sentence(Text(verbatim: line.title))
                    sentence(Text(verbatim: line.explanation)
                        .font(.caption)
                        .foregroundStyle(.secondary))
                }
                // Une annonce par population, le compte en nombres nus.
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(Text(verbatim: AccessibilityText.spokenCount(line.title)
                                         + ". " + line.explanation))
                .accessibilityAddTraits(.isStaticText)
            }
            // AUCUN bouton : relire en masse donnerait le même texte. La phrase
            // dit le seul geste qui change quelque chose.
            sentence(Text(verbatim: ScannedPagesWithoutText.closing)
                .font(.caption)
                .foregroundStyle(.secondary))
                .accessibilityIdentifier("indexDetails.scans.closing")
        }
    }

    // MARK: - Mise en page

    /// Une phrase qui passe à la ligne, comme dans les autres onglets.
    private func sentence<V: View>(_ view: V) -> some View {
        view
            .multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}
