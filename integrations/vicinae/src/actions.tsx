import { Action, ActionPanel, Icon, Toast, closeMainWindow, showToast } from "@vicinae/api";
import { open } from "./fouine";

async function launch(target: string | number, options: string[]) {
  try {
    await open(target, options);
    await closeMainWindow();
  } catch (e) {
    await showToast({ style: Toast.Style.Failure, title: "Fouine ne peut pas l'ouvrir", message: (e as Error).message });
  }
}

/** Entrée : ouvrir, à la page s'il y en a une. */
export function OpenActions(props: { target: string | number; path: string; at?: string[]; title?: string; passage?: string }) {
  return (
    <ActionPanel>
      <Action title={props.title ?? "Ouvrir"} icon={Icon.BlankDocument} onAction={() => launch(props.target, props.at ?? [])} />
      <Action title="Montrer dans son dossier" icon={Icon.Folder} onAction={() => launch(props.path, ["--folder"])} />
      {props.passage && <Action.CopyToClipboard title="Copier le passage" content={props.passage} />}
      <Action.CopyToClipboard title="Copier le chemin" content={props.path} />
    </ActionPanel>
  );
}
