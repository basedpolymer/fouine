//! Le catalogue : quatre outils, dans l'ordre du parcours qu'un agent doit faire (chercher,
//! lire, lister, l'état seulement quand une recherche surprend). Un modèle appelle volontiers
//! le premier de la liste.
//!
//! La description est la seule documentation que le modèle lit, à chaque session : la syntaxe,
//! la lecture et la citation, une phrase chacune. Pas de `$schema` dans les schémas d'ENTRÉE,
//! que le modèle relit sans rien en apprendre ; les schémas de sortie le gardent pour les
//! programmes qui valident. Un champ absent de la sortie vaut sa valeur ordinaire.
use serde_json::{Value, json};

pub const SEARCH: &str = "fouine_search";
pub const READ_PAGE: &str = "fouine_read_page";
pub const LIST_DOCUMENTS: &str = "fouine_list_documents";
pub const STATUS: &str = "fouine_status";
pub const NAMES: [&str; 4] = [SEARCH, READ_PAGE, LIST_DOCUMENTS, STATUS];

/// Ce qu'un client met dans chaque session, outils chargés ou non.
pub const INSTRUCTIONS: &str = "Fouine is a local full-text index of the user's own documents (PDFs, scans read by OCR, slides, \
    recordings, notes). Start with fouine_search; fouine_status only when results look incomplete. Read-only: it returns the \
    text Fouine extracted, never the files, and Fouine itself sends nothing over the network.";

pub const SEARCH_MAX_LIMIT: i64 = 50;
pub const SEARCH_LIMIT: i64 = 10;
pub const READ_MIN_CHARS: i64 = 200;
pub const READ_MAX_CHARS: i64 = 40_000;
pub const READ_CHARS: i64 = 8_000;
pub const LIST_MAX_LIMIT: i64 = 200;
pub const LIST_LIMIT: i64 = 20;

/// Les quatre disent qu'ils ne peuvent rien casser : un client qui ne le lit pas demande une
/// confirmation à chaque appel.
fn read_only(title: &str) -> Value {
    json!({"title": title, "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false})
}

fn tool(name: &str, title: &str, description: String, input: Value, output: Value) -> Value {
    json!({"name": name, "title": title, "description": description, "inputSchema": input, "outputSchema": output,
           "annotations": read_only(title)})
}

pub fn descriptors(links: bool) -> Vec<Value> { NAMES.iter().map(|n| descriptor(n, links).expect("un outil")).collect() }

pub fn descriptor(name: &str, links: bool) -> Option<Value> {
    Some(match name {
        SEARCH => tool(SEARCH, "Search the Fouine index", search_description(links), search_input(), search_output()),
        READ_PAGE => tool(READ_PAGE, "Read one indexed page", "Read the indexed text of one page (what Fouine extracted or OCRed, \
            not the file). The header line says what to cite when it is not the page number: the number printed on the page, a \
            slide, a picture in the file, or a time in a recording. Long pages come in slices: pass the offset given at the end.".into(),
            read_input(), read_output()),
        LIST_DOCUMENTS => tool(LIST_DOCUMENTS, "List indexed documents", "List indexed documents, with filters: what is in a folder, \
            the most recent files, or with state \"failed\" why a document is missing (its error says why).".into(), list_input(), list_output()),
        STATUS => tool(STATUS, "Fouine index status", "State of the Fouine index: documents and pages, roots (and whether their disk \
            is mounted), pages still waiting for OCR, free disk space when it runs low, background agent. Call it when a search finds \
            less than expected, before concluding that a folder has nothing on the subject.".into(), status_input(), status_output()),
        _ => return None,
    })
}

pub fn input_schema(name: &str) -> Option<Value> {
    Some(match name { SEARCH => search_input(), READ_PAGE => read_input(), LIST_DOCUMENTS => list_input(), STATUS => status_input(), _ => return None })
}

fn search_description(links: bool) -> String {
    format!("Full-text search of the user's documents (PDFs, scans, slides, recordings, notes). Returns matching pages grouped under \
        their document: [doc_id] path, then p.N, relevance and snippet. Query: words are ANDed, \"exact phrase\", prefix* (4+ letters), \
        -word drops documents containing it, near:5 a b; filters folder:X ext:pdf name:X (file names only) body:X (page text only) \
        path:X, and -folder: -ext: -name: -path: to exclude. Never AND, OR, NOT. Read a page with fouine_read_page. Cite \"<file \
        name>, page N\", or the slide, picture or time a hit shows instead of the page{}",
        if links { "; then the document's link with &page=N appended." } else { "." })
}

fn search_input() -> Value {
    json!({"type": "object", "additionalProperties": false, "required": ["query"], "properties": {
        "query": {"type": "string", "minLength": 1, "maxLength": 500},
        "limit": {"type": "integer", "minimum": 1, "maximum": SEARCH_MAX_LIMIT, "default": SEARCH_LIMIT},
        "cursor": {"type": "string", "description": "next_cursor of the previous call; repeat its arguments."},
        "folder": {"type": "string", "description": "Root label (fouine_status lists them)."},
        "ext": {"type": "string", "description": "Extension, no dot."},
        "lang": {"type": "string", "description": "Document language, ISO 639-1; und = undetermined."},
        "source": {"type": "string", "enum": ["native", "ocr", "transcript"], "description": "Origin of the page text."},
        "since": {"type": "string", "description": "Files modified on or after YYYY-MM-DD."},
        "fuzzy": {"type": "string", "enum": ["off", "auto", "on"], "default": "auto", "description": "Typo tolerance; auto widens below 20 exact pages."},
        "bilingual": {"type": "boolean", "default": true, "description": "Also search known terms in the other language (French, English); quotes, prefix* and near: turn it off."},
        "facet": {"type": "string", "enum": ["doc_year", "modified_year", "folder", "ext", "source", "lang"],
                  "description": "Also count results by this (doc_year = date the document carries, modified_year = file date)."},
        "doc_ids": {"type": "array", "items": {"type": "integer"}, "maxItems": 50, "description": "Search within these documents only."},
        "snippet_words": {"type": "integer", "minimum": 8, "maximum": 64, "default": fouine_core::query::AGENT_SNIPPET_WORDS},
        "marks": {"type": "string", "enum": ["guillemets", "brackets", "asterisks", "none"], "default": "guillemets",
                  "description": "Highlight around matched words: «…», [ ], ** ** or none."},
    }})
}

fn search_output() -> Value {
    let document = json!({"type": "object", "required": ["path", "pages"], "properties": {
        "path": {"type": "string", "description": "Absolute path; the path inside the volume when unmounted is true."},
        "pages": {"type": "integer"},
        "unmounted": {"type": "boolean"},
        "link": {"type": "string", "description": "fouine:// link (server run with --links); append &page=N."},
        "copies": {"type": "array", "items": {"type": "integer"}, "description": "Documents with the same text, whose pages are not repeated."},
    }});
    json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
        "description": "An absent field has its ordinary value: no slide = not a slide, no source = native text, no quorum = every page carries every word.",
        "required": ["hits", "documents", "total_pages", "total_docs"], "properties": {
        "hits": {"type": "array", "items": {"type": "object", "required": ["doc_id", "page", "snippet", "relevance_pct"], "properties": {
            "doc_id": {"type": "integer"},
            "page": {"type": "integer"},
            "snippet": {"type": "string"},
            "relevance_pct": {"type": "integer", "description": "Score as a share of the best hit of this reply; not comparable across queries."},
            "page_label": {"type": "string", "description": "Number printed on the page, when it differs from the rank: cite it."},
            "chapter": {"type": "string", "description": "Chapter or section of the page."},
            "slide": {"type": "integer", "description": "Slide number: cite it, not the page."},
            "embedded_image": {"type": "integer", "description": "Nth picture stored in the file, read by OCR: not a page anyone can find."},
            "time_seconds": {"type": "integer", "description": "Moment in a recording: cite it, not the page."},
            "source": {"enum": ["ocr", "transcript"]},
            "fuzzy_distance": {"type": "integer"},
            "why": {"type": "object", "description": "Only when the page is not an exact match: partial (quorum), fuzzy, or translated (carries found, the other language's word for typed).", "properties": {
                "kind": {"enum": ["exact", "partial", "fuzzy", "translated"]},
                "terms_found": {"type": "array", "items": {"type": "string"}},
                "typed": {"type": "string"}, "found": {"type": "string"}, "distance": {"type": "integer"},
                "table_of_contents": {"type": "boolean"},
            }},
        }}},
        "documents": {"type": "object", "description": "The documents of hits and name_matches, keyed by doc_id.", "additionalProperties": document},
        "total_pages": {"type": "integer"},
        "total_docs": {"type": "integer"},
        "totals_approximate": {"type": "boolean", "description": "Counts were capped: the real totals are at least these."},
        "name_matches": {"type": "array", "items": {"type": "integer"}, "description": "doc_ids whose FILE NAME matches (five at most); not pages."},
        "also_searched": {"type": "array", "description": "Terms also searched in the other language.", "items": {"type": "object", "properties": {
            "typed": {"type": "string"}, "also": {"type": "array", "items": {"type": "string"}}}}},
        "note": {"type": "string", "description": "What limits these results."},
        "quorum": {"type": "boolean", "description": "Fewer than ten pages carried every word: the tail of the list carries only most of them."},
        "fuzzy_expanded": {"type": "boolean", "description": "Some hits carry a spelling close to a word asked for, not the word."},
        "fuzzy_fallback": {"type": "boolean", "description": "The exact search found nothing; the query was replayed tolerating typos."},
        "facets": {"type": "object"},
        "next_cursor": {"type": "string"},
        "truncated": {"type": "boolean", "description": "Shortened to fit the size limit."},
    }})
}

fn read_input() -> Value {
    json!({"type": "object", "additionalProperties": false, "required": ["doc_id", "page"], "properties": {
        "doc_id": {"type": "integer", "minimum": 1},
        "page": {"type": "integer", "minimum": 1, "maximum": fouine_core::schema::MAX_PAGE},
        "max_chars": {"type": "integer", "minimum": READ_MIN_CHARS, "maximum": READ_MAX_CHARS, "default": READ_CHARS,
                      "description": "Per page, context pages included."},
        "offset": {"type": "integer", "minimum": 0, "default": 0},
        "context_pages": {"type": "integer", "minimum": 0, "maximum": 2, "default": 0, "description": "Also read this many pages before and after."},
    }})
}

fn read_output() -> Value {
    let page = json!({
        "page": {"type": "integer"},
        "text": {"type": "string"},
        "page_label": {"type": "string", "description": "Number printed on the page, when it differs from the rank: cite it."},
        "chapters": {"type": "array", "items": {"type": "string"}, "description": "From the chapter down to the section."},
        "slide": {"type": "integer"},
        "embedded_image": {"type": "integer", "description": "Nth picture stored in the file."},
        "time_seconds": {"type": "integer", "description": "Moment in a recording."},
        "source": {"enum": ["ocr", "transcript"]},
        "ocr_confidence": {"type": "number"},
        "note": {"type": "string"},
        "next_offset": {"type": "integer", "description": "Pass back as offset to read the rest."},
        "total_chars": {"type": "integer"},
    });
    let mut main = page.clone();
    main["doc_id"] = json!({"type": "integer"});
    main["page_count"] = json!({"type": "integer"});
    main["link"] = json!({"type": "string", "description": "fouine:// link (server run with --links)."});
    main["context"] = json!({"type": "array", "description": "Neighbouring pages, nearest first.", "items": {"type": "object", "properties": page}});
    main["truncated"] = json!({"type": "boolean", "description": "Shortened to fit the size limit."});
    json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object", "required": ["doc_id", "page", "page_count", "text"],
           "properties": main})
}

fn list_input() -> Value {
    json!({"type": "object", "additionalProperties": false, "properties": {
        "folder": {"type": "string", "description": "Root label."},
        "ext": {"type": "string", "description": "Extension, no dot."},
        "path_contains": {"type": "string", "maxLength": 200},
        "state": {"type": "string", "enum": ["indexed", "failed", "skipped", "pending", "any"], "default": "indexed",
                  "description": "failed = extraction error; skipped = too large or unsupported; pending = not extracted yet."},
        "limit": {"type": "integer", "minimum": 1, "maximum": LIST_MAX_LIMIT, "default": LIST_LIMIT},
        "cursor": {"type": "string", "description": "next_cursor of the previous call."},
        "order": {"type": "string", "enum": ["path", "pages", "recent"], "default": "path", "description": "recent = most recently modified file first."},
    }})
}

fn list_output() -> Value {
    json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
        "description": "An absent field has its ordinary value: no state = indexed, no ocr_pages = 0.",
        "required": ["documents", "total"], "properties": {
        "documents": {"type": "array", "items": {"type": "object", "required": ["doc_id", "path", "pages", "modified"], "properties": {
            "doc_id": {"type": "integer"},
            "path": {"type": "string", "description": "Absolute path; the path inside the volume when unmounted is true."},
            "unmounted": {"type": "boolean"},
            "pages": {"type": "integer"},
            "modified": {"type": "string", "description": "Day the FILE last changed, YYYY-MM-DD (UTC)."},
            "doc_date": {"type": "string", "description": "Date the document carries."},
            "state": {"enum": ["failed", "skipped", "pending"]},
            "error": {"type": "string"},
            "ocr_pages": {"type": "integer"},
            "link": {"type": "string"},
        }}},
        "total": {"type": "integer", "description": "Documents matching the filter."},
        "next_cursor": {"type": "string"},
        "truncated": {"type": "boolean"},
    }})
}

fn status_input() -> Value {
    json!({"type": "object", "additionalProperties": false, "properties": {
        "include_roots": {"type": "boolean", "default": true},
        "include_agent": {"type": "boolean", "default": true, "description": "The background agent report; up to 500 ms cold."},
    }})
}

fn status_output() -> Value {
    json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
        "description": "An absent field has its ordinary value: no write_lock = nobody is writing, no scope = the whole index is served.",
        "required": ["documents", "pages_indexed", "ocr_queue", "database"], "properties": {
        "database": {"type": "string"},
        "documents": {"type": "integer"},
        "pages_indexed": {"type": "integer"},
        "ocr_queue": {"type": "integer", "description": "Scanned pages not searchable yet."},
        "scope": {"type": "object", "description": "Only these roots are served (fouine mcp --folders); documents counts them, pages_indexed the whole index.",
                  "properties": {"folders": {"type": "array", "items": {"type": "string"}}}},
        "roots": {"type": "array", "items": {"type": "object", "properties": {
            "label": {"type": "string"}, "path": {"type": "string"}, "unmounted": {"type": "boolean"}, "disabled": {"type": "boolean"}}}},
        "database_bytes": {"type": "integer"},
        "disk_space": {"type": "object", "description": "Present only when the index's disk has less than 5 GB free (low) or less than 1 GB (tight).",
                       "properties": {"level": {"enum": ["low", "tight"]}, "free_bytes": {"type": "integer"}}},
        "write_lock": {"type": "object", "description": "Another Fouine process is writing; reads still work.",
                       "properties": {"role": {"type": "string"}, "pid": {"type": "integer"}, "since": {"type": "string"}}},
        "agent": {"type": "object", "properties": {"healthy": {"type": "boolean"}, "summary": {"type": "string"}}},
    }})
}
