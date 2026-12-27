import type { JSX } from "solid-js";
import { t, type I18nKey } from "../../i18n";
import type { Reading } from "../../ipc/types";
import { SystemIcon } from "../common/Icons";

export const label = (key: string) => t(("monitor." + key) as I18nKey) || key;
export const pct = (n?: number | null) => (n == null ? "—" : n.toFixed(1) + "%");
export const reason = (r?: Reading<unknown>) => (r?.state === "ok" ? "" : label(r?.reason ?? "warming"));
export function SectionTitle(props: { name: string; children?: JSX.Element }) {
  return (
    <div class="res-row res-heading">
      <h2>
        <SystemIcon kind={props.name} />
        {label(props.name)}
      </h2>
      {props.children}
    </div>
  );
}
export function SortHeader(props: { name: string; active: boolean; desc: boolean; sort: () => void }) {
  return (
    <th scope="col" aria-sort={props.active ? (props.desc ? "descending" : "ascending") : "none"}>
      <button onClick={props.sort}>
        {label(props.name)}
        <SystemIcon kind={props.desc ? "down" : "up"} class="size-3" />
      </button>
    </th>
  );
}
