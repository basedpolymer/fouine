// CodeSyntax.swift — la coloration du code dans l'aperçu Texte (lot PV2).
// Propriété : A-App.
//
// Un fichier source s'affichait comme de la prose : police de lecture, aucune
// couleur, les commentaires au même gris que le code. Il garde maintenant la
// chasse fixe et les couleurs d'un éditeur — mots-clés, chaînes, commentaires,
// nombres, balises, clés —, et les mots cherchés gardent leur fond coloré
// par-dessus (`TextHighlighter`).
//
// UN LEXIQUE, PAS UN ANALYSEUR. Une passe linéaire sur la page reconnaît ce que
// tout éditeur colore d'abord ; elle ne construit aucun arbre, et une page de
// 4 000 caractères (`ExtractLimits.pageSplitChars`) se colore en une fraction
// de milliseconde. Ce qu'elle ne sait pas trancher reste NON coloré plutôt que
// mal coloré : une apostrophe sans sa jumelle sur la ligne (`it's`, la durée de
// vie `'a` de Rust) n'ouvre pas une chaîne qui avalerait la fin de la ligne.
//
// UNE PAGE N'EST PAS UN FICHIER. La page affichée peut commencer au milieu d'un
// commentaire de bloc ou d'une chaîne sur trois lignes ouverts à la page
// d'avant : leur fin s'y colore alors comme du code. C'est le prix d'un aperçu
// qui ne lit que la base (audit U4), et il est faible.

import AppKit
import SwiftUI

/// Ce que la coloration distingue.
enum SyntaxKind: Hashable, CaseIterable {
    case keyword, string, comment, number, tag, attribute, variable
}

/// Une plage colorée, en indices de la chaîne colorée.
struct SyntaxSpan: Equatable {
    let range: Range<String.Index>
    let kind: SyntaxKind
}

/// Ce qu'il faut savoir d'un langage pour le colorer.
struct CodeLanguage: Hashable {

    struct Delimiters: Hashable {
        let open: String
        let close: String
    }

    /// Les formes de CLÉ qu'un format de données met en tête de ligne.
    enum Keys: Hashable {
        /// `"clé": valeur` — la chaîne suivie d'un deux-points.
        case json
        /// `clé: valeur`, éventuellement après `- `.
        case yaml
        /// `[section]` et `clé = valeur` (ou `clé: valeur` pour `.properties`).
        case ini
        /// `propriété: valeur` dans une accolade, sélecteurs hors accolade.
        case css
    }

    let id: String
    var lineComments: [String] = []
    var blockComments: [Delimiters] = []
    /// Délimiteurs de chaîne sur une ligne.
    var quotes: Set<Character> = ["\"", "'"]
    /// Délimiteurs de chaîne qui peuvent traverser les lignes (`` ` `` en
    /// JavaScript et en Go).
    var multilineQuotes: Set<Character> = []
    /// `'` ne délimite qu'un CARACTÈRE (C, Rust, Java…) : `'a'`, `'\n'`.
    var characterQuote = false
    /// `"""…"""` et `'''…'''`.
    var tripleQuotes = false
    /// La barre oblique inverse échappe le délimiteur.
    var backslashEscapes = true
    var keywords: Set<String> = []
    /// Les mots-clés se comparent en minuscules (SQL, Visual Basic, batch).
    var caseInsensitive = false
    /// `#include`, `#if` : un mot-clé en tête de ligne.
    var directives = false
    /// `@Override`, `@objc`, décorateurs ; `@media` en CSS.
    var annotations = false
    /// `#[derive(…)]` (Rust).
    var hashAttributes = false
    /// `$x`, `${x}` (shells, PHP, Perl).
    var dollarVariables = false
    /// `%x%` (batch).
    var percentVariables = false
    /// Balises, attributs et commentaires `<!-- -->` (Vue, Svelte).
    var markup = false
    /// Commandes `\x`, commentaires `%`, environnements `\begin{x}`.
    var latex = false
    var keys: Keys?
    /// Caractères admis DANS un mot, en plus des lettres, chiffres et `_`.
    var wordExtras: Set<Character> = []
}

extension CodeLanguage {

    /// Le langage d'un fichier par son extension, ou `nil` pour ce qui n'est
    /// pas du code (`txt`, `md`, `csv`, `log`…).
    ///
    /// `html`, `htm`, `xml`, `svg` n'y sont pas : leur aperçu Texte montre le
    /// texte que leur extracteur a tiré des balises, pas la source.
    static func forExtension(_ ext: String) -> CodeLanguage? {
        switch ext.lowercased() {
        case "swift": return swift
        case "c", "h": return cFamily("c")
        case "cc", "cpp", "cxx", "hh", "hpp": return cFamily("cpp")
        case "m", "mm": return cFamily("objc")
        case "js", "mjs", "cjs", "jsx": return javaScript("js")
        case "ts", "tsx": return javaScript("ts")
        case "java", "kt", "kts", "scala", "groovy", "gradle": return jvm
        case "cs": return cSharp
        case "go": return go
        case "rs": return rust
        case "py", "pyi": return python
        case "rb": return ruby
        case "php": return php
        case "pl", "pm": return perl
        case "lua": return lua
        case "r": return r
        case "fs": return fSharp
        case "vb": return visualBasic
        case "sql": return sql
        case "graphql": return graphQL
        case "proto": return proto
        case "sh", "bash", "zsh", "fish": return shell
        case "ps1": return powerShell
        case "bat", "cmd": return batch
        case "dockerfile": return dockerfile
        case "cmake": return cmake
        case "css": return css(lineComments: [])
        case "scss", "sass", "less": return css(lineComments: ["//"])
        case "json": return json
        case "yaml", "yml": return yaml
        case "toml": return toml
        case "ini", "cfg", "conf": return ini
        case "properties": return properties
        case "vue", "svelte": return markupLanguage
        case "tex": return latexLanguage
        default: return nil
        }
    }

    private static let cComments: [Delimiters] = [Delimiters(open: "/*", close: "*/")]

    private static func words(_ list: String) -> Set<String> {
        Set(list.split(whereSeparator: { $0 == " " || $0 == "\n" }).map(String.init))
    }

    static let swift = CodeLanguage(
        id: "swift", lineComments: ["//"], blockComments: cComments,
        quotes: ["\""], tripleQuotes: true,
        keywords: words("""
        associatedtype class deinit enum extension fileprivate func import init inout \
        internal let open operator private precedencegroup protocol public rethrows \
        static struct subscript typealias var break case catch continue default defer \
        do else fallthrough for guard if in repeat return throw switch where while as \
        false is nil self Self super throws true try await async actor some any lazy \
        weak unowned mutating nonmutating override final required convenience dynamic \
        indirect optional get set willSet didSet consuming borrowing macro
        """),
        directives: true, annotations: true)

    static func cFamily(_ id: String) -> CodeLanguage {
        CodeLanguage(
            id: id, lineComments: ["//"], blockComments: cComments,
            characterQuote: true,
            keywords: words("""
            auto break case char const continue default do double else enum extern \
            float for goto if inline int long register restrict return short signed \
            sizeof static struct switch typedef union unsigned void volatile while \
            bool true false NULL nullptr alignas alignof asm catch class constexpr \
            const_cast decltype delete dynamic_cast explicit export friend mutable \
            namespace new noexcept operator private protected public \
            reinterpret_cast static_assert static_cast template this thread_local \
            throw try typeid typename using virtual override final concept requires \
            self super id nil YES NO instancetype BOOL
            """),
            directives: true, annotations: id == "objc")
    }

    static func javaScript(_ id: String) -> CodeLanguage {
        var list = """
        break case catch class const continue debugger default delete do else export \
        extends finally for function if import in instanceof let new return super \
        switch this throw try typeof var void while with yield async await of static \
        get set null undefined true false NaN Infinity from as
        """
        if id == "ts" {
            list += """
             interface type enum implements private protected public readonly abstract \
            declare namespace module keyof infer is any unknown never string number \
            boolean symbol bigint object satisfies override
            """
        }
        return CodeLanguage(
            id: id, lineComments: ["//"], blockComments: cComments,
            multilineQuotes: ["`"], keywords: words(list), annotations: true,
            wordExtras: ["$"])
    }

    static let jvm = CodeLanguage(
        id: "jvm", lineComments: ["//"], blockComments: cComments,
        characterQuote: true, tripleQuotes: true,
        keywords: words("""
        abstract assert boolean break byte case catch char class const continue \
        default do double else enum extends final finally float for goto if \
        implements import instanceof int interface long native new package private \
        protected public return short static strictfp super switch synchronized this \
        throw throws transient try void volatile while var record sealed permits \
        yield true false null fun val when is in object companion data inline \
        internal lateinit open override suspend typealias by init def trait with \
        match lazy implicit type given using then as
        """),
        annotations: true)

    static let cSharp = CodeLanguage(
        id: "cs", lineComments: ["//"], blockComments: cComments,
        characterQuote: true,
        keywords: words("""
        abstract as base bool break byte case catch char checked class const continue \
        decimal default delegate do double else enum event explicit extern false \
        finally fixed float for foreach goto if implicit in int interface internal is \
        lock long namespace new null object operator out override params private \
        protected public readonly ref return sbyte sealed short sizeof stackalloc \
        static string struct switch this throw true try typeof uint ulong unchecked \
        unsafe ushort using virtual void volatile while var async await dynamic get \
        set value yield record init where nameof when
        """),
        directives: true)

    static let go = CodeLanguage(
        id: "go", lineComments: ["//"], blockComments: cComments,
        quotes: ["\""], multilineQuotes: ["`"], characterQuote: true,
        keywords: words("""
        break case chan const continue default defer else fallthrough for func go \
        goto if import interface map package range return select struct switch type \
        var true false nil iota
        """))

    static let rust = CodeLanguage(
        id: "rust", lineComments: ["//"], blockComments: cComments,
        characterQuote: true,
        keywords: words("""
        as async await break const continue crate dyn else enum extern false fn for \
        if impl in let loop match mod move mut pub ref return self Self static struct \
        super trait true type unsafe use where while union macro_rules
        """),
        hashAttributes: true)

    static let python = CodeLanguage(
        id: "python", lineComments: ["#"], tripleQuotes: true,
        keywords: words("""
        False None True and as assert async await break class continue def del elif \
        else except finally for from global if import in is lambda nonlocal not or \
        pass raise return try while with yield match case self
        """),
        annotations: true)

    static let ruby = CodeLanguage(
        id: "ruby", lineComments: ["#"],
        keywords: words("""
        BEGIN END alias and begin break case class def defined? do else elsif end \
        ensure false for if in module next nil not or redo rescue retry return self \
        super then true undef unless until when while yield require attr_accessor \
        attr_reader attr_writer private protected public
        """),
        annotations: true, wordExtras: ["?", "!"])

    static let php = CodeLanguage(
        id: "php", lineComments: ["//", "#"], blockComments: cComments,
        keywords: words("""
        abstract and array as break callable case catch class clone const continue \
        declare default do echo else elseif empty extends final finally fn for \
        foreach function global goto if implements include include_once instanceof \
        insteadof interface isset list match namespace new or print private \
        protected public readonly require require_once return static switch throw \
        trait try unset use var while xor yield true false null self parent
        """),
        caseInsensitive: true, dollarVariables: true)

    static let perl = CodeLanguage(
        id: "perl", lineComments: ["#"],
        keywords: words("""
        my our local sub if elsif else unless while until for foreach do last next \
        redo return use require package no and or not eq ne lt gt le ge cmp qw print \
        undef
        """),
        dollarVariables: true)

    static let lua = CodeLanguage(
        id: "lua", lineComments: ["--"],
        blockComments: [Delimiters(open: "--[[", close: "]]")],
        keywords: words("""
        and break do else elseif end false for function goto if in local nil not or \
        repeat return then true until while
        """))

    static let r = CodeLanguage(
        id: "r", lineComments: ["#"],
        keywords: words("""
        if else repeat while function for in next break TRUE FALSE NULL Inf NaN NA \
        library return
        """))

    static let fSharp = CodeLanguage(
        id: "fsharp", lineComments: ["//"],
        blockComments: [Delimiters(open: "(*", close: "*)")],
        quotes: ["\""], tripleQuotes: true,
        keywords: words("""
        let mutable if then else elif match with function fun type module open rec \
        and or not in do done for to downto while yield return use member override \
        abstract default interface inherit new null true false private public \
        internal namespace of when as begin end async
        """))

    static let visualBasic = CodeLanguage(
        id: "vb", lineComments: ["'"], quotes: ["\""], backslashEscapes: false,
        keywords: words("""
        dim as if then else elseif end sub function return for each next while wend \
        do loop until select case class module public private protected friend \
        shared new nothing true false and or not is imports namespace property get \
        set let const byval byref optional call with me mybase handles event \
        raiseevent try catch finally throw of integer string boolean double long \
        object rem
        """),
        caseInsensitive: true)

    static let sql = CodeLanguage(
        id: "sql", lineComments: ["--"], blockComments: cComments,
        keywords: words("""
        select from where and or not insert into values update set delete create \
        table drop alter add column index view join inner left right outer full on as \
        group by order having limit offset union all distinct case when then else end \
        is null like in between exists primary key foreign references default unique \
        check constraint begin commit rollback transaction with returning asc desc \
        count sum avg min max cast if replace trigger procedure function returns \
        declare database schema grant revoke true false integer int text varchar char \
        real float double boolean date timestamp
        """),
        caseInsensitive: true)

    static let graphQL = CodeLanguage(
        id: "graphql", lineComments: ["#"], quotes: ["\""], tripleQuotes: true,
        keywords: words("""
        query mutation subscription fragment on type interface union enum input \
        scalar schema extend directive implements true false null repeatable
        """),
        annotations: true, dollarVariables: true)

    static let proto = CodeLanguage(
        id: "proto", lineComments: ["//"], blockComments: cComments,
        keywords: words("""
        syntax package import option message enum service rpc returns repeated \
        optional required oneof map reserved extensions extend stream true false \
        double float int32 int64 uint32 uint64 sint32 sint64 fixed32 fixed64 \
        sfixed32 sfixed64 bool string bytes
        """))

    static let shell = CodeLanguage(
        id: "shell", lineComments: ["#"],
        keywords: words("""
        if then else elif fi case esac for select while until do done in function \
        time return exit break continue local export readonly declare unset shift \
        source alias set eval exec trap echo printf read cd test true false end not \
        and or begin switch
        """),
        dollarVariables: true)

    static let powerShell = CodeLanguage(
        id: "powershell", lineComments: ["#"],
        blockComments: [Delimiters(open: "<#", close: "#>")], backslashEscapes: false,
        keywords: words("""
        begin break catch class continue data define do dynamicparam else elseif end \
        exit filter finally for foreach from function if in param process return \
        switch throw trap try until using var while workflow true false null
        """),
        caseInsensitive: true, dollarVariables: true, wordExtras: ["-"])

    static let batch = CodeLanguage(
        id: "batch", lineComments: ["::"], quotes: ["\""], backslashEscapes: false,
        keywords: words("""
        echo set if else for in do goto call exit not exist defined errorlevel \
        setlocal endlocal pause shift start cd rem
        """),
        caseInsensitive: true, percentVariables: true)

    static let dockerfile = CodeLanguage(
        id: "dockerfile", lineComments: ["#"],
        keywords: words("""
        from run cmd label maintainer expose env add copy entrypoint volume user \
        workdir arg onbuild stopsignal healthcheck shell as
        """),
        caseInsensitive: true, dollarVariables: true)

    static let cmake = CodeLanguage(
        id: "cmake", lineComments: ["#"], quotes: ["\""],
        keywords: words("""
        if elseif else endif foreach endforeach while endwhile function endfunction \
        macro endmacro set unset option project add_executable add_library \
        target_link_libraries target_include_directories include find_package \
        message return cmake_minimum_required install add_subdirectory list string
        """),
        caseInsensitive: true, dollarVariables: true)

    static func css(lineComments: [String]) -> CodeLanguage {
        CodeLanguage(
            id: lineComments.isEmpty ? "css" : "scss", lineComments: lineComments,
            blockComments: cComments,
            keywords: words("important inherit initial unset none auto"),
            annotations: true, dollarVariables: !lineComments.isEmpty,
            keys: .css, wordExtras: ["-"])
    }

    static let json = CodeLanguage(
        id: "json", lineComments: ["//"], blockComments: cComments, quotes: ["\""],
        keywords: words("true false null"), keys: .json)

    static let yaml = CodeLanguage(
        id: "yaml", lineComments: ["#"],
        keywords: words("true false null yes no on off True False Null"),
        keys: .yaml)

    static let toml = CodeLanguage(
        id: "toml", lineComments: ["#"], tripleQuotes: true,
        keywords: words("true false"), keys: .ini, wordExtras: ["-"])

    static let ini = CodeLanguage(
        id: "ini", lineComments: ["#", ";"],
        keywords: words("true false yes no on off"),
        caseInsensitive: true, keys: .ini, wordExtras: ["-", "."])

    static let properties = CodeLanguage(
        id: "properties", lineComments: ["#", "!"], quotes: [],
        keys: .ini, wordExtras: ["-", "."])

    static let markupLanguage = CodeLanguage(id: "markup", markup: true)

    static let latexLanguage = CodeLanguage(
        id: "latex", quotes: [], backslashEscapes: false, latex: true)
}

// MARK: - La passe

enum CodeSyntax {

    /// Les plages colorées de `text`, triées et disjointes.
    static func spans(in text: String, language: CodeLanguage) -> [SyntaxSpan] {
        var scanner = Scanner(text: text, language: language)
        scanner.run()
        let bounds = scanner.bounds
        return scanner.found.map {
            SyntaxSpan(range: bounds[$0.start]..<bounds[$0.end], kind: $0.kind)
        }
    }

    // MARK: Couleurs

    /// Les teintes d'un éditeur, en clair et en sombre — celles de Xcode à peu
    /// de chose près. Elles colorent le TEXTE ; le fond reste aux mots cherchés.
    static func nsColor(_ kind: SyntaxKind) -> NSColor {
        switch kind {
        case .keyword:   return dynamic(light: 0x9B2393, dark: 0xFF7AB2)
        case .string:    return dynamic(light: 0xC41A16, dark: 0xFF8170)
        case .comment:   return dynamic(light: 0x5D6C79, dark: 0x7F8C98)
        case .number:    return dynamic(light: 0x1C00CF, dark: 0xD9C97C)
        case .tag:       return dynamic(light: 0x0B4F79, dark: 0x6BDFFF)
        case .attribute: return dynamic(light: 0x326D74, dark: 0x67B7A4)
        case .variable:  return dynamic(light: 0x643820, dark: 0xFFA14F)
        }
    }

    static func color(_ kind: SyntaxKind) -> Color { Color(nsColor: nsColor(kind)) }

    private static func dynamic(light: UInt32, dark: UInt32) -> NSColor {
        NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            let rgb = isDark ? dark : light
            return NSColor(srgbRed: CGFloat((rgb >> 16) & 0xFF) / 255,
                           green: CGFloat((rgb >> 8) & 0xFF) / 255,
                           blue: CGFloat(rgb & 0xFF) / 255, alpha: 1)
        }
    }

    // MARK: Lecteur

    private struct Found {
        let start: Int
        let end: Int
        let kind: SyntaxKind
    }

    private struct Scanner {
        let chars: [Character]
        let bounds: [String.Index]
        let language: CodeLanguage
        var found: [Found] = []
        private var i = 0
        private var atLineStart = true
        private var braceDepth = 0

        init(text: String, language: CodeLanguage) {
            chars = Array(text)
            var bounds = Array(text.indices)
            bounds.append(text.endIndex)
            self.bounds = bounds
            self.language = language
        }

        var n: Int { chars.count }

        mutating func run() {
            while i < n {
                let c = chars[i]
                if c == "\n" { atLineStart = true; i += 1; continue }
                if c.isWhitespace { i += 1; continue }
                let lineStart = atLineStart
                atLineStart = false
                if step(c, lineStart: lineStart) { continue }
                i += 1
            }
        }

        private mutating func add(_ start: Int, _ end: Int, _ kind: SyntaxKind) {
            guard end > start else { return }
            found.append(Found(start: start, end: end, kind: kind))
        }

        /// Un jeton reconnu à `i` : il est noté, `i` passe après lui, et la
        /// réponse est vraie. Faux = rien de reconnu, le caractère est sauté.
        private mutating func step(_ c: Character, lineStart: Bool) -> Bool {
            if language.markup { return markup(c) }
            if language.latex { return latex(c) }

            for pair in language.blockComments where matches(pair.open, at: i) {
                let end = find(pair.close, from: i + pair.open.count)
                    .map { $0 + pair.close.count } ?? n
                add(i, end, .comment)
                i = end
                return true
            }
            for marker in language.lineComments where matches(marker, at: i)
                && commentMayStart(marker, lineStart: lineStart) {
                let end = lineEnd(from: i)
                add(i, end, .comment)
                i = end
                return true
            }
            if language.caseInsensitive, language.id == "batch", lineStart,
               matchesWord("rem", at: i) {
                let end = lineEnd(from: i)
                add(i, end, .comment)
                i = end
                return true
            }
            if lineStart, let keys = language.keys, lineKey(keys) { return true }
            if language.quotes.contains(c) || language.multilineQuotes.contains(c) {
                return string(c)
            }
            if c.isASCII, c.isNumber, i == 0 || !isWord(chars[i - 1]) {
                let end = numberEnd(from: i)
                add(i, end, .number)
                i = end
                return true
            }
            if c == "#" {
                if language.directives, lineStart, i + 1 < n, chars[i + 1].isLetter {
                    let end = wordEnd(from: i + 1)
                    add(i, end, .keyword)
                    i = end
                    return true
                }
                if language.hashAttributes, i + 1 < n, chars[i + 1] == "[" || chars[i + 1] == "!" {
                    let end = find("]", from: i, sameLine: true).map { $0 + 1 } ?? lineEnd(from: i)
                    add(i, end, .attribute)
                    i = end
                    return true
                }
                if language.keys == .css {
                    let end = wordEnd(from: i + 1)
                    add(i, end, braceDepth > 0 ? .number : .tag)
                    i = end
                    return true
                }
            }
            if c == "@", language.annotations, i + 1 < n, isWordStart(chars[i + 1]) {
                let end = wordEnd(from: i + 1)
                add(i, end, language.keys == .css ? .keyword : .attribute)
                i = end
                return true
            }
            if c == "$", language.dollarVariables, i + 1 < n {
                if chars[i + 1] == "{" {
                    let end = find("}", from: i, sameLine: true).map { $0 + 1 } ?? i + 2
                    add(i, end, .variable)
                    i = end
                    return true
                }
                if isWordStart(chars[i + 1]) || chars[i + 1].isNumber
                    || "@#?*!".contains(chars[i + 1]) {
                    let end = isWordStart(chars[i + 1]) ? wordEnd(from: i + 1) : i + 2
                    add(i, end, .variable)
                    i = end
                    return true
                }
            }
            if c == "%", language.percentVariables,
               let close = find("%", from: i + 1, sameLine: true), close > i + 1 {
                add(i, close + 1, .variable)
                i = close + 1
                return true
            }
            if language.keys == .css {
                if c == "{" { braceDepth += 1 }
                if c == "}" { braceDepth = max(0, braceDepth - 1) }
            }
            if isWordStart(c) {
                let end = wordEnd(from: i)
                word(from: i, to: end)
                i = end
                return true
            }
            return false
        }

        // MARK: Mots

        private func isWordStart(_ c: Character) -> Bool {
            c.isLetter || c == "_" || (c == "$" && language.wordExtras.contains("$"))
        }

        private func isWord(_ c: Character) -> Bool {
            c.isLetter || c.isNumber || c == "_" || language.wordExtras.contains(c)
        }

        private func wordEnd(from start: Int) -> Int {
            var end = start
            while end < n, isWord(chars[end]) { end += 1 }
            return end
        }

        private mutating func word(from start: Int, to end: Int) {
            let text = String(chars[start..<end])
            let key = language.caseInsensitive ? text.lowercased() : text
            if language.keys == .css {
                if braceDepth == 0 {
                    add(start, end, .tag)
                } else if nextNonBlank(from: end) == ":" {
                    add(start, end, .attribute)
                } else if language.keywords.contains(key) {
                    add(start, end, .keyword)
                }
                return
            }
            if language.keywords.contains(key) { add(start, end, .keyword) }
        }

        // MARK: Nombres

        private func numberEnd(from start: Int) -> Int {
            var end = start
            while end < n {
                let c = chars[end]
                if c.isASCII, c.isLetter || c.isNumber || c == "_" {
                    end += 1
                } else if c == ".", end + 1 < n, chars[end + 1].isASCII,
                          chars[end + 1].isNumber {
                    end += 1
                } else if (c == "+" || c == "-"), end > start,
                          chars[end - 1] == "e" || chars[end - 1] == "E",
                          end + 1 < n, chars[end + 1].isNumber {
                    end += 1
                } else {
                    break
                }
            }
            return end
        }

        // MARK: Chaînes

        private mutating func string(_ quote: Character) -> Bool {
            if language.tripleQuotes, i + 2 < n, chars[i + 1] == quote, chars[i + 2] == quote {
                let close = String(repeating: String(quote), count: 3)
                let end = find(close, from: i + 3).map { $0 + 3 } ?? n
                add(i, end, .string)
                i = end
                return true
            }
            let multiline = language.multilineQuotes.contains(quote)
            var j = i + 1
            while j < n {
                let c = chars[j]
                if c == "\\", language.backslashEscapes { j += 2; continue }
                if c == quote { break }
                if c == "\n", !multiline { return false }
                j += 1
            }
            guard j < n || multiline else { return false }
            let end = min(j + 1, n)
            // Un caractère, pas une chaîne : `'a'`, `'\n'`, `'\u{1F}'` — et la
            // durée de vie `'a` de Rust, sans jumelle proche, n'en est pas un.
            if quote == "'", language.characterQuote {
                let content = chars[(i + 1)..<max(i + 1, j)]
                guard content.count == 1 || (content.first == "\\" && content.count <= 10)
                else { return false }
            }
            var kind = SyntaxKind.string
            if language.keys == .json, nextNonBlank(from: end) == ":" { kind = .attribute }
            add(i, end, kind)
            i = end
            return true
        }

        // MARK: Clés en tête de ligne

        private mutating func lineKey(_ keys: CodeLanguage.Keys) -> Bool {
            switch keys {
            case .json, .css:
                return false
            case .yaml:
                var start = i
                if chars[start] == "-", start + 1 < n, chars[start + 1] == " " {
                    start += 2
                    while start < n, chars[start] == " " { start += 1 }
                }
                guard start < n, chars[start] != "#", chars[start] != "\"",
                      chars[start] != "'" else { return false }
                var j = start
                while j < n, chars[j] != ":", chars[j] != "\n", chars[j] != "#" { j += 1 }
                guard j < n, chars[j] == ":", j > start,
                      j + 1 == n || chars[j + 1].isWhitespace else { return false }
                add(start, j, .attribute)
                i = j
                return true
            case .ini:
                if chars[i] == "[" {
                    let end = find("]", from: i, sameLine: true).map { $0 + 1 } ?? lineEnd(from: i)
                    var close = end
                    if close < n, chars[close] == "]" { close += 1 }
                    add(i, close, .tag)
                    i = close
                    return true
                }
                guard !language.lineComments.contains(where: { matches($0, at: i) })
                else { return false }
                var j = i
                while j < n, chars[j] != "=", chars[j] != ":", chars[j] != "\n" { j += 1 }
                guard j < n, chars[j] == "=" || (chars[j] == ":" && language.id == "properties")
                else { return false }
                var keyEnd = j
                while keyEnd > i, chars[keyEnd - 1] == " " || chars[keyEnd - 1] == "\t" {
                    keyEnd -= 1
                }
                // Une ligne qui COMMENCE par `=` n'a pas de clé : rendre vrai
                // sans avancer ferait tourner la passe sur place.
                guard keyEnd > i else { return false }
                add(i, keyEnd, .attribute)
                i = j
                return true
            }
        }

        // MARK: Balises (Vue, Svelte)

        private mutating func markup(_ c: Character) -> Bool {
            if matches("<!--", at: i) {
                let end = find("-->", from: i + 4).map { $0 + 3 } ?? n
                add(i, end, .comment)
                i = end
                return true
            }
            guard c == "<", i + 1 < n,
                  chars[i + 1].isLetter || chars[i + 1] == "/" else { return false }
            var j = i + 1
            if chars[j] == "/" { j += 1 }
            let nameEnd = { () -> Int in
                var e = j
                while e < n, chars[e].isLetter || chars[e].isNumber || "-:.".contains(chars[e]) {
                    e += 1
                }
                return e
            }()
            add(i, nameEnd, .tag)
            j = nameEnd
            while j < n, chars[j] != ">" {
                let d = chars[j]
                if d == "\"" || d == "'" {
                    let close = find(String(d), from: j + 1).map { $0 + 1 } ?? n
                    add(j, close, .string)
                    j = close
                } else if d.isLetter || d == ":" || d == "@" || d == "-" {
                    var e = j
                    while e < n, !(chars[e].isWhitespace || "=>/".contains(chars[e])) { e += 1 }
                    add(j, e, .attribute)
                    j = e
                } else {
                    j += 1
                }
            }
            let end = min(j + 1, n)
            add(max(j, i), end, .tag)
            i = end
            return true
        }

        // MARK: LaTeX

        private mutating func latex(_ c: Character) -> Bool {
            if c == "%" {
                let end = lineEnd(from: i)
                add(i, end, .comment)
                i = end
                return true
            }
            guard c == "\\", i + 1 < n else { return false }
            guard chars[i + 1].isLetter else {
                // `\%`, `\\`, `\{` : un caractère échappé, rien à colorer.
                i += 2
                return true
            }
            var end = i + 1
            while end < n, chars[end].isLetter { end += 1 }
            let command = String(chars[(i + 1)..<end])
            add(i, end, .keyword)
            i = end
            // `\begin{itemize}` : le nom de l'environnement, comme une balise.
            if command == "begin" || command == "end", i < n, chars[i] == "{",
               let close = find("}", from: i, sameLine: true) {
                add(i + 1, close, .tag)
                i = close + 1
            }
            return true
        }

        // MARK: Outils

        private func matches(_ marker: String, at index: Int) -> Bool {
            var k = index
            for m in marker {
                guard k < n, chars[k] == m else { return false }
                k += 1
            }
            return true
        }

        private func matchesWord(_ word: String, at index: Int) -> Bool {
            let end = index + word.count
            guard end <= n,
                  String(chars[index..<end]).lowercased() == word else { return false }
            return end == n || !isWord(chars[end])
        }

        /// `#` ne commente qu'après un blanc : `$#` en shell, `a#b` dans une
        /// adresse ne sont pas des commentaires. `;` et `!` (fichiers de
        /// réglages) seulement en tête de ligne.
        private func commentMayStart(_ marker: String, lineStart: Bool) -> Bool {
            switch marker {
            case "#": return i == 0 || chars[i - 1].isWhitespace
            case ";", "!", "::": return lineStart
            default: return true
            }
        }

        private func lineEnd(from index: Int) -> Int {
            var end = index
            while end < n, chars[end] != "\n" { end += 1 }
            return end
        }

        /// Le début de `marker` à partir de `from`, ou `nil`.
        private func find(_ marker: String, from: Int, sameLine: Bool = false) -> Int? {
            var k = from
            while k < n {
                if sameLine, chars[k] == "\n" { return nil }
                if matches(marker, at: k) { return k }
                k += 1
            }
            return nil
        }

        private func nextNonBlank(from index: Int) -> Character? {
            var k = index
            while k < n, chars[k] == " " || chars[k] == "\t" { k += 1 }
            return k < n ? chars[k] : nil
        }
    }
}
