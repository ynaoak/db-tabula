import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { toast } from "../stores/use-toast-store";

/** Material Symbols "content_copy" and "check" paths (viewBox 0 -960 960 960). */
const COPY_PATH =
  "M360-240q-33 0-56.5-23.5T280-320v-480q0-33 23.5-56.5T360-880h360q33 0 56.5 23.5T800-800v480q0 33-23.5 56.5T720-240H360Zm0-80h360v-480H360v480ZM200-80q-33 0-56.5-23.5T120-160v-560h80v560h440v80H200Zm160-240v-480 480Z";
const CHECK_PATH = "M382-240 154-468l57-57 171 171 367-367 57 57-424 424Z";

/** Icon button that copies `text` and shows a check mark for ~2s on success. */
export function CopyButton({ text, label }: { text: string; label: string }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  const copy = () => {
    navigator.clipboard.writeText(text).then(
      () => {
        setCopied(true);
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(() => setCopied(false), 2000);
      },
      () => toast.error(t.common.copyFailed),
    );
  };

  return (
    <button
      type="button"
      onClick={copy}
      aria-label={copied ? t.landing.mcp.copied : label}
      title={copied ? t.landing.mcp.copied : label}
      className={`flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-gray-800 bg-gray-900 transition-colors hover:border-gray-700 hover:text-gray-100 ${
        copied ? "text-emerald-400" : "text-gray-400"
      }`}
    >
      <svg viewBox="0 -960 960 960" className="h-4 w-4 fill-current" aria-hidden="true">
        <path d={copied ? CHECK_PATH : COPY_PATH} />
      </svg>
      <span aria-live="polite" className="sr-only">
        {copied ? t.landing.mcp.copied : ""}
      </span>
    </button>
  );
}

/** A copyable code block whose long lines scroll inside the block. */
export function CodeBlock({ code, caption }: { code: string; caption?: string }) {
  const t = useT();
  return (
    <div className="min-w-0">
      {caption && <p className="mb-1.5 text-xs font-medium text-gray-500">{caption}</p>}
      <div className="flex min-w-0 items-start gap-2 rounded-md border border-gray-800 bg-gray-900/60 p-2">
        <pre className="min-w-0 flex-1 overflow-x-auto py-1 pl-1 font-mono text-xs leading-relaxed text-brand-300">
          <code>{code}</code>
        </pre>
        <CopyButton text={code} label={t.landing.mcp.copy} />
      </div>
    </div>
  );
}
