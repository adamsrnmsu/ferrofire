// Just the one Node call the Hardware mode spec makes (docker exec into the studio's container); no @types/node.
declare module "node:child_process" {
  export function execFileSync(file: string, args: string[], options: { encoding: "utf8" }): string;
}

// And the few Node calls the import and bundle specs make (a file upload, the tail of a download).
declare module "node:fs" {
  export function openSync(path: string, flags: "r"): number;
  export function readSync(fd: number, buf: Buffer, offset: number, length: number, position: number): number;
  export function closeSync(fd: number): void;
  export function statSync(path: string): { size: number };
  export function readFileSync(path: string, enc: "utf8"): string;
}
declare class Buffer extends Uint8Array {
  static from(s: string): Buffer;
  static alloc(n: number): Buffer;
  toString(enc: "latin1"): string;
}
