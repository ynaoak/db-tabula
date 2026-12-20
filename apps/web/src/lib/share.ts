/**
 * Shareable-link encoding for the editor state.
 *
 * The current SQL + dialect are packed into a URL fragment (`#s=…`) so a
 * design can be shared by copying the address — no backend or storage. The
 * payload is gzip-compressed (via the browser `CompressionStream` API) and
 * base64url-encoded; when compression is unavailable we fall back to a plain
 * base64 of the UTF-8 JSON so the link still works everywhere.
 */
import type { Dialect } from "@db-tabula/shared-types";

/** The state captured in a share link. `v` guards against format drift. */
export interface SharedState {
  v: 1;
  sql: string;
  dialect: Dialect;
}

const FRAGMENT_KEY = "s";

/**
 * Upper bound on the *decompressed* size of a share-link payload. A share
 * link is attacker-controlled input (anyone can craft one and send it to a
 * victim) — without a cap, a small gzip blob can decompress into gigabytes
 * of data (a "decompression bomb") and hang or crash the tab before
 * `JSON.parse` ever runs. 5 MB is far beyond any real schema's size.
 */
const MAX_DECODED_BYTES = 5 * 1024 * 1024;

/** Thrown when a share-link payload fails a hard safety limit (e.g. the
 * decompressed-size cap). Distinct from the `null` returned for merely
 * malformed/unparseable links so callers can show a specific message. */
export class ShareLinkError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ShareLinkError";
  }
}

// ─── base64url helpers (binary-safe) ─────────────────────────────────────────

function bytesToBase64Url(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function base64UrlToBytes(b64url: string): Uint8Array {
  const b64 = b64url.replace(/-/g, "+").replace(/_/g, "/");
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

async function gzip(bytes: Uint8Array): Promise<Uint8Array | null> {
  if (typeof CompressionStream === "undefined") return null;
  const stream = new Blob([bytes as BlobPart]).stream().pipeThrough(new CompressionStream("gzip"));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

/**
 * Decompress `bytes`, streaming chunk-by-chunk so we can bail out as soon as
 * the decoded size crosses {@link MAX_DECODED_BYTES} instead of buffering an
 * unbounded amount of attacker-controlled output first.
 */
async function gunzip(bytes: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([bytes as BlobPart])
    .stream()
    .pipeThrough(new DecompressionStream("gzip"));
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > MAX_DECODED_BYTES) {
        await reader.cancel();
        throw new ShareLinkError(
          `Share link payload exceeds the ${MAX_DECODED_BYTES / (1024 * 1024)} MB decompressed size limit.`,
        );
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}

// ─── encode / decode ─────────────────────────────────────────────────────────

/** Encode editor state into a fragment token (`g…` gzip, `r…` raw fallback). */
export async function encodeShare(state: SharedState): Promise<string> {
  const json = JSON.stringify(state);
  const utf8 = new TextEncoder().encode(json);
  const gz = await gzip(utf8);
  return gz ? `g${bytesToBase64Url(gz)}` : `r${bytesToBase64Url(utf8)}`;
}

/**
 * Decode a fragment token back into state, or `null` if malformed.
 *
 * Throws {@link ShareLinkError} if the payload trips the decompression-size
 * cap — that case is a deliberate safety rejection, not "malformed input",
 * so it's surfaced distinctly rather than silently folded into `null`.
 */
export async function decodeShare(token: string): Promise<SharedState | null> {
  try {
    const tag = token[0];
    const bytes = base64UrlToBytes(token.slice(1));
    const utf8 = tag === "g" ? await gunzip(bytes) : bytes;
    const parsed = JSON.parse(new TextDecoder().decode(utf8)) as SharedState;
    if (parsed && parsed.v === 1 && typeof parsed.sql === "string" && parsed.dialect) {
      return parsed;
    }
    return null;
  } catch (err) {
    if (err instanceof ShareLinkError) throw err;
    return null;
  }
}

/** Build a full shareable URL for `state` based on the current location. */
export async function buildShareUrl(
  state: SharedState,
  origin: string,
  pathname: string,
): Promise<string> {
  const token = await encodeShare(state);
  return `${origin}${pathname}#${FRAGMENT_KEY}=${token}`;
}

/** Extract a shared state from a URL fragment string (e.g. `#s=…`), if present. */
export async function readShareFromHash(hash: string): Promise<SharedState | null> {
  const m = hash.replace(/^#/, "").match(new RegExp(`(?:^|&)${FRAGMENT_KEY}=([^&]+)`));
  if (!m) return null;
  return decodeShare(m[1]);
}
