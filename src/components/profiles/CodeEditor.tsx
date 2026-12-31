import { createEffect, onCleanup, onMount } from "solid-js";
import { EditorView, keymap, lineNumbers } from "@codemirror/view";
import { EditorState } from "@codemirror/state";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { yaml } from "@codemirror/lang-yaml";
import {
  codeFolding,
  defaultHighlightStyle,
  foldGutter,
  foldKeymap,
  HighlightStyle,
  StreamLanguage,
  syntaxHighlighting,
} from "@codemirror/language";

const JS_KEYWORDS = new Set([
  "function",
  "return",
  "const",
  "let",
  "var",
  "if",
  "else",
  "for",
  "while",
  "do",
  "switch",
  "case",
  "default",
  "break",
  "continue",
  "try",
  "catch",
  "finally",
  "throw",
  "new",
  "typeof",
  "instanceof",
  "in",
  "of",
  "delete",
  "void",
  "export",
  "import",
  "from",
  "as",
  "class",
  "extends",
  "this",
  "super",
  "async",
  "await",
]);

const JS_ATOMS = new Set(["true", "false", "null", "undefined", "NaN", "Infinity"]);

const jsStreamLanguage = StreamLanguage.define<{ inBlockComment: boolean }>({
  startState: () => ({ inBlockComment: false }),
  token(stream, state) {
    if (state.inBlockComment) {
      if (stream.skipTo("*/")) {
        stream.match("*/");
        state.inBlockComment = false;
      } else {
        stream.skipToEnd();
      }
      return "comment";
    }
    if (stream.eatSpace()) return null;
    if (stream.match("//")) {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match("/*")) {
      state.inBlockComment = true;
      return "comment";
    }
    const ch = stream.peek();
    if (ch === '"' || ch === "'" || ch === "`") {
      const quote = stream.next();
      let escaped = false;
      while (!stream.eol()) {
        const next = stream.next();
        if (next === quote && !escaped) break;
        escaped = !escaped && next === "\\";
      }
      return "string";
    }
    if (stream.match(/^0x[0-9a-fA-F]+/) || stream.match(/^\d+(\.\d+)?/)) {
      return "number";
    }
    if (stream.match(/^[A-Za-z_$][\w$]*/)) {
      const word = stream.current();
      if (JS_KEYWORDS.has(word)) return "keyword";
      if (JS_ATOMS.has(word)) return "atom";
      return "variableName";
    }
    stream.next();
    return null;
  },
});

function buildAdaptiveHighlightStyle(): HighlightStyle {
  // Reuse defaultHighlightStyle's exact Lezer tags, remapped to CSS variables that
  // adapt cleanly to both light and dark appearances without recreating EditorView.
  const colorForTag = (name: string): string | undefined => {
    switch (name) {
      case "keyword":
        return "var(--cm-keyword)";
      case "atom":
      case "bool":
      case "url":
      case "labelName":
        return "var(--cm-atom)";
      case "literal":
      case "inserted":
        return "var(--cm-literal)";
      case "string":
      case "deleted":
      case "regexp":
      case "escape":
        return "var(--cm-string)";
      case "propertyName":
        return "var(--cm-property)";
      case "typeName":
      case "namespace":
      case "className":
        return "var(--cm-type)";
      case "variableName":
      case "macroName":
        return "var(--cm-var)";
      case "comment":
      case "meta":
        return "var(--cm-comment)";
      case "invalid":
        return "var(--cm-invalid)";
      default:
        return undefined;
    }
  };

  const specs = defaultHighlightStyle.specs.map((spec) => {
    const rawTag = spec.tag;
    const firstTag = Array.isArray(rawTag) ? rawTag[0] : rawTag;
    const name = (firstTag as { name?: string })?.name ?? "";
    const mappedColor = colorForTag(name);
    return mappedColor ? { ...spec, color: mappedColor } : { ...spec };
  });
  return HighlightStyle.define(specs);
}

const adaptiveHighlight = buildAdaptiveHighlightStyle();

function createFoldChevron(open: boolean): HTMLElement {
  const span = document.createElement("span");
  span.className = "cm-fold-chevron";
  span.setAttribute("aria-hidden", "true");
  span.innerHTML = `<svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" style="display:block;transform:rotate(${open ? 90 : 0}deg);transition:transform 140ms ease"><path d="M4.5 2.5L8 6L4.5 9.5"/></svg>`;
  return span;
}

export function CodeEditor(props: {
  text: string;
  change?: (next: string) => void;
  lang: "yaml" | "javascript";
  locked?: boolean;
  readOnly?: boolean;
  height?: string;
  ariaLabel?: string;
}) {
  let host!: HTMLDivElement;

  onMount(() => {
    const langExt = props.lang === "javascript" ? jsStreamLanguage : yaml();
    const readOnly = Boolean(props.readOnly);
    const view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: props.text,
        extensions: [
          langExt,
          lineNumbers(),
          codeFolding({ placeholderText: "···" }),
          foldGutter({ markerDOM: createFoldChevron }),
          keymap.of(foldKeymap),
          syntaxHighlighting(adaptiveHighlight),
          ...(readOnly
            ? [EditorState.readOnly.of(true), EditorView.editable.of(false)]
            : [
                history(),
                keymap.of([...defaultKeymap, ...historyKeymap]),
                EditorView.updateListener.of((update) => {
                  if (update.docChanged) props.change?.(update.state.doc.toString());
                }),
              ]),
          EditorView.contentAttributes.of(
            props.ariaLabel ? { "aria-label": props.ariaLabel } : {},
          ),
          EditorView.theme({
            "&": {
              height: props.height ?? "var(--editor-height)",
              minHeight: "180px",
              background: "var(--surface-card)",
              color: "var(--label-primary)",
              fontSize: "12.5px",
              fontFamily:
                'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", monospace',
            },
            ".cm-scroller": {
              overflow: "auto",
            },
            ".cm-gutters": {
              background: "var(--surface-control)",
              color: "var(--label-secondary)",
              borderRight: "1px solid var(--separator)",
            },
            ".cm-foldGutter .cm-gutterElement": {
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
              padding: "0 4px 0 2px",
              cursor: "pointer",
              color: "var(--label-tertiary)",
            },
            ".cm-foldGutter .cm-gutterElement:hover": {
              color: "var(--label-primary)",
            },
            ".cm-foldPlaceholder": {
              backgroundColor: "var(--surface-control)",
              color: "var(--label-secondary)",
              border: "none",
              borderRadius: "4px",
              padding: "0 6px",
              margin: "0 4px",
              fontSize: "11px",
            },
            ".cm-activeLineGutter": {
              background: "var(--surface-hover)",
            },
            ".cm-content": {
              caretColor: "var(--label-primary)",
            },
            ".cm-cursor": {
              borderLeftColor: "var(--label-primary)",
            },
            "&.cm-focused .cm-selectionBackground, .cm-selectionBackground": {
              backgroundColor: "var(--accent-soft)",
            },
          }),
        ],
      }),
    });

    createEffect(() => {
      if (props.text !== view.state.doc.toString()) {
        view.dispatch({
          changes: { from: 0, to: view.state.doc.length, insert: props.text },
        });
      }
    });

    onCleanup(() => view.destroy());
  });

  return (
    <div
      ref={host}
      inert={props.locked}
      class="overflow-hidden rounded-lg border border-[var(--separator)]"
    />
  );
}
