/**
 * ER-diagram export (Phase 6).
 *
 * Renders a `LayoutResult` (from the WASM layout engine) to a standalone,
 * dependency-free **SVG** — crisp vector output that mirrors the WebGL
 * renderer's visuals — and derives **PNG** (rasterised via an offscreen
 * canvas) and **PDF** (the browser's print-to-PDF on the SVG) from it.
 */
import type { LayoutNode, LayoutResult } from "@db-tabula/shared-types";

const COLORS = {
  bg: "#0d1117",
  node: "#1c2230",
  nodeBorder: "#2b3340",
  header: "#252d3d",
  accent: "#5eb1ff",
  pk: "#f2cc60",
  fk: "#7ee787",
  text: "#e6edf3",
  muted: "#9aa7b4",
  edge: "#5eb1ff",
};
const FONT = "'SF Mono','JetBrains Mono',Menlo,Consolas,monospace";
const HEADER_H = 30;
const ROW_H = 20;

/** Escape text for inclusion in XML/SVG content or attributes. */
function xml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function edgePath(from: LayoutNode, to: LayoutNode): { d: string; tx: number; ty: number } {
  const fx = from.x + from.width / 2;
  const tx = to.x + to.width / 2;
  const parentAbove = to.y < from.y;
  const fy = parentAbove ? from.y : from.y + from.height;
  const ty = parentAbove ? to.y + to.height : to.y;
  const midY = (fy + ty) / 2;
  return { d: `M ${fx} ${fy} C ${fx} ${midY} ${tx} ${midY} ${tx} ${ty}`, tx, ty };
}

/** Render a layout as a standalone SVG document string. */
export function layoutToSvg(layout: LayoutResult): string {
  const w = Math.max(layout.width, 1);
  const h = Math.max(layout.height, 1);
  const byName = new Map<string, LayoutNode>();
  for (const n of layout.nodes) byName.set(n.table, n);

  const parts: string[] = [];
  parts.push(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" font-family="${FONT}">`,
  );
  parts.push(`<rect width="${w}" height="${h}" fill="${COLORS.bg}"/>`);

  // Edges first (under the nodes).
  parts.push(`<g stroke-linecap="round" fill="none">`);
  for (const e of layout.edges) {
    const from = byName.get(e.from);
    const to = byName.get(e.to);
    if (!from || !to) continue;
    const { d, tx, ty } = edgePath(from, to);
    const color = e.enforced ? COLORS.edge : COLORS.muted;
    const dash = e.enforced ? "" : ` stroke-dasharray="5 4"`;
    parts.push(`<path d="${d}" stroke="${color}" stroke-width="1.5" opacity="0.75"${dash}/>`);
    parts.push(
      e.enforced
        ? `<circle cx="${tx}" cy="${ty}" r="3" fill="${color}"/>`
        : `<circle cx="${tx}" cy="${ty}" r="3" fill="none" stroke="${color}" stroke-width="1.2"/>`,
    );
  }
  parts.push("</g>");

  // Nodes.
  for (const n of layout.nodes) parts.push(nodeSvg(n));

  parts.push("</svg>");
  return parts.join("\n");
}

function nodeSvg(n: LayoutNode): string {
  const pk = new Set(n.primaryKey);
  const fk = new Set(n.foreignKeyColumns);
  const rows: string[] = [];
  n.columns.forEach((line, i) => {
    const colName = line.split(":")[0]?.trim() ?? "";
    const marker = pk.has(colName) ? "● " : fk.has(colName) ? "◆ " : "";
    const fill = pk.has(colName) ? COLORS.pk : fk.has(colName) ? COLORS.fk : COLORS.muted;
    const y = HEADER_H + 4 + i * ROW_H + 11;
    rows.push(`<text x="10" y="${y}" font-size="11" fill="${fill}">${xml(marker + line)}</text>`);
  });
  return [
    `<g transform="translate(${n.x},${n.y})">`,
    `<rect width="${n.width}" height="${n.height}" rx="8" fill="${COLORS.node}" stroke="${COLORS.nodeBorder}"/>`,
    `<path d="M0 ${HEADER_H} h${n.width}" stroke="${COLORS.accent}" stroke-width="1"/>`,
    `<rect width="${n.width}" height="${HEADER_H}" rx="8" fill="${COLORS.header}"/>`,
    `<rect y="${HEADER_H - 8}" width="${n.width}" height="8" fill="${COLORS.header}"/>`,
    `<path d="M0 ${HEADER_H} h${n.width}" stroke="${COLORS.accent}" stroke-width="1"/>`,
    `<text x="10" y="20" font-size="13" font-weight="700" fill="${COLORS.text}">${xml(n.table)}</text>`,
    ...rows,
    "</g>",
  ].join("");
}

// ─── Download helpers ───────────────────────────────────────────────────────

function triggerDownload(url: string, filename: string): void {
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
}

/** Download a layout as an `.svg` file. */
export function downloadSvg(layout: LayoutResult, filename = "er-diagram.svg"): void {
  const svg = layoutToSvg(layout);
  const blob = new Blob([svg], { type: "image/svg+xml;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  triggerDownload(url, filename);
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/** Rasterise a layout to a PNG `Blob` at the given pixel scale. */
export function layoutToPngBlob(layout: LayoutResult, scale = 2): Promise<Blob> {
  const svg = layoutToSvg(layout);
  const w = Math.max(layout.width, 1);
  const h = Math.max(layout.height, 1);
  return new Promise((resolve, reject) => {
    const img = new Image();
    const svgUrl = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    img.onload = () => {
      const canvas = document.createElement("canvas");
      canvas.width = Math.round(w * scale);
      canvas.height = Math.round(h * scale);
      const ctx = canvas.getContext("2d");
      if (!ctx) {
        reject(new Error("2D canvas context unavailable"));
        return;
      }
      ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
      canvas.toBlob((blob) => {
        if (blob) resolve(blob);
        else reject(new Error("PNG encoding failed"));
      }, "image/png");
    };
    img.onerror = () => reject(new Error("Failed to rasterise SVG"));
    img.src = svgUrl;
  });
}

/** Download a layout as a `.png` file. */
export async function downloadPng(
  layout: LayoutResult,
  filename = "er-diagram.png",
  scale = 2,
): Promise<void> {
  const blob = await layoutToPngBlob(layout, scale);
  const url = URL.createObjectURL(blob);
  triggerDownload(url, filename);
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/**
 * Render the diagram SVG to a JPEG `Blob`.
 * Used internally by `downloadPdf`.
 */
async function layoutToJpegBlob(layout: LayoutResult, scale = 2): Promise<Blob> {
  const svg = layoutToSvg(layout);
  const w = Math.max(layout.width, 1);
  const h = Math.max(layout.height, 1);
  return new Promise((resolve, reject) => {
    const img = new Image();
    const url = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    img.onload = () => {
      const canvas = document.createElement("canvas");
      canvas.width = Math.round(w * scale);
      canvas.height = Math.round(h * scale);
      const ctx = canvas.getContext("2d");
      if (!ctx) {
        reject(new Error("2D canvas context unavailable"));
        return;
      }
      // Fill dark background before drawing SVG (JPEG has no alpha).
      ctx.fillStyle = COLORS.bg;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
      canvas.toBlob(
        (blob) => (blob ? resolve(blob) : reject(new Error("JPEG encoding failed"))),
        "image/jpeg",
        0.93,
      );
    };
    img.onerror = () => reject(new Error("Failed to rasterise SVG"));
    img.src = url;
  });
}

/**
 * Build a minimal PDF/1.4 document containing a single JPEG image.
 * No external dependencies — the PDF specification allows JPEG streams
 * directly via `/Filter /DCTDecode`.
 */
function buildPdfBlob(jpeg: Uint8Array, pxW: number, pxH: number, ptW: number, ptH: number): Blob {
  const enc = new TextEncoder();

  // Content stream: scale image to fill the page.
  const content = `q ${ptW} 0 0 ${ptH} 0 0 cm /Im0 Do Q`;

  const obj1 = enc.encode("1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\n");
  const obj2 = enc.encode("2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\n");
  const obj3 = enc.encode(
    `3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${ptW} ${ptH}]\n   /Contents 4 0 R /Resources << /XObject << /Im0 5 0 R >> >> >>\nendobj\n\n`,
  );
  const obj4 = enc.encode(
    `4 0 obj\n<< /Length ${content.length} >>\nstream\n${content}\nendstream\nendobj\n\n`,
  );
  const obj5Head = enc.encode(
    `5 0 obj\n<< /Type /XObject /Subtype /Image\n   /Width ${pxW} /Height ${pxH} /ColorSpace /DeviceRGB\n   /BitsPerComponent 8 /Filter /DCTDecode /Length ${jpeg.length} >>\nstream\n`,
  );
  const obj5Tail = enc.encode("\nendstream\nendobj\n\n");

  const header = enc.encode("%PDF-1.4\n");

  // Compute cross-reference byte offsets.
  const off1 = header.length;
  const off2 = off1 + obj1.length;
  const off3 = off2 + obj2.length;
  const off4 = off3 + obj3.length;
  const off5 = off4 + obj4.length;
  const xrefPos = off5 + obj5Head.length + jpeg.length + obj5Tail.length;

  const pad = (n: number) => String(n).padStart(10, "0");
  const xref = enc.encode(
    `xref\n0 6\n0000000000 65535 f \n${pad(off1)} 00000 n \n${pad(off2)} 00000 n \n${pad(off3)} 00000 n \n${pad(off4)} 00000 n \n${pad(off5)} 00000 n \ntrailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${xrefPos}\n%%EOF\n`,
  );

  return new Blob([header, obj1, obj2, obj3, obj4, obj5Head, jpeg as BlobPart, obj5Tail, xref], {
    type: "application/pdf",
  });
}

/**
 * Download the diagram as a real `.pdf` file (no print dialog).
 *
 * The diagram is rasterised to JPEG and embedded in a minimal PDF/1.4
 * document — zero external dependencies.
 *
 * @param scale  Pixel scale factor for rasterisation quality (default 2 = Retina).
 */
export async function downloadPdf(
  layout: LayoutResult,
  filename = "er-diagram.pdf",
  scale = 2,
): Promise<void> {
  const jpeg = await layoutToJpegBlob(layout, scale);
  const jpegBytes = new Uint8Array(await jpeg.arrayBuffer());

  const pxW = Math.round(Math.max(layout.width, 1) * scale);
  const pxH = Math.round(Math.max(layout.height, 1) * scale);

  // Map pixels → PDF points at 96 dpi (1pt = 1.333…px → 1px = 0.75pt).
  const ptW = Math.round(pxW * 0.75);
  const ptH = Math.round(pxH * 0.75);

  const pdf = buildPdfBlob(jpegBytes, pxW, pxH, ptW, ptH);
  const url = URL.createObjectURL(pdf);
  triggerDownload(url, filename);
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/**
 * Open the diagram in a new window and trigger the browser's print dialog so
 * the user can "Save as PDF" — a vector fallback for environments where
 * `downloadPdf` cannot produce sufficient quality.
 */
export function printDiagramPdf(layout: LayoutResult): void {
  const svg = layoutToSvg(layout);
  const win = window.open("", "_blank");
  if (!win) return;
  win.document.write(
    `<!doctype html><html><head><title>ER Diagram</title>
     <style>@page{margin:1cm}html,body{margin:0;background:${COLORS.bg}}svg{max-width:100%;height:auto}</style>
     </head><body>${svg}<script>window.onload=()=>{window.focus();window.print();}</script></body></html>`,
  );
  win.document.close();
}
