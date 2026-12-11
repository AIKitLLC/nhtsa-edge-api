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
     * The lookups a decode of `vin` needs — same semantics and
     * JSON shape as the native CLI's `decode-lookups` (WMI record,
     * descriptor model-year exception, per-position valid chars,
     * check-digit exception). NOT a full decode: pattern selection
     * is not ported yet.
     */
    decode_lookups(vin: string): string;
    /**
     * WMI (first 3 VIN chars) -> manufacturer + makes + schemas.
     * Same JSON shape as the native CLI's `lookup-wmi`.
     */
    lookup_wmi(wmi: string): string;
    /**
     * Make name (or numeric id) -> models. Same JSON shape as the
     * native CLI's `models`.
     */
    models_for_make(make: string): string;
    constructor();
    /**
     * Parse the staged MANIFEST and decode every column it
     * references. Returns row counts as JSON.
     */
    open(): string;
    row_counts(): string;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_vindecoder_free: (a: number, b: number) => void;
    readonly vindecoder_add_file: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly vindecoder_decode_lookups: (a: number, b: number, c: number) => [number, number];
    readonly vindecoder_lookup_wmi: (a: number, b: number, c: number) => [number, number];
    readonly vindecoder_models_for_make: (a: number, b: number, c: number) => [number, number];
    readonly vindecoder_new: () => number;
    readonly vindecoder_open: (a: number) => [number, number, number, number];
    readonly vindecoder_row_counts: (a: number) => [number, number];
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
