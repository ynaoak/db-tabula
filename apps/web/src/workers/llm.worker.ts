/**
 * In-browser LLM worker — runs a Qwen3.5 or Gemma 4 model on WebGPU through
 * transformers.js, entirely off the UI thread. Exposed to the main thread via
 * Comlink (see `lib/ai/browser-llm.ts`).
 *
 * `@huggingface/transformers` is imported dynamically so it (and onnxruntime-web)
 * land in this worker's chunk only, never in the main bundle.
 */
import { expose } from "comlink";
import {
  type LlmGenerateRequest,
  type LlmGenerationProgress,
  type LlmLoadProgress,
  PROGRESS_INTERVAL_MS,
  createProgressAggregator,
  createThrottle,
  stripThinking,
} from "../lib/ai/browser-llm-utils";
import type { BrowserModelFamily } from "../lib/ai/types";

type Transformers = typeof import("@huggingface/transformers");
type Processor = Awaited<ReturnType<Transformers["AutoProcessor"]["from_pretrained"]>>;
type Model = Awaited<
  ReturnType<
    | Transformers["Qwen3_5ForConditionalGeneration"]["from_pretrained"]
    | Transformers["Gemma4ForConditionalGeneration"]["from_pretrained"]
  >
>;
type StoppingCriteria = InstanceType<Transformers["InterruptableStoppingCriteria"]>;

let lib: Transformers | null = null;
let loadedId: string | null = null;
let loadingId: string | null = null;
let loading: Promise<void> | null = null;
let processor: Processor | null = null;
let model: Model | null = null;
let stopping: StoppingCriteria | null = null;

async function getLib(): Promise<Transformers> {
  if (!lib) {
    lib = await import("@huggingface/transformers");
    lib.env.allowLocalModels = false; // fetch from the HF Hub; Cache API keeps it after first download
    // Send no Referer. The HF Hub CDN answers requests whose Referer is a
    // `*.workers.dev` origin (our Cloudflare preview deploys) with a bare 404
    // that carries no CORS headers, which the browser reports only as
    // "Failed to fetch". Model files are public, so the Referer buys nothing.
    lib.env.fetch = (input, init) =>
      fetch(input, { ...(init as RequestInit | undefined), referrerPolicy: "no-referrer" });
  }
  return lib;
}

async function disposeModel(): Promise<void> {
  const old = model;
  model = null;
  processor = null;
  loadedId = null;
  // `dispose` exists on PreTrainedModel; guard in case a build omits it.
  if (old && typeof old.dispose === "function") await old.dispose();
}

/**
 * Pick the weight variant the GPU can run. `q4f16` (4-bit weights, fp16
 * activations) is smaller and faster but needs the WebGPU `shader-f16`
 * feature; without it onnxruntime fails at the first `GatherBlockQuantized`
 * node ("requires f16 but the device does not support it"). Fall back to `q4`
 * (fp32 activations, ~20% larger download) on such GPUs.
 */
async function pickDtype(): Promise<"q4f16" | "q4"> {
  const gpu = (
    navigator as Navigator & {
      gpu?: { requestAdapter(): Promise<{ features: { has(f: string): boolean } } | null> };
    }
  ).gpu;
  try {
    const adapter = await gpu?.requestAdapter();
    return adapter?.features.has("shader-f16") ? "q4f16" : "q4";
  } catch {
    return "q4";
  }
}

/**
 * ONNX sessions each family needs, all loaded at the same dtype. Gemma 4 also
 * ships an audio encoder; `Gemma4ForConditionalGeneration` loads it (and the
 * vision encoder) even for text-only use, so every session needs a dtype.
 */
const SESSIONS: Record<BrowserModelFamily, string[]> = {
  qwen3_5: ["embed_tokens", "vision_encoder", "decoder_model_merged"],
  gemma4: ["embed_tokens", "vision_encoder", "audio_encoder", "decoder_model_merged"],
};

async function doLoad(
  modelId: string,
  family: BrowserModelFamily,
  onProgress: (p: LlmLoadProgress) => void,
): Promise<void> {
  const tf = await getLib();
  await disposeModel();
  const agg = createProgressAggregator();
  const progress_callback = (event: unknown) => {
    const p = agg.update(event);
    if (p) onProgress(p);
  };
  const dtype = await pickDtype();
  processor = await tf.AutoProcessor.from_pretrained(modelId, { progress_callback });
  const options = {
    dtype: Object.fromEntries(SESSIONS[family].map((name) => [name, dtype])),
    device: "webgpu" as const,
    progress_callback,
  };
  model =
    family === "gemma4"
      ? await tf.Gemma4ForConditionalGeneration.from_pretrained(modelId, options)
      : await tf.Qwen3_5ForConditionalGeneration.from_pretrained(modelId, options);
  stopping = new tf.InterruptableStoppingCriteria();
  loadedId = modelId;
}

const api = {
  /** Download (or read from cache) and initialise the model. Idempotent per model id. */
  async load(
    modelId: string,
    family: BrowserModelFamily,
    onProgress: (p: LlmLoadProgress) => void,
  ): Promise<void> {
    if (loadedId === modelId) return;
    if (loading && loadingId === modelId) return loading;
    if (loading) await loading.catch(() => undefined);
    if (loadedId === modelId) return;
    loadingId = modelId;
    loading = doLoad(modelId, family, onProgress).finally(() => {
      loading = null;
      loadingId = null;
    });
    return loading;
  },

  /**
   * Run one greedy completion. When `onProgress` is given, streams
   * `{phase, tokens, promptTokens, text}` (throttled; the last event is always
   * sent) while generating. Resolves with the full final text.
   */
  async generate(
    req: LlmGenerateRequest,
    onProgress?: (p: LlmGenerationProgress) => void,
  ): Promise<string> {
    if (!model || !processor || !stopping || !lib) throw new Error("Model is not loaded.");
    const messages = [{ role: "system", content: req.system }, ...req.messages];
    // `enable_thinking` is forwarded to the chat template as a Jinja variable
    // (Qwen: switches thinking off; Gemma 4: off by default, so passing it is harmless).
    const templateOptions = {
      tokenize: false as const,
      add_generation_prompt: true,
      enable_thinking: false,
    };
    const prompt = processor.apply_chat_template(messages, templateOptions);
    const inputs = await processor(prompt); // text only: no images
    const promptTokens = inputs.input_ids.dims[1] as number;
    stopping.reset();

    let tokens = 0;
    let streamed = "";
    const allow = createThrottle(PROGRESS_INTERVAL_MS);
    const report = (phase: LlmGenerationProgress["phase"], force: boolean) => {
      if (!onProgress || !allow(Date.now(), force)) return;
      onProgress({ phase, tokens, promptTokens, text: streamed });
    };
    const tokenizer = processor.tokenizer;
    if (!tokenizer) throw new Error("The processor has no tokenizer.");
    report("prefill", true);
    const streamer = new lib.TextStreamer(tokenizer, {
      skip_prompt: true,
      skip_special_tokens: true,
      callback_function: (chunk: string) => {
        streamed += chunk;
      },
      token_callback_function: () => {
        tokens += 1;
        report("generating", tokens === 1); // first token flips the phase at once
      },
    });
    const output = await model.generate({
      ...inputs,
      max_new_tokens: req.maxTokens,
      do_sample: false,
      stopping_criteria: stopping,
      streamer,
    });
    const sequences = output as unknown as { slice: (...a: unknown[]) => unknown };
    const newTokens = sequences.slice(null, [promptTokens, null]);
    const [text] = processor.batch_decode(newTokens as never, { skip_special_tokens: true });
    const final = stripThinking(text ?? "");
    report("generating", true);
    return final;
  },

  /** Interrupt an in-flight generation. */
  abort(): void {
    stopping?.interrupt();
  },
};

export type LlmWorkerApi = typeof api;
expose(api);
