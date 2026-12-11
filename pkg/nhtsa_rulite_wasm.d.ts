/* tslint:disable */
/* eslint-disable */

export class VinDecoder {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Stage one snapshot file (MANIFEST included) by name.
     */
    add_file(name: string, bytes: Uint8Array | number[]): void;
    /**
     * Stage the patterns index (`patterns_index.bin` from
     * `export-web`). Returns the schema count.
     */
    add_patterns_index(bytes: Uint8Array | number[]): string;
    /**
     * Parse one fetched shard (the exact byte range `plan_shards`
     * reported for this schema) and stage it for decoding.
     */
    add_shard(schema_id: number, bytes: Uint8Array | number[]): string;
    /**
     * Full offline VIN decode (the spVinDecode port), native
     * `DecodeResult` JSON shape — same as the CLI's `decode`.
     */
    decode(vin: string, now_ms: number): string;
    /**
     * The lookups a decode of `vin` needs — same semantics and
     * JSON shape as the native CLI's `decode-lookups` (WMI
     * record, descriptor model-year exception, per-position
     * valid chars, check-digit exception). NOT a full decode;
     * for the decoded vehicle use `decode` / `decode_values`.
     */
    decode_lookups(vin: string): string;
    /**
     * Full decode flattened to the vPIC DecodeVinValues shape
     * (one key per element code, plus VIN / MakeID / ModelID /
     * ManufacturerId) — a 1:1 port of `src/vpic/format.ts`
     * (`toDecodeVinValues`), for side-by-side comparison with
     * the live vPIC API.
     */
    decode_values(vin: string, now_ms: number): string;
    /**
     * WMI (first 3 VIN chars) -> manufacturer + makes + schemas.
     * Same JSON shape as the native CLI's `lookup-wmi`.
     */
    lookup_wmi(wmi: string): string;
    /**
     * Make name (or numeric id) -> models. Same JSON shape as
     * the native CLI's `models`.
     */
    models_for_make(make: string): string;
    constructor();
    /**
     * Parse the staged MANIFEST and build the in-memory
     * snapshot. Returns row counts as JSON.
     */
    open(): string;
    /**
     * The fetch plan for a full decode of `vin`: exactly the
     * pattern shards the decoder will consult (the native
     * `planned_schema_ids` — WMI schemas whose year range covers
     * a candidate model year), each with its byte range inside
     * `patterns.bin`. Schemas of the WMI that no candidate year
     * touches are NOT in the plan and are never fetched.
     */
    plan_shards(vin: string, now_ms: number): string;
    row_counts(): string;
    /**
     * Schema ids whose pattern shards are staged.
     */
    staged_shards(): string;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_vindecoder_free: (a: number, b: number) => void;
    readonly vindecoder_add_file: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly vindecoder_add_patterns_index: (a: number, b: number, c: number) => [number, number, number, number];
    readonly vindecoder_add_shard: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly vindecoder_decode: (a: number, b: number, c: number, d: number) => [number, number];
    readonly vindecoder_decode_lookups: (a: number, b: number, c: number) => [number, number];
    readonly vindecoder_decode_values: (a: number, b: number, c: number, d: number) => [number, number];
    readonly vindecoder_lookup_wmi: (a: number, b: number, c: number) => [number, number];
    readonly vindecoder_models_for_make: (a: number, b: number, c: number) => [number, number];
    readonly vindecoder_new: () => number;
    readonly vindecoder_open: (a: number) => [number, number, number, number];
    readonly vindecoder_plan_shards: (a: number, b: number, c: number, d: number) => [number, number];
    readonly vindecoder_row_counts: (a: number) => [number, number];
    readonly vindecoder_staged_shards: (a: number) => [number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
