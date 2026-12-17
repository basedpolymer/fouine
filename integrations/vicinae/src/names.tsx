import { Icon, type LaunchProps, List } from "@vicinae/api";
import { useState } from "react";
import { OpenActions } from "./actions";
import { folder, names, useAnswer } from "./fouine";

export default function Names(props: LaunchProps) {
  const [query, setQuery] = useState(props.fallbackText ?? "");
  const found = useAnswer(query.trim(), (signal) => names(query.trim(), signal));
  return (
    <List searchText={query} onSearchTextChange={setQuery} isLoading={found.isLoading} searchBarPlaceholder="Des mots du nom, ou d'un dossier qui le contient">
      {(found.value?.files ?? []).map((f) => (
        <List.Item
          key={f.path}
          id={f.path}
          title={f.name}
          subtitle={folder(f.path)}
          icon={f.is_dir ? Icon.Folder : Icon.BlankDocument}
          accessories={[{ text: f.modified }]}
          actions={<OpenActions target={f.path} path={f.path} />}
        />
      ))}
      <List.EmptyView
        icon={found.error ? Icon.Warning : Icon.MagnifyingGlass}
        title={found.error ? "Fouine n'a pas pu chercher" : query.trim() ? "Aucun fichier" : "Chercher un fichier de l'ordinateur"}
        description={found.error ?? ""}
      />
    </List>
  );
}
