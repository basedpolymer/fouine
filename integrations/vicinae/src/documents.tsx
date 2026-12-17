import { Icon, type LaunchProps, List } from "@vicinae/api";
import { useState } from "react";
import { OpenActions } from "./actions";
import { type Hit, fileName, folder, page, place, plain, preview, search, useAnswer } from "./fouine";

const id = (h: Hit) => `${h.doc_id}:${h.page}`;

export default function Documents(props: LaunchProps) {
  const [query, setQuery] = useState(props.fallbackText ?? "");
  const [selected, setSelected] = useState("");
  const found = useAnswer(query.trim(), (signal) => search(query.trim(), signal));
  const { hits = [], documents = {}, files = [], total_pages = 0 } = found.value ?? {};
  // Une seule page lue à la fois, celle qu'on regarde.
  const current = hits.find((h) => id(h) === selected) ?? hits[0];
  const read = useAnswer(current ? id(current) : "", (signal) => page(current!.doc_id, current!.page, signal));

  const groups = new Map<number, Hit[]>();
  for (const h of hits) groups.set(h.doc_id, [...(groups.get(h.doc_id) ?? []), h]);
  const byName = (found.value?.name_matches ?? []).filter((d) => !groups.has(d) && documents[d]);

  return (
    <List
      searchText={query}
      onSearchTextChange={setQuery}
      onSelectionChange={setSelected}
      isLoading={found.isLoading}
      isShowingDetail={hits.length > 0}
      searchBarPlaceholder="Des mots, une « phrase exacte », ext:pdf, folder:Cours…"
      throttle
    >
      {[...groups].map(([doc, pages]) => {
        const path = documents[doc]?.path ?? "";
        return (
          <List.Section key={doc} title={fileName(path)} subtitle={folder(path)}>
            {pages.map((h) => (
              <List.Item
                key={id(h)}
                id={id(h)}
                title={plain(h.snippet)}
                icon={Icon.BlankDocument}
                accessories={[{ text: place(h) }]}
                detail={
                  <List.Item.Detail
                    isLoading={h === current && read.isLoading}
                    markdown={preview(h, h === current && read.key === id(h) ? read.value?.text : undefined)}
                    metadata={
                      <List.Item.Detail.Metadata>
                        <List.Item.Detail.Metadata.Label title="Document" text={fileName(path)} />
                        {h.chapter && <List.Item.Detail.Metadata.Label title="Chapitre" text={h.chapter} />}
                        <List.Item.Detail.Metadata.Label title={h.time_seconds === undefined ? "Page" : "Instant"} text={place(h)} />
                      </List.Item.Detail.Metadata>
                    }
                  />
                }
                actions={
                  <OpenActions
                    target={doc}
                    path={path}
                    title={h.time_seconds === undefined ? `Ouvrir à la ${place(h)}` : `Ouvrir à ${place(h)}`}
                    at={h.time_seconds === undefined ? ["--page", String(h.page)] : ["--time", String(h.time_seconds)]}
                    passage={plain(h.snippet)}
                  />
                }
              />
            ))}
          </List.Section>
        );
      })}
      {byName.length > 0 && (
        <List.Section title="Documents trouvés par leur nom">
          {byName.map((doc) => (
            <Named key={doc} id={`d${doc}`} path={documents[doc]!.path} target={doc} />
          ))}
        </List.Section>
      )}
      {files.length > 0 && (
        <List.Section title="Ailleurs sur l'ordinateur">
          {files.map((f) => (
            <Named key={f.path} id={f.path} path={f.path} target={f.path} isFolder={f.is_dir} />
          ))}
        </List.Section>
      )}
      <List.EmptyView
        icon={found.error ? Icon.Warning : Icon.MagnifyingGlass}
        title={found.error ? "Fouine n'a pas pu chercher" : query.trim() ? "Aucun passage" : "Chercher dans mes documents"}
        description={found.error ?? (query.trim() && !found.isLoading && total_pages === 0 ? "Moins de mots, ou une autre orthographe ?" : "")}
      />
    </List>
  );
}

function Named(props: { id: string; path: string; target: string | number; isFolder?: boolean }) {
  return (
    <List.Item
      id={props.id}
      title={fileName(props.path)}
      subtitle={folder(props.path)}
      icon={props.isFolder ? Icon.Folder : Icon.BlankDocument}
      detail={<List.Item.Detail metadata={<List.Item.Detail.Metadata><List.Item.Detail.Metadata.Label title="Chemin" text={props.path} /></List.Item.Detail.Metadata>} />}
      actions={<OpenActions target={props.target} path={props.path} />}
    />
  );
}
