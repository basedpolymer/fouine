// Tout passe par la commande `fouine` : ni base ouverte ici, ni prise.
import { getPreferenceValues } from "@vicinae/api";
import { execFile, spawn } from "node:child_process";
import { homedir } from "node:os";
import { basename, dirname } from "node:path";
import { useEffect, useState } from "react";

export interface Hit {
  doc_id: number;
  page: number;
  snippet: string;
  page_label?: string;
  chapter?: string;
  time_seconds?: number;
}
export interface File {
  path: string;
  name: string;
  folder: string;
  is_dir: boolean;
  modified: string;
  approximate?: boolean;
}
export interface Found {
  total_pages: number;
  total_docs: number;
  hits: Hit[];
  documents: Record<string, { path: string; pages: number; unmounted?: boolean }>;
  name_matches?: number[];
  note?: string;
  files?: File[];
}
export interface Page {
  page: number;
  page_count: number;
  text: string;
  next_offset?: number;
}

/** Vicinae est lancé par la session : `~/.local/bin` manque souvent à son PATH. */
function programs(): string[] {
  const chosen = getPreferenceValues<{ program?: string }>().program?.trim() || "fouine";
  return chosen === "fouine" ? [chosen, `${homedir()}/.local/bin/fouine`] : [chosen.replace(/^~(?=\/)/, homedir())];
}

const isMissing = (e: unknown) => (e as NodeJS.ErrnoException).code === "ENOENT";
const missing = () => new Error("La commande « fouine » est introuvable : l'installer, ou donner son chemin dans les réglages de l'extension.");

/** La requête suit toujours `--` : elle peut commencer par un tiret. */
async function ask<T>(args: string[], signal: AbortSignal): Promise<T> {
  for (const program of programs()) {
    try {
      return await new Promise<T>((resolve, reject) => {
        execFile(program, args, { signal, maxBuffer: 32 << 20, timeout: 20_000 }, (error, out, err) => {
          if (!error) return resolve(JSON.parse(out) as T);
          reject(isMissing(error) || error.name === "AbortError" ? error : new Error(err.replace(/^fouine: /, "").trim() || error.message));
        });
      });
    } catch (e) {
      if (!isMissing(e)) throw e;
    }
  }
  throw missing();
}

export const search = (query: string, signal: AbortSignal) =>
  ask<Found>(["search", "--json", "--limit", "40", "--names", "8", "--mark", "asterisks", "--", query], signal);
export const names = (query: string, signal: AbortSignal) =>
  ask<{ files: File[] }>(["names", "--json", "--limit", "40", "--", query], signal);
export const page = (doc: number, number: number, signal: AbortSignal) =>
  ask<Page>(["read", "--json", "--max-chars", "6000", String(doc), String(number)], signal);

/** `fouine open` choisit le lecteur et rend la main aussitôt. */
export async function open(target: string | number, options: string[] = []): Promise<void> {
  for (const program of programs()) {
    const failure = await new Promise<unknown>((resolve) => {
      const child = spawn(program, ["open", ...options, "--", String(target)], { stdio: ["ignore", "ignore", "pipe"] });
      let why = "";
      child.stderr.on("data", (d: Buffer) => (why += d.toString()));
      child.on("error", resolve);
      child.on("close", (code) => resolve(code === 0 ? null : new Error(why.replace(/^fouine: /, "").trim() || `code ${code}`)));
    });
    if (!failure) return;
    if (!isMissing(failure)) throw failure;
  }
  throw missing();
}

/** La dernière demande seule compte : une frappe de plus tue la recherche précédente. */
export function useAnswer<T>(key: string, run: (signal: AbortSignal) => Promise<T>) {
  const [state, setState] = useState<{ key: string; value?: T; error?: string }>({ key: "" });
  useEffect(() => {
    if (!key) return setState({ key });
    const abort = new AbortController();
    run(abort.signal).then(
      (value) => !abort.signal.aborted && setState({ key, value }),
      (e: Error) => !abort.signal.aborted && setState({ key, error: e.message }),
    );
    return () => abort.abort();
  }, [key]);
  // L'ancienne réponse reste à l'écran pendant la nouvelle recherche : la liste ne clignote pas.
  return { ...state, isLoading: state.key !== key };
}

export const fileName = (path: string) => basename(path);
export const folder = (path: string) => dirname(path).replace(new RegExp(`^${homedir().replace(/[^\w/]/g, "\\$&")}(?=/|$)`), "~");

/** Les morceaux trouvés, entre `**`. Un document qui porte lui-même des `**` n'a que son texte. */
export function parts(snippet: string): { text: string; found: boolean }[] {
  const cut = snippet.split("**");
  if (cut.length % 2 === 0) return [{ text: snippet, found: false }];
  return cut.map((text, i) => ({ text, found: i % 2 === 1 }));
}
export const plain = (snippet: string) => parts(snippet).map((p) => p.text).join("").replace(/\s+/g, " ").trim();

/** Le texte d'un document n'est pas du Markdown : une image y déclencherait une requête au réseau. */
const literal = (text: string) => text.replace(/[!-/:-@[-`{-~]/g, (c) => (c === "<" ? "&lt;" : c === "&" ? "&amp;" : `\\${c}`));
const lines = (text: string) => text.split(/\n{2,}/).map((p) => p.split("\n").map((l) => l.trim()).join("  \n")).join("\n\n");

/** La page, ou seulement l'extrait tant qu'elle n'est pas lue ; les mots trouvés en gras. */
export function preview(hit: Hit, text?: string): string {
  if (text === undefined) return parts(hit.snippet).map((p) => (p.found && p.text.trim() ? `**${literal(p.text.trim())}**` : literal(p.text))).join("");
  const words = [...new Set(parts(hit.snippet).filter((p) => p.found && p.text.trim()).map((p) => p.text.trim()))].sort((a, b) => b.length - a.length);
  if (!words.length) return literal(lines(text));
  const any = new RegExp(`(?<![\\p{L}\\p{N}])(${words.map((w) => w.replace(/[\\^$.*+?()[\]{}|/-]/g, "\\$&")).join("|")})(?![\\p{L}\\p{N}])`, "giu");
  return lines(text.split(any).map((t, i) => (i % 2 ? `**${literal(t)}**` : literal(t))).join(""));
}

export const clock = (s: number) => {
  const two = (n: number) => String(n).padStart(2, "0");
  return s >= 3600 ? `${Math.floor(s / 3600)}:${two(Math.floor((s % 3600) / 60))}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`;
};
export const place = (h: Hit) => (h.time_seconds !== undefined ? clock(h.time_seconds) : `p. ${h.page_label ?? h.page}`);
