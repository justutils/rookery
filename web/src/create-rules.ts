import type { NewAddress, NewGuest, Storage } from "./types.ts";

/** The fields that every kind of guest has, as they are typed. */
export interface Typed {
  address: string;
  gateway: string;
}

/** What someone chose for a card: nothing, one from the network, or one of their own. */
export function addressOf(type: string, { address, gateway }: Typed): NewAddress {
  if (type !== "static") return { type: type as "none" | "dhcp" | "auto" };
  return { type, address: address.trim(), gateway: gateway.trim() || null };
}

function number(address: string): number | null {
  const parts = address.split(".");
  if (parts.length !== 4 || !parts.every((part) => /^\d{1,3}$/.test(part) && Number(part) < 256)) return null;
  return parts.reduce((sum, part) => sum * 256 + Number(part), 0);
}

/** Whether the gateway is in another network than the address. What cannot be read is not judged. */
export function gatewayOutside({ address, gateway }: Typed): boolean {
  const [ip = "", size = ""] = address.trim().split("/");
  const [from, to] = [number(ip), number(gateway.trim())];
  if (from === null || to === null || !/^\d{1,2}$/.test(size) || Number(size) > 32) return false;
  const block = 2 ** (32 - Number(size));
  return Math.floor(from / block) !== Math.floor(to / block);
}

/** Whether the disk is larger than what is free. Some storages take the space only when it is used. */
export function tooLarge(gib: number, storage: Storage | undefined): boolean {
  return storage !== undefined && storage.total > 0 && gib * 1024 ** 3 > storage.total - storage.used;
}

/** The name of a file, without the storage and its folder. */
export function fileName(volume: string): string {
  return volume.slice(volume.lastIndexOf("/") + 1);
}

/** The field that an error of the server is about. */
export function fieldOf(code: string): string | null {
  if (code === "id_taken" || code === "id_refused") return "id";
  return code.startsWith("create_") ? code.slice("create_".length) : null;
}

/** Without what was left empty, so that the server or the template decides. */
export function filled(values: Record<string, unknown>): NewGuest {
  return Object.fromEntries(Object.entries(values).filter(([, value]) => value !== null && !Number.isNaN(value))) as NewGuest;
}
